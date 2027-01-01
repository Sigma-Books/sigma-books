//! Appels au modèle et réglages IA du dossier en base (L4, PR 7 ; ADR 0036 point 2, ADR 0039
//! point 4 ; migrations `0610` à `0612`).
//!
//! - **`parametre_ia_dossier`** : interrupteur du dossier (faux par défaut : une ligne absente vaut
//!   « désactivé ») et restriction facultative de la politique. La route d'administration, son action
//!   Cedar et son audit sont ceux de `base::parametres_ia` (PR 17-2) : ce module ne fournit que la
//!   lecture du réglage de la politique et une écriture de ses seules colonnes (qui compte une
//!   version, comme la route).
//! - **`appel_ia`** (ajout seul) : une **réservation** posée avant l'appel, au coût maximal estimé,
//!   puis un **résultat** qui la solde. **Aucun contenu** (F2.11).
//! - **`consommation_ia_cabinet`** : cumul du mois du cabinet, verrouillé avant le contrôle d'un
//!   plafond (deux réservations d'un même cabinet se suivent).
//!
//! Tous les coûts sont des `NUMERIC` lus et écrits en texte (le crate n'active pas la
//! fonctionnalité décimale de `sqlx`), convertis en [`Decimal`] : jamais un flottant (règle
//! absolue 2).

use std::str::FromStr;

use ia::plafonds::Consommation;
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

/// Réglage IA d'un dossier.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParametreIaDossier {
    /// Interrupteur du dossier.
    pub ia_active: bool,
    /// Fournisseurs permis (`None` : pas de restriction).
    pub fournisseurs: Option<Vec<String>>,
    /// Régions permises.
    pub regions: Option<Vec<String>>,
    /// Étapes permises.
    pub etapes: Option<Vec<String>>,
    /// Classes de données permises.
    pub classes: Option<Vec<String>>,
}

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c
        .id_dossier()
        .ok_or(ErreurBase::Donnee("appel IA hors du contexte d'un dossier"))?;
    Ok((c.id_cabinet(), dossier))
}

fn decimal(texte: &str) -> Result<Decimal, ErreurBase> {
    Decimal::from_str(texte).map_err(|_| ErreurBase::Donnee("coût illisible"))
}

/// Réglage IA du dossier du contexte ; `None` : jamais posé, donc désactivé.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_parametre(
    tx: &mut TransactionTenant,
) -> Result<Option<ParametreIaDossier>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT ia_active, fournisseurs, regions, etapes, classes FROM parametre_ia_dossier \
         WHERE cabinet_id = $1 AND dossier_id = $2",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| ParametreIaDossier {
        ia_active: l.ia_active,
        fournisseurs: l.fournisseurs,
        regions: l.regions,
        etapes: l.etapes,
        classes: l.classes,
    }))
}

/// Pose le réglage IA du dossier du contexte (création ou modification), au nom de l'utilisateur
/// du contexte. **Outil de test** (fonctionnalité `tests-postgres`) : sans audit, ce n'est pas une
/// voie de production ; l'écriture de production est `base::parametres_ia::ecrire`, derrière la route
/// `POST …/parametres-ia` (PR 17-2). Les contraintes de la table refusent un nom, une étape ou une classe hors format.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur refusée par la base, ou erreur de PostgreSQL.
#[cfg(feature = "tests-postgres")]
pub async fn ecrire_parametre(
    tx: &mut TransactionTenant,
    parametre: &ParametreIaDossier,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let par = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, ia_active, fournisseurs, \
                                           regions, etapes, classes, modifie_par, modifie_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         ON CONFLICT (cabinet_id, dossier_id) DO UPDATE SET \
             ia_active = EXCLUDED.ia_active, fournisseurs = EXCLUDED.fournisseurs, \
             regions = EXCLUDED.regions, etapes = EXCLUDED.etapes, classes = EXCLUDED.classes, \
             modifie_par = EXCLUDED.modifie_par, modifie_le = EXCLUDED.modifie_le, \
             version = parametre_ia_dossier.version + 1",
        cabinet.uuid(),
        dossier.uuid(),
        parametre.ia_active,
        parametre.fournisseurs.as_deref(),
        parametre.regions.as_deref(),
        parametre.etapes.as_deref(),
        parametre.classes.as_deref(),
        par,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Ce que la politique lit du dossier : son pays, le jour **dans son fuseau**, le mois civil
/// **dans le fuseau de l'instance** (premier jour du mois).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContexteIa {
    /// Pays du dossier.
    pub pays: String,
    /// Jour du traitement, dans le fuseau du dossier.
    pub jour: Date,
    /// Premier jour du mois civil du traitement, dans le fuseau de l'instance.
    pub mois: Date,
}

