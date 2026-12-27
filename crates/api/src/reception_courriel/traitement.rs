//! Traitement d'un message de la file : de la prise à la suppression (ADR 0044 amendement du
//! 2026-12-24, « Atomicité du travailleur »).
//!
//! Trois transactions, comme l'ADR le fixe : **prise** (transaction de travail), **dépôt**
//! (transaction du tenant : courriel reçu, registre, pièces, traitement, tâche, audit), puis
//! **suppression** (transaction de travail). Un arrêt entre les deux dernières rejoue le message :
//! l'unicité de `courriel_recu` le rend sans effet.
//!
//! Ordre des contrôles dans la transaction du dépôt (refus par défaut) : décision Cedar du
//! principal `DepotCourriel` → verrou de réception du dossier (non bloquant) → rejeu → plafonds
//! par adresse et par dossier (avant toute analyse) → analyse MIME (`formats::courriel`, hors du
//! fil asynchrone) → plafond par expéditeur indiqué → verdicts du relais (marquer ou rejeter) →
//! doublons par empreinte (signalés à l'audit, jamais bloquants) → objets sous rétention → `courriel_recu`, pièces, registre.
//!
//! **Données non fiables** : le corps, les en-têtes, l'expéditeur et les noms n'entrent dans aucun
//! journal ni aucune erreur, ni à l'audit (qui n'a que des codes, des identifiants et des
//! empreintes) ; seuls le type, par la signature, et le nom assaini d'un libellé sont retenus.

use std::collections::HashMap;
use std::sync::Arc;

use authz::{
    ActionCourriel, Autorisation, Decision, IdCabinet as AzCabinet, IdDepotCourriel,
    IdDossier as AzDossier, Verdict,
};
use formats::courriel::{self, Motif, PieceJointe, Refus};
use integrite::Empreinte;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use super::abandon::{MessageAbandonne, consigner_abandon};
use super::config::ReglagesReception;
use super::{Commun, Echec, depuis_base, hex, identite_depot, micro};
use crate::alertes::delai_de_rejeu;
use crate::base::audit::PorteeAudit;
use crate::base::portail::recevoir_piece;
use crate::base::reception_courriel::{
    AdresseTrouvee, CodeCompteur, DossierCourriel, IssueCourriel, LigneRegistre, MotifAbandon,
    NouveauCourrielRecu, PerimetrePlafond, Prise, VerdictPiece, VerdictRelais, compter_recus,
    compter_traces, deja_recu, essayer_verrou_reception, inserer_courriel_recu, inserer_registre,
    lire_dossier, lire_propres_courriel, ouvrir_transaction_courriel, pieces_recues_par_courriel,
    rechercher_adresse,
};
use crate::base::{
    ContexteTenant, ErreurBase, IdCabinet, IdDossier, TransactionTenant, ouvrir_transaction,
};
use crate::contexte_dossier::decalage_du_fuseau;
use crate::parametres_fiscaux::ParametresDuDossier;
use crate::pieces::base::{NouvellePiece, inserer_piece};
use crate::pieces::{
    CleObjet, ErreurStockage, Nature, ObjetADeposer, Pieces, SourcePiece, TypePiece,
};
use crate::serveur::audit::{ActeurCourriel, Trace, inscrire_traces_courriel};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Attente avant de reprendre un message dont le dossier est occupé par une autre réception.
const ATTENTE_DOSSIER_OCCUPE: time::Duration = time::Duration::seconds(5);
/// Attente avant de reprendre un message après une erreur qui ne s'absorbe pas (droits,
/// configuration) : le temps de la corriger, sans compter la tentative.
const PAUSE_ERREUR_FATALE: time::Duration = time::Duration::minutes(5);
/// Attente avant de reprendre un message après une panne passagère (base, stockage), sans compter
/// la tentative : le message n'y est pour rien, le travailleur ne l'abandonne pas pour une panne (sa vie reste bornée par `expire_le`).
const PAUSE_PANNE_PASSAGERE: time::Duration = time::Duration::minutes(1);
/// Séparation de domaine de la clé déterministe des objets du courriel.
const DOMAINE_CLE_OBJET: &[u8] = b"sigma-books courriel-objet v1\0";
/// Séparation de domaine de l'empreinte du `Message-ID` (indicatif, jamais une clé seul).
const DOMAINE_IDENTIFIANT: &[u8] = b"sigma-books courriel-id v1\0";

/// Bilan d'un passage du travailleur.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Messages pris.
    pub prises: u32,
    /// Messages terminés (supprimés de la file).
    pub traites: u32,
    /// Messages rendus à la file.
    pub reportes: u32,
}

/// Composants du travailleur.
pub struct Composants {
    /// Pool du rôle `sigma_courriel` (contrôlé à l'ouverture).
    pub pool: PgPool,
    /// Pool applicatif : sert à résoudre l'utilisateur technique, rien d'autre.
    pub pool_application: PgPool,
    /// Stockage des pièces : **sa propre** instance, dont l'analyse est activée seulement si le
    /// pipeline d'analyse tourne (échec fermé : aucun dépôt externe sans bac à sable).
    pub pieces: Arc<Pieces>,
    /// Paramètres fiscaux par pays (rétention des pièces).
    pub registre: Arc<fiscal::Registre>,
    /// Politiques Cedar.
    pub autorisation: Arc<Autorisation>,
    /// Horloge.
    pub horloge: Arc<dyn Horloge>,
    /// Réglages d'instance.
    pub reglages: ReglagesReception,
}

/// Le travailleur de traitement du courriel reçu.
#[derive(Clone)]
pub struct Traiteur {
    commun: Commun,
    pieces: Arc<Pieces>,
    registre: Arc<fiscal::Registre>,
    autorisation: Arc<Autorisation>,
}

