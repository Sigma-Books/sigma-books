//! Lectures et écritures de l'imputation et du brouillon proposé (L4, PR 9 ; migrations `0625` à
//! `0628` ; ADR 0037 point 2, ADR 0039 points 2, 5 et 6).
//!
//! Tout se passe sous le rôle `sigma_ia`, dans la transaction du contexte de tenant du dossier :
//! **lecture** du plan, des tiers, de leurs identifiants et coordonnées, de l'historique **validé**
//! d'un tiers, du compte d'écart désigné par le dossier et des réglages d'imputation ; **ajout** du
//! brouillon d'origine `ia`, de ses lignes, de son lien à la pièce et de la proposition. Aucune
//! requête ne modifie ni ne supprime : `sigma_ia` n'en a pas le droit (catalogue `acteur_ia.toml`),
//! et il n'a aucun droit d'écriture sur une écriture validée (règle absolue 6).
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte, en plus de la RLS. Les `NUMERIC` passent par du texte (jamais un flottant,
//! règle absolue 2).

use std::str::FromStr;

use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::brouillard::{LigneStockee, inserer_lignes};
use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};
use crate::imputation::application::{MotCle, RegleActive};
use crate::imputation::regles::ImputationObservee;

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "imputation hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

fn decimal(texte: &str) -> Result<Decimal, ErreurBase> {
    Decimal::from_str(texte).map_err(|_| ErreurBase::Donnee("montant illisible"))
}

/// Tiers actif du dossier, tel que l'imputation le reconnaît.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiersLu {
    /// Identifiant.
    pub id: Uuid,
    /// Nom.
    pub nom: String,
    /// Type (`client`, `fournisseur`, …).
    pub genre: String,
    /// Compte collectif du tiers.
    pub compte_collectif: String,
}

/// Tiers **actifs** du dossier du contexte (un tiers archivé n'est jamais proposé).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn tiers_actifs(tx: &mut TransactionTenant) -> Result<Vec<TiersLu>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT id, nom, type, compte_collectif FROM tiers \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND actif ORDER BY id",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| TiersLu {
        id: l.id,
        nom: l.nom,
        genre: l.r#type,
        compte_collectif: l.compte_collectif,
    })
    .collect())
}

/// Tiers **actifs** dont un identifiant légal, d'un des `types` donnés, est `valeur` (déjà
/// normalisée : majuscules, sans blanc). Sans doublon, du plus petit identifiant au plus grand.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn tiers_par_identifiant(
    tx: &mut TransactionTenant,
    types: &[String],
    valeur: &str,
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT DISTINCT i.tiers_id AS "tiers_id!"
           FROM tiers_identifiant i
           JOIN tiers t ON t.cabinet_id = i.cabinet_id AND t.dossier_id = i.dossier_id
                       AND t.id = i.tiers_id
           WHERE i.cabinet_id = $1 AND i.dossier_id = $2 AND t.actif
             AND i.type = ANY($3) AND i.valeur_normalisee = $4
           ORDER BY 1"#,
        cabinet.uuid(),
        dossier.uuid(),
        types,
        valeur,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Coordonnées bancaires **normalisées** d'un tiers (`tiers_compte_bancaire`).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn coordonnees_du_tiers(
    tx: &mut TransactionTenant,
    tiers: Uuid,
) -> Result<Vec<String>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT numero_normalise AS "numero!" FROM tiers_compte_bancaire
           WHERE cabinet_id = $1 AND dossier_id = $2 AND tiers_id = $3 ORDER BY 1"#,
        cabinet.uuid(),
        dossier.uuid(),
        tiers,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Ligne d'une écriture **validée** de l'historique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneHistorique {
    /// Numéro du compte.
    pub compte: String,
    /// Sens : vrai pour un débit.
    pub debit: bool,
    /// Montant en devise de tenue.
    pub montant: Decimal,
    /// Tiers de la ligne.
    pub tiers: Option<Uuid>,
    /// La ligne est en devise étrangère.
    pub en_devise: bool,
}

/// Écriture validée d'un tiers, de la plus récente à la plus ancienne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcritureHistorique {
    /// Libellé de l'écriture.
    pub libelle: String,
    /// Code du journal.
    pub journal: String,
    /// Lignes, dans l'ordre.
    pub lignes: Vec<LigneHistorique>,
}

