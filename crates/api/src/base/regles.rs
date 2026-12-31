//! Règles d'imputation du dossier, corrections observées et propositions de règle (L4, PR 11a ;
//! migrations `0640` à `0643` ; ADR 0041 ; spec §8.5 et §8.8).
//!
//! Tout se passe sous le rôle **applicatif**, dans une transaction au contexte du dossier : les
//! routes de paramétrage (acteur humain, décidé par Cedar) et l'**observation** des corrections
//! (acteur « système », dans la surveillance du dossier, ADR 0025 amendé). `sigma_ia` n'a aucun droit
//! sur ces tables (règle absolue 6, ADR 0041 amendé le 2026-12-21).
//!
//! # Ce que fait l'observation ([`observer`])
//! 1. elle **examine** les propositions de l'IA dont le brouillon a été validé et qui n'ont pas
//!    encore été examinées : imputation proposée (instantané `0641`) contre imputation validée
//!    (lignes de l'écriture validée) ; une ligne `observation_proposition`, et si elles diffèrent
//!    une ligne `correction` (codes et numéros de comptes seulement) ;
//! 2. elle **regroupe** les corrections encore libres par clé (tiers et imputation finale) et, dès
//!    `n` corrections identiques (paramètre du dossier, sinon défaut du paquet), **propose** une
//!    règle : état `proposee`, origine `apprise`, ses corrections d'origine liées. Une règle proposée
//!    **n'a aucun effet** : elle n'est lue par aucune imputation (règle absolue 6) ; l'activation est
//!    humaine (PR 11b).
//!
//! Le chemin de validation n'est pas modifié (`validation.rs` inchangé) : l'observation lit l'écriture
//! validée après coup, au passage de la surveillance du dossier.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte, en plus de la RLS.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use integrite::audit::{Acteur, Evenement, Ressource as RessourceAudit, Symbole, Texte};
use syscohada::ComptesTva;
use time::OffsetDateTime;
use uuid::Uuid;

use super::audit::{PorteeAudit, inscrire};
use super::taches::{SujetNotification, alerter};
use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};
use crate::imputation::Donnees;
use crate::imputation::regles::{
    CleCorrection, CorrectionLue, ImputationObservee, RegleAProposer, champs_corriges,
    imputation_de_lignes, regles_a_proposer,
};

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "règles d'imputation hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

/// Données embarquées de l'imputation, chargées une fois (comptes de TVA, défaut du paquet).
fn donnees() -> Result<&'static Donnees, ErreurBase> {
    static DONNEES: OnceLock<Option<Donnees>> = OnceLock::new();
    DONNEES
        .get_or_init(|| Donnees::officielles().ok())
        .as_ref()
        .ok_or(ErreurBase::Donnee("données d'imputation illisibles"))
}

// --- Règles ------------------------------------------------------------------------------------

/// Règle lue : son état et sa **dernière** version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegleLue {
    /// Identifiant.
    pub id: Uuid,
    /// `saisie` ou `apprise`.
    pub origine: String,
    /// `proposee`, `active`, `suspendue`, `rejetee` ou `archivee`.
    pub etat: String,
    /// Rang d'application.
    pub rang: i32,
    /// Dernière version.
    pub version: i32,
    /// Critère : tiers.
    pub tiers: Option<Uuid>,
    /// Critère : mot-clé du libellé.
    pub mot_cle: Option<String>,
    /// `contient` ou `expression`.
    pub mode_mot_cle: Option<String>,
    /// Effet : numéro du compte d'imputation.
    pub compte: String,
    /// Effet : code du journal.
    pub journal: Option<String>,
    /// Effet : numéros des comptes de TVA.
    pub tva: Option<Vec<String>>,
    /// Auteur humain d'une règle saisie.
    pub cree_par: Option<Uuid>,
    /// Création.
    pub cree_le: OffsetDateTime,
    /// Dernière modification d'état.
    pub modifie_le: OffsetDateTime,
    /// Nombre de corrections d'origine.
    pub corrections: i64,
}

/// Règle saisie à inscrire (version 1, état `active`).
#[derive(Debug, Clone)]
pub struct NouvelleRegleSaisie<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Rang d'application.
    pub rang: i32,
    /// Critère : tiers.
    pub tiers: Option<Uuid>,
    /// Critère : mot-clé et son mode (`contient`, `expression`).
    pub mot_cle: Option<(&'a str, &'a str)>,
    /// Numéro du compte d'imputation.
    pub compte: &'a str,
    /// Code du journal.
    pub journal: Option<&'a str>,
    /// Numéros des comptes de TVA (triés, sans doublon).
    pub tva: &'a [String],
    /// Auteur (humain).
    pub auteur: Uuid,
    /// Instant.
    pub instant: OffsetDateTime,
}

/// `SELECT` d'une règle et de sa dernière version, suivi d'un suffixe littéral : une chaîne
/// `'static` (jamais de SQL construit à l'exécution).
macro_rules! select_regle {
    ($suffixe:literal) => {
        concat!(
            r#"
    SELECT r.id, r.origine, r.etat, r.rang, v.version, v.tiers_id, v.mot_cle, v.mode_mot_cle,
           v.compte_numero, v.journal_code, v.tva_comptes, r.cree_par, r.cree_le, r.modifie_le,
           (SELECT count(*) FROM regle_imputation_correction l
             WHERE l.cabinet_id = r.cabinet_id AND l.dossier_id = r.dossier_id
               AND l.regle_id = r.id) AS corrections
    FROM regle_imputation r
    JOIN regle_imputation_version v
      ON v.cabinet_id = r.cabinet_id AND v.dossier_id = r.dossier_id AND v.regle_id = r.id
     AND v.version = (SELECT max(w.version) FROM regle_imputation_version w
                       WHERE w.cabinet_id = r.cabinet_id AND w.dossier_id = r.dossier_id
                         AND w.regle_id = r.id)
    WHERE r.cabinet_id = $1 AND r.dossier_id = $2"#,
            $suffixe
        )
    };
}

