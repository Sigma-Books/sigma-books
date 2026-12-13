//! Le binaire `sigma-verifier` : rapport, codes de retour, arguments.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

const VERIFIER: &str = env!("CARGO_BIN_EXE_sigma-verifier");
const TETE: &str = "13b4cf3aa80611d5f46d9bdb6fdc110d1adcc51f9ce1be0a737146af7b6a9e62";

fn vecteur() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vecteurs/export-v1.txt")
}

fn lancer(arguments: &[&str]) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(VERIFIER).args(arguments).output().unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

#[test]
fn export_integre_code_0() {
    let chemin = vecteur();
    let (code, sortie, _) = lancer(&[
        "--dossier",
        "dossier-test",
        "--tete",
        TETE,
        chemin.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("RÉSULTAT : INTÈGRE"));
}

/// Export v4 (étiquettes fiscales) : intègre, ancré sur sa tête ; une étiquette retouchée est
/// signalée (code 1).
#[test]
fn export_v4_integre_puis_etiquette_retouchee() {
    let chemin =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vecteurs/export-v4-reference.txt");
    let (code, sortie, _) = lancer(&[
        "--tete",
        "b1b215cdafa1c86839a791244b2f9ff702abb9154ae62e33027190aafe70cf6b",
        chemin.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("export v4"), "{sortie}");
    let retouche = std::fs::read_to_string(&chemin).unwrap().replacen(
        "fiscal-regime=IMP18",
        "fiscal-regime=HORS_CHAMP",
        1,
    );
    let copie = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("export-v4-retouche.txt");
    std::fs::write(&copie, retouche).unwrap();
    let (code, sortie, _) = lancer(&[copie.to_str().unwrap()]);
    assert_eq!(code, 1, "{sortie}");
    assert!(sortie.contains("VT-2026-000003"), "{sortie}");
}

/// Export v5 (devise de tenue CDF) : intègre et ancré sur sa tête ; la devise de tenue retouchée
/// est signalée (code 1), sans que le vérificateur ait besoin d'une table de devises.
#[test]
fn export_v5_integre_puis_devise_retouchee() {
    let chemin =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vecteurs/export-v5-reference.txt");
    let (code, sortie, _) = lancer(&[
        "--dossier",
        "dossier-cdf",
        "--tete",
        "3f4eb22f9321573164686b7ba8fb9afb7d5d065b43691662c6f4f666ce52756d",
        chemin.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("export v5"), "{sortie}");
    assert!(sortie.contains("RÉSULTAT : INTÈGRE"), "{sortie}");
    let retouche = std::fs::read_to_string(&chemin).unwrap().replacen(
        "devise-tenue=CDF",
        "devise-tenue=XAF",
        1,
    );
    let copie = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("export-v5-retouche.txt");
    std::fs::write(&copie, retouche).unwrap();
    let (code, sortie, _) = lancer(&[copie.to_str().unwrap()]);
    assert_eq!(code, 1, "{sortie}");
    assert!(sortie.contains("VT-2026-000001"), "{sortie}");
}

#[test]
fn export_altere_code_1() {
    let altere =
        std::fs::read_to_string(vecteur())
            .unwrap()
            .replacen("montant=2500", "montant=25000", 2);
    let chemin = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("export-altere.txt");
    std::fs::write(&chemin, altere).unwrap();
    let (code, sortie, _) = lancer(&[chemin.to_str().unwrap()]);
    assert_eq!(code, 1, "{sortie}");
    assert!(sortie.contains("OD-2026-000001"), "{sortie}");
    assert!(sortie.contains("RÉSULTAT : ANOMALIES"), "{sortie}");
}

#[test]
fn usage_incorrect_code_2() {
    for arguments in [
        &[][..],
        &["--tete", "zz", "x"],
        &["--inconnue", "x"],
        &["a", "b"],
        &["--dossier"],
    ] {
        let (code, _, erreur) = lancer(arguments);
        assert_eq!(code, 2, "{arguments:?}");
        assert!(erreur.contains("Usage"), "{erreur}");
    }
    let (code, _, erreur) = lancer(&["/chemin/inexistant"]);
    assert_eq!(code, 2);
    assert!(erreur.contains("impossible"), "{erreur}");
}

#[test]
fn aide_et_version() {
    let (code, sortie, _) = lancer(&["--aide"]);
    assert_eq!(code, 0);
    assert!(sortie.contains("Codes de retour"));
    let (code, sortie, _) = lancer(&["--version"]);
    assert_eq!(code, 0);
    assert!(sortie.starts_with("sigma-verifier "));
}

fn fichier(nom: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(nom)
        .to_str()
        .unwrap()
        .to_owned()
}

#[test]
fn export_v2_horodate_code_0() {
    let (code, sortie, _) = lancer(&[
        "--dossier",
        "dossier-test",
        &fichier("tests/vecteurs/export-v2.txt"),
    ]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("(export v2)"), "{sortie}");
    assert!(sortie.contains("2 jeton(s) vérifié(s)"), "{sortie}");
    assert!(!sortie.contains("Attention"), "{sortie}");
}

#[test]
fn ancre_supplementaire() {
    // Une racine déjà intégrée, fournie en DER : acceptée, sans effet sur le verdict.
    let (code, sortie, _) = lancer(&[
        "--ancre",
        &fichier("src/horodatage/ancres/digicert-trusted-root-g4.der"),
        &fichier("tests/vecteurs/export-v2.txt"),
    ]);
    assert_eq!(code, 0, "{sortie}");
    for arguments in [
        &["--ancre", "/chemin/inexistant", "x"][..],
        &[
            "--ancre",
            fichier("tests/vecteurs/export-v1.txt").as_str(),
            "x",
        ],
        &["--ancre"],
    ] {
        let (code, _, erreur) = lancer(arguments);
        assert_eq!(code, 2, "{arguments:?}");
        assert!(erreur.contains("--ancre"), "{erreur}");
    }
}

#[test]
fn export_d_audit_reconnu_et_verifie() {
    let vecteur = fichier("tests/vecteurs/audit-v1/export-dossier.txt");
    let tete = "383591bb3c62f7f173bb7d0240c89aa9e336de54ae972721263740f3a1434509";
    let (code, sortie, _) = lancer(&["--tete", tete, &vecteur]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("chaîne d'audit intègre"), "{sortie}");
    // Ancrage différent, entrée altérée, export tronqué : code 1.
    let (code, sortie, _) = lancer(&["--tete", TETE, &vecteur]);
    assert_eq!(code, 1, "{sortie}");
    let original = std::fs::read_to_string(&vecteur).unwrap();
    for (nom, contenu) in [
        ("audit-altere.txt", original.replacen("rang=3", "rang=4", 1)),
        (
            "audit-tronque.txt",
            original.replacen("fin-export\n", "", 1),
        ),
    ] {
        let chemin = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nom);
        std::fs::write(&chemin, contenu).unwrap();
        let (code, sortie, _) = lancer(&[chemin.to_str().unwrap()]);
        assert_eq!(code, 1, "{nom} : {sortie}");
    }
    // Cabinet et dossier attendus : ceux de l'export, acceptés.
    let (code, sortie, _) = lancer(&[
        "--cabinet",
        "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f",
        "--dossier",
        "0193e0c3-1111-4a2b-8c3d-000000000001",
        &vecteur,
    ]);
    assert_eq!(code, 0, "{sortie}");
    // L'export intact d'un autre dossier, ou d'un autre cabinet, est refusé (code 1).
    for (option, valeur) in [
        ("--dossier", "0193e0c3-1111-4a2b-8c3d-000000000002"),
        ("--cabinet", "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e70"),
    ] {
        let (code, sortie, _) = lancer(&[option, valeur, &vecteur]);
        assert_eq!(code, 1, "{option} : {sortie}");
        assert!(sortie.contains("autre dossier"), "{sortie}");
    }
    // Options sans objet ou mal formées : code 2.
    let (code, _, _) = lancer(&["--dossier", "dossier-test", &vecteur]);
    assert_eq!(code, 2);
    let (code, _, _) = lancer(&["--cabinet", "pas-un-uuid", &vecteur]);
    assert_eq!(code, 2);
    let (code, _, _) = lancer(&[
        "--cabinet",
        "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f",
        &fichier("tests/vecteurs/export-v1.txt"),
    ]);
    assert_eq!(code, 2);
}

/// Export d'audit v2 (entrées d'un acteur IA, ADR 0037) : lu comme le v1, par le même binaire.
#[test]
fn export_d_audit_v2_reconnu_et_verifie() {
    let vecteur = fichier("tests/vecteurs/audit-v2/export-dossier-mixte.txt");
    let tete = "88bf01f139c9811ea8f7e34217527f854af4fe54a9a0780420df7a9ee6aa0dff";
    let (code, sortie, _) = lancer(&[
        "--tete",
        tete,
        "--cabinet",
        "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f",
        "--dossier",
        "0193e0c3-1111-4a2b-8c3d-000000000001",
        &vecteur,
    ]);
    assert_eq!(code, 0, "{sortie}");
    assert!(sortie.contains("chaîne d'audit intègre"), "{sortie}");
    let original = std::fs::read_to_string(&vecteur).unwrap();
    // Entrée de l'IA altérée, en-tête incohérent, version d'export inconnue : code 1, avec un
    // message qui dit pourquoi (jamais une vérification à moitié).
    for (nom, contenu, message) in [
        (
            "audit-v2-altere.txt",
            original.replacen("valeur=moyen", "valeur=eleve", 1),
            "altér",
        ),
        (
            "audit-v2-entete-v1.txt",
            original.replacen("export-audit v2", "export-audit v1", 1),
            "en-tête",
        ),
        (
            "audit-v3-inconnu.txt",
            original.replacen("export-audit v2", "export-audit v3", 1),
            "mettez à jour",
        ),
    ] {
        let chemin = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nom);
        std::fs::write(&chemin, contenu).unwrap();
        let (code, sortie, _) = lancer(&[chemin.to_str().unwrap()]);
        assert_eq!(code, 1, "{nom} : {sortie}");
        assert!(sortie.contains(message), "{nom} : {sortie}");
    }
}
