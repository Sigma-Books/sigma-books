//! Analyseur MIME du courriel entrant sur des octets quelconques (menaces F10.2, F10.5) : aucune
//! panique, bornes respectées, noms assainis, types confirmés par la signature, résultat
//! déterministe.

#![no_main]
#![forbid(unsafe_code)]

use formats::courriel::{LIMITES_ESSAI as LIMITES, TypeContenu, analyser};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|octets: &[u8]| {
    let premier = analyser(octets, &LIMITES);
    assert_eq!(premier, analyser(octets, &LIMITES));
    let Ok(courriel) = premier else {
        return;
    };
    assert!(courriel.parties <= LIMITES.parties);
    let normales = courriel.pieces.iter().filter(|p| !p.en_ligne).count();
    assert!(normales <= LIMITES.pieces);
    assert!(courriel.pieces.len() - normales <= LIMITES.pieces_en_ligne);
    let mut total = 0;
    for piece in &courriel.pieces {
        total += piece.octets.len();
        assert!(piece.octets.len() <= LIMITES.taille_piece);
        assert_eq!(TypeContenu::reconnaitre(&piece.octets), Some(piece.type_contenu));
        let nom = &piece.nom;
        assert!(nom.len() <= LIMITES.longueur_nom.max(9));
        assert!(nom.ends_with(&format!(".{}", piece.type_contenu.extension())));
        assert!(!nom.starts_with(['.', ' ', '=', '+', '-', '@']));
        assert!(!nom.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*']));
        assert!(!nom.chars().any(char::is_control));
        let segment = nom.split('.').next().unwrap_or_default().to_ascii_uppercase();
        assert!(!matches!(segment.as_str(), "CON" | "PRN" | "AUX" | "NUL"));
    }
    assert!(total <= 2 * LIMITES.taille_pieces);
    assert!(courriel.ecarts.len() <= courriel.parties);
    if let Some(adresse) = &courriel.expediteur {
        assert!(adresse.is_ascii() && !adresse.bytes().any(|o| o.is_ascii_control() || o == b' '));
        assert_eq!(adresse.matches('@').count(), 1);
    }
    if let Some(id) = &courriel.identifiant_message {
        assert!(!id.is_empty() && id.bytes().all(|o| o.is_ascii_graphic()));
    }
});