fn lue(l: &sqlx::postgres::PgRow) -> Result<RegleLue, sqlx::Error> {
    use sqlx::Row;
    Ok(RegleLue {
        id: l.try_get("id")?,
        origine: l.try_get("origine")?,
        etat: l.try_get("etat")?,
        rang: l.try_get("rang")?,
        version: l.try_get("version")?,
        tiers: l.try_get("tiers_id")?,
        mot_cle: l.try_get("mot_cle")?,
        mode_mot_cle: l.try_get("mode_mot_cle")?,
        compte: l.try_get("compte_numero")?,
        journal: l.try_get("journal_code")?,
        tva: l.try_get("tva_comptes")?,
        cree_par: l.try_get("cree_par")?,
        cree_le: l.try_get("cree_le")?,
        modifie_le: l.try_get("modifie_le")?,
        corrections: l.try_get("corrections")?,
    })
}

/// Nombre de règles du dossier **comptées dans le plafond** [`REGLES_MAX`] : tous les états **sauf
/// `rejetee`** (état terminal : aucune transition ne le rouvre, PR 17-1). Les règles archivées
/// restent comptées (décision de la PR 11a, inchangée ; leur cas est une question ouverte, ADR 0041,
/// amendement de la PR 17-1).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn nombre_de_regles(tx: &mut TransactionTenant) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM regle_imputation
           WHERE cabinet_id = $1 AND dossier_id = $2 AND etat <> 'rejetee'"#,
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Rang suivant le plus grand du dossier (`None` : au-delà de la borne de la table).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn rang_suivant(tx: &mut TransactionTenant) -> Result<Option<i32>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let max = sqlx::query_scalar!(
        r#"SELECT COALESCE(max(rang), 0) AS "rang!" FROM regle_imputation
           WHERE cabinet_id = $1 AND dossier_id = $2"#,
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(max.checked_add(1).filter(|r| *r <= 100_000))
}

/// Inscrit une règle **saisie** (état `active`, version 1). Un acte humain : l'appelant a fait
/// décider Cedar (`CreerRegleImputation`) ; le déclencheur de naissance refuse tout autre état.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (clé étrangère : tiers, compte ou
/// journal hors du dossier).
pub async fn inserer_regle_saisie(
    tx: &mut TransactionTenant,
    n: &NouvelleRegleSaisie<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_par, \
                                       cree_le, modifie_par, modifie_le) \
         VALUES ($1, $2, $3, 'saisie', 'active', $4, $5, $6, $5, $6)",
        cabinet.uuid(),
        dossier.uuid(),
        n.id,
        n.rang,
        n.auteur,
        n.instant,
    )
    .execute(tx.connexion())
    .await?;
    let tva = (!n.tva.is_empty()).then_some(n.tva);
    sqlx::query!(
        "INSERT INTO regle_imputation_version (cabinet_id, dossier_id, regle_id, version, tiers_id, \
                                               mot_cle, mode_mot_cle, compte_numero, journal_code, \
                                               tva_comptes, cree_par, cree_le) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8, $9, $10, $11)",
        cabinet.uuid(),
        dossier.uuid(),
        n.id,
        n.tiers,
        n.mot_cle.map(|m| m.0),
        n.mot_cle.map(|m| m.1),
        n.compte,
        n.journal,
        tva,
        n.auteur,
        n.instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Règle du dossier (dernière version), sans verrou.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<RegleLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query(select_regle!(" AND r.id = $3"))
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(id)
        .fetch_optional(tx.connexion())
        .await?;
    Ok(ligne.as_ref().map(lue).transpose()?)
}

/// Règles du dossier, dans l'ordre d'application (rang, identifiant), après `apres` (curseur par
/// identifiant d'une règle déjà lue), au plus `limite`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lister_regles(
    tx: &mut TransactionTenant,
    apres: Option<(i32, Uuid)>,
    limite: i64,
) -> Result<Vec<RegleLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let (rang, id) = apres.unwrap_or((0, Uuid::nil()));
    let lignes = sqlx::query(select_regle!(
        " AND (r.rang, r.id) > ($3, $4) ORDER BY r.rang, r.id LIMIT $5"
    ))
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(rang)
    .bind(id)
    .bind(limite)
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes.iter().map(lue).collect::<Result<_, _>>()?)
}

/// Verrouille la règle (`FOR UPDATE`) et rend son état, ou `None` si elle n'existe pas dans le
/// dossier.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn verrouiller_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<String>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT etat FROM regle_imputation \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 FOR UPDATE",
        cabinet.uuid(),
        dossier.uuid(),
        id,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Archive une règle **active ou suspendue** (désactivation humaine) ; rend faux si elle n'est
/// pas dans un de ces états.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn archiver_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "UPDATE regle_imputation SET etat = 'archivee', modifie_par = $4, modifie_le = $5 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 \
           AND etat IN ('active', 'suspendue')",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected()
        == 1)
}

/// Active une règle **proposée ou suspendue** (acte humain : `par` est l'utilisateur qui active ;
/// L4 PR 11b, ADR 0041 point 3) ; rend faux si elle n'est pas dans un de ces états. Les
/// déclencheurs de `0640` et `0644` refusent toute activation sans acteur humain, ou faite par
/// l'auteur d'une correction d'origine quand la séparation des tâches est active.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (dont `23514` d'un déclencheur).
pub async fn activer_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "UPDATE regle_imputation SET etat = 'active', modifie_par = $4, modifie_le = $5 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 \
           AND etat IN ('proposee', 'suspendue')",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected()
        == 1)
}

