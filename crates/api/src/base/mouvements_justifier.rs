//! Tableau des mouvements à justifier (L4, PR 13b-4 ; spec §9.6 ; ADR 0042, amendement de la PR
//! 13b-4) : **lecture seule**, pour le cabinet, **ligne par ligne** (paginé) avec une **synthèse**
//! par période, devise et état de la demande, calculées à partir de la même requête de base.
//!
//! Une ligne de relevé est « à justifier » au sens de L3 (`docs/lots/L3.md:56`) : sa **dernière**
//! proposition a pour contrepartie le compte d'attente du dossier et son brouillon existe, ou son
//! écriture validée laisse un **résiduel de lettrage** sur le compte d'attente (PR 13b-5) ; le
//! montant porté est alors le **restant à justifier**. Le prédicat est écrit **une seule fois** ([`super::sql_a_justifier`]) et repris par la
//! liste des lignes d'un import (L3), le choix des lignes d'une demande (13b-1) et ce tableau ; un
//! test compare en plus le tableau au statut `a_justifier` de L3 sur un jeu varié. Chaque ligne est
//! rangée dans la **période comptable** du dossier qui contient sa date (`periode`,
//! `debut <= date <= fin` ; une date sans période : « hors période »), et dans l'état de sa
//! **dernière demande** : `aucune`, `ouverte`, `repondue` (au moins une réponse, pas close),
//! `traitee`, `annulee`. Aucune date n'est lue sur une horloge : les périodes sont celles du
//! dossier, aucune valeur de pays n'est écrite ici.
//!
//! La devise est lue comme le font les propositions (`upper(btrim())`, trois lettres) : `xof` et
//! ` XOF ` comptent avec `XOF`. Une devise **absente** du fichier est celle de tenue du dossier
//! (la seule admise en L3) : elle est groupée et filtrée avec la même devise écrite en toutes
//! lettres ; une devise **illisible** reste à part (absente de la réponse).
//!
//! Le contenu des réponses du client (texte libre) n'est **jamais** lu : seulement des **comptes**
//! (réponses, pièces jointes). Le libellé du relevé est un texte du fichier, **réservé au cabinet**
//! et rendu avec ses alertes (F7.6). Chaque requête filtre par cabinet **et** dossier du contexte,
//! en plus de la RLS (ADR 0011).

use time::Date;
use uuid::Uuid;

use super::brouillard::decimal_canonique;
use super::sql_a_justifier::requete;
use super::{ErreurBase, TransactionTenant};

/// États d'une ligne selon sa dernière demande (valeurs du filtre `etat`).
pub const ETATS: [&str; 5] = ["aucune", "ouverte", "repondue", "traitee", "annulee"];

/// Groupes de la synthèse au plus (périodes x devises x états ; au-delà, `complete` est faux).
pub const GROUPES_MAX: i64 = 1_000;

/// Un groupe : période, devise et état de la dernière demande.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Groupe {
    /// Période du dossier, absente pour une date hors de toute période.
    pub periode: Option<PeriodeLue>,
    /// Devise (trois lettres majuscules) : celle du fichier, ou celle du dossier si le fichier
    /// n'en dit pas ; absente seulement si la devise du fichier est illisible.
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
    /// Devise sur trois lettres majuscules (devise lue, normalisée).
    pub devise: Option<&'a str>,
}

/// Une ligne à justifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneTableau {
    /// Identifiant de la ligne de relevé.
    pub id: Uuid,
    /// Date de l'opération.
    pub date: Date,
    /// Libellé du fichier de relevé (texte non fiable : réservé au cabinet, avec ses alertes).
    pub libelle: String,
    /// Alertes du fichier, forme stockée `champ:code,…`.
    pub alertes: String,
    /// Montant **restant à justifier**, signé (entrée positive, sortie négative), décimal
    /// canonique : celui de la ligne, ou le résiduel de lettrage de l'attente d'une écriture
    /// validée partiellement reclassée.
    pub montant: String,
    /// Montant de la ligne de relevé, signé, décimal canonique.
    pub montant_releve: String,
    /// Devise normalisée (trois lettres) ; celle du dossier si le fichier n'en dit pas ; absente
    /// si la devise du fichier est illisible.
    pub devise: Option<String>,
    /// Compte de trésorerie du relevé, avec son numéro de compte et son journal.
    pub compte_tresorerie: Option<CompteLu>,
    /// Période du dossier, absente : hors de toute période.
    pub periode: Option<Uuid>,
    /// État de la dernière demande.
    pub etat: String,
    /// Dernière demande qui cite la ligne.
    pub demande: Option<Uuid>,
}

