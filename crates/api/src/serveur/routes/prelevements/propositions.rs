//! Reconnaissance, contrôle et proposition de brouillon d'un paiement soumis à prélèvement
//! (L3-24 ; ADR 0034 point 10, décision B5 ; règle absolue 6).
//!
//! # Reconnaissance (par règle)
//! Une ligne de relevé est **reconnue** quand la **première règle de suggestion active** qui lui
//! correspond (même ordre et mêmes critères que les propositions de relevé, PR 12b : Tryton
//! `account_statement_rule/account.py:46-57`) porte un **paramétrage de prélèvement actif**
//! ([`super::regles`]). Aucun libellé d'opérateur n'est écrit dans le code (plan L3, P1, C7).
//!
//! # Aperçu (`GET …/prelevements/imports/{import}/reconnaissance`, lecture)
//! Lignes de l'import, paginées (`apres=<ligne du fichier>`, `limite=` 1 à 100) : pour chaque
//! ligne reconnue, la règle, la version du paramétrage et le **montant attendu** de chaque
//! prélèvement à la date de la ligne ([`super::controle`]). Aucune écriture.
//!
//! # Proposition (`POST …/prelevements/imports/{import}/propositions`, `ProposerPrelevement`)
//! Corps facultatif `{"operations":[{"paiement":"<ligne>","prelevements":[{"code":"…",
//! "ligne":"<ligne>"}],"frais":["<ligne>"]}]}` : une **opération** = une ligne de paiement
//! reconnue et les lignes **du même relevé** que l'utilisateur lui rattache (prélèvement retenu
//! par l'opérateur, taxe, frais), `propositions_max` opérations au plus. Sans corps : chaque ligne
//! reconnue sans proposition en cours, seule (aucune ligne rattachée : le contrôle signale alors
//! le prélèvement attendu et non lu). Chaque opération donne un **brouillon** (jamais une écriture
//! validée), créé par la fonction partagée de la saisie (**mêmes contrôles** que la saisie), avec
//! le relevé comme **pièce principale** (AUDCIF art. 17), à la date du paiement, dans le journal
//! du compte de trésorerie :
//! - trésorerie : la **somme** des lignes de l'opération (le **net reçu**), au débit si elle est
//!   positive ;
//! - contrepartie du paiement : compte, tiers et libellé de la règle, pour le montant du paiement ;
//! - chaque ligne de prélèvement : compte désigné du **rôle** que le paramétrage donne à ce code
//!   (`charge_prelevement` ou `dette_collectee`), pour le montant **lu** ;
//! - chaque ligne de frais : compte des frais du paramétrage, pour le montant lu.
//!
//! Chaque ligne du brouillon reprend un montant **du relevé** : rien n'est recalculé (ADR 0034
//! point 10). Le **contrôle** de chaque prélèvement du paramétrage (montant attendu à la date de
//! l'opération, version des paramètres fiscaux enregistrée, ADR 0030 ; lu ; écart) est inscrit
//! avec la proposition et rendu ; un écart **n'empêche rien**.
//!
//! **Comptes non désignés** : tant que le rôle d'une ligne de prélèvement rattachée à une
//! opération à proposer n'a pas de compte désigné, l'appel entier est refusé avant toute écriture
//! (409 `prelevement_compte_non_designe`) : aucun compte par défaut n'existe (règle absolue 9 ;
//! B5). Une opération sans ligne de prélèvement n'utilise aucun compte de rôle : rien n'est exigé.
//!
//! Opération ignorée sans refus (`ignorees`, avec un code) : paiement non reconnu
//! (`non_reconnue`), ligne déjà proposée (`deja_proposee`, partagée avec les propositions de
//! relevé : une ligne n'a qu'un brouillon en cours), montant nul, devise lue différente, code de
//! prélèvement absent du paramétrage (`code_hors_regle`), lignes de dates différentes
//! (`dates_differentes` : un brouillon n'a qu'une date), frais sans compte de frais
//! (`compte_frais_non_designe`), net nul, refus de la saisie (code du refus). Aucune opération
//! proposée : 409 `prelevement_aucune_proposition` avec la liste.
//!
//! Verrous, dans l'ordre de l'ADR 0032 point 8 et comme les propositions de relevé : calendrier
//! des dates (rang 1), compte de trésorerie (rang 3, `FOR SHARE` ; archivé : 409
//! `compte_tresorerie_archive`), pièce du relevé (rang 4, `FOR SHARE` ; écartée : 409
//! `piece_ecartee`), compteur de pointage du compte (rang 8, `FOR UPDATE` : une ligne ne reçoit
//! pas deux brouillons en cours, ni par deux appels concurrents ni par les deux modules).
//!
//! # Liste (`GET …/prelevements/propositions[?import=&apres=&limite=]`, lecture)
//! Propositions du dossier, plus récentes d'abord, avec leurs lignes, leurs contrôles et l'état
//! du brouillon (`brouillon`, `validee`, `abandonnee`).

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use compta_core::DeviseTenue;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use super::controle::{self, Controle, Entree, Statut};
use super::regles::{Parametrage, parametrage_stocke};
use super::{donnee, entier, instant};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{PieceALier, verrouiller_date, verrouiller_piece};
use crate::base::organisation::lire_contexte_du_dossier;
use crate::base::prelevements::{self as base, ControleAInscrire, LigneOperation};
use crate::base::releves::import::{self as releves, LigneLue};
use crate::base::releves::lire_depot;
use crate::base::tresorerie::{self, CompteTresorerieLu};
use crate::parametres_fiscaux::{ParametresDuDossier, lire_propres};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CorpsUniforme, ErreurApi, MotifConflit, MotifReleve};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::{parametres, valeur};
use crate::serveur::routes::releves::propositions::libelle_court;
use crate::serveur::routes::releves::regles::{
    LigneRegardee, Regle, montant, premiere, regles_actives, texte_montant,
};
use crate::serveur::routes::{Requete, Resultat};

