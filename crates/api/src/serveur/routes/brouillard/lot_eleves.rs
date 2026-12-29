//! Validation par lot des « élevés » de la file de validation (L4 PR 16a-2, L4-32 ; ADR 0039
//! point 6, amendement de la PR 16a ; ADR 0021 ; spec §8.7, §20 ; B'3, IA14).
//!
//! Acte **humain explicite** : `ValiderParLot` (administrateur ou valideur, ré-authentification,
//! séparation des tâches par brouillon), jamais appelé par l'IA ni par une tâche (règle absolue 6).
//! Le niveau « élevé » ne rend que **éligible** : l'éligibilité affichée par `GET …/file-validation`
//! est **rejouée ici sous verrou**, par la même fonction ([`motifs_ineligibilite`]).
//!
//! # Déroulement
//! Calendrier, brouillons (`FOR UPDATE`, par identifiant), rôle, puis, pour les brouillons retenus
//! (version attendue fournie par le client), comptes, tiers et pièces (`FOR SHARE`) et **relecture
//! des faits dans la transaction** ([`super::lot::valider_retenus`]) ; chaque brouillon éligible est
//! validé par le chemin de la validation unitaire (aucune écriture construite à côté).
//!
//! # Résultat par brouillon, lot partiel
//! `200` avec un élément par identifiant demandé, dans l'ordre de la requête : `valide`
//! (numéro, rang), `deja_valide` (rejeu : le brouillon est devenu l'écriture de même identifiant,
//! pas une erreur) ou `refuse` (codes stables). Un refus propre à un brouillon (inéligible, version
//! périmée, séparation des tâches, validation refusée) **n'a aucun effet** et n'empêche pas les
//! autres ; tout refus global (rôle, session, erreur interne) annule l'ensemble. Un identifiant
//! absent, d'un autre dossier ou cabinet, ou non d'origine `ia` est refusé (`brouillon_absent`,
//! `origine_non_ia`), jamais omis ni distingué d'un inconnu.
//!
//! # Audit
//! Une entrée par validation (mêmes champs que la validation par lot L2) et une entrée de synthèse
//! du lot (nombres seulement) : un lot sans validation laisse sa trace.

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
use crate::serveur::erreur::{ErreurApi, MotifConflit, RefusLot};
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
    /// `valide`, `deja_valide` ou `refuse`.
    resultat: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    numero: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rang: Option<i64>,
    /// Codes stables des motifs de refus (vide sinon).
    motifs: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct VueLot {
    elements: Vec<VueElement>,
    valides: usize,
    deja_valides: usize,
    refuses: usize,
}

