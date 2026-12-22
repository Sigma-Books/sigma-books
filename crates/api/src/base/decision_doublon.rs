//! Décision humaine sur un doublon proposé (L4, PR 10b ; migrations `0634` et `0635` ; ADR 0040
//! point 3 et son amendement du 2026-12-22).
//!
//! Tout se passe sous le **rôle applicatif**, dans la transaction du contexte de tenant du
//! dossier : **lecture** des propositions de `doublon_piece` (écrites par `sigma_ia`, jamais
//! modifiées ici) et **ajout** d'une décision, une seule par proposition. Niveau « requête » de
//! l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le dossier du contexte, en
//! plus de la RLS ; une proposition d'un autre dossier est donc absente, comme une proposition
//! inexistante (F3.5).

use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "décision de doublon hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

/// Ce qu'un humain décide d'une proposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Même document sous deux formes : l'autre pièce devient complémentaire de l'écriture au
    /// brouillard de la pièce conservée.
    Fusion,
    /// Deux documents d'un même mouvement : relation lue, aucune écriture modifiée.
    Lien,
    /// Pas un doublon : la paire n'est plus proposée.
    Distinct,
}

impl Decision {
    /// Valeur stable de la colonne et du corps des requêtes.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Fusion => "fusion",
            Self::Lien => "lien",
            Self::Distinct => "distinct",
        }
    }

    /// Lit la valeur stable.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        [Self::Fusion, Self::Lien, Self::Distinct]
            .into_iter()
            .find(|d| d.nom() == nom)
    }
}

/// Décision déjà prise sur une proposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionPrise {
    /// Valeur stable de la décision (`fusion`, `lien` ou `distinct`).
    pub decision: String,
    /// Pièce conservée d'une fusion.
    pub piece_conservee: Option<Uuid>,
    /// Effet : `brouillon_lie`, `ecriture_validee` ou `aucun` (jamais pour une fusion).
    pub effet: String,
    /// Brouillons où le lien est en place.
    pub brouillons: Vec<Uuid>,
    /// Auteur de la décision.
    pub decide_par: Uuid,
    /// Instant de la décision.
    pub decide_le: OffsetDateTime,
}

/// Proposition de doublon, avec sa décision s'il y en a une.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionDoublon {
    /// Première pièce de la paire (ordre canonique : `piece_a < piece_b`).
    pub piece_a: Uuid,
    /// Seconde pièce de la paire.
    pub piece_b: Uuid,
    /// Couche de détection (ADR 0040 point 1).
    pub couche: i16,
    /// Code stable du critère.
    pub motif: String,
    /// `fusion` ou `lien`.
    pub proposition: String,
    /// Instant de la proposition.
    pub cree_le: OffsetDateTime,
    /// Décision humaine.
    pub decision: Option<DecisionPrise>,
}

/// Ordre canonique d'une paire (celui de la contrainte `piece_a < piece_b`).
#[must_use]
pub fn paire_canonique(x: Uuid, y: Uuid) -> (Uuid, Uuid) {
    if x < y { (x, y) } else { (y, x) }
}

/// Construit une [`PropositionDoublon`] depuis les colonnes d'une ligne (`Result`).
macro_rules! construire {
    ($l:expr) => {{
        let l = $l;
        let decision = match (l.decision, l.effet, l.brouillons, l.decide_par, l.decide_le) {
            (Some(decision), Some(effet), Some(brouillons), Some(decide_par), Some(decide_le)) => {
                Ok(Some(DecisionPrise {
                    decision,
                    piece_conservee: l.piece_conservee,
                    effet,
                    brouillons,
                    decide_par,
                    decide_le,
                }))
            }
            (None, None, None, None, None) => Ok(None),
            _ => Err(ErreurBase::Donnee("décision de doublon incomplète")),
        };
        decision.map(|decision| PropositionDoublon {
            piece_a: l.piece_a,
            piece_b: l.piece_b,
            couche: l.couche,
            motif: l.motif,
            proposition: l.proposition,
            cree_le: l.cree_le,
            decision,
        })
    }};
}

/// Propositions de doublon **d'une pièce** du dossier du contexte (de l'un ou l'autre côté de la
/// paire), les plus anciennes d'abord, au plus `limite`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn propositions_de_la_piece(
    tx: &mut TransactionTenant,
    piece: Uuid,
    limite: i64,
) -> Result<Vec<PropositionDoublon>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lignes = sqlx::query!(
        "SELECT d.piece_a, d.piece_b, d.couche, d.motif, d.proposition, d.cree_le, \
                x.decision AS \"decision?\", x.piece_conservee AS \"piece_conservee?\", \
                x.effet AS \"effet?\", x.brouillons AS \"brouillons?\", \
                x.decide_par AS \"decide_par?\", x.decide_le AS \"decide_le?\" \
         FROM doublon_piece d \
         LEFT JOIN decision_doublon x ON x.cabinet_id = d.cabinet_id \
             AND x.dossier_id = d.dossier_id AND x.piece_a = d.piece_a \
             AND x.piece_b = d.piece_b AND x.couche = d.couche \
         WHERE d.cabinet_id = $1 AND d.dossier_id = $2 \
           AND (d.piece_a = $3 OR d.piece_b = $3) \
         ORDER BY d.cree_le, d.piece_a, d.piece_b, d.couche LIMIT $4",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    lignes.into_iter().map(|l| construire!(l)).collect()
}

