//! Règles d'imputation du dossier : lecture, saisie, désactivation, activation (L4, PR 11a et 11b ;
//! ADR 0041 ; spec §8.5, §8.8 et §20). L'application à l'imputation et la suspension sont la
//! suite de la PR 11b.
//!
//! # Règles saisies (administrateur, valideur)
//! Une règle est une **donnée** : un critère (un tiers du dossier, ou un mot-clé du libellé), un
//! effet (un compte du plan du dossier, un journal facultatif, des comptes de TVA facultatifs) et un
//! rang. Spec §8.5 : « règle validée du dossier (tiers → compte, mot-clé → compte, avec journal et
//! ventilation TVA) ». Une règle **saisie** est écrite par un humain autorisé (`CreerRegleImputation`) :
//! elle naît `active` ; une règle **apprise** naît `proposee` (observation des corrections, ADR 0041)
//! et ne figure ici qu'en lecture.
//!
//! Moteurs de référence (ouverts le 2026-12-21) : Tryton `account_statement_rule/account.py:46-57`
//! (les règles s'appliquent dans l'ordre, `break` à la première qui correspond, ligne 55) ; Odoo
//! `account/models/account_reconcile_model.py:98` (`_order = 'sequence, id'`), critères de montant,
//! de libellé (`contains`, `not_contains`, `match_regex`, `:138-146`) et de tiers (`match_partner_ids`,
//! `:147`) ; OCA `edi/account_invoice_import/models/res_partner.py:15-47` (compte, taxes, journal par
//! tiers : une règle de tiers saisie). À ne pas reprendre : Tryton évalue un montant par `simple_eval`
//! (`account.py:326-330`), Odoo valide une expression par un `re.compile` sans borne (`:152-160`).
//!
//! # Contrôles de la base (règle absolue 9, multi-pays)
//! Aucun numéro de compte n'est écrit ici : le compte d'imputation est un compte **de mouvement actif
//! du plan du dossier**, ni collectif ni compte de TVA ; chaque compte de TVA est un compte **du plan**
//! que le paquet du pays désigne comme compte de TVA (`syscohada::ComptesTva`) ; le journal et le tiers
//! sont ceux du dossier. Le mot-clé « expression » passe par `formats::motif` (temps linéaire, programme
//! borné, F11.4), mêmes bornes d'instance que les règles de relevé.
//!
//! # Activation (`ActiverRegleApprise`, administrateur et valideur)
//! Une règle **apprise** naît `proposee` et n'a aucun effet : l'activation est l'acte humain qui la
//! rend applicable (règle absolue 6 ; spec §8.8 « active uniquement après validation par un
//! comptable »). Elle vaut aussi pour la **réactivation** d'une règle suspendue (humaine seulement,
//! ADR 0041 point 4). Trois niveaux : Cedar décide sur la **règle** avec les auteurs de ses
//! corrections d'origine (séparation des tâches du cabinet, `invariants.cedar`) ; l'API **relit** ces
//! auteurs et le paramètre du cabinet sous le verrou de la règle ; un déclencheur (`0644`) les relit
//! une dernière fois. Le compte cible, le journal et les comptes de TVA sont **revérifiés** contre
//! le plan du dossier à l'activation : un compte archivé depuis la proposition (ou devenu
//! collectif) refuse l'activation (422, mêmes codes qu'à la saisie). Pas de ré-authentification :
//! ni la spec §21 ni l'ADR 0012 ne la prévoient pour cette action (ADR 0041 point 3, à confirmer).
//!
//! # Rejet (`RejeterRegleApprise`, administrateur et valideur ; L4 PR 17-1)
//! Acte humain explicite sur une règle **apprise `proposee`** : jamais déclenché par l'IA ni par une
//! tâche (règle absolue 6). Le corps porte la **version** du critère que l'humain a vue (verrou
//! optimiste : 409 `regle_imputation_perimee` si elle a changé) et un **motif** obligatoire (texte
//! libre non fiable, 1 000 octets au plus, sans caractère de contrôle ni de format, `texte_sur`).
//! Dans **une** transaction, sous le verrou de la règle (`FOR UPDATE`, avant la chaîne d'audit du
//! pipeline : même ordre que l'activation et la désactivation) : le rejet s'inscrit en ajout seul
//! (`regle_imputation_rejet`, `0700`), **puis** la règle passe à `rejetee` ; deux déclencheurs de
//! `0700` n'admettent cet état que du rôle applicatif et avec cette trace. **Idempotent** : une règle
//! déjà rejetée rend 200 (`deja_rejetee`) si le motif est le même, 409 `regle_imputation_etat`
//! sinon ; une règle d'un autre état : 409 `regle_imputation_etat` ; une règle inconnue, d'un autre
//! dossier ou d'un autre cabinet : 404 uniforme (avant la lecture du corps). Effets (choix Sigma) :
//! la règle rejetée n'est pas rebloquée à vie mais n'est reproposée qu'avec au moins le seuil de
//! corrections **postérieures au rejet** (`corrections_eligibles`), et ne compte pas dans le plafond
//! de règles (les archivées comptent toujours). La proposition de l'IA liée n'est pas touchée.
//!
//! # Audit
//! Création, désactivation, activation et rejet sont inscrits à l'audit chaîné du dossier (identifiant, origine, rang,
//! état, compte ; **jamais le mot-clé**, qui peut contenir un nom de tiers).

