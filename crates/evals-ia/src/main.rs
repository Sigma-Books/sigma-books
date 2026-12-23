//! `evals-ia enregistrer <PAYS> <FICHIER>` : réenregistre la cassette du jeu de rejeu (oracle
//! fictif, aucun réseau). Pays : un code du paquet de pays, ou `ZZ` (pays factice).
//!
//! Commande de développement : à relancer quand un prompt, le plan, les écritures types ou le
//! générateur changent (le test de rejeu le dit : « cassette périmée »).

use std::process::ExitCode;

use evals_ia::cassette::enregistrer_le_jeu_de_reference;
use evals_ia::dossier::{Dossier, ParametresPays};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [commande, pays, fichier] = args.as_slice() else {
        eprintln!("usage : evals-ia enregistrer <PAYS> <FICHIER>");
        return ExitCode::from(2);
    };
    if commande != "enregistrer" {
        eprintln!("commande inconnue : {commande}");
        return ExitCode::from(2);
    }
    let resultat = async {
        let parametres = if pays == "ZZ" {
            ParametresPays::zz()?
        } else {
            ParametresPays::depuis_paquet(pays)?
        };
        let dossier = Dossier::nouveau(parametres)?;
        let f = enregistrer_le_jeu_de_reference(&dossier).await?;
        std::fs::write(fichier, f.en_octets()?)
            .map_err(|e| evals_ia::ErreurEvals::Cassette(format!("écriture : {e}")))
    }
    .await;
    match resultat {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("échec : {e}");
            ExitCode::FAILURE
        }
    }
}