/// Une proposition du dossier du contexte, par sa clé (paire **canonique** et couche).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_proposition(
    tx: &mut TransactionTenant,
    piece_a: Uuid,
    piece_b: Uuid,
    couche: i16,
) -> Result<Option<PropositionDoublon>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT d.piece_a, d.piece_b, d.couche, d.motif, d.proposition, d.cree_le, \
                x.decision AS \"decision?\", x.piece_conservee AS \"piece_conservee?\", \
                x.effet AS \"effet?\", x.brouillons AS \"brouillons?\", \
                x.decide_par AS \"decide_par?\", x.decide_le AS \"decide_le?\" \
         FROM doublon_piece d \
         LEFT JOIN decision_doublon x ON x.cabinet_id = d.cabinet_id \
             AND x.dossier_id = d.dossier_id AND x.piece_a = d.piece_a \
             AND x.piece_b = d.piece_b AND x.couche = d.couche \
         WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.piece_a = $3 \
           AND d.piece_b = $4 AND d.couche = $5",
        cabinet.uuid(),
        dossier.uuid(),
        piece_a,
        piece_b,
        couche,
    )
    .fetch_optional(tx.connexion())
    .await?;
    ligne.map(|l| construire!(l)).transpose()
}

/// Inscrit la décision (ajout seul) de l'utilisateur du contexte. `false` si la proposition a déjà
/// une décision : deux décisions simultanées sur la même paire, la seconde attend la première puis
/// n'ajoute rien (clé primaire de la paire et de la couche).
///
/// # Errors
/// Hors du contexte d'un dossier, proposition absente ou valeur refusée par PostgreSQL.
#[allow(clippy::too_many_arguments)]
pub async fn decider(
    tx: &mut TransactionTenant,
    piece_a: Uuid,
    piece_b: Uuid,
    couche: i16,
    decision: Decision,
    piece_conservee: Option<Uuid>,
    effet: &str,
    brouillons: &[Uuid],
    motif: &str,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    let n = sqlx::query!(
        "INSERT INTO decision_doublon (cabinet_id, dossier_id, piece_a, piece_b, couche, decision, \
                                       piece_conservee, effet, brouillons, motif, decide_par, \
                                       decide_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         ON CONFLICT (cabinet_id, dossier_id, piece_a, piece_b, couche) DO NOTHING",
        cabinet.uuid(),
        dossier.uuid(),
        piece_a,
        piece_b,
        couche,
        decision.nom(),
        piece_conservee,
        effet,
        brouillons,
        motif,
        auteur,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Vrai si la pièce a déjà été **absorbée** par une fusion décidée (elle était l'autre pièce d'une
/// fusion dont la pièce conservée est une autre) : elle ne peut plus être conservée, sinon la
/// fusion d'une pièce déjà fondue dans une autre produirait deux pièces principales d'un même
/// document. La fusion n'est pas transitive (ADR 0040, amendement de la PR 10b-1).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn deja_absorbee(tx: &mut TransactionTenant, piece: Uuid) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM decision_doublon \
                         WHERE cabinet_id = $1 AND dossier_id = $2 AND decision = 'fusion' \
                           AND piece_conservee <> $3 AND (piece_a = $3 OR piece_b = $3)) \
             AS \"existe!\"",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Brouillons du dossier dont la pièce est la pièce **principale**, par identifiant.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn brouillons_principaux(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT brouillon_id FROM brouillon_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND role = 'principale' \
         ORDER BY brouillon_id",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Vrai si la pièce est liée à une **écriture validée** du dossier : son lien est alors verrouillé
/// (ADR 0015) et la relation de doublon se lit sans rien modifier (C3).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn liee_a_une_ecriture_validee(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM ecriture_validee_piece \
                         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3) \
             AS \"existe!\"",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_one(tx.connexion())
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_paire_est_canonique_dans_les_deux_ordres() {
        let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(paire_canonique(x, y), (x, y));
        assert_eq!(paire_canonique(y, x), (x, y));
    }

    #[test]
    fn les_decisions_se_relisent() {
        for d in [Decision::Fusion, Decision::Lien, Decision::Distinct] {
            assert_eq!(Decision::depuis_nom(d.nom()), Some(d));
        }
        assert_eq!(Decision::depuis_nom("supprimer"), None);
    }
}