use std::sync::OnceLock;

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::{CodeJournal, NumeroCompte};
use formats::motif::Motif;
use serde::{Deserialize, Serialize};
use syscohada::ComptesTva;
use uuid::Uuid;

use super::pieces::{parametres, valeur};
use super::releves::regles::compte_du_plan;
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::RefusSaisie;
use crate::base::organisation::{lire_appartenance, lire_cabinet, lire_dossier_visible};
use crate::base::referentiel::{ReferentielDossier, charger};
use crate::base::regles::{self as base, NouvelleRegleSaisie, RegleLue};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit};
use crate::serveur::pipeline::{Garde, id_chemin};

/// Règles du dossier, au plus (choix Sigma, comme `regles_max` des relevés).
/// Taille d'une page de la liste, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 100;
const PAGE_MAX: u64 = 100;
/// Longueur maximale d'un mot-clé, en caractères (celle de la table).
const MOT_CLE_MAX: usize = 200;

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Liste des règles, dans l'ordre d'application.
    Lister,
    /// Une règle.
    Lire,
    /// Saisie d'une règle (administrateur, valideur).
    Creer,
    /// Désactivation d'une règle active ou suspendue (administrateur, valideur).
    Desactiver,
    /// Activation (ou réactivation) d'une règle proposée ou suspendue : `ActiverRegleApprise`.
    Activer,
    /// Rejet d'une règle apprise proposée (L4 PR 17-1) : `RejeterRegleApprise`.
    Rejeter,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "regles_imputation",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, action: Action, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(action),
        portee: Portee::Dossier,
        cas_usage: CasUsage::ReglesImputation(cas),
    }
}

/// Routes du module : lecture `ConsulterReglesImputation` (administrateur, valideur,
/// collaborateur) ; saisie `CreerRegleImputation`, désactivation `DesactiverRegleImputation` et
/// activation `ActiverRegleApprise` et rejet `RejeterRegleApprise` (administrateur, valideur).
pub const ROUTES: &[Route] = &[
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation",
        Action::ConsulterReglesImputation,
        Cas::Lister,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation",
        Action::CreerRegleImputation,
        Cas::Creer,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation/{regle_imputation}",
        Action::ConsulterReglesImputation,
        Cas::Lire,
    ),
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation/{regle_imputation}/activation",
        action: ActionRoute::Cabinet(Action::ActiverRegleApprise),
        portee: Portee::RegleImputation,
        cas_usage: CasUsage::ReglesImputation(Cas::Activer),
    },
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation/{regle_imputation}/rejet",
        Action::RejeterRegleApprise,
        Cas::Rejeter,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/regles-imputation/{regle_imputation}/desactivation",
        Action::DesactiverRegleImputation,
        Cas::Desactiver,
    ),
];