/// Rejet humain d'une règle, tel qu'inscrit (ajout seul, `0700`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejetLu {
    /// Version du critère que l'humain a vue.
    pub version: i32,
    /// Motif saisi par l'humain (jamais dans l'audit).
    pub motif: String,
    /// Auteur du rejet.
    pub par: Uuid,
    /// Instant du rejet.
    pub le: OffsetDateTime,
}

/// Rejet inscrit de la règle `id`, s'il existe.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn rejet_de_la_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<RejetLu>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT version, motif, rejete_par, rejete_le FROM regle_imputation_rejet \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND regle_id = $3",
        cabinet.uuid(),
        dossier.uuid(),
        id,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|l| RejetLu {
        version: l.version,
        motif: l.motif,
        par: l.rejete_par,
        le: l.rejete_le,
    }))
}

/// Rejette une règle **apprise proposée** (acte humain : `par` est l'utilisateur qui rejette ; L4
/// PR 17-1, ADR 0041) : inscrit le rejet (ajout seul), **puis** passe la règle à `rejetee` ; rend faux
/// si elle n'est pas `proposee`. Les déclencheurs de `0700` n'admettent l'état `rejetee` que du rôle
/// applicatif, avec ce rejet déjà inscrit (même auteur et même instant) ; `sigma_ia` n'a aucun
/// droit sur ces tables.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (dont `23514` d'un déclencheur, `42501`
/// d'un autre rôle que le rôle applicatif : jamais absorbé).
pub async fn rejeter_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
    version: i32,
    motif: &str,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO regle_imputation_rejet (cabinet_id, dossier_id, regle_id, version, motif, \
                                             rejete_par, rejete_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        version,
        motif,
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(sqlx::query!(
        "UPDATE regle_imputation SET etat = 'rejetee', modifie_par = $4, modifie_le = $5 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 AND etat = 'proposee'",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected()
        == 1)
}

/// Auteurs (valideurs des écritures corrigées) des corrections d'origine d'une règle, triés et sans
/// doublon ; vide pour une règle saisie. `None` si la règle n'existe pas dans le dossier. Sert à la
/// séparation des tâches de l'activation (Cedar, puis relu sous le verrou de la règle).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn auteurs_des_corrections(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<Vec<Uuid>>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        r#"SELECT COALESCE(
                  (SELECT array_agg(DISTINCT k.auteur ORDER BY k.auteur)
                     FROM regle_imputation_correction l
                     JOIN correction k ON k.cabinet_id = l.cabinet_id
                      AND k.dossier_id = l.dossier_id AND k.id = l.correction_id
                    WHERE l.cabinet_id = r.cabinet_id AND l.dossier_id = r.dossier_id
                      AND l.regle_id = r.id),
                  '{}') AS "auteurs!: Vec<Uuid>"
             FROM regle_imputation r
            WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.id = $3"#,
        cabinet.uuid(),
        dossier.uuid(),
        id,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| l.auteurs))
}

// --- Observation des corrections --------------------------------------------------------------

/// Proposition de l'IA dont le brouillon a été validé et qui n'a pas encore été examinée.
#[derive(Debug)]
struct AObserver {
    piece: Uuid,
    tentative: i32,
    tiers: Uuid,
    ecriture: Uuid,
    valideur: Uuid,
    propose: ImputationObservee,
    journal_final: String,
}

async fn a_observer(tx: &mut TransactionTenant, limite: i64) -> Result<Vec<AObserver>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lus = sqlx::query!(
        r#"SELECT p.piece_id, p.tentative, p.tiers_id, e.id AS ecriture_id, e.valide_par,
                  p.journal_code AS "journal_propose!",
                  p.comptes_imputation AS "comptes_proposes!",
                  p.comptes_tva AS "tva_proposee!",
                  j.code AS journal_final
           FROM proposition_ia p
           JOIN ecriture_validee e
             ON e.cabinet_id = p.cabinet_id AND e.dossier_id = p.dossier_id
            AND e.id = p.brouillon_id AND e.origine_id IS NULL
           JOIN journal j
             ON j.cabinet_id = e.cabinet_id AND j.dossier_id = e.dossier_id AND j.id = e.journal_id
           WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.journal_code IS NOT NULL
             AND NOT EXISTS (
                 SELECT 1 FROM observation_proposition o
                 WHERE o.cabinet_id = p.cabinet_id AND o.dossier_id = p.dossier_id
                   AND o.piece_id = p.piece_id AND o.tentative = p.tentative)
           ORDER BY p.cree_le, p.piece_id, p.tentative
           LIMIT $3"#,
        cabinet.uuid(),
        dossier.uuid(),
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lus
        .into_iter()
        .map(|l| AObserver {
            piece: l.piece_id,
            tentative: l.tentative,
            tiers: l.tiers_id,
            ecriture: l.ecriture_id,
            valideur: l.valide_par,
            propose: ImputationObservee {
                journal: l.journal_propose,
                comptes: l.comptes_proposes,
                tva: l.tva_proposee,
            },
            journal_final: l.journal_final,
        })
        .collect())
}

/// Lignes (numéro de compte, la ligne porte un tiers) des écritures validées données.
async fn lignes_validees(
    tx: &mut TransactionTenant,
    ecritures: &[Uuid],
) -> Result<BTreeMap<Uuid, Vec<(String, bool)>>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lus = sqlx::query!(
        r#"SELECT ecriture_id, compte_numero, (tiers_id IS NOT NULL) AS "a_tiers!"
           FROM ecriture_validee_ligne
           WHERE cabinet_id = $1 AND dossier_id = $2 AND ecriture_id = ANY($3)
           ORDER BY ecriture_id, position"#,
        cabinet.uuid(),
        dossier.uuid(),
        ecritures,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut par: BTreeMap<Uuid, Vec<(String, bool)>> = BTreeMap::new();
    for l in lus {
        par.entry(l.ecriture_id)
            .or_default()
            .push((l.compte_numero, l.a_tiers));
    }
    Ok(par)
}

