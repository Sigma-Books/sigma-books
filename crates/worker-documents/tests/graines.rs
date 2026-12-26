//! Les semences du fuzzing de `reponse` et de `requete` suivent le protocole courant : une
//! semence au format périmé serait refusée dès le premier octet et n'explorerait rien (c'était le
//! cas des semences de `reponse` avant la PR 4d-1). Toute semence porte la version courante ;
//! `succes_mesuree.bin` est un message **entièrement valide** (page mesurée) qui doit se
//! décoder, `dimensions_mentent.bin` un message qui doit être refusé.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::many_single_char_names
)]

use std::fs;
use std::path::Path;

use worker_documents::{Limites, Reponse, Resultat, lire_requete};

/// Mêmes bornes que la cible `fuzz_targets/reponse.rs` : les quatre premiers octets de la
/// semence les choisissent.
fn limites(a: u8, b: u8, c: u8, d: u8) -> Limites {
    Limites {
        taille_fichier: 1 << 20,
        pages: u32::from(a) % 16 + 1,
        largeur: (u32::from(b) + 1) * 16,
        hauteur: (u32::from(c) + 1) * 16,
        pixels: (u64::from(b) + 1) * (u64::from(c) + 1) * 128,
        taille_sortie: (u32::from(d) + 1) * 16,
        delai_ms: 1_000,
        memoire_octets: 1 << 28,
        resolution_dpi: 150,
    }
}

#[test]
fn les_graines_de_reponse_suivent_le_protocole_courant() {
    let dossier = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds/reponse");
    let mut vues = 0;
    for entree in fs::read_dir(dossier).unwrap() {
        let chemin = entree.unwrap().path();
        let nom = chemin.file_name().unwrap().to_string_lossy().into_owned();
        let octets = fs::read(&chemin).unwrap();
        let [a, b, c, d, message @ ..] = octets.as_slice() else {
            panic!("{nom} : trop courte");
        };
        assert_eq!(
            message.get(..2),
            Some(&worker_documents::VERSION_PROTOCOLE.to_be_bytes()[..]),
            "{nom} : version périmée"
        );
        let decodee = Reponse::decoder(message, &limites(*a, *b, *c, *d), 7);
        if nom == "dimensions_mentent.bin" {
            assert!(decodee.is_err(), "{nom} doit être refusée");
        }
        if nom == "succes_mesuree.bin" {
            let Resultat::Succes(s) = decodee.unwrap_or_else(|e| panic!("{nom} : {e:?}")).resultat
            else {
                panic!("{nom} : succès attendu");
            };
            assert!(s.images[0].indicateurs.is_some());
        }
        vues += 1;
    }
    assert!(vues >= 7, "semences attendues : {vues}");
}

#[test]
fn les_graines_de_requete_ont_la_version_courante() {
    let dossier = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds/requete");
    for entree in fs::read_dir(dossier).unwrap() {
        let chemin = entree.unwrap().path();
        let nom = chemin.file_name().unwrap().to_string_lossy().into_owned();
        let octets = fs::read(&chemin).unwrap();
        if octets.len() >= 2 {
            assert_eq!(
                u16::from_be_bytes([octets[0], octets[1]]),
                worker_documents::VERSION_PROTOCOLE,
                "{nom} : version périmée"
            );
        }
        // Une requête valide se décode ; les autres sont refusées sans panique.
        let _ = lire_requete(&mut octets.as_slice());
    }
}
