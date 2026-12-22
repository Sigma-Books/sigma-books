//! Lectures et écritures du doublon logique (L4, PR 10 ; migrations `0630` à `0633` ; ADR 0040
//! points 2 à 5, ADR 0037 point 2).
//!
//! Tout se passe sous le rôle `sigma_ia`, dans la transaction du contexte de tenant du dossier :
//! **lecture** des extractions des **autres pièces du même dossier** dont le total est voisin de
//! celui de la pièce ; **ajout** d'une proposition de doublon. Aucune requête ne modifie ni ne
//! supprime : `sigma_ia` n'en a pas le droit (catalogue `acteur_ia.toml`). Niveau « requête » de
//! l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le dossier du contexte, en
//! plus de la RLS ; **aucune requête ne compare deux dossiers**, et le nombre ou la durée de la
//! réponse ne dépendent que du dossier (ADR 0040 point 4, F3.5).

use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};
use crate::doublon::DoublonPropose;

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c
        .id_dossier()
        .ok_or(ErreurBase::Donnee("doublon hors du contexte d'un dossier"))?;
    Ok((c.id_cabinet(), dossier))
}

/// Extraction d'une autre pièce du dossier, candidate à la comparaison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidat {
    /// Pièce du dossier.
    pub piece: Uuid,
    /// Code du type de document de sa dernière extraction.
    pub type_document: String,
    /// Sortie validée (JSON) : à **revalider** avant tout emploi. Son tiers n'est **pas** lu dans
    /// `proposition_ia` (absent d'une pièce rangée en manuel, donc dépendant de l'ordre de
    /// traitement) : l'appelant le retrouve comme celui de la pièce courante.
    pub donnees: String,
}

/// Candidats lus, et si la lecture a été **bornée** (il y en avait davantage).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Candidats {
    /// Les plus pertinents d'abord (voir [`sql_candidats`]).
    pub liste: Vec<Candidat>,
    /// Vrai si la borne a écarté des candidats : le signal est tracé à l'audit (sans valeur).
    pub tronque: bool,
}

/// **Un seul** texte pour la requête des candidats (la macro) : la fonction l'exécute et le test de
/// plan l'`EXPLAIN` par [`sql_candidats`] (jamais une copie). Dernières extractions des autres pièces non écartées du dossier,
/// du même type de document (donc de mêmes nature et nature de pièce), de la devise de tenue (ou sans
/// devise lue) et dont la **partie entière** du total est à moins d'une unité de celle de la pièce
/// (colonne entière `total_unite` : sous la RLS, seule une comparaison *leakproof* sert de condition
/// d'index, `0632`). Ordre de **pertinence** : même numéro (à la casse et aux séparateurs près,
/// approximation ASCII de la normalisation de `compta-core`, qui décide ensuite) d'abord, puis total
/// le plus proche, puis identifiant. La date, facultative, n'entre pas dans l'ordre (la fenêtre
/// est un filtre de `compta-core`). Paramètres : 1 cabinet, 2 dossier, 3 pièce exclue, 4 type, 5 partie
/// entière du total, 6 devise, 7 numéro normalisé, 8 total, 9 limite.
macro_rules! requete_candidats {
    ($($arg:expr),* $(,)?) => {
        sqlx::query!(
            "SELECT e.piece_id, e.type_document, e.donnees::text AS \"donnees!\" \
    FROM extraction e \
    JOIN piece pc ON pc.cabinet_id = e.cabinet_id AND pc.dossier_id = e.dossier_id \
        AND pc.id = e.piece_id \
    WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND e.etape = 'extraction' \
      AND e.piece_id <> $3 AND e.type_document = $4 \
      AND e.total_unite BETWEEN ($5::bigint - 1) AND ($5::bigint + 1) \
      AND (e.devise IS NULL OR e.devise = $6) AND pc.ecartee_le IS NULL \
      AND e.tentative = (SELECT max(x.tentative) FROM extraction x \
          WHERE x.cabinet_id = e.cabinet_id AND x.dossier_id = e.dossier_id \
            AND x.piece_id = e.piece_id AND x.etape = 'extraction') \
    ORDER BY (regexp_replace(lower(coalesce(e.donnees ->> 'numero', '')), '[^a-z0-9]', '', 'g') = $7) DESC, \
             abs(e.total_ttc - $8::text::numeric), e.piece_id \
    LIMIT $9",
            $($arg),*
        )
    };
}

/// Le SQL de [`candidats_du_dossier`], **le même texte** que celui qu'elle exécute (la requête est
/// vérifiée à la compilation par `query!` ; le test de plan l'`EXPLAIN`).
#[doc(hidden)]
#[must_use]
pub fn sql_candidats() -> String {
    use sqlx::Execute as _;
    requete_candidats!(
        Uuid::nil(),
        Uuid::nil(),
        Uuid::nil(),
        "",
        0_i64,
        "",
        "",
        String::new(),
        0_i64
    )
    .sql()
    .as_str()
    .to_owned()
}

/// Dernières extractions des **autres pièces non écartées du dossier du contexte** candidates au
/// doublon de la pièce (`numero` : celui de la pièce, déjà normalisé), selon [`sql_candidats`], au
/// plus `limite`. Une lecture bornée est **signalée** (`tronque`), jamais silencieuse.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn candidats_du_dossier(
    tx: &mut TransactionTenant,
    hors_piece: Uuid,
    type_document: &str,
    devise: &str,
    total: Decimal,
    numero: &str,
    limite: i64,
) -> Result<Candidats, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    // Un total hors des bornes de la colonne (`numeric(20, 8)`) n'a, par construction, aucun voisin.
    let Ok(unite) = i64::try_from(total.floor()) else {
        return Ok(Candidats::default());
    };
    let lignes = requete_candidats!(
        cabinet.uuid(),
        dossier.uuid(),
        hors_piece,
        type_document,
        unite,
        devise,
        numero,
        total.to_string(),
        limite.saturating_add(1),
    )
    .fetch_all(tx.connexion())
    .await?;
    let tronque = i64::try_from(lignes.len()).is_ok_and(|n| n > limite);
    let mut liste: Vec<Candidat> = lignes
        .into_iter()
        .map(|l| Candidat {
            piece: l.piece_id,
            type_document: l.type_document,
            donnees: l.donnees,
        })
        .collect();
    liste.truncate(usize::try_from(limite).unwrap_or(usize::MAX));
    Ok(Candidats { liste, tronque })
}

/// Inscrit un doublon proposé (ajout seul). Une paire déjà proposée pour la même couche (autre
/// tentative, autre ordre de traitement) n'ajoute rien : rend `false`.
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_doublon(
    tx: &mut TransactionTenant,
    d: &DoublonPropose,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query!(
        "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
                                    proposition, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (cabinet_id, dossier_id, piece_a, piece_b, couche) DO NOTHING",
        cabinet.uuid(),
        dossier.uuid(),
        d.piece_a,
        d.piece_b,
        d.couche,
        d.motif,
        d.proposition,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}
