//! Traitement d'une requête dans le bac à sable : contrôles d'entrée, puis rasterisation.
//!
//! Les **contrôles d'entrée** (type réel, dimensions d'une image dans ses bornes) précèdent la
//! [`rasterisation`](crate::rasterisation), qui produit les pages PNG.

use std::io::{Read, Write};

use thiserror::Error;

use crate::confinement::ErreurConfinement;
use crate::entete::{Dimensions, lire_dimensions};
use crate::erreur::{CodeErreur, ErreurMessage};
use crate::limites::Limites;
use crate::message::{Reponse, Resultat};
use crate::rasterisation::rasteriser;
use crate::tube::{ecrire_message, lire_entete_requete, lire_fichier_requete};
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
    let resultat = match analyser_entree(fichier, limites)
        .and_then(|analyse| rasteriser(analyse.type_reel, fichier, limites))
    {
        Ok(succes) => Resultat::Succes(succes),
        Err(code) => Resultat::Erreur(code),
    };
    Reponse {
        correlation,
        resultat,
    }
}

/// Corps du processus : lit **une** requête sur `entree`, écrit **un** message sur `sortie`.
///
/// `confiner` est appelé **entre** l'en-tête (écrit par le superviseur : bornes de mémoire et de
/// temps) et le fichier (non fiable) : le fichier n'est lu qu'**après** le confinement. S'il
/// échoue, rien n'est lu ni écrit de plus.
///
/// Une requête illisible (en-tête invalide, fichier plus grand que la borne, tronqué) n'a
/// **aucune réponse** : le superviseur, qui ne reçoit pas de message, traite la pièce en
/// manuel. Rien n'est écrit sur l'erreur standard (F2.11).
///
/// # Errors
/// [`ErreurExecution`] : confinement refusé, requête invalide ou erreur d'écriture.
pub fn executer<R, W, C>(entree: &mut R, sortie: &mut W, confiner: C) -> Result<(), ErreurExecution>
where
    R: Read,
    W: Write,
    C: FnOnce(&Limites) -> Result<(), ErreurConfinement>,
{
    let entete = lire_entete_requete(entree)?;
    confiner(&entete.limites)?;
    let fichier = lire_fichier_requete(entree, &entete)?;
    let reponse = traiter(entete.correlation, &fichier, &entete.limites);
    drop(fichier);
    Ok(ecrire_message(
        sortie,
        &reponse.encoder()?,
        entete.limites.taille_sortie,
    )?)
}

/// Échec de [`executer`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErreurExecution {
    /// Le confinement n'a pas pu être appliqué : le fichier n'a pas été lu.
    #[error(transparent)]
    Confinement(#[from] ErreurConfinement),
    /// Requête ou réponse invalide.
    #[error(transparent)]
    Message(#[from] ErreurMessage),
}
