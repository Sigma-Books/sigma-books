//! Lectures et écritures du doublon logique (L4, PR 10 ; migrations `0630` à `0633` ; ADR 0040
//! points 2 à 5, ADR 0037 point 2).
//!
//! Tout se passe sous le rôle `sigma_ia`, dans la transaction du contexte de tenant du dossier :
//! **lecture** des extractions des **autres pièces du même dossier** dont le total est voisin de
//! celui de la pièce ; **ajout** d'une proposition de doublon. Aucune requête ne modifie ni ne
//! supprime : `sigma_ia` n'en a pas le droit (catalogue `acteur_ia.toml`). Niveau « requête » de
//! l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le dossier du contexte, en
//! plus de la RLS ; **aucune requête ne compare deux dossiers**, et le nombre ou la durée de la
//! réponse ne dépendent que du dossier (ADR 0040 point 4, F3.5).

use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};
use crate::doublon::DoublonPropose;

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c
        .id_dossier()
        .ok_or(ErreurBase::Donnee("doublon hors du contexte d'un dossier"))?;
    Ok((c.id_cabinet(), dossier))
}

/// Extraction d'une autre pièce du dossier, candidate à la comparaison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidat {
    /// Pièce du dossier.
    pub piece: Uuid,
    /// Code du type de document de sa dernière extraction.
    pub type_document: String,
    /// Sortie validée (JSON) : à **revalider** avant tout emploi.
    pub donnees: String,
    /// Tiers du dossier auquel sa proposition l'a rapprochée, s'il y en a une.
    pub tiers: Option<Uuid>,
}

/// Dernières extractions des **autres pièces non écartées du dossier du contexte**, du même type de
/// document (donc de mêmes nature et nature de pièce), de la devise de tenue (ou sans devise lue) et
/// dont la **partie entière** du total TTC est à moins d'une unité de celle de `total` (borne sûre pour
/// toute échelle de devise ; l'égalité à l'échelle de la devise est décidée ensuite par
/// `compta-core`). La requête passe par l'index `extraction_doublon` (`0632`). Au plus `limite` candidats, par identifiant de pièce.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn candidats_du_dossier(
    tx: &mut TransactionTenant,
    hors_piece: Uuid,
    type_document: &str,
    devise: &str,
    total: Decimal,
    limite: i64,
) -> Result<Vec<Candidat>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    // Partie entière du total, comparée sur une colonne entière : seule une comparaison *leakproof*
    // sert de condition d'index sous la sécurité par ligne (migration `0632`). Un total hors des
    // bornes de la colonne (`numeric(20, 8)`) n'a, par construction, aucun voisin.
    let Ok(unite) = i64::try_from(total.floor()) else {
        return Ok(Vec::new());
    };
    let lignes = sqlx::query!(
        r#"SELECT e.piece_id, e.type_document, e.donnees::text AS "donnees!", p.tiers_id AS "tiers_id?"
           FROM extraction e
           JOIN piece pc
             ON pc.cabinet_id = e.cabinet_id AND pc.dossier_id = e.dossier_id
            AND pc.id = e.piece_id
           LEFT JOIN proposition_ia p
             ON p.cabinet_id = e.cabinet_id AND p.dossier_id = e.dossier_id
            AND p.piece_id = e.piece_id AND p.tentative = e.tentative
           WHERE e.cabinet_id = $1 AND e.dossier_id = $2
             AND e.etape = 'extraction' AND e.piece_id <> $3
             AND e.type_document = $4
             AND e.total_unite BETWEEN ($5::bigint - 1) AND ($5::bigint + 1)
             AND (e.devise IS NULL OR e.devise = $6)
             AND pc.ecartee_le IS NULL
             AND e.tentative = (SELECT max(x.tentative) FROM extraction x
                                WHERE x.cabinet_id = e.cabinet_id AND x.dossier_id = e.dossier_id
                                  AND x.piece_id = e.piece_id AND x.etape = 'extraction')
           ORDER BY e.piece_id
           LIMIT $7"#,
        cabinet.uuid(),
        dossier.uuid(),
        hors_piece,
        type_document,
        unite,
        devise,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes
        .into_iter()
        .map(|l| Candidat {
            piece: l.piece_id,
            type_document: l.type_document,
            donnees: l.donnees,
            tiers: l.tiers_id,
        })
        .collect())
}

/// Inscrit un doublon proposé (ajout seul). Une paire déjà proposée pour la même couche (autre
/// tentative, autre ordre de traitement) n'ajoute rien : rend `false`.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_doublon(
    tx: &mut TransactionTenant,
    d: &DoublonPropose,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query!(
        "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
                                    proposition, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (cabinet_id, dossier_id, piece_a, piece_b, couche) DO NOTHING",
        cabinet.uuid(),
        dossier.uuid(),
        d.piece_a,
        d.piece_b,
        d.couche,
        d.motif,
        d.proposition,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}
