//! Décodeur du message de sortie du bac à sable sur des octets quelconques (menaces F4.2, F4.5,
//! F4.8) : aucune panique, jamais de réservation selon une longueur annoncée ; un message
//! accepté respecte **toutes** les bornes, ses images ont la signature et les dimensions
//! annoncées, et il se réécrit à l'identique (encodage canonique).
//!
//! Entrée : les quatre premiers octets choisissent les bornes (pages, dimensions, taille de
//! sortie), le reste est le message (corrélation attendue : 7).

#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use worker_documents::{Limites, Reponse, Resultat, detecter, lire_dimensions};

const CORRELATION: u64 = 7;

fuzz_target!(|octets: &[u8]| {
    let [a, b, c, d, message @ ..] = octets else {
        return;
    };
    let limites = Limites {
        taille_fichier: 1 << 20,
        pages: u32::from(*a) % 16 + 1,
        largeur: (u32::from(*b) + 1) * 16,
        hauteur: (u32::from(*c) + 1) * 16,
        pixels: (u64::from(*b) + 1) * (u64::from(*c) + 1) * 128,
        taille_sortie: (u32::from(*d) + 1) * 16,
        delai_ms: 1_000,
        memoire_octets: 1 << 28,
        resolution_dpi: 150,
    };
    let Ok(reponse) = Reponse::decoder(message, &limites, CORRELATION) else {
        return;
    };
    assert!(message.len() <= usize::try_from(limites.taille_sortie).unwrap_or(usize::MAX));
    assert_eq!(reponse.correlation, CORRELATION);
    assert_eq!(reponse.encoder().as_deref(), Ok(message));
    if let Resultat::Succes(succes) = reponse.resultat {
        assert!((1..=limites.pages).contains(&succes.pages));
        assert_eq!(succes.images.len(), usize::try_from(succes.pages).unwrap_or(usize::MAX));
        for image in &succes.images {
            let type_reel = image.format.type_reel();
            assert_eq!(detecter(&image.octets), Some(type_reel));
            let dimensions = lire_dimensions(type_reel, &image.octets).expect("en-tête relu");
            assert_eq!((dimensions.largeur, dimensions.hauteur), (image.largeur, image.hauteur));
            assert!(limites.verifier_dimensions(dimensions).is_ok());
            // Indicateurs de qualité : absents (page non mesurée) ou dans leurs bornes.
            assert!(image.indicateurs.is_none_or(|i| i.dans_les_bornes()));
        }
        // L'agrégation au pire des pages ne panique jamais et reste dans les bornes.
        assert!(succes.indicateurs().mesure.is_none_or(|m| m.dans_les_bornes()));
    }
});
