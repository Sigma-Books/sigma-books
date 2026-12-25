//! Serveur applicatif de Sigma Books : bibliothèque du binaire `api`.
//!
//! - [`facteurs`] : cryptographie de la méthode de secours et des codes de récupération
//!   (ADR 0012) : clé de l'instance, TOTP, Argon2id, mots de passe compromis ;
//! - [`base`] : accès à PostgreSQL sous le rôle applicatif, transaction au contexte de tenant
//!   (ADR 0011) et fonctions d'accès qui filtrent elles aussi par tenant ;
//! - [`horodatage`] : client des autorités d'horodatage RFC 3161 (ADR 0010) ;
//! - [`verification`] : vérification de la chaîne d'un dossier depuis la base (ADR 0007, 0010) ;
//! - [`pieces`] : pièces justificatives, stockage objet WORM compatible S3 (ADR 0015) ;
//! - [`superviseur`] : bac à sable des pièces (processus confiné, antivirus, états de traitement ;
//!   ADR 0035, 0039) ;
//! - [`ia`] : fournisseur de modèle sortant (HTTPS, liste blanche, politique de localisation,
//!   plafonds, coût ; ADR 0036, 0039) ;
//! - [`serveur`] : serveur HTTP, pipeline authentification → contexte → Cedar → transaction →
//!   cas d'usage, en-têtes, anti-CSRF, erreurs uniformes, journaux en liste blanche, limites.

#![forbid(unsafe_code)]

pub mod alertes;
pub mod avis;
pub mod base;
pub mod contexte_dossier;
pub mod courriel;
pub mod doublon;
pub mod engagement;
pub mod envoi;
pub mod extraction;
pub mod facteurs;
pub mod horodatage;
pub mod ia;
pub mod imputation;
pub mod instance;
pub mod parametres_fiscaux;
pub mod pieces;
pub mod reception_courriel;
pub mod serveur;
pub mod superviseur;
pub mod verification;
