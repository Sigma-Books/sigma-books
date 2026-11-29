//! Prélèvements en base (L3-24, PR 14 de `docs/lots/L3.md` ; migrations `0596` et `0597` ; ADR
//! 0034 point 10) : paramétrages de prélèvement des règles de suggestion, propositions de
//! brouillon, leurs lignes de relevé et leurs contrôles.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet et le
//! dossier du contexte, en plus de la RLS. Toutes les tables sont en **ajout seul**. Les montants
//! passent en texte décimal exact (`NUMERIC` en base, jamais de flottant).

use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

fn contexte(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx.contexte().id_dossier().ok_or(ErreurBase::Donnee(
        "prélèvement hors du contexte d'un dossier",
    ))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

// --- Paramétrages de prélèvement des règles ----------------------------------------------------

/// Version d'un paramétrage de prélèvement, relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParametrageLu {
    /// Règle de suggestion.
    pub regle_id: Uuid,
    /// Version.
    pub version: i32,
    /// Actif.
    pub actif: bool,
    /// Définition JSON canonique.
    pub definition: String,
    /// SHA-256 de la définition.
    pub empreinte: Vec<u8>,
    /// Auteur.
    pub cree_par: Uuid,
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Nouvelle version d'un paramétrage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouveauParametrage<'a> {
    /// Règle de suggestion.
    pub regle_id: Uuid,
    /// Version.
    pub version: i32,
    /// Actif.
    pub actif: bool,
    /// Définition JSON canonique.
    pub definition: &'a str,
    /// SHA-256 de la définition.
    pub empreinte: &'a [u8; 32],
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Inscrit une version de paramétrage, par l'utilisateur du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (version déjà prise, règle absente).
pub async fn inserer_parametrage(
    tx: &mut TransactionTenant,
    p: &NouveauParametrage<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO regle_prelevement (cabinet_id, dossier_id, regle_id, version, actif, \
         definition, empreinte, cree_par, cree_le) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        cabinet,
        dossier,
        p.regle_id,
        p.version,
        p.actif,
        p.definition,
        p.empreinte.as_slice(),
        auteur,
        p.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Version `version` du paramétrage de la règle `regle` ; sans version, la dernière.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lire_parametrage(
    tx: &mut TransactionTenant,
    regle: Uuid,
    version: Option<i32>,
) -> Result<Option<ParametrageLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        ParametrageLu,
        "SELECT regle_id, version, actif, definition, empreinte, cree_par, cree_le \
         FROM regle_prelevement WHERE cabinet_id = $1 AND dossier_id = $2 AND regle_id = $3 \
           AND ($4::integer IS NULL OR version = $4) ORDER BY version DESC LIMIT 1",
        cabinet,
        dossier,
        regle,
        version,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Dernière version du paramétrage de chaque règle, par règle, `limite` au plus, après la règle
/// `apres` (curseur) ; actifs seulement si `actifs`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_parametrages(
    tx: &mut TransactionTenant,
    actifs: bool,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<ParametrageLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        ParametrageLu,
        r#"
        WITH derniere AS (
            SELECT DISTINCT ON (regle_id) regle_id, version, actif, definition, empreinte,
                   cree_par, cree_le
            FROM regle_prelevement WHERE cabinet_id = $1 AND dossier_id = $2
            ORDER BY regle_id, version DESC
        )
        SELECT d.regle_id AS "regle_id!", d.version AS "version!", d.actif AS "actif!",
               d.definition AS "definition!", d.empreinte AS "empreinte!",
               d.cree_par AS "cree_par!", d.cree_le AS "cree_le!"
        FROM derniere d
        WHERE (NOT $3 OR d.actif) AND ($4::uuid IS NULL OR d.regle_id > $4)
        ORDER BY d.regle_id
        LIMIT $5
        "#,
        cabinet,
        dossier,
        actifs,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

// --- Propositions -------------------------------------------------------------------------------

/// Ligne de relevé d'une opération proposée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneOperation {
    /// Ligne de relevé.
    pub ligne_releve: Uuid,
    /// `paiement`, `prelevement` ou `frais`.
    pub nature: &'static str,
    /// Code du prélèvement (ligne de prélèvement seulement).
    pub code: Option<String>,
}

/// Contrôle d'un prélèvement à inscrire (montants en texte décimal exact).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControleAInscrire {
    /// Code du prélèvement.
    pub code: String,
    /// `conforme`, `ecart`, `exonere` ou `non_calculable`.
    pub statut: &'static str,
    /// Motif d'un contrôle non calculable.
    pub motif: Option<&'static str>,
    /// Exonération déclarée et son sort (retenue ou non).
    pub exoneration: Option<(String, bool)>,
    /// Assiette.
    pub assiette: String,
    /// Montant attendu avant arrondi.
    pub attendu_avant_arrondi: Option<String>,
    /// Montant attendu à l'échelle de la devise de tenue.
    pub attendu: Option<String>,
    /// Montant lu sur le relevé.
    pub lu: String,
}

/// Nouvelle proposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleProposition<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Import des lignes.
    pub import: Uuid,
    /// Brouillon créé.
    pub brouillon: Uuid,
    /// Règle de suggestion et sa version.
    pub regle: (Uuid, i32),
    /// Version du paramétrage de prélèvement.
    pub parametrage_version: i32,
    /// Version des paramètres fiscaux de la date de l'opération.
    pub version_parametres: Option<&'a str>,
    /// Lignes de relevé de l'opération.
    pub lignes: &'a [LigneOperation],
    /// Contrôles.
    pub controles: &'a [ControleAInscrire],
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Inscrit une proposition, ses lignes et ses contrôles, par l'utilisateur du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn inserer_proposition(
    tx: &mut TransactionTenant,
    p: &NouvelleProposition<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO proposition_prelevement (cabinet_id, dossier_id, id, import_id, \
         brouillon_id, regle_id, regle_version, regle_prelevement_version, version_parametres, \
         cree_par, cree_le) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        cabinet,
        dossier,
        p.id,
        p.import,
        p.brouillon,
        p.regle.0,
        p.regle.1,
        p.parametrage_version,
        p.version_parametres,
        auteur,
        p.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    let lignes: Vec<Uuid> = p.lignes.iter().map(|l| l.ligne_releve).collect();
    let natures: Vec<String> = p.lignes.iter().map(|l| l.nature.to_owned()).collect();
    let codes: Vec<Option<String>> = p.lignes.iter().map(|l| l.code.clone()).collect();
    sqlx::query!(
        r#"
        INSERT INTO proposition_prelevement_ligne (cabinet_id, dossier_id, proposition_id,
            import_id, ligne_releve_id, nature, code)
        SELECT $1, $2, $3, $4, u.ligne, u.nature, u.code
        FROM UNNEST($5::uuid[], $6::text[], $7::text[]) AS u(ligne, nature, code)
        "#,
        cabinet,
        dossier,
        p.id,
        p.import,
        &lignes,
        &natures,
        &codes as &[Option<String>],
    )
    .execute(tx.connexion())
    .await?;
    for c in p.controles {
        sqlx::query!(
            "INSERT INTO proposition_prelevement_controle (cabinet_id, dossier_id, \
             proposition_id, code, statut, motif, exoneration, exoneration_retenue, assiette, \
             attendu_avant_arrondi, attendu, lu) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, \
             $9::text::numeric, $10::text::numeric, $11::text::numeric, $12::text::numeric)",
            cabinet,
            dossier,
            p.id,
            c.code,
            c.statut,
            c.motif,
            c.exoneration.as_ref().map(|(e, _)| e.as_str()),
            c.exoneration.as_ref().map(|(_, r)| *r),
            c.assiette,
            c.attendu_avant_arrondi.as_deref(),
            c.attendu.as_deref(),
            c.lu,
        )
        .execute(tx.connexion())
        .await?;
    }
    Ok(())
}