/// Les `limite` dernières écritures **validées** du tiers dans un journal du type donné, hors
/// contre-passations et hors écritures contre-passées. Lecture seule : l'historique validé est
/// la matière des exemples, jamais une cible d'écriture (règle absolue 6).
///
/// # Errors
/// Hors du contexte d'un dossier, montant illisible, ou erreur de PostgreSQL.
pub async fn historique_du_tiers(
    tx: &mut TransactionTenant,
    tiers: Uuid,
    type_journal: &str,
    limite: i64,
) -> Result<Vec<EcritureHistorique>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lignes = sqlx::query!(
        r#"SELECT e.id AS "id!", e.libelle AS "libelle!", e.journal AS "journal!",
                  l.compte_numero, l.sens, l.montant::text AS "montant!", l.tiers_id,
                  (l.devise IS NOT NULL) AS "en_devise!"
           FROM (
               SELECT ev.id, ev.libelle, j.code AS journal, ev.date_comptable, ev.rang
               FROM ecriture_validee ev
               JOIN journal j ON j.cabinet_id = ev.cabinet_id AND j.dossier_id = ev.dossier_id
                             AND j.id = ev.journal_id
               WHERE ev.cabinet_id = $1 AND ev.dossier_id = $2 AND j.type = $3
                 AND ev.origine_id IS NULL
                 AND NOT EXISTS (
                     SELECT 1 FROM ecriture_validee c
                     WHERE c.cabinet_id = ev.cabinet_id AND c.dossier_id = ev.dossier_id
                       AND c.origine_id = ev.id)
                 AND EXISTS (
                     SELECT 1 FROM ecriture_validee_ligne t
                     WHERE t.cabinet_id = ev.cabinet_id AND t.dossier_id = ev.dossier_id
                       AND t.ecriture_id = ev.id AND t.tiers_id = $4)
               ORDER BY ev.date_comptable DESC, ev.rang DESC
               LIMIT $5
           ) e
           JOIN ecriture_validee_ligne l
             ON l.cabinet_id = $1 AND l.dossier_id = $2 AND l.ecriture_id = e.id
           ORDER BY e.date_comptable DESC, e.rang DESC, l.position"#,
        cabinet.uuid(),
        dossier.uuid(),
        type_journal,
        tiers,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut ecritures: Vec<(Uuid, EcritureHistorique)> = Vec::new();
    for l in lignes {
        if ecritures.last().is_none_or(|(id, _)| *id != l.id) {
            ecritures.push((
                l.id,
                EcritureHistorique {
                    libelle: l.libelle.clone(),
                    journal: l.journal.clone(),
                    lignes: Vec::new(),
                },
            ));
        }
        if let Some((_, e)) = ecritures.last_mut() {
            e.lignes.push(LigneHistorique {
                compte: l.compte_numero,
                debit: l.sens == "debit",
                montant: decimal(&l.montant)?,
                tiers: l.tiers_id,
                en_devise: l.en_devise,
            });
        }
    }
    Ok(ecritures.into_iter().map(|(_, e)| e).collect())
}

/// Numéro du compte que le dossier a désigné pour un rôle (dernière version), s'il y en a un.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn compte_du_role(
    tx: &mut TransactionTenant,
    role: &str,
) -> Result<Option<String>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT c.numero FROM compte_role_dossier r \
         JOIN compte c ON c.cabinet_id = r.cabinet_id AND c.dossier_id = r.dossier_id \
                      AND c.id = r.compte_id \
         WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.role = $3 \
         ORDER BY r.version DESC LIMIT 1",
        cabinet.uuid(),
        dossier.uuid(),
        role,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Réglages d'imputation propres au dossier (migration `0627`) : chaque valeur est facultative,