/// Contexte IA du dossier ; `None` si le dossier n'est pas visible (hors contexte).
///
/// # Errors
/// Hors du contexte d'un dossier, fuseau d'instance inconnu de PostgreSQL, ou erreur.
pub async fn contexte_ia(
    tx: &mut TransactionTenant,
    maintenant: OffsetDateTime,
    fuseau_instance: &str,
) -> Result<Option<ContexteIa>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        r#"SELECT pays AS "pays!",
                  (($3::timestamptz AT TIME ZONE fuseau))::date AS "jour!",
                  (date_trunc('month', $3::timestamptz AT TIME ZONE $4::text))::date AS "mois!"
           FROM dossier WHERE cabinet_id = $1 AND id = $2"#,
        cabinet.uuid(),
        dossier.uuid(),
        maintenant,
        fuseau_instance,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| ContexteIa {
        pays: l.pays,
        jour: l.jour,
        mois: l.mois,
    }))
}

/// Cumul lu pour un contrôle de plafond (cabinet, dossier, pièce).
///
/// **Verrouille** la ligne du mois du cabinet (`FOR UPDATE`, créée au besoin) jusqu'à la fin de la
/// transaction : deux contrôles d'un même cabinet se suivent. L'appelant réserve **dans la même
/// transaction**, la valide, puis appelle le modèle (le verrou n'est jamais tenu pendant l'appel).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn consommation(
    tx: &mut TransactionTenant,
    piece: Uuid,
    mois: Date,
) -> Result<Consommation, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO consommation_ia_cabinet (cabinet_id, mois) VALUES ($1, $2) \
         ON CONFLICT DO NOTHING",
        cabinet.uuid(),
        mois,
    )
    .execute(tx.connexion())
    .await?;
    let c = sqlx::query!(
        r#"SELECT cout::text AS "cout!", pieces FROM consommation_ia_cabinet
           WHERE cabinet_id = $1 AND mois = $2 FOR UPDATE"#,
        cabinet.uuid(),
        mois,
    )
    .fetch_one(tx.connexion())
    .await?;
    // Coût d'un appel : son résultat, ou sa réservation tant qu'aucun résultat ne la solde. Seules
    // les lignes du mois (index `appel_ia_mois`) et celles de la pièce (index `appel_ia_piece`) sont
    // lues : le verrou du cabinet ne couvre jamais un parcours de tout l'historique.
    let d = sqlx::query!(
        r#"SELECT
              COALESCE(SUM(a.cout) FILTER (WHERE a.mois = $3
                  AND (a.genre = 'resultat' OR NOT EXISTS (
                      SELECT 1 FROM appel_ia r WHERE r.cabinet_id = a.cabinet_id
                      AND r.dossier_id = a.dossier_id AND r.reservation_id = a.id))), 0)::text
                  AS "cout_dossier!",
              COUNT(DISTINCT a.piece_id) FILTER (WHERE a.mois = $3) AS "pieces_dossier!",
              COALESCE(SUM(a.cout) FILTER (WHERE a.piece_id = $4
                  AND (a.genre = 'resultat' OR NOT EXISTS (
                      SELECT 1 FROM appel_ia r WHERE r.cabinet_id = a.cabinet_id
                      AND r.dossier_id = a.dossier_id AND r.reservation_id = a.id))), 0)::text
                  AS "cout_piece!",
              COUNT(*) FILTER (WHERE a.piece_id = $4 AND a.genre = 'reservation')
                  AS "appels_piece!",
              COALESCE(BOOL_OR(a.piece_id = $4 AND a.mois = $3), false) AS "piece_comptee!"
           FROM appel_ia a
           WHERE a.cabinet_id = $1 AND a.dossier_id = $2
             AND (a.mois = $3 OR a.piece_id = $4)"#,
        cabinet.uuid(),
        dossier.uuid(),
        mois,
        piece,
    )
    .fetch_one(tx.connexion())
    .await?;
    let compte = |n: i64| u32::try_from(n).map_err(|_| ErreurBase::Donnee("compteur hors limites"));
    Ok(Consommation {
        piece_appels: compte(d.appels_piece)?,
        piece_cout: decimal(&d.cout_piece)?,
        piece_deja_comptee: d.piece_comptee,
        cabinet_cout: decimal(&c.cout)?,
        cabinet_pieces: u32::try_from(c.pieces)
            .map_err(|_| ErreurBase::Donnee("compteur hors limites"))?,
        dossier_cout: decimal(&d.cout_dossier)?,
        dossier_pieces: compte(d.pieces_dossier)?,
    })
}

