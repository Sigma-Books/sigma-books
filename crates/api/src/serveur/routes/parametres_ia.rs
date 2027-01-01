//! Paramètres IA du dossier : lecture et écriture (L4, PR 17-2 ; ADR 0036 point 2, amendement de la
//! PR 17-2 ; spec §20 et plan C14 « activer ou désactiver l'IA d'un dossier » ; migration `0701`).
//!
//! # Ce que le cabinet règle, et ce qui reste à l'instance
//! **Par dossier** (colonnes de `parametre_ia_dossier`, toutes facultatives : `null` = pas de réglage,
//! donc la valeur du paquet de données `parametres-ia.toml` quand il en chiffre une (lecture :
//! `defauts`, cinq paramètres), sinon le comportement documenté de la fonction, dont les défauts de
//! rapprochement et d'engagement du code) : l'interrupteur IA **du dossier** (`ia_active_dossier` : l'IA
//! ne s'exécute que si l'instance et la politique de localisation le permettent aussi) ; quatre restrictions de la politique de localisation (un dossier ne
//! peut que **restreindre** : `ia::evaluer` intersecte, jamais d'élargissement) ; les seuils de
//! l'imputation (immobilisation, exemples d'historique, contrôle de montant), du doublon logique, des
//! rapprochements, des règles apprises (corrections avant proposition, suspension). **À l'instance,
//! jamais exposés en écriture** : `SIGMA_IA_ACTIVEE`, la politique de localisation d'instance
//! (fournisseurs, régions, étapes), les plafonds de coût, de pièces et de pages par cabinet et par
//! dossier, l'attestation de transfert, les limites du bac à sable ; le plafond d'instance reste maître.
//! `ia_active_dossier` n'est **que** l'interrupteur du dossier : l'IA ne s'exécute que si l'instance et la
//! politique de localisation la permettent aussi (ADR 0036 point 2).
//!
//! # Droits
//! Lecture `ConsulterParametresIa` : les quatre rôles du cabinet, jamais le client. Écriture
//! `ParametrerIaDossier` : administrateur seul (plan C14 : « administrateur pour interrupteurs »). Le
//! rôle est relu en base (défense en profondeur). Règle absolue 6 : `sigma_ia` n'a que `SELECT` sur la
//! table (`0612`, `0701`) : l'IA ne peut ni s'activer ni régler ses seuils.
//!
//! # Écriture
//! `POST` avec `{"version": n, …}` : seuls les paramètres cités changent (`null` = retour à l'absence de
//! réglage). `version` : celle de la lecture (0 : aucun réglage encore) ; sur une autre version,
//! 409 `parametre_ia_perime` (verrou optimiste, ligne verrouillée `FOR UPDATE` avant l'écriture).
//! **Idempotent** : si tout ce que le corps demande est déjà en place, 200 `inchange` sans écriture
//! (quelle que soit la version), une trace de rejeu. Bornes : celles des `CHECK` de la table (422
//! `parametre_ia_invalide`, `ligne` = rang du paramètre dans la lecture ; une valeur qui dépasse sa colonne
//! numérique est refusée **avant** l'écriture, avec le même rang). Les valeurs décimales
//! s'écrivent en **texte** (règle absolue 2).
//!
//! # Audit
//! Une entrée chaînée du dossier par écriture : pour chaque paramètre changé, son nom, l'ancienne et
//! la nouvelle valeur (réglages techniques, aucune donnée personnelle), et la version.
//!
//! Moteurs de référence (ouverts le 2026-12-31) : Odoo `res.config.settings`, écriture réservée à
//! l'administrateur (`odoo/odoo/addons/base/models/res_config.py:367`) sans contrôle de version
//! (`set_values`, `:298`) ; Tryton `account.configuration`, singleton par société
//! (`tryton/modules/account/configuration.py:15-16`), bornes en `domain` de champ (`:19-23`), sans audit des
//! valeurs. **Choix Sigma** pour le verrou optimiste, les bornes en base et l'audit chaîné.