/// Corrections enregistrées **éligibles** à une règle, des plus anciennes aux plus récentes, au
/// plus `limite` : postérieures au rejet d'une règle rejetée de même clé et de même effet (PR 17-1 :
/// une règle rejetée n'est reproposée qu'avec au moins le seuil de corrections **nouvelles** : une
/// correction compte si elle a été observée **et** son écriture validée après le rejet),
/// pas encore rattachées à une règle ni écartées, à un seul compte d'imputation (une
/// règle n'en a qu'un) et à huit comptes de TVA au plus (borne d'une version de règle), dont la clé (tiers, journal, compte, TVA finaux) atteint `seuil` corrections et
/// n'a pas déjà de règle ouverte. Le filtre est fait par la requête : des corrections qui
/// n'atteignent pas le seuil, ou dont la règle existe déjà, ne peuvent pas occuper la fenêtre de
/// lecture et affamer les suivantes.
async fn corrections_eligibles(
    tx: &mut TransactionTenant,
    seuil: u32,
    limite: i64,
) -> Result<Vec<CorrectionLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT id AS "id!", tiers_id AS "tiers_id!", journal_final AS "journal_final!",
                  comptes_finaux AS "comptes_finaux!", tva_finale AS "tva_finale!",
                  auteur AS "auteur!", cree_le
           FROM (
               SELECT c.id, c.tiers_id, c.journal_final, c.comptes_finaux, c.tva_finale,
                      c.auteur, c.cree_le,
                      count(*) OVER (PARTITION BY c.tiers_id, c.journal_final,
                                                  c.comptes_finaux, c.tva_finale) AS n
               FROM correction c
               WHERE c.cabinet_id = $1 AND c.dossier_id = $2
                 AND cardinality(c.comptes_finaux) = 1
                 AND cardinality(c.tva_finale) <= 8
                 AND NOT EXISTS (
                     SELECT 1 FROM correction_ecartee e
                     WHERE e.cabinet_id = c.cabinet_id AND e.dossier_id = c.dossier_id
                       AND e.correction_id = c.id)
                 AND NOT EXISTS (
                     SELECT 1 FROM regle_imputation_correction l
                     WHERE l.cabinet_id = c.cabinet_id AND l.dossier_id = c.dossier_id
                       AND l.correction_id = c.id)
                 AND NOT EXISTS (
                     SELECT 1 FROM regle_imputation r
                     JOIN regle_imputation_rejet j
                       ON j.cabinet_id = r.cabinet_id AND j.dossier_id = r.dossier_id
                      AND j.regle_id = r.id
                     JOIN regle_imputation_version v
                       ON v.cabinet_id = r.cabinet_id AND v.dossier_id = r.dossier_id
                      AND v.regle_id = r.id
                     WHERE r.cabinet_id = c.cabinet_id AND r.dossier_id = c.dossier_id
                       AND r.etat = 'rejetee'
                       AND v.tiers_id = c.tiers_id AND v.mot_cle IS NULL
                       AND v.compte_numero = c.comptes_finaux[1]
                       AND v.journal_code IS NOT DISTINCT FROM c.journal_final
                       AND COALESCE(v.tva_comptes, '{}') = c.tva_finale
                       AND v.version = (SELECT max(w.version) FROM regle_imputation_version w
                                         WHERE w.cabinet_id = r.cabinet_id
                                           AND w.dossier_id = r.dossier_id
                                           AND w.regle_id = r.id)
                       -- Correction antérieure au rejet : observée avant, ou écriture corrigée
                       -- validée avant (la plus stricte des deux dates).
                       AND LEAST(c.cree_le,
                                 (SELECT e.valide_le FROM ecriture_validee e
                                   WHERE e.cabinet_id = c.cabinet_id AND e.dossier_id = c.dossier_id
                                     AND e.id = c.ecriture_id)) <= j.rejete_le)
                 AND NOT EXISTS (
                     SELECT 1 FROM regle_imputation r
                     JOIN regle_imputation_version v
                       ON v.cabinet_id = r.cabinet_id AND v.dossier_id = r.dossier_id
                      AND v.regle_id = r.id
                     WHERE r.cabinet_id = c.cabinet_id AND r.dossier_id = c.dossier_id
                       AND r.etat IN ('proposee', 'active', 'suspendue')
                       AND v.tiers_id = c.tiers_id AND v.mot_cle IS NULL
                       AND v.compte_numero = c.comptes_finaux[1]
                       AND v.journal_code IS NOT DISTINCT FROM c.journal_final
                       AND COALESCE(v.tva_comptes, '{}') = c.tva_finale
                       AND v.version = (SELECT max(w.version) FROM regle_imputation_version w
                                         WHERE w.cabinet_id = r.cabinet_id
                                           AND w.dossier_id = r.dossier_id
                                           AND w.regle_id = r.id))
           ) e
           WHERE e.n >= $3
           ORDER BY e.cree_le, e.id
           LIMIT $4"#,
        cabinet.uuid(),
        dossier.uuid(),
        i64::from(seuil.max(1)),
        limite,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|c| CorrectionLue {
        id: c.id,
        cle: CleCorrection {
            tiers: c.tiers_id,
            finale: ImputationObservee {
                journal: c.journal_final,
                comptes: c.comptes_finaux,
                tva: c.tva_finale,
            },
        },
        auteur: c.auteur,
    })
    .collect())
}

