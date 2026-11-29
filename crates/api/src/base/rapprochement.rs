//! Pointage bancaire en base (L3-23, PR 13a de `docs/lots/L3.md` ; migrations `0580` à `0583` ;
//! ADR 0034 point 9 et amendement du 2026-11-28) ; états figés : [`etat`] (PR 13b, `0585`).
//!
//! Ce module ne fait que lire et écrire : les règles (signe, résiduel, équilibre, rupture) sont
//! celles de `compta_core::rapprochement`, appliquées par
//! [`crate::serveur::routes::rapprochement`]. Niveau « requête » de l'isolation (ADR 0011) :
//! chaque requête filtre par le cabinet et le dossier du contexte, en plus de la RLS ; un
//! identifiant d'un autre dossier ne rend rien. Les montants passent en texte décimal exact
//! (`NUMERIC` en base, jamais de flottant), **signés** : une ligne de relevé est positive pour une
//! entrée d'argent, une ligne d'écriture positive au débit.
//!
//! Aucune requête de ce module ne modifie une écriture validée ni une ligne de relevé (règle
//! absolue 5) : les tables du pointage sont en ajout seul ; seul le compteur du compte de
//! trésorerie (état dérivé) reçoit un `UPDATE`.

use std::collections::BTreeMap;

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::brouillard::decimal_canonique;
use super::lettrage::RefLigne;
use super::{ErreurBase, TransactionTenant};

fn contexte(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("pointage hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

fn colonnes(refs: &[RefLigne]) -> (Vec<Uuid>, Vec<i16>) {
    refs.iter().copied().unzip()
}

// --- Compteur (rang 8 de l'ordre des verrous, ADR 0032 point 8) ------------------------------------

/// Verrouille `FOR UPDATE` le compteur de pointage du compte de trésorerie (créé à la demande) et
/// rend son dernier rang d'opération : deux pointages, ruptures ou imports du même compte se
/// suivent.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn verrouiller_compteur(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    sqlx::query!(
        "INSERT INTO compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id) \
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        cabinet,
        dossier,
        compte_tresorerie,
    )
    .execute(tx.connexion())
    .await?;
    Ok(sqlx::query_scalar!(
        "SELECT dernier_rang FROM compteur_pointage \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3 FOR UPDATE",
        cabinet,
        dossier,
        compte_tresorerie,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Inscrit le dernier rang d'opération (sous le verrou de [`verrouiller_compteur`]).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn avancer_compteur(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    dernier_rang: i64,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    sqlx::query!(
        "UPDATE compteur_pointage SET dernier_rang = $4 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3",
        cabinet,
        dossier,
        compte_tresorerie,
        dernier_rang,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

// --- Lignes -----------------------------------------------------------------------------------------

/// Ligne de relevé relue pour le pointage, avec son résiduel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneReleveLue {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Date d'opération.
    pub date: Date,
    /// Libellé brut (texte du fichier : jamais rendu sans ses alertes).
    pub libelle: String,
    /// Référence brute.
    pub reference: Option<String>,
    /// Montant signé (positif = entrée d'argent), décimal canonique.
    pub montant: String,
    /// Devise lue dans le fichier.
    pub devise: Option<String>,
    /// Alertes de `formats` (`champ:code,…`).
    pub alertes: String,
    /// Résiduel : montant moins les liens des pointages non rompus, décimal canonique.
    pub residuel: String,
}

macro_rules! ligne_releve {
    ($l:expr) => {
        LigneReleveLue {
            id: $l.id,
            compte_tresorerie_id: $l.compte_tresorerie_id,
            date: $l.date,
            libelle: $l.libelle,
            reference: $l.reference,
            montant: decimal_canonique(&$l.montant),
            devise: $l.devise,
            alertes: $l.alertes,
            residuel: decimal_canonique(&$l.residuel),
        }
    };
}

/// Lignes de relevé `ids` du dossier du contexte (une seule fois chacune), par date puis
/// identifiant ; une ligne d'un autre dossier ou inexistante est absente.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_releve(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<LigneReleveLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lues = sqlx::query!(
        r#"SELECT l.id, l.compte_tresorerie_id, l.date, l.libelle, l.reference,
                  l.montant::text AS "montant!", l.devise, l.alertes,
                  (l.montant - COALESCE((
                      SELECT sum(k.montant) FROM pointage_releve k
                       WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                         AND k.ligne_releve_id = l.id
                         AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                          WHERE r.cabinet_id = k.cabinet_id
                                            AND r.dossier_id = k.dossier_id
                                            AND r.pointage_id = k.pointage_id)), 0))::text
                      AS "residuel!"
             FROM ligne_releve l
            WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.id = ANY($3::uuid[])
            ORDER BY l.date, l.id"#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues.into_iter().map(|l| ligne_releve!(l)).collect())
}

