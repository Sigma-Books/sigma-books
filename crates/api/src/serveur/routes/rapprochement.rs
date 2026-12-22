//! Rapprochement bancaire (L3-23, PR 13a et 13b de `docs/lots/L3.md` ; ADR 0034 point 9,
//! amendements et précisions du 2026-11-28 ; spec §9.4, §9.5, §20) : pointage manuel, pointage
//! partiel, rupture, pointage des propositions validées, suggestions (PR 13a) ; état à une date,
//! figement en pièce interne `etat-rapprochement-v1`, lecture des états figés (PR 13b, [`etat`]).
//!
//! # Principe : ajout seul, règles de `compta-core`
//! Aucune écriture validée ni ligne de relevé n'est modifiée (règle absolue 5) : un pointage
//! s'inscrit dans les tables en ajout seul de `0580`–`0582` ; la correction est une **rupture**
//! ajoutée. Les règles sont celles du crate pur `compta_core::rapprochement` : la persistance
//! rebâtit un [`RegistrePointage`] (lignes citées, pointages qui les citent, rompus compris,
//! **rejoués par rang**), puis le pointage ou la rupture y sont rejoués au rang suivant du
//! compteur.
//!
//! # Pointage (ADR 0034 point 9 ; amendement du 2026-11-28 : pointage partiel)
//! Lignes de relevé **du compte de trésorerie du chemin** et lignes d'écriture **validées** sur
//! son compte (422 `pointage_ligne_inconnue`, `pointage_autre_compte`), N-N. Chaque ligne entre
//! pour le **montant** donné (positif ; le signe est celui de la ligne) ou, sans montant, pour
//! tout son **résiduel** ; la somme des liens des deux côtés est égale, sans tolérance (422
//! `pointage_desequilibre`) ; un lien ne dépasse jamais le résiduel (409
//! `pointage_residuel_depasse`, `pointage_ligne_deja_pointee`). Comme Tryton (une origine de
//! relevé affectée en plusieurs lignes, `account_statement/statement.py:1210-1226`) et Odoo
//! (`amount_residual`, `account_bank_statement_line.py:286-313`). Une ligne de relevé dont la
//! devise lue diffère de celle du compte n'est pas pointée (422 `pointage_devise_differente` :
//! écarts de change en L6, comme les propositions de la PR 12b). Un compte de trésorerie
//! **archivé** reste pointable : pointer ne comptabilise rien (la comptabilisation d'un brouillon
//! relève de la validation de L2, qui ne lit pas l'état d'archivage du compte ; ADR 0034,
//! amendement du 2026-12-08).
//!
//! # Rupture (B3)
//! Ajoutée, jamais une suppression, avec un motif (400 octets au plus) ; ses lignes retrouvent
//! leur part. **Jamais de refus** pour un pointage pris dans un état figé (aucun moteur ne
//! verrouille un rapprochement) : avertissement `pointage_fige` quand un état figé du compte
//! couvre le pointage (son registre le contenait et toutes ses lignes sont datées au plus tard la
//! date de l'état : table `etat_rapprochement`, PR 13b) ; avertissement
//! `pointage_exercice_clos` si une ligne d'écriture du pointage est datée dans un exercice clos
//! (l'état de clôture, L6, en dépend).
//!
//! # Propositions validées (route explicite ; aucune modification de `validation.rs`)
//! Une ligne de relevé dont la **dernière** proposition (PR 12b) est devenue une écriture validée
//! est pointée avec la ligne de cette écriture sur le compte de trésorerie, pour leurs résiduels
//! s'ils sont égaux (origine `proposition_validee`) ; sinon elle est ignorée avec son code.
//!
//! # Suggestions (spec §9.4) : [`suggestions`].
//!
//! # Verrous (ADR 0032 point 8)
//! Pointage : compte de trésorerie `FOR SHARE` (rang 3), puis compteur de pointage du compte
//! `FOR UPDATE` (rang 8). Rupture : calendrier `FOR SHARE` (rang 1 : statut des exercices),
//! puis compteur (rang 8). Résiduels relus **après** les verrous : deux pointages concurrents
//! d'une même ligne se suivent et ne dépassent jamais son montant ; le déclencheur de `0583`
//! est la seconde barrière. La date d'une opération est le jour du dossier dans son fuseau, lu
//! après les verrous.
//!
//! # Défense en profondeur (ADR 0011)
//! Chaque cas relit le dossier **visible** et le rôle de l'appartenance active en base, en plus de
//! Cedar (`PointerReleve`, `RomprePointage` : administrateur, valideur, collaborateur ;
//! `FigerRapprochement` : administrateur et valideur ; lecture `ConsulterTresorerie` : les quatre
//! rôles). Un compte de trésorerie ou un pointage d'un autre
//! dossier est absent (404) ; une ligne d'un autre dossier est inconnue (422).
//!
//! # Audit (ADR 0034 point 11)
//! Une entrée chaînée par mutation, **sans valeur** : identifiants (pointage, compte de
//! trésorerie), rang, origine, nombres de liens, drapeau « partiel », codes d'avertissement ;
//! jamais un montant, un libellé ni le motif.

mod etat;
mod suggestions;

use std::collections::{BTreeMap, BTreeSet};

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use compta_core::rapprochement::{
    ErreurRapprochement, IdLigneEcriture, IdLigneReleve, LigneComptable, LigneReleve, Operation,
    RegistrePointage,
};
use compta_core::{DeviseTenue, MotifRupture, NumeroCompte};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use super::brouillard::validation::ligne_depuis_stockee;
use super::lettrage::{ROLES_LECTURE, dossier_visible, exiger_role};
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{LigneStockee, decimal_canonique};
use crate::base::lettrage::{self as lettrage, LigneLue, RefLigne};
use crate::base::rapprochement::{
    self as base, LigneEcritureLue, LigneReleveLue, NouveauPointage, NouvelleRupture, PointageLu,
};
use crate::base::releves::import::{
    PROVISOIRES_MAX, fenetre_mouvement_provisoire, mouvements_provisoires_candidats,
    verrouiller_compte_tresorerie,
};
use crate::base::tresorerie::{self, CompteTresorerieLu};
use crate::base::validation::verrouiller_calendrier;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::erreur::{
    CategorieErreur, CorpsUniforme, ErreurApi, MotifConflit, MotifValidation,
};
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Pointer des lignes de relevé avec des lignes d'écriture du compte (N-N, partiel admis).
    Pointer,
    /// Pointer les lignes de relevé dont la dernière proposition est une écriture validée.
    PointerPropositions,
    /// Rompre un pointage (ligne de rupture).
    Rompre,
    /// Pointages du compte de trésorerie, rompus compris, par rang.
    ListerPointages,
    /// Lignes de relevé non entièrement pointées et leurs suggestions (spec §9.4).
    Suggestions,
    /// Lignes d'écriture du compte non entièrement pointées.
    LignesEcriture,
    /// État de rapprochement calculé à une date (PR 13b).
    Etat,
    /// Figer l'état à une date : pièce interne `etat-rapprochement-v1`, ajout seul (PR 13b).
    Figer,
    /// États figés du compte de trésorerie, paginés (PR 13b).
    ListerEtats,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "rapprochement",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, action: Action, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(action),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Rapprochement(cas),
    }
}

/// Routes du module (actions Cedar de la PR 6, `roles/tresorerie.cedar`).
pub const ROUTES: &[Route] = &[
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/pointages",
        Action::PointerReleve,
        Cas::Pointer,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/pointages/propositions",
        Action::PointerReleve,
        Cas::PointerPropositions,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/pointages/{pointage}/rupture",
        Action::RomprePointage,
        Cas::Rompre,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/pointages",
        Action::ConsulterTresorerie,
        Cas::ListerPointages,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/suggestions",
        Action::ConsulterTresorerie,
        Cas::Suggestions,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/lignes-comptables",
        Action::ConsulterTresorerie,
        Cas::LignesEcriture,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/etat",
        Action::ConsulterTresorerie,
        Cas::Etat,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/etats",
        Action::FigerRapprochement,
        Cas::Figer,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}/etats",
        Action::ConsulterTresorerie,
        Cas::ListerEtats,
    ),
];

