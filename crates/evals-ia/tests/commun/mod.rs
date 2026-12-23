//! Dossiers partagés (le chargement du plan coûte : une seule fois par binaire de test).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::LazyLock;

use evals_ia::dossier::{Dossier, ParametresPays};

pub static SN: LazyLock<Dossier> =
    LazyLock::new(|| Dossier::nouveau(ParametresPays::depuis_paquet("SN").unwrap()).unwrap());
pub static ZZ: LazyLock<Dossier> =
    LazyLock::new(|| Dossier::nouveau(ParametresPays::zz().unwrap()).unwrap());

pub fn dossiers() -> [&'static Dossier; 2] {
    [&SN, &ZZ]
}