/// Lignes rattachées à une opération (prélèvements, frais), au plus pour chacune des deux listes.
const RATTACHEES_MAX: usize = 8;
/// Page de l'aperçu et de la liste, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 100;
const PAGE_MAX: u64 = 100;

// --- Reconnaissance ----------------------------------------------------------------------------

/// Règles actives et paramétrages actifs du dossier.
struct Reconnaissance {
    regles: Vec<Regle>,
    parametrages: BTreeMap<Uuid, (i32, Parametrage)>,
}

/// Paiement reconnu : la règle et le paramétrage.
struct Reconnu<'a> {
    regle: &'a Regle,
    version: i32,
    parametrage: &'a Parametrage,
}

impl Reconnaissance {
    async fn charger(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Self, ErreurApi> {
        let regles = regles_actives(tx, requete).await?;
        let socle = requete.registre_fiscal()?.socle();
        let mut parametrages = BTreeMap::new();
        for p in base::lister_parametrages(tx, true, None, requete.releves.regles_max).await? {
            parametrages.insert(p.regle_id, (p.version, parametrage_stocke(&p, socle)?));
        }
        Ok(Self {
            regles,
            parametrages,
        })
    }

    /// Paiement reconnu : la première règle qui correspond porte un paramétrage actif.
    fn reconnaitre(
        &self,
        compte_tresorerie: Uuid,
        l: &LigneLue,
    ) -> Result<Option<Reconnu<'_>>, ErreurApi> {
        let regarde = LigneRegardee {
            compte_tresorerie,
            montant: montant(&l.montant)?,
            libelle: &l.libelle,
            reference: l.reference.as_deref(),
        };
        Ok(premiere(&self.regles, &regarde).and_then(|regle| {
            self.parametrages
                .get(&regle.id)
                .map(|(version, parametrage)| Reconnu {
                    regle,
                    version: *version,
                    parametrage,
                })
        }))
    }
}

/// Contexte fiscal du dossier : devise de tenue et versions de paramètres.
struct Fiscal {
    tenue: DeviseTenue,
    pays: String,
    propres: Vec<fiscal::ParametresFiscaux>,
}