/// Réglages d'instance du rapprochement (L3-23) : bornes des requêtes (F2.16) et critères des
/// suggestions. Les critères viennent de la spec §9.4 (« date ± 30 jours », « montant ± 1 % »),
/// produit commun à tous les pays : ce sont des valeurs par défaut que l'instance peut ajuster
/// (`SIGMA_RAPPROCHEMENT_*`, [`configurer`]) ; aucune n'est un paramètre fiscal ni un numéro de
/// compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReglagesRapprochement {
    /// Lignes au plus de chaque côté d'un pointage (200).
    pub lignes_max: usize,
    /// Pointages par page de lecture, par défaut (100) et au plus (500).
    pub pointages_par_defaut: usize,
    /// Pointages par page de lecture, au plus.
    pub pointages_max: usize,
    /// Lignes de relevé par page de suggestions, par défaut (50) et au plus (200).
    pub suggestions_par_defaut: usize,
    /// Lignes de relevé par page de suggestions, au plus.
    pub suggestions_max: usize,
    /// Candidats rendus au plus par ligne de relevé (5).
    pub candidats_par_ligne: usize,
    /// Lignes d'écriture ouvertes lues au plus comme candidats (20 000 ; au-delà :
    /// `candidats_tronques`).
    pub candidats_max: usize,
    /// Fenêtre de dates des candidats autour des lignes de relevé de la page, en jours (366) :
    /// pré-filtre de la lecture (au-delà, une ligne d'écriture n'est pas proposée).
    pub fenetre_candidats_jours: i64,
    /// Écart de dates au plus d'un candidat « probable » (spec §9.4 : 30 jours).
    pub jours_probable: i64,
    /// Écart de montant au plus d'un candidat « possible », en pour cent du résiduel de la ligne
    /// de relevé (spec §9.4 : 1).
    pub ecart_possible_pourcent: Decimal,
    /// Lignes d'écriture par page, par défaut (1 000) et au plus (5 000).
    pub ecritures_par_defaut: usize,
    /// Lignes d'écriture par page, au plus.
    pub ecritures_max: usize,
    /// Lignes lues au plus de chaque côté pour un état à une date (50 000 ; au-delà : 409
    /// `etat_rapprochement_trop_volumineux`).
    pub etat_lignes_max: usize,
    /// États figés par page de lecture, par défaut (50).
    pub etats_par_defaut: usize,
    /// États figés par page de lecture, au plus (200).
    pub etats_max: usize,
}

impl Default for ReglagesRapprochement {
    fn default() -> Self {
        Self {
            lignes_max: 200,
            pointages_par_defaut: 100,
            pointages_max: 500,
            suggestions_par_defaut: 50,
            suggestions_max: 200,
            candidats_par_ligne: 5,
            candidats_max: 20_000,
            fenetre_candidats_jours: 366,
            jours_probable: 30,
            ecart_possible_pourcent: Decimal::ONE,
            ecritures_par_defaut: 1_000,
            ecritures_max: 5_000,
            etat_lignes_max: 50_000,
            etats_par_defaut: 50,
            etats_max: 200,
        }
    }
}

/// Lit les réglages facultatifs du rapprochement : `SIGMA_RAPPROCHEMENT_JOURS_PROBABLE` (0 à
/// 366), `SIGMA_RAPPROCHEMENT_ECART_POSSIBLE_POURCENT` (décimal de 0 à 10),
/// `SIGMA_RAPPROCHEMENT_FENETRE_CANDIDATS_JOURS` (1 à 3 660), `SIGMA_RAPPROCHEMENT_CANDIDATS_MAX`
/// (1 à 100 000), `SIGMA_RAPPROCHEMENT_LIGNES_MAX` (1 à 1 000),
/// `SIGMA_RAPPROCHEMENT_ETAT_LIGNES_MAX` (1 à 500 000).
///
/// # Errors
/// [`ErreurConfiguration::Invalide`] si une valeur est hors bornes ou illisible.
pub fn configurer(
    env: &Environnement<'_>,
    r: &mut ReglagesRapprochement,
) -> Result<(), ErreurConfiguration> {
    const ECART: &str = "SIGMA_RAPPROCHEMENT_ECART_POSSIBLE_POURCENT";
    fn entier(
        env: &Environnement<'_>,
        nom: &'static str,
        bornes: std::ops::RangeInclusive<i64>,
    ) -> Result<Option<i64>, ErreurConfiguration> {
        env.facultative(nom)
            .map(|v| {
                v.trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|n| bornes.contains(n))
                    .ok_or(ErreurConfiguration::Invalide(nom))
            })
            .transpose()
    }
    let taille = |n: i64, nom| usize::try_from(n).map_err(|_| ErreurConfiguration::Invalide(nom));
    if let Some(n) = entier(env, "SIGMA_RAPPROCHEMENT_JOURS_PROBABLE", 0..=366)? {
        r.jours_probable = n;
    }
    if let Some(n) = entier(env, "SIGMA_RAPPROCHEMENT_FENETRE_CANDIDATS_JOURS", 1..=3660)? {
        r.fenetre_candidats_jours = n;
    }
    if let Some(n) = entier(env, "SIGMA_RAPPROCHEMENT_CANDIDATS_MAX", 1..=100_000)? {
        r.candidats_max = taille(n, "SIGMA_RAPPROCHEMENT_CANDIDATS_MAX")?;
    }
    if let Some(n) = entier(env, "SIGMA_RAPPROCHEMENT_LIGNES_MAX", 1..=1000)? {
        r.lignes_max = taille(n, "SIGMA_RAPPROCHEMENT_LIGNES_MAX")?;
    }
    if let Some(n) = entier(env, "SIGMA_RAPPROCHEMENT_ETAT_LIGNES_MAX", 1..=500_000)? {
        r.etat_lignes_max = taille(n, "SIGMA_RAPPROCHEMENT_ETAT_LIGNES_MAX")?;
    }
    if let Some(v) = env.facultative(ECART) {
        let v = v.trim();
        let d: Decimal = if v.chars().all(|c| c.is_ascii_digit() || c == '.') {
            v.parse()
                .map_err(|_| ErreurConfiguration::Invalide(ECART))?
        } else {
            return Err(ErreurConfiguration::Invalide(ECART));
        };
        if d > Decimal::TEN {
            return Err(ErreurConfiguration::Invalide(ECART));
        }
        r.ecart_possible_pourcent = d;
    }
    Ok(())
}

/// Rôles admis à pointer et à rompre (comme « Saisir, corriger dans le brouillard », plan C6).
const ROLES_POINTAGE: &[Role] = &[Role::Administrateur, Role::Valideur, Role::Collaborateur];

/// Rôles admis à figer un état (valideur, et l'administrateur : spec §20, plan C6).
const ROLES_FIGEMENT: &[Role] = &[Role::Administrateur, Role::Valideur];

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_visible(tx, garde).await?;
    match cas {
        Cas::Pointer => {
            exiger_role(tx, ROLES_POINTAGE).await?;
            pointer(tx, &dossier, requete).await
        }
        Cas::PointerPropositions => {
            exiger_role(tx, ROLES_POINTAGE).await?;
            pointer_propositions(tx, &dossier, requete).await
        }
        Cas::Rompre => {
            exiger_role(tx, ROLES_POINTAGE).await?;
            rompre(tx, &dossier, requete).await
        }
        Cas::ListerPointages => {
            exiger_role(tx, ROLES_LECTURE).await?;
            lister_pointages(tx, requete).await
        }
        Cas::Suggestions => {
            exiger_role(tx, ROLES_LECTURE).await?;
            suggerer(tx, requete).await
        }
        Cas::LignesEcriture => {
            exiger_role(tx, ROLES_LECTURE).await?;
            lignes_ecriture(tx, requete).await
        }
        Cas::Etat => {
            exiger_role(tx, ROLES_LECTURE).await?;
            etat::etat_a_date(tx, &dossier, requete).await
        }
        Cas::Figer => {
            exiger_role(tx, ROLES_FIGEMENT).await?;
            etat::figer(tx, &dossier, requete).await
        }
        Cas::ListerEtats => {
            exiger_role(tx, ROLES_LECTURE).await?;
            etat::lister(tx, requete).await
        }
    }
}

// --- Socle --------------------------------------------------------------------------------------

fn donnee() -> ErreurApi {
    ErreurApi::Interne(CategorieErreur::Donnee)
}

fn validation(motif: MotifValidation) -> ErreurApi {
    ErreurApi::Validation { motif, ligne: None }
}

fn conflit(motif: MotifConflit) -> ErreurApi {
    ErreurApi::Conflit {
        motif,
        nombre: None,
    }
}

fn corps<T: serde::de::DeserializeOwned>(octets: &[u8]) -> Result<T, ErreurApi> {
    Json::<T>::from_bytes(octets)
        .map(|Json(t)| t)
        .map_err(|_| ErreurApi::RequeteInvalide)
}

fn sans_parametres(requete: &Requete<'_>) -> Result<(), ErreurApi> {
    match requete.parametres {
        None | Some("") => Ok(()),
        Some(_) => Err(ErreurApi::RequeteInvalide),
    }
}

/// Décimal stocké (texte exact) ; illisible : incohérence de la base.
fn decimal(texte: &str) -> Result<Decimal, ErreurApi> {
    texte.parse().map_err(|_| donnee())
}

/// Texte décimal exact, sans zéro final.
fn texte(d: Decimal) -> String {
    decimal_canonique(&d.to_string())
}

