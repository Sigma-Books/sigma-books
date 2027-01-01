//! Paramètres IA du dossier, lecture et écriture de la route d'administration (L4, PR 17-2 ;
//! ADR 0036 point 2, amendement de la PR 17-2 ; migrations `0610`, `0627`, `0633`, `0643`, `0657`,
//! `0659`, `0695`, `0701`).
//!
//! Une ligne par dossier ; une ligne absente vaut « IA désactivée, aucun réglage » (version 0). Chaque
//! colonne de réglage est facultative : `NULL` = pas de réglage du dossier, donc la valeur du paquet de
//! données (`parametres-ia.toml`) ou le comportement documenté de la fonction. Les bornes de chaque
//! paramètre sont les `CHECK` de la table : l'écriture les lit dans l'erreur de la base
//! ([`Ecriture::Refusee`]), sans les dupliquer. **Jamais** de `42501` absorbé : seuls `23514` et
//! `22003` deviennent un refus de valeur.
//!
//! Écriture sous le verrou de la ligne ([`verrouiller`]) ; la route compare la version, écrit, et
//! inscrit l'ancienne et la nouvelle valeur à l'audit.

use std::str::FromStr;

use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

/// Réglages IA d'un dossier (les colonnes que la route lit et écrit ; pas la politique de
/// localisation des colonnes `fournisseurs`… : elles en font partie, un dossier ne peut que la
/// restreindre).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reglages {
    /// Interrupteur du dossier (faux par défaut).
    pub ia_active: bool,
    /// Fournisseurs permis (`None` : pas de restriction).
    pub fournisseurs: Option<Vec<String>>,
    /// Régions permises.
    pub regions: Option<Vec<String>>,
    /// Étapes permises.
    pub etapes: Option<Vec<String>>,
    /// Classes de données permises.
    pub classes: Option<Vec<String>>,
    /// Seuil de l'alerte d'immobilisation probable (devise de tenue).
    pub seuil_immobilisation: Option<Decimal>,
    /// Exemples d'historique envoyés au modèle.
    pub exemples_historique_max: Option<i32>,
    /// Contrôle d'anomalie de montant : comparables au moins.
    pub montant_comparables_min: Option<i32>,
    /// Contrôle d'anomalie de montant : écarts-types.
    pub montant_ecarts_types: Option<Decimal>,
    /// Contrôle d'anomalie de montant : fenêtre au plus.
    pub montant_fenetre_max: Option<i32>,
    /// Fenêtre de dates du doublon logique (jours).
    pub doublon_fenetre_jours: Option<i32>,
    /// Rapprochement avis-relevé : écart de dates (jours).
    pub rapprochement_fenetre_jours: Option<i32>,
    /// Rapprochement avis-relevé : longueur minimale de la référence.
    pub rapprochement_reference_min: Option<i32>,
    /// Rapprochement engagement : écart de dates (jours).
    pub engagement_fenetre_jours: Option<i32>,
    /// Rapprochement engagement : écart de montant (pour cent).
    pub engagement_ecart_pourcent: Option<Decimal>,
    /// Rapprochement engagement : montants fixes de frais d'opérateur.
    pub engagement_frais_montants: Option<Vec<Decimal>>,
    /// Corrections identiques avant qu'une règle soit proposée.
    pub corrections_avant_regle: Option<i32>,
    /// Suspension d'une règle : part d'applications corrigées (pour cent).
    pub regle_seuil_suspension: Option<i32>,
    /// Suspension d'une règle : fenêtre (jours).
    pub regle_fenetre_suspension: Option<i32>,
    /// Suspension d'une règle : applications minimales.
    pub regle_echantillon_suspension: Option<i32>,
}

/// Réglages tels que stockés : avec leur version et leur dernier auteur.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReglagesLus {
    /// Version (0 : ligne absente).
    pub version: i32,
    /// Les réglages.
    pub reglages: Reglages,
    /// Dernier auteur (`None` : ligne absente).
    pub modifie_par: Option<Uuid>,
    /// Dernière modification.
    pub modifie_le: Option<OffsetDateTime>,
}

