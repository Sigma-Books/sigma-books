//! Fournisseur **fictif** : réponses programmées, pour les tests de sorties hostiles et
//! d'injection de prompt (ADR 0036 point 1, ADR 0038 point 5). Il **capture** chaque requête
//! reçue : un test de minimisation lit ce qui serait réellement parti (ADR 0036 point 4,
//! menaces F5.3, IA17).
//!
//! Aucune E/S, aucune horloge : la durée d'une réponse fictive est nulle.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::erreur::ErreurFournisseur;
use crate::fournisseur::FournisseurModele;
use crate::requete::{ReponseBrute, RequeteModele};

/// Ce que le fictif fera à l'appel suivant.
#[derive(Clone, PartialEq, Eq)]
pub enum Programme {
    /// Répond ces octets.
    Reponse {
        /// Octets de la réponse (hostiles ou non).
        octets: Vec<u8>,
        /// Jetons entrants déclarés.
        jetons_entrants: u32,
        /// Jetons sortants déclarés.
        jetons_sortants: u32,
    },
    /// Échoue.
    Erreur(ErreurFournisseur),
}

impl fmt::Debug for Programme {
    /// Sans le contenu de la réponse programmée (menace F2.11) : tailles et codes seulement.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reponse {
                octets,
                jetons_entrants,
                jetons_sortants,
            } => f
                .debug_struct("Reponse")
                .field("octets", &octets.len())
                .field("jetons_entrants", jetons_entrants)
                .field("jetons_sortants", jetons_sortants)
                .finish(),
            Self::Erreur(e) => f.debug_tuple("Erreur").field(e).finish(),
        }
    }
}

impl Programme {
    /// Réponse en octets, sans jetons déclarés.
    #[must_use]
    pub fn octets(octets: impl Into<Vec<u8>>) -> Self {
        Self::Reponse {
            octets: octets.into(),
            jetons_entrants: 0,
            jetons_sortants: 0,
        }
    }

    /// Réponse en texte.
    #[must_use]
    pub fn texte(texte: &str) -> Self {
        Self::octets(texte.as_bytes())
    }
}

/// Fournisseur fictif : file de réponses programmées, requêtes capturées.
#[derive(Debug, Default)]
pub struct FournisseurFictif {
    file: Mutex<VecDeque<Programme>>,
    recues: Mutex<Vec<RequeteModele>>,
}

impl FournisseurFictif {
    /// Fournisseur sans réponse programmée (il échoue avec `FictifEpuise`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ajoute une réponse programmée (consommée dans l'ordre).
    #[must_use]
    pub fn avec(self, programme: Programme) -> Self {
        self.file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(programme);
        self
    }

    /// Requêtes reçues, dans l'ordre.
    #[must_use]
    pub fn requetes_recues(&self) -> Vec<RequeteModele> {
        self.recues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Nombre d'appels reçus.
    #[must_use]
    pub fn nombre_appels(&self) -> usize {
        self.recues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

impl FournisseurFictif {
    fn repondre(&self, requete: &RequeteModele) -> Result<ReponseBrute, ErreurFournisseur> {
        self.recues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(requete.clone());
        let suivant = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        match suivant {
            None => Err(ErreurFournisseur::FictifEpuise),
            Some(Programme::Erreur(e)) => Err(e),
            Some(Programme::Reponse {
                octets,
                jetons_entrants,
                jetons_sortants,
            }) => ReponseBrute::new(
                octets,
                jetons_entrants,
                jetons_sortants,
                Duration::ZERO,
                requete.bornes().octets_reponse_max,
            ),
        }
    }
}

impl FournisseurModele for FournisseurFictif {
    fn appeler(
        &self,
        requete: &RequeteModele,
    ) -> impl Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send {
        std::future::ready(self.repondre(requete))
    }
}