/// Refus de `compta-core`, en réponse : 422 pour une sélection invalide en soi, 409 pour l'état
/// des lignes ou du pointage ; tout autre motif ne peut venir que d'une donnée stockée
/// incohérente (500, catégorie `donnee`).
fn refus(e: &ErreurRapprochement) -> ErreurApi {
    use ErreurRapprochement as E;
    match e {
        E::LigneReleveInconnue(_) | E::LigneComptableInconnue(_) => {
            validation(MotifValidation::PointageLigneInconnue)
        }
        E::AutreCompte(_) => validation(MotifValidation::PointageAutreCompte),
        E::LigneReleveEnDouble(_) | E::LigneComptableEnDouble(_) => {
            validation(MotifValidation::PointageLigneEnDouble)
        }
        E::SansLigneReleve | E::SansLigneComptable => {
            validation(MotifValidation::PointageSelectionVide)
        }
        E::ReleveMontantInvalide(_) | E::ComptableMontantInvalide(_) => {
            validation(MotifValidation::PointageMontantInvalide)
        }
        E::Desequilibre { .. } => validation(MotifValidation::PointageDesequilibre),
        E::ReleveDejaPointee(_) | E::ComptableDejaPointee(_) => {
            conflit(MotifConflit::PointageLigneDejaPointee)
        }
        E::ReleveResiduelDepasse(_) | E::ComptableResiduelDepasse(_) => {
            conflit(MotifConflit::PointageResiduelDepasse)
        }
        E::DejaRompu(_) => conflit(MotifConflit::PointageDejaRompu),
        _ => donnee(),
    }
}

/// Jour du dossier dans son fuseau, relu sur l'horloge **après** les verrous.
fn jour_du_dossier(dossier: &DossierAutorise, requete: &Requete<'_>) -> Result<Date, ErreurApi> {
    Ok(dossier
        .contexte()
        .date_du_jour(requete.horloge.maintenant())?)
}

/// Compte de trésorerie du chemin (`{compte_tresorerie}`), absent : 404.
async fn compte_du_chemin(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<CompteTresorerieLu, ErreurApi> {
    let id = id_chemin(requete.chemin, "compte_tresorerie")?;
    tresorerie::lire(tx, id, false)
        .await?
        .ok_or(ErreurApi::Introuvable)
}

fn rang_u64(rang: i64) -> Result<u64, ErreurApi> {
    u64::try_from(rang).map_err(|_| donnee())
}

// --- Registre d'un compte, rebâti de la persistance -------------------------------------------

/// Registre d'un compte de trésorerie rebâti de la base : les lignes demandées, les pointages
/// (rompus compris) qui les citent et toutes les lignes de ces pointages. Les résiduels des
/// lignes demandées y sont exacts : tout lien qui les cite est chargé (un pointage absent ne
/// peut qu'augmenter le résiduel d'une ligne qu'il cite, jamais faire refuser le rejeu).
struct Charge {
    registre: RegistrePointage,
    releve: BTreeMap<Uuid, (IdLigneReleve, LigneReleveLue)>,
    ecritures: BTreeMap<RefLigne, (IdLigneEcriture, LigneLue)>,
    pointages: Vec<PointageLu>,
}

impl Charge {
    fn id_releve(&self, ligne: Uuid) -> Result<IdLigneReleve, ErreurApi> {
        self.releve
            .get(&ligne)
            .map(|(id, _)| *id)
            .ok_or_else(donnee)
    }

    fn id_ecriture(&self, r: RefLigne) -> Result<IdLigneEcriture, ErreurApi> {
        self.ecritures.get(&r).map(|(id, _)| *id).ok_or_else(donnee)
    }

    fn residuel_releve(&self, ligne: Uuid) -> Result<Decimal, ErreurApi> {
        self.registre
            .residuel_releve(self.id_releve(ligne)?)
            .ok_or_else(donnee)
    }

    fn residuel_ecriture(&self, r: RefLigne) -> Result<Decimal, ErreurApi> {
        self.registre
            .residuel_comptable(self.id_ecriture(r)?)
            .ok_or_else(donnee)
    }

    /// Plus haut rang d'opération relu.
    fn dernier_rang(&self) -> i64 {
        self.pointages
            .iter()
            .flat_map(|p| std::iter::once(p.rang).chain(p.rupture.as_ref().map(|r| r.rang)))
            .max()
            .unwrap_or(0)
    }
}

fn id_ecriture_de(l: &LigneLue) -> Result<IdLigneEcriture, ErreurApi> {
    let rang = rang_u64(l.rang)?;
    let position = u16::try_from(l.position).map_err(|_| donnee())?;
    IdLigneEcriture::nouveau(rang, position).map_err(|_| donnee())
}

fn sens_stocke(texte: &str) -> Result<&'static str, ErreurApi> {
    match texte {
        "debit" => Ok("debit"),
        "credit" => Ok("credit"),
        _ => Err(donnee()),
    }
}

/// Rebâtit le registre du compte `compte` : lignes `releve` et `ecritures` (déjà relues),
/// pointages qui les citent et leurs autres lignes, opérations rejouées par rang.
async fn charger(
    tx: &mut TransactionTenant,
    tenue: DeviseTenue,
    compte: &CompteTresorerieLu,
    releve: Vec<LigneReleveLue>,
    ecritures: Vec<LigneLue>,
) -> Result<Charge, ErreurApi> {
    let ids_r: Vec<Uuid> = releve.iter().map(|l| l.id).collect();
    let refs_e: Vec<RefLigne> = ecritures.iter().map(LigneLue::reference).collect();
    let ids_p = base::pointages_citant(tx, &ids_r, &refs_e).await?;
    let pointages = base::pointages(tx, &ids_p).await?;
    if pointages
        .iter()
        .any(|p| p.compte_tresorerie_id != compte.id)
    {
        return Err(donnee());
    }
    let mut lignes_r: BTreeMap<Uuid, LigneReleveLue> =
        releve.into_iter().map(|l| (l.id, l)).collect();
    let mut lignes_e: BTreeMap<RefLigne, LigneLue> =
        ecritures.into_iter().map(|l| (l.reference(), l)).collect();
    let manquantes_r: Vec<Uuid> = pointages
        .iter()
        .flat_map(|p| p.releve.iter().map(|(l, _)| *l))
        .filter(|l| !lignes_r.contains_key(l))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !manquantes_r.is_empty() {
        let lues = base::lignes_releve(tx, &manquantes_r).await?;
        if lues.len() != manquantes_r.len() {
            return Err(donnee());
        }
        lignes_r.extend(lues.into_iter().map(|l| (l.id, l)));
    }
    let manquantes_e: Vec<RefLigne> = pointages
        .iter()
        .flat_map(|p| p.ecritures.iter().map(|(r, _)| *r))
        .filter(|r| !lignes_e.contains_key(r))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !manquantes_e.is_empty() {
        let lues = lettrage::lignes(tx, &manquantes_e).await?;
        if lues.len() != manquantes_e.len() {
            return Err(donnee());
        }
        lignes_e.extend(lues.into_iter().map(|l| (l.reference(), l)));
    }
    rebatir(tenue, compte, lignes_r, lignes_e, pointages)
}

/// Reconstruit le registre (calcul pur, sans base).
fn rebatir(
    tenue: DeviseTenue,
    compte: &CompteTresorerieLu,
    lignes_r: BTreeMap<Uuid, LigneReleveLue>,
    lignes_e: BTreeMap<RefLigne, LigneLue>,
    pointages: Vec<PointageLu>,
) -> Result<Charge, ErreurApi> {
    let numero = NumeroCompte::parse(&compte.compte).map_err(|_| donnee())?;
    let mut registre = RegistrePointage::ouvrir(numero);
    let mut releve = BTreeMap::new();
    for (n, (uuid, l)) in (1_u64..).zip(lignes_r) {
        if l.compte_tresorerie_id != compte.id {
            return Err(donnee());
        }
        let id = IdLigneReleve::nouveau(n);
        registre
            .ajouter_releve(LigneReleve::nouvelle(id, l.date, decimal(&l.montant)?))
            .map_err(|_| donnee())?;
        releve.insert(uuid, (id, l));
    }
    let mut ecritures = BTreeMap::new();
    for (r, l) in lignes_e {
        let id = id_ecriture_de(&l)?;
        let stockee = LigneStockee {
            compte: l.compte.clone(),
            sens: sens_stocke(&l.sens)?,
            montant: l.montant.clone(),
            devise: l.devise.clone(),
            tiers: l.tiers,
            etiquette: None,
            date_echeance: None,
        };
        let ligne = ligne_depuis_stockee(&stockee, None, &tenue)?;
        registre
            .ajouter_comptable(LigneComptable::nouvelle(id, &ligne, l.date))
            .map_err(|e| refus(&e))?;
        ecritures.insert(r, (id, l));
    }
    let id_r = |u: &Uuid| releve.get(u).map(|(id, _)| *id).ok_or_else(donnee);
    let id_e = |r: &RefLigne| ecritures.get(r).map(|(id, _)| *id).ok_or_else(donnee);
    let mut operations = Vec::new();
    for p in &pointages {
        let liens_r = p
            .releve
            .iter()
            .map(|(u, m)| Ok((id_r(u)?, decimal(m)?)))
            .collect::<Result<Vec<_>, ErreurApi>>()?;
        let liens_e = p
            .ecritures
            .iter()
            .map(|(r, m)| Ok((id_e(r)?, decimal(m)?)))
            .collect::<Result<Vec<_>, ErreurApi>>()?;
        operations.push((
            rang_u64(p.rang)?,
            Operation::Pointage {
                date: p.date,
                releve: liens_r,
                comptables: liens_e,
            },
        ));
        if let Some(r) = &p.rupture {
            operations.push((
                rang_u64(r.rang)?,
                Operation::Rupture {
                    pointage: rang_u64(p.rang)?,
                    date: r.date,
                },
            ));
        }
    }
    // Une donnée stockée qui viole les règles du pointage est une incohérence (500).
    registre.rejouer(operations).map_err(|_| donnee())?;
    Ok(Charge {
        registre,
        releve,
        ecritures,
        pointages,
    })
}

