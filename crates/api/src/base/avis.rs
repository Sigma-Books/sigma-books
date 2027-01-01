//! Avis de virement en base (L4, PR 12b-1 ; migrations `0655` à `0657` ; ADR 0037 point 2, ADR 0040
//! point 1, couche 3).
//!
//! Tout se passe sous le rôle `sigma_ia`, dans la transaction du contexte de tenant du dossier :
//! **lecture** du compte de trésorerie bancaire du dossier, des lignes de relevé **déjà importées**
//! (par un humain), de leur pièce et du compte collectif d'un tiers ; **ajout** d'un avis
//! (`avis_virement`, ajout seul ; les propositions de couche 3 passent par [`super::doublon`]). Aucune requête ne modifie ni ne supprime, aucune n'écrit un lettrage, un pointage ni une
//! ligne de relevé (règle absolue 6, catalogue `acteur_ia.toml`). Niveau « requête » de l'isolation
//! (ADR 0011) : chaque requête filtre par le cabinet **et** le dossier du contexte, en plus de la RLS.

use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};
use crate::avis::LigneCandidate;

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "avis de virement hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet().uuid(), dossier.uuid()))
}

/// Nombre maximal de lignes de relevé lues pour un avis (borne de lecture, choix Sigma : il faudrait
/// plus de cent lignes de même montant, de même sens et de dates voisines sur un compte pour
/// l'atteindre ; au-delà, l'appariement est de toute façon ambigu).
pub const LIGNES_MAX: i64 = 100;

/// Compte de trésorerie bancaire du dossier, tel que le mouvement provisoire le cite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TresorerieLue {
    /// Identifiant du compte de trésorerie.
    pub id: Uuid,
    /// Numéro du compte du plan.
    pub compte: String,
    /// Code du journal de trésorerie.
    pub journal: String,
    /// Identifiant du journal.
    pub journal_id: Uuid,
}

/// Comptes de trésorerie **bancaires non archivés** du dossier, dans l'ordre des identifiants. Un
/// avis de virement est un document bancaire : la caisse et les portefeuilles n'en reçoivent pas
/// (choix Sigma).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn tresoreries_bancaires(
    tx: &mut TransactionTenant,
) -> Result<Vec<TresorerieLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT t.id, c.numero, j.code, j.id AS journal_id \
         FROM compte_tresorerie t \
         JOIN compte c ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id \
                      AND c.id = t.compte_id \
         JOIN journal j ON j.cabinet_id = t.cabinet_id AND j.dossier_id = t.dossier_id \
                       AND j.id = t.journal_id \
         WHERE t.cabinet_id = $1 AND t.dossier_id = $2 AND t.type = 'banque' AND NOT t.archive \
           AND c.actif \
         ORDER BY t.id",
        cabinet,
        dossier,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| TresorerieLue {
        id: l.id,
        compte: l.numero,
        journal: l.code,
        journal_id: l.journal_id,
    })
    .collect())
}

/// Vrai si le compte du plan du dossier existe, est actif et est un compte **collectif** (compte de
/// tiers) : le mouvement provisoire n'est jamais proposé sur un compte que la validation refuserait.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn compte_collectif_actif(
    tx: &mut TransactionTenant,
    numero: &str,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM compte
               WHERE cabinet_id = $1 AND dossier_id = $2 AND numero = $3 AND actif AND collectif
           ) AS "existe!""#,
        cabinet,
        dossier,
        numero,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Lignes de relevé du compte de trésorerie, **au montant signé exact** et dans la fenêtre de dates,
/// avec la **pièce** de leur relevé : celle du dépôt lu par un profil (`releve_import` → `depot_releve`, CSV) ou, pour un import issu d'un relevé PDF ou image lu par l'IA (`0654`, sans dépôt), la pièce du relevé extrait (`extrait_piece_id`). Aucune
/// n'est « réclamée » : rien n'est lié avant la décision humaine. Au plus [`LIGNES_MAX`] ; l'ordre est celui de la date
/// puis de l'identifiant. La lecture ne dépend que du dossier du contexte (aucune comparaison entre
/// dossiers).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lignes_candidates(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    montant_signe: Decimal,
    du: Date,
    au: Date,
) -> Result<Vec<LigneCandidate>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "SELECT l.id, l.date, l.montant::text AS \"montant!\", l.libelle, l.reference, \
                COALESCE(d.piece_id, i.extrait_piece_id) AS \"piece_id!\" \
         FROM ligne_releve l \
         JOIN releve_import i ON i.cabinet_id = l.cabinet_id AND i.dossier_id = l.dossier_id \
                             AND i.id = l.import_id \
         LEFT JOIN depot_releve d ON d.cabinet_id = i.cabinet_id AND d.dossier_id = i.dossier_id \
                                 AND d.id = i.depot_id \
         WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.compte_tresorerie_id = $3 \
           AND l.montant = $4::text::numeric AND l.date BETWEEN $5 AND $6 \
         ORDER BY l.date, l.id LIMIT $7",
        cabinet,
        dossier,
        compte_tresorerie,
        montant_signe.to_string(),
        du,
        au,
        LIGNES_MAX,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| {
        Ok(LigneCandidate {
            id: l.id,
            date: l.date,
            montant: l
                .montant
                .parse()
                .map_err(|_| ErreurBase::Donnee("montant d'une ligne de relevé"))?,
            libelle: l.libelle,
            reference: l.reference,
            piece_releve: l.piece_id,
        })
    })
    .collect()
}

