//! Détection du type réel et lecture des en-têtes d'image sur des octets quelconques (menaces
//! F4.1, F4.4) : aucune panique ; dimensions toujours non nulles ; un fichier admis par
//! `analyser_entree` respecte les bornes ; les erreurs sont dans la liste fermée de l'analyse.
//!
//! Entrée : les deux premiers octets choisissent les bornes de dimensions, le reste est le
//! fichier.

#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use worker_documents::{CodeErreur, Limites, TypeReel, analyser_entree, detecter, lire_dimensions};

fuzz_target!(|octets: &[u8]| {
    let [a, b, fichier @ ..] = octets else {
        return;
    };
    let limites = Limites {
        taille_fichier: 1 << 20,
        pages: 10,
        largeur: (u32::from(*a) + 1) * 64,
        hauteur: (u32::from(*b) + 1) * 64,
        pixels: (u64::from(*a) + 1) * (u64::from(*b) + 1) * 2_048,
        taille_sortie: 1 << 20,
        delai_ms: 1_000,
        memoire_octets: 1 << 28,
        resolution_dpi: 150,
    };
    let type_reel = detecter(fichier);
    if let Some(t) = type_reel.filter(|t| t.est_image())
        && let Ok(d) = lire_dimensions(t, fichier)
    {
        assert!(d.largeur > 0 && d.hauteur > 0);
        assert_eq!(d.pixels(), u64::from(d.largeur) * u64::from(d.hauteur));
    }
    match analyser_entree(fichier, &limites) {
        Ok(analyse) => {
            assert_eq!(Some(analyse.type_reel), type_reel);
            assert_eq!(analyse.dimensions.is_some(), analyse.type_reel != TypeReel::Pdf);
            if let Some(d) = analyse.dimensions {
                assert!(limites.verifier_dimensions(d).is_ok());
            }
        }
        Err(code) => assert!(matches!(
            code,
            CodeErreur::TypeNonAdmis | CodeErreur::DocumentInvalide | CodeErreur::DimensionsExcessives
        )),
    }
});
