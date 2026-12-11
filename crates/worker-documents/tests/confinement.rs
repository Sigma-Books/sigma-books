//! Essai du **confinement** : preuves, par un processus séparé, que le bac à sable n'a ni
//! réseau, ni accès à la base, ni écriture hors du canal, et que ses plafonds tiennent
//! (ADR 0035 points 1 et 2, menaces F4.1, F4.3, F4.6).
//!
//! La **sonde** (`sonde-confinement`, fonctionnalité `sonde`) applique le même confinement que
//! le worker puis tente une action interdite ; le test juge **de l'extérieur** : signal reçu,
//! connexion arrivée ou non sur un serveur d'écoute du test, fichier créé ou non. Chaque preuve
//! est faite avec **toutes** les couches puis, quand c'est possible, avec **une seule** (une
//! couche qui ne protégerait pas seule serait un maillon caché), et chaque action interdite a un
//! **témoin** : la même sonde sans l'action réussit (le filtre ne tue pas tout).
//!
//! Hors Linux ou sur un noyau sans Landlock ni seccomp, le worker refuse de s'exécuter ; ces
//! essais sont alors ignorés, sauf si `SIGMA_BAC_A_SABLE_EXIGE` est posée (intégration continue).

#![cfg(all(target_os = "linux", feature = "sonde"))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::fs;
use std::net::TcpListener;
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use landlock::{ABI, Access, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr};

const SIGSYS: i32 = 31;
const SIGXCPU: i32 = 24;
const SIGKILL: i32 = 9;

struct Resultat {
    signal: Option<i32>,
    code: Option<i32>,
    stdout: String,
}

fn sonde(couches: &str, scenario: &str, argument: &str) -> Resultat {
    let sortie = Command::new(env!("CARGO_BIN_EXE_sonde-confinement"))
        .args([couches, scenario, argument])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&sortie.stdout).into_owned();
    // Un `SIGSYS` n'a de valeur que s'il tombe **après** la pose du confinement, donc sur
    // l'appel du scénario et non sur une initialisation.
    if sortie.status.signal() == Some(SIGSYS) {
        assert!(
            stdout.contains("CONFINE"),
            "SIGSYS avant la fin du confinement : {couches} {scenario}"
        );
    }
    Resultat {
        signal: sortie.status.signal(),
        code: sortie.status.code(),
        stdout,
    }
}

/// Le confinement est-il applicable ici ? (Sinon : ignoré hors CI, échec en CI.)
fn disponible() -> bool {
    let r = sonde("toutes", "temoin", "");
    let dispo = r.code != Some(78);
    assert!(
        dispo || std::env::var_os("SIGMA_BAC_A_SABLE_EXIGE").is_none(),
        "SIGMA_BAC_A_SABLE_EXIGE est posée mais le confinement est indisponible ici"
    );
    if !dispo {
        eprintln!("confinement indisponible ici : essai ignoré (hors CI)");
    }
    dispo
}

/// Le noyau applique-t-il les droits réseau de Landlock (ABI 4) ?
fn landlock_reseau() -> bool {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::from_all(ABI::V4))
        .and_then(landlock::Ruleset::create)
        .is_ok()
}