/// **aucune n'a de défaut inventé**.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReglagesImputation {
    /// Seuil de l'alerte `immobilisation_probable` ; sans seuil, l'alerte est inactive.
    pub seuil_immobilisation: Option<Decimal>,
    /// Nombre maximal d'exemples d'historique envoyés au modèle.
    pub exemples_max: Option<u32>,
    /// Contrôle de montant : minimum de comparables, facteur d'écarts-types, fenêtre ; les trois
    /// vont ensemble (contrainte de la table).
    pub montant: Option<(u32, Decimal, u32)>,
    /// Fenêtre de dates facultative du doublon logique, en jours (ADR 0040 point 2) ; sans valeur,
    /// aucune fenêtre : seuls l'émetteur, le numéro et le montant comptent.
    pub doublon_fenetre_jours: Option<u32>,
}

/// Réglages d'imputation du dossier du contexte ; vides si le dossier n'en a posé aucun.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur illisible, ou erreur de PostgreSQL.
pub async fn reglages_imputation(
    tx: &mut TransactionTenant,
) -> Result<ReglagesImputation, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT seuil_immobilisation::text AS seuil, exemples_historique_max, \
                montant_comparables_min, montant_ecarts_types::text AS ecarts, \
                montant_fenetre_max, doublon_fenetre_jours \
         FROM parametre_ia_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
        cabinet.uuid(),
        dossier.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?;
    let Some(l) = ligne else {
        return Ok(ReglagesImputation::default());
    };
    let entier = |n: i32| u32::try_from(n).map_err(|_| ErreurBase::Donnee("réglage négatif"));
    Ok(ReglagesImputation {
        seuil_immobilisation: l.seuil.as_deref().map(decimal).transpose()?,
        exemples_max: l.exemples_historique_max.map(entier).transpose()?,
        doublon_fenetre_jours: l.doublon_fenetre_jours.map(entier).transpose()?,
        montant: match (
            l.montant_comparables_min,
            l.ecarts.as_deref(),
            l.montant_fenetre_max,
        ) {
            (Some(m), Some(k), Some(f)) => Some((entier(m)?, decimal(k)?, entier(f)?)),
            _ => None,
        },
    })
}

/// Brouillon d'origine `ia` à écrire : contenu, niveau de confiance et alertes **calculés par le
/// code**, pièce justificative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouveauBrouillonIa {
    /// Identifiant du brouillon.
    pub id: Uuid,
    /// Journal (identifiant).
    pub journal_id: Uuid,
    /// Date comptable.
    pub date: Date,
    /// Libellé.
    pub libelle: String,
    /// Lignes, dans l'ordre.
    pub lignes: Vec<LigneStockee>,
    /// Devise de tenue.
    pub devise_tenue: String,
    /// Décimales de la devise de tenue.
    pub decimales_tenue: u8,
    /// Version des paramètres fiscaux de la date comptable.
    pub version_parametres: Option<String>,
    /// Niveau : `faible`, `moyen` ou `eleve`.
    pub niveau: &'static str,
    /// Raisons du niveau (codes stables).
    pub raisons: Vec<String>,
    /// Alertes (codes stables).
    pub alertes: Vec<String>,
    /// Pièce justificative (rôle principal).
    pub piece: Uuid,
}

/// Proposition à inscrire : le lien de l'extraction au brouillon et ce qui l'explique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleProposition {
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement.
    pub tentative: i32,
    /// Brouillon proposé.
    pub brouillon: Uuid,
    /// Tiers reconnu.
    pub tiers: Uuid,
    /// Niveau de confiance.
    pub niveau: &'static str,
    /// Raisons.
    pub raisons: Vec<String>,
    /// Alertes.
    pub alertes: Vec<String>,
    /// Étage de l'imputation : `regle`, `historique` ou `modele`.
    pub origine_imputation: &'static str,
    /// Règle appliquée (identifiant, version) si, et seulement si, l'étage est `regle`.
    pub regle: Option<(Uuid, i32)>,
    /// Règle qui correspondait sans pouvoir s'appliquer : identifiant et motif stable
    /// ([`crate::imputation::application::MotifEcarte::code`]).
    pub regle_ecartee: Option<(Uuid, &'static str)>,
    /// Code de l'écriture type appliquée.
    pub ecriture_type: String,
    /// Imputation proposée, en codes et numéros de comptes (instantané de `0641`, base de la
    /// comparaison avec l'écriture validée, ADR 0041 point 2).
    pub imputation: ImputationObservee,
    /// Fournisseur, modèle, consigne et version, **si et seulement si** l'imputation vient du
    /// modèle.
    pub modele: Option<ProvenanceModele>,
    /// Pièce de la facture d'origine **proposée** pour un avoir (décision D4 : facultative).
    pub facture_origine: Option<Uuid>,
    /// Instant.
    pub instant: OffsetDateTime,
}