/// Lignes de relevé du compte de trésorerie dont le résiduel n'est pas nul, par date puis
/// identifiant, strictement après la clé `apres` si elle est donnée (pagination stable), `limite`
/// au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_releve_ouvertes(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    apres: Option<(Date, Uuid)>,
    limite: i64,
) -> Result<Vec<LigneReleveLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lues = sqlx::query!(
        r#"SELECT x.id AS "id!", x.compte_tresorerie_id AS "compte_tresorerie_id!",
                  x.date AS "date!", x.libelle AS "libelle!", x.reference, x.montant AS "montant!",
                  x.devise, x.alertes AS "alertes!", x.residuel::text AS "residuel!"
             FROM (SELECT l.id, l.compte_tresorerie_id, l.date, l.libelle, l.reference,
                          l.montant::text AS montant, l.devise, l.alertes,
                          l.montant - COALESCE((
                              SELECT sum(k.montant) FROM pointage_releve k
                               WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                 AND k.ligne_releve_id = l.id
                                 AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                                  WHERE r.cabinet_id = k.cabinet_id
                                                    AND r.dossier_id = k.dossier_id
                                                    AND r.pointage_id = k.pointage_id)), 0)
                              AS residuel
                     FROM ligne_releve l
                    WHERE l.cabinet_id = $1 AND l.dossier_id = $2
                      AND l.compte_tresorerie_id = $3
                      AND ($4::date IS NULL OR (l.date, l.id) > ($4, $5))) x
            WHERE x.residuel <> 0
            ORDER BY x.date, x.id
            LIMIT $6"#,
        cabinet,
        dossier,
        compte_tresorerie,
        apres.map(|a| a.0),
        apres.map_or_else(Uuid::nil, |a| a.1),
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues.into_iter().map(|l| ligne_releve!(l)).collect())
}

/// Ligne d'écriture validée du compte de trésorerie, relue pour le pointage et les suggestions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneEcritureLue {
    /// Écriture validée.
    pub ecriture_id: Uuid,
    /// Position (à partir de 1).
    pub position: i16,
    /// Rang de chaîne de l'écriture.
    pub rang: i64,
    /// Numéro de l'écriture.
    pub numero: String,
    /// Date comptable.
    pub date: Date,
    /// Libellé de l'écriture.
    pub libelle: String,
    /// Montant signé (débit positif), décimal canonique.
    pub montant: String,
    /// Résiduel, décimal canonique.
    pub residuel: String,
    /// Tiers des autres lignes de l'écriture, s'il est unique (non résolu).
    pub tiers: Option<Uuid>,
}

