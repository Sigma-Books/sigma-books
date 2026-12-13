//! Orchestration IA : produit uniquement des propositions destinées au brouillard.
//!
//! Ce crate est **pur** (règle absolue 3, ADR 0036 point 1) : aucune E/S, aucune base, aucun
//! réseau, aucune horloge, aucun aléa (la frontière de délimitation et les dates sont passées
//! en paramètre). `tests/isolement.rs` en garde la liste des dépendances et le code.
//!
//! La sortie du modèle est **non fiable** (menace F5.2, ADR 0038) :
//! - [`schema`] : schémas versionnés, `deny_unknown_fields`, montants en chaînes décimales,
//!   aucun champ de confiance ;
//! - [`validation`] : un seul objet JSON, bornes de taille et de profondeur contrôlées avant
//!   l'analyse, textes courts sans contrôle ni bidirectionnel, comptes, journaux et étiquettes
//!   **parmi les candidats envoyés** seulement ; un champ isolé illisible est vidé avec alerte ;
//! - [`delimitation`] : textes de documents enrobés entre des balises à **frontière aléatoire** ;
//! - [`prompts`] : consignes publiques et versionnées (`prompts/`), sans valeur de pays ;
//! - [`requete`] et [`fournisseur`] : requête typée (aucun outil, aucun nom de fichier, aucun
//!   montant d'historique), réponse brute bornée, trait [`FournisseurModele`] ;
//! - [`fictif`] et [`enregistreur`] : réponses programmées (tests de sorties hostiles) et
//!   cassettes rejouées (CI).
//!
//! - [`politique`] et [`plafonds`] : politique de localisation (refus par défaut, ADR 0036) et
//!   plafonds de coût (obligatoires, ADR 0039), fonctions pures évaluées avant chaque appel.
//!
//! Aucun fournisseur réel ni client HTTP ici : ils sont dans `api` (L4 PR 7).

#![forbid(unsafe_code)]

pub mod contexte;
pub mod delimitation;
pub mod enregistreur;
pub mod erreur;
pub mod fictif;
pub mod fournisseur;
pub mod limites;
pub mod plafonds;
pub mod politique;
pub mod prompts;
pub mod requete;
pub mod schema;
pub mod valeurs;
pub mod validation;

pub use contexte::{CandidatsImputation, ContexteSortie, DeviseConnue};
pub use delimitation::{Delimiteur, Frontiere, NatureChamp};
pub use enregistreur::{Cassette, Enregistreur, Rejoueur};
pub use erreur::{
    Borne, ErreurCassette, ErreurDelimitation, ErreurFournisseur, ErreurRequete, ErreurSortie,
    MotifTexte,
};
pub use fictif::{FournisseurFictif, Programme};
pub use fournisseur::FournisseurModele;
pub use limites::LimitesSortie;
pub use plafonds::{
    AppelEnvisage, Consommation, Plafond, Plafonds, PlafondsMois, PlafondsPiece, RefusPlafond,
    Tarif,
};
pub use politique::{
    Attestation, AutorisationPays, ClasseDonnees, CodePays, Decision, DemandeTraitement,
    Engagements, ErreurPolitique, ExigencesPays, FournisseurDeclare, ModeHebergement, MotifRefus,
    NomLogique, ParametreDossier, PolitiqueInstance, Region, RestrictionDossier, evaluer,
};
pub use requete::{
    BornesRequete, Candidat, ContexteImputation, ExempleHistorique, ImagePng, LigneContexte,
    ParametresContexte, ReponseBrute, RequeteModele,
};
pub use schema::{AlerteCode, AlerteModele, Etape, Extraction, TypeDocument};
pub use validation::{
    SortieValidee, valider_classification, valider_extraction, valider_imputation,
};