fn decimal(texte: &str) -> Result<Decimal, ErreurBase> {
    Decimal::from_str(texte).map_err(|_| ErreurBase::Donnee("paramètre décimal illisible"))
}

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "paramètres IA hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet().uuid(), dossier.uuid()))
}

/// Verrouille la ligne du dossier (`FOR UPDATE` ; sans effet si elle n'existe pas encore) puis
/// rend ses réglages : deux écritures simultanées se suivent, la seconde relit la version de la
/// première (la relecture, une instruction après le verrou, voit la version validée). Ligne absente :
/// version 0.
///
/// # Errors
/// Hors du contexte d'un dossier, donnée illisible, ou erreur de PostgreSQL.
pub async fn verrouiller(tx: &mut TransactionTenant) -> Result<ReglagesLus, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "SELECT 1 AS un FROM parametre_ia_dossier \
         WHERE cabinet_id = $1 AND dossier_id = $2 FOR UPDATE",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?;
    lire(tx).await
}

/// Réglages du dossier du contexte (lecture, sans verrou).
///
/// # Errors
/// Hors du contexte d'un dossier, donnée illisible, ou erreur de PostgreSQL.
pub async fn lire(tx: &mut TransactionTenant) -> Result<ReglagesLus, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let Some(l) = sqlx::query!(
        r#"SELECT version, ia_active, fournisseurs, regions, etapes, classes,
                  seuil_immobilisation::text AS seuil, exemples_historique_max,
                  montant_comparables_min, montant_ecarts_types::text AS ecarts,
                  montant_fenetre_max, doublon_fenetre_jours, rapprochement_fenetre_jours,
                  rapprochement_reference_min, engagement_fenetre_jours,
                  engagement_ecart_pourcent::text AS ecart,
                  engagement_frais_montants::text[] AS frais, corrections_avant_regle,
                  regle_seuil_suspension, regle_fenetre_suspension,
                  regle_echantillon_suspension, modifie_par, modifie_le
             FROM parametre_ia_dossier WHERE cabinet_id = $1 AND dossier_id = $2"#,
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?
    else {
        return Ok(ReglagesLus::default());
    };
    let frais = l
        .frais
        .map(|v| v.iter().map(|t| decimal(t)).collect::<Result<Vec<_>, _>>())
        .transpose()?;
    Ok(ReglagesLus {
        version: l.version,
        reglages: Reglages {
            ia_active: l.ia_active,
            fournisseurs: l.fournisseurs,
            regions: l.regions,
            etapes: l.etapes,
            classes: l.classes,
            seuil_immobilisation: l.seuil.as_deref().map(decimal).transpose()?,
            exemples_historique_max: l.exemples_historique_max,
            montant_comparables_min: l.montant_comparables_min,
            montant_ecarts_types: l.ecarts.as_deref().map(decimal).transpose()?,
            montant_fenetre_max: l.montant_fenetre_max,
            doublon_fenetre_jours: l.doublon_fenetre_jours,
            rapprochement_fenetre_jours: l.rapprochement_fenetre_jours,
            rapprochement_reference_min: l.rapprochement_reference_min,
            engagement_fenetre_jours: l.engagement_fenetre_jours,
            engagement_ecart_pourcent: l.ecart.as_deref().map(decimal).transpose()?,
            engagement_frais_montants: frais,
            corrections_avant_regle: l.corrections_avant_regle,
            regle_seuil_suspension: l.regle_seuil_suspension,
            regle_fenetre_suspension: l.regle_fenetre_suspension,
            regle_echantillon_suspension: l.regle_echantillon_suspension,
        },
        modifie_par: Some(l.modifie_par),
        modifie_le: Some(l.modifie_le),
    })
}

/// Issue d'une écriture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ecriture {
    /// Écrite : nouvelle version.
    Ecrite(i32),
    /// La version attendue n'est plus celle de la ligne (ou la ligne a été créée entre-temps).
    Perimee,
    /// Valeur refusée par la base : nom de la contrainte violée (`None` : valeur hors de la plage
    /// d'une colonne numérique). La transaction est perdue : l'appelant rend l'erreur.
    Refusee(Option<String>),
}