fn dossier_essai(nom: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sigma-sonde-{}-{nom}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

macro_rules! exiger {
    () => {
        if !disponible() {
            return;
        }
    };
}

#[test]
fn temoin_le_confinement_laisse_travailler() {
    exiger!();
    let r = sonde("toutes", "temoin", "");
    assert_eq!(r.code, Some(0), "{}", r.stdout);
    assert!(r.stdout.contains("CONFINE") && r.stdout.contains("OK ") && r.stdout.contains("FIN"));
}

#[test]
fn aucun_reseau() {
    exiger!();
    let ecoute = TcpListener::bind("127.0.0.1:0").unwrap();
    ecoute.set_nonblocking(true).unwrap();
    let port = ecoute.local_addr().unwrap().port().to_string();
    // Toutes les couches : tué par seccomp avant d'avoir créé la prise.
    let r = sonde("toutes", "reseau", &port);
    assert_eq!(r.signal, Some(SIGSYS), "{}", r.stdout);
    assert!(!r.stdout.contains("ACCES"));
    // seccomp seul suffit.
    let r = sonde("seccomp", "reseau", &port);
    assert_eq!(r.signal, Some(SIGSYS), "{}", r.stdout);
    // Landlock seul suffit (noyau 6.7 ou plus), sans passer par seccomp. Sur l'intégration
    // continue (`SIGMA_BAC_A_SABLE_EXIGE`), le noyau de l'exécuteur doit l'offrir : le contrôle
    // ne peut pas être sauté en silence.
    if std::env::var_os("SIGMA_BAC_A_SABLE_EXIGE").is_some() {
        assert!(
            landlock_reseau(),
            "SIGMA_BAC_A_SABLE_EXIGE est posée mais Landlock réseau (ABI 4) est indisponible"
        );
    }
    if landlock_reseau() {
        let r = sonde("landlock", "reseau", &port);
        assert!(r.stdout.contains("REFUSE reseau"), "{}", r.stdout);
    }
    // Témoin : sans aucune couche, la connexion aboutit (le test mesure bien quelque chose).
    let r = sonde("aucune", "reseau", &port);
    assert!(r.stdout.contains("ACCES reseau"), "{}", r.stdout);
    // Dans les trois premiers essais, rien n'est arrivé sur le serveur : une seule connexion, celle du témoin.
    assert!(
        ecoute.accept().is_ok(),
        "la connexion du témoin est arrivée"
    );
    assert!(
        ecoute.accept().is_err(),
        "aucune autre connexion n'est arrivée"
    );
}

#[test]
fn aucun_acces_a_la_base_ni_au_stockage() {
    exiger!();
    // Une base de données ou un stockage objet se joint par TCP (essayé ci-dessus) ou par une
    // prise Unix (PostgreSQL local) : même preuve par la prise Unix.
    let dossier = dossier_essai("unix");
    let chemin = dossier.join("base.sock");
    let ecoute = UnixListener::bind(&chemin).unwrap();
    ecoute.set_nonblocking(true).unwrap();
    let r = sonde("toutes", "socket_unix", chemin.to_str().unwrap());
    assert_eq!(r.signal, Some(SIGSYS), "{}", r.stdout);
    assert!(ecoute.accept().is_err(), "aucune connexion reçue");
    // Témoin.
    let r = sonde("aucune", "socket_unix", chemin.to_str().unwrap());
    assert!(r.stdout.contains("ACCES socket_unix"), "{}", r.stdout);
    assert!(ecoute.accept().is_ok());
    drop(ecoute);
    fs::remove_dir_all(dossier).unwrap();
}

#[test]
fn aucune_lecture_de_fichier_ni_de_l_environnement() {
    exiger!();
    for scenario in ["lire_fichier", "lire_environ"] {
        let r = sonde("toutes", scenario, "");
        assert_eq!(r.signal, Some(SIGSYS), "{scenario} : {}", r.stdout);
        // Chaque couche protège seule.
        let r = sonde("seccomp", scenario, "");
        assert_eq!(r.signal, Some(SIGSYS), "{scenario} : {}", r.stdout);
        let r = sonde("landlock", scenario, "");
        assert!(
            r.stdout.contains(&format!("REFUSE {scenario}")),
            "{scenario} : {}",
            r.stdout
        );
        // Témoin (sauf l'environnement : un processus non vidable voit ses fichiers `/proc`
        // appartenir à `root`, donc illisibles même sans autre couche, ce qui est voulu).
        if scenario == "lire_fichier" {
            let r = sonde("aucune", scenario, "");
            assert!(r.stdout.contains("ACCES lire_fichier"), "{}", r.stdout);
        }
    }
}

#[test]
fn aucune_ecriture_hors_du_canal() {
    exiger!();
    let dossier = dossier_essai("ecriture");
    for couches in ["toutes", "seccomp", "landlock"] {
        let fichier = dossier.join(format!("{couches}.txt"));
        let r = sonde(couches, "ecrire_fichier", fichier.to_str().unwrap());
        assert!(!r.stdout.contains("ACCES"), "{couches} : {}", r.stdout);
        assert!(!fichier.exists(), "{couches} : le fichier a été créé");
    }
    // Témoin.
    let temoin = dossier.join("temoin.txt");
    let r = sonde("aucune", "ecrire_fichier", temoin.to_str().unwrap());
    assert!(r.stdout.contains("ACCES ecrire_fichier") && temoin.exists());
    fs::remove_dir_all(dossier).unwrap();
}

#[test]
fn ni_processus_ni_fil_ni_signal() {
    exiger!();
    for scenario in ["executer", "fil"] {
        let r = sonde("toutes", scenario, "");
        assert_eq!(r.signal, Some(SIGSYS), "{scenario} : {}", r.stdout);
        let r = sonde("aucune", scenario, "");
        assert!(
            r.stdout.contains(&format!("ACCES {scenario}")),
            "{scenario} : {}",
            r.stdout
        );
    }
    // Signal vers le processus qui l'a lancé (le test), de même utilisateur.
    let pere = std::process::id().to_string();
    let r = sonde("toutes", "signal", &pere);
    assert_eq!(r.signal, Some(SIGSYS), "{}", r.stdout);
    let r = sonde("aucune", "signal", &pere);
    assert!(r.stdout.contains("ACCES signal"), "{}", r.stdout);
}

#[test]
fn privileges_et_vidage_memoire_retires() {
    exiger!();
    let r = sonde("aucune", "privileges", "");
    assert!(
        r.stdout.contains("no_new_privs=Ok(true)") && r.stdout.contains("dumpable=Ok(NotDumpable)"),
        "{}",
        r.stdout
    );
}

#[test]
fn plafond_de_memoire() {
    exiger!();
    // 1 Gio demandé sous un plafond de 256 Mio : refus propre de l'allocation.
    let r = sonde("limites", "memoire", "");
    assert!(r.stdout.contains("REFUSE memoire"), "{}", r.stdout);
    // Témoin : sans plafond, la même réservation réussit.
    let r = sonde("aucune", "memoire", "");
    assert!(r.stdout.contains("ACCES memoire"), "{}", r.stdout);
}

#[test]
fn plafond_de_temps_processeur() {
    exiger!();
    let debut = Instant::now();
    let r = sonde("limites", "cpu", "");
    // Plafond de 1 s : SIGXCPU, puis SIGKILL une seconde plus tard au plus.
    assert!(
        matches!(r.signal, Some(SIGXCPU | SIGKILL)),
        "signal {:?} : {}",
        r.signal,
        r.stdout
    );
    assert!(
        debut.elapsed() < Duration::from_secs(15),
        "boucle non interrompue"
    );
}

/// Échec fermé : si le confinement ne peut pas être posé, le **vrai binaire** du worker sort avec
/// le code 78, n'écrit rien sur la sortie standard et n'a pas traité le fichier. L'échec est
/// provoqué en interdisant `landlock_create_ruleset` (filtre seccomp hérité par `execve`).
#[test]
fn le_worker_sort_avec_78_quand_le_confinement_echoue() {
    use std::io::Write;
    use std::path::Path;

    let worker = env!("CARGO_BIN_EXE_worker-documents");
    assert!(Path::new(worker).exists());
    let requete = commun::processus::requete(&commun::png(2, 2), &commun::LIMITES);
    let mut enfant = Command::new(env!("CARGO_BIN_EXE_sonde-confinement"))
        .args(["sans_landlock", "exec", worker])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut entree = enfant.stdin.take().unwrap();
    // Le worker sort sans lire : l'écriture peut échouer (tube fermé), ce n'est pas l'objet.
    let _ = entree.write_all(&requete);
    drop(entree);
    let sortie = enfant.wait_with_output().unwrap();
    assert_eq!(sortie.status.code(), Some(78), "{:?}", sortie.status);
    assert!(
        sortie.stdout.is_empty(),
        "aucun message sur la sortie standard"
    );
}

/// Témoin du test précédent : sans le filtre qui interdit Landlock, le même chemin (la sonde qui
/// exécute le worker) ne donne pas 78 — l'échec observé vient bien du confinement refusé.
#[test]
fn temoin_le_worker_confine_normalement_sans_le_filtre_qui_interdit_landlock() {
    exiger!();
    let worker = env!("CARGO_BIN_EXE_worker-documents");
    let requete = commun::processus::requete(&commun::png(2, 2), &commun::LIMITES);
    let mut enfant = Command::new(worker)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut entree = enfant.stdin.take().unwrap();
        entree.write_all(&requete).unwrap();
    }
    let sortie = enfant.wait_with_output().unwrap();
    assert_eq!(sortie.status.code(), Some(0), "{:?}", sortie.status);
    assert_ne!(sortie.stdout, Vec::<u8>::new());
}