/// Le compteur relu sous verrou couvre les opérations relues ; sinon la base est incohérente.
fn controler_compteur(dernier_rang: i64, charge: &Charge) -> Result<(), ErreurApi> {
    if charge.dernier_rang() > dernier_rang {
        return Err(donnee());
    }
    Ok(())
}

// --- Vues ---------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueAlerte {
    champ: String,
    code: String,
}

/// Alertes stockées (`champ:code,…`) : un texte du fichier n'est jamais rendu sans elles.
fn alertes(texte: &str) -> Vec<VueAlerte> {
    texte
        .split(',')
        .filter_map(|a| a.split_once(':'))
        .map(|(champ, code)| VueAlerte {
            champ: champ.to_owned(),
            code: code.to_owned(),
        })
        .collect()
}

#[derive(Debug, Serialize)]
struct VueLienReleve {
    ligne: String,
    /// Montant du lien, signé comme la ligne.
    montant: String,
    /// Résiduel de la ligne après l'opération (calculé, jamais stocké).
    #[serde(skip_serializing_if = "Option::is_none")]
    residuel: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueLienEcriture {
    ecriture: String,
    position: i16,
    montant: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    residuel: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueRupture {
    id: String,
    rang: i64,
    date: String,
    auteur: String,
    motif: String,
}

#[derive(Debug, Serialize)]
struct VuePointage {
    id: String,
    compte_tresorerie: String,
    rang: i64,
    date: String,
    origine: String,
    auteur: String,
    /// Somme des liens (égale des deux côtés).
    montant: String,
    releve: Vec<VueLienReleve>,
    ecritures: Vec<VueLienEcriture>,
    rupture: Option<VueRupture>,
}

fn vue_pointage(p: &PointageLu) -> Result<VuePointage, ErreurApi> {
    let mut montant = Decimal::ZERO;
    for (_, m) in &p.releve {
        montant = montant.checked_add(decimal(m)?).ok_or_else(donnee)?;
    }
    Ok(VuePointage {
        id: p.id.to_string(),
        compte_tresorerie: p.compte_tresorerie_id.to_string(),
        rang: p.rang,
        date: interne::date(p.date),
        origine: p.origine.clone(),
        auteur: p.auteur.to_string(),
        montant: texte(montant),
        releve: p
            .releve
            .iter()
            .map(|(l, m)| VueLienReleve {
                ligne: l.to_string(),
                montant: m.clone(),
                residuel: None,
            })
            .collect(),
        ecritures: p
            .ecritures
            .iter()
            .map(|((e, position), m)| VueLienEcriture {
                ecriture: e.to_string(),
                position: *position,
                montant: m.clone(),
                residuel: None,
            })
            .collect(),
        rupture: p.rupture.as_ref().map(|r| VueRupture {
            id: r.id.to_string(),
            rang: r.rang,
            date: interne::date(r.date),
            auteur: r.auteur.to_string(),
            motif: r.motif.clone(),
        }),
    })
}

// --- Pointer ------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsLienReleve {
    ligne: Uuid,
    /// Montant du lien, positif (le signe est celui de la ligne) ; absent : tout le résiduel.
    montant: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsLienEcriture {
    ecriture: Uuid,
    position: u16,
    montant: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPointage {
    releve: Vec<CorpsLienReleve>,
    ecritures: Vec<CorpsLienEcriture>,
}

/// Montant d'un lien donné par le corps : décimal positif, non nul, en écriture décimale simple
/// (chiffres et un point ; ni signe, ni exposant).
fn montant_du_corps(texte: Option<&str>) -> Result<Option<Decimal>, ErreurApi> {
    let Some(t) = texte else {
        return Ok(None);
    };
    let t = t.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err(validation(MotifValidation::PointageMontantInvalide));
    }
    let m: Decimal = t
        .parse()
        .map_err(|_| validation(MotifValidation::PointageMontantInvalide))?;
    if m <= Decimal::ZERO || m >= Decimal::from(10_u64.pow(19)) * Decimal::TEN {
        return Err(validation(MotifValidation::PointageMontantInvalide));
    }
    Ok(Some(m))
}

/// Montant signé d'un lien : celui du corps, au signe de la ligne, ou tout le résiduel.
fn montant_signe(
    donne: Option<Decimal>,
    montant_ligne: Decimal,
    residuel: Decimal,
) -> Result<Decimal, ErreurApi> {
    if montant_ligne.is_zero() {
        return Err(validation(MotifValidation::PointageMontantInvalide));
    }
    match donne {
        Some(m) if montant_ligne.is_sign_negative() => Ok(-m),
        Some(m) => Ok(m),
        None if residuel.is_zero() => Err(conflit(MotifConflit::PointageLigneDejaPointee)),
        None => Ok(residuel),
    }
}

/// Contrôle du corps avant toute lecture : bornes, côtés non vides, lignes distinctes.
fn controler_corps(c: &CorpsPointage, lignes_max: usize) -> Result<(), ErreurApi> {
    if c.releve.len() > lignes_max || c.ecritures.len() > lignes_max {
        return Err(validation(MotifValidation::PointageTropDeLignes));
    }
    if c.releve.is_empty() || c.ecritures.is_empty() {
        return Err(validation(MotifValidation::PointageSelectionVide));
    }
    let distinctes_r: BTreeSet<Uuid> = c.releve.iter().map(|l| l.ligne).collect();
    let distinctes_e: BTreeSet<(Uuid, u16)> = c
        .ecritures
        .iter()
        .map(|l| (l.ecriture, l.position))
        .collect();
    if distinctes_r.len() != c.releve.len() || distinctes_e.len() != c.ecritures.len() {
        return Err(validation(MotifValidation::PointageLigneEnDouble));
    }
    if c.ecritures
        .iter()
        .any(|l| l.position == 0 || i16::try_from(l.position).is_err())
    {
        return Err(ErreurApi::RequeteInvalide);
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct VuePointageCree {
    #[serde(flatten)]
    pointage: VuePointage,
    /// Une ligne au moins n'entre que pour une partie de son montant.
    partiel: bool,
    /// Avertissements, jamais des refus.
    avertissements: Vec<&'static str>,
}

/// Pointage à inscrire, décidé sur le registre : liens persistés et trace.
struct Inscription {
    id: Uuid,
    rang: i64,
    releve: Vec<(Uuid, String)>,
    ecritures: Vec<(RefLigne, String)>,
    partiel: bool,
}

/// Rejoue un pointage au rang `rang` dans le registre (contrôles de `compta-core`), et rend ce
/// qu'il faut inscrire.
fn decider(
    charge: &mut Charge,
    rang: i64,
    date: Date,
    releve: &[(Uuid, Decimal)],
    ecritures: &[(RefLigne, Decimal)],
) -> Result<Inscription, ErreurApi> {
    let liens_r = releve
        .iter()
        .map(|(u, m)| Ok((charge.id_releve(*u)?, *m)))
        .collect::<Result<Vec<_>, ErreurApi>>()?;
    let liens_e = ecritures
        .iter()
        .map(|(r, m)| Ok((charge.id_ecriture(*r)?, *m)))
        .collect::<Result<Vec<_>, ErreurApi>>()?;
    let rang_u = rang_u64(rang)?;
    charge
        .registre
        .rejouer([(
            rang_u,
            Operation::Pointage {
                date,
                releve: liens_r,
                comptables: liens_e,
            },
        )])
        .map_err(|e| refus(&e))?;
    let p = charge.registre.pointage(rang_u).ok_or_else(donnee)?;
    Ok(Inscription {
        id: Uuid::new_v4(),
        rang,
        releve: releve.iter().map(|(u, m)| (*u, texte(*m))).collect(),
        ecritures: ecritures.iter().map(|(r, m)| (*r, texte(*m))).collect(),
        partiel: p.est_partiel(&charge.registre),
    })
}

/// Inscrit le pointage décidé et rend sa trace d'audit (sans valeur).
async fn inscrire(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    compte: &CompteTresorerieLu,
    date: Date,
    origine: &'static str,
    i: &Inscription,
) -> Result<Trace, ErreurApi> {
    base::inserer_pointage(
        tx,
        &NouveauPointage {
            id: i.id,
            compte_tresorerie_id: compte.id,
            rang: i.rang,
            date,
            origine,
            instant: requete.horloge.maintenant(),
            releve: &i.releve,
            ecritures: &i.ecritures,
        },
    )
    .await?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "pointage", i.id);
    trace
        .donnees
        .push(("compte_tresorerie", compte.id.to_string()));
    trace.donnees.push(("rang", i.rang.to_string()));
    trace.donnees.push(("origine", origine.to_owned()));
    trace
        .donnees
        .push(("lignes_releve", i.releve.len().to_string()));
    trace
        .donnees
        .push(("lignes_ecriture", i.ecritures.len().to_string()));
    trace.donnees.push(("partiel", i.partiel.to_string()));
    Ok(trace)
}

#[allow(clippy::too_many_lines)]
async fn pointer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let c: CorpsPointage = corps(requete.corps)?;
    controler_corps(&c, requete.rapprochement.lignes_max)?;
    let tenue = dossier.contexte().tenue()?;
    let compte = compte_du_chemin(tx, requete).await?;

    // 1. Lignes citées (immuables : lues avant les verrous pour savoir quoi verrouiller).
    let ids_r: Vec<Uuid> = c.releve.iter().map(|l| l.ligne).collect();
    let lues_r = base::lignes_releve(tx, &ids_r).await?;
    if lues_r.len() != ids_r.len() || lues_r.iter().any(|l| l.compte_tresorerie_id != compte.id) {
        return Err(validation(MotifValidation::PointageLigneInconnue));
    }
    if lues_r.iter().any(|l| {
        l.devise
            .as_deref()
            .is_some_and(|d| !d.trim().eq_ignore_ascii_case(&compte.devise))
    }) {
        return Err(validation(MotifValidation::PointageDeviseDifferente));
    }
    let refs_e: Vec<RefLigne> = c
        .ecritures
        .iter()
        .map(|l| {
            Ok((
                l.ecriture,
                i16::try_from(l.position).map_err(|_| ErreurApi::RequeteInvalide)?,
            ))
        })
        .collect::<Result<_, ErreurApi>>()?;
    let lues_e = lettrage::lignes(tx, &refs_e).await?;
    if lues_e.len() != refs_e.len() {
        return Err(validation(MotifValidation::PointageLigneInconnue));
    }
    if lues_e.iter().any(|l| l.compte != compte.compte) {
        return Err(validation(MotifValidation::PointageAutreCompte));
    }
    let montants_r: Vec<Option<Decimal>> = c
        .releve
        .iter()
        .map(|l| montant_du_corps(l.montant.as_deref()))
        .collect::<Result<_, _>>()?;
    let montants_e: Vec<Option<Decimal>> = c
        .ecritures
        .iter()
        .map(|l| montant_du_corps(l.montant.as_deref()))
        .collect::<Result<_, _>>()?;

    // 2. Verrous : compte de trésorerie `FOR SHARE` (rang 3), compteur de pointage (rang 8).
    verrouiller_compte_tresorerie(tx, compte.id)
        .await?
        .ok_or_else(donnee)?;
    let dernier_rang = base::verrouiller_compteur(tx, compte.id).await?;

    // 3. Relecture après les verrous : résiduels exacts de cet instant.
    let date = jour_du_dossier(dossier, requete)?;
    let mut charge = charger(tx, tenue, &compte, lues_r, lues_e).await?;
    controler_compteur(dernier_rang, &charge)?;
    let mut liens_r = Vec::with_capacity(ids_r.len());
    for (u, donne) in ids_r.iter().zip(montants_r) {
        let montant_ligne = decimal(&charge.releve.get(u).ok_or_else(donnee)?.1.montant)?;
        let m = montant_signe(donne, montant_ligne, charge.residuel_releve(*u)?)?;
        liens_r.push((*u, m));
    }
    let mut liens_e = Vec::with_capacity(refs_e.len());
    for (r, donne) in refs_e.iter().zip(montants_e) {
        let id = charge.id_ecriture(*r)?;
        let montant_ligne = charge
            .registre
            .lignes_comptables()
            .find(|l| l.id() == id)
            .map(LigneComptable::montant)
            .ok_or_else(donnee)?;
        let m = montant_signe(donne, montant_ligne, charge.residuel_ecriture(*r)?)?;
        liens_e.push((*r, m));
    }

    // 4. Rang tiré du compteur ; inscription contrôlée par le rejeu de `compta-core`.
    let rang = dernier_rang.checked_add(1).ok_or_else(donnee)?;
    let inscription = decider(&mut charge, rang, date, &liens_r, &liens_e)?;
    let trace = inscrire(
        tx,
        dossier,
        requete,
        &compte,
        date,
        "manuelle",
        &inscription,
    )
    .await?;
    base::avancer_compteur(tx, compte.id, rang).await?;

    let mut vue = vue_pointage(&PointageLu {
        id: inscription.id,
        compte_tresorerie_id: compte.id,
        rang,
        date,
        origine: "manuelle".to_owned(),
        auteur: tx.contexte().id_utilisateur().uuid(),
        releve: inscription.releve.clone(),
        ecritures: inscription.ecritures.clone(),
        rupture: None,
    })?;
    for l in &mut vue.releve {
        let u = Uuid::try_parse(&l.ligne).map_err(|_| donnee())?;
        l.residuel = Some(texte(charge.residuel_releve(u)?));
    }
    for l in &mut vue.ecritures {
        let e = Uuid::try_parse(&l.ecriture).map_err(|_| donnee())?;
        l.residuel = Some(texte(charge.residuel_ecriture((e, l.position))?));
    }
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePointageCree {
                pointage: vue,
                partiel: inscription.partiel,
                avertissements: Vec::new(),
            }),
        )
            .into_response(),
        traces: vec![trace],
    })
}

