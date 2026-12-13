//! Cohérence des écritures types de `syscohada` (L4-18, spec §8.6) avec le socle fiscal et les
//! paquets de pays : un type qui dépend d'un prélèvement cite un code GÉNÉRIQUE du socle, et ne
//! vaut que pour un pays dont la version publie ce prélèvement. Pays réel (SN) et pays factice
//! (ZZ, `tests/fixtures/zz`, jamais dans `data/`).
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use fiscal::{ParametresFiscaux, Portee, Registre, Socle};
use syscohada::{EcrituresTypes, Referentiel};

fn ecritures() -> EcrituresTypes {
    Referentiel::officiel().unwrap().ecritures_types().unwrap()
}

fn codes(v: &ParametresFiscaux) -> Vec<String> {
    v.prelevements()
        .iter()
        .map(|p| p.code().as_str().to_owned())
        .collect()
}

fn applicables(e: &EcrituresTypes, v: &ParametresFiscaux) -> Vec<String> {
    let codes = codes(v);
    let refs: Vec<&str> = codes.iter().map(String::as_str).collect();
    e.applicables(&refs).map(|t| t.code().to_owned()).collect()
}

fn factice(version: &str) -> ParametresFiscaux {
    let chemin = |f: &str| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/zz")
            .join(version)
            .join(f)
    };
    // Les prélèvements sont facultatifs : seule l'absence du fichier est admise.
    let facultatif = |f: &str| match fs::read_to_string(chemin(f)) {
        Ok(texte) => texte,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => panic!("fixture {version}/{f} illisible : {e}"),
    };
    let texte = [
        fs::read_to_string(chemin("version.toml")).unwrap(),
        fs::read_to_string(chemin("regimes-tva.toml")).unwrap(),
        fs::read_to_string(chemin("motifs-exoneration.toml")).unwrap(),
        facultatif("prelevements.toml"),
    ]
    .join("\n");
    ParametresFiscaux::depuis_texte(&Socle::officiel().unwrap(), Portee::Pack, &texte).unwrap()
}

#[test]
fn chaque_prelevement_cite_est_un_code_du_socle() {
    let socle = Socle::officiel().unwrap();
    let mut cites = 0;
    for t in ecritures().types() {
        if let Some(code) = t.prelevement() {
            cites += 1;
            assert!(socle.prelevement(code).is_some(), "{}", t.code());
        }
    }
    assert_eq!(cites, 2);
}

#[test]
fn le_prelevement_du_senegal_n_active_les_types_qu_a_partir_de_la_version_qui_le_publie() {
    let e = ecritures();
    let registre = Registre::officiel().unwrap();
    let versions = registre.versions_du_pays("SN");
    let v2025_1 = versions.iter().find(|v| v.version() == "2025.1").unwrap();
    let v2025_2 = versions.iter().find(|v| v.version() == "2025.2").unwrap();
    assert_eq!(applicables(&e, v2025_1).len(), 14);
    let avec = applicables(&e, v2025_2);
    assert_eq!(avec.len(), 16);
    assert!(avec.contains(&"prelevement_paiement_recu_client".to_owned()));
    assert!(avec.contains(&"prelevement_paiement_recu_produit".to_owned()));
}

#[test]
fn le_pays_factice_zz_utilise_le_meme_socle_et_suit_ses_propres_versions() {
    let e = ecritures();
    // ZZ 2024.1 ne publie aucun prélèvement : les 14 types communs seulement.
    let ancienne = factice("2024.1");
    assert_eq!(ancienne.pays(), "ZZ");
    assert_eq!(codes(&ancienne), Vec::<String>::new());
    assert_eq!(applicables(&e, &ancienne).len(), 14);
    // ZZ 2026.1 publie le prélèvement sur paiement reçu (et la taxe sur les transferts, qui
    // n'active aucun type) : les 16 types, sans toucher au socle ni au code.
    let recente = factice("2026.1");
    assert!(codes(&recente).contains(&"PRELEVEMENT_PAIEMENT_RECU".to_owned()));
    assert_eq!(applicables(&e, &recente).len(), 16);
}