/// Compte de trésorerie d'une ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompteLu {
    /// Identifiant.
    pub id: Uuid,
    /// Nom du compte de trésorerie.
    pub nom: String,
    /// Numéro du compte comptable.
    pub numero: String,
    /// Code du journal.
    pub journal: String,
}

/// Le tableau : synthèse, page de lignes, total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tableau {
    /// Synthèse par période, devise et état (mêmes filtres que les lignes).
    pub groupes: Vec<Groupe>,
    /// Faux si la synthèse a été tronquée à [`GROUPES_MAX`].
    pub complete: bool,
    /// Lignes de la page, par date puis identifiant.
    pub lignes: Vec<LigneTableau>,
    /// Nombre total de lignes qui répondent aux filtres.
    pub total: i64,
    /// Curseur de la page suivante `(date, identifiant)` de la dernière ligne ; absent à la fin.
    pub suivant: Option<(Date, Uuid)>,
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

/// Requête de base commune (`WITH bornes, j`), suivie de la suite de la requête (même syntaxe que
/// [`requete`]) : paramètres `$1` cabinet, `$2` dossier, `$3` exercice, `$4` période, `$5` état,
/// `$6` devise. Le filtre de date de la période ou de l'exercice demandé est posé **sur la table des
/// lignes**, avant les jointures latérales.
macro_rules! requete_tableau {
    ([$($macro:tt)+] [$($tete:tt)*] $($suite:tt)*) => {
        requete!(
            [$($macro)+] [$($tete)*]
            r#"WITH bornes AS (
            SELECT min(q.debut) AS debut, max(q.fin) AS fin FROM periode q
             WHERE q.cabinet_id = $1 AND q.dossier_id = $2
               AND ($3::uuid IS NULL OR q.exercice_id = $3) AND ($4::uuid IS NULL OR q.id = $4)
        ), j AS (
            SELECT l.id, l.date, l.libelle, l.alertes, "# montant_a_justifier r#" AS montant,
                   l.montant AS montant_releve, l.compte_tresorerie_id,
                   dv.code AS devise, pe.id AS periode_id, pe.debut, pe.fin, pe.exercice_id,
                   dm.demande_id, et.etat
              FROM ligne_releve l
             CROSS JOIN bornes b
             CROSS JOIN LATERAL (
                 SELECT CASE WHEN NULLIF(btrim(l.devise), '') IS NULL THEN d.devise_tenue
                             WHEN upper(btrim(l.devise)) ~ '^[A-Z]{3}$'
                             THEN upper(btrim(l.devise)) END AS code
                   FROM dossier d WHERE d.cabinet_id = l.cabinet_id AND d.id = l.dossier_id
             ) dv "# derniere_proposition r#"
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
             CROSS JOIN LATERAL (
                 SELECT CASE WHEN dm.demande_id IS NULL THEN 'aucune'
                             WHEN dm.cloture IS NOT NULL THEN dm.cloture
                             WHEN dm.reponses > 0 THEN 'repondue'
                             ELSE 'ouverte' END AS etat
             ) et
             WHERE l.cabinet_id = $1 AND l.dossier_id = $2
               AND ($3::uuid IS NULL AND $4::uuid IS NULL
                    OR l.date BETWEEN b.debut AND b.fin)
               AND ($6::text IS NULL OR dv.code = $6)
               AND "# a_justifier r#"
               AND ($3::uuid IS NULL OR pe.exercice_id = $3)
               AND ($4::uuid IS NULL OR pe.id = $4)
               AND ($5::text IS NULL OR et.etat = $5)
        )"#
            $($suite)*
        )
    };
}

