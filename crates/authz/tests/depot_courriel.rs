//! Tests du dépôt par courriel (ADR 0044 point 6 ; règle absolue 6) par l'interface publique : une
//! seule action, sur le dossier de l'adresse, dans le cabinet de l'adresse, tant qu'elle est
//! vivante. Le refus de **toute autre action** (parcours de toutes les actions du schéma) est dans
//! `src/courriel.rs`, qui lit les interdictions sans le garde-fou du schéma.

// Fichier de test : `expect` hors des fonctions `#[test]` (fixtures).
#![allow(clippy::expect_used)]

use std::sync::LazyLock;

use authz::{ActionCourriel, Autorisation, Decision, IdCabinet, IdDepotCourriel, IdDossier};
use proptest::prelude::*;
use uuid::Uuid;

static AUTORISATION: LazyLock<Autorisation> =
    LazyLock::new(|| Autorisation::charger().expect("schéma et politiques valides"));

fn n(valeur: u128) -> Uuid {
    Uuid::from_u128(valeur)
}

#[test]
fn le_depot_par_courriel_n_a_qu_une_action() {
    let noms: Vec<&str> = ActionCourriel::TOUTES.iter().map(|a| a.nom()).collect();
    assert_eq!(noms, ["DeposerPieceParCourriel"]);
}

proptest! {
    /// Le dossier doit être celui de l'adresse, descendre de son cabinet **et** l'adresse doit être
    /// vivante ; sinon, refus.
    #[test]
    fn le_depot_n_agit_que_dans_le_cabinet_d_une_adresse_vivante(
        depot in 1u128..u128::MAX - 1,
        dossier in 1u128..u128::MAX - 1,
        dossier_de_l_adresse in 1u128..u128::MAX - 1,
        cabinet_du_dossier in 1u128..u128::MAX - 1,
        cabinet_de_l_adresse in 1u128..u128::MAX - 1,
        vivante in any::<bool>(),
    ) {
        for action in ActionCourriel::TOUTES {
            let verdict = AUTORISATION.verdict_depot_courriel(
                IdDepotCourriel::new(n(depot)).expect("id"),
                *action,
                IdDossier::new(n(dossier)).expect("id"),
                IdCabinet::new(n(cabinet_du_dossier)).expect("id"),
                IdDossier::new(n(dossier_de_l_adresse)).expect("id"),
                IdCabinet::new(n(cabinet_de_l_adresse)).expect("id"),
                vivante,
            );
            let attendu = if dossier == dossier_de_l_adresse
                && cabinet_du_dossier == cabinet_de_l_adresse
                && vivante
            {
                Decision::Autorise
            } else {
                Decision::Refuse
            };
            prop_assert_eq!(verdict.decision, attendu);
        }
    }
}
