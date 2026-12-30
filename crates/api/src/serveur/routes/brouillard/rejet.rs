//! Rejet d'une proposition de l'IA (L4 PR 16a-4 ; ADR 0039 amendement de la PR 16a-4 ; ADR 0037
//! point 3 ; spec §20 ; plan L4 `:426`, C14).
//!
//! Acte **humain explicite** (`RejeterProposition` : administrateur, valideur ou collaborateur),
//! jamais appelé par l'IA ni par une tâche (règle absolue 6) ; `sigma_ia` n'y gagne aucun droit.
//! Dans **une** transaction, sous les verrous dans l'ordre de l'ADR 0020 (brouillon, puis pièce) :
//!
//! 1. le brouillon d'origine `ia` est supprimé (un brouillon validé n'existe plus : règle absolue 5,
//!    jamais une écriture validée) ;
//! 2. la pièce quitte `proposee` pour `manuelle`, code `rejetee`, même tentative : elle est de
//!    nouveau retraitable (`POST …/pieces/{piece}/retraitement`) ou se saisit à la main ;
//! 3. le rejet s'inscrit en ajout seul (`rejet_proposition`, `0699`), avec le motif de l'humain.
//!
//! Version attendue (verrou optimiste) comme la suppression. **Idempotent** : un brouillon déjà
//! rejeté (il n'existe plus) rend `200` avec `deja_rejetee` si le motif est le même, `409`
//! `proposition_deja_rejetee` sinon. Un brouillon inconnu, d'un autre dossier ou cabinet, ou saisi
//! par un humain : `404` uniforme.
//!
//! Audit : suppression du brouillon (comme la route de suppression), rejet (identifiants et codes
//! de la proposition) et transition de la pièce ; **jamais le motif** (texte libre de l'humain, F2.11 :
//! il reste dans `rejet_proposition`, comme `decision_doublon`).

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};

use super::{conflit, corps, maintenant, sans_parametres, supprimer_et_tracer, trace_de};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard as base_brouillard;
use crate::base::rejet_proposition::{inscrire_rejet, motif_du_rejet, proposition_du_brouillon};
use crate::base::traitement::{
    CODE_REJETEE, EtatTraitement, ajouter_etat, etat_courant, verrouiller_piece,
};
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::{Requete, Resultat};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRejet {
    /// Version du brouillon affichée par la file : verrou optimiste.
    version: i32,
    /// Texte de l'humain, obligatoire, borné ; donnée non fiable, jamais interprétée.
    motif: String,
}

#[derive(Debug, Serialize)]
struct VueRejet {
    brouillon: String,
    piece: Option<String>,
    rejetee: bool,
    /// `true` : rejet déjà inscrit (rejeu), rien n'est écrit.
    deja_rejetee: bool,
}

/// Motif : texte non vide, 1 000 octets au plus, sans caractère de contrôle (comme l'écart d'une
/// pièce et la décision d'un doublon, `0300`, `0634`).
fn motif_valide(texte: &str) -> Result<String, ErreurApi> {
    if !texte.trim().is_empty() && texte.len() <= 1000 && crate::pieces::texte_sur(texte) {
        Ok(texte.to_owned())
    } else {
        Err(ErreurApi::RequeteInvalide)
    }
}

pub(super) async fn rejeter(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let id = id_chemin(requete.chemin, "brouillon")?;
    // Un brouillon qui n'est pas une proposition (ou le rejet) de **ce** dossier est un 404, avant
    // même la lecture du corps : un identifiant d'autrui ne se distingue jamais d'un inconnu.
    if proposition_du_brouillon(tx, id).await?.is_none() && motif_du_rejet(tx, id).await?.is_none()
    {
        return Err(ErreurApi::Introuvable);
    }
    let CorpsRejet { version, motif } = corps(requete.corps)?;
    let motif = motif_valide(&motif)?;

    // Verrou du brouillon d'abord (ADR 0020). Absent : soit déjà rejeté (rejeu), soit inconnu.
    let Some(courante) = base_brouillard::verrouiller(tx, id).await? else {
        return match motif_du_rejet(tx, id).await? {
            // Toute mutation laisse une trace (ADR 0014) : le rejeu aussi, sans rien écrire d'autre.
            Some(deja) if deja == motif => Ok(reponse(
                id,
                None,
                true,
                vec![trace_de(dossier, id, "rejet_proposition_rejoue")],
            )),
            Some(_) => Err(conflit(MotifConflit::PropositionDejaRejetee)),
            None => Err(ErreurApi::Introuvable),
        };
    };
    // Un brouillon saisi par un humain n'est pas une proposition : même 404 qu'un inconnu.
    let proposition = proposition_du_brouillon(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    if courante != version {
        return Err(conflit(MotifConflit::BrouillonPerime));
    }
    // Puis la pièce (FOR UPDATE) : elle doit être à l'état `proposee` de **cette** tentative.
    let non_rejetable = || conflit(MotifConflit::PropositionNonRejetable);
    if !verrouiller_piece(tx, proposition.piece).await? {
        return Err(non_rejetable());
    }
    let avant = etat_courant(tx, proposition.piece)
        .await?
        .filter(|e| e.etat == EtatTraitement::Proposee && e.tentative == proposition.tentative)
        .ok_or_else(non_rejetable)?;

    let instant = maintenant();
    let mut traces = supprimer_et_tracer(tx, dossier, id).await?;
    ajouter_etat(
        tx,
        proposition.piece,
        EtatTraitement::Manuelle,
        Some(CODE_REJETEE),
        instant,
    )
    .await?;
    inscrire_rejet(tx, id, &proposition, &motif, instant).await?;

    // Identifiants et codes seulement : ni le motif, ni un montant, ni un libellé.
    let mut rejet = trace_de(dossier, id, "rejet_proposition");
    rejet.donnees.push(("piece", proposition.piece.to_string()));
    rejet
        .donnees
        .push(("tentative", proposition.tentative.to_string()));
    rejet.donnees.push(("niveau", proposition.niveau));
    rejet.donnees.push(("tiers", proposition.tiers.to_string()));
    rejet
        .donnees
        .push(("origine_imputation", proposition.origine_imputation));
    traces.push(rejet);
    let mut piece = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "piece",
        proposition.piece,
    );
    piece.champs.push((
        "traitement",
        Some(format!("{}:", avant.etat.nom())),
        Some(format!("manuelle:{CODE_REJETEE}")),
    ));
    traces.push(piece);
    Ok(reponse(id, Some(proposition.piece), false, traces))
}

fn reponse(id: uuid::Uuid, piece: Option<uuid::Uuid>, deja: bool, traces: Vec<Trace>) -> Resultat {
    Resultat {
        reponse: (
            StatusCode::OK,
            Json(VueRejet {
                brouillon: id.to_string(),
                piece: piece.map(|p| p.to_string()),
                rejetee: true,
                deja_rejetee: deja,
            }),
        )
            .into_response(),
        traces,
    }
}
