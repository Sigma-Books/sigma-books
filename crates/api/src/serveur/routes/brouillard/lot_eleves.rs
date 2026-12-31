//! Validation par lot des « élevés » de la file de validation (L4 PR 16a-2, L4-32 ; ADR 0039
//! point 6, amendement de la PR 16a ; ADR 0021 ; spec §8.7, §20 ; B'3, IA14).
//!
//! Acte **humain explicite** : `ValiderParLot` (administrateur ou valideur, ré-authentification,
//! séparation des tâches par brouillon), jamais appelé par l'IA ni par une tâche (règle absolue 6).
//! Le niveau « élevé » ne rend que **éligible** : l'éligibilité affichée par `GET …/file-validation`
//! est **rejouée ici sous verrou**, par la même fonction ([`motifs_ineligibilite`]).
//!
//! # Déroulement
//! Calendrier, brouillons demandés (`FOR UPDATE`, par identifiant croissant), rôle relu, **une seule
//! décision Cedar** sur le dossier et les brouillons présents (séparation des tâches, délégation),
//! puis, pour les brouillons retenus (version attendue fournie par le client), comptes, tiers (ceux
//! des lignes **et** ceux des propositions de l'IA, ordre croissant, ADR 0020) et pièces
//! (`FOR SHARE`), et **relecture des faits dans la transaction** ([`super::lot::valider_retenus`]) ;
//! chaque brouillon est validé par le chemin de la validation unitaire (aucune écriture construite
//! à côté).
//!
//! # Tout ou rien (ADR 0021 décision 1, ADR 0039)
//! Comme le lot L2, un seul refus (identifiant absent, d'un autre dossier ou cabinet, non `ia`,
//! niveau abaissé, alerte, doublon, tiers inactif, pièce absorbée, version périmée, validation
//! refusée) n'écrit **rien** et rend `409 lot_refuse` : chaque brouillon refusé y figure, avec les codes de la première étape
//! qui l'a refusé seulement (périmé ou absent, puis éligibilité, puis contrôles de forme), comme le lot L2 ;
//! un identifiant d'un autre dossier ou cabinet porte le même code qu'un inconnu
//! (`brouillon_absent`). Un refus global (rôle, session, Cedar, séparation des tâches) est un 403
//! ou 404 global. Un brouillon **déjà validé** (rejeu : devenu l'écriture de même identifiant)
//! n'est pas un refus : `deja_valide`, sans nouvelle écriture ; si tous le sont, `200` sans
//! écriture (idempotent).
//!
//! # Audit
//! Une entrée par validation (mêmes champs que la validation par lot L2) et une entrée de synthèse
//! listant les identifiants validés. Un lot refusé annule la transaction (ADR 0011) : il ne laisse
//! qu'une ligne du journal applicatif (nombre et codes).

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::lot::{Mode, exiger_valideur_de_lot, valider_retenus};
use super::validation::VueValidation;
use super::{corps, sans_parametres};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{self, BrouillonStocke};
use crate::base::file_validation::ecritures_validees;
use crate::base::organisation::lire_cabinet;
use crate::base::validation as base;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, RefusLot, reponse_lot_refuse};
use crate::serveur::pipeline::{DossierAutorise, Garde};
use crate::serveur::routes::{Requete, Resultat};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsLot {
    brouillons: Vec<Element>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Element {
    brouillon: String,
    /// Version affichée par la file : verrou optimiste.
    version: i32,
}

#[derive(Debug, Serialize)]
struct VueElement {
    brouillon: String,
    /// `valide` ou `deja_valide` (un lot refusé n'a pas de `200`).
    resultat: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    numero: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rang: Option<i64>,
}

#[derive(Debug, Serialize)]
struct VueLot {
    elements: Vec<VueElement>,
    valides: usize,
    deja_valides: usize,
}

/// Liste fermée des identifiants du corps : canoniques, sans doublon, de 1 au plafond d'instance.
fn elements(requete: &Requete<'_>) -> Result<Vec<(Uuid, i32)>, ErreurApi> {
    let CorpsLot { brouillons } = corps(requete.corps)?;
    if brouillons.is_empty() {
        return Err(ErreurApi::RequeteInvalide);
    }
    // Plafond d'instance : code propre (`lot_trop_grand`), le plafond est lu dans `GET …/file-validation`.
    if brouillons.len() > requete.lot_eleves_max {
        return Err(ErreurApi::LotTropGrand);
    }
    let mut vus = BTreeSet::new();
    let mut liste = Vec::with_capacity(brouillons.len());
    for e in brouillons {
        let id: Uuid = e
            .brouillon
            .parse()
            .map_err(|_| ErreurApi::RequeteInvalide)?;
        if id.to_string() != e.brouillon || !vus.insert(id) {
            return Err(ErreurApi::RequeteInvalide);
        }
        liste.push((id, e.version));
    }
    Ok(liste)
}

/// Un élément par identifiant demandé, dans l'ordre de la requête (lot accepté : tout est `valide`
/// ou `deja_valide`).
fn vue_des_elements(demandees: &[(Uuid, i32)], vues: &[VueValidation]) -> Vec<VueElement> {
    let valides: BTreeMap<&str, &VueValidation> = vues.iter().map(|v| (v.id.as_str(), v)).collect();
    demandees
        .iter()
        .map(|(id, _)| {
            let v = valides.get(id.to_string().as_str());
            VueElement {
                brouillon: id.to_string(),
                resultat: if v.is_some() { "valide" } else { "deja_valide" },
                numero: v.map(|v| v.numero.clone()),
                rang: v.map(|v| v.rang),
            }
        })
        .collect()
}

/// Tous les refus, dans l'ordre de la requête puis des codes (réponse déterministe).
fn trier_refus(demandees: &[(Uuid, i32)], mut refus: Vec<RefusLot>) -> Vec<RefusLot> {
    let rang = |id: Uuid| demandees.iter().position(|(d, _)| *d == id);
    refus.sort_by(|a, b| (rang(a.ecriture), a.code).cmp(&(rang(b.ecriture), b.code)));
    refus.dedup_by(|a, b| a.ecriture == b.ecriture && a.code == b.code);
    refus
}

#[allow(clippy::too_many_lines)]
pub(super) async fn valider(
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let demandees = elements(requete)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    // Ré-authentification : recontrôlée ici, même si Cedar se trompait.
    if !garde.session_fraiche() {
        return Err(ErreurApi::Interdit);
    }

    // Verrous, dans l'ordre de l'ADR 0020 : calendrier, puis brouillons par identifiant. Les
    // brouillons verrouillés ne peuvent plus disparaître : l'ensemble des présents est stable.
    base::verrouiller_calendrier(tx).await?;
    let mut tries: Vec<Uuid> = demandees.iter().map(|(id, _)| *id).collect();
    tries.sort_unstable();
    let mut versions = BTreeMap::new();
    for id in &tries {
        if let Some(v) = brouillard::verrouiller(tx, *id).await? {
            versions.insert(*id, v);
        }
    }
    // Rôle relu **après** les verrous : administrateur ou valideur seulement (jamais de délégation).
    exiger_valideur_de_lot(tx).await?;

    // Décision Cedar **unique**, sur le dossier et sur les brouillons présents (séparation des
    // tâches, délégation) : un refus est global (403), jamais réparti entre les éléments. Un
    // identifiant absent, d'un autre dossier ou d'un autre cabinet n'est pas décidé : il est
    // refusé plus bas par le même code, sans rien révéler.
    let presents: Vec<Uuid> = tries
        .iter()
        .copied()
        .filter(|id| versions.contains_key(id))
        .collect();
    if !presents.is_empty() {
        garde.decider_lot(tx, dossier.id(), &presents).await?;
    }
    let cabinet = lire_cabinet(tx).await?.ok_or(ErreurApi::Introuvable)?;

    let mut refus: Vec<RefusLot> = Vec::new();
    let mut candidates: Vec<BrouillonStocke> = Vec::new();
    let mut absents: Vec<Uuid> = Vec::new();
    for (id, version) in &demandees {
        let Some(b) = brouillard::lire(tx, *id).await? else {
            absents.push(*id);
            continue;
        };
        // Séparation des tâches relue sous verrou : refus global, comme le lot L2.
        if cabinet.separation_taches && b.contributeurs.contains(&utilisateur) {
            return Err(ErreurApi::Interdit);
        }
        if versions.get(id) == Some(version) {
            candidates.push(b);
        } else {
            refus.push(RefusLot {
                ecriture: *id,
                code: MotifConflit::BrouillonPerime.code(),
            });
        }
    }
    // Absent du brouillard : déjà validé (devenu l'écriture de même identifiant, rejeu : pas un
    // refus) ou inconnu (même code qu'un identifiant d'un autre dossier ou cabinet).
    let deja: BTreeSet<Uuid> = ecritures_validees(tx, &absents)
        .await?
        .into_iter()
        .collect();
    for id in absents.iter().filter(|id| !deja.contains(id)) {
        refus.push(RefusLot {
            ecriture: *id,
            code: "brouillon_absent",
        });
    }

    let sortie = valider_retenus(
        tx,
        dossier,
        requete,
        candidates,
        refus,
        Mode {
            eligibilite: true,
            operation: "validation_lot_eleves",
        },
    )
    .await?;
    // Tout ou rien (ADR 0021) : un seul refus et rien n'est écrit, le 409 les liste tous. La
    // réponse d'erreur annule la transaction (pipeline) : seul le journal applicatif garde le
    // nombre et les codes, sans identifiant ni donnée comptable.
    if !sortie.refus.is_empty() {
        let refus = trier_refus(&demandees, sortie.refus);
        let codes: BTreeSet<&str> = refus.iter().map(|r| r.code).collect();
        tracing::info!(
            demandes = demandees.len(),
            refus = refus.len(),
            codes = ?codes,
            "lot des élevés refusé : rien n'est écrit"
        );
        return Ok(Resultat::lecture(reponse_lot_refuse(&refus)));
    }

    let elements = vue_des_elements(&demandees, &sortie.vues);
    let (n_valides, n_deja) = (sortie.vues.len(), deja.len());

    // Une entrée par validation (celles du chemin commun) et une de synthèse : les identifiants
    // des brouillons validés (un lot sans validation laisse aussi sa trace).
    let mut traces = sortie.traces;
    let mut synthese = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "dossier",
        dossier.id().uuid(),
    );
    synthese
        .donnees
        .push(("operation", "validation_lot_eleves".to_owned()));
    synthese
        .donnees
        .push(("demandes", demandees.len().to_string()));
    synthese.donnees.push((
        "valides",
        sortie
            .vues
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>()
            .join(","),
    ));
    synthese.donnees.push(("deja_valides", n_deja.to_string()));
    traces.push(synthese);
    Ok(Resultat {
        reponse: (
            StatusCode::OK,
            Json(VueLot {
                elements,
                valides: n_valides,
                deja_valides: n_deja,
            }),
        )
            .into_response(),
        traces,
    })
}