/// Nombre de corrections identiques avant une règle : réglage du dossier, sinon défaut du paquet.
async fn seuil(tx: &mut TransactionTenant) -> Result<u32, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let du_dossier = sqlx::query_scalar!(
        "SELECT corrections_avant_regle FROM parametre_ia_dossier \
         WHERE cabinet_id = $1 AND dossier_id = $2",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?
    .flatten();
    match du_dossier {
        Some(n) => u32::try_from(n).map_err(|_| ErreurBase::Donnee("seuil de corrections")),
        None => donnees()?
            .corrections_avant_regle
            .ok_or(ErreurBase::Donnee("seuil de corrections absent du paquet")),
    }
}

/// Une règle ouvrante (`proposee`, `active`, `suspendue`) de même tiers et de même effet existe
/// déjà : une nouvelle proposition serait un doublon.
async fn regle_ouverte_identique(
    tx: &mut TransactionTenant,
    cle: &CleCorrection,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let compte = cle.finale.comptes.first().map(String::as_str);
    let tva = (!cle.finale.tva.is_empty()).then_some(&cle.finale.tva);
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM regle_imputation r
               JOIN regle_imputation_version v
                 ON v.cabinet_id = r.cabinet_id AND v.dossier_id = r.dossier_id
                AND v.regle_id = r.id
               WHERE r.cabinet_id = $1 AND r.dossier_id = $2
                 AND r.etat IN ('proposee', 'active', 'suspendue')
                 AND v.tiers_id = $3 AND v.mot_cle IS NULL AND v.compte_numero = $4
                 AND v.journal_code IS NOT DISTINCT FROM $5
                 AND v.tva_comptes IS NOT DISTINCT FROM $6
                 AND v.version = (SELECT max(w.version) FROM regle_imputation_version w
                                   WHERE w.cabinet_id = r.cabinet_id AND w.dossier_id = r.dossier_id
                                     AND w.regle_id = r.id)) AS "existe!""#,
        cabinet.uuid(),
        dossier.uuid(),
        cle.tiers,
        compte,
        &cle.finale.journal,
        tva.map(Vec::as_slice),
    )
    .fetch_one(tx.connexion())
    .await?)
}

async fn auditer(
    tx: &mut TransactionTenant,
    dossier: IdDossier,
    regle: Uuid,
    action: &str,
    corrections: usize,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let invalide = || ErreurBase::Audit("événement de règle invalide");
    let evenement = Evenement::new(
        Acteur::Systeme,
        Symbole::parse(action).map_err(|_| invalide())?,
        RessourceAudit {
            genre: Symbole::parse("regle_imputation").map_err(|_| invalide())?,
            id: integrite::audit::Uuid::depuis_octets(*regle.as_bytes()),
        },
    )
    .avec_donnee(
        Symbole::parse("origine").map_err(|_| invalide())?,
        Texte::parse("apprise").map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?
    .avec_donnee(
        Symbole::parse("corrections").map_err(|_| invalide())?,
        Texte::parse(&corrections.to_string()).map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?;
    inscrire(tx, PorteeAudit::Dossier(dossier), instant, evenement).await?;
    Ok(())
}

/// Écrit une règle **apprise** (état `proposee`, version 1, corrections d'origine liées). Aucun
/// effet comptable : la règle n'est pas active. L'audit est écrit par l'appelant, **hors** du point
/// de sauvegarde (une erreur d'audit n'est jamais absorbée).
async fn ecrire_regle(
    tx: &mut TransactionTenant,
    p: &RegleAProposer,
    rang: i32,
    instant: OffsetDateTime,
) -> Result<Uuid, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let id = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_le, \
                                       modifie_le) \
         VALUES ($1, $2, $3, 'apprise', 'proposee', $4, $5, $5)",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        rang,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    let compte = p
        .cle
        .finale
        .comptes
        .first()
        .ok_or(ErreurBase::Donnee("règle apprise sans compte"))?;
    let tva = (!p.cle.finale.tva.is_empty()).then_some(&p.cle.finale.tva);
    sqlx::query!(
        "INSERT INTO regle_imputation_version (cabinet_id, dossier_id, regle_id, version, tiers_id, \
                                               compte_numero, journal_code, tva_comptes, cree_le) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8)",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        p.cle.tiers,
        compte,
        &p.cle.finale.journal,
        tva.map(Vec::as_slice),
        instant,
    )
    .execute(tx.connexion())
    .await?;
    sqlx::query!(
        "INSERT INTO regle_imputation_correction (cabinet_id, dossier_id, regle_id, correction_id) \
         SELECT $1, $2, $3, c FROM unnest($4::uuid[]) AS c",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        &p.corrections,
    )
    .execute(tx.connexion())
    .await?;
    Ok(id)
}

/// Bilan d'un passage d'observation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BilanObservation {
    /// Propositions examinées.
    pub examinees: usize,
    /// Dont corrigées.
    pub corrigees: usize,
    /// Règles proposées.
    pub regles_proposees: usize,
    /// Propositions abandonnées pour une donnée invalide (notées, auditées, non réessayées).
    pub abandonnees: usize,
    /// Règles actives suspendues (taux de correction au-delà du seuil).
    pub regles_suspendues: usize,
}

/// Nombre maximal de règles d'un dossier, hors règles rejetées ([`nombre_de_regles`]) : choix Sigma,
/// appliqué à la saisie **et** à l'observation. Il borne la lecture des règles par l'imputation
/// (PR 11b : `regles_actives` filtre `etat = 'active'` et lit au plus ce nombre) : le décompte
/// majore les règles actives, donc le `LIMIT` ne tronque jamais ; une règle rejetée n'y compte pas,
/// aucune transition ne rouvre cet état terminal.
pub const REGLES_MAX: i64 = 500;

