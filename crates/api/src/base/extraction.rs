//! Classification et extraction d'une pièce en base (L4, PR 8 ; migration `0621_extraction.sql` ;
//! ADR 0039 points 1, 2 et 5, ADR 0038 point 2).
//!
//! La table `extraction` est de **dossier**, en **ajout seul**, écrite sous le rôle `sigma_ia` : une
//! ligne par `(pièce, tentative, étape)`, donc une étape rejouée n'en ajoute pas une seconde (la
//! violation d'unicité est rendue comme « déjà écrite », jamais comme une erreur). Elle ne contient
//! que la sortie du modèle **après validation par schéma** (`ia::validation`), des codes stables et
//! deux montants `NUMERIC` ; aucun nom de fichier ni texte hors schéma (F2.11).
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte, en plus de la RLS.
//!
//! Les `NUMERIC` et le `jsonb` passent par du texte (le crate n'active ni la fonctionnalité
//! décimale ni la fonctionnalité JSON de `sqlx`) : jamais un flottant (règle absolue 2).

use std::str::FromStr;

use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "extraction hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

/// Ce que le pipeline lit du dossier : pays, devise de tenue et son nombre de décimales (données
/// du dossier, jamais une valeur de pays codée ici).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DossierPourExtraction {
    /// Pays du dossier (ISO 3166-1 alpha-2).
    pub pays: String,
    /// Devise de tenue.
    pub devise_tenue: String,
    /// Décimales de la devise de tenue.
    pub decimales_tenue: i16,
}

/// Pays et devise de tenue du dossier du contexte ; `None` si le dossier n'est pas visible.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_dossier(
    tx: &mut TransactionTenant,
) -> Result<Option<DossierPourExtraction>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT pays, devise_tenue, decimales_tenue FROM dossier \
         WHERE cabinet_id = $1 AND id = $2",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| DossierPourExtraction {
        pays: l.pays,
        devise_tenue: l.devise_tenue,
        decimales_tenue: l.decimales_tenue,
    }))
}

/// Exercices **ouverts** du dossier du contexte, `(début, fin)` bornes incluses.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn exercices_ouverts(
    tx: &mut TransactionTenant,
) -> Result<Vec<(time::Date, time::Date)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT debut, fin FROM exercice \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND statut = 'ouvert' ORDER BY debut",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| (l.debut, l.fin))
    .collect())
}

/// Page rasterisée d'une pièce à soumettre au modèle (clé, taille et empreinte attendues).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageADeposer {
    /// Numéro de page, à partir de 1.
    pub page: i32,
    /// Clé de l'objet dans le compartiment des dérivés.
    pub cle: String,
    /// Taille inscrite, en octets.
    pub taille: i32,
    /// SHA-256 inscrit du PNG.
    pub empreinte: Vec<u8>,
}

/// Pages non purgées de la tentative `tentative`, par numéro de page.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn pages_de_la_tentative(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Vec<PageADeposer>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT page, cle_objet, taille, empreinte FROM derive_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4 \
           AND purgee_le IS NULL ORDER BY page",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        tentative,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| PageADeposer {
        page: l.page,
        cle: l.cle_objet,
        taille: l.taille,
        empreinte: l.empreinte,
    })
    .collect())
}

/// Un brouillon d'origine IA lié à la pièce existe déjà (idempotence de la proposition, ADR 0039
/// point 2 : « aucun brouillon d'origine `ia` lié à cette pièce »).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn brouillon_ia_existe(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM brouillon_piece bp
               JOIN brouillon b ON b.cabinet_id = bp.cabinet_id AND b.dossier_id = bp.dossier_id
                               AND b.id = bp.brouillon_id
               WHERE bp.cabinet_id = $1 AND bp.dossier_id = $2 AND bp.piece_id = $3
                 AND b.origine = 'ia'
           ) AS "existe!""#,
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Origine d'une ligne : fournisseur et modèle (noms logiques), consigne et schéma employés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    /// Fournisseur (nom logique).
    pub fournisseur: String,
    /// Modèle (nom logique).
    pub modele: String,
    /// Nom de la consigne versionnée.
    pub prompt_nom: String,
    /// Version de la consigne.
    pub prompt_version: u32,
    /// Version du schéma de sortie.
    pub schema_version: u32,
}

/// Classification à inscrire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleClassification {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// Code du type de document (liste fermée de la table).
    pub type_document: &'static str,
    /// Qualité annoncée par le modèle : `lisible`, `illisible` ou `incomplet`.
    pub qualite: &'static str,
    /// Provenance.
    pub provenance: Provenance,
    /// Instant.
    pub instant: OffsetDateTime,
}

/// Extraction à inscrire : la sortie validée, ses contrôles et ses alertes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleExtraction {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// Code du type de document.
    pub type_document: &'static str,
    /// Sortie du modèle **déjà validée**, JSON (texte).
    pub donnees: String,
    /// Total TTC lu, s'il y en a un.
    pub total_ttc: Option<Decimal>,
    /// Devise du document, si elle a été lue.
    pub devise: Option<String>,
    /// Alertes calculées par le code (`code` ou `code:chemin`).
    pub alertes: Vec<String>,
    /// Contrôles déterministes (`code:issue`).
    pub controles: Vec<String>,
    /// Provenance.
    pub provenance: Provenance,
    /// Instant.
    pub instant: OffsetDateTime,
}

fn entier(n: u32) -> Result<i32, ErreurBase> {
    i32::try_from(n).map_err(|_| ErreurBase::Donnee("extraction : nombre"))
}