// --- Corps et vues -----------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsMotCle {
    /// `contient` (sans tenir compte de la casse) ou `expression` (linéaire et bornée).
    mode: String,
    valeur: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsEffet {
    compte: String,
    #[serde(default)]
    journal: Option<String>,
    #[serde(default)]
    tva: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRegle {
    #[serde(default)]
    tiers: Option<Uuid>,
    #[serde(default)]
    mot_cle: Option<CorpsMotCle>,
    effet: CorpsEffet,
    /// Rang d'application ; à défaut, après toutes les règles du dossier.
    #[serde(default)]
    rang: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRejet {
    /// Version du critère affichée à l'humain : verrou optimiste.
    version: i32,
    /// Texte de l'humain, obligatoire, borné ; donnée non fiable, jamais interprétée.
    motif: String,
}

#[derive(Debug, Serialize)]
struct VueRejet {
    #[serde(flatten)]
    regle: VueRegle,
    motif: String,
    rejete_par: String,
    rejete_le: String,
    /// `true` : rejet déjà inscrit (rejeu), rien n'est écrit.
    deja_rejetee: bool,
}

#[derive(Debug, Serialize)]
struct VueEffet {
    compte: String,
    journal: Option<String>,
    tva: Vec<String>,
}

#[derive(Debug, Serialize)]
struct VueMotCle {
    mode: String,
    valeur: String,
}

#[derive(Debug, Serialize)]
struct VueRegle {
    id: String,
    origine: String,
    etat: String,
    rang: i32,
    version: i32,
    tiers: Option<String>,
    mot_cle: Option<VueMotCle>,
    effet: VueEffet,
    cree_par: Option<String>,
    cree_le: String,
    modifie_le: String,
    /// Corrections d'origine (règle apprise) : leur nombre.
    corrections: i64,
}

fn vue(r: &RegleLue) -> VueRegle {
    VueRegle {
        id: r.id.to_string(),
        origine: r.origine.clone(),
        etat: r.etat.clone(),
        rang: r.rang,
        version: r.version,
        tiers: r.tiers.map(|t| t.to_string()),
        mot_cle: r.mot_cle.as_ref().map(|v| VueMotCle {
            mode: r.mode_mot_cle.clone().unwrap_or_default(),
            valeur: v.clone(),
        }),
        effet: VueEffet {
            compte: r.compte.clone(),
            journal: r.journal.clone(),
            tva: r.tva.clone().unwrap_or_default(),
        },
        cree_par: r.cree_par.map(|u| u.to_string()),
        cree_le: interne::instant(r.cree_le),
        modifie_le: interne::instant(r.modifie_le),
        corrections: r.corrections,
    }
}

#[derive(Debug, Serialize)]
struct VuePage {
    regles: Vec<VueRegle>,
    suivant: Option<String>,
}

// --- Contrôles ---------------------------------------------------------------------------------

fn invalide() -> ErreurApi {
    ErreurApi::Saisie {
        refus: RefusSaisie::RegleImputationInvalide,
        ligne: None,
    }
}

/// Numéro de compte bien formé, sinon `regle_imputation_invalide` (et non le code des règles de
/// relevé, que `compte_du_plan` rend pour un numéro mal formé).
fn numero_valide(numero: &str) -> Result<&str, ErreurApi> {
    NumeroCompte::parse(numero)
        .map(|_| numero)
        .map_err(|_| invalide())
}

fn donnee() -> ErreurApi {
    ErreurApi::Interne(crate::serveur::erreur::CategorieErreur::Donnee)
}

/// Comptes de TVA du paquet, chargés une fois (règle absolue 9 : aucun numéro en dur).
fn comptes_tva() -> Result<&'static ComptesTva, ErreurApi> {
    static TVA: OnceLock<Option<ComptesTva>> = OnceLock::new();
    TVA.get_or_init(|| {
        syscohada::Referentiel::officiel()
            .ok()
            .and_then(|r| r.comptes_de_tva().ok())
    })
    .as_ref()
    .ok_or_else(donnee)
}

/// Texte sûr : sans caractère de contrôle ni de format (`pieces::texte_sur`).
fn texte_sur(t: &str) -> bool {
    !t.is_empty() && t.chars().count() <= MOT_CLE_MAX && crate::pieces::texte_sur(t)
}

// --- Cas d'usage -------------------------------------------------------------------------------

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier_id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    // Le dossier doit être visible de l'appelant (affectation) : 404 sinon.
    let dossier = lire_dossier_visible(tx, dossier_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let dossier = garde.dossier_du_chemin(dossier)?;
    match cas {
        Cas::Lister => lister(tx, requete).await,
        Cas::Lire => lire(tx, requete).await,
        Cas::Creer => {
            exiger_role(tx, &[Role::Administrateur, Role::Valideur]).await?;
            creer(tx, &dossier, requete).await
        }
        Cas::Desactiver => {
            exiger_role(tx, &[Role::Administrateur, Role::Valideur]).await?;
            desactiver(tx, &dossier, requete).await
        }
        Cas::Activer => {
            exiger_role(tx, &[Role::Administrateur, Role::Valideur]).await?;
            let id = garde
                .regle_imputation_du_chemin()
                .ok_or(ErreurApi::Introuvable)?;
            activer(tx, &dossier, id, requete).await
        }
        Cas::Rejeter => {
            exiger_role(tx, &[Role::Administrateur, Role::Valideur]).await?;
            rejeter(tx, &dossier, requete).await
        }
    }
}

/// Défense en profondeur : le rôle lu en base, en plus de la décision de Cedar.
async fn exiger_role(tx: &mut TransactionTenant, admis: &[Role]) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if admis.iter().any(|r| r.nom() == appartenance.role) {
        Ok(())
    } else {
        Err(ErreurApi::Interdit)
    }
}

