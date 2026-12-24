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
//! - `DELETE …/depot-courriel/adresse` : ferme sans remplacer. **Idempotent** : 204 que l'adresse
//!   ait été fermée par cet appel, qu'elle l'ait été avant ou qu'il n'y en ait jamais eu ; 404
//!   seulement pour un dossier inconnu ou inaccessible (réponse uniforme). L'appel sans effet est
//!   tout de même tracé (issue `aucune`), la mutation laissant toujours une trace d'audit.
//!
//! Sans `SIGMA_COURRIEL_DEPOT_DOMAINE`, les trois routes répondent 404 : la fonction n'existe pas
//! (comme le portail sans `SIGMA_URL_BASE_PORTAIL`, ADR 0042).
//!
//! # Audit
//! Émission et révocation sont inscrites à l'audit chaîné du dossier : identifiant de l'adresse,
//! identifiant de l'adresse fermée, motif. **Jamais** l'adresse, le jeton ni l'empreinte.
//!
//! # Durée de vie du secret en mémoire
//! La partie locale n'existe que dans [`JetonDepot`] (effacé à la chute) et dans la vue de la
//! réponse, dont [`VueEmission`] efface le texte à la chute et dont `Debug` est masqué. Le corps
//! JSON, lui, est sérialisé par axum dans un tampon que nous ne maîtrisons pas (`Bytes`
//! partagé) : il ne peut pas être effacé de façon fiable. Résidu accepté : l'adresse n'est pas un
//! secret d'authentification de l'API (elle ne donne que le droit d'envoyer un courriel qui finit
//! au brouillard, ADR 0044), et le processus n'écrit ni ne journalise jamais ce corps.

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Serialize;
use zeroize::Zeroize;

use super::pieces::parametres;
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::depot_courriel::{self as base, JetonDepot, LONGUEUR_JETON};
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
            // Validé avec une partie locale de la longueur de celle que l'on émettra : l'adresse
            // générée (32 + 1 + domaine) ne doit jamais dépasser la borne des adresses.
            let local = "a".repeat(LONGUEUR_JETON);
            crate::courriel::adresse(&format!("{local}@{}", v.trim()))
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

#[derive(Serialize)]
struct VueEmission {
    id: String,
    /// Adresse complète : visible **cette seule fois**. Jamais dans `Debug`, effacée à la chute.
    adresse: String,
    cree_le: String,
    /// Une adresse vivante a été fermée par cette émission.
    remplace: bool,
}

impl std::fmt::Debug for VueEmission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VueEmission")
            .field("id", &self.id)
            .field("adresse", &"<masquée>")
            .field("cree_le", &self.cree_le)
            .field("remplace", &self.remplace)
            .finish()
    }
}

impl Drop for VueEmission {
    fn drop(&mut self) {
        self.adresse.zeroize();
    }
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
            // La partie locale est un tampon de plus : effacé dès l'adresse composée.
            let mut local = jeton.partie_locale();
            let adresse = format!("{local}@{domaine}");
            local.zeroize();
            let vue = VueEmission {
                id: e.nouvelle.to_string(),
                adresse,
                cree_le: interne::instant(e.cree_le),
                remplace: e.fermee.is_some(),
            };
            Ok(Resultat {
                reponse: (StatusCode::CREATED, Json(vue)).into_response(),
                traces: vec![trace],
            })
        }
        Cas::Revoquer => {
            // Idempotent : 204 que l'adresse soit fermée par cet appel, l'ait été avant ou n'ait
            // jamais existé. Sans effet, la trace porte le dossier (aucune adresse à citer).
            let trace = if let Some(fermee) = base::revoquer(tx, par, instant).await? {
                let mut t = Trace::new(portee, "adresse_depot", fermee);
                t.donnees.push(("issue", "revoquee".to_owned()));
                t
            } else {
                let mut t = Trace::new(portee, "adresse_depot", dossier.id().uuid());
                t.donnees.push(("issue", "aucune".to_owned()));
                t
            };
            Ok(Resultat {
                reponse: StatusCode::NO_CONTENT.into_response(),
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
    fn un_domaine_qui_ferait_depasser_la_borne_des_adresses_est_refuse() {
        // 254 caractères au plus pour « <32>@<domaine> » : domaine de 221 au plus.
        let etiquettes = |n: usize| {
            // Étiquettes de 60 caractères séparées par des points, terminées par `.invalid`.
            let mut d = String::new();
            while d.len() + 61 < n - ".invalid".len() {
                d.push_str(&"b".repeat(60));
                d.push('.');
            }
            let reste = n - ".invalid".len() - d.len();
            d.push_str(&"c".repeat(reste));
            d.push_str(".invalid");
            assert_eq!(d.len(), n);
            d
        };
        let limite = 254 - LONGUEUR_JETON - 1;
        let accepte = etiquettes(limite);
        let f = |_: &str| Some(accepte.clone());
        let mut r = ReglagesDepotCourriel::default();
        configurer(&Environnement::new(&f), &mut r).unwrap();
        assert_eq!(r.domaine.as_deref(), Some(accepte.as_str()));
        // Un caractère de plus, et jusqu'à 248 (que `depot@…` laissait passer) : refusé.
        for n in [limite + 1, 242, 248] {
            let trop = etiquettes(n);
            let f = |_: &str| Some(trop.clone());
            let mut r = ReglagesDepotCourriel::default();
            assert!(configurer(&Environnement::new(&f), &mut r).is_err(), "{n}");
        }
    }

    #[test]
    fn la_vue_d_emission_ne_montre_jamais_l_adresse() {
        let vue = VueEmission {
            id: "i".to_owned(),
            adresse: "secret0000000000000000000000000@depot.exemple.invalid".to_owned(),
            cree_le: "t".to_owned(),
            remplace: false,
        };
        let texte = format!("{vue:?} {vue:#?}");
        assert!(!texte.contains("secret"), "{texte}");
        assert!(!texte.contains("depot.exemple"), "{texte}");
        assert!(texte.contains("<masquée>"));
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