/// Provenance d'une imputation du modèle (noms logiques).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceModele {
    /// Fournisseur.
    pub fournisseur: String,
    /// Modèle.
    pub modele: String,
    /// Nom de la consigne.
    pub prompt_nom: String,
    /// Version de la consigne.
    pub prompt_version: u32,
}

/// Inscrit le brouillon d'origine `ia`, ses lignes, son contributeur (l'acteur IA) et le lien à sa
/// pièce. Le déclencheur `brouillon_origine_ia` réserve l'origine `ia` au rôle `sigma_ia` ; les
/// contraintes de la table imposent un niveau à tout brouillon d'origine `ia`.
///
/// # Errors
/// Hors du contexte d'un dossier, contrainte refusée par PostgreSQL.
pub async fn inserer_brouillon_ia(
    tx: &mut TransactionTenant,
    b: &NouveauBrouillonIa,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, \
                                libelle, cree_par, cree_le, modifie_par, modifie_le, \
                                devise_tenue, decimales_tenue, version_parametres, \
                                origine, confiance, confiance_raisons, alertes) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $7, $8, $9, $10, $11, 'ia', $12, $13, $14)",
        cabinet.uuid(),
        dossier.uuid(),
        b.id,
        b.journal_id,
        b.date,
        b.libelle,
        auteur,
        instant,
        b.devise_tenue,
        i16::from(b.decimales_tenue),
        b.version_parametres,
        b.niveau,
        &b.raisons,
        &b.alertes,
    )
    .execute(tx.connexion())
    .await?;
    inserer_lignes(tx, b.id, &b.lignes).await?;
    sqlx::query!(
        "INSERT INTO brouillon_contributeur (cabinet_id, dossier_id, brouillon_id, utilisateur_id) \
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        cabinet.uuid(),
        dossier.uuid(),
        b.id,
        auteur,
    )
    .execute(tx.connexion())
    .await?;
    sqlx::query!(
        "INSERT INTO brouillon_piece (cabinet_id, dossier_id, brouillon_id, piece_id, role, lie_par) \
         VALUES ($1, $2, $3, $4, 'principale', $5)",
        cabinet.uuid(),
        dossier.uuid(),
        b.id,
        b.piece,
        auteur,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Inscrit la proposition d'une tentative (ajout seul ; la clé primaire interdit un doublon).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_proposition(
    tx: &mut TransactionTenant,
    p: &NouvelleProposition,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let version = p
        .modele
        .as_ref()
        .map(|m| i32::try_from(m.prompt_version))
        .transpose()
        .map_err(|_| ErreurBase::Donnee("version de consigne"))?;
    sqlx::query!(
        "INSERT INTO proposition_ia (cabinet_id, dossier_id, piece_id, tentative, brouillon_id, \
                                     tiers_id, niveau, raisons, alertes, origine_imputation, \
                                     ecriture_type, fournisseur, modele, prompt_nom, \
                                     prompt_version, cree_le, facture_origine_piece_id, \
                                     journal_code, comptes_imputation, comptes_tva, regle_id, \
                                     regle_version, regle_ecartee_id, regle_ecartee_motif) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, \
                 $18, $19, $20, $21, $22, $23, $24)",
        cabinet.uuid(),
        dossier.uuid(),
        p.piece,
        p.tentative,
        p.brouillon,
        p.tiers,
        p.niveau,
        &p.raisons,
        &p.alertes,
        p.origine_imputation,
        p.ecriture_type,
        p.modele.as_ref().map(|m| m.fournisseur.as_str()),
        p.modele.as_ref().map(|m| m.modele.as_str()),
        p.modele.as_ref().map(|m| m.prompt_nom.as_str()),
        version,
        p.instant,
        p.facture_origine,
        p.imputation.journal,
        &p.imputation.comptes,
        &p.imputation.tva,
        p.regle.map(|(id, _)| id),
        p.regle.map(|(_, v)| v),
        p.regle_ecartee.map(|(id, _)| id),
        p.regle_ecartee.map(|(_, m)| m),
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Factures **déjà traitées** d'un tiers pour l'opération d'un avoir : pièce et numéro lu, la plus
/// récente tentative de chaque pièce, hors la pièce de l'avoir (le type est celui de la facture,
/// `facture_achat` ou `facture_vente`). Sert à **proposer** le lien d'origine (décision D4), jamais
/// à l'imposer. Au plus `limite` pièces, les plus récentes d'abord.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn factures_du_tiers(
    tx: &mut TransactionTenant,
    tiers: Uuid,
    type_facture: &str,
    hors_piece: Uuid,
    limite: i64,
) -> Result<Vec<(Uuid, Option<String>)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lignes = sqlx::query!(
        r#"SELECT piece_id AS "piece_id!", numero FROM (
               SELECT DISTINCT ON (p.piece_id) p.piece_id, e.donnees ->> 'numero' AS numero,
                      p.cree_le
               FROM proposition_ia p
               JOIN extraction e
                 ON e.cabinet_id = p.cabinet_id AND e.dossier_id = p.dossier_id
                AND e.piece_id = p.piece_id AND e.tentative = p.tentative
                AND e.etape = p.etape
               WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.tiers_id = $3
                 AND e.type_document = $4 AND p.piece_id <> $5
               ORDER BY p.piece_id, p.tentative DESC
           ) t
           ORDER BY cree_le DESC
           LIMIT $6"#,
        cabinet.uuid(),
        dossier.uuid(),
        tiers,
        type_facture,
        hors_piece,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes.into_iter().map(|l| (l.piece_id, l.numero)).collect())
}