// --- Pointer les propositions validées ---------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPropositions {
    lignes: Option<Vec<Uuid>>,
}

#[derive(Debug, Serialize)]
struct VueProposition {
    pointage: String,
    rang: i64,
    ligne_releve: String,
    ecriture: String,
    position: i16,
    montant: String,
}

#[derive(Debug, Serialize)]
struct VueIgnoree {
    ligne_releve: String,
    code: &'static str,
}

#[derive(Debug, Serialize)]
struct VuePropositions {
    pointages: Vec<VueProposition>,
    ignorees: Vec<VueIgnoree>,
}

#[derive(Debug, Serialize)]
struct CorpsAucun {
    erreur: &'static str,
    ignorees: Vec<VueIgnoree>,
}

fn aucun(ignorees: Vec<VueIgnoree>) -> Resultat {
    let mut reponse: Response = (
        StatusCode::CONFLICT,
        Json(CorpsAucun {
            erreur: MotifConflit::AucunPointageProposition.code(),
            ignorees,
        }),
    )
        .into_response();
    reponse.extensions_mut().insert(CorpsUniforme);
    Resultat {
        reponse,
        traces: Vec::new(),
    }
}

#[allow(clippy::too_many_lines)]
async fn pointer_propositions(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let c = if requete.corps.iter().all(u8::is_ascii_whitespace) {
        CorpsPropositions::default()
    } else {
        corps::<CorpsPropositions>(requete.corps)?
    };
    let max = requete.releves.propositions_max;
    if let Some(l) = &c.lignes {
        let distinctes: BTreeSet<&Uuid> = l.iter().collect();
        if l.is_empty() || l.len() > max || distinctes.len() != l.len() {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    let tenue = dossier.contexte().tenue()?;
    let compte = compte_du_chemin(tx, requete).await?;

    // Verrous : compte de trésorerie `FOR SHARE` (rang 3), compteur (rang 8) ; tout est lu après.
    verrouiller_compte_tresorerie(tx, compte.id)
        .await?
        .ok_or_else(donnee)?;
    let dernier_rang = base::verrouiller_compteur(tx, compte.id).await?;
    let limite = i64::try_from(max).map_err(|_| donnee())?;
    let propositions = base::propositions(tx, compte.id, c.lignes.as_deref(), limite).await?;
    if c.lignes
        .as_ref()
        .is_some_and(|l| l.len() != propositions.len())
    {
        return Err(ErreurApi::Introuvable);
    }
    let validees: Vec<Uuid> = propositions
        .iter()
        .filter(|p| p.validee)
        .filter_map(|p| p.brouillon)
        .collect();
    let sur_le_compte = base::lignes_sur_le_compte(tx, &validees, &compte.compte).await?;
    let mut par_ecriture: BTreeMap<Uuid, Vec<RefLigne>> = BTreeMap::new();
    for r in &sur_le_compte {
        par_ecriture.entry(r.0).or_default().push(*r);
    }
    let ids_r: Vec<Uuid> = propositions
        .iter()
        .filter(|p| p.validee)
        .map(|p| p.ligne)
        .collect();
    let lues_r = base::lignes_releve(tx, &ids_r).await?;
    let lues_e = lettrage::lignes(tx, &sur_le_compte).await?;
    let date = jour_du_dossier(dossier, requete)?;
    let mut charge = charger(tx, tenue, &compte, lues_r, lues_e).await?;
    controler_compteur(dernier_rang, &charge)?;

    let mut rang = dernier_rang;
    let mut decides = Vec::new();
    let mut ignorees = Vec::new();
    for p in &propositions {
        let ignorer = |code| VueIgnoree {
            ligne_releve: p.ligne.to_string(),
            code,
        };
        let Some(ecriture) = p.brouillon.filter(|_| p.validee) else {
            ignorees.push(ignorer("proposition_non_validee"));
            continue;
        };
        // Même contrôle que le pointage manuel : une ligne en devise lue autre que celle du
        // compte n'est pas pointée (devise étrangère hors de L3, ADR 0034 point 1).
        if charge.releve.get(&p.ligne).is_some_and(|(_, l)| {
            l.devise
                .as_deref()
                .is_some_and(|d| !d.trim().eq_ignore_ascii_case(&compte.devise))
        }) {
            ignorees.push(ignorer("devise_differente"));
            continue;
        }
        let r = match par_ecriture.get(&ecriture).map(Vec::as_slice) {
            Some([r]) => *r,
            Some([]) | None => {
                ignorees.push(ignorer("ligne_de_tresorerie_absente"));
                continue;
            }
            Some(_) => {
                ignorees.push(ignorer("ligne_de_tresorerie_ambigue"));
                continue;
            }
        };
        let (res_r, res_e) = (
            charge.residuel_releve(p.ligne)?,
            charge.residuel_ecriture(r)?,
        );
        if res_r.is_zero() {
            ignorees.push(ignorer("deja_pointee"));
            continue;
        }
        if res_e.is_zero() {
            ignorees.push(ignorer("ecriture_deja_pointee"));
            continue;
        }
        if res_r != res_e {
            ignorees.push(ignorer("residuels_differents"));
            continue;
        }
        rang = rang.checked_add(1).ok_or_else(donnee)?;
        let i = decider(&mut charge, rang, date, &[(p.ligne, res_r)], &[(r, res_e)])?;
        decides.push((p.ligne, r, i));
    }
    if decides.is_empty() {
        return Ok(aucun(ignorees));
    }
    let mut traces = Vec::with_capacity(decides.len());
    let mut vues = Vec::with_capacity(decides.len());
    for (ligne, (ecriture, position), i) in &decides {
        traces.push(
            inscrire(
                tx,
                dossier,
                requete,
                &compte,
                date,
                "proposition_validee",
                i,
            )
            .await?,
        );
        vues.push(VueProposition {
            pointage: i.id.to_string(),
            rang: i.rang,
            ligne_releve: ligne.to_string(),
            ecriture: ecriture.to_string(),
            position: *position,
            montant: i
                .releve
                .first()
                .map(|(_, m)| m.clone())
                .ok_or_else(donnee)?,
        });
    }
    base::avancer_compteur(tx, compte.id, rang).await?;
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePropositions {
                pointages: vues,
                ignorees,
            }),
        )
            .into_response(),
        traces,
    })
}