impl Fiscal {
    async fn charger(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Self, ErreurApi> {
        let contexte = lire_contexte_du_dossier(tx).await?;
        Ok(Self {
            tenue: contexte.tenue()?,
            pays: contexte.pays.clone(),
            propres: lire_propres(tx, requete.registre_fiscal()?).await?,
        })
    }

    fn versions<'a>(&'a self, registre: &'a fiscal::Registre) -> ParametresDuDossier<'a> {
        ParametresDuDossier::nouveau(registre, &self.pays, &self.propres)
    }
}

/// Contrôles des prélèvements d'un paramétrage sur une opération.
fn controles(
    versions: &ParametresDuDossier<'_>,
    tenue: DeviseTenue,
    parametrage: &Parametrage,
    jour: Date,
    assiette: Decimal,
    lus: Option<&BTreeMap<&str, Decimal>>,
) -> Vec<Controle> {
    let version = versions.applicable(jour);
    parametrage
        .prelevements
        .iter()
        .map(|p| {
            controle::controler(&Entree {
                version,
                jour,
                code: &p.code,
                assiette,
                exoneration: p.exoneration.as_deref(),
                lu: lus.map(|l| l.get(p.code.as_str()).copied().unwrap_or_default()),
                tenue: &tenue,
            })
        })
        .collect()
}

// --- Vues ----------------------------------------------------------------------------------

fn texte(d: Option<Decimal>) -> Option<String> {
    d.map(texte_montant)
}

#[derive(Debug, Serialize)]
struct VueExoneration {
    code: String,
    retenue: bool,
    motif: Option<&'static str>,
    fenetre_non_controlee: bool,
}

#[derive(Debug, Serialize)]
struct VueControle {
    code: String,
    version_parametres: Option<String>,
    statut: &'static str,
    motif: Option<&'static str>,
    taux: Option<String>,
    plafond: Option<String>,
    a_valider: bool,
    assiette: String,
    exoneration: Option<VueExoneration>,
    attendu_avant_arrondi: Option<String>,
    attendu: Option<String>,
    lu: Option<String>,
    ecart: Option<String>,
}

fn vue_controle(c: &Controle) -> VueControle {
    VueControle {
        code: c.code.clone(),
        version_parametres: c.version.clone(),
        statut: c.statut.code(),
        motif: c.motif.map(controle::Motif::code),
        taux: texte(c.taux),
        plafond: texte(c.plafond),
        a_valider: c.a_valider,
        assiette: texte_montant(c.assiette),
        exoneration: c.exoneration.as_ref().map(|x| VueExoneration {
            code: x.code.clone(),
            retenue: x.retenue,
            motif: x.motif,
            fenetre_non_controlee: x.fenetre_non_controlee,
        }),
        attendu_avant_arrondi: texte(c.attendu_avant_arrondi),
        attendu: texte(c.attendu),
        lu: texte(c.lu),
        ecart: texte(c.ecart),
    }
}

/// Statut d'une ligne d'après sa dernière proposition (des deux modules).
fn statut_ligne(l: &LigneLue) -> &'static str {
    match l.etat.as_deref() {
        Some("brouillon") => "proposee",
        Some("validee") => "comptabilisee",
        _ => "a_proposer",
    }
}

#[derive(Debug, Serialize)]
struct VueReconnue {
    ligne_releve: String,
    ligne: i32,
    date: String,
    montant: String,
    statut: &'static str,
    reconnue: bool,
    regle: Option<String>,
    regle_version: Option<i32>,
    parametrage_version: Option<i32>,
    controles: Vec<VueControle>,
}

#[derive(Debug, Serialize)]
struct VuePageReconnaissance {
    import: String,
    lignes: Vec<VueReconnue>,
    suivant: Option<i32>,
}

/// `GET …/prelevements/imports/{import}/reconnaissance[?apres=&limite=]`.
pub(super) async fn reconnaissance(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| entier::<i32>(v, 0..=u64::from(i32::MAX.unsigned_abs())))
        .transpose()?
        .unwrap_or(0);
    let limite = valeur(&lus, "limite")
        .map(|v| entier::<i64>(v, 1..=PAGE_MAX))
        .transpose()?
        .unwrap_or(PAGE_PAR_DEFAUT);
    let import = releves::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let lignes = releves::lignes_de_l_import(tx, import.id, apres, limite).await?;
    let r = Reconnaissance::charger(tx, requete).await?;
    let f = Fiscal::charger(tx, requete).await?;
    let registre = requete.registre_fiscal()?;
    let versions = f.versions(registre);
    let mut vues = Vec::with_capacity(lignes.len());
    for l in &lignes {
        let reconnu = r.reconnaitre(import.compte_tresorerie_id, l)?;
        let m = montant(&l.montant)?;
        vues.push(VueReconnue {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            date: interne::date(l.date),
            montant: texte_montant(m),
            statut: statut_ligne(l),
            reconnue: reconnu.is_some(),
            regle: reconnu.as_ref().map(|x| x.regle.id.to_string()),
            regle_version: reconnu.as_ref().map(|x| x.regle.version),
            parametrage_version: reconnu.as_ref().map(|x| x.version),
            controles: reconnu.as_ref().map_or_else(Vec::new, |x| {
                controles(&versions, f.tenue, x.parametrage, l.date, m.abs(), None)
                    .iter()
                    .map(vue_controle)
                    .collect()
            }),
        });
    }
    let suivant = (lignes.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| lignes.last().map(|l| l.ligne))
        .flatten();
    Ok(Resultat::lecture(
        Json(VuePageReconnaissance {
            import: import.id.to_string(),
            lignes: vues,
            suivant,
        })
        .into_response(),
    ))
}

// --- Proposition ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRattache {
    code: String,
    ligne: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsOperation {
    paiement: Uuid,
    #[serde(default)]
    prelevements: Vec<CorpsRattache>,
    #[serde(default)]
    frais: Vec<Uuid>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPropositions {
    operations: Option<Vec<CorpsOperation>>,
}

/// Opération demandée (identifiants des lignes).
struct Operation {
    paiement: Uuid,
    prelevements: Vec<(String, Uuid)>,
    frais: Vec<Uuid>,
}

impl Operation {
    fn ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        std::iter::once(self.paiement)
            .chain(self.prelevements.iter().map(|(_, l)| *l))
            .chain(self.frais.iter().copied())
    }
}

