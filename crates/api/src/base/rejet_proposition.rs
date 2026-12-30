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

/// La proposition dont `brouillon` est le brouillon d'origine `ia` **encore au brouillard** ; `None`
/// si le brouillon n'est pas une proposition de ce dossier (inconnu, d'un autre dossier, **saisi
/// par un humain**). `brouillon_id` de `proposition_ia` n'a pas de clé étrangère (écrit par
/// `sigma_ia`, `0625`) : une proposition qui désignerait un brouillon humain ne le rend jamais
/// rejetable, d'où la jointure sur `brouillon.origine = 'ia'`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn proposition_du_brouillon(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
) -> Result<Option<PropositionDuBrouillon>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT p.piece_id, p.tentative, p.niveau, p.tiers_id, p.origine_imputation \
           FROM proposition_ia p \
           JOIN brouillon b ON b.cabinet_id = p.cabinet_id AND b.dossier_id = p.dossier_id \
                           AND b.id = p.brouillon_id \
          WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.brouillon_id = $3 \
            AND b.origine = 'ia'",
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

/// La proposition dont le brouillon **n'existe plus** (supprimé par la route de suppression, qui ne
/// change pas l'état de la pièce) **sans être devenu une écriture validée** : la pièce reste
/// `proposee` et ne se libère que par le rejet. `None` : aucune proposition de ce dossier pour cet
/// identifiant, brouillon encore présent, ou brouillon validé, **ou pièce déjà justifiée par une écriture validée** (même une autre) : une
/// écriture validée est définitive (règle absolue 5), sa pièce reste justifiée, rien à rejeter.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn proposition_sans_brouillon(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
) -> Result<Option<PropositionDuBrouillon>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT p.piece_id, p.tentative, p.niveau, p.tiers_id, p.origine_imputation \
           FROM proposition_ia p \
          WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.brouillon_id = $3 \
            AND NOT EXISTS (SELECT 1 FROM brouillon b WHERE b.cabinet_id = p.cabinet_id \
                              AND b.dossier_id = p.dossier_id AND b.id = p.brouillon_id) \
            AND NOT EXISTS (SELECT 1 FROM ecriture_validee e WHERE e.cabinet_id = p.cabinet_id \
                              AND e.dossier_id = p.dossier_id AND e.id = p.brouillon_id) \
            AND NOT EXISTS (SELECT 1 FROM ecriture_validee_piece v WHERE v.cabinet_id = p.cabinet_id \
                              AND v.dossier_id = p.dossier_id AND v.piece_id = p.piece_id)",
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

/// La pièce justifie-t-elle déjà une écriture validée ? Alors le rejet ne la libère pas (règle
/// absolue 5 : la pièce d'une écriture validée reste justifiée, jamais retraitée).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn piece_justifiee(tx: &mut TransactionTenant, piece: Uuid) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM ecriture_validee_piece
                           WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3) AS "oui!""#,
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Rejet déjà inscrit pour ce brouillon : la pièce libérée et le motif (rejeu).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejetInscrit {
    /// Pièce libérée par le rejet.
    pub piece: Uuid,
    /// Motif saisi par l'humain.
    pub motif: String,
}

/// Rejet déjà inscrit pour ce brouillon (rejeu d'une demande).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn rejet_du_brouillon(
    tx: &mut TransactionTenant,
    brouillon: Uuid,
) -> Result<Option<RejetInscrit>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT piece_id, motif FROM rejet_proposition \
          WHERE cabinet_id = $1 AND dossier_id = $2 AND brouillon_id = $3",
        cabinet.uuid(),
        dossier.uuid(),
        brouillon,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|l| RejetInscrit {
        piece: l.piece_id,
        motif: l.motif,
    }))
}

/// Inscrit le rejet de la proposition `proposition` (brouillon `brouillon`), au nom de
/// l'utilisateur du contexte. La clé étrangère composite refuse un brouillon qui n'est pas celui de
/// cette proposition ; la clé primaire, un second rejet. **À inscrire avant** la transition de la
/// pièce : le déclencheur de `traitement_piece` exige ce rejet pour le code `rejetee` (`0699`).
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