/// Règles **actives** du dossier qui visent `tiers` (ou aucun tiers : mot-clé seul), version courante,
/// dans l'ordre d'application `(rang, identifiant)` ; au plus [`crate::base::regles::REGLES_MAX`].
/// Lecture sous `sigma_ia` : seules les règles à l'état `active` sont lues, jamais une règle
/// proposée, suspendue ou archivée (règle absolue 6 ; un déclencheur de `0694` refuse en plus une
/// proposition qui citerait une règle non active).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur illisible, ou erreur de PostgreSQL.
pub async fn regles_actives(
    tx: &mut TransactionTenant,
    tiers: Uuid,
) -> Result<Vec<RegleActive>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lignes = sqlx::query!(
        r#"SELECT r.id, v.version, v.tiers_id, v.mot_cle, v.mode_mot_cle, v.compte_numero,
                  v.journal_code, v.tva_comptes
             FROM regle_imputation r
             JOIN regle_imputation_version v
               ON v.cabinet_id = r.cabinet_id AND v.dossier_id = r.dossier_id
              AND v.regle_id = r.id
              AND v.version = (SELECT max(w.version) FROM regle_imputation_version w
                                WHERE w.cabinet_id = r.cabinet_id AND w.dossier_id = r.dossier_id
                                  AND w.regle_id = r.id)
            WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.etat = 'active'
              AND (v.tiers_id IS NULL OR v.tiers_id = $3)
            ORDER BY r.rang, r.id
            LIMIT $4"#,
        cabinet.uuid(),
        dossier.uuid(),
        tiers,
        super::regles::REGLES_MAX,
    )
    .fetch_all(tx.connexion())
    .await?;
    lignes
        .into_iter()
        .map(|l| {
            let mot_cle = match (l.mot_cle, l.mode_mot_cle.as_deref()) {
                (None, None) => None,
                (Some(v), Some("contient")) => Some(MotCle::Contient(v)),
                (Some(v), Some("expression")) => Some(MotCle::Expression(v)),
                _ => return Err(ErreurBase::Donnee("mot-clé de règle illisible")),
            };
            Ok(RegleActive {
                id: l.id,
                version: l.version,
                tiers: l.tiers_id,
                mot_cle,
                compte: l.compte_numero,
                journal: l.journal_code,
                tva: l.tva_comptes.unwrap_or_default(),
            })
        })
        .collect()
}