/// Proposition relue (en-tête).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionLue {
    /// Identifiant.
    pub id: Uuid,
    /// Import.
    pub import_id: Uuid,
    /// Brouillon.
    pub brouillon_id: Uuid,
    /// Règle de suggestion.
    pub regle_id: Uuid,
    /// Version de la règle.
    pub regle_version: i32,
    /// Version du paramétrage de prélèvement.
    pub regle_prelevement_version: i32,
    /// Version des paramètres fiscaux.
    pub version_parametres: Option<String>,
    /// Auteur.
    pub cree_par: Uuid,
    /// Instant.
    pub cree_le: OffsetDateTime,
    /// État du brouillon : `brouillon`, `validee` ou `abandonnee`.
    pub etat: String,
}

/// Propositions du dossier, plus récentes d'abord, d'un seul import si donné, `limite` au plus,
/// après la proposition `apres` (curseur).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_propositions(
    tx: &mut TransactionTenant,
    import: Option<Uuid>,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<PropositionLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        PropositionLue,
        r#"
        SELECT p.id, p.import_id, p.brouillon_id, p.regle_id, p.regle_version,
               p.regle_prelevement_version, p.version_parametres, p.cree_par, p.cree_le,
               (CASE WHEN EXISTS (SELECT 1 FROM ecriture_validee e
                                   WHERE e.cabinet_id = p.cabinet_id
                                     AND e.dossier_id = p.dossier_id
                                     AND e.id = p.brouillon_id) THEN 'validee'
                     WHEN EXISTS (SELECT 1 FROM brouillon b
                                   WHERE b.cabinet_id = p.cabinet_id
                                     AND b.dossier_id = p.dossier_id
                                     AND b.id = p.brouillon_id) THEN 'brouillon'
                     ELSE 'abandonnee' END) AS "etat!"
        FROM proposition_prelevement p
        WHERE p.cabinet_id = $1 AND p.dossier_id = $2
          AND ($3::uuid IS NULL OR p.import_id = $3)
          AND ($4::uuid IS NULL OR (p.cree_le, p.id) < (
              SELECT c.cree_le, c.id FROM proposition_prelevement c
              WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.id = $4))
        ORDER BY p.cree_le DESC, p.id DESC
        LIMIT $5
        "#,
        cabinet,
        dossier,
        import,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Ligne d'une proposition relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneDeProposition {
    /// Proposition.
    pub proposition_id: Uuid,
    /// Ligne de relevé.
    pub ligne_releve_id: Uuid,
    /// Ligne physique du fichier.
    pub ligne: i32,
    /// Nature.
    pub nature: String,
    /// Code du prélèvement.
    pub code: Option<String>,
    /// Montant de la ligne de relevé (texte décimal).
    pub montant: String,
}