/// Liste fermée des identifiants du corps : canoniques, sans doublon, de 1 au plafond d'instance.
fn elements(requete: &Requete<'_>) -> Result<Vec<(Uuid, i32)>, ErreurApi> {
    let CorpsLot { brouillons } = corps(requete.corps)?;
    if brouillons.is_empty() || brouillons.len() > requete.lot_eleves_max {
        return Err(ErreurApi::RequeteInvalide);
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

/// Un élément par identifiant demandé, dans l'ordre de la requête, et les trois nombres.
fn vue_des_elements(
    demandees: &[(Uuid, i32)],
    vues: &[VueValidation],
    refus: &[RefusLot],
    deja: &BTreeSet<Uuid>,
    mut motifs: BTreeMap<Uuid, Vec<&'static str>>,
) -> (Vec<VueElement>, usize, usize, usize) {
    let valides: BTreeMap<&str, &VueValidation> = vues.iter().map(|v| (v.id.as_str(), v)).collect();
    let mut elements = Vec::with_capacity(demandees.len());
    let (mut n_valides, mut n_deja, mut n_refuses) = (0, 0, 0);
    for (id, _) in demandees {
        let element = if let Some(v) = valides.get(id.to_string().as_str()) {
            n_valides += 1;
            VueElement {
                brouillon: id.to_string(),
                resultat: "valide",
                numero: Some(v.numero.clone()),
                rang: Some(v.rang),
                motifs: Vec::new(),
            }
        } else if deja.contains(id) {
            n_deja += 1;
            VueElement {
                brouillon: id.to_string(),
                resultat: "deja_valide",
                numero: None,
                rang: None,
                motifs: Vec::new(),
            }
        } else {
            n_refuses += 1;
            let codes = motifs.remove(id).unwrap_or_else(|| {
                vec![
                    refus
                        .iter()
                        .find(|r| r.ecriture == *id)
                        .map_or("non_traite", |r| r.code),
                ]
            });
            VueElement {
                brouillon: id.to_string(),
                resultat: "refuse",
                numero: None,
                rang: None,
                motifs: codes,
            }
        };
        elements.push(element);
    }
    (elements, n_valides, n_deja, n_refuses)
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
    let mut refus: Vec<RefusLot> = Vec::new();
    let mut motifs: BTreeMap<Uuid, Vec<&'static str>> = BTreeMap::new();
    let refuser = |refus: &mut Vec<RefusLot>, id: Uuid, code: &'static str| {
        refus.push(RefusLot { ecriture: id, code });
    };

    // Décision Cedar par brouillon (séparation des tâches, délégation) : un refus ne vise que lui.
    // Un brouillon absent du dossier est classé plus bas, comme un identifiant inconnu.
    let mut autorises: Vec<Uuid> = Vec::with_capacity(demandees.len());
    for (id, _) in &demandees {
        match garde.decider_lot(tx, dossier.id(), &[*id]).await {
            Ok(()) => autorises.push(*id),
            Err(ErreurApi::Interdit) => refuser(&mut refus, *id, "non_autorise"),
            Err(ErreurApi::Introuvable) => {}
            Err(e) => return Err(e),
        }
    }

    // Verrous, dans l'ordre de l'ADR 0020 : calendrier, puis brouillons par identifiant.
    base::verrouiller_calendrier(tx).await?;
    autorises.sort_unstable();
    let mut versions = BTreeMap::new();
    for id in &autorises {
        if let Some(v) = brouillard::verrouiller(tx, *id).await? {
            versions.insert(*id, v);
        }
    }
    // Rôle relu **après** les verrous : administrateur ou valideur seulement (jamais de délégation).
    exiger_valideur_de_lot(tx).await?;
    let cabinet = lire_cabinet(tx).await?.ok_or(ErreurApi::Introuvable)?;

    let mut candidates: Vec<BrouillonStocke> = Vec::new();
    let mut absents: Vec<Uuid> = Vec::new();
    for (id, version) in &demandees {
        if refus.iter().any(|r| r.ecriture == *id) {
            continue;
        }
        let courante = match versions.get(id) {
            Some(_) => brouillard::lire(tx, *id).await?,
            None => None,
        };
        let Some(b) = courante else {
            absents.push(*id);
            continue;
        };
        if cabinet.separation_taches && b.contributeurs.contains(&utilisateur) {
            refuser(&mut refus, *id, "separation_des_taches");
        } else if versions.get(id) != Some(version) {
            refuser(&mut refus, *id, MotifConflit::BrouillonPerime.code());
        } else {
            candidates.push(b);
        }
    }
    // Absent du brouillard : déjà validé (devenu l'écriture de même identifiant, rejeu) ou inconnu.
    let deja: BTreeSet<Uuid> = ecritures_validees(tx, &absents)
        .await?
        .into_iter()
        .collect();
    for id in absents.iter().filter(|id| !deja.contains(id)) {
        refuser(&mut refus, *id, "brouillon_absent");
    }

    let sortie = valider_retenus(
        tx,
        dossier,
        requete,
        candidates,
        refus,
        Mode {
            partiel: true,
            eligibilite: true,
            operation: "validation_lot_eleves",
        },
    )
    .await?;
    motifs.extend(sortie.motifs);

    let (elements, n_valides, n_deja, n_refuses) =
        vue_des_elements(&demandees, &sortie.vues, &sortie.refus, &deja, motifs);

    // Une entrée par validation (celles du chemin commun) et une de synthèse : nombres seulement.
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
    synthese.donnees.push(("valides", n_valides.to_string()));
    synthese.donnees.push(("deja_valides", n_deja.to_string()));
    synthese.donnees.push(("refuses", n_refuses.to_string()));
    traces.push(synthese);
    Ok(Resultat {
        reponse: (
            StatusCode::OK,
            Json(VueLot {
                elements,
                valides: n_valides,
                deja_valides: n_deja,
                refuses: n_refuses,
            }),
        )
            .into_response(),
        traces,
    })
}