/// Le tableau : la synthèse (jusqu'à [`GROUPES_MAX`] groupes, par période croissante, hors période
/// en dernier, devise puis état), une page de `limite` lignes (ordre `date, id`) après le curseur
/// `apres`, et le total des lignes. **À appeler dans une transaction à instantané unique**
/// ([`super::ouvrir_transaction_lecture`], `REPEATABLE READ` en lecture seule) : les trois lectures
/// voient alors le même état.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
#[allow(clippy::too_many_lines)] // Trois requêtes SQL sur la même base, lisibles d'un bloc.
pub async fn tableau(
    tx: &mut TransactionTenant,
    filtres: Filtres<'_>,
    limite: i64,
    apres: Option<(Date, Uuid)>,
) -> Result<Tableau, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let Filtres {
        exercice,
        periode,
        etat,
        devise,
    } = filtres;
    let mut groupes = requete_tableau!(
        [sqlx::query!] []
            r#", g AS (
            SELECT periode_id, debut, fin, exercice_id, devise, etat,
                   count(*) AS lignes,
                   COALESCE(sum(montant) FILTER (WHERE montant > 0), 0) AS entrees,
                   COALESCE(sum(montant) FILTER (WHERE montant < 0), 0) AS sorties,
                   count(DISTINCT demande_id) AS demandes
              FROM j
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
         LIMIT $7"#
        ;
        cabinet,
        dossier,
        exercice,
        periode,
        etat,
        devise,
        GROUPES_MAX + 1,
    )
    .fetch_all(tx.connexion())
    .await?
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
    .collect::<Vec<_>>();
    let complete = i64::try_from(groupes.len()).is_ok_and(|n| n <= GROUPES_MAX);
    groupes.truncate(usize::try_from(GROUPES_MAX).unwrap_or(0));

    let total = requete_tableau!(
        [sqlx::query_scalar!] []
        r#" SELECT count(*) AS "total!" FROM j"#
        ;
        cabinet,
        dossier,
        exercice,
        periode,
        etat,
        devise,
    )
    .fetch_one(tx.connexion())
    .await?;

    let (apres_date, apres_id) = apres.unzip();
    let mut lignes = requete_tableau!(
        [sqlx::query!] []
            r#"
        SELECT j.id, j.date, j.libelle, j.alertes, j.montant::text AS "montant!",
               j.montant_releve::text AS "montant_releve!", j.devise,
               j.periode_id AS "periode_id?", j.etat AS "etat!", j.demande_id AS "demande_id?",
               ct.id AS "compte_id?", ct.nom AS "compte_nom?", c.numero AS "compte_numero?",
               jo.code AS "journal_code?"
          FROM j
          LEFT JOIN compte_tresorerie ct
                 ON ct.cabinet_id = $1 AND ct.dossier_id = $2 AND ct.id = j.compte_tresorerie_id
          LEFT JOIN compte c
                 ON c.cabinet_id = ct.cabinet_id AND c.dossier_id = ct.dossier_id
                AND c.id = ct.compte_id
          LEFT JOIN journal jo
                 ON jo.cabinet_id = ct.cabinet_id AND jo.dossier_id = ct.dossier_id
                AND jo.id = ct.journal_id
         WHERE $7::date IS NULL OR (j.date, j.id) > ($7::date, $8::uuid)
         ORDER BY j.date, j.id
         LIMIT $9"#
        ;
        cabinet,
        dossier,
        exercice,
        periode,
        etat,
        devise,
        apres_date,
        apres_id,
        limite + 1,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| LigneTableau {
        id: l.id,
        date: l.date,
        libelle: l.libelle,
        alertes: l.alertes,
        montant: decimal_canonique(&l.montant),
        montant_releve: decimal_canonique(&l.montant_releve),
        devise: l.devise,
        compte_tresorerie: l
            .compte_id
            .zip(l.compte_nom)
            .zip(l.compte_numero)
            .zip(l.journal_code)
            .map(|(((id, nom), numero), journal)| CompteLu {
                id,
                nom,
                numero,
                journal,
            }),
        periode: l.periode_id,
        etat: l.etat,
        demande: l.demande_id,
    })
    .collect::<Vec<_>>();
    let suite = i64::try_from(lignes.len()).is_ok_and(|n| n > limite);
    lignes.truncate(usize::try_from(limite).unwrap_or(0));
    let suivant = suite
        .then(|| lignes.last().map(|l| (l.date, l.id)))
        .flatten();
    Ok(Tableau {
        groupes,
        complete,
        lignes,
        total,
        suivant,
    })
}