impl std::fmt::Debug for Traiteur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Traiteur(..)")
    }
}

/// Objet écrit (ou repris) sous rétention.
struct ObjetEcrit {
    cle: CleObjet,
    version: String,
    retenue: time::OffsetDateTime,
}

/// Clé **déterministe** de l'objet d'une pièce : un condensat (SHA-256) de l'adresse, de
/// l'identifiant de la **ligne de file** (`prise.id` : stable entre les reprises d'un même
/// message, distinct entre deux réceptions du même contenu, y compris un renvoi après un abandon),
/// du rang de la pièce et de son empreinte, sous le préfixe habituel `<cabinet>/<dossier>/`. Rien
/// du message n'y entre en clair.
fn cle_deterministe(
    adr: &AdresseTrouvee,
    prise: &Prise,
    rang: i32,
    empreinte: &Empreinte,
) -> CleObjet {
    let mut h = Sha256::new();
    h.update(DOMAINE_CLE_OBJET);
    h.update(adr.id.as_bytes());
    h.update(prise.id.as_bytes());
    h.update(rang.to_be_bytes());
    h.update(empreinte.octets());
    CleObjet::deterministe(
        IdCabinet::depuis_uuid(adr.cabinet),
        IdDossier::depuis_uuid(adr.dossier),
        &h.finalize().into(),
    )
}

/// Suite d'un message.
enum Fin {
    /// Terminé : la ligne est supprimée ; compteur éventuel à incrémenter.
    Termine(Option<CodeCompteur>),
    /// À reprendre plus tard, sans compter de tentative.
    Reporte(time::Duration),
}

/// Partie d'un message, décidée avant toute écriture.
enum Partie<'a> {
    Deposer {
        id: Uuid,
        piece: &'a PieceJointe,
        type_piece: TypePiece,
        empreinte: Empreinte,
        /// Pièces de même empreinte déjà acceptées (registre du courriel) ou déposées plus haut
        /// dans ce message : signalées à l'audit, la pièce est déposée quand même.
        doublons: Vec<Uuid>,
    },
    /// Image **en ligne** déjà vue (même message, ou message précédent du dossier) : logos et
    /// signatures répétés, jamais redéposés.
    Doublon {
        piece: &'a PieceJointe,
        type_piece: TypePiece,
        empreinte: Empreinte,
        de: Uuid,
    },
    Ecartee {
        rang: i32,
        nom: Option<String>,
        motif: &'static str,
    },
}

const fn code_refus(r: Refus) -> &'static str {
    match r {
        Refus::Vide => "vide",
        Refus::TropGrand => "trop_grand",
        Refus::EntetesTropGrands => "entetes_trop_gros",
        Refus::TropProfond => "trop_profond",
        Refus::TropDeParties => "trop_de_parties",
        Refus::TropDePieces => "trop_de_pieces",
        Refus::PieceTropGrande => "piece_trop_grande",
        Refus::PiecesTropGrandes => "pieces_trop_grandes",
    }
}

const fn code_motif(m: Motif) -> &'static str {
    match m {
        Motif::TypeNonAdmis => "type_non_admis",
        Motif::CodageInconnu => "codage_inconnu",
        Motif::Illisible => "illisible",
        Motif::EnLigneTropGrande => "en_ligne_trop_grande",
        Motif::EnLignePlafond => "en_ligne_plafond",
    }
}

/// Un nom que la base accepte, **assaini au-delà du minimum** (`CHECK` de `0300` et `0681` : 1 à
/// 255 octets et `!~ '[[:cntrl:]]'`, dont la portée dépend de la locale de la base) : l'analyseur
/// a déjà nettoyé le nom, mais ce code ne s'y fie pas. Ne subsistent que les lettres, les chiffres
/// (Unicode), l'espace et l'ASCII imprimable ; tout autre caractère (contrôles `Cc`, formats `Cf`
/// dont les bidirectionnels, séparateurs de ligne et de paragraphe `Zl`/`Zp`, non attribués,
/// usage privé, espaces insécables) devient `_`. Coupé à 255 octets sur une frontière de
/// caractère ; aucun nom si rien n'en reste.
fn nom_stockable(nom: &str) -> Option<String> {
    let mut propre = String::with_capacity(nom.len().min(255));
    for c in nom.chars() {
        let c = if c == ' ' || c.is_ascii_graphic() || c.is_alphanumeric() {
            c
        } else {
            '_'
        };
        if propre.len() + c.len_utf8() > 255 {
            break;
        }
        propre.push(c);
    }
    (!propre.is_empty()).then_some(propre)
}

/// Un expéditeur que la base accepte (3 à 254 octets, ASCII imprimable sans espace).
fn expediteur_stockable(e: &str) -> Option<&str> {
    ((3..=254).contains(&e.len()) && e.bytes().all(|b| (0x21..=0x7e).contains(&b))).then_some(e)
}

/// Échec d'authentification **de l'expéditeur** (verdicts du relais, **indicatifs** : l'adresse
/// n'est jamais authentifiée ; sans rapport avec la signature HMAC du relais, 14b-2b-2). Choix
/// Sigma : quand DMARC a un verdict net (`pass` ou `fail`), il décide (un transfert légitime peut
/// faire échouer SPF sans faire échouer DMARC) ; sinon, l'échec est que **ni SPF ni DKIM** ne
/// passent.
fn echec_authentification_expediteur(p: &Prise) -> bool {
    match p.dmarc {
        VerdictRelais::Pass => false,
        VerdictRelais::Fail => true,
        _ => p.spf != VerdictRelais::Pass && p.dkim != VerdictRelais::Pass,
    }
}

fn rang(n: usize) -> Result<i32, Echec> {
    i32::try_from(n).map_err(|_| Echec::Fatale("donnee"))
}

