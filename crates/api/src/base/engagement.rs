//! Engagements ouverts et propositions de rapprochement en base (L4, PR 12b-2 ; migrations `0658` et
//! `0659` ; ADR 0037 point 2 ; spec §9.4).
//!
//! Sous le rôle `sigma_ia`, dans la transaction du contexte de tenant du dossier : **lecture** des
//! lignes de tiers **ouvertes** d'écritures validées (le résiduel est calculé comme celui de L3 :
//! montant moins les liens des lettrages non rompus), **ajout** de propositions
//! (`proposition_rapprochement`, ajout seul). Aucune requête ne modifie ni ne supprime, aucune
//! n'écrit un lettrage ni un pointage (règle absolue 6, C18) ; chacune filtre par le cabinet **et**
//! le dossier du contexte, en plus de la RLS.

use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};
use crate::engagement::{Criteres, ECART_POURCENT_PAR_DEFAUT, Engagement, JOURS_PAR_DEFAUT};

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "rapprochement hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet().uuid(), dossier.uuid()))
}

/// Nombre maximal de lignes d'engagement lues pour un mouvement (borne de lecture, choix Sigma : les
/// plus récentes d'abord ; au-delà, le tiers a plus de cinq cents lignes ouvertes et l'appariement est
/// de toute façon ambigu).
pub const ENGAGEMENTS_MAX: i64 = 500;

/// Critères du dossier : ses réglages (`0657`, `0659`), sinon les chiffres de la spec §9.4 et
/// **aucun frais** (aucun barème sourcé).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes, ou erreur de PostgreSQL.
pub async fn criteres_du_dossier(tx: &mut TransactionTenant) -> Result<Criteres, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let mut k = Criteres::default();
    let Some(l) = sqlx::query!(
        r#"SELECT engagement_fenetre_jours, engagement_ecart_pourcent::text AS ecart,
                  engagement_frais_montants::text[] AS frais, rapprochement_reference_min
             FROM parametre_ia_dossier WHERE cabinet_id = $1 AND dossier_id = $2"#,
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?
    else {
        return Ok(k);
    };
    let erreur = || ErreurBase::Donnee("réglage du rapprochement avec un engagement");
    k.jours = l
        .engagement_fenetre_jours
        .map_or(Ok(JOURS_PAR_DEFAUT), u32::try_from)
        .map_err(|_| erreur())?;
    k.ecart_pourcent = l
        .ecart
        .map_or(Ok(ECART_POURCENT_PAR_DEFAUT), |t| t.parse())
        .map_err(|_| erreur())?;
    k.frais = l
        .frais
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.parse::<Decimal>().map_err(|_| erreur()))
        .collect::<Result<_, _>>()?;
    if let Some(n) = l.rapprochement_reference_min {
        k.reference_min = usize::try_from(n).map_err(|_| erreur())?;
    }
    Ok(k)
}

/// Lignes ouvertes du `tiers` sur son `compte`, du **sens** `sens` (`debit` ou `credit`), en devise de
/// tenue (une ligne en devise étrangère n'est pas appariée : aucune table de cours, choix Sigma), les
/// plus récentes d'abord, [`ENGAGEMENTS_MAX`] au plus. Le résiduel est celui de L3 : le montant
/// moins les liens des lettrages non rompus qui citent la ligne. Les lignes d'un tiers **fusionné**
/// ailleurs (ADR 0031) ne sont pas lues : le rôle `sigma_ia` n'a pas accès à la vue `tiers_resolu`
/// (limite documentée, jamais une proposition erronée).
///
/// # Errors
/// Hors du contexte d'un dossier, montant stocké illisible, ou erreur de PostgreSQL.
pub async fn engagements_ouverts(
    tx: &mut TransactionTenant,
    tiers: Uuid,
    compte: &str,
    sens: &str,
) -> Result<Vec<Engagement>, ErreurBase> {
    lire(tx, tiers, Some(compte), sens, None).await
}

/// Lignes ouvertes du `tiers` des écritures **validées** dont la pièce de `facture` est la pièce
/// (principale ou complémentaire), du sens `sens`, en devise de tenue : la facture d'origine d'un
/// avoir (décision D4, lien au niveau de la pièce). Mêmes bornes et mêmes limites que
/// [`engagements_ouverts`]. Vide si la facture n'est pas encore validée.
///
/// # Errors
/// Hors du contexte d'un dossier, montant stocké illisible, ou erreur de PostgreSQL.
pub async fn engagements_de_facture(
    tx: &mut TransactionTenant,
    tiers: Uuid,
    facture: Uuid,
    sens: &str,
) -> Result<Vec<Engagement>, ErreurBase> {
    lire(tx, tiers, None, sens, Some(facture)).await
}

