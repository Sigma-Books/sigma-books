//! Adresse de dépôt par courriel d'un dossier : lecture de l'état, émission (ou régénération) et
//! révocation (L4, PR 14b-1 ; ADR 0042 point 6, ADR 0044 amendement du 2026-12-23 ; spec §19
//! « E-mail de dépôt : adresse unique par dossier » ; menaces F10.1 et F10.4). La **réception**
//! (webhook signé, dépôt des pièces, verdicts) est la PR 14b-2.
//!
//! # Droits
//! Action `GererAdresseDepot` (`roles/ia.cedar`, ADR 0037 point 6) : **administrateur** seul, sur
//! le dossier ; le rôle est relu en base (défense en profondeur). Un client du portail n'a aucune
//! de ces routes (il n'a pas `AccederDossier`, `Portee::Dossier` lui est fermée) ; l'acteur IA n'a
//! aucune de ces actions. La spec §20 est muette sur cette ligne : l'ADR 0037 la propose, à faire
//! amender par le mainteneur. Aucune ré-authentification (spec §21 ne la prévoit pas pour cette
//! action).
//!
//! # Ce que rend chaque route
//! - `GET …/depot-courriel` : `{ "active": bool, "id"?, "cree_le"? }`. **Jamais** l'adresse : elle
//!   n'est pas stockée (seule son empreinte l'est, que le rôle applicatif ne peut pas lire).
//! - `POST …/depot-courriel/adresse` : crée l'adresse ou **régénère** (la précédente est fermée,
//!   F10.4). 201 avec `{ "id", "adresse", "cree_le", "remplace" }` : c'est la **seule** fois où
//!   l'adresse se voit (`Cache-Control: no-store` sur toute l'API, `entetes.rs`). Aucune donnée
//!   personnelle : le domaine est un réglage d'instance.
//! - `DELETE …/depot-courriel/adresse` : ferme sans remplacer ; 404 s'il n'y a aucune adresse
//!   vivante.
//!
//! Sans `SIGMA_COURRIEL_DEPOT_DOMAINE`, les trois routes répondent 404 : la fonction n'existe pas
//! (comme le portail sans `SIGMA_URL_BASE_PORTAIL`, ADR 0042).
//!
//! # Audit
//! Émission et révocation sont inscrites à l'audit chaîné du dossier : identifiant de l'adresse,
//! identifiant de l'adresse fermée, motif. **Jamais** l'adresse, le jeton ni l'empreinte.

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Serialize;

use super::pieces::parametres;
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::depot_courriel::{self as base, JetonDepot};
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::erreur::ErreurApi;
use crate::serveur::pipeline::Garde;

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// État de l'adresse du dossier (vivante ou non).
    Lire,
    /// Émission d'une adresse neuve, la précédente étant fermée.
    Emettre,
    /// Fermeture de l'adresse vivante, sans remplacement.
    Revoquer,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "depot_courriel",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(Action::GererAdresseDepot),
        portee: Portee::Dossier,
        cas_usage: CasUsage::DepotCourriel(cas),
    }
}

/// Routes du module, toutes décidées par `GererAdresseDepot` sur le dossier du chemin.
pub const ROUTES: &[Route] = &[
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel",
        Cas::Lire,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel/adresse",
        Cas::Emettre,
    ),
    route(
        Methode::Delete,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel/adresse",
        Cas::Revoquer,
    ),
];

// --- Réglages d'instance -----------------------------------------------------------------------

/// Réglages du dépôt par courriel (jamais propres à un pays).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReglagesDepotCourriel {
    /// Domaine de réception des adresses de dépôt (`depot.exemple.invalid`), normalisé en
    /// minuscules. `None` : fonction inactive, les routes répondent 404.
    pub domaine: Option<String>,
}

/// Lit `SIGMA_COURRIEL_DEPOT_DOMAINE` (facultative). Le domaine est celui que l'exploitation fait
/// router vers le relais de messagerie (ADR 0044) : même liste blanche que les adresses saisies
/// (`crate::courriel`), au moins deux étiquettes ASCII, jamais `technique.invalid`.
///
/// # Errors
/// [`ErreurConfiguration::Invalide`] si la valeur n'est pas un nom de domaine admis.
pub fn configurer(
    env: &Environnement<'_>,
    r: &mut ReglagesDepotCourriel,
) -> Result<(), ErreurConfiguration> {
    const NOM: &str = "SIGMA_COURRIEL_DEPOT_DOMAINE";
    r.domaine = env
        .facultative(NOM)
        .map(|v| {
            crate::courriel::adresse(&format!("depot@{}", v.trim()))
                .and_then(|a| a.split_once('@').map(|(_, d)| d.to_owned()))
                .ok_or(ErreurConfiguration::Invalide(NOM))
        })
        .transpose()?;
    Ok(())
}

