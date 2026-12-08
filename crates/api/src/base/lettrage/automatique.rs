//! Lettrage automatique en base (L3-19, PR 9b de `docs/lots/L3.md` ; migration
//! `0530_regle_lettrage.sql` ; ADR 0032 point 7).
//!
//! Paramétrage du dossier (`regle_lettrage`, versionné en ajout seul) et lectures des lignes
//! **ouvertes** d'un compte (résiduel non nul) qu'examinent les propositions. Les règles sont
//! celles de `compta_core::lettrage` ; ce module ne fait que lire et écrire, filtré par le
//! cabinet et le dossier du contexte en plus de la RLS (ADR 0011).

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::super::brouillard::{DeviseStockee, decimal_canonique};

use super::super::{ErreurBase, TransactionTenant};
use super::{LigneLue, contexte};

// --- Paramétrage du dossier ---------------------------------------------------------------------

/// Version du paramétrage relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReglesLues {
    /// Numéro de version (à partir de 1).
    pub version: i32,
    /// Règle de combinaison active.
    pub combinaison: bool,
    /// Lignes au plus par combinaison.
    pub lignes_max: i16,
    /// Évaluations au plus par groupe et par règle.
    pub budget: i32,
    /// Application automatique autorisée.
    pub application_automatique: bool,
    /// Auteur de la version.
    pub cree_par: Uuid,
    /// Instant de la publication.
    pub cree_le: OffsetDateTime,
}

/// Dernière version du paramétrage du dossier du contexte, s'il y en a une.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn regles(tx: &mut TransactionTenant) -> Result<Option<ReglesLues>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        ReglesLues,
        "SELECT version, combinaison, lignes_max, budget, application_automatique, cree_par, \
                cree_le \
         FROM regle_lettrage WHERE cabinet_id = $1 AND dossier_id = $2 \
         ORDER BY version DESC LIMIT 1",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Version à publier ; l'auteur est l'utilisateur du contexte.
#[derive(Debug, Clone)]
pub struct NouvellesRegles {
    /// Numéro de version (dernière + 1).
    pub version: i32,
    /// Règle de combinaison active.
    pub combinaison: bool,
    /// Lignes au plus par combinaison.
    pub lignes_max: i16,
    /// Évaluations au plus par groupe et par règle.
    pub budget: i32,
    /// Application automatique autorisée.
    pub application_automatique: bool,
    /// Instant de la publication.
    pub cree_le: OffsetDateTime,
}

/// Publie une version du paramétrage (ajout seul).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (dont une version déjà prise).
pub async fn inserer_regles(
    tx: &mut TransactionTenant,
    n: &NouvellesRegles,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO regle_lettrage (cabinet_id, dossier_id, version, combinaison, lignes_max, \
         budget, application_automatique, cree_par, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        cabinet,
        dossier,
        n.version,
        n.combinaison,
        n.lignes_max,
        n.budget,
        n.application_automatique,
        auteur,
        n.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Prend la ligne du dossier du contexte `FOR SHARE` jusqu'à la fin de la transaction : la
/// publication d'un paramétrage (`FOR NO KEY UPDATE`, `pieces::base::verrouiller_dossier`) attend.
/// `false` si le dossier est absent.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn partager_dossier(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT id FROM dossier WHERE cabinet_id = $1 AND id = $2 FOR SHARE",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?
    .is_some())
}

/// Bornes (début, fin) des exercices clos du dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn exercices_clos(tx: &mut TransactionTenant) -> Result<Vec<(Date, Date)>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query!(
        "SELECT debut, fin FROM exercice \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND statut = 'cloture' ORDER BY debut",
        cabinet,
        dossier,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|e| (e.debut, e.fin))
    .collect())
}

// --- Lignes ouvertes d'un compte ----------------------------------------------------------------

