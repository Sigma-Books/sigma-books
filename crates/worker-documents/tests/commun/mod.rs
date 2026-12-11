//! Aides des tests d'intégration (aucune donnée réelle : en-têtes minimaux fabriqués).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use worker_documents::Limites;

/// Bornes **de test** (aucune valeur de production).
pub const LIMITES: Limites = Limites {
    taille_fichier: 100_000,
    pages: 10,
    largeur: 4_000,
    hauteur: 3_000,
    pixels: 8_000_000,
    taille_sortie: 1_000_000,
    delai_ms: 30_000,
    memoire_octets: 256 * 1024 * 1024,
    resolution_dpi: 150,
};

pub fn png(largeur: u32, hauteur: u32) -> Vec<u8> {
    let mut o = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
    o.extend_from_slice(b"IHDR");
    o.extend_from_slice(&largeur.to_be_bytes());
    o.extend_from_slice(&hauteur.to_be_bytes());
    o.extend_from_slice(&[8, 2, 0, 0, 0]);
    o
}

pub fn jpeg(largeur: u16, hauteur: u16) -> Vec<u8> {
    let mut o = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, b'J', b'F'];
    o.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8]);
    o.extend_from_slice(&hauteur.to_be_bytes());
    o.extend_from_slice(&largeur.to_be_bytes());
    o.extend_from_slice(&[1, 1, 0x11, 0]);
    o
}

pub mod fabrique;
pub mod processus;

/// Numéro de corrélation des essais en processus.
pub const CORRELATION_TEST: u64 = 4242;
