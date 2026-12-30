//! Rejet humain d'une proposition de l'IA (L4, PR 16a-4 ; migration `0699` ; ADR 0039 amendement
//! de la PR 16a-4, ADR 0037 point 3).
//!
//! Tout se passe sous le **rôle applicatif**, dans la transaction du contexte de tenant du dossier :
//! **lecture** de la proposition (`proposition_ia`, écrite par `sigma_ia`, jamais modifiée ici) et
//! **ajout** du rejet, un seul par proposition. Chaque requête filtre par le cabinet **et** le
//! dossier du contexte, en plus de la RLS : une proposition d'un autre dossier est absente, comme
//! une proposition inexistante.

use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "rejet de proposition hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

/// La proposition de l'IA qui a produit un brouillon : sa pièce, sa tentative, et ce que
/// l'apprentissage (PR 17) relira par jointure (niveau, tiers, étage d'imputation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionDuBrouillon {
    /// Pièce proposée.
    pub piece: Uuid,
    /// Tentative de traitement qui l'a proposée.
    pub tentative: i32,
    /// Niveau de confiance inscrit à la création (`faible`, `moyen`, `eleve`).
    pub niveau: String,
    /// Tiers retenu par l'IA.
    pub tiers: Uuid,
    /// Étage d'imputation (`regle`, `historique`, `modele`).
    pub origine_imputation: String,
}

/// La proposition dont `brouillon` est le brouillon d'origine `ia` ; `None` si le brouillon n'est
/// pas une proposition de ce dossier (inconnu, d'un autre dossier, saisi par un humain).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn proposition_du_brouillon(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
) -> Result<Option<PropositionDuBrouillon>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT piece_id, tentative, niveau, tiers_id, origine_imputation FROM proposition_ia \
          WHERE cabinet_id = $1 AND dossier_id = $2 AND brouillon_id = $3",
        cabinet.uuid(),
        dossier.uuid(),
        brouillon,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|l| PropositionDuBrouillon {
        piece: l.piece_id,
        tentative: l.tentative,
        niveau: l.niveau,
        tiers: l.tiers_id,
        origine_imputation: l.origine_imputation,
    }))
}

/// Rejet déjà inscrit pour ce brouillon : son motif (rejeu d'une demande identique).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn motif_du_rejet(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
) -> Result<Option<String>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT motif FROM rejet_proposition \
          WHERE cabinet_id = $1 AND dossier_id = $2 AND brouillon_id = $3",
        cabinet.uuid(),
        dossier.uuid(),
        brouillon,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Inscrit le rejet de la proposition `proposition` (brouillon `brouillon`), au nom de
/// l'utilisateur du contexte. La clé étrangère composite refuse un brouillon qui n'est pas celui de
/// cette proposition ; la clé primaire, un second rejet.
///
/// # Errors
/// Hors du contexte d'un dossier, contrainte refusée, erreur de PostgreSQL.
pub async fn inscrire_rejet(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
    proposition: &PropositionDuBrouillon,
    motif: &str,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let par = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO rejet_proposition (cabinet_id, dossier_id, brouillon_id, piece_id, tentative, \
                                        motif, rejete_par, rejete_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        cabinet.uuid(),
        dossier.uuid(),
        brouillon,
        proposition.piece,
        proposition.tentative,
        motif,
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
