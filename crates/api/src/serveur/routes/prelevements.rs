//! Prélèvement de 0,5 % et taxe sur les transferts d'argent : reconnaissance, proposition,
//! contrôle (L3-24 ; ADR 0034 point 10, décision B5 ; spec §26 point 2).
//!
//! Le module livre un **mécanisme**, pas une thèse comptable : prélèvement libératoire ou
//! imputable, personne qui supporte la taxe, compte du marchand et de l'opérateur, cumul des deux
//! sur un même paiement, règle d'arrondi restent des questions au fiscaliste. Le dossier choisit :
//! - [`regles`] : le **paramétrage de prélèvement** d'une règle de suggestion de relevé (codes
//!   génériques du socle de `crates/fiscal`, rôle de compte par code, exonération déclarée,
//!   compte des frais) et les **comptes désignés** des rôles `charge_prelevement` et
//!   `dette_collectee` (`crates/syscohada/data/roles-comptes.toml`) : aucun compte par défaut ;
//! - [`propositions`] : la **reconnaissance** d'une ligne de relevé importée par la première règle
//!   qui lui correspond, l'**aperçu** du contrôle, la **proposition de brouillon** (net reçu,
//!   prélèvement, frais) écrite **au brouillard seulement** par la fonction de saisie de L2
//!   (règle absolue 6), et la liste des propositions ;
//! - [`controle`] : le **contrôle** pur du calcul (taux, plafond par transaction, assiette,
//!   exonérations) à partir de la **version des paramètres fiscaux de la date de l'opération**
//!   (ADR 0030 : aucune valeur fiscale dans le code).
//!
//! Actions Cedar (`roles/tresorerie.cedar`, PR 6) : lecture `ConsulterTresorerie` (quatre rôles,
//! auditeur compris) ; paramétrage des règles `ParametrerReleves` et désignation des comptes
//! `ParametrerTresorerie` (administrateur, valideur) ; proposition `ProposerPrelevement`
//! (administrateur, valideur, collaborateur). Migrations `0575` et `0576`.
//!
//! # Défense en profondeur (ADR 0011)
//! Même si Cedar se trompait : chaque cas relit le dossier **visible** et, pour une mutation, le
//! rôle de l'appartenance active en base. Un import, une règle ou une ligne d'un autre dossier est
//! absent (404), comme un identifiant inexistant.

use authz::{Action, Role};
use integrite::Empreinte;
use time::OffsetDateTime;

use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifReleve};
use crate::serveur::pipeline::{DossierAutorise, Garde};

mod codes;
mod controle;
mod propositions;
mod regles;

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Paramétrages de prélèvement des règles (dernière version de chacun).
    ListerParametrages,
    /// Publier la version suivante du paramétrage d'une règle.
    PublierParametrage,
    /// Codes de prélèvement du socle fiscal, avec le détail de la version applicable.
    ListerCodes,
    /// Comptes désignés des rôles du prélèvement et de la taxe.
    LireComptes,
    /// Désigner le compte d'un rôle.
    DesignerCompte,
    /// Aperçu : lignes d'un import reconnues et montants attendus.
    Reconnaissance,
    /// Propositions de brouillon des opérations d'un import.
    Proposer,
    /// Propositions du dossier, avec leurs contrôles.
    ListerPropositions,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "prelevements",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, action: Action, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(action),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Prelevements(cas),
    }
}

/// Routes du module.
pub const ROUTES: &[Route] = &[
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/regles",
        Action::ConsulterTresorerie,
        Cas::ListerParametrages,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/regles/{regle}",
        Action::ParametrerReleves,
        Cas::PublierParametrage,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/codes",
        Action::ConsulterTresorerie,
        Cas::ListerCodes,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/comptes",
        Action::ConsulterTresorerie,
        Cas::LireComptes,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/comptes",
        Action::ParametrerTresorerie,
        Cas::DesignerCompte,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/imports/{import}/reconnaissance",
        Action::ConsulterTresorerie,
        Cas::Reconnaissance,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/imports/{import}/propositions",
        Action::ProposerPrelevement,
        Cas::Proposer,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/prelevements/propositions",
        Action::ConsulterTresorerie,
        Cas::ListerPropositions,
    ),
];

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_visible(tx, garde).await?;
    let saisie = [Role::Administrateur, Role::Valideur, Role::Collaborateur];
    let parametrage = [Role::Administrateur, Role::Valideur];
    match cas {
        Cas::ListerParametrages => regles::lister(tx, requete).await,
        Cas::ListerCodes => codes::lister(tx, requete).await,
        Cas::LireComptes => regles::lire_comptes(tx, requete).await,
        Cas::Reconnaissance => propositions::reconnaissance(tx, requete).await,
        Cas::ListerPropositions => propositions::lister(tx, requete).await,
        Cas::PublierParametrage => {
            exiger_role(tx, &parametrage).await?;
            regles::publier(tx, &dossier, requete).await
        }
        Cas::DesignerCompte => {
            exiger_role(tx, &parametrage).await?;
            regles::designer(tx, &dossier, requete).await
        }
        Cas::Proposer => {
            exiger_role(tx, &saisie).await?;
            propositions::proposer(tx, &dossier, requete).await
        }
    }
}

// --- Socle ------------------------------------------------------------------------------------

/// Le dossier du chemin, **visible** par l'utilisateur (relu en base) et décidé par le pipeline.
async fn dossier_visible(
    tx: &mut TransactionTenant,
    garde: &Garde,
) -> Result<DossierAutorise, ErreurApi> {
    let id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    let dossier = lire_dossier_visible(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    garde.dossier_du_chemin(dossier)
}

/// Appartenance **active** lue en base, d'un des rôles admis : sinon 404 (absente ou suspendue)
/// ou 403.
async fn exiger_role(tx: &mut TransactionTenant, admis: &[Role]) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if admis.iter().any(|r| r.nom() == appartenance.role) {
        Ok(())
    } else {
        Err(ErreurApi::Interdit)
    }
}

fn donnee() -> ErreurApi {
    ErreurApi::Interne(CategorieErreur::Donnee)
}

fn refus(motif: MotifReleve) -> ErreurApi {
    ErreurApi::Releve { motif, ligne: None }
}

/// Instant de l'horloge de la requête, à la microseconde (précision de PostgreSQL).
fn instant(requete: &Requete<'_>) -> OffsetDateTime {
    let i = requete.horloge.maintenant();
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}

fn empreinte_lue(octets: &[u8]) -> Result<Empreinte, ErreurApi> {
    let tableau: [u8; 32] = octets.try_into().map_err(|_| donnee())?;
    Ok(Empreinte::depuis_octets(tableau))
}

/// Entier décimal strict (chiffres seuls) dans `bornes`, sinon 400.
fn entier<T: TryFrom<u64>>(
    texte: &str,
    bornes: std::ops::RangeInclusive<u64>,
) -> Result<T, ErreurApi> {
    if texte.is_empty() || texte.len() > 10 || !texte.bytes().all(|o| o.is_ascii_digit()) {
        return Err(ErreurApi::RequeteInvalide);
    }
    texte
        .parse::<u64>()
        .ok()
        .filter(|n| bornes.contains(n))
        .and_then(|n| T::try_from(n).ok())
        .ok_or(ErreurApi::RequeteInvalide)
}