impl Traiteur {
    /// Travailleur sur ces composants ; l'utilisateur technique `depot_courriel` est résolu ici
    /// avec le pool applicatif : **aucun identifiant de déposant ne se passe de l'extérieur**.
    ///
    /// # Errors
    /// Erreur de base, ou utilisateur technique absent (instance non migrée).
    pub async fn nouveau(c: Composants) -> Result<Self, ErreurBase> {
        let depot = identite_depot(&c.pool_application).await?;
        Ok(Self {
            commun: Commun {
                pool: c.pool,
                depot,
                horloge: c.horloge,
                reglages: c.reglages,
            },
            pieces: c.pieces,
            registre: c.registre,
            autorisation: c.autorisation,
        })
    }

    /// L'utilisateur sous lequel ce travailleur dépose (l'utilisateur technique, jamais autre).
    #[must_use]
    pub fn deposant(&self) -> crate::base::IdUtilisateur {
        self.commun.depot
    }

    /// Un passage : les messages échus, un à la fois. Sans analyse active, **rien n'est pris**
    /// (échec fermé : un dépôt externe ne passe jamais hors du bac à sable, ADR 0035).
    ///
    /// # Errors
    /// [`Echec::Fatale`] : droits, rôle, audit, garde de configuration, décision Cedar refusée (le
    /// message en cause est rendu à la file **sans compter** la tentative et n'est **jamais**
    /// abandonné pour elle, y compris après l'écriture d'un objet : l'objet est repris à la clé
    /// déterministe ; le passage s'arrête) ; ou la première erreur propre à un message (classe 22,
    /// `23505`, `23502` : comptée, rendue après le passage des autres). Une panne passagère n'est
    /// jamais rendue ni comptée.
    pub async fn passer(&self) -> Result<Bilan, Echec> {
        let c = &self.commun;
        let mut bilan = Bilan::default();
        let mut premiere: Option<Echec> = None;
        if !self.pieces.analyse_active() {
            return Ok(bilan);
        }
        for _ in 0..c.reglages.lot {
            let mut tx = ouvrir_transaction_courriel(&c.pool)
                .await
                .map_err(|e| depuis_base(&e))?;
            let prises = tx
                .prendre(c.horloge.maintenant(), c.reglages.bail, 1)
                .await
                .map_err(|e| depuis_base(&e))?;
            tx.confirmer().await.map_err(|e| depuis_base(&e))?;
            let Some(prise) = prises.into_iter().next() else {
                break;
            };
            bilan.prises += 1;
            let (id, jeton, tentatives) = (prise.id, prise.prise, prise.tentatives);
            match self.traiter(prise).await {
                Ok(Fin::Termine(code)) => {
                    let mut tx = ouvrir_transaction_courriel(&c.pool)
                        .await
                        .map_err(|e| depuis_base(&e))?;
                    if let Some(code) = code {
                        tx.compter(code, c.horloge.maintenant())
                            .await
                            .map_err(|e| depuis_base(&e))?;
                    }
                    tx.supprimer(id, jeton).await.map_err(|e| depuis_base(&e))?;
                    tx.confirmer().await.map_err(|e| depuis_base(&e))?;
                    bilan.traites += 1;
                }
                Ok(Fin::Reporte(delai)) => {
                    self.reporter(id, jeton, delai, tentatives - 1).await?;
                    bilan.reportes += 1;
                }
                // Panne passagère (connexion, sérialisation, verrou mort, ressources, délai du pool,
                // stockage injoignable) : le message n'y est pour rien. La tentative n'est **pas**
                // comptée : une panne d'une heure, d'un jour, n'abandonne pas le message (la purge
                // borne sa vie par `expire_le`).
                Err(Echec::Transitoire(code)) => {
                    tracing::warn!(
                        target: CIBLE,
                        erreur = code,
                        "traitement d'un courriel reporté"
                    );
                    self.reporter(id, jeton, PAUSE_PANNE_PASSAGERE, tentatives - 1)
                        .await?;
                    bilan.reportes += 1;
                }
                // Erreur propre à ce message (donnée refusée par la base, valeur en double ou
                // absente : classes 22, 23505 et 23502) : comptée comme une tentative, sinon un
                // message empoisonné serait rejoué sans fin jusqu'à son expiration. Au-delà de
                // `tentatives_max`, il est abandonné. L'erreur reste **rendue** (après les autres
                // messages).
                Err(e @ Echec::Fatale(_)) if e.propre_au_message() => {
                    let delai = delai_de_rejeu(tentatives);
                    self.reporter(id, jeton, delai, tentatives).await?;
                    bilan.reportes += 1;
                    premiere.get_or_insert(e);
                }
                // Toute autre erreur fatale (droit refusé, schéma décalé, garde de configuration,
                // audit, rôle, décision Cedar refusée), avant ou après l'écriture d'un objet : rien
                // du message n'est en cause, la tentative n'est **jamais** comptée et le message
                // n'est **jamais** abandonné par le travailleur pour elle (sa vie reste bornée par `expire_le`). Les objets déjà écrits sont repris à la
                // clé déterministe du message (aucun orphelin de plus) ; le passage s'arrête et
                // l'erreur remonte.
                Err(fatale @ Echec::Fatale(_)) => {
                    self.reporter(id, jeton, PAUSE_ERREUR_FATALE, tentatives - 1)
                        .await?;
                    return Err(fatale);
                }
            }
        }
        premiere.map_or(Ok(bilan), Err)
    }