/// Lignes d'écriture validées du compte `numero` dont le résiduel n'est pas nul, par rang de
/// chaîne puis position, strictement après `apres`, datées entre les bornes `dates` si elles sont
/// données (pré-filtre par l'index des dates, avant le calcul des résiduels), `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_ecriture_ouvertes(
    tx: &mut TransactionTenant,
    numero: &str,
    apres: (i64, i16),
    dates: Option<(Date, Date)>,
    limite: i64,
) -> Result<Vec<LigneEcritureLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lues = sqlx::query!(
        r#"SELECT x.ecriture_id AS "ecriture_id!", x.position AS "position!", x.rang AS "rang!",
                  x.numero AS "numero!", x.date_comptable AS "date!", x.libelle AS "libelle!",
                  x.montant::text AS "montant!", x.residuel::text AS "residuel!",
                  (SELECT CASE WHEN count(DISTINCT o.tiers_id) = 1 THEN min(o.tiers_id::text) END
                     FROM ecriture_validee_ligne o
                    WHERE o.cabinet_id = $1 AND o.dossier_id = $2
                      AND o.ecriture_id = x.ecriture_id AND o.position <> x.position
                      AND o.tiers_id IS NOT NULL)::uuid AS tiers
             FROM (SELECT l.ecriture_id, l.position, e.rang, e.numero, e.date_comptable,
                          e.libelle,
                          CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END AS montant,
                          (CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END)
                          - COALESCE((
                              SELECT sum(k.montant) FROM pointage_ecriture k
                               WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                 AND k.ecriture_id = l.ecriture_id AND k.position = l.position
                                 AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                                  WHERE r.cabinet_id = k.cabinet_id
                                                    AND r.dossier_id = k.dossier_id
                                                    AND r.pointage_id = k.pointage_id)), 0)
                              AS residuel
                     FROM ecriture_validee_ligne l
                     JOIN ecriture_validee e
                       ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                      AND e.id = l.ecriture_id
                    WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.compte_numero = $3
                      AND (e.rang, l.position) > ($4, $5)
                      AND ($7::date IS NULL OR e.date_comptable BETWEEN $7 AND $8)) x
            WHERE x.residuel <> 0
            ORDER BY x.rang, x.position
            LIMIT $6"#,
        cabinet,
        dossier,
        numero,
        apres.0,
        apres.1,
        limite,
        dates.map(|d| d.0),
        dates.map(|d| d.1),
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues
        .into_iter()
        .map(|l| LigneEcritureLue {
            ecriture_id: l.ecriture_id,
            position: l.position,
            rang: l.rang,
            numero: l.numero,
            date: l.date,
            libelle: l.libelle,
            montant: decimal_canonique(&l.montant),
            residuel: decimal_canonique(&l.residuel),
            tiers: l.tiers,
        })
        .collect())
}

/// Lignes des écritures validées `ecritures` sur le compte `numero` : (écriture, position).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_sur_le_compte(
    tx: &mut TransactionTenant,
    ecritures: &[Uuid],
    numero: &str,
) -> Result<Vec<RefLigne>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query!(
        "SELECT ecriture_id, position FROM ecriture_validee_ligne \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND ecriture_id = ANY($3::uuid[]) \
           AND compte_numero = $4 ORDER BY ecriture_id, position",
        cabinet,
        dossier,
        ecritures,
        numero,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| (l.ecriture_id, l.position))
    .collect())
}

// --- Propositions validées --------------------------------------------------------------------------

/// Ligne de relevé et sa dernière proposition (ADR 0034 point 8), pour le pointage des
/// propositions validées.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionLue {
    /// Ligne de relevé.
    pub ligne: Uuid,
    /// Brouillon de la dernière proposition (identifiant repris par l'écriture validée).
    pub brouillon: Option<Uuid>,
    /// Vrai si ce brouillon est devenu une écriture validée.
    pub validee: bool,
}

