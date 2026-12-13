//! `ia` est PUR (règle absolue 3, ADR 0036 point 1, plan L4 PR 6a) : ni base, ni réseau, ni
//! fichier, ni environnement, ni horloge, ni aléa, ni flottant pour un montant, ni `unsafe`.
//! Ce test garde la **liste des dépendances** et le **code** ; il vérifie aussi, par les métadonnées
//! de Cargo, que `sqlx` n'est pas dans l'arbre.
//!
//! Heuristique de garde, pas une garantie : elle rate un accès écrit autrement (macro, alias,
//! appel dans une dépendance). Les propriétés réelles sont celles des types et de la revue.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;
use std::process::Command;

/// Les seules dépendances du crate. Toute autre est une décision explicite (justifiée dans la
/// PR et `Cargo.toml`) : ce test échoue pour la rendre visible.
const DEPENDANCES_ADMISES: &[&str] = &[
    "rust_decimal",
    "serde",
    "serde_json",
    "sha2",
    "thiserror",
    "time",
];

/// Noms qui n'ont **jamais** leur place ici (message d'échec plus clair).
const INTERDITES: &[&str] = &[
    "api",
    "authz",
    "compta-core",
    "fiscal",
    "syscohada",
    "integrite",
    "formats",
    "worker-documents",
    "sqlx",
    "tokio",
    "futures",
    "async-std",
    "hyper",
    "axum",
    "reqwest",
    "rusty-s3",
    "ureq",
    "getrandom",
    "rand",
    "uuid",
    "chrono",
    "libc",
];

/// Chemins qui donnent accès au réseau, au système de fichiers, à l'environnement, aux
/// processus, à l'horloge ou à l'aléa, cherchés dans le code **sans ses espaces**.
const CHEMINS_INTERDITS: &[&str] = &[
    "std::net",
    "std::fs",
    "std::env",
    "std::os",
    "std::process",
    "std::thread",
    "std::io::stdin",
    "std::*",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "SystemTime",
    "Instant::",
    "UNIX_EPOCH",
    "now_utc",
    "OffsetDateTime::now",
    "RandomState",
    "HashMap",
    "HashSet",
    "tokio",
    "sqlx",
    "reqwest",
    "getrandom",
    "rand::",
];

/// Identifiants qui, dans une instruction `use std…;`, donnent le même accès.
const IDENTIFIANTS_INTERDITS: &[&str] = &[
    "net",
    "fs",
    "env",
    "os",
    "process",
    "thread",
    "Command",
    "SystemTime",
    "Instant",
];

fn usages_interdits(source: &str) -> Vec<String> {
    let code: Vec<&str> = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let mut trouves: Vec<String> = Vec::new();
    let aplati: String = code.concat().split_whitespace().collect();
    for chemin in CHEMINS_INTERDITS {
        if aplati.contains(chemin) {
            trouves.push((*chemin).to_owned());
        }
    }
    for instruction in code.join(" ").split(';') {
        let instruction = instruction.trim();
        if !instruction.contains("use std") {
            continue;
        }
        let reste = instruction.rsplit("use std").next().unwrap_or("");
        for identifiant in reste.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if IDENTIFIANTS_INTERDITS.contains(&identifiant) {
                trouves.push(format!("use std … {identifiant}"));
            }
        }
    }
    // Montants : jamais de flottant (règle absolue 2). Mots entiers `f32` et `f64`.
    if code.iter().any(|l| {
        l.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|m| m == "f32" || m == "f64")
    }) {
        trouves.push("f32/f64".to_owned());
    }
    if code.iter().any(|l| {
        !l.contains("unsafe_code")
            && l.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|m| m == "unsafe" || m == "extern")
    }) {
        trouves.push("unsafe/extern".to_owned());
    }
    trouves
}