async fn lister(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    // Curseur : « rang:identifiant » de la dernière règle lue.
    let apres = valeur(&lus, "apres")
        .map(|v| {
            let (rang, id) = v.split_once(':').ok_or(ErreurApi::RequeteInvalide)?;
            Ok::<_, ErreurApi>((
                rang.parse::<i32>()
                    .map_err(|_| ErreurApi::RequeteInvalide)?,
                Uuid::try_parse(id).map_err(|_| ErreurApi::RequeteInvalide)?,
            ))
        })
        .transpose()?;
    let limite = valeur(&lus, "limite")
        .map(|v| {
            v.parse::<u64>()
                .ok()
                .filter(|n| (1..=PAGE_MAX).contains(n))
                .and_then(|n| i64::try_from(n).ok())
                .ok_or(ErreurApi::RequeteInvalide)
        })
        .transpose()?
        .unwrap_or(PAGE_PAR_DEFAUT);
    let regles = base::lister_regles(tx, apres, limite).await?;
    let suivant = (i64::try_from(regles.len()).is_ok_and(|n| n == limite))
        .then(|| regles.last().map(|r| format!("{}:{}", r.rang, r.id)))
        .flatten();
    Ok(Resultat::lecture(
        Json(VuePage {
            regles: regles.iter().map(vue).collect(),
            suivant,
        })
        .into_response(),
    ))
}

async fn lire(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "regle_imputation")?;
    let regle = base::lire_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    Ok(Resultat::lecture(Json(vue(&regle)).into_response()))
}

fn instant(requete: &Requete<'_>) -> time::OffsetDateTime {
    let i = requete.horloge.maintenant();
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}

/// Mot-clé : texte sûr ; une expression passe par le moteur borné (refus 422 distinct).
fn valider_mot_cle<'a>(
    mot_cle: Option<&'a CorpsMotCle>,
    requete: &Requete<'_>,
) -> Result<Option<(&'a str, &'a str)>, ErreurApi> {
    let Some(m) = mot_cle else { return Ok(None) };
    if !texte_sur(&m.valeur) {
        return Err(invalide());
    }
    match m.mode.as_str() {
        "contient" => {}
        "expression" => {
            Motif::compiler(&m.valeur, &requete.releves.bornes_motif).map_err(|_| {
                ErreurApi::Saisie {
                    refus: RefusSaisie::RegleImputationMotif,
                    ligne: None,
                }
            })?;
        }
        _ => return Err(invalide()),
    }
    Ok(Some((m.valeur.as_str(), m.mode.as_str())))
}

/// Effet : compte d'imputation (du plan, ni collectif ni de TVA), journal du dossier, comptes de TVA
/// (du plan, désignés par le paquet).
fn valider_effet(
    r: &ReferentielDossier,
    effet: &CorpsEffet,
) -> Result<(NumeroCompte, Option<CodeJournal>, Vec<String>), ErreurApi> {
    revalider_effet(r, &effet.compte, effet.journal.as_deref(), &effet.tva)
}

/// Contrôle de l'effet d'une règle contre le plan du dossier, à la saisie **et** à l'activation (un
/// compte peut avoir été archivé depuis : ADR 0041, « Pour la PR 11b »).
fn revalider_effet(
    r: &ReferentielDossier,
    compte: &str,
    journal: Option<&str>,
    tva_comptes: &[String],
) -> Result<(NumeroCompte, Option<CodeJournal>, Vec<String>), ErreurApi> {
    let (_, compte) = compte_du_plan(r, numero_valide(compte)?)?;
    let tva_paquet = comptes_tva()?;
    // Le compte d'imputation n'est ni un compte de TVA ni un compte collectif de tiers.
    if tva_paquet.role(&compte).is_some()
        || r.etat()
            .plan
            .compte(&compte)
            .is_none_or(compta_core::Compte::est_collectif)
    {
        return Err(invalide());
    }
    let journal = journal
        .map(|code| {
            let code = CodeJournal::parse(code).map_err(|_| invalide())?;
            r.etat().journaux.journal(&code).ok_or(ErreurApi::Saisie {
                refus: RefusSaisie::JournalInconnu,
                ligne: None,
            })?;
            Ok::<_, ErreurApi>(code)
        })
        .transpose()?;
    let mut tva: Vec<NumeroCompte> = Vec::new();
    for numero in tva_comptes {
        let (_, n) = compte_du_plan(r, numero_valide(numero)?)?;
        if tva_paquet.role(&n).is_none() {
            return Err(invalide());
        }
        tva.push(n);
    }
    tva.sort();
    tva.dedup();
    if tva.len() > 8 {
        return Err(invalide());
    }
    let tva: Vec<String> = tva.iter().map(|n| n.as_str().to_owned()).collect();
    Ok((compte, journal, tva))
}