/// Réglages du rapprochement choisis par le dossier (`None` : défaut du code, choix Sigma).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReglagesRapprochement {
    /// Fenêtre de dates, en jours.
    pub fenetre_jours: Option<u32>,
    /// Longueur minimale d'une référence qui prouve, en caractères normalisés.
    pub reference_min: Option<usize>,
}

/// Réglages du rapprochement du dossier (écrits par `POST …/parametres-ia`, PR 17-2).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur négative, ou erreur de PostgreSQL.
pub async fn reglages_de_rapprochement(
    tx: &mut TransactionTenant,
) -> Result<ReglagesRapprochement, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let Some(l) = sqlx::query!(
        "SELECT rapprochement_fenetre_jours, rapprochement_reference_min \
         FROM parametre_ia_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?
    else {
        return Ok(ReglagesRapprochement::default());
    };
    let erreur = || ErreurBase::Donnee("réglage du rapprochement");
    Ok(ReglagesRapprochement {
        fenetre_jours: l
            .rapprochement_fenetre_jours
            .map(|n| u32::try_from(n).map_err(|_| erreur()))
            .transpose()?,
        reference_min: l
            .rapprochement_reference_min
            .map(|n| usize::try_from(n).map_err(|_| erreur()))
            .transpose()?,
    })
}

/// Issue d'un avis, telle que stockée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueAvis {
    /// Au moins une ligne de relevé déjà importée semble décrire le mouvement : aucune écriture ; le
    /// rapprochement est proposé en couche 3 (`doublon_piece`), la décision est humaine.
    LienPropose {
        /// Force des propositions (`reference` ou `montant_date`).
        force: &'static str,
    },
    /// Aucune ligne : mouvement provisoire, brouillon d'origine `ia`.
    Provisoire {
        /// Brouillon proposé.
        brouillon: Uuid,
    },
}

/// Avis à inscrire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelAvis {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// `emis` ou `recu`.
    pub sens: &'static str,
    /// Date de l'avis.
    pub date: Date,
    /// Montant strictement positif.
    pub montant: Decimal,
    /// Devise (celle de tenue du dossier : toute autre est refusée avant).
    pub devise: String,
    /// Référence lue (donnée non fiable).
    pub reference: Option<String>,
    /// Motif lu (donnée non fiable).
    pub motif: Option<String>,
    /// Tiers reconnu.
    pub tiers: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie: Uuid,
    /// Issue.
    pub issue: IssueAvis,
    /// Instant.
    pub instant: OffsetDateTime,
}

/// Inscrit un avis (ajout seul ; la clé primaire interdit un second avis pour la même tentative : la
/// reprise d'une étape déjà écrite échoue sans doublon, l'état de la pièce en garde l'ordre).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_avis(tx: &mut TransactionTenant, a: &NouvelAvis) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let (suite, force, brouillon) = match &a.issue {
        IssueAvis::LienPropose { force } => ("lien_propose", Some(*force), None),
        IssueAvis::Provisoire { brouillon } => ("mouvement_provisoire", None, Some(*brouillon)),
    };
    sqlx::query!(
        "INSERT INTO avis_virement (cabinet_id, dossier_id, piece_id, tentative, sens, date, \
                                    montant, devise, reference, motif, tiers_id, \
                                    compte_tresorerie_id, suite, force_rapprochement, \
                                    brouillon_id, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7::text::numeric, $8, $9, $10, $11, $12, $13, $14, \
                 $15, $16)",
        cabinet,
        dossier,
        a.piece,
        a.tentative,
        a.sens,
        a.date,
        a.montant.to_string(),
        a.devise,
        a.reference,
        a.motif,
        a.tiers,
        a.compte_tresorerie,
        suite,
        force,
        brouillon,
        a.instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