/// Lignes de relevé du compte de trésorerie et leur dernière proposition : les lignes `ids` si
/// elles sont données (celles d'un autre compte ou dossier sont absentes), sinon celles dont la
/// dernière proposition est validée et le résiduel non nul ; par date puis identifiant, `limite`
/// au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn propositions(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    ids: Option<&[Uuid]>,
    limite: i64,
) -> Result<Vec<PropositionLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let choisies = ids.is_some();
    let ids = ids.unwrap_or(&[]);
    Ok(sqlx::query!(
        r#"SELECT x.id AS "id!", x.brouillon_id AS "brouillon_id?", x.validee AS "validee!"
             FROM (SELECT l.id, l.date, p.brouillon_id,
                          EXISTS (SELECT 1 FROM ecriture_validee e
                                   WHERE e.cabinet_id = l.cabinet_id
                                     AND e.dossier_id = l.dossier_id
                                     AND e.id = p.brouillon_id) AS validee,
                          l.montant - COALESCE((
                              SELECT sum(k.montant) FROM pointage_releve k
                               WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                 AND k.ligne_releve_id = l.id
                                 AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                                  WHERE r.cabinet_id = k.cabinet_id
                                                    AND r.dossier_id = k.dossier_id
                                                    AND r.pointage_id = k.pointage_id)), 0)
                              AS residuel
                     FROM ligne_releve l
                     LEFT JOIN LATERAL (
                         SELECT q.brouillon_id FROM proposition_releve q
                          WHERE q.cabinet_id = l.cabinet_id AND q.dossier_id = l.dossier_id
                            AND q.ligne_releve_id = l.id
                          ORDER BY q.cree_le DESC, q.id DESC LIMIT 1
                     ) p ON true
                    WHERE l.cabinet_id = $1 AND l.dossier_id = $2
                      AND l.compte_tresorerie_id = $3
                      AND (NOT $4 OR l.id = ANY($5::uuid[]))) x
            WHERE $4 OR (x.validee AND x.residuel <> 0)
            ORDER BY x.date, x.id
            LIMIT $6"#,
        cabinet,
        dossier,
        compte_tresorerie,
        choisies,
        ids,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| PropositionLue {
        ligne: l.id,
        brouillon: l.brouillon_id,
        validee: l.validee,
    })
    .collect())
}

/// Tiers de l'effet de la règle de la **dernière** proposition de chaque ligne de relevé `ids`
/// qui en a une (non résolu) : le seul tiers connu d'une ligne de relevé (ADR 0034, précisions
/// de la PR 13a).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn tiers_des_lignes(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, Uuid>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lus = sqlx::query!(
        r#"SELECT p.ligne_releve_id AS "ligne!",
                  (g.definition::jsonb -> 'effet' ->> 'tiers')::uuid AS tiers
             FROM (SELECT DISTINCT ON (q.ligne_releve_id) q.ligne_releve_id, q.regle_id,
                          q.regle_version
                     FROM proposition_releve q
                    WHERE q.cabinet_id = $1 AND q.dossier_id = $2
                      AND q.ligne_releve_id = ANY($3::uuid[])
                    ORDER BY q.ligne_releve_id, q.cree_le DESC, q.id DESC) p
             JOIN regle_releve g
               ON g.cabinet_id = $1 AND g.dossier_id = $2 AND g.id = p.regle_id
              AND g.version = p.regle_version"#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lus
        .into_iter()
        .filter_map(|l| l.tiers.map(|t| (l.ligne, t)))
        .collect())
}

// --- Pointages --------------------------------------------------------------------------------------

/// Rupture relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuptureLue {
    /// Identifiant.
    pub id: Uuid,
    /// Rang d'opération.
    pub rang: i64,
    /// Date de l'opération.
    pub date: Date,
    /// Motif (jamais repris dans l'audit).
    pub motif: String,
    /// Auteur.
    pub auteur: Uuid,
}

/// Pointage relu, avec ses liens (montants signés, décimal canonique) et sa rupture éventuelle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointageLu {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Rang d'opération du compte.
    pub rang: i64,
    /// Date de l'opération.
    pub date: Date,
    /// `manuelle` ou `proposition_validee`.
    pub origine: String,
    /// Auteur.
    pub auteur: Uuid,
    /// Liens des lignes de relevé : (ligne, montant).
    pub releve: Vec<(Uuid, String)>,
    /// Liens des lignes d'écriture : (ligne, montant).
    pub ecritures: Vec<(RefLigne, String)>,
    /// Rupture.
    pub rupture: Option<RuptureLue>,
}

