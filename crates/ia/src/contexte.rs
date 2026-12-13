//! Contexte de validation : ce que le validateur sait du dossier et de ce qui a été envoyé.
//!
//! Tout vient de l'appelant (le dossier, le paquet de pays, la requête réellement envoyée) :
//! aucune devise, aucun compte, aucun journal n'est connu de ce crate (règle absolue 9).

use std::collections::BTreeSet;

use crate::erreur::ErreurSortie;
use crate::valeurs::CodeDevise;

/// Échelle maximale admise pour une devise (décimales), plafond structurel.
pub const DECIMALES_PLAFOND: u8 = 8;

/// Une devise gérée par le dossier et son nombre de décimales.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviseConnue {
    /// Code.
    pub code: CodeDevise,
    /// Nombre de décimales de la devise (donnée du dossier ou du paquet, jamais codée ici).
    pub decimales: u8,
}

/// Contexte de validation d'une extraction : devise du dossier et devises connues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContexteSortie {
    devise_dossier: CodeDevise,
    devises: Vec<DeviseConnue>,
}

impl ContexteSortie {
    /// Construit le contexte. La devise du dossier doit figurer dans la liste.
    ///
    /// # Errors
    /// [`ErreurSortie::ContexteInvalide`] si la devise du dossier est absente de la liste, si
    /// une devise est en double ou si un nombre de décimales dépasse [`DECIMALES_PLAFOND`].
    pub fn new(
        devise_dossier: CodeDevise,
        devises: Vec<DeviseConnue>,
    ) -> Result<Self, ErreurSortie> {
        let uniques: BTreeSet<&CodeDevise> = devises.iter().map(|d| &d.code).collect();
        if uniques.len() != devises.len()
            || !uniques.contains(&devise_dossier)
            || devises.iter().any(|d| d.decimales > DECIMALES_PLAFOND)
        {
            return Err(ErreurSortie::ContexteInvalide);
        }
        Ok(Self {
            devise_dossier,
            devises,
        })
    }

    /// Devise de tenue du dossier.
    #[must_use]
    pub const fn devise_dossier(&self) -> &CodeDevise {
        &self.devise_dossier
    }

    /// Nombre de décimales d'une devise connue.
    #[must_use]
    pub fn decimales(&self, code: &CodeDevise) -> Option<u8> {
        self.devises
            .iter()
            .find(|d| &d.code == code)
            .map(|d| d.decimales)
    }
}

/// Candidats **réellement envoyés** au modèle pour l'imputation. Le modèle choisit parmi eux ;
/// tout le reste est refusé, **sans appariement approximatif** (menace IA3 ; ADR 0038 point 2,
/// contre OCA `base_business_document_import/models/business_document_import.py:1245-1306`
/// qui retombe sur un préfixe).
///
/// À construire avec [`crate::requete::ContexteImputation::candidats`] pour que ce que le
/// validateur accepte soit **exactement** ce qui a été envoyé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidatsImputation {
    pub(crate) comptes: BTreeSet<String>,
    pub(crate) journaux: BTreeSet<String>,
    pub(crate) etiquettes_tva: BTreeSet<String>,
    pub(crate) nombre_lignes: u32,
}

impl CandidatsImputation {
    /// Construit les candidats.
    #[must_use]
    pub fn new(
        comptes: impl IntoIterator<Item = String>,
        journaux: impl IntoIterator<Item = String>,
        etiquettes_tva: impl IntoIterator<Item = String>,
        nombre_lignes: u32,
    ) -> Self {
        Self {
            comptes: comptes.into_iter().collect(),
            journaux: journaux.into_iter().collect(),
            etiquettes_tva: etiquettes_tva.into_iter().collect(),
            nombre_lignes,
        }
    }

    /// Nombre de lignes du contexte.
    #[must_use]
    pub const fn nombre_lignes(&self) -> u32 {
        self.nombre_lignes
    }
}