/// Lignes des propositions `ids`, par proposition puis ligne du fichier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_des_propositions(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<LigneDeProposition>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        LigneDeProposition,
        r#"
        SELECT q.proposition_id, q.ligne_releve_id, l.ligne, q.nature, q.code,
               l.montant::text AS "montant!"
        FROM proposition_prelevement_ligne q
        JOIN ligne_releve l ON l.cabinet_id = q.cabinet_id AND l.dossier_id = q.dossier_id
                           AND l.id = q.ligne_releve_id
        WHERE q.cabinet_id = $1 AND q.dossier_id = $2 AND q.proposition_id = ANY($3::uuid[])
        ORDER BY q.proposition_id, l.ligne
        "#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Contrôle d'une proposition relu (montants en texte décimal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControleLu {
    /// Proposition.
    pub proposition_id: Uuid,
    /// Code du prélèvement.
    pub code: String,
    /// Statut.
    pub statut: String,
    /// Motif.
    pub motif: Option<String>,
    /// Exonération déclarée.
    pub exoneration: Option<String>,
    /// Exonération retenue.
    pub exoneration_retenue: Option<bool>,
    /// Assiette.
    pub assiette: String,
    /// Attendu avant arrondi.
    pub attendu_avant_arrondi: Option<String>,
    /// Attendu.
    pub attendu: Option<String>,
    /// Lu.
    pub lu: String,
}

/// Contrôles des propositions `ids`, par proposition puis code.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn controles_des_propositions(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<ControleLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        ControleLu,
        r#"
        SELECT proposition_id, code, statut, motif, exoneration, exoneration_retenue,
               assiette::text AS "assiette!",
               attendu_avant_arrondi::text AS attendu_avant_arrondi,
               attendu::text AS attendu, lu::text AS "lu!"
        FROM proposition_prelevement_controle
        WHERE cabinet_id = $1 AND dossier_id = $2 AND proposition_id = ANY($3::uuid[])
        ORDER BY proposition_id, code
        "#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}