/// Pointages `ids` du dossier du contexte (ceux d'un autre dossier sont absents), par compte de
/// trésorerie puis rang.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pointages(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<PointageLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let entetes = sqlx::query!(
        "SELECT id, compte_tresorerie_id, rang, date_operation, origine, auteur FROM pointage \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = ANY($3::uuid[]) \
         ORDER BY compte_tresorerie_id, rang",
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let ids: Vec<Uuid> = entetes.iter().map(|e| e.id).collect();
    let releve = sqlx::query!(
        r#"SELECT pointage_id, ligne_releve_id, montant::text AS "montant!" FROM pointage_releve
            WHERE cabinet_id = $1 AND dossier_id = $2 AND pointage_id = ANY($3::uuid[])
            ORDER BY pointage_id, ligne_releve_id"#,
        cabinet,
        dossier,
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let ecritures = sqlx::query!(
        r#"SELECT pointage_id, ecriture_id, position, montant::text AS "montant!"
             FROM pointage_ecriture
            WHERE cabinet_id = $1 AND dossier_id = $2 AND pointage_id = ANY($3::uuid[])
            ORDER BY pointage_id, ecriture_id, position"#,
        cabinet,
        dossier,
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let ruptures = sqlx::query!(
        "SELECT id, pointage_id, rang, date_operation, motif, auteur FROM pointage_rupture \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND pointage_id = ANY($3::uuid[])",
        cabinet,
        dossier,
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut liens_r: BTreeMap<Uuid, Vec<(Uuid, String)>> = BTreeMap::new();
    for l in releve {
        liens_r
            .entry(l.pointage_id)
            .or_default()
            .push((l.ligne_releve_id, decimal_canonique(&l.montant)));
    }
    let mut liens_e: BTreeMap<Uuid, Vec<(RefLigne, String)>> = BTreeMap::new();
    for l in ecritures {
        liens_e
            .entry(l.pointage_id)
            .or_default()
            .push(((l.ecriture_id, l.position), decimal_canonique(&l.montant)));
    }
    let mut rompus: BTreeMap<Uuid, RuptureLue> = ruptures
        .into_iter()
        .map(|r| {
            (
                r.pointage_id,
                RuptureLue {
                    id: r.id,
                    rang: r.rang,
                    date: r.date_operation,
                    motif: r.motif,
                    auteur: r.auteur,
                },
            )
        })
        .collect();
    Ok(entetes
        .into_iter()
        .map(|e| PointageLu {
            id: e.id,
            compte_tresorerie_id: e.compte_tresorerie_id,
            rang: e.rang,
            date: e.date_operation,
            origine: e.origine,
            auteur: e.auteur,
            releve: liens_r.remove(&e.id).unwrap_or_default(),
            ecritures: liens_e.remove(&e.id).unwrap_or_default(),
            rupture: rompus.remove(&e.id),
        })
        .collect())
}

/// Identifiants des pointages (rompus compris) dont un lien cite l'une des lignes de relevé
/// `releve` ou des lignes d'écriture `ecritures`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pointages_citant(
    tx: &mut TransactionTenant,
    releve: &[Uuid],
    ecritures: &[RefLigne],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let (ids_e, positions) = colonnes(ecritures);
    Ok(sqlx::query_scalar!(
        r#"SELECT k.pointage_id AS "id!" FROM pointage_releve k
            WHERE k.cabinet_id = $1 AND k.dossier_id = $2 AND k.ligne_releve_id = ANY($3::uuid[])
           UNION
           SELECT k.pointage_id
             FROM unnest($4::uuid[], $5::int2[]) AS r (ecriture_id, position)
             JOIN pointage_ecriture k
               ON k.cabinet_id = $1 AND k.dossier_id = $2
              AND k.ecriture_id = r.ecriture_id AND k.position = r.position"#,
        cabinet,
        dossier,
        releve,
        &ids_e,
        &positions,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Pointages (rompus compris) du compte de trésorerie, par rang, strictement après le rang
/// `apres`, `limite` au plus : leurs identifiants.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pointages_du_compte(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    apres: i64,
    limite: i64,
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT id FROM pointage WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND compte_tresorerie_id = $3 AND rang > $4 ORDER BY rang LIMIT $5",
        cabinet,
        dossier,
        compte_tresorerie,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Pointage à inscrire.
#[derive(Debug, Clone)]
pub struct NouveauPointage<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Rang d'opération.
    pub rang: i64,
    /// Date de l'opération.
    pub date: Date,
    /// `manuelle` ou `proposition_validee`.
    pub origine: &'static str,
    /// Instant de l'inscription.
    pub instant: OffsetDateTime,
    /// Liens des lignes de relevé : (ligne, montant signé exact).
    pub releve: &'a [(Uuid, String)],
    /// Liens des lignes d'écriture : (ligne, montant signé exact).
    pub ecritures: &'a [(RefLigne, String)],
}

/// Inscrit un pointage et ses liens ; l'auteur est l'utilisateur du contexte. Chaque lien passe
/// par le déclencheur de contrôle de `0583` (seconde barrière), le pointage par le contrôle
/// différé de son équilibre.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (contrainte, déclencheur).
pub async fn inserer_pointage(
    tx: &mut TransactionTenant,
    n: &NouveauPointage<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        cabinet,
        dossier,
        n.id,
        n.compte_tresorerie_id,
        n.rang,
        n.date,
        n.origine,
        auteur,
        n.instant,
    )
    .execute(tx.connexion())
    .await?;
    for (ligne, montant) in n.releve {
        sqlx::query!(
            "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ligne_releve_id, montant) \
             VALUES ($1, $2, $3, $4, $5, $6::text::numeric)",
            cabinet,
            dossier,
            n.id,
            n.compte_tresorerie_id,
            ligne,
            montant,
        )
        .execute(tx.connexion())
        .await?;
    }
    for ((ecriture, position), montant) in n.ecritures {
        sqlx::query!(
            "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ecriture_id, position, montant) \
             VALUES ($1, $2, $3, $4, $5, $6, $7::text::numeric)",
            cabinet,
            dossier,
            n.id,
            n.compte_tresorerie_id,
            ecriture,
            position,
            montant,
        )
        .execute(tx.connexion())
        .await?;
    }
    Ok(())
}

/// Rupture à inscrire.
#[derive(Debug, Clone)]
pub struct NouvelleRupture<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Pointage rompu.
    pub pointage_id: Uuid,
    /// Compte de trésorerie du pointage.
    pub compte_tresorerie_id: Uuid,
    /// Rang d'opération.
    pub rang: i64,
    /// Date de l'opération.
    pub date: Date,
    /// Motif (déjà contrôlé par `compta_core::MotifRupture`).
    pub motif: &'a str,
    /// Instant de l'inscription.
    pub instant: OffsetDateTime,
}

/// Inscrit une rupture ; l'auteur est l'utilisateur du contexte. Aucun lien n'est supprimé ni
/// modifié.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (dont l'unicité d'une rupture par pointage).
pub async fn inserer_rupture(
    tx: &mut TransactionTenant,
    n: &NouvelleRupture<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO pointage_rupture (cabinet_id, dossier_id, id, pointage_id, \
         compte_tresorerie_id, rang, date_operation, motif, auteur, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        cabinet,
        dossier,
        n.id,
        n.pointage_id,
        n.compte_tresorerie_id,
        n.rang,
        n.date,
        n.motif,
        auteur,
        n.instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

// --- États de rapprochement (PR 13b) ---------------------------------------------------------------

pub mod etat;
