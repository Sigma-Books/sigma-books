//! Le pays factice `ZZ` du harnais reste aligné sur la fixture du paquet fiscal et sur les tests
//! de `api` (ses valeurs sont inventées : le test empêche une dérive silencieuse).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;

use evals_ia::dossier::{ParametresPays, ZZ_DEVISE, ZZ_TAUX};
use rust_decimal::Decimal;
use time::{Date, Month};

fn lire(relatif: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relatif)).unwrap()
}

#[test]
fn les_taux_de_zz_sont_ceux_de_la_fixture_du_paquet_fiscal() {
    let version: toml::Table = lire("../fiscal/tests/fixtures/zz/2026.1/version.toml")
        .parse()
        .unwrap();
    let valeur = |nom: &str| version["taux"][nom]["valeur"].as_str().unwrap().to_owned();
    assert_eq!(ZZ_TAUX, [valeur("normal"), valeur("reduit")]);
}

#[test]
fn la_devise_de_zz_est_celle_des_tests_de_api() {
    assert!(lire("../api/tests/extraction.rs").contains(&format!("\"{ZZ_DEVISE}\"")));
}

#[test]
fn le_pays_factice_applique_ces_valeurs() {
    let zz = ParametresPays::zz().unwrap();
    let jour = Date::from_calendar_date(2026, Month::March, 1).unwrap();
    let attendus: Vec<Decimal> = ZZ_TAUX.iter().map(|t| t.parse().unwrap()).collect();
    assert_eq!(zz.taux_non_nuls(jour), attendus);
    assert_eq!(zz.tenue().devise().code(), ZZ_DEVISE);
    assert_eq!(zz.tenue().decimales(), 2);
}