/// Ce qui décrit un appel, sans aucun contenu.
#[derive(Debug, Clone, Copy)]
pub struct DescriptionAppel<'a> {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement de la pièce (≥ 1).
    pub tentative: i32,
    /// Étape (`classification`, `extraction`, `imputation`).
    pub etape: &'a str,
    /// Nom logique du fournisseur.
    pub fournisseur: &'a str,
    /// Nom logique du modèle.
    pub modele: &'a str,
    /// Premier jour du mois civil (fuseau de l'instance).
    pub mois: Date,
    /// Devise d'instance.
    pub devise: &'a str,
}

/// Pose la **réservation** d'un appel (coût maximal estimé) et l'ajoute au cumul du cabinet. À
/// appeler dans la transaction qui a pris [`consommation`] (verrou du mois).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn reserver(
    tx: &mut TransactionTenant,
    appel: &DescriptionAppel<'_>,
    cout_estime: Decimal,
    piece_deja_comptee: bool,
    instant: OffsetDateTime,
) -> Result<Uuid, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let id = Uuid::new_v4();
    let cout = cout_estime.to_string();
    sqlx::query!(
        "INSERT INTO appel_ia (cabinet_id, dossier_id, id, piece_id, tentative, etape, genre, \
                               fournisseur, modele, mois, cout, devise, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, 'reservation', $7, $8, $9, $10::text::numeric, $11, $12)",
        cabinet.uuid(),
        dossier.uuid(),
        id,
        appel.piece,
        appel.tentative,
        appel.etape,
        appel.fournisseur,
        appel.modele,
        appel.mois,
        cout,
        appel.devise,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    let nouvelle = i32::from(!piece_deja_comptee);
    sqlx::query!(
        "UPDATE consommation_ia_cabinet SET cout = cout + $3::text::numeric, pieces = pieces + $4 \
         WHERE cabinet_id = $1 AND mois = $2",
        cabinet.uuid(),
        appel.mois,
        cout,
        nouvelle,
    )
    .execute(tx.connexion())
    .await?;
    Ok(id)
}

/// Résultat d'un appel.
#[derive(Debug, Clone, Copy)]
pub struct ResultatAppel<'a> {
    /// Jetons entrants comptés (0 si l'appel a échoué).
    pub jetons_entrants: i32,
    /// Jetons sortants comptés.
    pub jetons_sortants: i32,
    /// Durée de l'appel, en millisecondes.
    pub duree_ms: i32,
    /// Code d'issue stable (`ok`, `transport`, `delai`…).
    pub issue: &'a str,
    /// Coût retenu : réel si connu, majorant estimé si l'appel a pu être traité sans réponse.
    pub cout: Decimal,
}

/// Solde une réservation par son **résultat** et corrige le cumul du cabinet de l'écart entre le
/// coût retenu et le coût réservé.
///
/// # Errors
/// Hors du contexte d'un dossier, résultat qui ne solde pas sa réservation (déclencheur), ou
/// erreur de PostgreSQL.
pub async fn solder(
    tx: &mut TransactionTenant,
    appel: &DescriptionAppel<'_>,
    reservation: Uuid,
    cout_reserve: Decimal,
    resultat: &ResultatAppel<'_>,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let cout = resultat.cout.to_string();
    sqlx::query!(
        "INSERT INTO appel_ia (cabinet_id, dossier_id, id, piece_id, tentative, etape, genre, \
                               reservation_id, fournisseur, modele, mois, cout, devise, \
                               jetons_entrants, jetons_sortants, duree_ms, issue, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, 'resultat', $7, $8, $9, $10, $11::text::numeric, $12, \
                 $13, $14, $15, $16, $17)",
        cabinet.uuid(),
        dossier.uuid(),
        Uuid::new_v4(),
        appel.piece,
        appel.tentative,
        appel.etape,
        reservation,
        appel.fournisseur,
        appel.modele,
        appel.mois,
        cout,
        appel.devise,
        resultat.jetons_entrants,
        resultat.jetons_sortants,
        resultat.duree_ms,
        resultat.issue,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    let ecart = (resultat.cout - cout_reserve).to_string();
    sqlx::query!(
        "UPDATE consommation_ia_cabinet SET cout = cout + $3::text::numeric \
         WHERE cabinet_id = $1 AND mois = $2",
        cabinet.uuid(),
        appel.mois,
        ecart,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
