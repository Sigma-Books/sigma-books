//! Le worker n'a ni réseau, ni base, ni dépendance à `api` (Fondations §3.8, ADR 0035 point 1,
//! menaces F4.1, F4.3). Les propriétés du **processus** (réseau coupé, système de fichiers,
//! seccomp) sont celles du bac à sable, essayées par les PR 3b et 4 ; ce test garde le **code**.

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

/// Les seules dépendances du crate. Toute autre est une décision explicite (justifiée dans la
/// PR, `deny.toml`) : ce test échoue pour la rendre visible.
const DEPENDANCES_ADMISES: [&str; 1] = ["thiserror"];

/// Noms de dépendances qui n'ont **jamais** leur place ici (message d'échec plus clair).
const INTERDITES: [&str; 14] = [
    "api",
    "authz",
    "ia",
    "compta-core",
    "fiscal",
    "syscohada",
    "integrite",
    "formats",
    "sqlx",
    "tokio",
    "hyper",
    "axum",
    "reqwest",
    "rusty-s3",
];

/// Éléments de la bibliothèque standard ou noms de crates qui donnent accès au réseau, au
/// système de fichiers, à l'environnement ou à d'autres processus.
const JETONS_INTERDITS: [&str; 15] = [
    "std::net",
    "std::fs",
    "std::env",
    "std::process::Command",
    "std::os::",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "tokio",
    "hyper",
    "sqlx",
    "reqwest",
    "libc::",
    "unsafe ",
];

fn dependances(cargo_toml: &str) -> Vec<String> {
    let mut dans_section = false;
    let mut noms = Vec::new();
    for ligne in cargo_toml.lines() {
        let ligne = ligne.trim();
        if ligne.starts_with('[') {
            dans_section = ligne == "[dependencies]"
                || ligne.starts_with("[dependencies.")
                || ligne.starts_with("[build-dependencies")
                || ligne.starts_with("[target.");
            if let Some(nom) = ligne.strip_prefix("[dependencies.") {
                noms.push(nom.trim_end_matches(']').to_owned());
            }
            if ligne.starts_with("[build-dependencies") || ligne.starts_with("[target.") {
                noms.push(ligne.to_owned());
            }
        } else if let Some((nom, _)) = ligne.split_once('=')
            && dans_section
            && !ligne.starts_with('#')
        {
            noms.push(nom.trim().trim_end_matches(".workspace").to_owned());
        }
    }
    noms
}

#[test]
fn dependances_en_liste_fermee() {
    let manifeste = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .expect("Cargo.toml lisible");
    let noms = dependances(&manifeste);
    for nom in &noms {
        assert!(
            !INTERDITES.contains(&nom.as_str()),
            "dépendance interdite dans worker-documents : {nom}"
        );
        assert!(
            DEPENDANCES_ADMISES.contains(&nom.as_str()),
            "dépendance non admise (liste fermée) : {nom}"
        );
    }
    // Le test lit bien la section : il trouve au moins la dépendance connue.
    assert!(noms.iter().any(|n| n == "thiserror"), "{noms:?}");
}

#[test]
fn aucun_acces_reseau_fichier_environnement_ou_unsafe_dans_le_code() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut fichiers = vec![src];
    let mut lus = 0;
    while let Some(chemin) = fichiers.pop() {
        for entree in fs::read_dir(&chemin).expect("src lisible") {
            let chemin = entree.expect("entrée lisible").path();
            if chemin.is_dir() {
                fichiers.push(chemin);
            } else if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = fs::read_to_string(&chemin).expect("source lisible");
                for jeton in JETONS_INTERDITS {
                    // `#![forbid(unsafe_code)]` est la seule mention admise de `unsafe`.
                    let utilise = texte
                        .lines()
                        .filter(|l| !l.trim_start().starts_with("//"))
                        .any(|l| l.contains(jeton) && !l.contains("unsafe_code"));
                    assert!(!utilise, "{} contient « {jeton} »", chemin.display());
                }
                lus += 1;
            }
        }
    }
    assert!(lus >= 8, "fichiers sources lus : {lus}");
}

#[test]
fn chaque_racine_interdit_le_code_unsafe() {
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for fichier in ["lib.rs", "main.rs"] {
        let texte = fs::read_to_string(racine.join(fichier)).expect("source lisible");
        assert!(texte.contains("#![forbid(unsafe_code)]"), "{fichier}");
    }
}
