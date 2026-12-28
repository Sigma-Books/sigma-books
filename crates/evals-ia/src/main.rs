//! `evals-ia enregistrer <PAYS> <FICHIER>` : réenregistre la cassette du jeu de rejeu (oracle
//! fictif, aucun réseau). Pays : un code du paquet de pays, ou `ZZ` (pays factice).
//!
//! `evals-ia verifier [--reduit] [--cassettes <DOSSIER>]` : vérification des évaluations pour la CI (L4 PR 15b-3, ADR 0043).
//! Résumé Markdown sur la sortie standard (la CI l'ajoute à `$GITHUB_STEP_SUMMARY`), avertissements
//! sur la sortie d'erreur, code de sortie 1 s'il y a une régression. `--reduit` : tailles réduites
//! (essais locaux ; les verdicts statistiques ne changent pas). `--cassettes` : dossier des cassettes
//! à contrôler (défaut : `crates/ia/evals/cassettes` ; sert aux essais, il ne désactive aucun contrôle).
//!
//! Commande de développement : à relancer quand un prompt, le plan, les écritures types ou le
//! générateur changent (le test de rejeu le dit : « cassette périmée »).

use std::path::PathBuf;
use std::process::ExitCode;

use evals_ia::ErreurEvals;
use evals_ia::cassette::enregistrer_le_jeu_de_reference;
use evals_ia::dossier::{Dossier, ParametresPays};
use evals_ia::verification::{Tailles, Verification, non_attestes, verifier_pays};

const USAGE: &str = "usage : evals-ia enregistrer <PAYS> <FICHIER> | evals-ia verifier [--reduit] [--cassettes <DOSSIER>]";

fn parametres(pays: &str) -> Result<ParametresPays, ErreurEvals> {
    if pays == "ZZ" {
        ParametresPays::zz()
    } else {
        ParametresPays::depuis_paquet(pays)
    }
}

async fn enregistrer(pays: &str, fichier: &str) -> Result<(), ErreurEvals> {
    let dossier = Dossier::nouveau(parametres(pays)?)?;
    let f = enregistrer_le_jeu_de_reference(&dossier).await?;
    std::fs::write(fichier, f.en_octets()?)
        .map_err(|e| ErreurEvals::Cassette(format!("écriture : {e}")))
}

/// Cassette versionnée d'un pays (chemin fixé à la compilation : `crates/ia/evals/cassettes`).
fn cassette(dossier: Option<&str>, pays: &str) -> Result<Vec<u8>, ErreurEvals> {
    let chemin = dossier
        .map_or_else(
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ia/evals/cassettes"),
            PathBuf::from,
        )
        .join(format!("synthetique-{}-v1.json", pays.to_lowercase()));
    std::fs::read(&chemin)
        .map_err(|e| ErreurEvals::Cassette(format!("lecture de {} : {e}", chemin.display())))
}

async fn verifier(tailles: Tailles, cassettes: Option<&str>) -> Result<Verification, ErreurEvals> {
    let mut v = Verification::default();
    for pays in ["SN", "ZZ"] {
        let dossier = Dossier::nouveau(parametres(pays)?)?;
        v.lignes
            .extend(verifier_pays(&dossier, &cassette(cassettes, pays)?, tailles).await?);
    }
    v.lignes.extend(non_attestes());
    Ok(v)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let resultat = match args.as_slice() {
        ["enregistrer", pays, fichier] => enregistrer(pays, fichier).await.map(|()| 0),
        ["verifier", options @ ..] => {
            let mut tailles = Tailles::JEU_SYNTHETIQUE;
            let mut cassettes = None;
            let mut options = options.iter();
            while let Some(option) = options.next() {
                match *option {
                    "--reduit" => tailles = Tailles::REDUITE,
                    "--cassettes" => cassettes = options.next().copied(),
                    _ => {
                        eprintln!("{USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            if cassettes.is_none() && args.contains(&"--cassettes") {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            verifier(tailles, cassettes).await.map(|v| {
                print!("{}", v.markdown());
                for a in v.avertissements() {
                    eprintln!("::warning title=Échec listé disparu::{a}");
                }
                v.code_de_sortie()
            })
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match resultat {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("échec : {e}");
            ExitCode::FAILURE
        }
    }
}
