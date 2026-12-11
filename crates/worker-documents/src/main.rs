//! Processus du bac à sable : une requête sur l'entrée standard, un message sur la sortie
//! standard (les deux tubes créés par le superviseur). Aucun argument, aucune variable
//! d'environnement, aucun fichier, aucun réseau, rien sur l'erreur standard.

#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    match worker_documents::executer(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