/// Tiers (non résolus) des lignes **ouvertes** du compte `compte_id` (résiduel non nul : montant
/// supérieur à la somme des liens des lettrages non rompus du compte qui la citent), sans
/// doublon ; `None` pour les lignes sans tiers.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn tiers_ouverts(
    tx: &mut TransactionTenant,
    compte_id: Uuid,
) -> Result<Vec<Option<Uuid>>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"WITH imputes AS (
               SELECT x.ecriture_id, x.position, sum(x.montant) AS montant
                 FROM lettrage t
                 JOIN lettrage_lien k
                   ON k.cabinet_id = t.cabinet_id AND k.dossier_id = t.dossier_id
                  AND k.lettrage_id = t.id
                CROSS JOIN LATERAL (VALUES (k.debit_ecriture_id, k.debit_position, k.montant),
                                           (k.credit_ecriture_id, k.credit_position, k.montant))
                      AS x (ecriture_id, position, montant)
                WHERE t.cabinet_id = $1 AND t.dossier_id = $2 AND t.compte_id = $3
                  AND NOT EXISTS (SELECT 1 FROM lettrage_rupture r
                                   WHERE r.cabinet_id = t.cabinet_id
                                     AND r.dossier_id = t.dossier_id AND r.lettrage_id = t.id)
                GROUP BY x.ecriture_id, x.position)
           SELECT DISTINCT l.tiers_id
             FROM compte c
             JOIN ecriture_validee_ligne l
               ON l.cabinet_id = c.cabinet_id AND l.dossier_id = c.dossier_id
              AND l.compte_numero = c.numero
             LEFT JOIN imputes i ON i.ecriture_id = l.ecriture_id AND i.position = l.position
            WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.id = $3
              AND l.montant > COALESCE(i.montant, 0)"#,
        cabinet,
        dossier,
        compte_id,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Ligne ouverte : la ligne et le libellé de son écriture (référence de la règle 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneOuverte {
    /// Ligne validée.
    pub ligne: LigneLue,
    /// Libellé de l'écriture.
    pub libelle: String,
}

/// Lignes **ouvertes** du compte `compte_id` dont le tiers (non résolu) est l'un de `tiers`, ou
/// sans tiers si `sans_tiers`, par rang de chaîne puis position, au plus `limite`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_ouvertes(
    tx: &mut TransactionTenant,
    compte_id: Uuid,
    tiers: &[Uuid],
    sans_tiers: bool,
    limite: i64,
) -> Result<Vec<LigneOuverte>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lues = sqlx::query!(
        r#"WITH imputes AS (
               SELECT x.ecriture_id, x.position, sum(x.montant) AS montant
                 FROM lettrage t
                 JOIN lettrage_lien k
                   ON k.cabinet_id = t.cabinet_id AND k.dossier_id = t.dossier_id
                  AND k.lettrage_id = t.id
                CROSS JOIN LATERAL (VALUES (k.debit_ecriture_id, k.debit_position, k.montant),
                                           (k.credit_ecriture_id, k.credit_position, k.montant))
                      AS x (ecriture_id, position, montant)
                WHERE t.cabinet_id = $1 AND t.dossier_id = $2 AND t.compte_id = $3
                  AND NOT EXISTS (SELECT 1 FROM lettrage_rupture r
                                   WHERE r.cabinet_id = t.cabinet_id
                                     AND r.dossier_id = t.dossier_id AND r.lettrage_id = t.id)
                GROUP BY x.ecriture_id, x.position)
           SELECT l.ecriture_id, l.position, e.rang, e.numero, e.date_comptable,
                  c.id AS compte_id, l.compte_numero, l.sens, l.montant::text AS "montant!",
                  l.devise, l.montant_devise::text AS montant_devise, l.cours::text AS cours,
                  l.tiers_id, e.libelle
             FROM compte c
             JOIN ecriture_validee_ligne l
               ON l.cabinet_id = c.cabinet_id AND l.dossier_id = c.dossier_id
              AND l.compte_numero = c.numero
             JOIN ecriture_validee e
               ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
              AND e.id = l.ecriture_id
             LEFT JOIN imputes i ON i.ecriture_id = l.ecriture_id AND i.position = l.position
            WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.id = $3
              AND (l.tiers_id = ANY($4::uuid[]) OR ($5 AND l.tiers_id IS NULL))
              AND l.montant > COALESCE(i.montant, 0)
            ORDER BY e.rang, l.position
            LIMIT $6"#,
        cabinet,
        dossier,
        compte_id,
        tiers,
        sans_tiers,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues
        .into_iter()
        .map(|l| {
            let libelle = l.libelle;
            LigneOuverte {
                libelle,
                ligne: ligne_lue!(l),
            }
        })
        .collect())
}

// --- Comptes à parcourir (application par événements) --------------------------------------------

/// Comptes du dossier du contexte (identifiant, numéro), par numéro. L'appelant ne retient que les
/// comptes **lettrables** (données de `syscohada`, [`super::compte_lettrable`]) : le nombre de
/// comptes est celui du plan du dossier, jamais celui des lignes.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn comptes_du_dossier(
    tx: &mut TransactionTenant,
) -> Result<Vec<(Uuid, String)>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query!(
        "SELECT id, numero FROM compte WHERE cabinet_id = $1 AND dossier_id = $2 \
         ORDER BY numero",
        cabinet,
        dossier,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|c| (c.id, c.numero))
    .collect())
}