use std::sync::OnceLock;

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::str::FromStr;

use super::pieces::parametres;
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::RefusSaisie;
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::base::parametres_ia::{self as base, Ecriture, Reglages, ReglagesLus};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit};
use crate::serveur::pipeline::Garde;

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Lecture des paramètres du dossier.
    Lire,
    /// Écriture (administrateur).
    Ecrire,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "parametres_ia",
    routes: ROUTES,
    champs_journal: &[],
};

const CHEMIN: &str = "/api/cabinets/{cabinet}/dossiers/{dossier}/parametres-ia";

const fn route(methode: Methode, action: Action, cas: Cas) -> Route {
    Route {
        methode,
        chemin: CHEMIN,
        action: ActionRoute::Cabinet(action),
        portee: Portee::Dossier,
        cas_usage: CasUsage::ParametresIa(cas),
    }
}

/// Routes du module : lecture `ConsulterParametresIa`, écriture `ParametrerIaDossier`.
pub const ROUTES: &[Route] = &[
    route(Methode::Get, Action::ConsulterParametresIa, Cas::Lire),
    route(Methode::Post, Action::ParametrerIaDossier, Cas::Ecrire),
];

/// Paramètres de la lecture, **dans l'ordre** de la réponse : le rang (à partir de 1) d'un paramètre
/// est le `ligne` d'un refus de valeur.
pub const CHAMPS: [&str; 20] = [
    "ia_active_dossier",
    "fournisseurs",
    "regions",
    "etapes",
    "classes",
    "seuil_immobilisation",
    "exemples_historique_max",
    "montant_comparables_min",
    "montant_ecarts_types",
    "montant_fenetre_max",
    "doublon_fenetre_jours",
    "rapprochement_fenetre_jours",
    "rapprochement_reference_min",
    "engagement_fenetre_jours",
    "engagement_ecart_pourcent",
    "engagement_frais_montants",
    "corrections_avant_regle",
    "regle_seuil_suspension",
    "regle_fenetre_suspension",
    "regle_echantillon_suspension",
];

/// Paramètre du paquet de données (`parametres-ia.toml`) qui donne la valeur par défaut d'un
/// paramètre du dossier ; les autres n'ont pas de valeur par défaut chiffrée.
const CODES_PAQUET: [(&str, &str); 5] = [
    ("exemples_historique_max", "exemples_historique_maximum"),
    ("corrections_avant_regle", "corrections_avant_regle"),
    ("regle_seuil_suspension", "seuil_suspension_regle"),
    ("regle_fenetre_suspension", "fenetre_suspension_regle"),
    (
        "regle_echantillon_suspension",
        "echantillon_minimal_suspension",
    ),
];

/// Échelle des colonnes décimales (`numeric(p, s)` de `0627` et `0659`) : au-delà, la base arrondirait
/// en silence ; la valeur est refusée.
const ECHELLE_SEUIL: u32 = 8;
const ECHELLE_ECARTS: u32 = 3;
const ECHELLE_POURCENT: u32 = 2;
/// Chiffres de la partie entière des mêmes colonnes : au-delà, la base refuse (`22003`), donc la route
/// refuse avant d'écrire, avec le rang du paramètre.
const ENTIERS_SEUIL: u32 = 12;
const ENTIERS_ECARTS: u32 = 3;
const ENTIERS_POURCENT: u32 = 3;

// --- Corps et vues -----------------------------------------------------------------------------

/// Ce que le corps demande d'un paramètre nullable : ne pas y toucher (champ absent), revenir à la
/// valeur du paquet (`null`), ou le poser.
#[derive(Debug, Default)]
enum Modif<T> {
    #[default]
    Absent,
    Defaut,
    Valeur(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Modif<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Option::<T>::deserialize(d)?.map_or(Self::Defaut, Self::Valeur))
    }
}