/// Écrit les réglages sous le verrou de [`verrouiller`] : crée la ligne si `attendue` vaut 0 (version 1),
/// sinon la met à jour si sa version est `attendue` (nouvelle version : `attendue + 1`). L'`INSERT` du
/// rôle applicatif est limité aux colonnes de `0610` (`0693`) : la création pose l'interrupteur et les
/// restrictions, puis le même `UPDATE` écrit toutes les colonnes.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL autre qu'une valeur refusée (dont `42501`,
/// jamais absorbé).
pub async fn ecrire(
    tx: &mut TransactionTenant,
    r: &Reglages,
    attendue: i32,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<Ecriture, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let nouvelle = if attendue == 0 {
        let cree = sqlx::query!(
            "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, ia_active, modifie_par, \
                                               modifie_le) \
             VALUES ($1, $2, false, $3, $4) ON CONFLICT (cabinet_id, dossier_id) DO NOTHING",
            cabinet,
            dossier,
            par,
            instant,
        )
        .execute(tx.connexion())
        .await?
        .rows_affected();
        if cree == 0 {
            return Ok(Ecriture::Perimee);
        }
        1
    } else {
        attendue
            .checked_add(1)
            .ok_or(ErreurBase::Donnee("version"))?
    };
    // Version de la ligne au moment de l'UPDATE : 1 à la création, `attendue` sinon.
    let courante = attendue.max(1);
    let frais: Option<Vec<String>> = r
        .engagement_frais_montants
        .as_ref()
        .map(|v| v.iter().map(ToString::to_string).collect());
    let resultat = sqlx::query!(
        "UPDATE parametre_ia_dossier SET ia_active = $3, fournisseurs = $4, regions = $5, \
                etapes = $6, classes = $7, seuil_immobilisation = $8::text::numeric, \
                exemples_historique_max = $9, montant_comparables_min = $10, \
                montant_ecarts_types = $11::text::numeric, montant_fenetre_max = $12, \
                doublon_fenetre_jours = $13, rapprochement_fenetre_jours = $14, \
                rapprochement_reference_min = $15, engagement_fenetre_jours = $16, \
                engagement_ecart_pourcent = $17::text::numeric, \
                engagement_frais_montants = $18::text[]::numeric[], \
                corrections_avant_regle = $19, regle_seuil_suspension = $20, \
                regle_fenetre_suspension = $21, regle_echantillon_suspension = $22, \
                modifie_par = $23, modifie_le = $24, version = $25 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND version = $26",
        cabinet,
        dossier,
        r.ia_active,
        r.fournisseurs.as_deref(),
        r.regions.as_deref(),
        r.etapes.as_deref(),
        r.classes.as_deref(),
        r.seuil_immobilisation.map(|d| d.to_string()),
        r.exemples_historique_max,
        r.montant_comparables_min,
        r.montant_ecarts_types.map(|d| d.to_string()),
        r.montant_fenetre_max,
        r.doublon_fenetre_jours,
        r.rapprochement_fenetre_jours,
        r.rapprochement_reference_min,
        r.engagement_fenetre_jours,
        r.engagement_ecart_pourcent.map(|d| d.to_string()),
        frais.as_deref(),
        r.corrections_avant_regle,
        r.regle_seuil_suspension,
        r.regle_fenetre_suspension,
        r.regle_echantillon_suspension,
        par,
        instant,
        nouvelle,
        courante,
    )
    .execute(tx.connexion())
    .await;
    match resultat {
        Ok(fait) if fait.rows_affected() == 1 => Ok(Ecriture::Ecrite(nouvelle)),
        Ok(_) => Ok(Ecriture::Perimee),
        Err(sqlx::Error::Database(e)) if matches!(e.code().as_deref(), Some("23514" | "22003")) => {
            Ok(Ecriture::Refusee(e.constraint().map(ToOwned::to_owned)))
        }
        Err(e) => Err(e.into()),
    }
}
