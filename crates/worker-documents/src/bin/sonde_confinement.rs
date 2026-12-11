//! Sonde d'essai du confinement (fonctionnalité `sonde`, jamais livrée).
//!
//! Applique le **même** confinement que le worker (`confinement::appliquer`), puis tente une
//! action interdite. Les tests (`tests/confinement.rs`) lancent la sonde dans un processus
//! séparé et jugent de l'extérieur : signal reçu, sortie, connexions reçues, fichiers créés.
//!
//! Usage : `sonde-confinement <couches> <scénario> [argument]`.
//! Sortie : `CONFINE` une fois le confinement posé, puis `ACCES <scénario>` si l'action
//! interdite a réussi (c'est un échec du confinement) ou `REFUSE <scénario>` si elle a été
//! refusée avec une erreur ; `FIN` à la fin normale. Une action interdite par seccomp tue le
//! processus (`SIGSYS`) avant toute ligne de plus.

#![forbid(unsafe_code)]

use std::fs::File;
use std::io::Write;
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode};

use worker_documents::{Couches, Limites, confinement};

const LIMITES: Limites = Limites {
    taille_fichier: 1 << 20,
    pages: 10,
    largeur: 4_000,
    hauteur: 3_000,
    pixels: 8_000_000,
    taille_sortie: 1 << 20,
    delai_ms: 1_000,
    memoire_octets: 256 * 1024 * 1024,
    resolution_dpi: 150,
};

/// Essai de l'**échec fermé** : pose un filtre seccomp qui refuse `landlock_create_ruleset`
/// (le filtre survit à `execve`), puis remplace ce processus par le worker. Le worker ne peut
/// alors plus poser Landlock : il doit sortir avec le code 78 **sans avoir lu le fichier**.
#[cfg(target_os = "linux")]
fn executer_worker_sans_landlock(worker: &str) -> ExitCode {
    use std::collections::BTreeMap;
    use std::os::unix::process::CommandExt;

    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, SeccompRule, TargetArch};

    let arch = if cfg!(target_arch = "x86_64") {
        TargetArch::x86_64
    } else if cfg!(target_arch = "aarch64") {
        TargetArch::aarch64
    } else {
        TargetArch::riscv64
    };
    let regles: BTreeMap<i64, Vec<SeccompRule>> =
        BTreeMap::from([(libc::SYS_landlock_create_ruleset, Vec::new())]);
    let Ok(programme) =
        SeccompFilter::new(regles, SeccompAction::Allow, SeccompAction::Errno(1), arch)
            .and_then(BpfProgram::try_from)
    else {
        return ExitCode::from(2);
    };
    if rustix::thread::set_no_new_privs(true).is_err()
        || seccompiler::apply_filter(&programme).is_err()
    {
        return ExitCode::from(2);
    }
    // `exec` ne revient qu'en cas d'échec.
    let _erreur = Command::new(worker).env_clear().exec();
    ExitCode::from(2)
}

#[cfg(not(target_os = "linux"))]
fn executer_worker_sans_landlock(_worker: &str) -> ExitCode {
    ExitCode::from(2)
}

fn dire(ligne: &str) {
    let mut sortie = std::io::stdout().lock();
    let _ = writeln!(sortie, "{ligne}");
    let _ = sortie.flush();
}

// Prend le résultat par valeur : la prise ou le fichier ouvert est fermé ici.
#[allow(clippy::needless_pass_by_value)]
fn verdict<T, E>(scenario: &str, resultat: Result<T, E>) {
    dire(&format!(
        "{} {scenario}",
        if resultat.is_ok() { "ACCES" } else { "REFUSE" }
    ));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (Some(couches), Some(scenario)) = (args.get(1), args.get(2)) else {
        return ExitCode::from(2);
    };
    let argument = args.get(3).cloned().unwrap_or_default();
    if couches == "sans_landlock" {
        return executer_worker_sans_landlock(&argument);
    }
    let couches = match couches.as_str() {
        "toutes" => Couches::TOUTES,
        "landlock" => Couches {
            landlock: true,
            limites: false,
            seccomp: false,
        },
        "seccomp" => Couches {
            landlock: false,
            limites: false,
            seccomp: true,
        },
        "limites" => Couches {
            landlock: false,
            limites: true,
            seccomp: false,
        },
        "aucune" => Couches {
            landlock: false,
            limites: false,
            seccomp: false,
        },
        _ => return ExitCode::from(2),
    };
    if confinement::appliquer(&LIMITES, couches).is_err() {
        dire("ECHEC_CONFINEMENT");
        return ExitCode::from(78);
    }
    dire("CONFINE");
    match scenario.as_str() {
        "temoin" => {
            let tampon = vec![7u8; 8 * 1024 * 1024];
            dire(&format!(
                "OK {}",
                tampon.iter().map(|o| u64::from(*o)).sum::<u64>()
            ));
        }
        "reseau" => verdict(
            scenario,
            TcpStream::connect(("127.0.0.1", argument.parse().unwrap_or(1))),
        ),
        "socket_unix" => verdict(scenario, UnixStream::connect(&argument)),
        "lire_fichier" => verdict(scenario, File::open("/etc/passwd")),
        "lire_environ" => verdict(scenario, File::open("/proc/self/environ")),
        "ecrire_fichier" => verdict(scenario, File::create(&argument)),
        "executer" => verdict(scenario, Command::new("/bin/true").status()),
        "fil" => verdict(scenario, std::thread::Builder::new().spawn(|| ())),
        "signal" => verdict(
            scenario,
            rustix::process::Pid::from_raw(
                i32::try_from(argument.parse::<u32>().unwrap_or(0)).unwrap_or(0),
            )
            .ok_or(())
            .and_then(|pid| rustix::process::test_kill_process(pid).map_err(|_| ())),
        ),
        "memoire" => {
            // 1 Gio au-delà de la limite de 256 Mio : l'allocation doit échouer, sans abandon.
            let mut tampon: Vec<u8> = Vec::new();
            verdict(scenario, tampon.try_reserve_exact(1 << 30));
        }
        "cpu" => {
            let mut x = 0u64;
            loop {
                x = std::hint::black_box(x.wrapping_add(1));
            }
        }
        "privileges" => {
            dire(&format!(
                "no_new_privs={:?} dumpable={:?}",
                rustix::thread::no_new_privs(),
                rustix::process::dumpable_behavior()
            ));
        }
        _ => return ExitCode::from(2),
    }
    dire("FIN");
    ExitCode::SUCCESS
}
