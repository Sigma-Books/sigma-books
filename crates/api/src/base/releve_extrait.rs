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
    /// `reussi`, `echec` ou `non_applicable` (recalculé par le code, jamais repris du modèle).
    pub controle_solde: &'static str,
    /// Écart du contrôle en échec : solde final lu moins (solde initial lu + mouvements lus).
    pub ecart_solde: Option<Decimal>,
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
                                     ecart_solde, nombre_lignes, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::text::numeric, $11::text::numeric, \
                 $12, $13, $14::text::numeric, $15, $16)",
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
        texte(r.ecart_solde),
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
