//! État de rapprochement à une date, figement et lecture des états figés (L3-23, PR 13b ; ADR
//! 0034 point 9, amendements des 2026-11-27 et 2026-11-28, précisions de la PR 13b ; spec §9.5,
//! §15.1, §20).
//!
//! # Calcul (`compta_core::rapprochement::RegistrePointage::etat`)
//! Registre du compte de trésorerie **de l'instant** : lignes de relevé datées au plus tard D,
//! lignes d'écriture validées du compte datées au plus tard D **confiées au registre**, pointages
//! (rompus compris) qui les citent ; un pointage compte à D s'il n'est pas rompu et que toutes
//! ses lignes sont datées au plus tard D (amendement du 2026-11-27).
//! - **Ouverture du relevé** : solde de début du **premier relevé** du compte (celui dont la
//!   première ligne est la plus ancienne), déclaré ou lu ; inconnu : 0, avertissement
//!   `ouverture_releve_inconnue`. Sans relevé : avertissement `aucun_releve`.
//! - **Départ** : date de la première ligne du premier relevé. Lignes d'écriture confiées au
//!   registre : celles datées du départ ou après, hors journal d'à-nouveaux, et toute ligne citée
//!   par un pointage non rompu (un élément en transit au départ, pointé ensuite). Les autres
//!   (à-nouveaux, lignes antérieures au départ non pointées) forment l'**ouverture comptable** :
//!   le premier relevé les reprend dans son solde de début (*choix Sigma* : aucun moteur n'a
//!   d'état de rapprochement ; l'écriture d'à-nouveaux reprend un solde sans pouvoir se pointer,
//!   documentation de `compta_core::rapprochement::etat`).
//! - **Solde comptable** : ouverture comptable plus les lignes du registre datées au plus tard D,
//!   soit toutes les lignes validées du compte datées au plus tard D (ADR 0034 point 9, comme
//!   `base::tresorerie::soldes`).
//! - L'**écart** égale `ouverture comptable − ouverture du relevé` ; l'écart nul signifie « les
//!   ouvertures concordent et chaque suspens est listé » : la réponse rend `ecart_nul` **et** les
//!   listes de suspens. Écart non nul : avertissement `ouvertures_discordantes` (aucun suspens ne
//!   l'explique ; issue : importer le relevé antérieur, ADR 0034, précision du 2026-11-30).
//! - À-nouveaux ou lignes d'un exercice antérieur dans l'ouverture comptable : avertissement
//!   `a_nouveaux_presents` (le solde cumulé depuis l'origine peut les compter deux fois : limite
//!   connue avant L6).
//! - **Bornes** : le calcul ne lit que les imports de rang au plus `rang_imports` et les écritures
//!   de rang de chaîne au plus `rang_chaine`, lus d'abord ; l'état figé est un **instantané** de
//!   son instant (`calcule_le`), non une promesse de rejeu.
//!
//! # Figement (`FigerRapprochement` : administrateur et valideur)
//! Compte de trésorerie `FOR SHARE` (rang 3), compteur de pointage `FOR UPDATE` (rang 8, ADR 0032
//! point 8) : aucun pointage, rupture ni import ne change le registre pendant le calcul. L'état est
//! sérialisé sous la forme canonique `etat-rapprochement-v1` (`docs/integrite/`), stocké comme
//! **pièce interne** (WORM, empreinte SHA-256) et inscrit en **ajout seul** (`0585`) ; il
//! mentionne la qualité des relevés, « importé, non certifié » (D3). Toute date au plus tard le
//! jour du dossier est admise (fin de mois, clôture ou autre) ; un nouveau figement pour la même
//! date s'ajoute. **Aucun verrou des pointages après figement** (B3) : la rupture d'un pointage
//! pris dans un état figé avertit (`pointage_fige`, [`super::rompre`]).
//!
//! # Audit (ADR 0034 point 11)
//! Sans valeur : identifiants (état, compte de trésorerie, pièce), date, rang du registre,
//! nombres de suspens, drapeau `ecart_nul`, codes d'avertissement ; jamais un montant ni un
//! libellé.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::DeviseTenue;
use compta_core::rapprochement::{EtatRapprochement, IdLigneEcriture, IdLigneReleve, Ouverture};
use integrite::Empreinte;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use super::{
    Charge, VueAlerte, alertes, charger, compte_du_chemin, conflit, corps, decimal, donnee,
    jour_du_dossier, page, rang_u64, sans_parametres, texte, validation,
};
use crate::base::audit::PorteeAudit;
use crate::base::lettrage::{LigneLue, RefLigne};
use crate::base::rapprochement::{self as base, etat as base_etat};
use crate::base::releves::import::verrouiller_compte_tresorerie;
use crate::base::tresorerie::CompteTresorerieLu;
use crate::base::{TransactionTenant, ouvrir_transaction_lecture};
use crate::pieces::etat_rapprochement::{
    ContenuEtat, EtatFige, QUALITE_RELEVE, SourceOuverture, SuspensComptableFige, SuspensReleveFige,
};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, MotifValidation};
use crate::serveur::pipeline::DossierAutorise;
use crate::serveur::routes::{Requete, Resultat};