    async fn reporter(
        &self,
        id: Uuid,
        prise: Uuid,
        delai: time::Duration,
        tentatives: i32,
    ) -> Result<(), Echec> {
        let c = &self.commun;
        let mut tx = ouvrir_transaction_courriel(&c.pool)
            .await
            .map_err(|e| depuis_base(&e))?;
        tx.reporter(id, prise, c.horloge.maintenant() + delai, tentatives)
            .await
            .map_err(|e| depuis_base(&e))?;
        tx.confirmer().await.map_err(|e| depuis_base(&e))?;
        Ok(())
    }

    async fn abandonner(&self, p: &Prise, motif: MotifAbandon) -> Result<Fin, Echec> {
        let code = consigner_abandon(
            &self.commun,
            &MessageAbandonne {
                jeton_hache: &p.jeton_hache,
                empreinte: &p.empreinte,
                spf: p.spf,
                dkim: p.dkim,
                dmarc: p.dmarc,
                recu_le: p.recu_le,
                motif,
            },
        )
        .await?;
        Ok(Fin::Termine(code))
    }

    async fn traiter(&self, mut p: Prise) -> Result<Fin, Echec> {
        if p.tentatives > self.commun.reglages.tentatives_max {
            return self.abandonner(&p, MotifAbandon::Tentatives).await;
        }
        // La file ne doit pas avoir altéré le corps depuis la réception.
        if Sha256::digest(&p.corps).as_slice() != p.empreinte.as_slice() {
            return self.abandonner(&p, MotifAbandon::Illisible).await;
        }
        let Some(adresse) = rechercher_adresse(&self.commun.pool, &p.jeton_hache)
            .await
            .map_err(|e| depuis_base(&e))?
        else {
            // Jeton inconnu : le message n'est **jamais lu**, il n'y a aucun dossier où écrire.
            return Ok(Fin::Termine(Some(CodeCompteur::AdresseInconnue)));
        };
        let corps = std::mem::take(&mut p.corps);
        if adresse.vivante {
            self.vivante(&p, &adresse, corps).await
        } else {
            self.revoquee(&p, &adresse).await
        }
    }

    /// Écrit l'objet sous rétention **à la clé déterministe** du message ; si l'objet existe déjà
    /// (tentative précédente interrompue après l'écriture), le **reprend** au lieu de le réécrire :
    /// une reprise ne laisse donc jamais un second objet (au plus un orphelin par pièce, quel que
    /// soit le nombre de reprises). Toute panne du stockage est passagère.
    async fn ecrire_objet(
        &self,
        cle: &CleObjet,
        octets: &[u8],
        empreinte: Empreinte,
        type_piece: TypePiece,
        depose_le: time::OffsetDateTime,
        annees: u16,
    ) -> Result<ObjetEcrit, Echec> {
        let stockage = self.pieces.stockage();
        let retenue = self.pieces.fin_de_retention(depose_le, annees);
        match stockage
            .deposer(ObjetADeposer {
                cle,
                contenu: octets,
                empreinte,
                type_contenu: type_piece.mime_servi(),
                retenir_jusqu_au: retenue,
            })
            .await
        {
            Ok(depot) => Ok(ObjetEcrit {
                cle: cle.clone(),
                version: depot.version,
                retenue,
            }),
            // Refus d'écraser : l'objet de la tentative précédente est là.
            Err(ErreurStockage::Refus(412)) => {
                match stockage.reprendre(cle, octets.len(), retenue).await {
                    Ok(Some(repris)) => Ok(ObjetEcrit {
                        cle: cle.clone(),
                        version: repris.version,
                        retenue: repris.retenue,
                    }),
                    _ => Err(Echec::Transitoire("stockage")),
                }
            }
            Err(_) => Err(Echec::Transitoire("stockage")),
        }
    }

    fn contexte(&self, a: &AdresseTrouvee) -> ContexteTenant {
        ContexteTenant::dossier(
            IdCabinet::depuis_uuid(a.cabinet),
            IdDossier::depuis_uuid(a.dossier),
            self.commun.depot,
        )
    }

    /// Adresse fermée : rien du message n'est lu ni gardé ; une ligne, plafonnée par adresse et par
    /// heure (au-delà, le seul compteur `trace_plafonnee`), sans décision de Cedar (aucun dépôt).
    async fn revoquee(&self, p: &Prise, a: &AdresseTrouvee) -> Result<Fin, Echec> {
        let c = &self.commun;
        let b = |e: ErreurBase| depuis_base(&e);
        let maintenant = micro(c.horloge.maintenant());
        let mut tx = ouvrir_transaction(&c.pool, self.contexte(a))
            .await
            .map_err(b)?;
        let deja = compter_traces(
            &mut tx,
            a.id,
            IssueCourriel::AdresseRevoquee,
            maintenant - time::Duration::HOUR,
        )
        .await
        .map_err(b)?;
        if deja >= c.reglages.plafond_traces_heure {
            tx.annuler().await.map_err(b)?;
            return Ok(Fin::Termine(Some(CodeCompteur::TracePlafonnee)));
        }
        let nouveau = NouveauCourrielRecu {
            id: Uuid::new_v4(),
            adresse: a.id,
            recu_le: micro(p.recu_le),
            issue: IssueCourriel::AdresseRevoquee,
            motif_abandon: None,
            refus: None,
            empreinte: None,
            identifiant_hache: None,
            expediteur: None,
            spf: p.spf,
            dkim: p.dkim,
            dmarc: p.dmarc,
            marque: false,
            deposees: 0,
            ecartees: 0,
        };
        inserer_courriel_recu(&mut tx, &nouveau).await.map_err(b)?;
        let trace = trace_courriel(a.dossier, &nouveau);
        inscrire_traces_courriel(
            &mut tx,
            c.depot,
            ActeurCourriel::Systeme {
                action: "consigner_courriel_revoque",
            },
            maintenant,
            vec![trace],
        )
        .await
        .map_err(b)?;
        tx.confirmer().await.map_err(b)?;
        Ok(Fin::Termine(None))
    }

