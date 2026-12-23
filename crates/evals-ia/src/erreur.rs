//! Erreurs du harnais. Une erreur de **configuration** (cassette périmée, cassette sans entrée,
//! fournisseur fictif épuisé, donnée de référence invalide) n'est **jamais** absorbée en mesure :
//! elle arrête l'évaluation. Seule une panne **transitoire** d'un fournisseur réel est une
//! mesure (la pièce passe en traitement manuel, comme en production).

use ia::ErreurFournisseur;

/// Erreur d'évaluation.
#[derive(Debug, thiserror::Error)]
pub enum ErreurEvals {
    /// Données de référence (plan, écritures types, paquet de pays) invalides ou incomplètes.
    #[error("donnée de référence : {0}")]
    Reference(String),
    /// Configuration du fournisseur (cassette périmée ou sans entrée, fictif épuisé, destination
    /// refusée) : l'évaluation ne peut pas continuer.
    #[error("configuration du fournisseur : {0}")]
    Fournisseur(ErreurFournisseur),
    /// Cassette illisible, altérée (empreinte de contenu) ou contenant une donnée non synthétique.
    #[error("cassette : {0}")]
    Cassette(String),
    /// Requête que le harnais n'a pas pu construire.
    #[error("requête : {0}")]
    Requete(String),
}

impl ErreurEvals {
    pub(crate) fn reference(e: impl std::fmt::Display) -> Self {
        Self::Reference(e.to_string())
    }
}