impl<T> Modif<T> {
    /// Applique la demande à `cible`, la valeur passant par `convertir` (validation).
    fn vers<U>(
        self,
        cible: &mut Option<U>,
        convertir: impl FnOnce(T) -> Result<U, ErreurApi>,
    ) -> Result<(), ErreurApi> {
        match self {
            Self::Absent => {}
            Self::Defaut => *cible = None,
            Self::Valeur(v) => *cible = Some(convertir(v)?),
        }
        Ok(())
    }
}

/// Booléen **non nul** : `null` est refusé (l'interrupteur n'a pas de valeur « par défaut »).
fn non_nul<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Corps {
    version: i32,
    #[serde(default, deserialize_with = "non_nul")]
    ia_active_dossier: Option<bool>,
    #[serde(default)]
    fournisseurs: Modif<Vec<String>>,
    #[serde(default)]
    regions: Modif<Vec<String>>,
    #[serde(default)]
    etapes: Modif<Vec<String>>,
    #[serde(default)]
    classes: Modif<Vec<String>>,
    #[serde(default)]
    seuil_immobilisation: Modif<String>,
    #[serde(default)]
    exemples_historique_max: Modif<i32>,
    #[serde(default)]
    montant_comparables_min: Modif<i32>,
    #[serde(default)]
    montant_ecarts_types: Modif<String>,
    #[serde(default)]
    montant_fenetre_max: Modif<i32>,
    #[serde(default)]
    doublon_fenetre_jours: Modif<i32>,
    #[serde(default)]
    rapprochement_fenetre_jours: Modif<i32>,
    #[serde(default)]
    rapprochement_reference_min: Modif<i32>,
    #[serde(default)]
    engagement_fenetre_jours: Modif<i32>,
    #[serde(default)]
    engagement_ecart_pourcent: Modif<String>,
    #[serde(default)]
    engagement_frais_montants: Modif<Vec<String>>,
    #[serde(default)]
    corrections_avant_regle: Modif<i32>,
    #[serde(default)]
    regle_seuil_suspension: Modif<i32>,
    #[serde(default)]
    regle_fenetre_suspension: Modif<i32>,
    #[serde(default)]
    regle_echantillon_suspension: Modif<i32>,
}

#[derive(Debug, Serialize)]
struct Vue {
    version: i32,
    /// Les paramètres, dans l'ordre de [`CHAMPS`] ; `null` = pas de réglage du dossier.
    parametres: Value,
    /// Valeur par défaut du paquet de données de chaque paramètre qui en a une (sinon `null`).
    defauts: Value,
    modifie_par: Option<String>,
    modifie_le: Option<String>,
    /// Écriture : rien n'a changé (le corps demandait l'état déjà en place).
    #[serde(skip_serializing_if = "Option::is_none")]
    inchange: Option<bool>,
}

fn invalide(champ: &str) -> ErreurApi {
    let ligne = CHAMPS
        .iter()
        .position(|c| *c == champ)
        .and_then(|p| u32::try_from(p + 1).ok());
    ErreurApi::Saisie {
        refus: RefusSaisie::ParametreIaInvalide,
        ligne,
    }
}

fn donnee() -> ErreurApi {
    ErreurApi::Interne(crate::serveur::erreur::CategorieErreur::Donnee)
}

