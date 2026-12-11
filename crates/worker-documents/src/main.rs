//! Processus du bac à sable : une requête sur l'entrée standard, un message sur la sortie
//! standard (les deux tubes créés par le superviseur). Aucun argument, aucune variable
//! d'environnement, aucun fichier, aucun réseau, rien sur l'erreur standard.
//!
//! Le processus se confine **avant** de lire le fichier ([`worker_documents::confinement`]) ;
//! si le confinement échoue, il sort avec [`CODE_SORTIE_CONFINEMENT_ECHOUE`] sans avoir lu le
//! fichier (aucun mode dégradé, ADR 0035 point 3).

#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

use worker_documents::{
    CODE_SORTIE_CONFINEMENT_ECHOUE, Couches, ErreurExecution, confinement, executer,
};

fn main() -> ExitCode {
    // Aucune trace sur l'erreur standard : un message de panique pourrait citer le fichier.
    std::panic::set_hook(Box::new(|_| {}));
    let resultat = executer(
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
        |limites| confinement::appliquer(limites, Couches::TOUTES),
    );
    match resultat {
        Ok(()) => ExitCode::SUCCESS,
        Err(ErreurExecution::Confinement(_)) => ExitCode::from(CODE_SORTIE_CONFINEMENT_ECHOUE),
        Err(ErreurExecution::Message(_)) => ExitCode::FAILURE,
    }
}
