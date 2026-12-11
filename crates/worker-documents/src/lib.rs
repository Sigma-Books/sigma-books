//! Worker de traitement isolé des documents non fiables (Fondations §3.8, ADR 0035).
//!
//! Ce crate contient le **protocole** entre le superviseur (`api`) et le processus confiné,
//! la **détection du type réel** d'un fichier et les **limites** ; la rasterisation viendra
//! avec la PR 3b du lot L4. Il est **pur** : aucun réseau, aucune base, aucun fichier, aucune
//! variable d'environnement, aucune horloge. Le processus ne parle que par deux tubes (entrée
//! et sortie standard) créés par le superviseur.
//!
//! - [`message`] : [`Requete`] (limites + octets du fichier) et [`Reponse`] (un seul message
//!   borné), format binaire canonique, tout champ validé au décodage ;
//! - [`tube`] : lecture et écriture bornées sur un tube (taille contrôlée **avant** la lecture) ;
//! - [`type_reel`] : type d'après la signature, jamais l'extension ni le type annoncé ;
//! - [`entete`] : dimensions d'une image lues dans son en-tête, sans décoder un pixel ;
//! - [`limites`] : bornes reçues de l'appelant (jamais codées ici, ADR 0035 point 7) ;
//! - [`erreur`] : codes d'erreur stables (liste fermée) et erreurs de protocole.

#![forbid(unsafe_code)]

pub mod analyse;
pub mod entete;
pub mod erreur;
pub mod limites;
pub mod message;
pub mod tube;
pub mod type_reel;

pub use analyse::{Analyse, analyser_entree, executer, traiter};
pub use entete::{Dimensions, lire_dimensions};
pub use erreur::{CodeErreur, ErreurEntete, ErreurMessage};
pub use limites::Limites;
pub use message::{
    EnteteRequete, FormatImage, ImagePage, LONGUEUR_ENTETE_REQUETE, Reponse, Requete, Resultat,
    Succes, VERSION_PROTOCOLE,
};
pub use tube::{ecrire_message, ecrire_requete, lire_message, lire_requete};
pub use type_reel::{TypeReel, detecter};
