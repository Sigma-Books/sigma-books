//! Le worker n'a ni réseau, ni base, ni dépendance à `api` (Fondations §3.8, ADR 0035 point 1,
//! menaces F4.1, F4.3). Les propriétés du **processus** (réseau coupé, système de fichiers,
//! seccomp) sont celles du bac à sable, essayées par les PR 3b et 4 ; ce test garde le **code**.

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

/// Les seules dépendances du crate. Toute autre est une décision explicite (justifiée dans
/// l'ADR 0035 amendé, la PR, `deny.toml`) : ce test échoue pour la rendre visible.
/// `thiserror` : erreurs ; `hayro` : rastériseur de PDF (Rust sûr) ; `png`, `zune-jpeg` :
/// décodage des images ; `landlock`, `seccompiler`, `rustix`, `libc` : confinement natif
/// (Linux ; `libc` ne sert qu'aux constantes de numéros d'appels système).
const DEPENDANCES_ADMISES: [&str; 8] = [
    "thiserror",
    "hayro",
    "png",
    "zune-jpeg",
    "landlock",
    "seccompiler",
    "rustix",
    "libc",
];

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

/// Chemins qui donnent accès au réseau, au système de fichiers, à l'environnement ou à d'autres
/// processus, cherchés dans le code **sans ses espaces** (`std :: fs` est trouvé aussi).
const CHEMINS_INTERDITS: [&str; 15] = [
    "std::net",
    "std::fs",
    "std::env",
    "std::os",
    "std::process::Command",
    "std::*",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "tokio",
    "hyper",
    "sqlx",
    "reqwest",
    "libc::",
];

/// Identifiants qui, dans une instruction `use std…;` (groupes à accolades compris :
/// `use std::{env, fs};`, `use std::process::{Command};`), donnent le même accès. `process`
/// seul reste admis (`ExitCode` du binaire).
const IDENTIFIANTS_INTERDITS: [&str; 7] = ["net", "fs", "env", "os", "Command", "Stdio", "Child"];

/// Cherche dans un source Rust ce que le worker ne doit pas utiliser.
///
/// **Heuristique de garde, pas une garantie** : elle rate un accès écrit autrement (macro,
/// alias, appel dans une dépendance). La garantie réelle est le **bac à sable** (réseau coupé,
/// système de fichiers en lecture seule, seccomp ; PR 3b et 4) ; ce test empêche seulement
/// qu'un accès entre dans le code par inadvertance.
fn usages_interdits(source: &str) -> Vec<String> {
    let code: Vec<&str> = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let mut trouves = Vec::new();
    let aplati: String = code.concat().split_whitespace().collect();
    // `libc` ne sert qu'aux constantes d'appels système et de protection mémoire (filtre
    // seccomp de `confinement.rs`) : aucune fonction de `libc` n'est admise.
    let aplati = aplati
        .replace("libc::SYS_", "")
        .replace("libc::PROT_EXEC", "")
        .replace("libc::MAP_ANONYMOUS", "");
    for chemin in CHEMINS_INTERDITS {
        if aplati.contains(chemin) {
            trouves.push(chemin.to_owned());
        }
    }
    // Instructions `use std…;` : tous les identifiants, accolades comprises.
    for instruction in code.join(" ").split(';') {
        let instruction = instruction.trim();
        let Some(reste) = instruction
            .rsplit("use std")
            .next()
            .filter(|_| instruction.contains("use std"))
        else {
            continue;
        };
        for identifiant in reste.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if IDENTIFIANTS_INTERDITS.contains(&identifiant) {
                trouves.push(format!("use std … {identifiant}"));
            }
        }
    }
    // `unsafe` (hors `forbid(unsafe_code)`), `extern`.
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
            // Les dépendances propres à une plateforme (`[target.….dependencies]`) comptent
            // comme les autres ; les dépendances de construction sont interdites.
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
fn le_balayage_trouve_les_ecritures_courantes_et_groupees() {
    for (source, attendu) in [
        ("use std::{env, fs};", "use std … env"),
        ("use std::process::{Command};", "use std … Command"),
        (
            "use std::{\n    io,\n    net::TcpStream,\n};",
            "use std … net",
        ),
        ("let _ = std :: fs :: read(\"x\");", "std::fs"),
        ("use std::process::Command as C;", "std::process::Command"),
        ("use std::*;", "std::*"),
        ("unsafe { f() }", "unsafe/extern"),
        ("let _ = libc::getpid();", "libc::"),
    ] {
        assert!(
            usages_interdits(source).iter().any(|t| t == attendu),
            "{source:?} : {:?}",
            usages_interdits(source)
        );
    }
    // Ce que le binaire et la bibliothèque utilisent vraiment passe ; commentaires ignorés.
    for source in [
        "use std::process::ExitCode;\nuse std::io::{self, Read, Write};",
        "// use std::net::TcpStream;\n#![forbid(unsafe_code)]",
        "regles.insert(libc::SYS_read, vec![]);\nlet p = libc::PROT_EXEC;\nlet q = libc::MAP_ANONYMOUS;",
    ] {
        assert_eq!(usages_interdits(source), Vec::<String>::new(), "{source:?}");
    }
}

#[test]
fn aucun_acces_reseau_fichier_environnement_ou_unsafe_dans_le_code() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut dossiers = vec![src];
    let mut lus = 0;
    while let Some(dossier) = dossiers.pop() {
        for entree in fs::read_dir(&dossier).expect("src lisible") {
            let chemin = entree.expect("entrée lisible").path();
            // `src/bin/` : sonde d'essai du confinement, derrière la fonctionnalité `sonde`
            // (jamais livrée) ; elle tente justement des accès interdits.
            if chemin.ends_with("bin") {
                continue;
            }
            if chemin.is_dir() {
                dossiers.push(chemin);
            } else if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = fs::read_to_string(&chemin).expect("source lisible");
                let trouves = usages_interdits(&texte);
                assert!(trouves.is_empty(), "{} : {trouves:?}", chemin.display());
                lus += 1;
            }
        }
    }
    assert!(lus >= 10, "fichiers sources lus : {lus}");
}

#[test]
fn chaque_racine_interdit_le_code_unsafe() {
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for fichier in ["lib.rs", "main.rs", "bin/sonde_confinement.rs"] {
        let texte = fs::read_to_string(racine.join(fichier)).expect("source lisible");
        assert!(texte.contains("#![forbid(unsafe_code)]"), "{fichier}");
    }
}
