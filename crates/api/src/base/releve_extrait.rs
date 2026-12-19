//! Relevé lu sur un PDF ou une image, en attente de revue, en base (L4, PR 12a ; migrations
//! `0650_releve_extrait.sql` à `0652` ; ADR 0037 point 2, ADR 0034 points 5 et 7).
//!
//! Deux tables de dossier **en ajout seul**, écrites sous le rôle `sigma_ia` dans la transaction de
//! l'étape `proposition` : l'en-tête (`releve_extrait`) et ses lignes (`releve_extrait_ligne`).
//! Donnée **dérivée** de l'extraction, sans effet comptable (règle absolue 6) : elle ne devient une
//! `ligne_releve` que par l'import humain (PR 12a-2). Montants et soldes passent en texte décimal
//! exact (`NUMERIC` en base, jamais un flottant, règle absolue 2).
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte, en plus de la RLS. Aucun nom de fichier ni contenu brut de la pièce (F2.11).

use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

/// Ligne à inscrire : un mouvement lu. Un champ absent ou illisible reste vide et son alerte le dit
/// (`date_manquante`, `montant_manquant`) ; rien n'est inventé (spec §8.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleLigneReleve {
    /// Date d'opération.
    pub date: Option<Date>,
    /// Date de valeur.
    pub date_valeur: Option<Date>,
    /// Libellé, donnée non fiable (IA15).
    pub libelle: Option<String>,
    /// Montant **signé** : positif = entrée d'argent (ADR 0034 point 5).
    pub montant: Option<Decimal>,
    /// Solde après le mouvement.
    pub solde: Option<Decimal>,
    /// Alertes du code, dans l'ordre `date_manquante`, `montant_manquant`.
    pub alertes: Vec<&'static str>,
}

/// Relevé à inscrire : en-tête et lignes, dans l'ordre du document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouveauReleveExtrait {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// `releve_bancaire` ou `releve_mobile_money`.
    pub type_document: &'static str,
    /// Établissement ou opérateur lu.
    pub etablissement: Option<String>,
    /// Numéro de compte ou de portefeuille lu.
    pub numero_compte: Option<String>,
    /// Début de la période.
    pub periode_debut: Option<Date>,
    /// Fin de la période.
    pub periode_fin: Option<Date>,
    /// Solde initial.
    pub solde_initial: Option<Decimal>,
    /// Solde final.
    pub solde_final: Option<Decimal>,
    /// Devise lue.
    pub devise: Option<String>,
    /// `reussi` ou `non_applicable` (recalculé par le code, jamais repris du modèle).
    pub controle_solde: &'static str,
    /// Lignes.
    pub lignes: Vec<NouvelleLigneReleve>,
    /// Instant.
    pub instant: OffsetDateTime,
}

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "relevé extrait hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet().uuid(), dossier.uuid()))
}

fn texte(d: Option<Decimal>) -> Option<String> {
    d.map(|d| d.to_string())
}