async fn creer(
    tx: &mut TransactionTenant,
    dossier: &crate::serveur::pipeline::DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(c) =
        Json::<CorpsRegle>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    if c.tiers.is_none() && c.mot_cle.is_none() {
        return Err(invalide());
    }
    let mot_cle = valider_mot_cle(c.mot_cle.as_ref(), requete)?;
    let rang = c
        .rang
        .map(|r| {
            i32::try_from(r)
                .ok()
                .filter(|r| (1..=100_000).contains(r))
                .ok_or_else(invalide)
        })
        .transpose()?;

    // Contrôles contre le dossier : tiers, compte d'imputation, journal, comptes de TVA.
    let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
    if let Some(t) = c.tiers
        && !r.etat().tiers.contains_key(&t)
    {
        return Err(ErreurApi::Saisie {
            refus: RefusSaisie::TiersInconnu,
            ligne: None,
        });
    }
    let (compte, journal, tva) = valider_effet(&r, &c.effet)?;

    // Sous le verrou du dossier : nombre de règles et rang relus.
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    if base::nombre_de_regles(tx).await? >= base::REGLES_MAX {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ReglesImputationMax,
            nombre: u32::try_from(base::REGLES_MAX).ok(),
        });
    }
    let rang = match rang {
        Some(r) => r,
        None => base::rang_suivant(tx).await?.ok_or_else(invalide)?,
    };
    let id = Uuid::new_v4();
    let auteur = tx.contexte().id_utilisateur().uuid();
    base::inserer_regle_saisie(
        tx,
        &NouvelleRegleSaisie {
            id,
            rang,
            tiers: c.tiers,
            mot_cle,
            compte: compte.as_str(),
            journal: journal.as_ref().map(CodeJournal::as_str),
            tva: &tva,
            auteur,
            instant: instant(requete),
        },
    )
    .await?;
    let lue = base::lire_regle(tx, id).await?.ok_or_else(donnee)?;
    // Audit : identifiant, origine, état, rang, compte ; jamais le mot-clé (nom de tiers possible).
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "regle_imputation", id);
    trace.donnees.push(("origine", "saisie".to_owned()));
    trace.champs.push(("etat", None, Some("active".to_owned())));
    trace.champs.push(("rang", None, Some(rang.to_string())));
    trace
        .champs
        .push(("compte", None, Some(compte.as_str().to_owned())));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

async fn desactiver(
    tx: &mut TransactionTenant,
    dossier: &crate::serveur::pipeline::DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "regle_imputation")?;
    // Verrou de la règle : un état relu sous verrou ne change pas pendant la transition.
    let etat = base::verrouiller_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let par = tx.contexte().id_utilisateur().uuid();
    if !base::archiver_regle(tx, id, par, instant(requete)).await? {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::RegleImputationEtat,
            nombre: None,
        });
    }
    let lue = base::lire_regle(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "regle_imputation", id);
    trace
        .champs
        .push(("etat", Some(etat), Some("archivee".to_owned())));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

