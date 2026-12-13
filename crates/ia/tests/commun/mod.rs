//! Aides communes aux essais (le crate n'a aucune horloge ni E/S : tout est déterministe).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use ia::valeurs::CodeDevise;
use ia::{
    BornesRequete, Candidat, CandidatsImputation, ContexteImputation, ContexteSortie, Delimiteur,
    DeviseConnue, ExempleHistorique, Frontiere, ImagePng, LigneContexte, LimitesSortie,
    ParametresContexte,
};

/// Frontière fixe des essais (32 caractères) : en production, tirée au hasard par requête.
pub const FRONTIERE: &str = "Zx81Qw93LmPo02TyUi45AsDf67GhJk10";

/// Devise du dossier fictif (deux décimales).
pub const DEVISE_DOSSIER: &str = "ZZD";
/// Devise fictive sans décimale.
pub const DEVISE_SANS_DECIMALE: &str = "ZZE";

pub fn limites() -> LimitesSortie {
    LimitesSortie {
        taille_max_octets: 64 * 1024,
        profondeur_max: 8,
        lignes_max: 20,
        mouvements_max: 50,
        lignes_tva_max: 5,
        retenues_max: 5,
        coordonnees_max: 3,
        alertes_max: 7,
        texte_max: 80,
        justification_max: 200,
    }
}

pub fn contexte() -> ContexteSortie {
    let dev = |code: &str, decimales| DeviseConnue {
        code: CodeDevise::new(code).unwrap(),
        decimales,
    };
    ContexteSortie::new(
        CodeDevise::new(DEVISE_DOSSIER).unwrap(),
        vec![
            dev(DEVISE_DOSSIER, 2),
            dev(DEVISE_SANS_DECIMALE, 0),
            dev("ZZF", 3),
        ],
    )
    .unwrap()
}

pub fn bornes() -> BornesRequete {
    BornesRequete {
        jetons_sortie_max: 2_000,
        delai_max: Duration::from_secs(60),
        octets_reponse_max: 64 * 1024,
        pages_max: 4,
    }
}

pub fn delimiteur() -> Delimiteur {
    Delimiteur::new(Frontiere::new(FRONTIERE).unwrap())
}

pub fn png(marque: u8) -> ImagePng {
    let mut octets = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    octets.push(marque);
    ImagePng::new(octets).unwrap()
}

pub fn candidat(code: &str, libelle: &str) -> Candidat {
    Candidat {
        code: code.to_owned(),
        libelle: libelle.to_owned(),
    }
}

/// Contexte d'imputation fictif : deux lignes, trois comptes, deux journaux, une étiquette.
pub fn contexte_imputation() -> ContexteImputation {
    ContexteImputation {
        emetteur: Some("Fournisseur Exemple".to_owned()),
        lignes: vec![
            LigneContexte {
                libelle: Some("Fournitures de bureau".to_owned()),
                taux_tva: ia::valeurs::DepuisTexte::depuis_texte("20"),
            },
            LigneContexte {
                libelle: Some("Transport".to_owned()),
                taux_tva: None,
            },
        ],
        comptes: vec![
            candidat("6010", "Achats A"),
            candidat("6020", "Achats B"),
            candidat("4010", "Fournisseurs"),
        ],
        journaux: vec![
            candidat("AC", "Achats"),
            candidat("OD", "Opérations diverses"),
        ],
        etiquettes_tva: vec![candidat("tva_deductible_normale", "TVA déductible")],
        historique: vec![ExempleHistorique {
            compte: "6010".to_owned(),
            libelle_ligne: "Papier".to_owned(),
        }],
    }
}

pub fn parametres_contexte() -> ParametresContexte {
    ParametresContexte {
        exemples_max: 3,
        texte_max: 2_000,
    }
}

pub fn candidats() -> CandidatsImputation {
    contexte_imputation().candidats()
}

/// Exécute un futur déjà prêt (les fournisseurs de ce crate ne dorment jamais).
pub fn block_on<F: Future>(futur: F) -> F::Output {
    let mut futur = pin!(futur);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = futur.as_mut().poll(&mut cx) {
            return v;
        }
    }
}