fn dependances(cargo_toml: &str) -> Vec<String> {
    let mut dans_section = false;
    let mut noms = Vec::new();
    for ligne in cargo_toml.lines() {
        let ligne = ligne.trim();
        if ligne.starts_with('[') {
            dans_section = ligne == "[dependencies]"
                || ligne.starts_with("[dependencies.")
                || (ligne.starts_with("[target.") && ligne.ends_with(".dependencies]"));
            if let Some(nom) = ligne.strip_prefix("[dependencies.") {
                noms.push(nom.trim_end_matches(']').to_owned());
            }
            if ligne.starts_with("[build-dependencies") {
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
    let manifeste =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let noms = dependances(&manifeste);
    for nom in &noms {
        assert!(
            !INTERDITES.contains(&nom.as_str()),
            "dépendance interdite dans ia : {nom}"
        );
        assert!(
            DEPENDANCES_ADMISES.contains(&nom.as_str()),
            "dépendance non admise (liste fermée) : {nom}"
        );
    }
    assert!(noms.iter().any(|n| n == "serde_json"), "{noms:?}");
}

#[test]
fn aucune_dependance_a_la_base_ni_au_reseau_dans_l_arbre_cargo() {
    // Arbre complet de `ia` (dépendances transitives comprises, sans les dev-dependencies), tel
    // que Cargo le construit pour ce seul crate : `cargo metadata` unifierait les
    // fonctionnalités de tout le workspace et montrerait les dépendances d'`api`.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let sortie = Command::new(cargo)
        .args([
            "tree",
            "-p",
            "ia",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--offline",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(sortie.status.success(), "cargo tree a échoué");
    let texte = String::from_utf8(sortie.stdout).unwrap();
    let noms: Vec<&str> = texte
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(
        noms.contains(&"serde_json") && noms.contains(&"ia"),
        "{noms:?}"
    );
    for interdit in [
        "sqlx",
        "sqlx-core",
        "sqlx-postgres",
        "tokio",
        "hyper",
        "reqwest",
        "axum",
        "rustls",
        "native-tls",
        "getrandom",
        "rand",
        "rand_core",
        "uuid",
        "api",
        "authz",
        "libc",
        "mio",
        "socket2",
    ] {
        assert!(
            !noms.contains(&interdit),
            "{interdit} dans l'arbre de ia : {noms:?}"
        );
    }
}

#[test]
fn le_balayage_trouve_les_ecritures_courantes() {
    for (source, attendu) in [
        ("use std::{env, fs};", "use std … env"),
        (
            "use std::{\n    io,\n    net::TcpStream,\n};",
            "use std … net",
        ),
        ("let _ = std :: fs :: read(\"x\");", "std::fs"),
        ("let t = SystemTime::now();", "SystemTime"),
        ("let t = std::time::Instant::now();", "Instant::"),
        ("use std::collections::HashMap;", "HashMap"),
        ("let x: f64 = 1.0;", "f32/f64"),
        ("fn f(m: f32) {}", "f32/f64"),
        ("unsafe { f() }", "unsafe/extern"),
        ("let s = rand::random::<u8>();", "rand::"),
    ] {
        assert!(
            usages_interdits(source).iter().any(|t| t == attendu),
            "{source:?} : {:?}",
            usages_interdits(source)
        );
    }
    for source in [
        "use std::time::Duration;\nuse std::collections::{BTreeMap, BTreeSet, VecDeque};",
        "use std::sync::{Mutex, PoisonError};\nuse std::future::Future;",
        "// use std::net::TcpStream;\n#![forbid(unsafe_code)]",
        "let ratio = f64_like;",
    ] {
        assert_eq!(usages_interdits(source), Vec::<String>::new(), "{source:?}");
    }
}

#[test]
fn aucun_acces_interdit_dans_le_code() {
    let mut dossiers = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut lus = 0;
    while let Some(dossier) = dossiers.pop() {
        for entree in fs::read_dir(&dossier).unwrap() {
            let chemin = entree.unwrap().path();
            if chemin.is_dir() {
                dossiers.push(chemin);
            } else if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = fs::read_to_string(&chemin).unwrap();
                let trouves = usages_interdits(&texte);
                assert!(trouves.is_empty(), "{} : {trouves:?}", chemin.display());
                lus += 1;
            }
        }
    }
    assert!(lus >= 10, "fichiers sources lus : {lus}");
}

#[test]
fn la_racine_interdit_le_code_unsafe() {
    let texte =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    assert!(texte.contains("#![forbid(unsafe_code)]"));
}
