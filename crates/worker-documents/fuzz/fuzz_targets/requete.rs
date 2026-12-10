//! Décodeur de la requête (en-tête puis fichier) lue sur le tube du processus, sur des octets
//! quelconques (menaces F4.5, F4.8) : aucune panique ; la mémoire ne suit jamais la taille
//! **annoncée** mais les octets reçus ; une requête acceptée respecte ses bornes et se réécrit
//! à l'identique.

#![no_main]
#![forbid(unsafe_code)]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use worker_documents::{ecrire_requete, lire_requete};

fuzz_target!(|octets: &[u8]| {
    let Ok(requete) = lire_requete(&mut Cursor::new(octets)) else {
        return;
    };
    assert!(requete.limites.valider().is_ok());
    assert!(requete.limites.verifier_taille(requete.fichier.len() as u64).is_ok());
    let mut ecrit = Vec::new();
    assert!(ecrire_requete(&mut ecrit, &requete).is_ok());
    assert_eq!(ecrit, octets);
});