/// Valeurs par défaut du paquet (socle commun, `parametres-ia.toml`), chargées une fois. Un paquet
/// illisible est une **erreur** (jamais des défauts absents présentés comme « sans valeur »).
fn defauts_du_paquet() -> Result<&'static [(&'static str, Option<u32>)], ErreurApi> {
    type Defauts = Vec<(&'static str, Option<u32>)>;
    static DEFAUTS: OnceLock<Option<Defauts>> = OnceLock::new();
    DEFAUTS
        .get_or_init(|| {
            let p = syscohada::Referentiel::officiel()
                .ok()?
                .parametres_ia()
                .ok()?;
            Some(
                CODES_PAQUET
                    .iter()
                    .map(|(champ, code)| (*champ, p.valeur(code)))
                    .collect(),
            )
        })
        .as_deref()
        .ok_or_else(donnee)
}

/// Texte d'audit et de comparaison d'un paramètre (décimaux normalisés, listes jointes par `,`).
fn texte<T: ToString>(v: Option<&T>) -> Option<String> {
    v.map(ToString::to_string)
}

fn liste(v: Option<&Vec<String>>) -> Option<String> {
    v.map(|l| l.join(","))
}

fn decimal(v: Option<&Decimal>) -> Option<String> {
    v.map(|d| d.normalize().to_string())
}

/// Les valeurs de [`CHAMPS`], en texte, dans le même ordre.
fn valeurs(r: &Reglages) -> [Option<String>; 20] {
    [
        Some(r.ia_active.to_string()),
        liste(r.fournisseurs.as_ref()),
        liste(r.regions.as_ref()),
        liste(r.etapes.as_ref()),
        liste(r.classes.as_ref()),
        decimal(r.seuil_immobilisation.as_ref()),
        texte(r.exemples_historique_max.as_ref()),
        texte(r.montant_comparables_min.as_ref()),
        decimal(r.montant_ecarts_types.as_ref()),
        texte(r.montant_fenetre_max.as_ref()),
        texte(r.doublon_fenetre_jours.as_ref()),
        texte(r.rapprochement_fenetre_jours.as_ref()),
        texte(r.rapprochement_reference_min.as_ref()),
        texte(r.engagement_fenetre_jours.as_ref()),
        decimal(r.engagement_ecart_pourcent.as_ref()),
        r.engagement_frais_montants.as_ref().map(|l| {
            l.iter()
                .map(|d| d.normalize().to_string())
                .collect::<Vec<_>>()
                .join(",")
        }),
        texte(r.corrections_avant_regle.as_ref()),
        texte(r.regle_seuil_suspension.as_ref()),
        texte(r.regle_fenetre_suspension.as_ref()),
        texte(r.regle_echantillon_suspension.as_ref()),
    ]
}

fn parametres_json(r: &Reglages) -> Value {
    let frais = r.engagement_frais_montants.as_ref().map(|l| {
        l.iter()
            .map(|d| d.normalize().to_string())
            .collect::<Vec<_>>()
    });
    json!({
        "ia_active_dossier": r.ia_active,
        "fournisseurs": r.fournisseurs,
        "regions": r.regions,
        "etapes": r.etapes,
        "classes": r.classes,
        "seuil_immobilisation": decimal(r.seuil_immobilisation.as_ref()),
        "exemples_historique_max": r.exemples_historique_max,
        "montant_comparables_min": r.montant_comparables_min,
        "montant_ecarts_types": decimal(r.montant_ecarts_types.as_ref()),
        "montant_fenetre_max": r.montant_fenetre_max,
        "doublon_fenetre_jours": r.doublon_fenetre_jours,
        "rapprochement_fenetre_jours": r.rapprochement_fenetre_jours,
        "rapprochement_reference_min": r.rapprochement_reference_min,
        "engagement_fenetre_jours": r.engagement_fenetre_jours,
        "engagement_ecart_pourcent": decimal(r.engagement_ecart_pourcent.as_ref()),
        "engagement_frais_montants": frais,
        "corrections_avant_regle": r.corrections_avant_regle,
        "regle_seuil_suspension": r.regle_seuil_suspension,
        "regle_fenetre_suspension": r.regle_fenetre_suspension,
        "regle_echantillon_suspension": r.regle_echantillon_suspension,
    })
}

fn vue(l: &ReglagesLus, inchange: Option<bool>) -> Result<Vue, ErreurApi> {
    let defauts: serde_json::Map<String, Value> = defauts_du_paquet()?
        .iter()
        .map(|(champ, v)| ((*champ).to_owned(), json!(v)))
        .collect();
    Ok(Vue {
        version: l.version,
        parametres: parametres_json(&l.reglages),
        defauts: Value::Object(defauts),
        modifie_par: l.modifie_par.map(|u| u.to_string()),
        modifie_le: l.modifie_le.map(interne::instant),
        inchange,
    })
}

// --- Validation et application du corps --------------------------------------------------------

/// Nom logique d'une liste de restriction : `[a-z0-9_]{1,40}` (comme le `CHECK` de la table, mais
/// sans attendre la base : un octet nul ferait échouer l'instruction autrement qu'en `23514`).
fn nom_logique(t: &str) -> bool {
    (1..=40).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Noms d'une liste de restriction, au plus : 20 noms de 40 octets tiennent dans une valeur d'audit
/// (1 000 octets) ; la table en admet 50 (choix Sigma : une politique d'instance en compte quelques-uns).
const LISTE_MAX: usize = 20;

fn liste_valide(champ: &str, l: Vec<String>) -> Result<Vec<String>, ErreurApi> {
    if l.len() <= LISTE_MAX && l.iter().all(|t| nom_logique(t)) {
        Ok(l)
    } else {
        Err(invalide(champ))
    }
}

fn decimal_valide(champ: &str, t: &str, colonne: (u32, u32)) -> Result<Decimal, ErreurApi> {
    let (echelle, entiers) = colonne;
    let d = Decimal::from_str(t).map_err(|_| invalide(champ))?;
    let plafond = Decimal::from(10_i64.pow(entiers));
    if d.scale() > echelle || d.abs() >= plafond {
        return Err(invalide(champ));
    }
    Ok(d)
}

/// Le réglage courant, modifié par les seuls paramètres cités par le corps.
fn appliquer(courant: &Reglages, c: Corps) -> Result<Reglages, ErreurApi> {
    let mut r = courant.clone();
    if let Some(v) = c.ia_active_dossier {
        r.ia_active = v;
    }
    c.fournisseurs
        .vers(&mut r.fournisseurs, |l| liste_valide("fournisseurs", l))?;
    c.regions
        .vers(&mut r.regions, |l| liste_valide("regions", l))?;
    c.etapes
        .vers(&mut r.etapes, |l| liste_valide("etapes", l))?;
    c.classes
        .vers(&mut r.classes, |l| liste_valide("classes", l))?;
    c.seuil_immobilisation
        .vers(&mut r.seuil_immobilisation, |t| {
            decimal_valide("seuil_immobilisation", &t, (ECHELLE_SEUIL, ENTIERS_SEUIL))
        })?;
    c.montant_ecarts_types
        .vers(&mut r.montant_ecarts_types, |t| {
            decimal_valide("montant_ecarts_types", &t, (ECHELLE_ECARTS, ENTIERS_ECARTS))
        })?;
    c.engagement_ecart_pourcent
        .vers(&mut r.engagement_ecart_pourcent, |t| {
            decimal_valide(
                "engagement_ecart_pourcent",
                &t,
                (ECHELLE_POURCENT, ENTIERS_POURCENT),
            )
        })?;
    c.engagement_frais_montants
        .vers(&mut r.engagement_frais_montants, |l| {
            l.iter()
                .map(|t| Decimal::from_str(t).map_err(|_| invalide("engagement_frais_montants")))
                .collect()
        })?;
    let entier = Ok;
    c.exemples_historique_max
        .vers(&mut r.exemples_historique_max, entier)?;
    c.montant_comparables_min
        .vers(&mut r.montant_comparables_min, entier)?;
    c.montant_fenetre_max
        .vers(&mut r.montant_fenetre_max, entier)?;
    c.doublon_fenetre_jours
        .vers(&mut r.doublon_fenetre_jours, entier)?;
    c.rapprochement_fenetre_jours
        .vers(&mut r.rapprochement_fenetre_jours, entier)?;
    c.rapprochement_reference_min
        .vers(&mut r.rapprochement_reference_min, entier)?;
    c.engagement_fenetre_jours
        .vers(&mut r.engagement_fenetre_jours, entier)?;
    c.corrections_avant_regle
        .vers(&mut r.corrections_avant_regle, entier)?;
    c.regle_seuil_suspension
        .vers(&mut r.regle_seuil_suspension, entier)?;
    c.regle_fenetre_suspension
        .vers(&mut r.regle_fenetre_suspension, entier)?;
    c.regle_echantillon_suspension
        .vers(&mut r.regle_echantillon_suspension, entier)?;
    Ok(r)
}

/// Paramètre dont la contrainte de la base porte le nom (`parametre_ia_dossier_<colonne>_check`,
/// ou les trois du contrôle de montant ensemble).
fn champ_de_la_contrainte(nom: Option<&str>) -> Option<&'static str> {
    let nom = nom?;
    if nom == "parametre_ia_montant_ensemble" {
        return Some("montant_comparables_min");
    }
    let colonne = nom
        .strip_prefix("parametre_ia_dossier_")?
        .strip_suffix("_check")?;
    CHAMPS.iter().copied().find(|c| *c == colonne)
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
    parametres(requete.parametres, &[])?;
    match cas {
        Cas::Lire => {
            exiger_role(
                tx,
                &[
                    Role::Administrateur,
                    Role::Valideur,
                    Role::Collaborateur,
                    Role::Auditeur,
                ],
            )
            .await?;
            let l = base::lire(tx).await?;
            Ok(Resultat {
                reponse: (StatusCode::OK, Json(vue(&l, None)?)).into_response(),
                traces: Vec::new(),
            })
        }
        Cas::Ecrire => {
            exiger_role(tx, &[Role::Administrateur]).await?;
            ecrire(tx, dossier_id.uuid(), &dossier, requete).await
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

async fn ecrire(
    tx: &mut TransactionTenant,
    dossier_uuid: uuid::Uuid,
    dossier: &crate::serveur::pipeline::DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let Json(corps) =
        Json::<Corps>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let version = corps.version;
    if version < 0 {
        return Err(ErreurApi::RequeteInvalide);
    }
    // Verrou de la ligne d'abord : deux écritures simultanées se suivent, la seconde relit la version.
    let avant = base::verrouiller(tx).await?;
    let cible = appliquer(&avant.reglages, corps)?;
    let (anciennes, nouvelles) = (valeurs(&avant.reglages), valeurs(&cible));
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "parametres_ia",
        dossier_uuid,
    );
    if anciennes == nouvelles {
        // Rejeu ou demande sans effet : rien d'écrit, la réponse de l'état en place. Toute mutation
        // laisse une trace (ADR 0014) : celle-ci le dit.
        trace.donnees.push(("rejeu", "oui".to_owned()));
        return Ok(Resultat {
            reponse: (StatusCode::OK, Json(vue(&avant, Some(true))?)).into_response(),
            traces: vec![trace],
        });
    }
    if version != avant.version {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ParametresIaPerimes,
            nombre: None,
        });
    }
    let par = tx.contexte().id_utilisateur().uuid();
    let nouvelle = match base::ecrire(tx, &cible, version, par, instant(requete)).await? {
        Ecriture::Ecrite(n) => n,
        Ecriture::Perimee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::ParametresIaPerimes,
                nombre: None,
            });
        }
        Ecriture::Refusee(contrainte) => {
            return Err(match champ_de_la_contrainte(contrainte.as_deref()) {
                Some(champ) => invalide(champ),
                None => ErreurApi::Saisie {
                    refus: RefusSaisie::ParametreIaInvalide,
                    ligne: None,
                },
            });
        }
    };
    let apres = base::lire(tx).await?;
    if apres.version != nouvelle {
        return Err(donnee());
    }
    // Audit : pour chaque paramètre changé, l'ancienne et la nouvelle valeur (réglages techniques).
    for ((nom, ancien), nouveau) in CHAMPS.iter().zip(anciennes).zip(nouvelles) {
        if ancien != nouveau {
            trace.champs.push((nom, ancien, nouveau));
        }
    }
    trace.donnees.push(("version", nouvelle.to_string()));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue(&apres, Some(false))?)).into_response(),
        traces: vec![trace],
    })
}

fn instant(requete: &Requete<'_>) -> time::OffsetDateTime {
    let i = requete.horloge.maintenant();
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}
