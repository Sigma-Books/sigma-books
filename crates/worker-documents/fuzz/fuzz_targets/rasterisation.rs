//! Rasterisation sur des octets quelconques (menaces F4.1, F4.4, F10.2) : le fichier est lu par
//! `hayro`, `png` et `zune-jpeg`, **sans** le confinement du processus (la cible fuzze le
//! code, pas le bac à sable). Aucun plantage mémoire, aucune boucle, aucune réservation
//! disproportionnée ; une panique d'une dépendance est interceptée comme en production (le
//! fichier est alors « illisible ») ; un succès respecte toutes les bornes et se valide par le
//! décodeur du superviseur, qui retrouve les mêmes pages ; la mesure de qualité d'image
//! (`mesure`, PR 4d-1) tourne sur les pixels de chaque page rasterisée et ne panique jamais.
//!
//! Bornes petites, pour que les bombes du fuzzeur échouent vite : 4 pages, 256 × 256, 20 000
//! pixels, 30 points par pouce.

#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use worker_documents::{Limites, Reponse, Resultat, traiter};

const LIMITES: Limites = Limites {
    taille_fichier: 1 << 20,
    pages: 4,
    largeur: 256,
    hauteur: 256,
    pixels: 20_000,
    taille_sortie: 1 << 20,
    delai_ms: 5_000,
    memoire_octets: 1 << 30,
    resolution_dpi: 30,
};

fuzz_target!(|octets: &[u8]| {
    // Comme le binaire : une panique rattrapée ne laisse aucune trace.
    std::panic::set_hook(Box::new(|_| {}));
    let reponse = traiter(7, octets, &LIMITES);
    if let Resultat::Succes(succes) = &reponse.resultat {
        assert!((1..=LIMITES.pages).contains(&succes.pages));
        assert_eq!(succes.images.len(), usize::try_from(succes.pages).unwrap_or(usize::MAX));
        for image in &succes.images {
            assert!(LIMITES.verifier_dimensions(worker_documents::Dimensions {
                largeur: image.largeur,
                hauteur: image.hauteur
            })
            .is_ok());
            // Mesure de qualité sur les pixels rasterisés : dans ses bornes ou absente.
            assert!(image.indicateurs.is_none_or(|i| i.dans_les_bornes()));
        }
        let encode = reponse.encoder().expect("réponse encodable");
        assert_eq!(Reponse::decoder(&encode, &LIMITES, 7).as_ref(), Ok(&reponse));
    }
});
