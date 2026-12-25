//! Réception du dépôt par courriel : travailleur de traitement et purge de la file (L4, PR
//! 14b-2b-1 ; ADR 0044 amendements du 2026-12-23, du 2026-12-24 et du 2026-12-25 ; ADR 0022 ;
//! menaces F10.1 à F10.5, F3.4, F3.5).
//!
//! Le webhook (PR 14b-2b-2) **consigne** le message brut dans `courriel_attente` et répond 202
//! sans chercher l'adresse. Ce module en est la suite, en deux boucles **indépendantes** :
//! - [`Purgeur`] : supprime les messages dont `expire_le` est passé et consigne leur abandon
//!   (`courriel_recu`, issue `abandonne`, motif `expire`, ou le compteur `abandon` quand
//!   l'adresse est inconnue). **Aucun message ne peut y survivre au-delà de sa vie**, que le
//!   traitement tourne ou non : la file n'est active que si la purge l'est ;
//! - [`Traiteur`] : prend les messages un à un (bail, jeton de prise), cherche l'adresse par
//!   l'empreinte du jeton, décide par Cedar (`DepotCourriel`), contrôle rejeu et plafonds,
//!   analyse le message (`formats::courriel`), consigne le verdict de chaque partie et dépose
//!   chaque pièce admise **par le même chemin que tout dépôt** (objet sous rétention, ligne de
//!   `piece` de source `courriel`, première ligne de traitement `recue`, tâche `analyse` : bac à
//!   sable, antivirus, quarantaine, ADR 0035), au nom de l'utilisateur technique
//!   `depot_courriel`, **jamais** d'un autre identifiant.
//!
//! Règles tenues partout : le message, l'expéditeur, l'objet et les noms sont des **données non
//! fiables**, jamais journalisés ni interprétés comme instruction ; **aucune donnée personnelle**
//! à l'audit ni aux journaux ; aucun courriel n'est envoyé (ni réponse, ni accusé, ni rebond) ; un
//! refus de droit (`42501`), une erreur de configuration ou d'audit **ne s'absorbe jamais**
//! (le message n'est pas perdu, la boucle journalise un code et rend l'erreur).

pub mod config;

mod abandon;
mod purge;
mod traitement;

use std::sync::Arc;

use sqlx::PgPool;

pub use purge::BilanPurge;
pub use purge::Purgeur;
pub use traitement::{Bilan, Composants, Traiteur};

use crate::base::acteur_ia::{FonctionTechnique, utilisateur_technique};
use crate::base::{ErreurBase, IdUtilisateur};
use crate::serveur::session::Horloge;
use config::ReglagesReception;

/// Échec d'un passage sur un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Echec {
    /// Panne passagère (base, stockage) : le message est rendu à la file, la tentative comptée.
    Transitoire(&'static str),
    /// Refus de droit, donnée incohérente, audit refusé, décision Cedar refusée : **jamais
    /// absorbé**. Le message est rendu à la file **sans** compter la tentative (une erreur de
    /// configuration ne doit pas faire perdre un courriel), et l'erreur remonte à la boucle.
    Fatale(&'static str),
}

impl Echec {
    /// Code stable (journal technique) : jamais une valeur du message.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Transitoire(c) | Self::Fatale(c) => c,
        }
    }
}

/// Classe une erreur de base : panne passagère (le message est rejoué) ou erreur qui ne s'absorbe
/// **jamais** (refus de droit, configuration, audit : le message est rendu sans compter de tentative).
#[must_use]
pub fn depuis_base(e: &ErreurBase) -> Echec {
    match e {
        ErreurBase::Sqlx(sqlx::Error::Database(d)) => match d.code().as_deref() {
            Some("42501") => Echec::Fatale("droit_refuse"),
            Some(c)
                if c.starts_with("08")
                    || c.starts_with("40")
                    || c.starts_with("53")
                    || c.starts_with("57") =>
            {
                Echec::Transitoire("base")
            }
            Some(_) => Echec::Fatale("contrainte"),
            None => Echec::Transitoire("base"),
        },
        ErreurBase::Sqlx(_) => Echec::Transitoire("base"),
        ErreurBase::Audit(_) => Echec::Fatale("audit"),
        ErreurBase::RoleTropPrivilegie(_) => Echec::Fatale("role"),
        _ => Echec::Fatale("donnee"),
    }
}

/// Ce que les deux boucles partagent.
#[derive(Clone)]
pub(crate) struct Commun {
    pub(crate) pool: PgPool,
    /// L'utilisateur technique `depot_courriel`, résolu **une fois** au démarrage par
    /// `identite_depot` : le seul identifiant sous lequel ce module écrit.
    pub(crate) depot: IdUtilisateur,
    pub(crate) horloge: Arc<dyn Horloge>,
    pub(crate) reglages: ReglagesReception,
}

/// L'utilisateur technique du dépôt par courriel (ADR 0037 point 4), lu avec le pool **applicatif**
/// (le rôle du courriel n'a aucun droit sur `utilisateur`).
///
/// # Errors
/// Erreur de base, ou utilisateur absent (instance non migrée) : la réception ne démarre pas.
pub(crate) async fn identite_depot(pool_application: &PgPool) -> Result<IdUtilisateur, ErreurBase> {
    utilisateur_technique(pool_application, FonctionTechnique::DepotCourriel)
        .await?
        .ok_or(ErreurBase::Donnee(
            "utilisateur technique du courriel absent",
        ))
}

/// Instant tronqué à la microseconde (précision de PostgreSQL).
pub(crate) fn micro(i: time::OffsetDateTime) -> time::OffsetDateTime {
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}

pub(crate) fn hex(octets: &[u8]) -> String {
    use std::fmt::Write as _;
    octets.iter().fold(String::new(), |mut s, o| {
        let _ = write!(s, "{o:02x}");
        s
    })
}