async fn lire(
    tx: &mut TransactionTenant,
    tiers: Uuid,
    compte: Option<&str>,
    sens: &str,
    piece: Option<Uuid>,
) -> Result<Vec<Engagement>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        r#"SELECT x.ecriture_id, x.position, x.numero, x.libelle, x.date_comptable,
                  x.residuel::text AS "residuel!"
             FROM (SELECT l.ecriture_id, l.position, e.numero, e.libelle, e.date_comptable, e.rang,
                          l.montant - COALESCE((
                              SELECT sum(k.montant) FROM lettrage_lien k
                               WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                 AND ((k.debit_ecriture_id = l.ecriture_id
                                       AND k.debit_position = l.position)
                                      OR (k.credit_ecriture_id = l.ecriture_id
                                          AND k.credit_position = l.position))
                                 AND NOT EXISTS (
                                     SELECT 1 FROM lettrage_rupture r
                                      WHERE r.cabinet_id = k.cabinet_id
                                        AND r.dossier_id = k.dossier_id
                                        AND r.lettrage_id = k.lettrage_id)), 0) AS residuel
                     FROM ecriture_validee_ligne l
                     JOIN ecriture_validee e
                       ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                      AND e.id = l.ecriture_id
                    WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.tiers_id = $3
                      AND ($4::text IS NULL OR l.compte_numero = $4)
                      AND l.sens = $5 AND l.devise IS NULL
                      AND ($6::uuid IS NULL OR EXISTS (
                              SELECT 1 FROM ecriture_validee_piece p
                               WHERE p.cabinet_id = l.cabinet_id AND p.dossier_id = l.dossier_id
                                 AND p.ecriture_id = l.ecriture_id AND p.piece_id = $6))) x
            WHERE x.residuel > 0
            ORDER BY x.rang DESC, x.position
            LIMIT $7"#,
        cabinet,
        dossier,
        tiers,
        compte,
        sens,
        piece,
        ENGAGEMENTS_MAX,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| {
        Ok(Engagement {
            ecriture: l.ecriture_id,
            position: l.position,
            numero: l.numero,
            libelle: l.libelle,
            date: l.date_comptable,
            residuel: l
                .residuel
                .parse()
                .map_err(|_| ErreurBase::Donnee("résiduel d'une ligne de tiers"))?,
        })
    })
    .collect()
}

/// Proposition à inscrire (une ligne de `proposition_rapprochement`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleProposition {
    /// Pièce (avis de virement ou avoir).
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// Rang de présentation, à partir de 1.
    pub rang: i16,
    /// `reglement` ou `avoir`.
    pub nature: &'static str,
    /// `certain`, `probable`, `possible` ou `a_justifier`.
    pub niveau: &'static str,
    /// Cible : écriture, position, critère et montant ; absente pour « à justifier ».
    pub cible: Option<Cible>,
    /// Brouillon du règlement (mouvement provisoire) ou de l'avoir.
    pub brouillon: Option<Uuid>,
    /// Instant.
    pub instant: OffsetDateTime,
}

/// Ligne d'engagement visée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cible {
    /// Écriture validée.
    pub ecriture: Uuid,
    /// Position de la ligne.
    pub position: i16,
    /// Critère (code stable).
    pub critere: &'static str,
    /// Montant à lettrer.
    pub montant: Decimal,
}

/// Inscrit une proposition (ajout seul ; la clé primaire interdit une seconde proposition de même rang
/// pour la même tentative : la reprise d'une étape déjà écrite échoue sans doublon).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_proposition(
    tx: &mut TransactionTenant,
    p: &NouvelleProposition,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO proposition_rapprochement (cabinet_id, dossier_id, piece_id, tentative, rang, \
                                                nature, niveau, critere, ecriture_id, position, \
                                                montant, brouillon_id, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::text::numeric, $12, $13)",
        cabinet,
        dossier,
        p.piece,
        p.tentative,
        p.rang,
        p.nature,
        p.niveau,
        p.cible.as_ref().map(|c| c.critere),
        p.cible.as_ref().map(|c| c.ecriture),
        p.cible.as_ref().map(|c| c.position),
        p.cible.as_ref().map(|c| c.montant.to_string()),
        p.brouillon,
        p.instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