/// Une violation d'unicité (`23505`) : la ligne est déjà écrite.
fn deja_ecrite(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|c| c == "23505")
}

/// Inscrit la classification d'une tentative. `false` si elle l'est déjà (reprise idempotente :
/// rien n'est ajouté). Une violation d'unicité abandonne la transaction de PostgreSQL : l'appelant
/// l'annule ; pour éviter cela, il teste d'abord [`lire_classification`] sous le verrou de la pièce.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_classification(
    tx: &mut TransactionTenant,
    c: &NouvelleClassification,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let r = sqlx::query!(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
                                 type_document, qualite, fournisseur, modele, prompt_nom, \
                                 prompt_version, schema_version, cree_le) \
         VALUES ($1, $2, $3, $4, 'classification', $5, $6, $7, $8, $9, $10, $11, $12)",
        cabinet.uuid(),
        dossier.uuid(),
        c.piece,
        c.tentative,
        c.type_document,
        c.qualite,
        c.provenance.fournisseur,
        c.provenance.modele,
        c.provenance.prompt_nom,
        entier(c.provenance.prompt_version)?,
        entier(c.provenance.schema_version)?,
        c.instant,
    )
    .execute(tx.connexion())
    .await;
    match r {
        Ok(_) => Ok(true),
        Err(e) if deja_ecrite(&e) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Inscrit l'extraction d'une tentative. `false` si elle l'est déjà.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_extraction(
    tx: &mut TransactionTenant,
    e: &NouvelleExtraction,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let total = e.total_ttc.map(|d| d.to_string());
    let r = sqlx::query!(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
                                 type_document, donnees, total_ttc, devise, alertes, controles, \
                                 fournisseur, modele, prompt_nom, prompt_version, \
                                 schema_version, cree_le) \
         VALUES ($1, $2, $3, $4, 'extraction', $5, $6::text::jsonb, $7::text::numeric, $8, $9, \
                 $10, $11, $12, $13, $14, $15, $16)",
        cabinet.uuid(),
        dossier.uuid(),
        e.piece,
        e.tentative,
        e.type_document,
        e.donnees,
        total,
        e.devise,
        &e.alertes,
        &e.controles,
        e.provenance.fournisseur,
        e.provenance.modele,
        e.provenance.prompt_nom,
        entier(e.provenance.prompt_version)?,
        entier(e.provenance.schema_version)?,
        e.instant,
    )
    .execute(tx.connexion())
    .await;
    match r {
        Ok(_) => Ok(true),
        Err(err) if deja_ecrite(&err) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

/// Classification relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassificationLue {
    /// Code du type de document.
    pub type_document: String,
    /// Qualité annoncée.
    pub qualite: String,
}

/// Classification d'une tentative, si elle existe.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_classification(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Option<ClassificationLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT type_document, qualite FROM extraction \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4 \
           AND etape = 'classification'",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        tentative,
    )
    .fetch_optional(tx.connexion())
    .await?;
    ligne
        .map(|l| {
            Ok(ClassificationLue {
                type_document: l.type_document,
                qualite: l
                    .qualite
                    .ok_or(ErreurBase::Donnee("classification sans qualité"))?,
            })
        })
        .transpose()
}

/// Extraction relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionLue {
    /// Code du type de document.
    pub type_document: String,
    /// Sortie validée, JSON (texte) : à **revalider** avant tout emploi.
    pub donnees: String,
    /// Total TTC lu.
    pub total_ttc: Option<Decimal>,
    /// Devise lue.
    pub devise: Option<String>,
    /// Alertes du code.
    pub alertes: Vec<String>,
    /// Contrôles (`code:issue`).
    pub controles: Vec<String>,
}

/// Extraction d'une tentative, si elle existe.
///
/// # Errors
/// Hors du contexte d'un dossier, montant illisible, ou erreur de PostgreSQL.
pub async fn lire_extraction(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Option<ExtractionLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        r#"SELECT type_document, donnees::text AS "donnees!", total_ttc::text AS total_ttc,
                  devise, alertes, controles
           FROM extraction
           WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4
             AND etape = 'extraction'"#,
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        tentative,
    )
    .fetch_optional(tx.connexion())
    .await?;
    ligne
        .map(|l| {
            Ok(ExtractionLue {
                type_document: l.type_document,
                donnees: l.donnees,
                total_ttc: l
                    .total_ttc
                    .map(|t| Decimal::from_str(&t))
                    .transpose()
                    .map_err(|_| ErreurBase::Donnee("total illisible"))?,
                devise: l.devise,
                alertes: l.alertes,
                controles: l.controles,
            })
        })
        .transpose()
}

/// Historique des transitions d'une pièce du dossier du contexte (route d'état) : rang, tentative,
/// état, code, instant, du plus ancien au plus récent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    /// Rang (1, 2, 3…).
    pub rang: i32,
    /// Tentative.
    pub tentative: i32,
    /// État.
    pub etat: String,
    /// Code stable (`manuelle`, `quarantaine`, `refusee`).
    pub code: Option<String>,
    /// Instant de la transition.
    pub cree_le: OffsetDateTime,
}

/// Transitions d'une pièce, au plus `limite`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn historique(
    tx: &mut TransactionTenant,
    piece: Uuid,
    limite: i64,
) -> Result<Vec<Transition>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT rang, tentative, etat, code, cree_le FROM traitement_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 \
         ORDER BY rang LIMIT $4",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| Transition {
        rang: l.rang,
        tentative: l.tentative,
        etat: l.etat,
        code: l.code,
        cree_le: l.cree_le,
    })
    .collect())
}
