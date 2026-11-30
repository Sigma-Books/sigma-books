//! États de rapprochement en base (L3-23, PR 13b ; migration `0585` ; ADR 0034 point 9 et
//! précisions de la PR 13b) : lectures qui alimentent le calcul de l'état à une date (lignes de
//! relevé, lignes d'écriture confiées au registre, solde d'ouverture comptable, premier relevé,
//! empreintes des relevés), inscription en ajout seul d'un état figé, lecture paginée, recherche
//! des états qui couvrent un pointage (avertissement `pointage_fige`).
//!
//! Le calcul est celui de `compta_core::rapprochement` ; ce module ne fait que lire et écrire,
//! filtré par le cabinet et le dossier du contexte en plus de la RLS (ADR 0011).

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::super::brouillard::{DeviseStockee, decimal_canonique};
use super::super::lettrage::LigneLue;
use super::super::{ErreurBase, TransactionTenant};
use super::{LigneReleveLue, contexte};

/// Premier relevé importé du compte de trésorerie (celui dont la première ligne est la plus
/// ancienne, puis le premier importé) : date de départ du rapprochement et solde de début.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PremierReleve {
    /// Date de sa première ligne : départ du rapprochement.
    pub depart: Date,
    /// Solde de début (décimal canonique), s'il est connu.
    pub solde_debut: Option<String>,
    /// `declares` ou `lus`, s'il est connu.
    pub source: Option<String>,
}

/// Premier relevé du compte, s'il en existe un avec au moins une ligne.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn premier_releve(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    rang_imports: i64,
) -> Result<Option<PremierReleve>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lu = sqlx::query!(
        r#"SELECT x.depart AS "depart!", x.solde_debut, x.source_soldes
             FROM (SELECT i.rang, i.solde_debut::text AS solde_debut, i.source_soldes,
                          (SELECT min(l.date) FROM ligne_releve l
                            WHERE l.cabinet_id = i.cabinet_id AND l.dossier_id = i.dossier_id
                              AND l.import_id = i.id) AS depart
                     FROM releve_import i
                    WHERE i.cabinet_id = $1 AND i.dossier_id = $2
                      AND i.compte_tresorerie_id = $3 AND i.rang <= $4) x
            WHERE x.depart IS NOT NULL
            ORDER BY x.depart, x.rang
            LIMIT 1"#,
        cabinet,
        dossier,
        compte_tresorerie,
        rang_imports,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(lu.map(|l| PremierReleve {
        depart: l.depart,
        solde_debut: l.solde_debut.map(|s| decimal_canonique(&s)),
        source: l.source_soldes,
    }))
}

/// Dernier rang d'opération du registre de pointage du compte, **sans verrou** (lecture dans un
/// instantané) : 0 sans compteur.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn dernier_rang(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT dernier_rang FROM compteur_pointage \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3",
        cabinet,
        dossier,
        compte_tresorerie,
    )
    .fetch_optional(tx.connexion())
    .await?
    .unwrap_or(0))
}

/// Bornes de ce qu'un état lit : dernier rang d'import du compte et dernier rang de la chaîne des
/// écritures validées du dossier (0 sans compteur ni écriture). Lues après le verrou du compteur
/// (figement) ou dans un instantané (lecture) : un import ou une écriture de rang supérieur n'est
/// pas lu ; une validation concurrente prend un rang supérieur (tête de chaîne `FOR UPDATE`, ADR
/// 0020) et n'est donc jamais lue à moitié.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn bornes(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
) -> Result<(i64, i64), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let b = sqlx::query!(
        r#"SELECT
             COALESCE((SELECT imports FROM compteur_pointage
                        WHERE cabinet_id = $1 AND dossier_id = $2
                          AND compte_tresorerie_id = $3), 0)::int8 AS "imports!",
             COALESCE((SELECT max(rang) FROM ecriture_validee
                        WHERE cabinet_id = $1 AND dossier_id = $2), 0)::int8 AS "chaine!""#,
        cabinet,
        dossier,
        compte_tresorerie,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok((b.imports, b.chaine))
}

/// Lignes de relevé du compte de trésorerie datées au plus tard `au`, des imports de rang au plus
/// `rang_imports`, par date puis identifiant, `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_releve_au(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    au: Date,
    rang_imports: i64,
    limite: i64,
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
             JOIN releve_import i
               ON i.cabinet_id = l.cabinet_id AND i.dossier_id = l.dossier_id
              AND i.id = l.import_id
            WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.compte_tresorerie_id = $3
              AND l.date <= $4 AND i.rang <= $6
            ORDER BY l.date, l.id
            LIMIT $5"#,
        cabinet,
        dossier,
        compte_tresorerie,
        au,
        limite,
        rang_imports,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues.into_iter().map(|l| ligne_releve!(l)).collect())
}