/// État calculé, avec ce qu'il faut pour le rendre et le figer.
struct Calcul {
    etat: EtatRapprochement,
    charge: Charge,
    /// Bornes lues : dernier rang d'import du compte, dernier rang de la chaîne des écritures.
    rang_imports: i64,
    rang_chaine: i64,
    depart: Option<Date>,
    source: SourceOuverture,
    releves: Vec<Empreinte>,
    avertissements: Vec<&'static str>,
}

impl Calcul {
    fn uuid_releve(&self) -> BTreeMap<IdLigneReleve, Uuid> {
        self.charge
            .releve
            .iter()
            .map(|(u, (id, _))| (*id, *u))
            .collect()
    }

    fn ref_ecriture(&self) -> BTreeMap<IdLigneEcriture, RefLigne> {
        self.charge
            .ecritures
            .iter()
            .map(|(r, (id, _))| (*id, *r))
            .collect()
    }
}

/// Bornes de lecture : `max` lignes au plus de chaque côté (réglage d'instance), sinon 409.
fn borne(max: usize) -> Result<i64, ErreurApi> {
    i64::try_from(max.saturating_add(1)).map_err(|_| donnee())
}

/// Calcule l'état du compte à la date `date` sur ce qui est visible de `tx` (instantané, ou
/// compteur verrouillé), borné par les rangs d'import et de chaîne lus d'abord.
async fn calculer(
    tx: &mut TransactionTenant,
    tenue: DeviseTenue,
    compte: &CompteTresorerieLu,
    date: Date,
    max: usize,
) -> Result<Calcul, ErreurApi> {
    let (rang_imports, rang_chaine) = base_etat::bornes(tx, compte.id).await?;
    let premier = base_etat::premier_releve(tx, compte.id, rang_imports).await?;
    let depart = premier.as_ref().map(|p| p.depart);
    let lues_r =
        base_etat::lignes_releve_au(tx, compte.id, date, rang_imports, borne(max)?).await?;
    let lues_e = base_etat::lignes_comptables_au(
        tx,
        &compte.compte,
        (date, depart, rang_chaine),
        borne(max)?,
    )
    .await?;
    if lues_r.len() > max || lues_e.len() > max {
        return Err(conflit(MotifConflit::EtatRapprochementTropVolumineux));
    }
    let initiales: BTreeSet<RefLigne> = lues_e.iter().map(LigneLue::reference).collect();
    let hors = base_etat::hors_registre(tx, &compte.compte, (date, depart, rang_chaine)).await?;
    let releves = base_etat::empreintes_releves_au(tx, compte.id, date, rang_imports)
        .await?
        .into_iter()
        .map(|o| {
            <[u8; 32]>::try_from(o.as_slice())
                .map(Empreinte::depuis_octets)
                .map_err(|_| donnee())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let charge = charger(tx, tenue, compte, lues_r, lues_e).await?;

    // Lignes ajoutées au registre par `charger` (citées seulement par des pointages rompus) et
    // datées au plus tard D : elles sont dans le solde hors registre, qu'elles quittent. Une
    // table des identifiants, bâtie une fois (le registre peut compter 50 000 lignes, sous le
    // verrou du compteur).
    let refs: BTreeMap<IdLigneEcriture, RefLigne> = charge
        .ecritures
        .iter()
        .map(|(r, (id, _))| (*id, *r))
        .collect();
    let mut ajoutees = Decimal::ZERO;
    for l in charge.registre.lignes_comptables() {
        let r = refs.get(&l.id()).ok_or_else(donnee)?;
        if l.date() <= date && !initiales.contains(r) {
            ajoutees = ajoutees.checked_add(l.montant()).ok_or_else(donnee)?;
        }
    }
    let ouverture_comptable = decimal(&hors.solde)?
        .checked_sub(ajoutees)
        .ok_or_else(donnee)?;
    let mut avertissements = Vec::new();
    let (ouverture_releve, source) = match &premier {
        None => {
            avertissements.push("aucun_releve");
            (Decimal::ZERO, SourceOuverture::Inconnu)
        }
        Some(p) => match (p.solde_debut.as_deref(), p.source.as_deref()) {
            (Some(s), Some("declares")) => (decimal(s)?, SourceOuverture::Declare),
            (Some(s), Some("lus")) => (decimal(s)?, SourceOuverture::Lu),
            (None, None) => {
                avertissements.push("ouverture_releve_inconnue");
                (Decimal::ZERO, SourceOuverture::Inconnu)
            }
            _ => return Err(donnee()),
        },
    };
    // À-nouveaux ou lignes d'un exercice antérieur dans l'ouverture comptable : le solde cumulé
    // depuis l'origine peut les compter deux fois (limite connue avant L6, ADR 0034).
    if hors.a_nouveaux || hors.exercice_anterieur {
        avertissements.push("a_nouveaux_presents");
    }
    let etat = charge
        .registre
        .etat(
            date,
            Ouverture::nouvelle(ouverture_releve, ouverture_comptable),
        )
        .map_err(|_| donnee())?;
    // Écart non nul : les ouvertures ne concordent pas, aucun suspens ne l'explique (identité du
    // rapprochement) ; la clôture le refusera (spec §15.1).
    if !etat.ecart_nul() {
        avertissements.push("ouvertures_discordantes");
    }
    avertissements.sort_unstable();
    Ok(Calcul {
        etat,
        charge,
        rang_imports,
        rang_chaine,
        depart,
        source,
        releves,
        avertissements,
    })
}

// --- Vues ---------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueSuspensReleve {
    ligne: String,
    date: String,
    libelle: String,
    reference: Option<String>,
    montant: String,
    non_pointe: String,
    /// Un texte du fichier n'est jamais rendu sans ses alertes.
    alertes: Vec<VueAlerte>,
}

#[derive(Debug, Serialize)]
struct VueSuspensComptable {
    ecriture: String,
    position: i16,
    numero: String,
    date: String,
    montant: String,
    non_pointe: String,
}

#[derive(Debug, Serialize)]
struct VueOuverture {
    releve: String,
    /// `declare`, `lu` ou `inconnu`.
    releve_source: &'static str,
    comptable: String,
}

#[derive(Debug, Serialize)]
struct VueEtat {
    compte_tresorerie: String,
    compte: String,
    devise: String,
    date: String,
    depart: Option<String>,
    rang_registre: i64,
    /// Dernier rang d'import du compte lu par le calcul.
    rang_imports: i64,
    /// Dernier rang de la chaîne des écritures validées lu par le calcul.
    rang_chaine: i64,
    ouverture: VueOuverture,
    solde_releve: String,
    solde_comptable: String,
    non_pointe_releve: String,
    non_pointe_comptable: String,
    ecart: String,
    /// Écart nul : les ouvertures concordent et chaque suspens est listé (à lire avec les
    /// listes, ADR 0034, amendement du 2026-11-27).
    ecart_nul: bool,
    /// Empreintes des fichiers de relevé pris en compte.
    releves: Vec<String>,
    /// Qualité des relevés (D3) : importés, non certifiés.
    qualite_releve: &'static str,
    suspens_releve: Vec<VueSuspensReleve>,
    suspens_comptable: Vec<VueSuspensComptable>,
    avertissements: Vec<&'static str>,
}

fn vue_etat(c: &Calcul, compte: &CompteTresorerieLu, rang: i64) -> Result<VueEtat, ErreurApi> {
    let e = &c.etat;
    let (par_r, par_e) = (c.uuid_releve(), c.ref_ecriture());
    let suspens_releve = e
        .releve_non_pointees()
        .iter()
        .map(|s| {
            let u = par_r.get(&s.ligne().id()).ok_or_else(donnee)?;
            let (_, l) = c.charge.releve.get(u).ok_or_else(donnee)?;
            Ok(VueSuspensReleve {
                ligne: u.to_string(),
                date: interne::date(l.date),
                libelle: l.libelle.clone(),
                reference: l.reference.clone(),
                montant: texte(s.ligne().montant()),
                non_pointe: texte(s.non_pointe()),
                alertes: alertes(&l.alertes),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    let suspens_comptable = e
        .comptables_non_pointees()
        .iter()
        .map(|s| {
            let r = par_e.get(&s.ligne().id()).ok_or_else(donnee)?;
            let (_, l) = c.charge.ecritures.get(r).ok_or_else(donnee)?;
            Ok(VueSuspensComptable {
                ecriture: r.0.to_string(),
                position: r.1,
                numero: l.numero.clone(),
                date: interne::date(l.date),
                montant: texte(s.ligne().montant()),
                non_pointe: texte(s.non_pointe()),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    Ok(VueEtat {
        compte_tresorerie: compte.id.to_string(),
        compte: compte.compte.clone(),
        devise: compte.devise.clone(),
        date: interne::date(e.date()),
        depart: c.depart.map(interne::date),
        rang_registre: rang,
        rang_imports: c.rang_imports,
        rang_chaine: c.rang_chaine,
        ouverture: VueOuverture {
            releve: texte(e.ouverture().releve()),
            releve_source: c.source.nom(),
            comptable: texte(e.ouverture().comptable()),
        },
        solde_releve: texte(e.solde_releve()),
        solde_comptable: texte(e.solde_comptable()),
        non_pointe_releve: texte(e.total_releve_non_pointees()),
        non_pointe_comptable: texte(e.total_comptables_non_pointees()),
        ecart: texte(e.ecart()),
        ecart_nul: e.ecart_nul(),
        releves: c.releves.iter().map(ToString::to_string).collect(),
        qualite_releve: QUALITE_RELEVE,
        suspens_releve,
        suspens_comptable,
        avertissements: c.avertissements.clone(),
    })
}

/// Date `AAAA-MM-JJ` d'un paramètre ou d'un corps ; illisible : 400.
fn date_lue(t: &str) -> Result<Date, ErreurApi> {
    interne::lire_date(t).map_err(|_| ErreurApi::RequeteInvalide)
}

// --- État à une date (lecture) -----------------------------------------------------------------

/// `GET …/comptes/{compte_tresorerie}/etat?date=AAAA-MM-JJ` (défaut : le jour du dossier).
/// Lecture dans un **instantané unique** (registre, lignes et soldes du même instant).
pub(super) async fn etat_a_date(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let mut date = None;
    for paire in requete
        .parametres
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        match paire.split_once('=') {
            Some(("date", v)) if date.is_none() => date = Some(date_lue(v)?),
            _ => return Err(ErreurApi::RequeteInvalide),
        }
    }
    let tenue = dossier.contexte().tenue()?;
    let compte = compte_du_chemin(tx, requete).await?;
    let date = match date {
        Some(d) => d,
        None => jour_du_dossier(dossier, requete)?,
    };
    let mut instantane = ouvrir_transaction_lecture(requete.pool, *tx.contexte()).await?;
    let rang = base_etat::dernier_rang(&mut instantane, compte.id).await?;
    let calcul = calculer(
        &mut instantane,
        tenue,
        &compte,
        date,
        requete.rapprochement.etat_lignes_max,
    )
    .await?;
    let vue = vue_etat(&calcul, &compte, rang)?;
    drop(instantane);
    Ok(Resultat::lecture(Json(vue).into_response()))
}

// --- Figement -----------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsFigement {
    date: String,
}

#[derive(Debug, Serialize)]
struct VueFigement {
    id: String,
    piece: String,
    /// SHA-256 de la pièce `etat-rapprochement-v1`.
    empreinte: String,
    /// Instant UTC du calcul et du figement (`calcule_le` de la pièce).
    calcule_le: String,
    #[serde(flatten)]
    etat: VueEtat,
}

/// Contenu canonique de l'état calculé.
fn contenu(
    c: &Calcul,
    dossier: &DossierAutorise,
    tx: &TransactionTenant,
    compte: &CompteTresorerieLu,
    rang: i64,
    calcule_le: time::OffsetDateTime,
) -> Result<EtatFige, ErreurApi> {
    let e = &c.etat;
    let (par_r, par_e) = (c.uuid_releve(), c.ref_ecriture());
    let suspens_releve = e
        .releve_non_pointees()
        .iter()
        .map(|s| {
            Ok(SuspensReleveFige {
                ligne: *par_r.get(&s.ligne().id()).ok_or_else(donnee)?,
                date: s.ligne().date(),
                montant: s.ligne().montant(),
                non_pointe: s.non_pointe(),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    let mut suspens_comptable = e
        .comptables_non_pointees()
        .iter()
        .map(|s| {
            let r = par_e.get(&s.ligne().id()).ok_or_else(donnee)?;
            Ok(SuspensComptableFige {
                ecriture: r.0,
                position: u16::try_from(r.1).map_err(|_| donnee())?,
                date: s.ligne().date(),
                montant: s.ligne().montant(),
                non_pointe: s.non_pointe(),
            })
        })
        .collect::<Result<Vec<_>, ErreurApi>>()?;
    // `compta-core` trie par (date, rang de chaîne, position) ; le format, par (date, écriture,
    // position) : identifiants stables, indépendants de la chaîne.
    suspens_comptable.sort_by_key(|s| (s.date, s.ecriture, s.position));
    let avertissements: Vec<String> = c.avertissements.iter().map(|a| (*a).to_owned()).collect();
    let contexte = tx.contexte();
    EtatFige::new(ContenuEtat {
        cabinet: contexte.id_cabinet().uuid(),
        dossier: dossier.id().uuid(),
        compte_tresorerie: compte.id,
        compte: compte.compte.clone(),
        devise: compte.devise.clone(),
        date: e.date(),
        depart: c.depart,
        rang_registre: rang_u64(rang)?,
        rang_imports: rang_u64(c.rang_imports)?,
        rang_chaine: rang_u64(c.rang_chaine)?,
        auteur: contexte.id_utilisateur().uuid(),
        calcule_le,
        ouverture_releve: e.ouverture().releve(),
        source_ouverture: c.source,
        ouverture_comptable: e.ouverture().comptable(),
        solde_releve: e.solde_releve(),
        solde_comptable: e.solde_comptable(),
        non_pointe_releve: e.total_releve_non_pointees(),
        non_pointe_comptable: e.total_comptables_non_pointees(),
        ecart: e.ecart(),
        releves: c.releves.clone(),
        suspens_releve,
        suspens_comptable,
        avertissements,
    })
    // Un état que le format refuse vient d'une donnée incohérente (identité violée…).
    .map_err(|_| donnee())
}

/// Instant tronqué à la microseconde (forme canonique).
fn a_la_microseconde(i: time::OffsetDateTime) -> Result<time::OffsetDateTime, ErreurApi> {
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .map_err(|_| donnee())
}

/// `POST …/comptes/{compte_tresorerie}/etats` `{"date": "AAAA-MM-JJ"}`.
#[allow(clippy::too_many_lines)]
pub(super) async fn figer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let c: CorpsFigement = corps(requete.corps)?;
    let date = date_lue(&c.date)?;
    let tenue = dossier.contexte().tenue()?;
    let compte = compte_du_chemin(tx, requete).await?;

    // Verrous : compte de trésorerie `FOR SHARE` (rang 3), compteur de pointage (rang 8).
    verrouiller_compte_tresorerie(tx, compte.id)
        .await?
        .ok_or_else(donnee)?;
    let rang = base::verrouiller_compteur(tx, compte.id).await?;
    // Date après le jour du dossier : refusée (choix Sigma, sans source moteur : aucun moteur n'a
    // d'état figé ; un instantané daté d'un jour à venir ne prouverait rien).
    if date > jour_du_dossier(dossier, requete)? {
        return Err(validation(MotifValidation::EtatRapprochementDateFuture));
    }
    let calcul = calculer(
        tx,
        tenue,
        &compte,
        date,
        requete.rapprochement.etat_lignes_max,
    )
    .await?;
    let instant = a_la_microseconde(requete.horloge.maintenant())?;
    let fige = contenu(&calcul, dossier, tx, &compte, rang, instant)?;
    let texte_fige = fige.serialiser();
    let (piece, trace_piece) = super::super::pieces::creer_piece_interne(
        tx,
        dossier,
        requete,
        &texte_fige,
        format!("etat-rapprochement-{}.txt", interne::date(date)),
        "État de rapprochement".to_owned(),
    )
    .await?;

    let id = Uuid::new_v4();
    let f = fige.contenu();
    let montants = [
        texte(f.ouverture_releve),
        texte(f.ouverture_comptable),
        texte(f.solde_releve),
        texte(f.solde_comptable),
        texte(f.non_pointe_releve),
        texte(f.non_pointe_comptable),
        texte(f.ecart),
    ];
    let nombre = |n: usize| i32::try_from(n).map_err(|_| donnee());
    let suspens = (
        nombre(f.suspens_releve.len())?,
        nombre(f.suspens_comptable.len())?,
    );
    base_etat::inserer_etat(
        tx,
        &base_etat::NouvelEtat {
            id,
            compte_tresorerie_id: compte.id,
            date,
            rang_registre: rang,
            rang_imports: calcul.rang_imports,
            rang_chaine: calcul.rang_chaine,
            ouverture: (&montants[0], &montants[1]),
            soldes: (&montants[2], &montants[3]),
            non_pointe: (&montants[4], &montants[5]),
            ecart: &montants[6],
            suspens,
            piece: piece.id,
            instant,
        },
    )
    .await?;

    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "etat_rapprochement", id);
    trace
        .donnees
        .push(("compte_tresorerie", compte.id.to_string()));
    trace.donnees.push(("date", interne::date(date)));
    trace.donnees.push(("rang_registre", rang.to_string()));
    trace.donnees.push(("piece", piece.id.to_string()));
    trace
        .donnees
        .push(("empreinte", piece.empreinte.to_string()));
    trace
        .donnees
        .push(("ecart_nul", fige.ecart_nul().to_string()));
    trace
        .donnees
        .push(("suspens_releve", f.suspens_releve.len().to_string()));
    trace
        .donnees
        .push(("suspens_comptable", f.suspens_comptable.len().to_string()));
    if !f.avertissements.is_empty() {
        trace
            .donnees
            .push(("avertissements", f.avertissements.join(",")));
    }
    let vue = VueFigement {
        id: id.to_string(),
        piece: piece.id.to_string(),
        empreinte: piece.empreinte.to_string(),
        calcule_le: interne::instant(instant),
        etat: vue_etat(&calcul, &compte, rang)?,
    };
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue)).into_response(),
        traces: vec![trace_piece, trace],
    })
}

// --- Lecture des états figés -------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueEtatFige {
    id: String,
    date: String,
    rang_registre: i64,
    rang_imports: i64,
    rang_chaine: i64,
    ouverture_releve: String,
    ouverture_comptable: String,
    solde_releve: String,
    solde_comptable: String,
    non_pointe_releve: String,
    non_pointe_comptable: String,
    ecart: String,
    ecart_nul: bool,
    suspens_releve: i32,
    suspens_comptable: i32,
    /// Pièce interne `etat-rapprochement-v1` (téléchargeable par la route des pièces) : elle fait
    /// foi.
    piece: String,
    empreinte: String,
    fige_par: String,
    fige_le: String,
}

#[derive(Debug, Serialize)]
struct VueEtatsFiges {
    compte_tresorerie: String,
    etats: Vec<VueEtatFige>,
    /// Curseur de la page suivante (`apres=<date>_<id>`), absent sur la dernière page.
    suivant: Option<String>,
}

/// `GET …/comptes/{compte_tresorerie}/etats?apres=<date>_<id>&limite=n` : états figés, dates
/// décroissantes.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let r = requete.rapprochement;
    let (apres, limite) = page(requete.parametres, r.etats_par_defaut, r.etats_max)?;
    let apres = super::curseur_suggestions(apres)?;
    let compte = compte_du_chemin(tx, requete).await?;
    let mut lus = base_etat::etats(
        tx,
        compte.id,
        apres,
        i64::try_from(limite + 1).map_err(|_| donnee())?,
    )
    .await?;
    let suite = lus.len() > limite;
    lus.truncate(limite);
    let suivant = if suite {
        lus.last()
            .map(|e| format!("{}_{}", interne::date(e.date), e.id))
    } else {
        None
    };
    let etats = lus
        .into_iter()
        .map(|e| {
            Ok(VueEtatFige {
                id: e.id.to_string(),
                date: interne::date(e.date),
                rang_registre: e.rang_registre,
                rang_imports: e.rang_imports,
                rang_chaine: e.rang_chaine,
                ecart_nul: decimal(&e.ecart)?.is_zero(),
                ouverture_releve: e.ouverture.0,
                ouverture_comptable: e.ouverture.1,
                solde_releve: e.soldes.0,
                solde_comptable: e.soldes.1,
                non_pointe_releve: e.non_pointe.0,
                non_pointe_comptable: e.non_pointe.1,
                ecart: e.ecart,
                suspens_releve: e.suspens.0,
                suspens_comptable: e.suspens.1,
                piece: e.piece.to_string(),
                empreinte: e.empreinte,
                fige_par: e.fige_par.to_string(),
                fige_le: interne::instant(e.fige_le),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    Ok(Resultat::lecture(
        Json(VueEtatsFiges {
            compte_tresorerie: compte.id.to_string(),
            etats,
            suivant,
        })
        .into_response(),
    ))
}