/// Bornes d'un passage (réglage d'instance : ne pas tenir une transaction trop longtemps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BornesObservation {
    /// Propositions examinées au plus par passage.
    pub propositions: i64,
    /// Corrections libres lues au plus par passage.
    pub corrections: i64,
}

impl Default for BornesObservation {
    /// 100 propositions et 5 000 corrections par passage : choix Sigma, une surveillance repasse
    /// à chaque fréquence tant qu'il reste à faire (les propositions non examinées le sont au
    /// passage suivant).
    fn default() -> Self {
        Self {
            propositions: 100,
            corrections: 5_000,
        }
    }
}

/// Note qu'une proposition a été examinée (une seule fois : clé primaire).
async fn noter_observation(
    tx: &mut TransactionTenant,
    p: &AObserver,
    corrigee: bool,
    abandon: Option<&str>,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO observation_proposition (cabinet_id, dossier_id, piece_id, tentative, \
                                              ecriture_id, corrigee, abandon, observee_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        cabinet.uuid(),
        dossier.uuid(),
        p.piece,
        p.tentative,
        p.ecriture,
        corrigee,
        abandon,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Compare une proposition à l'écriture validée ; rend `true` si elle a été corrigée (et la
/// correction enregistrée).
async fn observer_une(
    tx: &mut TransactionTenant,
    p: &AObserver,
    lignes: &[(String, bool)],
    comptes_tva: &ComptesTva,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let valide = imputation_de_lignes(
        comptes_tva,
        &p.journal_final,
        lignes.iter().map(|(c, t)| (c.as_str(), *t)),
    );
    let champs = champs_corriges(&p.propose, &valide);
    noter_observation(tx, p, !champs.is_empty(), None, instant).await?;
    if champs.is_empty() || valide.comptes.is_empty() {
        return Ok(false);
    }
    let champs: Vec<String> = champs.iter().map(|c| (*c).to_owned()).collect();
    sqlx::query!(
        "INSERT INTO correction (cabinet_id, dossier_id, id, piece_id, tentative, ecriture_id, \
                                 tiers_id, journal_propose, journal_final, comptes_proposes, \
                                 comptes_finaux, tva_proposee, tva_finale, champs, auteur, \
                                 cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
        cabinet.uuid(),
        dossier.uuid(),
        Uuid::new_v4(),
        p.piece,
        p.tentative,
        p.ecriture,
        p.tiers,
        p.propose.journal,
        valide.journal,
        &p.propose.comptes,
        &valide.comptes,
        &p.propose.tva,
        &valide.tva,
        &champs,
        p.valideur,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(true)
}

/// Motif constant (aucune valeur) d'un abandon pour donnée invalide : colonne `abandon` de
/// `observation_proposition`, donnée de l'événement d'audit.
const MOTIF_DONNEE_INVALIDE: &str = "donnee_invalide";

/// Erreur **propre à une donnée** (violation de contrainte, de clé étrangère ou de CHECK : classe
/// SQLSTATE 23 ; valeur invalide : classe 22 ; donnée stockée illisible), seule tolérée par
/// l'observation. Toute autre erreur est **propagée** : refus de droit ou de RLS (`42501`, qui
/// masquerait une faille d'isolation), délai, interblocage, sérialisation, connexion, audit.
fn erreur_de_donnee(e: &ErreurBase) -> bool {
    match e {
        ErreurBase::Donnee(_) => true,
        ErreurBase::Sqlx(sqlx::Error::Database(d)) => d
            .code()
            .is_some_and(|c| c.starts_with("22") || c.starts_with("23")),
        _ => false,
    }
}

/// Pose un point de sauvegarde (`nom` constant : jamais une valeur externe).
async fn poser(tx: &mut TransactionTenant, nom: &'static str) -> Result<(), ErreurBase> {
    sqlx::query(sqlx::AssertSqlSafe(format!("SAVEPOINT {nom}")))
        .execute(tx.connexion())
        .await?;
    Ok(())
}

/// Libère le point de sauvegarde, après annulation des écritures depuis sa pose si `annuler`.
async fn clore(
    tx: &mut TransactionTenant,
    nom: &'static str,
    annuler: bool,
) -> Result<(), ErreurBase> {
    if annuler {
        sqlx::query(sqlx::AssertSqlSafe(format!("ROLLBACK TO SAVEPOINT {nom}")))
            .execute(tx.connexion())
            .await?;
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("RELEASE SAVEPOINT {nom}")))
        .execute(tx.connexion())
        .await?;
    Ok(())
}

/// Écarte les corrections d'un groupe qui ne peut fonder une règle (donnée invalide) : notées une
/// fois, elles ne sont plus relues.
async fn ecarter(
    tx: &mut TransactionTenant,
    corrections: &[Uuid],
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO correction_ecartee (cabinet_id, dossier_id, correction_id, motif, ecartee_le) \
         SELECT $1, $2, c, $3, $4 FROM unnest($5::uuid[]) AS c",
        cabinet.uuid(),
        dossier.uuid(),
        MOTIF_DONNEE_INVALIDE,
        instant,
        corrections,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Inscrit à l'audit chaîné l'abandon d'une observation : code constant, **aucune valeur**.
async fn auditer_abandon(
    tx: &mut TransactionTenant,
    genre: &str,
    id: Uuid,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (_, dossier) = tenant(tx)?;
    let invalide = || ErreurBase::Audit("événement d'abandon invalide");
    let evenement = Evenement::new(
        Acteur::Systeme,
        Symbole::parse("AbandonnerObservation").map_err(|_| invalide())?,
        RessourceAudit {
            genre: Symbole::parse(genre).map_err(|_| invalide())?,
            id: integrite::audit::Uuid::depuis_octets(*id.as_bytes()),
        },
    )
    .avec_donnee(
        Symbole::parse("motif").map_err(|_| invalide())?,
        Texte::parse(MOTIF_DONNEE_INVALIDE).map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?;
    inscrire(tx, PorteeAudit::Dossier(dossier), instant, evenement).await?;
    Ok(())
}

/// **Observe** les corrections du dossier du contexte et propose les règles qui en naissent.
/// Acteur « système » : voir le module. N'écrit ni écriture, ni brouillon, ni règle active.
///
/// **Erreurs tolérées** (points de sauvegarde, la transaction de l'appelant n'est pas perdue) :
/// seulement celles d'une **donnée** ([`erreur_de_donnee`]). Une proposition en défaut est notée
/// examinée avec le motif `donnee_invalide` (**non réessayée** : sinon une proposition défectueuse
/// bloquerait les suivantes à chaque passage), inscrite à l'audit (code constant) et journalisée
/// sans valeur. De même pour la proposition d'une règle : une erreur de donnée écarte le groupe de
/// corrections (`correction_ecartee`, une fois), avec la même inscription. La configuration (seuil
/// du paquet), les lectures et l'audit sont **hors** des points de sauvegarde. **Toute autre erreur
/// est propagée.**
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL autre qu'une erreur de donnée.
pub async fn observer(
    tx: &mut TransactionTenant,
    bornes: BornesObservation,
    instant: OffsetDateTime,
) -> Result<BilanObservation, ErreurBase> {
    tenant(tx)?;
    let comptes_tva = &donnees()?.comptes_tva;
    let mut bilan = BilanObservation::default();

    let a_voir = a_observer(tx, bornes.propositions).await?;
    let ids: Vec<Uuid> = a_voir.iter().map(|p| p.ecriture).collect();
    let lignes = lignes_validees(tx, &ids).await?;
    for p in &a_voir {
        poser(tx, "observation_proposition").await?;
        let vide = Vec::new();
        let l = lignes.get(&p.ecriture).unwrap_or(&vide);
        match observer_une(tx, p, l, comptes_tva, instant).await {
            Ok(corrigee) => {
                clore(tx, "observation_proposition", false).await?;
                bilan.examinees += 1;
                bilan.corrigees += usize::from(corrigee);
            }
            Err(e) if erreur_de_donnee(&e) => {
                clore(tx, "observation_proposition", true).await?;
                noter_observation(tx, p, false, Some(MOTIF_DONNEE_INVALIDE), instant).await?;
                auditer_abandon(tx, "piece", p.piece, instant).await?;
                tracing::error!(
                    motif = MOTIF_DONNEE_INVALIDE,
                    "proposition d'imputation non observable, abandonnée"
                );
                bilan.examinees += 1;
                bilan.abandonnees += 1;
            }
            Err(e) => return Err(e),
        }
    }

    bilan.regles_proposees = proposer_les_regles(tx, bornes, instant, &mut bilan).await?;
    bilan.regles_suspendues = suspendre_les_regles(tx, instant).await?;
    Ok(bilan)
}

/// Paramètres de la suspension : seuil en pourcent, fenêtre en jours, échantillon minimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParametresSuspension {
    seuil: u32,
    fenetre: u32,
    echantillon: u32,
}

/// Paramètres du dossier, sinon défauts du paquet (`parametres-ia.toml`) ; **aucune valeur en dur**.
/// Une valeur absente des deux est une erreur de configuration, propagée.
async fn parametres_suspension(
    tx: &mut TransactionTenant,
) -> Result<ParametresSuspension, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let l = sqlx::query!(
        "SELECT regle_seuil_suspension, regle_fenetre_suspension, regle_echantillon_suspension \
         FROM parametre_ia_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?;
    let d = donnees()?;
    let choisir = |dossier: Option<i32>, paquet: Option<u32>, nom: &'static str| match dossier {
        Some(n) => u32::try_from(n).map_err(|_| ErreurBase::Donnee(nom)),
        None => paquet.ok_or(ErreurBase::Donnee(nom)),
    };
    Ok(ParametresSuspension {
        seuil: choisir(
            l.as_ref().and_then(|l| l.regle_seuil_suspension),
            d.seuil_suspension,
            "seuil de suspension absent du paquet",
        )?,
        fenetre: choisir(
            l.as_ref().and_then(|l| l.regle_fenetre_suspension),
            d.fenetre_suspension,
            "fenêtre de suspension absente du paquet",
        )?,
        echantillon: choisir(
            l.as_ref().and_then(|l| l.regle_echantillon_suspension),
            d.echantillon_suspension,
            "échantillon de suspension absent du paquet",
        )?,
    })
}

/// **Suspend** les règles actives corrigées dans plus de `seuil` % de leurs applications sur la
/// fenêtre (spec §8.8), si elles ont au moins `echantillon` applications observées (plan C5 : une
/// correction sur une application ne fait pas 100 %). Acteur « système » : `modifie_par` reste NULL, donc
/// la règle ne revient que par une réactivation humaine (`0644`).
///
/// Applications d'une règle = propositions qui la citent (`proposition_ia.regle_id`) **et dont
/// l'observation est connue** (brouillon validé, `observation_proposition`, abandons exclus) ; fenêtre
/// = date de l'observation. Seules comptent celles faites **depuis la dernière activation** de la règle
/// (`modifie_le`) : après une réactivation humaine, les anciennes corrections ne la suspendent pas
/// aussitôt (choix Sigma). Rien de tout ceci n'est absorbé : une erreur de base est propagée.
///
/// Les propositions citent **toutes** la règle active au moment de leur écriture (déclencheur `0694`).
async fn suspendre_les_regles(
    tx: &mut TransactionTenant,
    instant: OffsetDateTime,
) -> Result<usize, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let p = parametres_suspension(tx).await?;
    let depuis = instant - time::Duration::days(i64::from(p.fenetre));
    let a_suspendre = sqlx::query!(
        r#"SELECT r.id,
                  count(*) AS "applications!",
                  count(*) FILTER (WHERE o.corrigee) AS "corrigees!"
             FROM regle_imputation r
             JOIN proposition_ia pi
               ON pi.cabinet_id = r.cabinet_id AND pi.dossier_id = r.dossier_id
              AND pi.regle_id = r.id
             JOIN observation_proposition o
               ON o.cabinet_id = pi.cabinet_id AND o.dossier_id = pi.dossier_id
              AND o.piece_id = pi.piece_id AND o.tentative = pi.tentative
            WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.etat = 'active'
              AND o.abandon IS NULL AND o.observee_le >= $3 AND pi.cree_le >= r.modifie_le
            GROUP BY r.id
           HAVING count(*) >= $4
              AND count(*) FILTER (WHERE o.corrigee) * 100 > $5 * count(*)
            ORDER BY r.id"#,
        cabinet.uuid(),
        dossier.uuid(),
        depuis,
        i64::from(p.echantillon),
        i64::from(p.seuil),
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut suspendues = 0;
    for r in &a_suspendre {
        let n = sqlx::query!(
            "UPDATE regle_imputation SET etat = 'suspendue', modifie_par = NULL, modifie_le = $4 \
             WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 AND etat = 'active'",
            cabinet.uuid(),
            dossier.uuid(),
            r.id,
            instant,
        )
        .execute(tx.connexion())
        .await?
        .rows_affected();
        if n == 1 {
            auditer_suspension(tx, dossier, r.id, r.applications, r.corrigees, instant).await?;
            suspendues += 1;
        }
    }
    if suspendues > 0 {
        // Même transaction : l'alerte n'existe que si la suspension est écrite ; une par dossier tant
        // qu'elle n'est pas traitée (index unique de `0695`).
        alerter(tx, SujetNotification::RegleSuspendue, None, None).await?;
    }
    Ok(suspendues)
}

/// Audit chaîné de la suspension : acteur système, **nombres seulement** (aucun critère, aucun tiers).
async fn auditer_suspension(
    tx: &mut TransactionTenant,
    dossier: IdDossier,
    regle: Uuid,
    applications: i64,
    corrigees: i64,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let invalide = || ErreurBase::Audit("événement de suspension invalide");
    let evenement = Evenement::new(
        Acteur::Systeme,
        Symbole::parse("SuspendreRegleApprise").map_err(|_| invalide())?,
        RessourceAudit {
            genre: Symbole::parse("regle_imputation").map_err(|_| invalide())?,
            id: integrite::audit::Uuid::depuis_octets(*regle.as_bytes()),
        },
    )
    .avec_donnee(
        Symbole::parse("applications").map_err(|_| invalide())?,
        Texte::parse(&applications.to_string()).map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?
    .avec_donnee(
        Symbole::parse("corrigees").map_err(|_| invalide())?,
        Texte::parse(&corrigees.to_string()).map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?;
    inscrire(tx, PorteeAudit::Dossier(dossier), instant, evenement).await?;
    Ok(())
}

/// Propose les règles qui naissent des corrections éligibles ; rend leur nombre.
async fn proposer_les_regles(
    tx: &mut TransactionTenant,
    bornes: BornesObservation,
    instant: OffsetDateTime,
    bilan: &mut BilanObservation,
) -> Result<usize, ErreurBase> {
    let mut proposees = 0;
    // Lectures et configuration (seuil du paquet, plafond, rang) : **hors** point de sauvegarde,
    // toute erreur est propagée (une configuration absente n'est pas une donnée de la proposition).
    let seuil = seuil(tx).await?;
    // Plafond de règles du dossier (comme la saisie) : au-delà, plus aucune proposition.
    let places = REGLES_MAX - nombre_de_regles(tx).await?;
    if places <= 0 {
        return Ok(0);
    }
    let libres = corrections_eligibles(tx, seuil, bornes.corrections).await?;
    let candidates: Vec<RegleAProposer> = regles_a_proposer(&libres, seuil)
        .into_iter()
        .take(usize::try_from(places).unwrap_or(0))
        .collect();
    let mut rang = rang_suivant(tx).await?;
    let mut deja = BTreeSet::new();
    for r in &candidates {
        if !deja.insert(r.cle.clone()) || regle_ouverte_identique(tx, &r.cle).await? {
            continue;
        }
        let Some(rg) = rang else {
            return Err(ErreurBase::Donnee("rang de règle épuisé"));
        };
        // Seules les écritures de la règle sont dans le point de sauvegarde : une erreur de
        // donnée écarte le groupe (une fois : il n'est plus éligible) ; l'audit, écrit hors du
        // point de sauvegarde, n'est jamais absorbé.
        poser(tx, "proposition_regle").await?;
        match ecrire_regle(tx, r, rg, instant).await {
            Ok(id) => {
                clore(tx, "proposition_regle", false).await?;
                let (_, dossier) = tenant(tx)?;
                auditer(
                    tx,
                    dossier,
                    id,
                    "ProposerRegleApprise",
                    r.corrections.len(),
                    instant,
                )
                .await?;
                rang = rg.checked_add(1).filter(|x| *x <= 100_000);
                proposees += 1;
            }
            Err(e) if erreur_de_donnee(&e) => {
                clore(tx, "proposition_regle", true).await?;
                ecarter(tx, &r.corrections, instant).await?;
                let premiere = r.corrections.first().copied().unwrap_or_else(Uuid::nil);
                auditer_abandon(tx, "correction", premiere, instant).await?;
                tracing::error!(
                    motif = MOTIF_DONNEE_INVALIDE,
                    "règle d'imputation non proposable, corrections écartées"
                );
                bilan.abandonnees += 1;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(proposees)
}