/// Lignes d'écriture validées du compte `numero` datées au plus tard `au` **confiées au
/// registre** du rapprochement : celles datées du `depart` ou après (toutes s'il n'y a pas de
/// départ) hors journal d'à-nouveaux, et toute ligne citée par un pointage non rompu. Par rang de
/// chaîne puis position, `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_comptables_au(
    tx: &mut TransactionTenant,
    numero: &str,
    (au, depart, rang_chaine): (Date, Option<Date>, i64),
    limite: i64,
) -> Result<Vec<LigneLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lues = sqlx::query!(
        r#"SELECT l.ecriture_id, l.position, e.rang, e.numero, e.date_comptable,
                  c.id AS compte_id, l.compte_numero, l.sens, l.montant::text AS "montant!",
                  l.devise, l.montant_devise::text AS montant_devise, l.cours::text AS cours,
                  l.tiers_id
             FROM ecriture_validee_ligne l
             JOIN ecriture_validee e
               ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
              AND e.id = l.ecriture_id
             JOIN journal j
               ON j.cabinet_id = e.cabinet_id AND j.dossier_id = e.dossier_id
              AND j.id = e.journal_id
             JOIN compte c
               ON c.cabinet_id = l.cabinet_id AND c.dossier_id = l.dossier_id
              AND c.numero = l.compte_numero
            WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.compte_numero = $3
              AND e.date_comptable <= $4 AND e.rang <= $7
              AND ((j.type <> 'a_nouveaux'
                    AND ($5::date IS NULL OR e.date_comptable >= $5))
                   OR EXISTS (SELECT 1 FROM pointage_ecriture k
                               WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                 AND k.ecriture_id = l.ecriture_id AND k.position = l.position
                                 AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                                  WHERE r.cabinet_id = k.cabinet_id
                                                    AND r.dossier_id = k.dossier_id
                                                    AND r.pointage_id = k.pointage_id)))
            ORDER BY e.rang, l.position
            LIMIT $6"#,
        cabinet,
        dossier,
        numero,
        au,
        depart,
        limite,
        rang_chaine,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues
        .into_iter()
        .map(|l| LigneLue {
            ecriture_id: l.ecriture_id,
            position: l.position,
            rang: l.rang,
            numero: l.numero,
            date: l.date_comptable,
            compte_id: l.compte_id,
            compte: l.compte_numero,
            sens: l.sens,
            montant: decimal_canonique(&l.montant),
            devise: match (l.devise, l.montant_devise, l.cours) {
                (Some(code), Some(montant), Some(cours)) => Some(DeviseStockee {
                    code,
                    montant,
                    cours,
                }),
                _ => None,
            },
            tiers: l.tiers_id,
        })
        .collect())
}

/// Lignes d'écriture **hors registre** (complément exact de [`lignes_comptables_au`]) : leur solde
/// et la présence d'à-nouveaux ou de lignes d'un exercice antérieur à celui de la date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HorsRegistre {
    /// Solde (débit positif, décimal canonique).
    pub solde: String,
    /// Une ligne au moins vient d'un journal d'à-nouveaux.
    pub a_nouveaux: bool,
    /// Une ligne au moins est datée avant le début de l'exercice qui contient la date.
    pub exercice_anterieur: bool,
}

