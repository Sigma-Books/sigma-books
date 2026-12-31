//! Tableau des mouvements à justifier, par période (L4, PR 13b-4 ; spec §9.6 ; ADR 0042,
//! amendement de la PR 13b-4) : **lecture seule**, agrégée, pour le cabinet.
//!
//! Une ligne de relevé est « à justifier » au sens de L3 (`docs/lots/L3.md:56`) : sa **dernière**
//! proposition a pour contrepartie le compte d'attente du dossier et son brouillon existe ou a été
//! validé. La requête reprend **mot pour mot** le prédicat de
//! [`super::demandes_client::lignes_candidates`] (une seule définition dans le produit : un test
//! compare les deux). Chaque ligne est rangée dans la **période comptable** du dossier qui contient
//! sa date (`periode`, `debut <= date <= fin` ; une date sans période : « hors période »), et dans
//! l'état de sa **dernière demande** : `aucune`, `ouverte`, `repondue` (au moins une réponse, pas
//! close), `traitee`, `annulee`. Aucune date n'est lue sur une horloge : les périodes sont celles
//! du dossier, aucune valeur de pays n'est écrite ici.
//!
//! Le contenu des réponses du client (texte libre) n'est **jamais** lu : seulement des **comptes**
//! (réponses, pièces jointes). Chaque requête filtre par cabinet **et** dossier du contexte, en
//! plus de la RLS (ADR 0011).

use time::Date;
use uuid::Uuid;

use super::brouillard::decimal_canonique;
use super::{ErreurBase, TransactionTenant};

/// États d'une ligne selon sa dernière demande (valeurs du filtre `etat`).
pub const ETATS: [&str; 5] = ["aucune", "ouverte", "repondue", "traitee", "annulee"];

/// Un groupe : période, devise et état de la dernière demande.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Groupe {
    /// Période du dossier, absente pour une date hors de toute période.
    pub periode: Option<PeriodeLue>,
    /// Devise du fichier (trois lettres majuscules), absente : celle du dossier.
    pub devise: Option<String>,
    /// État de la dernière demande des lignes du groupe.
    pub etat: String,
    /// Nombre de lignes à justifier.
    pub lignes: i64,
    /// Somme des montants positifs (entrées), décimal canonique.
    pub entrees: String,
    /// Somme des montants négatifs (sorties), décimal canonique, négative.
    pub sorties: String,
    /// Demandes distinctes citant ces lignes (dernière demande de chaque ligne).
    pub demandes: i64,
    /// Réponses du client à ces demandes (comptes, jamais le texte).
    pub reponses: i64,
    /// Pièces jointes à ces réponses.
    pub pieces: i64,
}

/// Période comptable du dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodeLue {
    /// Identifiant.
    pub id: Uuid,
    /// Premier jour.
    pub debut: Date,
    /// Dernier jour.
    pub fin: Date,
    /// Code de l'exercice (`AAAA`).
    pub exercice: String,
}

/// Filtres du tableau.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filtres<'a> {
    /// Exercice du dossier.
    pub exercice: Option<Uuid>,
    /// Période du dossier.
    pub periode: Option<Uuid>,
    /// Un état de [`ETATS`].
    pub etat: Option<&'a str>,
}