/// Active (ou réactive) la règle `id`, décidée par Cedar avec les auteurs de ses corrections.
async fn activer(
    tx: &mut TransactionTenant,
    dossier: &crate::serveur::pipeline::DossierAutorise,
    id: Uuid,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    // Verrou de la règle : l'état, les auteurs et le paramètre du cabinet relus sous le verrou ne
    // changent pas pendant la transition.
    let avant = base::verrouiller_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    if !matches!(avant.as_str(), "proposee" | "suspendue") {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::RegleImputationEtat,
            nombre: None,
        });
    }
    let par = tx.contexte().id_utilisateur().uuid();
    // Séparation des tâches relue en base (Cedar l'a déjà décidée avant le verrou).
    let cabinet = lire_cabinet(tx).await?.ok_or(ErreurApi::Introuvable)?;
    let auteurs = base::auteurs_des_corrections(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    if cabinet.separation_taches && auteurs.contains(&par) {
        return Err(ErreurApi::Interdit);
    }
    // Effet revérifié contre le plan du dossier : compte actif, de mouvement, ni collectif ni de TVA.
    let regle = base::lire_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
    revalider_effet(
        &r,
        &regle.compte,
        regle.journal.as_deref(),
        regle.tva.as_deref().unwrap_or_default(),
    )?;
    if !base::activer_regle(tx, id, par, instant(requete)).await? {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::RegleImputationEtat,
            nombre: None,
        });
    }
    let lue = base::lire_regle(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "regle_imputation", id);
    trace.donnees.push(("origine", lue.origine.clone()));
    trace
        .donnees
        .push(("corrections", lue.corrections.to_string()));
    trace
        .champs
        .push(("etat", Some(avant), Some("active".to_owned())));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

/// Motif d'un rejet : non blanc, 1 000 octets au plus, sans caractère de contrôle ni de format
/// (`pieces::texte_sur`, comme le rejet d'une proposition et la décision d'un doublon).
fn motif_valide(texte: &str) -> Result<String, ErreurApi> {
    if !texte.trim().is_empty() && texte.len() <= 1000 && crate::pieces::texte_sur(texte) {
        Ok(texte.to_owned())
    } else {
        Err(ErreurApi::RequeteInvalide)
    }
}

fn conflit_etat() -> ErreurApi {
    ErreurApi::Conflit {
        motif: MotifConflit::RegleImputationEtat,
        nombre: None,
    }
}

/// Rejette (ou rejoue le rejet de) la règle apprise proposée du chemin.
async fn rejeter(
    tx: &mut TransactionTenant,
    dossier: &crate::serveur::pipeline::DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "regle_imputation")?;
    // Verrou de la règle d'abord : une règle absente, d'un autre dossier ou d'un autre cabinet est
    // un 404 uniforme, avant même la lecture du corps. L'état relu sous verrou ne change pas
    // pendant la transition ; deux rejets (ou un rejet et une activation) simultanés se
    // sérialisent ici, le second relit l'état.
    let avant = base::verrouiller_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let Json(CorpsRejet { version, motif }) =
        Json::<CorpsRejet>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let motif = motif_valide(&motif)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "regle_imputation", id);
    if avant == "rejetee" {
        // Rejeu : même motif, la réponse initiale, rien d'écrit ; un autre motif est un conflit.
        let deja = base::rejet_de_la_regle(tx, id).await?.ok_or_else(donnee)?;
        if deja.motif != motif {
            return Err(conflit_etat());
        }
        let lue = base::lire_regle(tx, id).await?.ok_or_else(donnee)?;
        // Toute mutation laisse une trace (ADR 0014) : le rejeu aussi, sans rien écrire d'autre.
        trace.donnees.push(("rejeu", "oui".to_owned()));
        return Ok(Resultat {
            reponse: (StatusCode::OK, Json(vue_rejet(&lue, &deja, true))).into_response(),
            traces: vec![trace],
        });
    }
    if avant != "proposee" {
        return Err(conflit_etat());
    }
    let regle = base::lire_regle(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    if regle.version != version {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::RegleImputationPerimee,
            nombre: None,
        });
    }
    let par = tx.contexte().id_utilisateur().uuid();
    if !base::rejeter_regle(tx, id, version, &motif, par, instant(requete)).await? {
        return Err(conflit_etat());
    }
    let lue = base::lire_regle(tx, id).await?.ok_or_else(donnee)?;
    let rejet = base::rejet_de_la_regle(tx, id).await?.ok_or_else(donnee)?;
    // Audit : identifiants, origine, nombre de corrections ; jamais le motif ni le critère.
    trace.donnees.push(("origine", lue.origine.clone()));
    trace
        .donnees
        .push(("corrections", lue.corrections.to_string()));
    trace
        .champs
        .push(("etat", Some(avant), Some("rejetee".to_owned())));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue_rejet(&lue, &rejet, false))).into_response(),
        traces: vec![trace],
    })
}

fn vue_rejet(regle: &RegleLue, inscrit: &base::RejetLu, rejeu: bool) -> VueRejet {
    VueRejet {
        regle: vue(regle),
        motif: inscrit.motif.clone(),
        rejete_par: inscrit.par.to_string(),
        rejete_le: interne::instant(inscrit.le),
        deja_rejetee: rejeu,
    }
}