/// Lignes d'écriture validées du compte `numero` datées au plus tard `au`, de rang de chaîne au
/// plus `rang_chaine`, **non confiées** au registre (à-nouveaux et lignes antérieures au départ,
/// non pointées) : voir [`HorsRegistre`].
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn hors_registre(
    tx: &mut TransactionTenant,
    numero: &str,
    (au, depart, rang_chaine): (Date, Option<Date>, i64),
) -> Result<HorsRegistre, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let h = sqlx::query!(
        r#"SELECT COALESCE(sum(CASE WHEN x.sens = 'debit' THEN x.montant ELSE -x.montant END), 0)
                  ::text AS "solde!",
                  COALESCE(bool_or(x.a_nouveaux), false) AS "a_nouveaux!",
                  COALESCE(bool_or(x.date_comptable < (
                      SELECT min(f.debut) FROM exercice f
                       WHERE f.cabinet_id = $1 AND f.dossier_id = $2
                         AND f.debut <= $4 AND f.fin >= $4)), false) AS "anterieur!"
             FROM (SELECT l.sens, l.montant, e.date_comptable,
                          (j.type = 'a_nouveaux') AS a_nouveaux
                     FROM ecriture_validee_ligne l
                     JOIN ecriture_validee e
                       ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                      AND e.id = l.ecriture_id
                     JOIN journal j
                       ON j.cabinet_id = e.cabinet_id AND j.dossier_id = e.dossier_id
                      AND j.id = e.journal_id
                    WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.compte_numero = $3
                      AND e.date_comptable <= $4 AND e.rang <= $6
                      AND NOT ((j.type <> 'a_nouveaux'
                                AND ($5::date IS NULL OR e.date_comptable >= $5))
                               OR EXISTS (SELECT 1 FROM pointage_ecriture k
                                           WHERE k.cabinet_id = l.cabinet_id
                                             AND k.dossier_id = l.dossier_id
                                             AND k.ecriture_id = l.ecriture_id
                                             AND k.position = l.position
                                             AND NOT EXISTS (
                                                 SELECT 1 FROM pointage_rupture r
                                                  WHERE r.cabinet_id = k.cabinet_id
                                                    AND r.dossier_id = k.dossier_id
                                                    AND r.pointage_id = k.pointage_id)))) x"#,
        cabinet,
        dossier,
        numero,
        au,
        depart,
        rang_chaine,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(HorsRegistre {
        solde: decimal_canonique(&h.solde),
        a_nouveaux: h.a_nouveaux,
        exercice_anterieur: h.anterieur,
    })
}

/// Empreintes (SHA-256) des fichiers des relevés du compte qui ont au moins une ligne datée au
/// plus tard `au`, croissantes, sans doublon.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn empreintes_releves_au(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    au: Date,
    rang_imports: i64,
) -> Result<Vec<Vec<u8>>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT DISTINCT i.empreinte_fichier FROM releve_import i \
         WHERE i.cabinet_id = $1 AND i.dossier_id = $2 AND i.compte_tresorerie_id = $3 \
           AND i.rang <= $5 AND EXISTS (SELECT 1 FROM ligne_releve l \
                        WHERE l.cabinet_id = i.cabinet_id AND l.dossier_id = i.dossier_id \
                          AND l.import_id = i.id AND l.date <= $4) \
         ORDER BY i.empreinte_fichier",
        cabinet,
        dossier,
        compte_tresorerie,
        au,
        rang_imports,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// État figé à inscrire (montants en décimal canonique, ceux de la pièce).
#[derive(Debug, Clone)]
pub struct NouvelEtat<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Date de l'état.
    pub date: Date,
    /// Dernier rang du registre pris en compte (celui du compteur, verrouillé).
    pub rang_registre: i64,
    /// Dernier rang d'import du compte pris en compte.
    pub rang_imports: i64,
    /// Dernier rang de la chaîne des écritures validées pris en compte.
    pub rang_chaine: i64,
    /// Soldes d'ouverture du relevé et comptable.
    pub ouverture: (&'a str, &'a str),
    /// Soldes du relevé et comptable.
    pub soldes: (&'a str, &'a str),
    /// Parties non pointées du relevé et comptables.
    pub non_pointe: (&'a str, &'a str),
    /// Écart.
    pub ecart: &'a str,
    /// Nombres de suspens du relevé et comptables.
    pub suspens: (i32, i32),
    /// Pièce interne `etat-rapprochement-v1`.
    pub piece: Uuid,
    /// Instant du figement.
    pub instant: OffsetDateTime,
}