/// Vrai si `exercice` (ou `periode`) existe dans le dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn filtre_connu(
    tx: &mut TransactionTenant,
    exercice: Option<Uuid>,
    periode: Option<Uuid>,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT (($3::uuid IS NULL OR EXISTS (SELECT 1 FROM exercice e
                       WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND e.id = $3))
               AND ($4::uuid IS NULL OR EXISTS (SELECT 1 FROM periode p
                       WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.id = $4))) AS "connu!""#,
        cabinet,
        dossier,
        exercice,
        periode,
    )
    .fetch_one(tx.connexion())
    .await?)
}

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("tableau hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

/// Une page de groupes, par période croissante (hors période en dernier), devise puis état.
/// `limite` groupes au plus à partir du rang `decalage`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
#[allow(clippy::too_many_lines)] // Une seule requête SQL, lisible d'un bloc.
pub async fn tableau(
    tx: &mut TransactionTenant,
    filtres: Filtres<'_>,
    limite: i64,
    decalage: i64,
) -> Result<Vec<Groupe>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lues = sqlx::query!(
        r#"WITH j AS (
            SELECT l.montant,
                   CASE WHEN l.devise ~ '^[A-Z]{3}$' THEN l.devise END AS devise,
                   pe.id AS periode_id, pe.debut, pe.fin, pe.exercice_id,
                   dm.demande_id,
                   CASE WHEN dm.demande_id IS NULL THEN 'aucune'
                        WHEN dm.cloture IS NOT NULL THEN dm.cloture
                        WHEN dm.reponses > 0 THEN 'repondue'
                        ELSE 'ouverte' END AS etat
              FROM ligne_releve l
              JOIN LATERAL (
                  SELECT u.brouillon_id, u.nature FROM (
                      SELECT q.brouillon_id, q.nature, q.cree_le, q.id FROM proposition_releve q
                       WHERE q.cabinet_id = l.cabinet_id AND q.dossier_id = l.dossier_id
                         AND q.ligne_releve_id = l.id
                      UNION ALL
                      SELECT r.brouillon_id, 'prelevement', r.cree_le, r.id
                        FROM proposition_prelevement_ligne s
                        JOIN proposition_prelevement r
                          ON r.cabinet_id = s.cabinet_id AND r.dossier_id = s.dossier_id
                         AND r.id = s.proposition_id
                       WHERE s.cabinet_id = l.cabinet_id AND s.dossier_id = l.dossier_id
                         AND s.ligne_releve_id = l.id
                  ) u
                  ORDER BY u.cree_le DESC, u.id DESC LIMIT 1
              ) p ON true
              LEFT JOIN LATERAL (
                  SELECT e.id, e.debut, e.fin, e.exercice_id FROM periode e
                   WHERE e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                     AND l.date BETWEEN e.debut AND e.fin
                   ORDER BY e.debut LIMIT 1
              ) pe ON true
              LEFT JOIN LATERAL (
                  SELECT d.id AS demande_id, c.motif AS cloture,
                         (SELECT count(*) FROM reponse_client r
                           WHERE r.cabinet_id = d.cabinet_id AND r.dossier_id = d.dossier_id
                             AND r.demande_id = d.id) AS reponses
                    FROM demande_client_ligne x
                    JOIN demande_client d
                      ON d.cabinet_id = x.cabinet_id AND d.dossier_id = x.dossier_id
                     AND d.id = x.demande_id
                    LEFT JOIN demande_client_cloture c
                           ON c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                          AND c.demande_id = d.id
                   WHERE x.cabinet_id = l.cabinet_id AND x.dossier_id = l.dossier_id
                     AND x.ligne_releve_id = l.id
                   ORDER BY d.cree_le DESC, d.id DESC LIMIT 1
              ) dm ON true
             WHERE l.cabinet_id = $1 AND l.dossier_id = $2
               AND p.nature = 'attente'
               AND (EXISTS (SELECT 1 FROM ecriture_validee e
                             WHERE e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                               AND e.id = p.brouillon_id)
                    OR EXISTS (SELECT 1 FROM brouillon b
                                WHERE b.cabinet_id = l.cabinet_id AND b.dossier_id = l.dossier_id
                                  AND b.id = p.brouillon_id))
               AND ($3::uuid IS NULL OR pe.exercice_id = $3)
               AND ($4::uuid IS NULL OR pe.id = $4)
        ), g AS (
            SELECT periode_id, debut, fin, exercice_id, devise, etat,
                   count(*) AS lignes,
                   COALESCE(sum(montant) FILTER (WHERE montant > 0), 0) AS entrees,
                   COALESCE(sum(montant) FILTER (WHERE montant < 0), 0) AS sorties,
                   count(DISTINCT demande_id) AS demandes
              FROM j
             WHERE $5::text IS NULL OR etat = $5
             GROUP BY periode_id, debut, fin, exercice_id, devise, etat
        ), s AS (
            SELECT d.periode_id, d.devise, d.etat,
                   sum(x.reponses)::bigint AS reponses, sum(x.pieces)::bigint AS pieces
              FROM (SELECT DISTINCT periode_id, devise, etat, demande_id FROM j
                     WHERE demande_id IS NOT NULL) d
              CROSS JOIN LATERAL (
                  SELECT (SELECT count(*) FROM reponse_client r
                           WHERE r.cabinet_id = $1 AND r.dossier_id = $2
                             AND r.demande_id = d.demande_id) AS reponses,
                         (SELECT count(*) FROM reponse_client_jointe pj
                            JOIN reponse_client r
                              ON r.cabinet_id = pj.cabinet_id AND r.dossier_id = pj.dossier_id
                             AND r.id = pj.reponse_id
                           WHERE pj.cabinet_id = $1 AND pj.dossier_id = $2
                             AND r.demande_id = d.demande_id) AS pieces
              ) x
             GROUP BY d.periode_id, d.devise, d.etat
        )
        SELECT g.periode_id AS "periode_id?", g.debut AS "debut?", g.fin AS "fin?",
               ex.code AS "exercice?", g.devise AS "devise?", g.etat AS "etat!",
               g.lignes AS "lignes!", g.entrees::text AS "entrees!", g.sorties::text AS "sorties!",
               g.demandes AS "demandes!", COALESCE(s.reponses, 0) AS "reponses!",
               COALESCE(s.pieces, 0) AS "pieces!"
          FROM g
          LEFT JOIN s ON s.periode_id IS NOT DISTINCT FROM g.periode_id
                     AND s.devise IS NOT DISTINCT FROM g.devise AND s.etat = g.etat
          LEFT JOIN exercice ex ON ex.cabinet_id = $1 AND ex.dossier_id = $2
                               AND ex.id = g.exercice_id
         ORDER BY g.debut NULLS LAST, g.devise NULLS FIRST,
                  CASE g.etat WHEN 'aucune' THEN 1 WHEN 'ouverte' THEN 2 WHEN 'repondue' THEN 3
                              WHEN 'traitee' THEN 4 ELSE 5 END
         LIMIT $6 OFFSET $7"#,
        cabinet,
        dossier,
        filtres.exercice,
        filtres.periode,
        filtres.etat,
        limite,
        decalage,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues
        .into_iter()
        .map(|l| Groupe {
            periode: l.periode_id.zip(l.debut).zip(l.fin).zip(l.exercice).map(
                |(((id, debut), fin), exercice)| PeriodeLue {
                    id,
                    debut,
                    fin,
                    exercice,
                },
            ),
            devise: l.devise,
            etat: l.etat,
            lignes: l.lignes,
            entrees: decimal_canonique(&l.entrees),
            sorties: decimal_canonique(&l.sorties),
            demandes: l.demandes,
            reponses: l.reponses,
            pieces: l.pieces,
        })
        .collect())
}
