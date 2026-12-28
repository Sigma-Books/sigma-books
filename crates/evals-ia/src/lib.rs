//! Harnais d'évaluation de l'IA (L4 PR 15a, ADR 0043, spec §22.2).
//!
//! **Un score d'oracle (ou du rejeu de ses cassettes) ne mesure aucun modèle** : il valide la
//! plomberie. Chaque [`mesure::Rapport`] porte le nom du fournisseur mesuré.
//!
//! Crate de **développement** : un générateur **déterministe** de documents factices avec vérité
//! terrain exacte ([`generateur`]), un rendu en pages PNG ([`rendu`]), un fournisseur fictif
//! « oracle » dégradable ([`oracle`]), le harnais qui fait passer chaque document par les mêmes
//! fonctions que le pipeline ([`harnais`]), les mesures (numérateur, dénominateur : [`mesure`]) et
//! les cassettes versionnées avec empreinte de contenu ([`cassette`]).
//!
//! Aucun appel réseau, aucune clé, aucune donnée réelle : tout est synthétique (règle absolue 8).
//! Le client HTTP d'un vrai modèle reste dans `api` ; ce harnais est générique sur le trait
//! `FournisseurModele`, l'évaluation d'un vrai modèle (manuelle, hors CI) l'y branche.

#![forbid(unsafe_code)]

pub mod alea;
pub mod cassette;
pub mod confiance;
pub mod dedup;
pub mod dossier;
pub mod erreur;
pub mod extraction_pieces;
pub mod generateur;
pub mod harnais;
pub mod injection;
pub mod injection_mesure;
pub mod mesure;
pub mod oracle;
pub mod pieces;
pub mod rendu;
pub mod statistique;
pub mod verification;

pub use erreur::ErreurEvals;
