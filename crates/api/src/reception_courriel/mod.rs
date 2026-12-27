//! Réception du dépôt par courriel : configuration, purge de la file et consignation des abandons
//! (L4, PR 14b-2b-1 ; ADR 0044 amendements du 2026-12-23, du 2026-12-24 et du 2026-12-25 ;
//! ADR 0022 ; menaces F10.1 à F10.5, F3.4, F3.5).
//!
//! Le webhook (PR 14b-2b-2) **consigne** le message brut dans `courriel_attente` et répond 202
//! sans chercher l'adresse ; le traitement du message (analyse, dépôt des pièces, verdicts) et la
//! purge, qui doit exister **avant** toute route, sont livrés par les PR précédentes.
//! - [`Traiteur`] : prend les messages un à un (bail, jeton de prise), cherche l'adresse par
//!   l'empreinte du jeton, décide par Cedar (`DepotCourriel`), contrôle rejeu et plafonds,
//!   analyse le message (`formats::courriel`), consigne le verdict de chaque partie et dépose
//!   chaque pièce admise **par le même chemin que tout dépôt**, au nom de l'utilisateur technique
//!   `depot_courriel`, **jamais** d'un autre identifiant ;
//! - [`Purgeur`] : supprime les messages dont `expire_le` est passé et consigne leur abandon
//!   (`courriel_recu`, issue `abandonne`, motif `expire`, ou le compteur `abandon` quand
//!   l'adresse est inconnue). **Aucun message ne peut y survivre au-delà de sa vie**, que le
//!   traitement tourne ou non, et même quand l'abandon ne peut pas être consigné : après
//!   `tentatives_max` essais la ligne et son corps sont supprimés et seul le compteur anonyme
//!   `abandon` reste. La file n'est active que si la purge l'est.
//! - [`webhook`] et [`signature`] (PR 14b-2b-2) : la **route** publique du relais, sa signature
//!   HMAC, les secrets en fichiers, la fenêtre d'horodatage, le 202 uniforme et le débit par
//!   source. Elle ne cherche pas l'adresse : elle consigne le message brut dans la file.
//!
//! Règles tenues partout : le message est une **donnée non fiable**, jamais journalisé ni
//! interprété comme instruction ; **aucune donnée personnelle** à l'audit ni aux journaux ; aucun
//! courriel n'est envoyé (ni réponse, ni accusé, ni rebond) ; un refus de droit (`42501`), une
//! erreur de configuration ou d'audit **ne s'absorbe jamais** (la boucle journalise un code et
//! rend l'erreur).

pub mod config;
pub mod signature;
pub mod webhook;

mod abandon;
mod purge;
mod traitement;

use std::sync::Arc;

use sqlx::PgPool;

pub use purge::{BilanPurge, Purgeur};
pub use traitement::{Bilan, Composants, Traiteur};

use crate::base::acteur_ia::{FonctionTechnique, utilisateur_technique};
use crate::base::{ErreurBase, IdUtilisateur};
use crate::serveur::session::Horloge;
use config::ReglagesReception;

/// Échec d'un passage sur un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Echec {
    /// Panne passagère (base) : le message reste en file, repris au bail suivant.
    Transitoire(&'static str),
    /// Refus de droit, donnée incohérente, audit refusé, contrainte : **jamais absorbé**, l'erreur
    /// remonte à la boucle qui journalise son code. La purge ne s'en sert pas pour garder un
    /// corps : voir `Purgeur` (suppression forcée après `tentatives_max` essais).
    Fatale(&'static str),
}

impl Echec {
    /// Erreur qui tient au **message**, et à lui seul : une donnée refusée par la base (classe 22
    /// de SQLSTATE) ou une valeur en double ou absente (`23505`, `23502`), code `contrainte`. Elle
    /// compte comme une tentative, pour qu'un message empoisonné finisse abandonné. **Toute autre**
    /// erreur (panne passagère, droit refusé, schéma décalé, garde de configuration `23514` de
    /// `0683`, audit, rôle, décision Cedar refusée, donnée du dossier) n'est pas comptée et
    /// n'abandonne jamais un message (voir `Traiteur::passer`).
    #[must_use]
    pub fn propre_au_message(self) -> bool {
        matches!(self, Self::Fatale("contrainte"))
    }

    /// Code stable (journal technique) : jamais une valeur du message.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Transitoire(c) | Self::Fatale(c) => c,
        }
    }
}

/// Classe une erreur de base, par SQLSTATE et jamais par le texte :
/// - **panne passagère** (connexion `08`, sérialisation et verrou mort `40`, ressources `53`,
///   intervention de l'opérateur `57`, entrée-sortie, TLS, délai ou fermeture du pool) : le
///   message est rejoué, **sans compter** de tentative ;
/// - **propre au message** (classe `22`, unicité `23505`, non-nul `23502`) : code `contrainte`,
///   comptée (voir [`Echec::propre_au_message`]) ;
/// - **tout le reste est une erreur d'instance**, jamais imputée au message ni comptée contre lui :
///   droit refusé (`42501`), table ou colonne absente, colonne illisible ou décalée
///   (`ColumnDecode`, `ColumnNotFound`), gardes de configuration de `0683` (`23514`), clé étrangère
///   (`23503`), audit, rôle. Le message reste en file, repris après une pause.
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
            Some(c) if c.starts_with("22") || c == "23505" || c == "23502" => {
                Echec::Fatale("contrainte")
            }
            Some(_) => Echec::Fatale("base_inattendue"),
            None => Echec::Transitoire("base"),
        },
        ErreurBase::Sqlx(
            sqlx::Error::Io(_)
            | sqlx::Error::Tls(_)
            | sqlx::Error::Protocol(_)
            | sqlx::Error::PoolTimedOut
            | sqlx::Error::PoolClosed
            | sqlx::Error::WorkerCrashed
            | sqlx::Error::BeginFailed,
        ) => Echec::Transitoire("base"),
        // Colonne illisible ou absente, type inconnu, configuration : schéma ou instance décalés.
        ErreurBase::Sqlx(_) => Echec::Fatale("base_inattendue"),
        ErreurBase::Audit(_) => Echec::Fatale("audit"),
        ErreurBase::RoleTropPrivilegie(_) => Echec::Fatale("role"),
        _ => Echec::Fatale("donnee"),
    }
}

/// Ce que les boucles de la réception partagent (la purge ici, le traitement ensuite).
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
