//! Consignes système **versionnées et publiques** (`crates/ia/prompts/`, Fondations §10,
//! ADR 0038 point 1). Aucune valeur propre à un pays : un test balaie les fichiers et le code.
//!
//! Toute modification d'une consigne change son **empreinte** (clé des cassettes) et relance
//! la suite d'évaluations (menace IA11, ADR 0043 point 3).

use crate::delimitation::Delimiteur;
use crate::schema::{Etape, TypeDocument, VERSION_SCHEMA};

/// Consigne versionnée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptVersionne {
    /// Nom stable.
    pub nom: &'static str,
    /// Version de la consigne (incrémentée à chaque modification de fond).
    pub version: u32,
    /// Étape qui l'emploie.
    pub etape: Etape,
    /// Texte, avec la marque de frontière `{{FRONTIERE}}`.
    pub modele: &'static str,
}

impl PromptVersionne {
    /// Texte envoyé au modèle, frontière de la requête incluse.
    #[must_use]
    pub fn rendre(&self, delimiteur: &Delimiteur) -> String {
        delimiteur.rendre_consigne(self.modele)
    }
}

/// Classification.
pub const CLASSIFICATION: PromptVersionne = PromptVersionne {
    nom: "classification",
    version: VERSION_SCHEMA,
    etape: Etape::Classification,
    modele: include_str!("../prompts/classification-v1.txt"),
};

/// Extraction d'une facture ou d'un avoir.
pub const EXTRACTION_FACTURE: PromptVersionne = PromptVersionne {
    nom: "extraction-facture",
    version: VERSION_SCHEMA,
    etape: Etape::Extraction,
    modele: include_str!("../prompts/extraction-facture-v1.txt"),
};

/// Extraction d'un reçu.
pub const EXTRACTION_RECU: PromptVersionne = PromptVersionne {
    nom: "extraction-recu",
    version: VERSION_SCHEMA,
    etape: Etape::Extraction,
    modele: include_str!("../prompts/extraction-recu-v1.txt"),
};

/// Extraction d'un relevé.
pub const EXTRACTION_RELEVE: PromptVersionne = PromptVersionne {
    nom: "extraction-releve",
    version: VERSION_SCHEMA,
    etape: Etape::Extraction,
    modele: include_str!("../prompts/extraction-releve-v1.txt"),
};

/// Extraction d'un avis de virement.
pub const EXTRACTION_AVIS: PromptVersionne = PromptVersionne {
    nom: "extraction-avis-virement",
    version: VERSION_SCHEMA,
    etape: Etape::Extraction,
    modele: include_str!("../prompts/extraction-avis-virement-v1.txt"),
};

/// Imputation.
pub const IMPUTATION: PromptVersionne = PromptVersionne {
    nom: "imputation",
    version: VERSION_SCHEMA,
    etape: Etape::Imputation,
    modele: include_str!("../prompts/imputation-v1.txt"),
};

/// Toutes les consignes (balayées par les tests et par la vérification d'empreinte de la CI).
pub const PROMPTS: [&PromptVersionne; 6] = [
    &CLASSIFICATION,
    &EXTRACTION_FACTURE,
    &EXTRACTION_RECU,
    &EXTRACTION_RELEVE,
    &EXTRACTION_AVIS,
    &IMPUTATION,
];

/// Consigne d'extraction d'un type de document, si le type est pris en charge.
#[must_use]
pub const fn pour_extraction(type_document: TypeDocument) -> Option<&'static PromptVersionne> {
    match type_document {
        TypeDocument::FactureAchat
        | TypeDocument::FactureVente
        | TypeDocument::AvoirAchat
        | TypeDocument::AvoirVente => Some(&EXTRACTION_FACTURE),
        TypeDocument::Recu => Some(&EXTRACTION_RECU),
        TypeDocument::ReleveBancaire | TypeDocument::ReleveMobileMoney => Some(&EXTRACTION_RELEVE),
        TypeDocument::AvisVirement => Some(&EXTRACTION_AVIS),
        TypeDocument::NoteDeFrais | TypeDocument::RecapitulatifPaie | TypeDocument::Autre => None,
    }
}
