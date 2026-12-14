//! Fournisseur de modèle **sortant** (lot L4, PR 7 ; ADR 0036, 0038, 0039).
//!
//! - [`config`] : réglages d'instance (IA désactivée par défaut ; bornes et plafonds sans valeur
//!   par défaut) ;
//! - [`declarations`] : fichier de l'exploitant (fournisseurs, régions, étapes, classes de
//!   données, engagements, tarifs, triplets par pays de dossier, attestations) ;
//! - [`adresses`], [`http`] : client HTTPS borné, liste blanche d'hôtes, adresses internes
//!   refusées, redirections refusées, TLS vérifié ;
//! - [`protocole`], [`fournisseur`] : adaptateur « chat completions » et implémentation de
//!   [`ia::FournisseurModele`] ;
//! - [`service`] : garde d'un appel (interrupteurs, politique, plafonds, réservation, appel,
//!   résultat), sur le pool `sigma_ia`.
//!
//! **Aucun appel réel n'est faisable avant** : un fournisseur retenu après mesure (ADR 0036
//! point 1), la politique de l'instance qui l'autorise pour le pays du dossier, les formalités du
//! paquet de pays attestées si le traitement est hors territoire, un avis juridique et l'accord des
//! cabinets (ADR 0036 point 5). Le pipeline qui appelle [`service::ServiceIa`] est celui des PR 8
//! et 9 ; la décision Cedar de l'action de la tâche est prise au début de la transaction de la
//! tâche, **avant** cet appel (ADR 0039 point 1).

pub mod adresses;
pub mod config;
pub mod declarations;
pub mod fournisseur;
pub mod http;
pub mod protocole;
pub mod service;
pub(crate) mod tls;
