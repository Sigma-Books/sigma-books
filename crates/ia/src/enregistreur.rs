//! Enregistreur et cassettes rejouées (ADR 0043 point 3).
//!
//! Une **cassette** est la liste des réponses d'une exécution réelle sur le **jeu synthétique**,
//! indexées par l'**empreinte** de la requête ([`RequeteModele::empreinte`]). Rejouée en CI, elle
//! vérifie toute la logique en aval (schéma, contrôles, constructeur, score) **sans réseau ni
//! clé**. Un prompt, un modèle de texte, une page ou une borne modifiés changent l'empreinte :
//! la cassette est **périmée** et le rejeu le dit ([`ErreurFournisseur::CassettePerimee`]).
//!
//! Ce crate n'a aucune E/S : la lecture et l'écriture du fichier sont faites par l'appelant, qui
//! passe des octets ([`Cassette::depuis_octets`], [`Cassette::en_octets`]). Les cassettes ne
//! doivent contenir **que des identifiants factices** (menace IA16) : le contrôle automatique
//! est celui de la PR 15, ce crate ne peut pas le garantir.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::erreur::{ErreurCassette, ErreurFournisseur};
use crate::fournisseur::FournisseurModele;
use crate::requete::{ReponseBrute, RequeteModele};
use crate::schema::Etape;

/// Version du format de cassette.
pub const VERSION_CASSETTE: u32 = 1;

/// Une réponse enregistrée.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntreeCassette {
    /// Étape de la requête.
    pub etape: Etape,
    /// Empreinte de la requête (hexadécimal).
    pub empreinte: String,
    /// Réponse, en texte UTF-8.
    pub reponse: String,
    /// Jetons entrants déclarés.
    pub jetons_entrants: u32,
    /// Jetons sortants déclarés.
    pub jetons_sortants: u32,
}

/// Cassette : réponses enregistrées, dans l'ordre. Plusieurs entrées de même empreinte sont les
/// exécutions successives d'une même requête (ADR 0043 : trois exécutions).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cassette {
    /// Version du format.
    pub version: u32,
    /// Entrées.
    pub entrees: Vec<EntreeCassette>,
}

// `Debug` sans contenu : une cassette porte des réponses du modèle (menace F2.11).
impl fmt::Debug for EntreeCassette {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntreeCassette")
            .field("etape", &self.etape)
            .field("octets_reponse", &self.reponse.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Cassette {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cassette")
            .field("version", &self.version)
            .field("entrees", &self.entrees.len())
            .finish()
    }
}

impl<F> fmt::Debug for Enregistreur<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Enregistreur(..)")
    }
}

impl fmt::Debug for Rejoueur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rejoueur")
            .field("entrees", &self.cassette.entrees.len())
            .finish_non_exhaustive()
    }
}

impl Default for Cassette {
    fn default() -> Self {
        Self::vide()
    }
}

impl Cassette {
    /// Cassette vide.
    #[must_use]
    pub const fn vide() -> Self {
        Self {
            version: VERSION_CASSETTE,
            entrees: Vec::new(),
        }
    }

    /// Lit une cassette, taille bornée **avant** l'analyse.
    ///
    /// # Errors
    /// [`ErreurCassette`].
    pub fn depuis_octets(octets: &[u8], octets_max: usize) -> Result<Self, ErreurCassette> {
        if octets.len() > octets_max {
            return Err(ErreurCassette::TropGrande);
        }
        let c: Self = serde_json::from_slice(octets).map_err(|_| ErreurCassette::Invalide)?;
        if c.version == VERSION_CASSETTE {
            Ok(c)
        } else {
            Err(ErreurCassette::VersionInconnue)
        }
    }

    /// Sérialise la cassette.
    ///
    /// # Errors
    /// [`ErreurCassette::Invalide`] (ne se produit pas pour des données bien formées).
    pub fn en_octets(&self) -> Result<Vec<u8>, ErreurCassette> {
        serde_json::to_vec_pretty(self).map_err(|_| ErreurCassette::Invalide)
    }
}

/// Enveloppe un fournisseur et **enregistre** chacune de ses réponses réussies.
pub struct Enregistreur<F> {
    interieur: F,
    cassette: Mutex<Cassette>,
}

impl<F: FournisseurModele> Enregistreur<F> {
    /// Enveloppe `interieur` avec une cassette vide.
    #[must_use]
    pub fn new(interieur: F) -> Self {
        Self {
            interieur,
            cassette: Mutex::new(Cassette::vide()),
        }
    }

    /// Copie de la cassette enregistrée jusqu'ici.
    #[must_use]
    pub fn cassette(&self) -> Cassette {
        self.cassette
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl<F: FournisseurModele> FournisseurModele for Enregistreur<F> {
    async fn appeler(&self, requete: &RequeteModele) -> Result<ReponseBrute, ErreurFournisseur> {
        let reponse = self.interieur.appeler(requete).await?;
        let texte = std::str::from_utf8(reponse.octets())
            .map_err(|_| ErreurFournisseur::ReponseNonTextuelle)?
            .to_owned();
        self.cassette
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entrees
            .push(EntreeCassette {
                etape: requete.etape(),
                empreinte: requete.empreinte(),
                reponse: texte,
                jetons_entrants: reponse.jetons_entrants(),
                jetons_sortants: reponse.jetons_sortants(),
            });
        Ok(reponse)
    }
}

/// Rejoue une cassette. Pour une même empreinte, sert les entrées dans l'ordre et recommence
/// au début quand elles sont épuisées.
pub struct Rejoueur {
    cassette: Cassette,
    servies: Mutex<BTreeMap<String, usize>>,
}

impl Rejoueur {
    /// Rejoue `cassette`.
    #[must_use]
    pub fn new(cassette: Cassette) -> Self {
        Self {
            cassette,
            servies: Mutex::new(BTreeMap::new()),
        }
    }

    fn etape_connue(&self, etape: Etape) -> bool {
        self.cassette.entrees.iter().any(|e| e.etape == etape)
    }
}

impl Rejoueur {
    fn rejouer(&self, requete: &RequeteModele) -> Result<ReponseBrute, ErreurFournisseur> {
        let empreinte = requete.empreinte();
        let candidates: Vec<&EntreeCassette> = self
            .cassette
            .entrees
            .iter()
            .filter(|e| e.empreinte == empreinte)
            .collect();
        if candidates.is_empty() {
            return Err(if self.etape_connue(requete.etape()) {
                ErreurFournisseur::CassettePerimee
            } else {
                ErreurFournisseur::CassetteSansEntree
            });
        }
        let rang = {
            let mut servies = self.servies.lock().unwrap_or_else(PoisonError::into_inner);
            let compteur = servies.entry(empreinte).or_insert(0);
            let rang = *compteur % candidates.len();
            *compteur += 1;
            rang
        };
        let entree = candidates[rang];
        ReponseBrute::new(
            entree.reponse.clone().into_bytes(),
            entree.jetons_entrants,
            entree.jetons_sortants,
            Duration::ZERO,
            requete.bornes().octets_reponse_max,
        )
    }
}

impl FournisseurModele for Rejoueur {
    fn appeler(
        &self,
        requete: &RequeteModele,
    ) -> impl Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send {
        std::future::ready(self.rejouer(requete))
    }
}