/// Lit et contrôle le corps : 1 à `max` opérations, au plus 8 lignes de prélèvement et 8 de frais
/// par opération, chaque ligne une seule fois dans tout le corps.
fn operations_du_corps(corps: &[u8], max: usize) -> Result<Option<Vec<Operation>>, ErreurApi> {
    let c = if corps.iter().all(u8::is_ascii_whitespace) {
        CorpsPropositions::default()
    } else {
        Json::<CorpsPropositions>::from_bytes(corps)
            .map_err(|_| ErreurApi::RequeteInvalide)?
            .0
    };
    let Some(ops) = c.operations else {
        return Ok(None);
    };
    let invalide = || refus(MotifReleve::OperationPrelevementInvalide);
    if ops.is_empty() || ops.len() > max {
        return Err(invalide());
    }
    let mut vues = BTreeSet::new();
    let mut operations = Vec::with_capacity(ops.len());
    for o in ops {
        if o.prelevements.len() > RATTACHEES_MAX || o.frais.len() > RATTACHEES_MAX {
            return Err(invalide());
        }
        let op = Operation {
            paiement: o.paiement,
            prelevements: o
                .prelevements
                .into_iter()
                .map(|p| (p.code, p.ligne))
                .collect(),
            frais: o.frais,
        };
        if op.ids().any(|id| !vues.insert(id)) {
            return Err(invalide());
        }
        operations.push(op);
    }
    Ok(Some(operations))
}

fn refus(motif: MotifReleve) -> ErreurApi {
    super::refus(motif)
}

#[derive(Debug, Serialize)]
struct VueIgnoree {
    paiement: String,
    ligne: i32,
    code: &'static str,
}

#[derive(Debug, Serialize)]
struct VueLigneOperation {
    ligne_releve: String,
    ligne: i32,
    nature: String,
    code: Option<String>,
    montant: String,
}

#[derive(Debug, Serialize)]
struct VueProposee {
    id: String,
    brouillon: String,
    paiement: String,
    regle: String,
    regle_version: i32,
    parametrage_version: i32,
    version_parametres: Option<String>,
    lignes: Vec<VueLigneOperation>,
    controles: Vec<VueControle>,
}

#[derive(Debug, Serialize)]
struct VueAvertissement {
    ligne_releve: String,
    brouillon: String,
    champ: String,
    code: String,
}

#[derive(Debug, Serialize)]
struct VuePropositions {
    propositions: Vec<VueProposee>,
    ignorees: Vec<VueIgnoree>,
    avertissements: Vec<VueAvertissement>,
}

#[derive(Debug, Serialize)]
struct CorpsAucune {
    erreur: &'static str,
    ignorees: Vec<VueIgnoree>,
}

fn aucune(ignorees: Vec<VueIgnoree>) -> Resultat {
    let mut reponse: Response = (
        StatusCode::CONFLICT,
        Json(CorpsAucune {
            erreur: MotifConflit::AucunePropositionPrelevement.code(),
            ignorees,
        }),
    )
        .into_response();
    reponse.extensions_mut().insert(CorpsUniforme);
    Resultat {
        reponse,
        traces: Vec::new(),
    }
}

/// Vrai si la dernière proposition de la ligne (des deux modules) est en cours.
fn en_cours(l: &LigneLue) -> bool {
    matches!(l.etat.as_deref(), Some("brouillon" | "validee"))
}

/// Ligne du brouillon : contrepartie d'une ligne de relevé de montant signé `m` (au crédit d'une
/// entrée d'argent, au débit d'une sortie).
fn contrepartie(compte: &str, m: Decimal, tiers: Option<Uuid>) -> serde_json::Value {
    let sens = if m.is_sign_positive() {
        "credit"
    } else {
        "debit"
    };
    let mut v =
        serde_json::json!({"compte": compte, "sens": sens, "montant": texte_montant(m.abs())});
    if let Some(t) = tiers {
        v["tiers"] = serde_json::Value::String(t.to_string());
    }
    v
}

/// Opération prête : lignes relues, règle, comptes, montants.
struct Prete<'a> {
    paiement: &'a LigneLue,
    reconnu: Reconnu<'a>,
    rattachees: Vec<(&'a LigneLue, &'static str, Option<String>)>,
}

