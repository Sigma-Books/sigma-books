//! Lecture et écriture **bornées** sur un tube (ADR 0035 point 1.8).
//!
//! Le tube est le seul canal du processus : le superviseur le crée pour une tâche, ce qui
//! tient lieu d'authentification (une signature n'authentifierait pas un processus compromis,
//! ADR 0035 point 4). Les fonctions sont génériques sur [`Read`] et [`Write`] : le processus y
//! passe son entrée et sa sortie standard, le superviseur les tubes de l'enfant, les tests des
//! tampons en mémoire.
//!
//! Règles communes : la longueur annoncée est comparée à la borne **avant** toute lecture ;
//! la mémoire n'est réservée qu'au rythme des octets **réellement reçus** (une annonce
//! mensongère ne réserve rien) ; **un seul message** : après lui, la fin du flux est exigée.
//! Le lecteur d'un message attend donc la fermeture du tube par l'autre bout : c'est au
//! superviseur de borner la durée (ADR 0035 point 1.7).

use std::io::{ErrorKind, Read, Write};

use crate::erreur::ErreurMessage;
use crate::message::{EnteteRequete, LONGUEUR_ENTETE_REQUETE, Requete};

/// Exige la fin du flux.
fn verifier_fin<R: Read>(tube: &mut R) -> Result<(), ErreurMessage> {
    let mut octet = [0u8; 1];
    loop {
        match tube.read(&mut octet) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err(ErreurMessage::OctetsEnTrop),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Lit exactement `taille` octets, puis exige la fin du flux.
fn lire_puis_finir<R: Read>(tube: &mut R, taille: u64) -> Result<Vec<u8>, ErreurMessage> {
    let mut octets = Vec::new();
    let lu = tube.by_ref().take(taille).read_to_end(&mut octets)?;
    if lu as u64 != taille {
        return Err(ErreurMessage::Tronque);
    }
    verifier_fin(tube)?;
    Ok(octets)
}

/// Lit **un message** : longueur sur 4 octets (grand-boutiste), puis son contenu, puis la fin
/// du flux.
///
/// # Errors
/// [`ErreurMessage::TropLong`] si la longueur annoncée dépasse `borne` (rien d'autre n'est
/// lu) ; [`ErreurMessage::Tronque`] si le flux s'arrête avant ; [`ErreurMessage::OctetsEnTrop`]
/// si un octet suit le message ; [`ErreurMessage::Es`] sinon.
pub fn lire_message<R: Read>(tube: &mut R, borne: u32) -> Result<Vec<u8>, ErreurMessage> {
    let mut longueur = [0u8; 4];
    tube.read_exact(&mut longueur)?;
    let annonce = u32::from_be_bytes(longueur);
    if annonce > borne {
        return Err(ErreurMessage::TropLong {
            annonce: u64::from(annonce),
            borne: u64::from(borne),
        });
    }
    lire_puis_finir(tube, u64::from(annonce))
}

/// Écrit **un message** : longueur sur 4 octets, puis le contenu, puis vide les tampons.
///
/// # Errors
/// [`ErreurMessage::TropLong`] si le contenu dépasse `borne` (rien n'est écrit) ;
/// [`ErreurMessage::Es`] sur une erreur d'écriture.
pub fn ecrire_message<W: Write>(
    tube: &mut W,
    contenu: &[u8],
    borne: u32,
) -> Result<(), ErreurMessage> {
    let longueur = u32::try_from(contenu.len())
        .ok()
        .filter(|l| *l <= borne)
        .ok_or(ErreurMessage::TropLong {
            annonce: contenu.len() as u64,
            borne: u64::from(borne),
        })?;
    tube.write_all(&longueur.to_be_bytes())?;
    tube.write_all(contenu)?;
    tube.flush()?;
    Ok(())
}

/// Écrit une requête : l'en-tête (version, corrélation, bornes, taille), puis le fichier.
///
/// # Errors
/// [`ErreurMessage::TropLong`] si le fichier dépasse `limites.taille_fichier` (rien n'est
/// écrit) ; [`ErreurMessage::Es`] sur une erreur d'écriture.
pub fn ecrire_requete<W: Write>(tube: &mut W, requete: &Requete) -> Result<(), ErreurMessage> {
    let entete = requete.entete()?;
    requete.limites.valider()?;
    if requete
        .limites
        .verifier_taille(entete.taille_fichier)
        .is_err()
    {
        return Err(ErreurMessage::TropLong {
            annonce: entete.taille_fichier,
            borne: requete.limites.taille_fichier,
        });
    }
    tube.write_all(&entete.encoder())?;
    tube.write_all(&requete.fichier)?;
    tube.flush()?;
    Ok(())
}

/// Lit l'**en-tête** d'une requête (version, corrélation, bornes, taille annoncée) et vérifie
/// la taille annoncée contre la borne **avant** toute lecture du fichier. Seul le superviseur
/// écrit cet en-tête : le worker peut s'en servir pour se confiner (limites de mémoire et de
/// temps) **avant** de lire le premier octet du fichier non fiable.
///
/// # Errors
/// [`ErreurMessage`] : en-tête tronqué ou invalide (version, borne nulle),
/// [`ErreurMessage::TropLong`] si le fichier annoncé dépasse la borne.
pub fn lire_entete_requete<R: Read>(tube: &mut R) -> Result<EnteteRequete, ErreurMessage> {
    let mut brut = [0u8; LONGUEUR_ENTETE_REQUETE];
    tube.read_exact(&mut brut)?;
    let entete = EnteteRequete::decoder(&brut)?;
    if entete
        .limites
        .verifier_taille(entete.taille_fichier)
        .is_err()
    {
        return Err(ErreurMessage::TropLong {
            annonce: entete.taille_fichier,
            borne: entete.limites.taille_fichier,
        });
    }
    Ok(entete)
}

/// Lit le fichier d'une requête : exactement la taille annoncée par `entete`, puis la fin du
/// flux.
///
/// # Errors
/// [`ErreurMessage::Tronque`] si le flux s'arrête avant, [`ErreurMessage::OctetsEnTrop`] si un
/// octet suit le fichier.
pub fn lire_fichier_requete<R: Read>(
    tube: &mut R,
    entete: &EnteteRequete,
) -> Result<Vec<u8>, ErreurMessage> {
    lire_puis_finir(tube, entete.taille_fichier)
}

/// Lit une requête : l'en-tête, puis exactement la taille annoncée, puis la fin du flux.
/// La taille annoncée est comparée à la borne **avant** de lire le fichier.
///
/// # Errors
/// [`ErreurMessage`] : en-tête invalide (version, borne nulle), [`ErreurMessage::TropLong`] si
/// le fichier annoncé dépasse la borne, tronqué, octets en trop.
pub fn lire_requete<R: Read>(tube: &mut R) -> Result<Requete, ErreurMessage> {
    let entete = lire_entete_requete(tube)?;
    let fichier = lire_fichier_requete(tube, &entete)?;
    Ok(Requete {
        correlation: entete.correlation,
        limites: entete.limites,
        fichier,
    })
}