// --- Rompre -------------------------------------------------------------------------------------

/// Corps de la rupture : le motif (obligatoire, 400 octets au plus).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRupture {
    motif: String,
}

#[derive(Debug, Serialize)]
struct VueRuptureCreee {
    id: String,
    pointage: String,
    compte_tresorerie: String,
    rang: i64,
    date: String,
    /// Lignes du pointage rompu, avec leur résiduel rétabli.
    releve: Vec<VueLienReleve>,
    ecritures: Vec<VueLienEcriture>,
    /// Avertissements, jamais des refus (B3).
    avertissements: Vec<&'static str>,
}

#[allow(clippy::too_many_lines)]
async fn rompre(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let id_pointage = id_chemin(requete.chemin, "pointage")?;
    let c: CorpsRupture = corps(requete.corps)?;
    let motif = MotifRupture::parse(&c.motif)
        .map_err(|_| validation(MotifValidation::PointageMotifInvalide))?;
    let tenue = dossier.contexte().tenue()?;
    let compte_id = base::pointages(tx, &[id_pointage])
        .await?
        .first()
        .map(|p| p.compte_tresorerie_id)
        .ok_or(ErreurApi::Introuvable)?;

    // Verrous : calendrier `FOR SHARE` (rang 1), puis compteur du compte (rang 8).
    verrouiller_calendrier(tx).await?;
    let dernier_rang = base::verrouiller_compteur(tx, compte_id).await?;

    // Relecture après les verrous.
    let lu = base::pointages(tx, &[id_pointage])
        .await?
        .pop()
        .ok_or_else(donnee)?;
    let compte = tresorerie::lire(tx, compte_id, false)
        .await?
        .ok_or_else(donnee)?;
    let ids_r: Vec<Uuid> = lu.releve.iter().map(|(l, _)| *l).collect();
    let refs_e: Vec<RefLigne> = lu.ecritures.iter().map(|(r, _)| *r).collect();
    let lues_r = base::lignes_releve(tx, &ids_r).await?;
    let lues_e = lettrage::lignes(tx, &refs_e).await?;
    let dates: BTreeSet<Date> = lues_e.iter().map(|l| l.date).collect();
    let date_max = lues_r
        .iter()
        .map(|l| l.date)
        .chain(dates.iter().copied())
        .max()
        .ok_or_else(donnee)?;
    let mut charge = charger(tx, tenue, &compte, lues_r, lues_e).await?;
    controler_compteur(dernier_rang, &charge)?;
    // Une rupture ne précède jamais son pointage (fuseau du dossier changé entre-temps) : elle
    // prend alors la date du pointage ; aucun refus (comme la rupture d'un lettrage).
    let jour = jour_du_dossier(dossier, requete)?;
    let date = jour.max(lu.date);
    let rang = dernier_rang.checked_add(1).ok_or_else(donnee)?;
    charge
        .registre
        .rejouer([(
            rang_u64(rang)?,
            Operation::Rupture {
                pointage: rang_u64(lu.rang)?,
                date,
            },
        )])
        .map_err(|e| refus(&e))?;

    let id = Uuid::new_v4();
    base::inserer_rupture(
        tx,
        &NouvelleRupture {
            id,
            pointage_id: lu.id,
            compte_tresorerie_id: compte.id,
            rang,
            date,
            motif: motif.as_str(),
            instant: requete.horloge.maintenant(),
        },
    )
    .await?;
    base::avancer_compteur(tx, compte.id, rang).await?;

    // Avertissements (jamais des refus, B3), lus sous le verrou du calendrier et du compteur :
    // `pointage_fige` si un état figé du compte couvre le pointage (PR 13b).
    let mut avertissements = Vec::new();
    if base::etat::pointage_fige(tx, compte.id, lu.rang, date_max).await? {
        avertissements.push("pointage_fige");
    }
    let dates: Vec<Date> = dates.into_iter().collect();
    if lettrage::dans_un_exercice_clos(tx, &dates).await? {
        avertissements.push("pointage_exercice_clos");
    }
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "pointage_rupture", id);
    trace.donnees.push(("pointage", lu.id.to_string()));
    trace
        .donnees
        .push(("compte_tresorerie", compte.id.to_string()));
    trace.donnees.push(("rang", rang.to_string()));
    for a in &avertissements {
        trace.donnees.push(("avertissement", (*a).to_owned()));
    }
    if jour != date {
        trace.donnees.push(("jour_du_dossier", interne::date(jour)));
    }
    let releve = lu
        .releve
        .iter()
        .map(|(l, m)| {
            Ok(VueLienReleve {
                ligne: l.to_string(),
                montant: m.clone(),
                residuel: Some(texte(charge.residuel_releve(*l)?)),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    let ecritures = lu
        .ecritures
        .iter()
        .map(|((e, p), m)| {
            Ok(VueLienEcriture {
                ecriture: e.to_string(),
                position: *p,
                montant: m.clone(),
                residuel: Some(texte(charge.residuel_ecriture((*e, *p))?)),
            })
        })
        .collect::<Result<_, ErreurApi>>()?;
    let vue = VueRuptureCreee {
        id: id.to_string(),
        pointage: lu.id.to_string(),
        compte_tresorerie: compte.id.to_string(),
        rang,
        date: interne::date(date),
        releve,
        ecritures,
        avertissements,
    };
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue)).into_response(),
        traces: vec![trace],
    })
}