/// Motif d'ignorer une opération (avant toute écriture), sinon l'opération prête.
fn preparer<'a>(
    op: &Operation,
    lignes: &'a BTreeMap<Uuid, LigneLue>,
    r: &'a Reconnaissance,
    compte: &CompteTresorerieLu,
) -> Result<Result<Prete<'a>, &'static str>, ErreurApi> {
    let paiement = lignes.get(&op.paiement).ok_or_else(donnee)?;
    let Some(reconnu) = r.reconnaitre(compte.id, paiement)? else {
        return Ok(Err("non_reconnue"));
    };
    let mut rattachees = Vec::new();
    for (code, id) in &op.prelevements {
        if !reconnu
            .parametrage
            .prelevements
            .iter()
            .any(|p| &p.code == code)
        {
            return Ok(Err("code_hors_regle"));
        }
        rattachees.push((
            lignes.get(id).ok_or_else(donnee)?,
            "prelevement",
            Some(code.clone()),
        ));
    }
    if !op.frais.is_empty() && reconnu.parametrage.compte_frais.is_none() {
        return Ok(Err("compte_frais_non_designe"));
    }
    for id in &op.frais {
        rattachees.push((lignes.get(id).ok_or_else(donnee)?, "frais", None));
    }
    let toutes = || std::iter::once(paiement).chain(rattachees.iter().map(|(l, _, _)| *l));
    if toutes().any(en_cours) {
        return Ok(Err("deja_proposee"));
    }
    for l in toutes() {
        if montant(&l.montant)?.is_zero() {
            return Ok(Err("montant_nul"));
        }
    }
    if toutes().any(|l| {
        l.devise
            .as_deref()
            .is_some_and(|d| !d.trim().eq_ignore_ascii_case(&compte.devise))
    }) {
        return Ok(Err("devise_differente"));
    }
    if toutes().any(|l| l.date != paiement.date) {
        return Ok(Err("dates_differentes"));
    }
    let mut net = Decimal::ZERO;
    for l in toutes() {
        net += montant(&l.montant)?;
    }
    if net.is_zero() {
        return Ok(Err("montant_net_nul"));
    }
    Ok(Ok(Prete {
        paiement,
        reconnu,
        rattachees,
    }))
}

/// Comptes désignés des rôles, par code de rôle.
type Designes = BTreeMap<&'static str, String>;

