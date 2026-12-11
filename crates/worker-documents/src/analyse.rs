//! Traitement d'une requête dans le bac à sable : contrôles d'entrée, puis (PR 3b) rasterisation.
//!
//! La PR 3a pose les **contrôles d'entrée** : type réel, dimensions d'une image dans ses
//! bornes. Un fichier admis reçoit pour l'instant le code [`CodeErreur::RasterisationIndisponible`],
//! que la PR 3b remplace par les pages rasterisées.

use std::io::{Read, Write};

use crate::entete::{Dimensions, lire_dimensions};
use crate::erreur::{CodeErreur, ErreurMessage};
use crate::limites::Limites;
use crate::message::{Reponse, Resultat};
use crate::tube::{ecrire_message, lire_requete};
use crate::type_reel::{TypeReel, detecter};

/// Ce que les contrôles d'entrée apprennent d'un fichier admis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Analyse {
    /// Type réel (signature).
    pub type_reel: TypeReel,
    /// Dimensions lues dans l'en-tête, pour une image ; `None` pour un PDF (le nombre de pages
    /// et les dimensions des pages viennent du rastériseur, PR 3b).
    pub dimensions: Option<Dimensions>,
}

/// Contrôles d'entrée sur les octets d'un fichier. La **taille** est déjà contrôlée à la
/// lecture de la requête ([`crate::tube::lire_requete`]).
///
/// # Errors
/// [`CodeErreur::TypeNonAdmis`] (signature inconnue), [`CodeErreur::DocumentInvalide`] (en-tête
/// d'image illisible), [`CodeErreur::DimensionsExcessives`], [`CodeErreur::TropDePages`] (une
/// image fait une page : seulement si la borne de pages est nulle, ce que [`Limites::valider`]
/// interdit).
pub fn analyser_entree(octets: &[u8], limites: &Limites) -> Result<Analyse, CodeErreur> {
    let type_reel = detecter(octets).ok_or(CodeErreur::TypeNonAdmis)?;
    if !type_reel.est_image() {
        return Ok(Analyse {
            type_reel,
            dimensions: None,
        });
    }
    limites.verifier_pages(1)?;
    let dimensions =
        lire_dimensions(type_reel, octets).map_err(|_| CodeErreur::DocumentInvalide)?;
    limites.verifier_dimensions(dimensions)?;
    Ok(Analyse {
        type_reel,
        dimensions: Some(dimensions),
    })
}

/// Traite une requête et rend l'unique réponse.
#[must_use]
pub fn traiter(correlation: u64, fichier: &[u8], limites: &Limites) -> Reponse {
    let code = match analyser_entree(fichier, limites) {
        // La rasterisation arrive avec la PR 3b.
        Ok(_) => CodeErreur::RasterisationIndisponible,
        Err(code) => code,
    };
    Reponse {
        correlation,
        resultat: Resultat::Erreur(code),
    }
}

/// Corps du processus : lit **une** requête sur `entree`, écrit **un** message sur `sortie`.
///
/// Une requête illisible (en-tête invalide, fichier plus grand que la borne, tronqué) n'a
/// **aucune réponse** : le superviseur, qui ne reçoit pas de message, traite la pièce en
/// manuel. Rien n'est écrit sur l'erreur standard (F2.11).
///
/// # Errors
/// [`ErreurMessage`] : requête invalide ou erreur d'écriture.
pub fn executer<R: Read, W: Write>(entree: &mut R, sortie: &mut W) -> Result<(), ErreurMessage> {
    let requete = lire_requete(entree)?;
    let reponse = traiter(requete.correlation, &requete.fichier, &requete.limites);
    ecrire_message(sortie, &reponse.encoder()?, requete.limites.taille_sortie)
}