// --- Lectures -----------------------------------------------------------------------------------

/// Paramètres de page : `apres=<curseur>` et `limite=<1…max>` (défaut `defaut`), chacun au plus
/// une fois ; tout autre paramètre : 400.
fn page(
    parametres: Option<&str>,
    defaut: usize,
    max: usize,
) -> Result<(Option<&str>, usize), ErreurApi> {
    let mut apres = None;
    let mut limite = None;
    for paire in parametres
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        match paire.split_once('=') {
            Some(("apres", v)) if apres.is_none() && !v.is_empty() => apres = Some(v),
            Some(("limite", v)) if limite.is_none() => {
                let n: usize = v.parse().map_err(|_| ErreurApi::RequeteInvalide)?;
                if !(1..=max).contains(&n) {
                    return Err(ErreurApi::RequeteInvalide);
                }
                limite = Some(n);
            }
            _ => return Err(ErreurApi::RequeteInvalide),
        }
    }
    Ok((apres, limite.unwrap_or(defaut)))
}

fn limite_sql(limite: usize) -> Result<i64, ErreurApi> {
    i64::try_from(limite + 1).map_err(|_| donnee())
}

#[derive(Debug, Serialize)]
struct VuePointages {
    compte_tresorerie: String,
    pointages: Vec<VuePointage>,
    /// Curseur de la page suivante (`apres=<rang>`), absent sur la dernière page.
    suivant: Option<i64>,
}

async fn lister_pointages(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = page(
        requete.parametres,
        requete.rapprochement.pointages_par_defaut,
        requete.rapprochement.pointages_max,
    )?;
    let apres: i64 = match apres {
        None => 0,
        Some(v) => v
            .parse()
            .ok()
            .filter(|r: &i64| *r >= 0)
            .ok_or(ErreurApi::RequeteInvalide)?,
    };
    let compte = compte_du_chemin(tx, requete).await?;
    let mut ids = base::pointages_du_compte(tx, compte.id, apres, limite_sql(limite)?).await?;
    let suite = ids.len() > limite;
    ids.truncate(limite);
    let lus = base::pointages(tx, &ids).await?;
    let suivant = if suite {
        lus.last().map(|p| p.rang)
    } else {
        None
    };
    Ok(Resultat::lecture(
        Json(VuePointages {
            compte_tresorerie: compte.id.to_string(),
            pointages: lus.iter().map(vue_pointage).collect::<Result<_, _>>()?,
            suivant,
        })
        .into_response(),
    ))
}

#[derive(Debug, Serialize)]
struct VueLigneReleve {
    id: String,
    date: String,
    libelle: String,
    reference: Option<String>,
    montant: String,
    residuel: String,
    alertes: Vec<VueAlerte>,
}

#[derive(Debug, Serialize)]
struct VueCandidat {
    ecriture: String,
    position: i16,
    numero: String,
    date: String,
    libelle: String,
    residuel: String,
    niveau: &'static str,
    /// Montant proposé pour un pointage (le plus petit des deux résiduels), signé.
    montant_propose: String,
}

#[derive(Debug, Serialize)]
struct VueSuggestion {
    ligne: VueLigneReleve,
    /// Tiers connu de la ligne (effet de la règle de sa dernière proposition), résolu.
    tiers: Option<String>,
    /// Meilleur niveau, ou `a_justifier` sans candidat.
    niveau: &'static str,
    candidats: Vec<VueCandidat>,
    /// Brouillons de **mouvement provisoire** (avis de virement reçu avant le relevé, L4 PR 12b-3)
    /// qui décrivent déjà cette ligne : à valider puis pointer, jamais une seconde écriture de
    /// trésorerie (spec §9.3). Absent sans avis correspondant (réponse inchangée). Un avertissement.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mouvements_provisoires: Vec<String>,
}

#[derive(Debug, Serialize)]
struct VueSuggestions {
    compte_tresorerie: String,
    lignes: Vec<VueSuggestion>,
    /// Curseur de la page suivante (`apres=<date>_<ligne>`), absent sur la dernière page.
    suivant: Option<String>,
    /// Plus de lignes d'écriture ouvertes que la borne de lecture : candidats incomplets.
    candidats_tronques: bool,
}

/// Curseur des suggestions : `<date>_<identifiant de ligne>`.
fn curseur_suggestions(v: Option<&str>) -> Result<Option<(Date, Uuid)>, ErreurApi> {
    let Some(v) = v else {
        return Ok(None);
    };
    let (date, id) = v.split_once('_').ok_or(ErreurApi::RequeteInvalide)?;
    let date = interne::lire_date(date).map_err(|_| ErreurApi::RequeteInvalide)?;
    let id = Uuid::try_parse(id).map_err(|_| ErreurApi::RequeteInvalide)?;
    Ok(Some((date, id)))
}

#[allow(clippy::too_many_lines)]
async fn suggerer(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = page(
        requete.parametres,
        requete.rapprochement.suggestions_par_defaut,
        requete.rapprochement.suggestions_max,
    )?;
    let apres = curseur_suggestions(apres)?;
    let compte = compte_du_chemin(tx, requete).await?;
    let mut lignes =
        base::lignes_releve_ouvertes(tx, compte.id, apres, limite_sql(limite)?).await?;
    let suite = lignes.len() > limite;
    lignes.truncate(limite);
    let reglages = requete.rapprochement;
    // Pré-filtre (performance) : candidats datés dans la fenêtre réglable autour des lignes de la
    // page ; aucune ligne de relevé ouverte : aucun candidat à lire.
    let fenetre = time::Duration::days(reglages.fenetre_candidats_jours);
    let bornes = lignes
        .iter()
        .map(|l| l.date)
        .min()
        .zip(lignes.iter().map(|l| l.date).max())
        .map(|(debut, fin)| (debut.saturating_sub(fenetre), fin.saturating_add(fenetre)));
    let mut candidats = match bornes {
        None => Vec::new(),
        Some(b) => {
            base::lignes_ecriture_ouvertes(
                tx,
                &compte.compte,
                (0, 0),
                Some(b),
                limite_sql(reglages.candidats_max)?,
            )
            .await?
        }
    };
    let tronques = candidats.len() > reglages.candidats_max;
    candidats.truncate(reglages.candidats_max);
    let criteres = suggestions::Criteres {
        jours_probable: reglages.jours_probable,
        ecart_possible_pourcent: reglages.ecart_possible_pourcent,
    };

    // Tiers, résolus (ADR 0031) : ceux des lignes de relevé et ceux des écritures candidates.
    let ids: Vec<Uuid> = lignes.iter().map(|l| l.id).collect();
    let tiers_lignes = base::tiers_des_lignes(tx, &ids).await?;
    let tous: Vec<Uuid> = tiers_lignes
        .values()
        .copied()
        .chain(candidats.iter().filter_map(|c| c.tiers))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let resolus = lettrage::tiers_resolus(tx, &tous).await?;
    let resoudre = |t: Option<Uuid>| t.map(|t| resolus.get(&t).copied().unwrap_or(t));

    let fenetre_provisoire = fenetre_mouvement_provisoire(tx).await?;
    let provisoires =
        mouvements_provisoires_candidats(tx, &ids, fenetre_provisoire, PROVISOIRES_MAX).await?;

    let residuels: Vec<Decimal> = candidats
        .iter()
        .map(|c| decimal(&c.residuel))
        .collect::<Result<_, _>>()?;
    // Textes normalisés une seule fois par candidat (et une fois par ligne de relevé).
    let candidats_purs: Vec<suggestions::Candidat> = candidats
        .iter()
        .zip(&residuels)
        .map(|(c, r): (&LigneEcritureLue, &Decimal)| {
            suggestions::Candidat::nouveau(&c.numero, &c.libelle, c.date, *r, resoudre(c.tiers))
        })
        .collect();
    let mut vues = Vec::with_capacity(lignes.len());
    for l in &lignes {
        let tiers = resoudre(tiers_lignes.get(&l.id).copied());
        let regardee = suggestions::Regardee::nouvelle(
            &l.libelle,
            l.reference.as_deref(),
            l.date,
            decimal(&l.residuel)?,
            tiers,
        );
        let s = suggestions::suggerer(
            &regardee,
            &candidats_purs,
            &criteres,
            reglages.candidats_par_ligne,
        );
        let niveau = s
            .first()
            .map_or(suggestions::A_JUSTIFIER, |x| x.niveau.code());
        let candidats_vus = s
            .iter()
            .map(|x| {
                let c = &candidats[x.indice];
                VueCandidat {
                    ecriture: c.ecriture_id.to_string(),
                    position: c.position,
                    numero: c.numero.clone(),
                    date: interne::date(c.date),
                    libelle: c.libelle.clone(),
                    residuel: c.residuel.clone(),
                    niveau: x.niveau.code(),
                    montant_propose: texte(x.montant),
                }
            })
            .collect();
        vues.push(VueSuggestion {
            ligne: VueLigneReleve {
                id: l.id.to_string(),
                date: interne::date(l.date),
                libelle: l.libelle.clone(),
                reference: l.reference.clone(),
                montant: l.montant.clone(),
                residuel: l.residuel.clone(),
                alertes: alertes(&l.alertes),
            },
            tiers: tiers.map(|t| t.to_string()),
            niveau,
            candidats: candidats_vus,
            mouvements_provisoires: provisoires
                .iter()
                .filter(|p| p.ligne == l.id)
                .map(|p| p.brouillon.to_string())
                .collect(),
        });
    }
    let suivant = if suite {
        lignes
            .last()
            .map(|l| format!("{}_{}", interne::date(l.date), l.id))
    } else {
        None
    };
    Ok(Resultat::lecture(
        Json(VueSuggestions {
            compte_tresorerie: compte.id.to_string(),
            lignes: vues,
            suivant,
            candidats_tronques: tronques,
        })
        .into_response(),
    ))
}

