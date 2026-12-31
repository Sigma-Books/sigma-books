//! File de validation du cabinet : les brouillons **proposés par l'IA** du dossier, avec leur niveau
//! de confiance, ses raisons, leurs alertes et leur **éligibilité à la validation par lot** (L4,
//! PR 16a, L4-32 ; ADR 0039 point 6 ; spec §8.7 et §20).
//!
//! Lecture seule, `AccederDossier` (les quatre rôles du cabinet ; le client en est exclu par la
//! politique Cedar). Le niveau, les raisons et les alertes sont **ceux que la base porte** (écrits par
//! `sigma_ia` seul) ; l'éligibilité est calculée par [`motifs_ineligibilite`], la fonction que la
//! validation par lot rejouera sous verrou : l'interface affiche, elle ne décide ni du niveau ni de
//! l'éligibilité. Les codes (raisons, alertes, motifs) sont stables ; les libellés sont ceux de
//! l'interface. Le libellé du brouillon est une donnée non fiable, rendue comme du texte.

use axum::Json;
use axum::response::IntoResponse;
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use super::curseur;
use crate::base::TransactionTenant;
use crate::base::file_validation::{FaitsProposition, lire_faits, motifs_ineligibilite};
use crate::pieces::interne;
use crate::serveur::erreur::ErreurApi;
use crate::serveur::routes::{Requete, Resultat};

/// Taille d'une page, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 50;
const PAGE_MAX: i64 = 100;

#[derive(Debug, Serialize)]
struct VueProposition {
    brouillon: String,
    /// Version à citer pour valider (verrou optimiste).
    version: i32,
    journal: String,
    date: String,
    libelle: String,
    /// Total des débits, décimal exact en texte (devise de tenue du dossier).
    total_debit: String,
    a_revoir: bool,
    niveau: Option<String>,
    raisons: Vec<String>,
    alertes: Vec<String>,
    origine_imputation: Option<String>,
    piece: Option<String>,
    etat_piece: Option<String>,
    tiers: Option<String>,
    doublons_en_attente: i64,
    /// Vrai si la validation par lot **accepterait** cette proposition à l'instant de la lecture ;
    /// elle est revérifiée en base à la validation.
    eligible_lot: bool,
    /// Codes des motifs d'inéligibilité (vide si éligible).
    motifs_ineligibilite: Vec<&'static str>,
}

fn vue(f: FaitsProposition) -> VueProposition {
    let motifs = motifs_ineligibilite(&f);
    VueProposition {
        brouillon: f.brouillon.to_string(),
        version: f.version,
        journal: f.journal,
        date: interne::date(f.date),
        libelle: f.libelle,
        total_debit: f.total_debit,
        a_revoir: f.a_revoir,
        niveau: f.niveau,
        raisons: f.raisons,
        alertes: f.alertes,
        origine_imputation: f.origine_imputation,
        piece: f.piece.map(|p| p.to_string()),
        etat_piece: f.piece_etat,
        tiers: f.tiers.map(|t| t.to_string()),
        doublons_en_attente: f.doublons_en_attente,
        eligible_lot: motifs.is_empty(),
        motifs_ineligibilite: motifs,
    }
}

/// Limites d'instance que l'interface doit connaître pour ne pas proposer ce que le serveur refuse
/// (L4 PR 16a-5). **Seulement** des plafonds de la file elle-même : aucun réglage d'IA, de coût ni
/// de secret n'y figure ; objet extensible, un champ par plafond.
#[derive(Debug, Serialize)]
struct VueLimites {
    /// Plafond d'un lot des « élevés » (`SIGMA_LOT_ELEVES_MAX`, 1 à 100) : au-delà, `400 lot_trop_grand`.
    lot_eleves_max: usize,
}

#[derive(Debug, Serialize)]
struct VuePage {
    propositions: Vec<VueProposition>,
    suivant: Option<String>,
    limites: VueLimites,
}

/// Paramètres : `apres` (curseur `AAAA-MM-JJ_<uuid>`) et `limite` (1 à 100), chacun une fois.
fn parametres(texte: Option<&str>) -> Result<(Option<(Date, Uuid)>, i64), ErreurApi> {
    let mut apres = None;
    let mut limite = None;
    for paire in texte.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (cle, valeur) = paire.split_once('=').ok_or(ErreurApi::RequeteInvalide)?;
        let deja = match cle {
            "apres" => apres.replace(curseur(valeur)?).is_some(),
            "limite" => {
                let n = (!valeur.is_empty() && valeur.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| valeur.parse::<i64>().ok())
                    .flatten()
                    .filter(|l| (1..=PAGE_MAX).contains(l))
                    .ok_or(ErreurApi::RequeteInvalide)?;
                limite.replace(n).is_some()
            }
            _ => return Err(ErreurApi::RequeteInvalide),
        };
        if deja {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    Ok((apres, limite.unwrap_or(PAGE_PAR_DEFAUT)))
}

/// Propositions de l'IA au brouillard, paginées par date comptable puis identifiant.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = parametres(requete.parametres)?;
    // `limite + 1` lignes : `suivant` n'est émis que s'il en reste au moins une.
    let mut faits = lire_faits(tx, None, apres, limite + 1).await?;
    let limite_page = usize::try_from(limite).unwrap_or(0);
    let reste = faits.len() > limite_page;
    faits.truncate(limite_page);
    let suivant = faits
        .last()
        .filter(|_| reste)
        .map(|f| format!("{}_{}", interne::date(f.date), f.brouillon));
    let page = VuePage {
        propositions: faits.into_iter().map(vue).collect(),
        suivant,
        limites: VueLimites {
            lot_eleves_max: requete.lot_eleves_max,
        },
    };
    Ok(Resultat::lecture(Json(page).into_response()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_parametres_sont_stricts() {
        assert_eq!(parametres(None).unwrap(), (None, PAGE_PAR_DEFAUT));
        assert_eq!(parametres(Some("limite=7")).unwrap().1, 7);
        for mauvais in [
            "limite=0",
            "limite=101",
            "limite=-1",
            "limite=",
            "limite=1&limite=2",
            "apres=hier",
            "apres=2026-01-01_x",
            "autre=1",
            "limite",
        ] {
            assert!(parametres(Some(mauvais)).is_err(), "{mauvais}");
        }
        let curseur = format!("apres=2026-01-31_{}", Uuid::nil());
        assert!(parametres(Some(&curseur)).unwrap().0.is_some());
    }
}
