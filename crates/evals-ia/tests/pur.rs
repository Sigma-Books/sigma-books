//! Garde de style du crate : déterminisme (aucune horloge, aucun aléa non seedé, aucun
//! environnement) et montants sans flottant (règle absolue 2). Le flottant n'est admis que dans
//! `statistique.rs` (taux d'échec), qui n'a le droit d'écrire ni `Decimal` ni `montant`. Heuristique de lecture du code,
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
        // Seule exception : le protocole statistique (taux d'échec, aucune valeur comptable), qui
        // ne doit rien savoir de `Decimal` ni des montants : isolé du chemin comptable.
        let statistique = chemin.file_name().is_some_and(|n| n == "statistique.rs");
        for ligne in texte.lines().filter(|l| !l.trim_start().starts_with("//")) {
            if statistique {
                for mot in ["Decimal", "rust_decimal", "montant", "Montant"] {
                    assert!(
                        !ligne.contains(mot),
                        "statistique.rs contient « {mot} » : {ligne}"
                    );
                }
            }
            for mot in interdits {
                if statistique && (mot == "f32" || mot == "f64") {
                    continue;
                }
                assert!(
                    !ligne.contains(mot),
                    "{} contient « {mot} » : {ligne}",
                    chemin.display()
                );
            }
        }
    }
}