#[derive(Debug, Serialize)]
struct VueLigneEcriture {
    ecriture: String,
    position: i16,
    numero: String,
    date: String,
    libelle: String,
    montant: String,
    residuel: String,
}

#[derive(Debug, Serialize)]
struct VueLignesEcriture {
    compte_tresorerie: String,
    lignes: Vec<VueLigneEcriture>,
    /// Curseur de la page suivante (`apres=<rang>-<position>`), absent sur la dernière page.
    suivant: Option<String>,
}

async fn lignes_ecriture(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = page(
        requete.parametres,
        requete.rapprochement.ecritures_par_defaut,
        requete.rapprochement.ecritures_max,
    )?;
    let apres: (i64, i16) = match apres {
        None => (0, 0),
        Some(v) => {
            let (r, p) = v.split_once('-').ok_or(ErreurApi::RequeteInvalide)?;
            let r: i64 = r.parse().map_err(|_| ErreurApi::RequeteInvalide)?;
            let p: i16 = p.parse().map_err(|_| ErreurApi::RequeteInvalide)?;
            if r < 0 || p < 0 {
                return Err(ErreurApi::RequeteInvalide);
            }
            (r, p)
        }
    };
    let compte = compte_du_chemin(tx, requete).await?;
    let mut lues =
        base::lignes_ecriture_ouvertes(tx, &compte.compte, apres, None, limite_sql(limite)?)
            .await?;
    let suite = lues.len() > limite;
    lues.truncate(limite);
    let suivant = if suite {
        lues.last().map(|l| format!("{}-{}", l.rang, l.position))
    } else {
        None
    };
    Ok(Resultat::lecture(
        Json(VueLignesEcriture {
            compte_tresorerie: compte.id.to_string(),
            lignes: lues
                .into_iter()
                .map(|l| VueLigneEcriture {
                    ecriture: l.ecriture_id.to_string(),
                    position: l.position,
                    numero: l.numero,
                    date: interne::date(l.date),
                    libelle: l.libelle,
                    montant: l.montant,
                    residuel: l.residuel,
                })
                .collect(),
            suivant,
        })
        .into_response(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_refus_de_compta_core_a_son_code() {
        use ErreurRapprochement as E;
        let r = IdLigneReleve::nouveau(1);
        let e = IdLigneEcriture::nouveau(1, 1).unwrap();
        for (erreur, code, statut) in [
            (E::LigneReleveInconnue(r), "pointage_ligne_inconnue", 422),
            (E::LigneComptableInconnue(e), "pointage_ligne_inconnue", 422),
            (E::AutreCompte(e), "pointage_autre_compte", 422),
            (E::LigneReleveEnDouble(r), "pointage_ligne_en_double", 422),
            (E::SansLigneComptable, "pointage_selection_vide", 422),
            (
                E::ReleveMontantInvalide(r),
                "pointage_montant_invalide",
                422,
            ),
            (
                E::Desequilibre {
                    releve: Decimal::ONE,
                    comptable: Decimal::TWO,
                },
                "pointage_desequilibre",
                422,
            ),
            (E::ReleveDejaPointee(r), "pointage_ligne_deja_pointee", 409),
            (
                E::ComptableResiduelDepasse(e),
                "pointage_residuel_depasse",
                409,
            ),
            (E::DejaRompu(1), "pointage_deja_rompu", 409),
            (E::PointageInconnu(1), "erreur_interne", 500),
            (E::RangOperationInvalide(1), "erreur_interne", 500),
            (E::Depassement, "erreur_interne", 500),
        ] {
            let api = refus(&erreur);
            assert_eq!(api.code(), code, "{erreur:?}");
            assert_eq!(api.statut().as_u16(), statut, "{erreur:?}");
        }
    }

    #[test]
    fn montants_du_corps_positifs_signes_par_la_ligne() {
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        assert_eq!(montant_du_corps(None), Ok(None));
        assert_eq!(montant_du_corps(Some(" 12.50 ")), Ok(Some(d("12.5"))));
        for invalide in ["0", "-3", "abc", "", "1e3", "100000000000000000000"] {
            assert_eq!(
                montant_du_corps(Some(invalide)),
                Err(validation(MotifValidation::PointageMontantInvalide)),
                "{invalide}"
            );
        }
        assert_eq!(montant_signe(Some(d("4")), d("-10"), d("-10")), Ok(d("-4")));
        assert_eq!(montant_signe(Some(d("4")), d("10"), d("1")), Ok(d("4")));
        assert_eq!(montant_signe(None, d("-10"), d("-6")), Ok(d("-6")));
        assert_eq!(
            montant_signe(None, d("10"), Decimal::ZERO),
            Err(conflit(MotifConflit::PointageLigneDejaPointee))
        );
        assert_eq!(
            montant_signe(None, Decimal::ZERO, Decimal::ZERO),
            Err(validation(MotifValidation::PointageMontantInvalide))
        );
    }

    #[test]
    fn corps_borne_cotes_non_vides_lignes_distinctes() {
        let r = || CorpsLienReleve {
            ligne: Uuid::new_v4(),
            montant: None,
        };
        let e = |position| CorpsLienEcriture {
            ecriture: Uuid::new_v4(),
            position,
            montant: None,
        };
        assert!(
            controler_corps(
                &CorpsPointage {
                    releve: vec![r()],
                    ecritures: vec![e(1)],
                },
                200
            )
            .is_ok()
        );
        assert_eq!(
            controler_corps(
                &CorpsPointage {
                    releve: vec![],
                    ecritures: vec![e(1)],
                },
                200
            ),
            Err(validation(MotifValidation::PointageSelectionVide))
        );
        assert_eq!(
            controler_corps(
                &CorpsPointage {
                    releve: (0..=200).map(|_| r()).collect(),
                    ecritures: vec![e(1)],
                },
                200
            ),
            Err(validation(MotifValidation::PointageTropDeLignes))
        );
        let x = r();
        assert_eq!(
            controler_corps(
                &CorpsPointage {
                    releve: vec![
                        CorpsLienReleve {
                            ligne: x.ligne,
                            montant: None
                        },
                        x
                    ],
                    ecritures: vec![e(1)],
                },
                200
            ),
            Err(validation(MotifValidation::PointageLigneEnDouble))
        );
        for position in [0, u16::MAX] {
            assert_eq!(
                controler_corps(
                    &CorpsPointage {
                        releve: vec![r()],
                        ecritures: vec![e(position)],
                    },
                    200
                ),
                Err(ErreurApi::RequeteInvalide)
            );
        }
    }

    #[test]
    fn pages_strictes() {
        assert_eq!(page(None, 10, 20), Ok((None, 10)));
        assert_eq!(page(Some("apres=7&limite=20"), 10, 20), Ok((Some("7"), 20)));
        for invalide in [
            "limite=0",
            "limite=21",
            "x=1",
            "apres=",
            "limite=1&limite=1",
        ] {
            assert_eq!(
                page(Some(invalide), 10, 20),
                Err(ErreurApi::RequeteInvalide),
                "{invalide}"
            );
        }
        let id = Uuid::new_v4();
        assert_eq!(
            curseur_suggestions(Some(&format!("2026-03-01_{id}"))),
            Ok(Some((time::macros::date!(2026 - 03 - 01), id)))
        );
        assert!(curseur_suggestions(Some("2026-03-01")).is_err());
        assert!(curseur_suggestions(Some("hier_x")).is_err());
        assert_eq!(curseur_suggestions(None), Ok(None));
    }
}