/// Inscrit un état figé ; l'auteur est l'utilisateur du contexte. Le déclencheur de `0585`
/// contrôle le rang du registre (sous le compteur) et la pièce interne.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (contrainte, déclencheur).
pub async fn inserer_etat(
    tx: &mut TransactionTenant,
    n: &NouvelEtat<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO etat_rapprochement (cabinet_id, dossier_id, id, compte_tresorerie_id, \
         date_etat, rang_registre, ouverture_releve, ouverture_comptable, solde_releve, \
         solde_comptable, non_pointe_releve, non_pointe_comptable, ecart, suspens_releve, \
         suspens_comptable, piece_id, fige_par, fige_le, rang_imports, rang_chaine) \
         VALUES ($1, $2, $3, $4, $5, $6, $7::text::numeric, $8::text::numeric, \
         $9::text::numeric, $10::text::numeric, $11::text::numeric, $12::text::numeric, \
         $13::text::numeric, $14, $15, $16, $17, $18, $19, $20)",
        cabinet,
        dossier,
        n.id,
        n.compte_tresorerie_id,
        n.date,
        n.rang_registre,
        n.ouverture.0,
        n.ouverture.1,
        n.soldes.0,
        n.soldes.1,
        n.non_pointe.0,
        n.non_pointe.1,
        n.ecart,
        n.suspens.0,
        n.suspens.1,
        n.piece,
        auteur,
        n.instant,
        n.rang_imports,
        n.rang_chaine,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// État figé relu (montants en décimal canonique).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatLu {
    /// Identifiant.
    pub id: Uuid,
    /// Date de l'état.
    pub date: Date,
    /// Dernier rang du registre pris en compte.
    pub rang_registre: i64,
    /// Dernier rang d'import du compte pris en compte.
    pub rang_imports: i64,
    /// Dernier rang de la chaîne des écritures validées pris en compte.
    pub rang_chaine: i64,
    /// Soldes d'ouverture du relevé et comptable.
    pub ouverture: (String, String),
    /// Soldes du relevé et comptable.
    pub soldes: (String, String),
    /// Parties non pointées du relevé et comptables.
    pub non_pointe: (String, String),
    /// Écart.
    pub ecart: String,
    /// Nombres de suspens.
    pub suspens: (i32, i32),
    /// Pièce interne.
    pub piece: Uuid,
    /// Empreinte de la pièce (hexadécimal minuscule).
    pub empreinte: String,
    /// Auteur.
    pub fige_par: Uuid,
    /// Instant.
    pub fige_le: OffsetDateTime,
}

/// États figés du compte de trésorerie, par date **décroissante** puis identifiant décroissant,
/// strictement après la clé `apres` (date, identifiant), `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn etats(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    apres: Option<(Date, Uuid)>,
    limite: i64,
) -> Result<Vec<EtatLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lus = sqlx::query!(
        r#"SELECT e.id, e.date_etat, e.rang_registre, e.rang_imports, e.rang_chaine,
                  e.ouverture_releve::text AS "ouverture_releve!",
                  e.ouverture_comptable::text AS "ouverture_comptable!",
                  e.solde_releve::text AS "solde_releve!",
                  e.solde_comptable::text AS "solde_comptable!",
                  e.non_pointe_releve::text AS "non_pointe_releve!",
                  e.non_pointe_comptable::text AS "non_pointe_comptable!",
                  e.ecart::text AS "ecart!", e.suspens_releve, e.suspens_comptable, e.piece_id,
                  encode(p.empreinte, 'hex') AS "empreinte!", e.fige_par, e.fige_le
             FROM etat_rapprochement e
             JOIN piece p
               ON p.cabinet_id = e.cabinet_id AND p.dossier_id = e.dossier_id
              AND p.id = e.piece_id
            WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND e.compte_tresorerie_id = $3
              AND ($4::date IS NULL OR (e.date_etat, e.id) < ($4, $5))
            ORDER BY e.date_etat DESC, e.id DESC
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
    Ok(lus
        .into_iter()
        .map(|e| EtatLu {
            id: e.id,
            date: e.date_etat,
            rang_registre: e.rang_registre,
            rang_imports: e.rang_imports,
            rang_chaine: e.rang_chaine,
            ouverture: (
                decimal_canonique(&e.ouverture_releve),
                decimal_canonique(&e.ouverture_comptable),
            ),
            soldes: (
                decimal_canonique(&e.solde_releve),
                decimal_canonique(&e.solde_comptable),
            ),
            non_pointe: (
                decimal_canonique(&e.non_pointe_releve),
                decimal_canonique(&e.non_pointe_comptable),
            ),
            ecart: decimal_canonique(&e.ecart),
            suspens: (e.suspens_releve, e.suspens_comptable),
            piece: e.piece_id,
            empreinte: e.empreinte,
            fige_par: e.fige_par,
            fige_le: e.fige_le,
        })
        .collect())
}

/// Vrai si un état figé du compte couvre le pointage de rang `rang` dont la ligne la plus
/// récente est datée `date_max` : son registre contenait le pointage (rang au plus
/// `rang_registre`) et toutes ses lignes étaient datées au plus tard la date de l'état. Le
/// pointage n'était pas rompu (une rupture est unique et c'est elle qu'on inscrit).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pointage_fige(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    rang: i64,
    date_max: Date,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM etat_rapprochement
                           WHERE cabinet_id = $1 AND dossier_id = $2
                             AND compte_tresorerie_id = $3 AND rang_registre >= $4
                             AND date_etat >= $5) AS "fige!""#,
        cabinet,
        dossier,
        compte_tresorerie,
        rang,
        date_max,
    )
    .fetch_one(tx.connexion())
    .await?)
}