/// Inscrit l'en-tête puis les lignes, en une seule instruction chacun, dans la transaction de
/// l'appelant (sous le verrou de la pièce : l'unicité de `(pièce, tentative)` n'est qu'une barrière
/// de dernier recours).
///
/// # Errors
/// Hors du contexte d'un dossier, nombre de lignes hors bornes, valeur hors des bornes de la table
/// ou erreur de PostgreSQL.
pub async fn inserer_releve_extrait(
    tx: &mut TransactionTenant,
    r: &NouveauReleveExtrait,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let nombre = i32::try_from(r.lignes.len())
        .map_err(|_| ErreurBase::Donnee("relevé extrait : nombre de lignes"))?;
    sqlx::query!(
        "INSERT INTO releve_extrait (cabinet_id, dossier_id, piece_id, tentative, type_document, \
                                     etablissement, numero_compte, periode_debut, periode_fin, \
                                     solde_initial, solde_final, devise, controle_solde, \
                                     nombre_lignes, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::text::numeric, $11::text::numeric, \
                 $12, $13, $14, $15)",
        cabinet,
        dossier,
        r.piece,
        r.tentative,
        r.type_document,
        r.etablissement,
        r.numero_compte,
        r.periode_debut,
        r.periode_fin,
        texte(r.solde_initial),
        texte(r.solde_final),
        r.devise,
        r.controle_solde,
        nombre,
        r.instant,
    )
    .execute(tx.connexion())
    .await?;
    let rangs: Vec<i32> = (1..=nombre).collect();
    let dates: Vec<Option<Date>> = r.lignes.iter().map(|l| l.date).collect();
    let valeurs: Vec<Option<Date>> = r.lignes.iter().map(|l| l.date_valeur).collect();
    let libelles: Vec<Option<String>> = r.lignes.iter().map(|l| l.libelle.clone()).collect();
    let montants: Vec<Option<String>> = r.lignes.iter().map(|l| texte(l.montant)).collect();
    let soldes: Vec<Option<String>> = r.lignes.iter().map(|l| texte(l.solde)).collect();
    let alertes: Vec<String> = r.lignes.iter().map(|l| l.alertes.join(",")).collect();
    sqlx::query!(
        r#"
        INSERT INTO releve_extrait_ligne (cabinet_id, dossier_id, piece_id, tentative, rang, date,
            date_valeur, libelle, montant, solde, alertes)
        SELECT $1, $2, $3, $4, u.rang, u.date, u.date_valeur, u.libelle, u.montant::numeric,
               u.solde::numeric, COALESCE(string_to_array(NULLIF(u.alertes, ''), ','), '{}')
        FROM UNNEST($5::int4[], $6::date[], $7::date[], $8::text[], $9::text[], $10::text[],
                    $11::text[])
             AS u(rang, date, date_valeur, libelle, montant, solde, alertes)
        "#,
        cabinet,
        dossier,
        r.piece,
        r.tentative,
        &rangs,
        &dates as &[Option<Date>],
        &valeurs as &[Option<Date>],
        &libelles as &[Option<String>],
        &montants as &[Option<String>],
        &soldes as &[Option<String>],
        &alertes,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

// --- Revue humaine (L4, PR 12a-2) ---------------------------------------------------------------

/// En-tête d'un relevé extrait, relu (la dernière tentative d'une pièce). Les montants passent en
/// texte décimal exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnteteLu {
    /// Pièce (PDF ou image).
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// `releve_bancaire` ou `releve_mobile_money`.
    pub type_document: String,
    /// Établissement lu.
    pub etablissement: Option<String>,
    /// Numéro de compte lu.
    pub numero_compte: Option<String>,
    /// Début de la période.
    pub periode_debut: Option<Date>,
    /// Fin de la période.
    pub periode_fin: Option<Date>,
    /// Solde initial.
    pub solde_initial: Option<String>,
    /// Solde final.
    pub solde_final: Option<String>,
    /// Devise lue.
    pub devise: Option<String>,
    /// `reussi`, `echec` ou `non_applicable`.
    pub controle_solde: String,
    /// Écart du contrôle en échec.
    pub ecart_solde: Option<String>,
    /// Nombre de lignes.
    pub nombre_lignes: i32,
    /// Instant de la lecture.
    pub cree_le: OffsetDateTime,
    /// Version du relevé : incrémentée à chaque correction (l'import cite celle qu'il a relue).
    pub version: i32,
    /// Dernier relecteur.
    pub revu_par: Option<Uuid>,
    /// Instant de la dernière revue.
    pub revu_le: Option<OffsetDateTime>,
    /// Premier import qui a lu ce relevé : il est alors figé.
    pub import_id: Option<Uuid>,
}

macro_rules! entetes {
    ($filtre:tt, $($arg:expr),* $(,)?) => {
        sqlx::query_as!(
            EnteteLu,
            r#"SELECT e.piece_id AS piece, e.tentative, e.type_document, e.etablissement,
                      e.numero_compte, e.periode_debut, e.periode_fin,
                      e.solde_initial::text AS solde_initial, e.solde_final::text AS solde_final,
                      e.devise, e.controle_solde, e.ecart_solde::text AS ecart_solde,
                      e.nombre_lignes, e.cree_le, e.version, e.revu_par, e.revu_le,
                      (SELECT i.id FROM releve_import i
                        WHERE i.cabinet_id = e.cabinet_id AND i.dossier_id = e.dossier_id
                          AND i.extrait_piece_id = e.piece_id AND i.extrait_tentative = e.tentative
                        ORDER BY i.rang LIMIT 1) AS import_id
               FROM releve_extrait e
               WHERE e.cabinet_id = $1 AND e.dossier_id = $2
                 AND e.tentative = (SELECT max(m.tentative) FROM releve_extrait m
                                     WHERE m.cabinet_id = e.cabinet_id
                                       AND m.dossier_id = e.dossier_id
                                       AND m.piece_id = e.piece_id) "#
                + $filtre,
            $($arg),*
        )
    };
}

/// Relevés extraits du dossier (dernière tentative de chaque pièce), les plus récents d'abord,
/// `limite` au plus, après la pièce `apres` (curseur).
///
/// # Errors
/// Hors du contexte d'un dossier, erreur de PostgreSQL.
pub async fn lister_extraits(
    tx: &mut TransactionTenant,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<EnteteLu>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(entetes!(
        "AND ($3::uuid IS NULL OR (e.cree_le, e.piece_id) < (
             SELECT c.cree_le, c.piece_id FROM releve_extrait c
             WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.piece_id = $3
               AND c.tentative = e.tentative))
         ORDER BY e.cree_le DESC, e.piece_id DESC LIMIT $4",
        cabinet,
        dossier,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Relevé extrait de la pièce `piece` (dernière tentative), si le dossier en a un.
///
/// # Errors
/// Hors du contexte d'un dossier, erreur de PostgreSQL.
pub async fn lire_extrait(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<Option<EnteteLu>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(entetes!("AND e.piece_id = $3", cabinet, dossier, piece)
        .fetch_optional(tx.connexion())
        .await?)
}

/// Comme [`lire_extrait`], en **verrouillant** l'en-tête (`FOR UPDATE`) pour la durée de la
/// transaction : une correction et un import du même relevé se suivent (choix Sigma ; verrou pris
/// après celui de la pièce et avant celui du compteur de pointage, dans l'ordre de l'ADR 0032).
///
/// # Errors
/// Hors du contexte d'un dossier, erreur de PostgreSQL.
pub async fn verrouiller_extrait(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<Option<EnteteLu>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let Some(tentative) = sqlx::query_scalar!(
        "SELECT tentative FROM releve_extrait \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 \
         ORDER BY tentative DESC LIMIT 1 FOR UPDATE",
        cabinet,
        dossier,
        piece,
    )
    .fetch_optional(tx.connexion())
    .await?
    else {
        return Ok(None);
    };
    Ok(entetes!(
        "AND e.piece_id = $3 AND e.tentative = $4",
        cabinet,
        dossier,
        piece,
        tentative
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Ligne d'un relevé extrait, relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneExtraiteLue {
    /// Rang dans le document (à partir de 1).
    pub rang: i32,
    /// Date d'opération.
    pub date: Option<Date>,
    /// Date de valeur.
    pub date_valeur: Option<Date>,
    /// Libellé.
    pub libelle: Option<String>,
    /// Montant signé, texte décimal exact.
    pub montant: Option<String>,
    /// Solde après le mouvement.
    pub solde: Option<String>,
    /// Alertes (`date_manquante`, `montant_manquant`).
    pub alertes: Vec<String>,
}

/// Lignes d'une tentative, dans l'ordre du document, `limite` au plus après le rang `apres`.
///
/// # Errors
/// Hors du contexte d'un dossier, erreur de PostgreSQL.
pub async fn lignes_extraites(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
    apres: i32,
    limite: i64,
) -> Result<Vec<LigneExtraiteLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_as!(
        LigneExtraiteLue,
        r#"SELECT rang, date, date_valeur, libelle, montant::text AS montant,
                  solde::text AS solde, alertes
           FROM releve_extrait_ligne
           WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4
             AND rang > $5
           ORDER BY rang LIMIT $6"#,
        cabinet,
        dossier,
        piece,
        tentative,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// En-tête **après** correction : toutes les colonnes que la revue peut écrire, le contrôle du solde
/// et son écart étant recalculés par le code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnteteCorrige {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative.
    pub tentative: i32,
    /// Établissement.
    pub etablissement: Option<String>,
    /// Numéro de compte.
    pub numero_compte: Option<String>,
    /// Début de la période.
    pub periode_debut: Option<Date>,
    /// Fin de la période.
    pub periode_fin: Option<Date>,
    /// Solde initial.
    pub solde_initial: Option<Decimal>,
    /// Solde final.
    pub solde_final: Option<Decimal>,
    /// Devise.
    pub devise: Option<String>,
    /// `reussi`, `echec` ou `non_applicable`.
    pub controle_solde: &'static str,
    /// Écart en cas d'échec.
    pub ecart_solde: Option<Decimal>,
    /// Relecteur.
    pub revu_par: Uuid,
    /// Instant de la revue.
    pub revu_le: OffsetDateTime,
}

/// Écrit l'en-tête corrigé (sous le verrou de [`verrouiller_extrait`]).
///
/// # Errors
/// Hors du contexte d'un dossier, relevé déjà importé (déclencheur de gel), valeur hors des bornes
/// de la table, ou erreur de PostgreSQL.
pub async fn ecrire_entete(
    tx: &mut TransactionTenant,
    e: &EnteteCorrige,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "UPDATE releve_extrait SET etablissement = $5, numero_compte = $6, periode_debut = $7, \
                periode_fin = $8, solde_initial = $9::text::numeric, \
                solde_final = $10::text::numeric, devise = $11, controle_solde = $12, \
                ecart_solde = $13::text::numeric, revu_par = $14, revu_le = $15, \
                version = version + 1 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4",
        cabinet,
        dossier,
        e.piece,
        e.tentative,
        e.etablissement,
        e.numero_compte,
        e.periode_debut,
        e.periode_fin,
        texte(e.solde_initial),
        texte(e.solde_final),
        e.devise,
        e.controle_solde,
        texte(e.ecart_solde),
        e.revu_par,
        e.revu_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Ligne **après** correction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneCorrigee {
    /// Rang (clé, jamais modifié).
    pub rang: i32,
    /// Ligne, valeurs et alertes recalculées.
    pub ligne: NouvelleLigneReleve,
}

/// Écrit les lignes corrigées (sous le verrou de [`verrouiller_extrait`]).
///
/// # Errors
/// Hors du contexte d'un dossier, relevé déjà importé, valeur hors des bornes de la table, ou
/// erreur de PostgreSQL.
pub async fn ecrire_lignes(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
    lignes: &[LigneCorrigee],
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let rangs: Vec<i32> = lignes.iter().map(|l| l.rang).collect();
    let dates: Vec<Option<Date>> = lignes.iter().map(|l| l.ligne.date).collect();
    let valeurs: Vec<Option<Date>> = lignes.iter().map(|l| l.ligne.date_valeur).collect();
    let libelles: Vec<Option<String>> = lignes.iter().map(|l| l.ligne.libelle.clone()).collect();
    let montants: Vec<Option<String>> = lignes.iter().map(|l| texte(l.ligne.montant)).collect();
    let soldes: Vec<Option<String>> = lignes.iter().map(|l| texte(l.ligne.solde)).collect();
    let alertes: Vec<String> = lignes.iter().map(|l| l.ligne.alertes.join(",")).collect();
    sqlx::query!(
        r#"
        UPDATE releve_extrait_ligne l
           SET date = u.date, date_valeur = u.date_valeur, libelle = u.libelle,
               montant = u.montant::numeric, solde = u.solde::numeric,
               alertes = COALESCE(string_to_array(NULLIF(u.alertes, ''), ','), '{}')
          FROM UNNEST($5::int4[], $6::date[], $7::date[], $8::text[], $9::text[], $10::text[],
                      $11::text[])
               AS u(rang, date, date_valeur, libelle, montant, solde, alertes)
         WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.piece_id = $3 AND l.tentative = $4
           AND l.rang = u.rang
        "#,
        cabinet,
        dossier,
        piece,
        tentative,
        &rangs,
        &dates as &[Option<Date>],
        &valeurs as &[Option<Date>],
        &libelles as &[Option<String>],
        &montants as &[Option<String>],
        &soldes as &[Option<String>],
        &alertes,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Toutes les lignes d'une tentative (import : le relevé entier est relu sous le verrou).
///
/// # Errors
/// Hors du contexte d'un dossier, erreur de PostgreSQL.
pub async fn toutes_les_lignes(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Vec<LigneExtraiteLue>, ErreurBase> {
    lignes_extraites(tx, piece, tentative, 0, i64::from(i32::MAX)).await
}