    /// Décision Cedar du principal `DepotCourriel` : refus par défaut, jamais absorbé.
    fn decider(&self, dossier: &DossierCourriel, a: &AdresseTrouvee) -> Result<Verdict, Echec> {
        let donnee = |_| Echec::Fatale("donnee");
        let v = self.autorisation.verdict_depot_courriel(
            IdDepotCourriel::new(self.commun.depot.uuid()).map_err(donnee)?,
            ActionCourriel::DeposerPieceParCourriel,
            AzDossier::new(dossier.id).map_err(donnee)?,
            AzCabinet::new(dossier.cabinet).map_err(donnee)?,
            AzDossier::new(a.dossier).map_err(donnee)?,
            AzCabinet::new(a.cabinet).map_err(donnee)?,
            a.vivante,
        );
        if v.decision == Decision::Autorise {
            Ok(v)
        } else {
            Err(Echec::Fatale("cedar_refuse"))
        }
    }

    #[allow(clippy::too_many_lines)] // Une transaction, une suite de contrôles ordonnés.
    async fn vivante(
        &self,
        prise: &Prise,
        adr: &AdresseTrouvee,
        corps: Vec<u8>,
    ) -> Result<Fin, Echec> {
        let cx = &self.commun;
        let rg = &cx.reglages;
        let bd = |e: ErreurBase| depuis_base(&e);
        let mut tx = ouvrir_transaction(&cx.pool, self.contexte(adr))
            .await
            .map_err(bd)?;
        let dossier = lire_dossier(&mut tx)
            .await
            .map_err(bd)?
            .ok_or(Echec::Fatale("dossier"))?;
        let verdict = self.decider(&dossier, adr)?;
        if !essayer_verrou_reception(&mut tx).await.map_err(bd)? {
            tx.annuler().await.map_err(bd)?;
            return Ok(Fin::Reporte(ATTENTE_DOSSIER_OCCUPE));
        }
        if deja_recu(&mut tx, adr.id, &prise.empreinte)
            .await
            .map_err(bd)?
        {
            tx.annuler().await.map_err(bd)?;
            return Ok(Fin::Termine(Some(CodeCompteur::Rejeu)));
        }
        let maintenant = micro(cx.horloge.maintenant());
        // Plafonds par adresse et par dossier, **avant** toute analyse.
        let heure = maintenant - time::Duration::HOUR;
        let jour = maintenant - time::Duration::DAY;
        if compter_recus(&mut tx, PerimetrePlafond::Adresse(adr.id), heure)
            .await
            .map_err(bd)?
            >= rg.plafond_adresse_heure
            || compter_recus(&mut tx, PerimetrePlafond::Dossier, jour)
                .await
                .map_err(bd)?
                >= rg.plafond_dossier_jour
        {
            return self.quota(tx, prise, adr, &verdict, None).await;
        }
        // Analyse : hors du fil asynchrone (de l'ordre de 135 ms à la taille maximale).
        let limites = rg.limites;
        let tache = tokio::task::spawn_blocking(move || courriel::analyser(&corps, &limites));
        // Délai maximal : une tâche bloquante ne s'interrompt pas, mais le travailleur ne l'attend
        // pas au-delà ; un message dont l'analyse dépasse le délai est abandonné (`illisible`), jamais
        // rejoué. L'analyseur est borné (de l'ordre de 135 ms à la taille maximale) : la tâche
        // finit seule, sans file qui s'allonge (un seul message est traité à la fois).
        let message = match tokio::time::timeout(rg.delai_analyse, tache).await {
            Ok(Ok(Ok(mess))) => mess,
            Ok(Ok(Err(refus))) => {
                return self
                    .ligne_simple(
                        tx,
                        prise,
                        adr,
                        &verdict,
                        IssueCourriel::RefusAnalyseur,
                        |n| {
                            n.refus = Some(code_refus(refus));
                        },
                    )
                    .await;
            }
            // Panique de la tâche, ou délai dépassé.
            Ok(Err(_)) | Err(_) => {
                tx.annuler().await.map_err(bd)?;
                tracing::error!(
                    target: CIBLE,
                    erreur = "analyse",
                    "analyse d'un courriel interrompue, message abandonné"
                );
                return self.abandonner(prise, MotifAbandon::Illisible).await;
            }
        };
        let expediteur = message.expediteur.as_deref().and_then(expediteur_stockable);
        if let Some(e) = expediteur
            && compter_recus(&mut tx, PerimetrePlafond::Expediteur(e), heure)
                .await
                .map_err(bd)?
                >= rg.plafond_expediteur_heure
        {
            return self.quota(tx, prise, adr, &verdict, Some(e)).await;
        }
        let identifiant = message.identifiant_message.as_deref().map(|i| {
            let mut hach = Sha256::new();
            hach.update(DOMAINE_IDENTIFIANT);
            hach.update(i.as_bytes());
            hach.finalize().to_vec()
        });
        let echec_auth = echec_authentification_expediteur(prise);
        if echec_auth && rg.rejeter_echec_expediteur {
            return self
                .ligne_simple(
                    tx,
                    prise,
                    adr,
                    &verdict,
                    IssueCourriel::VerdictRejete,
                    |n| {
                        n.expediteur = expediteur;
                        n.identifiant_hache = identifiant.as_deref();
                    },
                )
                .await;
        }
        // Décision de chaque partie, avant toute écriture.
        let mut vues: HashMap<[u8; 32], Vec<Uuid>> = HashMap::new();
        let mut parties: Vec<(i32, Partie<'_>)> = Vec::new();
        for pj in &message.pieces {
            let Some(type_piece) = TypePiece::reconnaitre(&pj.octets)
                .filter(|t| matches!(t, TypePiece::Pdf | TypePiece::Jpeg | TypePiece::Png))
            else {
                parties.push((
                    rang(pj.rang)?,
                    Partie::Ecartee {
                        rang: rang(pj.rang)?,
                        nom: nom_stockable(&pj.nom),
                        motif: code_motif(Motif::TypeNonAdmis),
                    },
                ));
                continue;
            };
            let empreinte = Empreinte::calculer(&pj.octets);
            // **Doublons** (ADR 0015 point 3, ADR 0040 : un avertissement, jamais un blocage ;
            // Tryton `document_incoming/document.py:211-219` et Odoo `mail_thread.py:2466-2498`
            // créent une pièce par fichier, sans contrôle d'empreinte) : un fichier joint est
            // **toujours déposé**, et son doublon est **signalé à l'audit** comme le portail
            // (`meme_empreinte_que`), pour les pièces de ce message et celles du
            // registre du courriel. Seules les images **en ligne** (logos, signatures répétés) ne
            // sont pas redéposées.
            let connues: Vec<Uuid> = {
                let mut ids = vues.get(empreinte.octets()).cloned().unwrap_or_default();
                if ids.is_empty() || !pj.en_ligne {
                    ids.extend(
                        pieces_recues_par_courriel(&mut tx, empreinte.octets().as_slice())
                            .await
                            .map_err(bd)?,
                    );
                }
                ids
            };
            let partie = match connues.first() {
                Some(de) if pj.en_ligne => Partie::Doublon {
                    piece: pj,
                    type_piece,
                    empreinte,
                    de: *de,
                },
                _ => {
                    let id = Uuid::new_v4();
                    vues.entry(*empreinte.octets()).or_default().push(id);
                    Partie::Deposer {
                        id,
                        piece: pj,
                        type_piece,
                        empreinte,
                        doublons: connues,
                    }
                }
            };
            parties.push((rang(pj.rang)?, partie));
        }
        for e in &message.ecarts {
            parties.push((
                rang(e.rang)?,
                Partie::Ecartee {
                    rang: rang(e.rang)?,
                    nom: e.nom.as_deref().and_then(nom_stockable),
                    motif: code_motif(e.motif),
                },
            ));
        }
        parties.sort_by_key(|(rg, _)| *rg);
        let deposees = parties
            .iter()
            .filter(|(_, x)| matches!(x, Partie::Deposer { .. }))
            .count();
        let ecartees = parties.len() - deposees;
        let issue = if deposees > 0 {
            IssueCourriel::Depose
        } else {
            IssueCourriel::SansPiece
        };
        // Objets sous rétention (réseau), puis lignes de base.
        let instant = micro(cx.horloge.maintenant());
        // Date de dépôt des pièces : celle de la **réception** du message, identique à chaque
        // reprise (la rétention posée sur l'objet déjà écrit reste donc compatible avec la ligne de
        // `piece`, dont `retenue_jusqu_au >= deposee_le + 10 ans`).
        let depose_le = micro(prise.recu_le);
        let annees = if deposees == 0 {
            0
        } else {
            let propres = lire_propres_courriel(&mut tx, &self.registre)
                .await
                .map_err(bd)?;
            let jour = depose_le
                .to_offset(decalage_du_fuseau(&dossier.fuseau).map_err(bd)?)
                .date();
            ParametresDuDossier::nouveau(&self.registre, &dossier.pays, &propres)
                .retention_des_pieces(jour)
        };
        let nouveau = NouveauCourrielRecu {
            id: Uuid::new_v4(),
            adresse: adr.id,
            recu_le: micro(prise.recu_le),
            issue,
            motif_abandon: None,
            refus: None,
            empreinte: Some(&prise.empreinte),
            identifiant_hache: identifiant.as_deref(),
            expediteur,
            spf: prise.spf,
            dkim: prise.dkim,
            dmarc: prise.dmarc,
            marque: echec_auth,
            deposees: rang(deposees)?,
            ecartees: rang(ecartees)?,
        };
        inserer_courriel_recu(&mut tx, &nouveau).await.map_err(bd)?;
        let mut traces = vec![trace_courriel(adr.dossier, &nouveau)];
        // 1. Tout ce qui ne dépend pas d'un objet : lignes du registre des parties écartées, traces d'audit (les pièces déposées sont connues par leur identifiant, leur
        //    type, leur taille et leur empreinte), **avant** d'écrire le moindre objet : l'objet est
        //    sous verrou de rétention et ne s'efface pas, il ne doit pas précéder un échec que la
        //    base peut déjà donner.
        for (_, partie) in &parties {
            match partie {
                Partie::Deposer {
                    id,
                    piece,
                    type_piece,
                    empreinte,
                    doublons,
                } => {
                    let taille =
                        u64::try_from(piece.octets.len()).map_err(|_| Echec::Fatale("donnee"))?;
                    traces.push(trace_piece(
                        adr.dossier,
                        *id,
                        *type_piece,
                        taille,
                        *empreinte,
                        doublons,
                    ));
                }
                Partie::Doublon { .. } => {}
                Partie::Ecartee {
                    rang: rg2,
                    nom,
                    motif,
                } => {
                    inserer_registre(
                        &mut tx,
                        &LigneRegistre {
                            courriel: nouveau.id,
                            rang: *rg2,
                            verdict: VerdictPiece::Ecartee,
                            motif: Some(motif),
                            nom: nom.as_deref(),
                            empreinte: None,
                            type_contenu: None,
                            taille: None,
                            en_ligne: false,
                            piece: None,
                            doublon_de: None,
                        },
                    )
                    .await
                    .map_err(bd)?;
                }
            }
        }
        inscrire_traces_courriel(
            &mut tx,
            cx.depot,
            ActeurCourriel::Decide {
                action: ActionCourriel::DeposerPieceParCourriel,
                verdict: &verdict,
            },
            instant,
            traces,
        )
        .await
        .map_err(bd)?;
        // 2. Les pièces, une à une : objet sous rétention, puis ligne de la pièce, ligne du
        //    registre, première ligne de traitement et tâche d'analyse (chemin du portail). Seuls
        //    des échecs **entre** l'écriture d'un objet et la validation peuvent laisser un objet
        //    orphelin (sous verrou jusqu'à la fin de la rétention), mais sa clé est déterministe :
        //    chaque reprise le **reprend** au lieu de le réécrire, donc **au plus un orphelin par
        //    pièce**, quel que soit le nombre de reprises.
        for (rg, partie) in &parties {
            let (id, piece, type_piece, empreinte) = match partie {
                Partie::Deposer {
                    id,
                    piece,
                    type_piece,
                    empreinte,
                    ..
                } => (*id, piece, type_piece, empreinte),
                // Après la pièce d'origine quand elle est du même message (clé étrangère, ordre
                // des rangs) : le renvoi se pose ici, jamais avant.
                Partie::Doublon {
                    piece,
                    type_piece,
                    empreinte,
                    de,
                } => {
                    inserer_registre(
                        &mut tx,
                        &LigneRegistre {
                            courriel: nouveau.id,
                            rang: *rg,
                            verdict: VerdictPiece::Doublon,
                            motif: None,
                            nom: nom_stockable(&piece.nom).as_deref(),
                            empreinte: Some(empreinte.octets().as_slice()),
                            type_contenu: Some(type_piece.mime()),
                            taille: Some(
                                i64::try_from(piece.octets.len())
                                    .map_err(|_| Echec::Fatale("donnee"))?,
                            ),
                            en_ligne: piece.en_ligne,
                            piece: None,
                            doublon_de: Some(*de),
                        },
                    )
                    .await
                    .map_err(bd)?;
                    continue;
                }
                Partie::Ecartee { .. } => continue,
            };
            let taille = u64::try_from(piece.octets.len()).map_err(|_| Echec::Fatale("donnee"))?;
            let cle = cle_deterministe(adr, prise, *rg, empreinte);
            let objet = self
                .ecrire_objet(
                    &cle,
                    &piece.octets,
                    *empreinte,
                    *type_piece,
                    depose_le,
                    annees,
                )
                .await?;
            inserer_piece(
                &mut tx,
                &NouvellePiece {
                    id,
                    nature: Nature::Externe,
                    type_piece: *type_piece,
                    taille,
                    empreinte: *empreinte,
                    nom_origine: nom_stockable(&piece.nom),
                    cle: objet.cle,
                    version: objet.version,
                    retenue_jusqu_au: objet.retenue,
                    deposee_le: depose_le,
                    source: SourcePiece::Courriel,
                },
            )
            .await
            .map_err(bd)?;
            inserer_registre(
                &mut tx,
                &LigneRegistre {
                    courriel: nouveau.id,
                    rang: *rg,
                    verdict: VerdictPiece::Deposee,
                    motif: None,
                    nom: nom_stockable(&piece.nom).as_deref(),
                    empreinte: Some(empreinte.octets().as_slice()),
                    type_contenu: Some(type_piece.mime()),
                    taille: Some(i64::try_from(taille).map_err(|_| Echec::Fatale("donnee"))?),
                    en_ligne: piece.en_ligne,
                    piece: Some(id),
                    doublon_de: None,
                },
            )
            .await
            .map_err(bd)?;
            recevoir_piece(&mut tx, id, instant).await.map_err(bd)?;
        }
        tx.confirmer().await.map_err(bd)?;
        Ok(Fin::Termine(None))
    }

    /// Plafond de dépôt atteint : une ligne `quota` (empreinte et verdicts, jamais le corps),
    /// plafonnée par adresse et par heure ; au-delà, le seul compteur `trace_plafonnee`.
    async fn quota(
        &self,
        mut tx: TransactionTenant,
        p: &Prise,
        a: &AdresseTrouvee,
        verdict: &Verdict,
        expediteur: Option<&str>,
    ) -> Result<Fin, Echec> {
        let c = &self.commun;
        let b = |e: ErreurBase| depuis_base(&e);
        let maintenant = micro(c.horloge.maintenant());
        let deja = compter_traces(
            &mut tx,
            a.id,
            IssueCourriel::Quota,
            maintenant - time::Duration::HOUR,
        )
        .await
        .map_err(b)?;
        if deja >= c.reglages.plafond_traces_heure {
            tx.annuler().await.map_err(b)?;
            return Ok(Fin::Termine(Some(CodeCompteur::TracePlafonnee)));
        }
        self.ligne_simple(tx, p, a, verdict, IssueCourriel::Quota, |n| {
            n.expediteur = expediteur;
        })
        .await
    }

    /// Une ligne sans pièce (refus de l'analyseur, verdict rejeté, quota) : `courriel_recu` et son
    /// audit, dans la transaction, puis validation.
    async fn ligne_simple<'x>(
        &self,
        mut tx: TransactionTenant,
        p: &'x Prise,
        a: &AdresseTrouvee,
        verdict: &Verdict,
        issue: IssueCourriel,
        regler: impl FnOnce(&mut NouveauCourrielRecu<'x>),
    ) -> Result<Fin, Echec> {
        let c = &self.commun;
        let b = |e: ErreurBase| depuis_base(&e);
        let mut nouveau = NouveauCourrielRecu {
            id: Uuid::new_v4(),
            adresse: a.id,
            recu_le: micro(p.recu_le),
            issue,
            motif_abandon: None,
            refus: None,
            empreinte: Some(&p.empreinte),
            identifiant_hache: None,
            expediteur: None,
            spf: p.spf,
            dkim: p.dkim,
            dmarc: p.dmarc,
            marque: false,
            deposees: 0,
            ecartees: 0,
        };
        regler(&mut nouveau);
        inserer_courriel_recu(&mut tx, &nouveau).await.map_err(b)?;
        inscrire_traces_courriel(
            &mut tx,
            c.depot,
            ActeurCourriel::Decide {
                action: ActionCourriel::DeposerPieceParCourriel,
                verdict,
            },
            micro(c.horloge.maintenant()),
            vec![trace_courriel(a.dossier, &nouveau)],
        )
        .await
        .map_err(b)?;
        tx.confirmer().await.map_err(b)?;
        Ok(Fin::Termine(None))
    }

    /// Boucle jusqu'à ce que `arret` se termine. Une erreur est journalisée (code seul) et la
    /// boucle continue : le message en cause est déjà rendu à la file.
    pub async fn boucler(&self, arret: impl std::future::Future<Output = ()>) {
        tokio::pin!(arret);
        loop {
            if let Err(e) = self.passer().await {
                tracing::error!(
                    target: CIBLE,
                    erreur = e.code(),
                    "passage du traitement du courriel interrompu"
                );
            }
            tokio::select! {
                () = &mut arret => return,
                () = tokio::time::sleep(self.commun.reglages.periode_traitement) => {}
            }
        }
    }

    /// Supervise la boucle : relancée après un arrêt inattendu (panique).
    pub async fn superviser(&self) {
        loop {
            let boucle = self.clone();
            let mut issue = crate::alertes::AbandonAuDrop(tokio::spawn(async move {
                boucle.boucler(std::future::pending()).await;
            }));
            let _ = (&mut issue.0).await;
            tracing::error!(
                target: CIBLE,
                erreur = "traitement_courriel",
                "boucle de traitement du courriel arrêtée, relance"
            );
            tokio::time::sleep(self.commun.reglages.relance).await;
        }
    }
}

/// Trace d'un courriel reçu : **que des codes, des identifiants et l'empreinte du message** (ni
/// expéditeur, ni identifiant de message, ni objet, ni nom).
fn trace_courriel(dossier: Uuid, n: &NouveauCourrielRecu<'_>) -> Trace {
    let mut t = Trace::new(
        PorteeAudit::Dossier(IdDossier::depuis_uuid(dossier)),
        "courriel",
        n.id,
    );
    t.donnees.push(("issue", n.issue.nom().to_owned()));
    t.donnees.push(("spf", n.spf.nom().to_owned()));
    t.donnees.push(("dkim", n.dkim.nom().to_owned()));
    t.donnees.push(("dmarc", n.dmarc.nom().to_owned()));
    t.donnees
        .push(("marque", if n.marque { "oui" } else { "non" }.to_owned()));
    t.donnees.push(("deposees", n.deposees.to_string()));
    t.donnees.push(("ecartees", n.ecartees.to_string()));
    if let Some(e) = n.empreinte {
        t.donnees.push(("empreinte", hex(e)));
    }
    if let Some(refus) = n.refus {
        t.donnees.push(("refus", refus.to_owned()));
    }
    t
}

/// Trace d'une pièce déposée : type, taille et empreinte (ni nom de fichier ni contenu), comme le
/// dépôt du portail.
fn trace_piece(
    dossier: Uuid,
    id: Uuid,
    type_piece: TypePiece,
    taille: u64,
    empreinte: Empreinte,
    doublons: &[Uuid],
) -> Trace {
    let mut t = Trace::new(
        PorteeAudit::Dossier(IdDossier::depuis_uuid(dossier)),
        "piece",
        id,
    );
    t.champs
        .push(("type", None, Some(type_piece.mime().to_owned())));
    t.champs.push(("taille", None, Some(taille.to_string())));
    t.champs
        .push(("empreinte", None, Some(empreinte.to_string())));
    t.donnees.push(("source", "courriel".to_owned()));
    // Les pièces de même empreinte, par identifiant (le portail trace `doublon_confirme_de` après
    // une **confirmation** humaine ; ici personne ne confirme : la pièce est déposée quand même,
    // ADR 0040, un avertissement jamais un blocage, d'où un autre nom).
    if !doublons.is_empty() {
        t.donnees.push((
            "meme_empreinte_que",
            doublons
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::nom_stockable;

    #[test]
    fn un_nom_hostile_est_assaini_au_dela_du_minimum() {
        // U+2028, U+2029 (séparateurs), U+202E (bidirectionnel), U+0085 (contrôle C1), U+200B
        // (largeur nulle), U+00A0 (insécable), U+E000 (usage privé), U+0378 (non attribué).
        let nom = nom_stockable(
            "a\u{2028}b\u{2029}c\u{202E}d\u{85}e\u{200B}f\u{A0}g\u{E000}h\u{378}i.pdf",
        )
        .expect("un nom");
        assert_eq!(nom, "a_b_c_d_e_f_g_h_i.pdf");
        assert!(
            nom.chars()
                .all(|c| c == ' ' || c.is_ascii_graphic() || c.is_alphanumeric())
        );
        // Lettres et chiffres Unicode conservés ; coupe à 255 octets sur une frontière.
        assert_eq!(
            nom_stockable("relevé 2026.pdf").as_deref(),
            Some("relevé 2026.pdf")
        );
        let long = nom_stockable(&"é".repeat(300)).expect("un nom");
        assert!(long.len() <= 255 && long.chars().all(|c| c == 'é'));
        assert_eq!(nom_stockable(""), None);
    }
}