#[allow(clippy::too_many_lines)]
pub(super) async fn proposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let max = requete.releves.propositions_max;
    let demandees = operations_du_corps(requete.corps, max)?;
    let import = releves::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let depot = lire_depot(tx, import.depot_id).await?.ok_or_else(donnee)?;
    let compte = tresorerie::lire(tx, import.compte_tresorerie_id, false)
        .await?
        .ok_or_else(donnee)?;
    let reco = Reconnaissance::charger(tx, requete).await?;
    // Lignes visées (lues sans verrou : leurs dates fixent les verrous du calendrier).
    let (operations, ids): (Vec<Operation>, Vec<Uuid>) = if let Some(ops) = demandees {
        let ids: Vec<Uuid> = ops.iter().flat_map(Operation::ids).collect();
        let lues = releves::lignes_par_id(tx, &ids).await?;
        if lues.len() != ids.len() || lues.iter().any(|l| l.import_id != import.id) {
            return Err(ErreurApi::Introuvable);
        }
        (ops, ids)
    } else {
        // Toutes les lignes de l'import sans proposition en cours ; les reconnues, seules,
        // `max` au plus.
        let n = i64::from(import.lignes_importees.max(1));
        let candidates =
            releves::lignes_a_proposer(tx, import.id, &compte.devise.to_ascii_uppercase(), n)
                .await?;
        let mut ops = Vec::new();
        for l in &candidates {
            if ops.len() < max && reco.reconnaitre(compte.id, l)?.is_some() {
                ops.push(Operation {
                    paiement: l.id,
                    prelevements: Vec::new(),
                    frais: Vec::new(),
                });
            }
        }
        let ids = ops.iter().map(|o| o.paiement).collect();
        (ops, ids)
    };
    if operations.is_empty() {
        return Ok(aucune(Vec::new()));
    }
    let dates: BTreeSet<Date> = releves::lignes_par_id(tx, &ids)
        .await?
        .iter()
        .map(|l| l.date)
        .collect();

    // Verrous (ADR 0032 point 8), avant toute écriture, puis relecture des lignes.
    for date in dates {
        verrouiller_date(tx, date).await?;
    }
    if releves::verrouiller_compte_tresorerie(tx, compte.id)
        .await?
        .ok_or_else(donnee)?
    {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::CompteTresorerieArchive,
            nombre: None,
        });
    }
    match verrouiller_piece(tx, depot.piece_id).await? {
        PieceALier::Liable => {}
        PieceALier::Ecartee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceEcartee,
                nombre: None,
            });
        }
        PieceALier::Absente => return Err(donnee()),
    }
    releves::verrouiller_compteur(tx, compte.id).await?;
    let lignes: BTreeMap<Uuid, LigneLue> = releves::lignes_par_id(tx, &ids)
        .await?
        .into_iter()
        .map(|l| (l.id, l))
        .collect();

    // Opérations prêtes ou ignorées, puis comptes des rôles cités (avant toute écriture).
    let mut pretes = Vec::new();
    let mut ignorees = Vec::new();
    for op in &operations {
        match preparer(op, &lignes, &reco, &compte)? {
            Ok(p) => pretes.push(p),
            Err(code) => {
                let l = lignes.get(&op.paiement).ok_or_else(donnee)?;
                ignorees.push(VueIgnoree {
                    paiement: l.id.to_string(),
                    ligne: l.ligne,
                    code,
                });
            }
        }
    }
    // Seuls les rôles des lignes de prélèvement rattachées sont exigés : un brouillon sans ligne
    // de prélèvement n'utilise aucun compte de rôle.
    let mut designes = Designes::new();
    for p in &pretes {
        for (_, _, code) in p.rattachees.iter().filter(|(_, n, _)| *n == "prelevement") {
            let role = p
                .reconnu
                .parametrage
                .prelevements
                .iter()
                .find(|x| Some(&x.code) == code.as_ref())
                .ok_or_else(donnee)?
                .role
                .role()
                .code();
            if !designes.contains_key(role) {
                let d = releves::designation(tx, role)
                    .await?
                    .ok_or(ErreurApi::Conflit {
                        motif: MotifConflit::ComptePrelevementNonDesigne,
                        nombre: None,
                    })?;
                designes.insert(role, d.numero);
            }
        }
    }

    let registre = requete.registre_fiscal()?;
    let fisc = Fiscal::charger(tx, requete).await?;
    let versions = fisc.versions(registre);
    let mut propositions = Vec::new();
    let mut traces = Vec::new();
    let mut avertissements = Vec::new();
    for p in pretes {
        let paiement = p.paiement;
        let m = montant(&paiement.montant)?;
        let effet = &p.reconnu.regle.definition.effet;
        let role_du = |code: &str| {
            p.reconnu
                .parametrage
                .prelevements
                .iter()
                .find(|x| x.code == code)
                .map(|x| x.role.role().code())
        };
        // Lignes du brouillon : trésorerie (net), contrepartie du paiement, puis chaque ligne
        // rattachée sur son compte, montants du relevé.
        let mut net = m;
        let mut lus: BTreeMap<&str, Decimal> = BTreeMap::new();
        let mut lignes_brouillon = vec![contrepartie(&effet.compte, m, effet.tiers)];
        for (l, nature, code) in &p.rattachees {
            let a = montant(&l.montant)?;
            net += a;
            let compte_ligne = match (*nature, code) {
                ("prelevement", Some(c)) => {
                    *lus.entry(c.as_str()).or_default() += a;
                    let role = role_du(c).ok_or_else(donnee)?;
                    designes.get(role).ok_or_else(donnee)?.clone()
                }
                _ => p
                    .reconnu
                    .parametrage
                    .compte_frais
                    .clone()
                    .ok_or_else(donnee)?,
            };
            lignes_brouillon.push(contrepartie(&compte_ligne, a, None));
        }
        let tresorerie_sens = if net.is_sign_positive() {
            "debit"
        } else {
            "credit"
        };
        lignes_brouillon.insert(
            0,
            serde_json::json!({"compte": compte.compte, "sens": tresorerie_sens,
                               "montant": texte_montant(net.abs())}),
        );
        let libelle_de_la_ligne = effet.libelle.is_none();
        let libelle = effet
            .libelle
            .clone()
            .unwrap_or_else(|| libelle_court(&paiement.libelle));
        let octets = serde_json::json!({
            "journal": compte.journal,
            "date": interne::date(paiement.date),
            "libelle": libelle,
            "lignes": lignes_brouillon,
        })
        .to_string()
        .into_bytes();
        let lus_abs: BTreeMap<&str, Decimal> = lus.into_iter().map(|(k, v)| (k, v.abs())).collect();
        let ctrl = controles(
            &versions,
            fisc.tenue,
            p.reconnu.parametrage,
            paiement.date,
            m.abs(),
            Some(&lus_abs),
        );
        // Un libellé tiré de la ligne de paiement n'entre pas dans l'audit (ADR 0034 point 11).
        let releve = crate::serveur::routes::brouillard::libelles_de_releve(&[(
            paiement.id,
            paiement.libelle.as_str(),
        )]);
        let (brouillon, version) = match crate::serveur::routes::brouillard::proposer(
            tx, dossier, &octets, registre, &releve,
        )
        .await
        {
            Ok((id, version, t)) => {
                traces.extend(t);
                (id, version)
            }
            // Refus de la saisie, rendu avant toute écriture : l'opération reste à proposer.
            Err(
                refus @ (ErreurApi::Saisie { .. }
                | ErreurApi::Conflit { .. }
                | ErreurApi::Validation { .. }
                | ErreurApi::RequeteInvalide),
            ) => {
                ignorees.push(VueIgnoree {
                    paiement: paiement.id.to_string(),
                    ligne: paiement.ligne,
                    code: refus.code(),
                });
                continue;
            }
            Err(e) => return Err(e),
        };
        traces.push(
            crate::serveur::routes::brouillard::lier_principale(
                tx,
                dossier,
                brouillon,
                version,
                depot.piece_id,
            )
            .await?,
        );
        let mut operation = vec![LigneOperation {
            ligne_releve: paiement.id,
            nature: "paiement",
            code: None,
        }];
        operation.extend(p.rattachees.iter().map(|(l, nature, code)| LigneOperation {
            ligne_releve: l.id,
            nature,
            code: code.clone(),
        }));
        let a_inscrire: Vec<ControleAInscrire> = ctrl.iter().map(inscrire).collect();
        let version_parametres = versions
            .applicable(paiement.date)
            .map(|v| v.identifiant().to_owned());
        let id = Uuid::new_v4();
        base::inserer_proposition(
            tx,
            &base::NouvelleProposition {
                id,
                import: import.id,
                brouillon,
                regle: (p.reconnu.regle.id, p.reconnu.regle.version),
                parametrage_version: p.reconnu.version,
                version_parametres: version_parametres.as_deref(),
                lignes: &operation,
                controles: &a_inscrire,
                cree_le: instant(requete),
            },
        )
        .await?;
        // Audit : identifiants, versions et statuts des contrôles ; ni libellé ni montant.
        let mut t = Trace::new(
            PorteeAudit::Dossier(dossier.id()),
            "proposition_prelevement",
            id,
        );
        t.donnees.push(("import", import.id.to_string()));
        t.donnees.push(("brouillon", brouillon.to_string()));
        t.donnees.push(("paiement", paiement.id.to_string()));
        t.donnees.push(("lignes", operation.len().to_string()));
        t.donnees.push(("regle", p.reconnu.regle.id.to_string()));
        t.donnees
            .push(("regle_version", p.reconnu.regle.version.to_string()));
        t.donnees
            .push(("parametrage_version", p.reconnu.version.to_string()));
        if let Some(v) = &version_parametres {
            t.donnees.push(("version_parametres", v.clone()));
        }
        t.donnees.push((
            "controles",
            ctrl.iter()
                .map(|c| format!("{}:{}", c.code, c.statut.code()))
                .collect::<Vec<_>>()
                .join(","),
        ));
        traces.push(t);
        if libelle_de_la_ligne {
            for (champ, code) in alertes(&paiement.alertes)
                .into_iter()
                .filter(|(champ, _)| champ == "libelle")
            {
                avertissements.push(VueAvertissement {
                    ligne_releve: paiement.id.to_string(),
                    brouillon: brouillon.to_string(),
                    champ,
                    code,
                });
            }
        }
        propositions.push(VueProposee {
            id: id.to_string(),
            brouillon: brouillon.to_string(),
            paiement: paiement.id.to_string(),
            regle: p.reconnu.regle.id.to_string(),
            regle_version: p.reconnu.regle.version,
            parametrage_version: p.reconnu.version,
            version_parametres,
            lignes: std::iter::once((paiement, "paiement", None))
                .chain(p.rattachees.iter().map(|(l, n, c)| (*l, *n, c.clone())))
                .map(|(l, nature, code)| {
                    Ok(VueLigneOperation {
                        ligne_releve: l.id.to_string(),
                        ligne: l.ligne,
                        nature: nature.to_owned(),
                        code,
                        montant: texte_montant(montant(&l.montant)?),
                    })
                })
                .collect::<Result<_, ErreurApi>>()?,
            controles: ctrl.iter().map(vue_controle).collect(),
        });
    }
    if propositions.is_empty() {
        return Ok(aucune(ignorees));
    }
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePropositions {
                propositions,
                ignorees,
                avertissements,
            }),
        )
            .into_response(),
        traces,
    })
}

