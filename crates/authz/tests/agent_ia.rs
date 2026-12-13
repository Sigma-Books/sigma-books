//! Tests de l'acteur IA (ADR 0037 points 1 et 2 ; règle absolue 6) par l'interface publique : deux
//! actions seulement, sur le dossier de la tâche, jamais celui d'un autre cabinet. Le refus de
//! **toute autre action** (parcours de `Action::TOUTES`) est dans `src/ia.rs`, qui lit les
//! interdictions sans le garde-fou du schéma.

// Fichier de test : `expect` hors des fonctions `#[test]` (fixtures).
#![allow(clippy::expect_used)]

use std::sync::LazyLock;

use authz::{ActionIa, Autorisation, Decision, IdAgentIa, IdCabinet, IdDossier};
use proptest::prelude::*;
use uuid::Uuid;

static AUTORISATION: LazyLock<Autorisation> =
    LazyLock::new(|| Autorisation::charger().expect("schéma et politiques valides"));

fn n(valeur: u128) -> Uuid {
    Uuid::from_u128(valeur)
}

#[test]
fn l_ia_n_a_que_deux_actions() {
    let noms: Vec<&str> = ActionIa::TOUTES.iter().map(|a| a.nom()).collect();
    assert_eq!(noms, ["LireContexteImputation", "ProposerAuBrouillard"]);
}

proptest! {
    /// Le dossier doit descendre du cabinet de la tâche ; sinon, refus, quelle que soit l'action.
    #[test]
    fn l_ia_n_agit_que_dans_le_cabinet_de_sa_tache(
        agent in 1u128..u128::MAX - 1,
        dossier in 1u128..u128::MAX - 1,
        cabinet_du_dossier in 1u128..u128::MAX - 1,
        cabinet_de_la_tache in 1u128..u128::MAX - 1,
    ) {
        for action in ActionIa::TOUTES {
            let verdict = AUTORISATION.verdict_agent_ia(
                IdAgentIa::new(n(agent)).expect("id"),
                *action,
                IdDossier::new(n(dossier)).expect("id"),
                IdCabinet::new(n(cabinet_du_dossier)).expect("id"),
                IdCabinet::new(n(cabinet_de_la_tache)).expect("id"),
            );
            let attendu = if cabinet_du_dossier == cabinet_de_la_tache {
                Decision::Autorise
            } else {
                Decision::Refuse
            };
            prop_assert_eq!(verdict.decision, attendu);
        }
    }
}