// --- Vues --------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueEtat {
    active: bool,
    id: Option<String>,
    cree_le: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueEmission {
    id: String,
    /// Adresse complète : visible **cette seule fois**.
    adresse: String,
    cree_le: String,
    /// Une adresse vivante a été fermée par cette émission.
    remplace: bool,
}

// --- Exécution ---------------------------------------------------------------------------------

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    // Fonction inactive : la route n'existe pas.
    let domaine = requete
        .depot_courriel
        .domaine
        .as_deref()
        .ok_or(ErreurApi::Introuvable)?;
    let dossier_id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    // Le dossier doit être visible de l'appelant (affectation) : 404 sinon.
    let dossier = lire_dossier_visible(tx, dossier_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let dossier = garde.dossier_du_chemin(dossier)?;
    // Défense en profondeur : l'administrateur actif, lu en base, en plus de la décision de Cedar.
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if appartenance.role != Role::Administrateur.nom() {
        return Err(ErreurApi::Interdit);
    }
    parametres(requete.parametres, &[])?;
    if !requete.corps.is_empty() {
        return Err(ErreurApi::RequeteInvalide);
    }
    let par = garde.utilisateur().uuid();
    let instant = micros(requete.horloge.maintenant());
    let portee = PorteeAudit::Dossier(dossier.id());
    match cas {
        Cas::Lire => {
            let vue = match base::adresse_vivante(tx).await? {
                Some(a) => VueEtat {
                    active: true,
                    id: Some(a.id.to_string()),
                    cree_le: Some(interne::instant(a.cree_le)),
                },
                None => VueEtat {
                    active: false,
                    id: None,
                    cree_le: None,
                },
            };
            Ok(Resultat::lecture(Json(vue).into_response()))
        }
        Cas::Emettre => {
            let jeton = JetonDepot::tirer()?;
            let e = base::remplacer(tx, par, &jeton.empreinte(), instant).await?;
            let mut trace = Trace::new(portee, "adresse_depot", e.nouvelle);
            trace.donnees.push(("issue", "emise".to_owned()));
            if let Some(fermee) = e.fermee {
                trace.donnees.push(("remplace", fermee.to_string()));
            }
            let vue = VueEmission {
                id: e.nouvelle.to_string(),
                adresse: format!("{}@{domaine}", jeton.partie_locale()),
                cree_le: interne::instant(instant),
                remplace: e.fermee.is_some(),
            };
            Ok(Resultat {
                reponse: (StatusCode::CREATED, Json(vue)).into_response(),
                traces: vec![trace],
            })
        }
        Cas::Revoquer => {
            let fermee = base::revoquer(tx, par, instant)
                .await?
                .ok_or(ErreurApi::Introuvable)?;
            let mut trace = Trace::new(portee, "adresse_depot", fermee);
            trace.donnees.push(("issue", "revoquee".to_owned()));
            Ok(Resultat {
                reponse: (StatusCode::OK, Json(serde_json::json!({}))).into_response(),
                traces: vec![trace],
            })
        }
    }
}

/// Instant tronqué à la microseconde (précision de `timestamptz`).
fn micros(i: time::OffsetDateTime) -> time::OffsetDateTime {
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lire(valeur: Option<&'static str>) -> Result<ReglagesDepotCourriel, ErreurConfiguration> {
        let f = move |_: &str| valeur.map(str::to_owned);
        let env = Environnement::new(&f);
        let mut r = ReglagesDepotCourriel::default();
        configurer(&env, &mut r).map(|()| r)
    }

    #[test]
    fn sans_domaine_la_fonction_est_inactive() {
        assert_eq!(lire(None).unwrap().domaine, None);
        assert_eq!(lire(Some("  ")).unwrap().domaine, None);
    }

    #[test]
    fn le_domaine_est_normalise_et_valide() {
        assert_eq!(
            lire(Some(" Depot.Exemple.INVALID "))
                .unwrap()
                .domaine
                .as_deref(),
            Some("depot.exemple.invalid")
        );
        for mauvais in [
            "sans-point",
            "a@b.invalid",
            "exemple.invalid/chemin",
            "exemple .invalid",
            "technique.invalid",
            "-a.invalid",
            "192.168.0.1",
            "exemple.invalid\r\nBcc: x@y.invalid",
        ] {
            assert!(lire(Some(mauvais)).is_err(), "{mauvais}");
        }
    }

    #[test]
    fn les_trois_routes_exigent_l_action_de_gestion() {
        for r in ROUTES {
            assert_eq!(r.action, ActionRoute::Cabinet(Action::GererAdresseDepot));
            assert_eq!(r.portee, Portee::Dossier);
        }
        assert_eq!(ROUTES.len(), 3);
    }
}