/// Contrôle à inscrire (un aperçu ne s'inscrit jamais : le montant lu existe toujours ici).
fn inscrire(c: &Controle) -> ControleAInscrire {
    let statut = match c.statut {
        Statut::Conforme => "conforme",
        Statut::Ecart => "ecart",
        Statut::Exonere => "exonere",
        Statut::NonCalculable | Statut::Calcule => "non_calculable",
    };
    ControleAInscrire {
        code: c.code.clone(),
        statut,
        motif: c.motif.map(controle::Motif::code),
        exoneration: c.exoneration.as_ref().map(|x| (x.code.clone(), x.retenue)),
        assiette: texte_montant(c.assiette),
        attendu_avant_arrondi: texte(c.attendu_avant_arrondi),
        attendu: texte(c.attendu),
        lu: texte_montant(c.lu.unwrap_or_default()),
    }
}

/// Alertes stockées d'une ligne (`champ:code,…`).
fn alertes(texte: &str) -> Vec<(String, String)> {
    texte
        .split(',')
        .filter_map(|a| a.split_once(':'))
        .map(|(champ, code)| (champ.to_owned(), code.to_owned()))
        .collect()
}

// --- Liste ---------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueControleInscrit {
    code: String,
    statut: String,
    motif: Option<String>,
    exoneration: Option<String>,
    exoneration_retenue: Option<bool>,
    assiette: String,
    attendu_avant_arrondi: Option<String>,
    attendu: Option<String>,
    lu: String,
}

