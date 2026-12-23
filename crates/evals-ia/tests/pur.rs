//! Garde de style du crate : déterminisme (aucune horloge, aucun aléa non seedé, aucun
//! environnement) et montants sans flottant (règle absolue 2). Heuristique de lecture du code,
//! pas une preuve : la revue reste nécessaire.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

#[test]
fn le_code_du_harnais_est_deterministe_et_sans_flottant() {
    let interdits = [
        "f32",
        "f64",
        "SystemTime",
        "Instant",
        "getrandom",
        "rand::",
        "thread_rng",
        "std::env",
        "std::net",
        "reqwest",
        "hyper",
        "unsafe ",
        "Uuid::new_v4",
    ];
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entree in fs::read_dir(racine).unwrap() {
        let chemin = entree.unwrap().path();
        // `main.rs` est la coquille d'entrée-sortie (arguments, fichier) : hors du balayage.
        if chemin.file_name().is_some_and(|n| n == "main.rs") {
            continue;
        }
        let texte = fs::read_to_string(&chemin).unwrap();
        for ligne in texte.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for mot in interdits {
                assert!(
                    !ligne.contains(mot),
                    "{} contient « {mot} » : {ligne}",
                    chemin.display()
                );
            }
        }
    }
}
