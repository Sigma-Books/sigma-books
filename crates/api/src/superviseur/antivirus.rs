//! Antivirus : le trait que le superviseur interroge (ADR 0035 point 5, menace F4.7).
//!
//! Le verdict porte sur les **octets de la pièce**, transmis **par flux** (jamais par un chemin
//! partagé, jamais par une ligne de commande : Dolibarr lance `clamdscan` par un shell,
//! `htdocs/core/class/antivir.class.php:133-165`, contre-exemple). Trois verdicts :
//! - `Sain` ;
//! - `Infecte` : une signature a été reconnue ;
//! - `Indetermine` : pas de verdict fiable (erreur, délai, bornes dépassées). **Traité comme
//!   `Infecte`** : la pièce n'est jamais envoyée au modèle ni servie. Dolibarr converge : un
//!   virus (`-99`) comme une erreur du scanneur (`-98`, y compris « la commande n'a pas pu être
//!   lancée : sans verdict, le fichier ne doit pas être déclaré sain », `antivir.class.php:118-120`)
//!   arrêtent le dépôt (`htdocs/core/lib/files.lib.php:1457`). Odoo et Tryton n'ont pas
//!   d'antivirus : pas de convergence à chercher, **choix Sigma** pour le confinement.
//!
//! Une **panne** de l'antivirus ([`ErreurAntivirus`]) n'est pas un verdict : le superviseur
//! rejoue la tâche (délai doublé, tentatives bornées) puis, au-delà, range la pièce en
//! `Indetermine`.

pub use crate::base::traitement::VerdictAntivirus as Verdict;
use crate::pieces::stockage::Futur;

/// L'antivirus n'a pas pu être interrogé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurAntivirus {
    /// Service injoignable, délai dépassé, réponse incohérente.
    #[error("antivirus indisponible")]
    Indisponible,
}

/// Antivirus interrogé par le superviseur.
pub trait Antivirus: Send + Sync + 'static {
    /// Verdict sur les octets d'une pièce.
    fn analyser<'a>(&'a self, octets: &'a [u8]) -> Futur<'a, Result<Verdict, ErreurAntivirus>>;

    /// Contrôle de démarrage : l'antivirus répond et ses signatures sont récentes. Le pipeline
    /// ne démarre pas s'il échoue (ADR 0035 point 3).
    fn verifier(&self) -> Futur<'_, Result<(), ErreurAntivirus>>;
}