#[derive(Debug, Serialize)]
struct VuePropositionInscrite {
    id: String,
    import: String,
    brouillon: String,
    etat: String,
    regle: String,
    regle_version: i32,
    parametrage_version: i32,
    version_parametres: Option<String>,
    cree_par: String,
    cree_le: String,
    lignes: Vec<VueLigneOperation>,
    controles: Vec<VueControleInscrit>,
}

#[derive(Debug, Serialize)]
struct VuePagePropositions {
    propositions: Vec<VuePropositionInscrite>,
    suivant: Option<String>,
}

/// Normalise un décimal relu de la base (texte de `NUMERIC`).
fn relu(t: &str) -> Result<String, ErreurApi> {
    Ok(texte_montant(montant(t)?))
}

/// `GET …/prelevements/propositions[?import=&apres=&limite=]`.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["import", "apres", "limite"])?;
    let uuid = |nom| {
        valeur(&lus, nom)
            .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
            .transpose()
    };
    let (import, apres) = (uuid("import")?, uuid("apres")?);
    let limite = valeur(&lus, "limite")
        .map(|v| entier::<i64>(v, 1..=PAGE_MAX))
        .transpose()?
        .unwrap_or(PAGE_PAR_DEFAUT);
    let liste = base::lister_propositions(tx, import, apres, limite).await?;
    let ids: Vec<Uuid> = liste.iter().map(|p| p.id).collect();
    let lignes = base::lignes_des_propositions(tx, &ids).await?;
    let controles = base::controles_des_propositions(tx, &ids).await?;
    let mut vues = Vec::with_capacity(liste.len());
    for p in &liste {
        vues.push(VuePropositionInscrite {
            id: p.id.to_string(),
            import: p.import_id.to_string(),
            brouillon: p.brouillon_id.to_string(),
            etat: p.etat.clone(),
            regle: p.regle_id.to_string(),
            regle_version: p.regle_version,
            parametrage_version: p.regle_prelevement_version,
            version_parametres: p.version_parametres.clone(),
            cree_par: p.cree_par.to_string(),
            cree_le: interne::instant(p.cree_le),
            lignes: lignes
                .iter()
                .filter(|l| l.proposition_id == p.id)
                .map(|l| {
                    Ok(VueLigneOperation {
                        ligne_releve: l.ligne_releve_id.to_string(),
                        ligne: l.ligne,
                        nature: l.nature.clone(),
                        code: l.code.clone(),
                        montant: relu(&l.montant)?,
                    })
                })
                .collect::<Result<_, ErreurApi>>()?,
            controles: controles
                .iter()
                .filter(|c| c.proposition_id == p.id)
                .map(|c| {
                    Ok(VueControleInscrit {
                        code: c.code.clone(),
                        statut: c.statut.clone(),
                        motif: c.motif.clone(),
                        exoneration: c.exoneration.clone(),
                        exoneration_retenue: c.exoneration_retenue,
                        assiette: relu(&c.assiette)?,
                        attendu_avant_arrondi: c
                            .attendu_avant_arrondi
                            .as_deref()
                            .map(relu)
                            .transpose()?,
                        attendu: c.attendu.as_deref().map(relu).transpose()?,
                        lu: relu(&c.lu)?,
                    })
                })
                .collect::<Result<_, ErreurApi>>()?,
        });
    }
    let suivant = (liste.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| liste.last().map(|p| p.id.to_string()))
        .flatten();
    Ok(Resultat::lecture(
        Json(VuePagePropositions {
            propositions: vues,
            suivant,
        })
        .into_response(),
    ))
}
