//! Worker de traitement isolé des documents non fiables (Fondations §3.8, ADR 0035).
//!
//! Ce crate contient le **protocole** entre le superviseur (`api`) et le processus confiné,
//! la **détection du type réel** d'un fichier, les **limites**, la **rasterisation** (PDF,
//! PNG, JPEG vers des PNG minimaux) et le **confinement natif** du processus. Il n'a ni réseau,
//! ni base, ni fichier, ni variable d'environnement : le processus ne parle que par deux tubes
//! (entrée et sortie standard) créés par le superviseur, et se confine avant de lire le fichier.
//!
//! Le **protocole** (messages, tubes, limites, codes d'erreur, type réel, en-têtes) est toujours
//! compilé ; le **moteur** (analyse, rasterisation, confinement) l'est avec la fonctionnalité
//! `moteur` (active par défaut) : le superviseur de `api` n'en a pas besoin et ne l'embarque pas.
//!
//! - [`message`] : [`Requete`] (limites + octets du fichier) et [`Reponse`] (un seul message
//!   borné), format binaire canonique, tout champ validé au décodage ;
//! - [`tube`] : lecture et écriture bornées sur un tube (taille contrôlée **avant** la lecture) ;
//! - [`type_reel`] : type d'après la signature, jamais l'extension ni le type annoncé ;
//! - [`entete`] : dimensions d'une image lues dans son en-tête, sans décoder un pixel ;
//! - [`qualite`] et `mesure` : indicateurs de qualité d'image (types du protocole ; mesure dans le
//!   worker seulement), seuils lus par `api` ;
//! - [`rasterisation`] : pages PNG, métadonnées retirées par reconstruction ;
//! - [`confinement`] : Landlock, limites du noyau, seccomp, appliqués avant la lecture du fichier ;
//! - [`limites`] : bornes reçues de l'appelant (jamais codées ici, ADR 0035 point 7) ;
//! - [`erreur`] : codes d'erreur stables (liste fermée) et erreurs de protocole.

#![forbid(unsafe_code)]

#[cfg(feature = "moteur")]
pub mod analyse;
#[cfg(feature = "moteur")]
pub mod confinement;
pub mod entete;
pub mod erreur;
pub mod limites;
pub mod message;
#[cfg(feature = "moteur")]
pub mod mesure;
pub mod qualite;
#[cfg(feature = "moteur")]
pub mod rasterisation;
pub mod tube;
pub mod type_reel;

#[cfg(feature = "moteur")]
pub use analyse::{Analyse, ErreurExecution, analyser_entree, executer, traiter};
#[cfg(feature = "moteur")]
pub use confinement::{Couches, ErreurConfinement};
pub use entete::{Dimensions, lire_dimensions};
pub use erreur::{CODE_SORTIE_CONFINEMENT_ECHOUE, CodeErreur, ErreurEntete, ErreurMessage};
pub use limites::Limites;
pub use message::{
    EnteteRequete, FormatImage, ImagePage, LONGUEUR_ENTETE_REQUETE, LONGUEUR_INDICATEURS, Reponse,
    Requete, Resultat, Succes, VERSION_PROTOCOLE,
};
pub use qualite::{Indicateurs, IndicateursPage, NETTETE_MAX, ROGNAGE_MAX};
#[cfg(feature = "moteur")]
pub use rasterisation::rasteriser;
pub use tube::{
    ecrire_message, ecrire_requete, lire_entete_requete, lire_fichier_requete, lire_message,
    lire_requete,
};
pub use type_reel::{TypeReel, detecter};
