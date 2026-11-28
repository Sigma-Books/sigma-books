//! Lectures en bloc des éditions de tiers (L3-20, PR 10 de `docs/lots/L3.md` ; ADR 0033, points 4
//! et 5) : écritures validées et brouillons **qui portent au moins une ligne de tiers**, datés dans
//! une plage, avec les échéances de leurs lignes (initiale copiée à la validation, révisions),
//! que `compta-core` (`editions_tiers`) agrège ensuite. Aucune migration : lecture seule des
//! tables de L2 et de L3 (`0512` à `0514`).
//!
//! Mêmes règles que les lectures des éditions de L2 ([`super::editions`]) : l'appelant ouvre une
//! transaction à **instantané unique** ([`super::ouvrir_transaction_lecture`]) ; chaque requête
//! filtre par le cabinet et le dossier du contexte, sous RLS ; le nombre d'écritures lues est
//! **borné** (réglage `editions_ecritures_max`) et chaque lecture en demande une de plus pour
//! savoir s'il y en avait davantage. Les montants passent en texte décimal exact (`NUMERIC` en
//! base, jamais de flottant). Aucune requête n'écrit.

use std::collections::HashMap;

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::brouillard::{ContenuStocke, LigneStockee};
use super::echeancier::RevisionLue;
use super::editions::{Colonnes, Lecture, ValideeLue, ligne_lue, tenant};
use super::validation::hex;
use super::{ErreurBase, TransactionTenant};

/// Écriture validée relue pour une édition de tiers : identifiant, rang de chaîne (clé des lignes
/// du lettrage, ADR 0032) et colonnes de reconstitution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValideeTiers {
    /// Identifiant de l'écriture.
    pub id: Uuid,
    /// Rang de chaîne (unique par dossier, ADR 0020).
    pub rang: i64,
    /// Colonnes, lignes (dans l'ordre des positions) et empreintes des pièces.
    pub ecriture: ValideeLue,
}

/// Brouillon relu pour une édition provisoire : contenu et échéance saisie de chaque ligne
/// (`brouillon_ligne.date_echeance`), dans l'ordre des lignes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrouillonTiers {
    /// Contenu stocké.
    pub contenu: ContenuStocke,
    /// Échéance saisie, ligne par ligne (même ordre que `contenu.lignes`).
    pub echeances: Vec<Option<Date>>,
}

/// Échéances des lignes de tiers d'un ensemble d'écritures validées.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Echeances {
    /// Échéance initiale copiée à la validation (`echeance_ligne`), par (écriture, position).
    pub initiales: HashMap<(Uuid, i16), Date>,
    /// Révisions (`echeance_report`), par écriture, dans l'ordre (position, rang).
    pub revisions: HashMap<Uuid, Vec<RevisionLue>>,
}

/// Écritures validées du dossier du contexte datées dans `[du, au]` qui portent au moins une
/// ligne de tiers (de l'un de `tiers` s'il est donné), dans l'ordre (date comptable, numéro),
/// au plus `borne`.
///
/// # Errors
/// Contexte sans dossier, ligne relue incohérente, erreur de PostgreSQL.
#[allow(clippy::too_many_lines)]
pub async fn validees_de_tiers(
    tx: &mut TransactionTenant,
    du: Date,
    au: Date,
    tiers: Option<&[Uuid]>,
    borne: i64,
) -> Result<Lecture<ValideeTiers>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let filtre: Option<Vec<Uuid>> = tiers.map(<[Uuid]>::to_vec);
    let entetes = sqlx::query!(
        r#"
        SELECT e.id, e.rang, e.numero, j.code AS journal, e.date_comptable,
               e.date_valeur_comptable, e.libelle, e.version_parametres, e.date_validation,
               o.numero AS "origine_numero?"
        FROM ecriture_validee e
        JOIN journal j ON j.cabinet_id = e.cabinet_id AND j.dossier_id = e.dossier_id
                      AND j.id = e.journal_id
        LEFT JOIN ecriture_validee o ON o.cabinet_id = e.cabinet_id
                                    AND o.dossier_id = e.dossier_id AND o.id = e.origine_id
        WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND e.date_comptable BETWEEN $3 AND $4
          AND EXISTS (
            SELECT 1 FROM ecriture_validee_ligne t
            WHERE t.cabinet_id = e.cabinet_id AND t.dossier_id = e.dossier_id
              AND t.ecriture_id = e.id AND t.tiers_id IS NOT NULL
              AND ($5::uuid[] IS NULL OR t.tiers_id = ANY($5::uuid[])))
        ORDER BY e.date_comptable, e.numero
        LIMIT $6
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        du,
        au,
        filtre.as_deref(),
        borne.saturating_add(1),
    )
    .fetch_all(tx.connexion())
    .await?;
    let borne = usize::try_from(borne).unwrap_or(usize::MAX);
    let depasse = entetes.len() > borne;
    let entetes: Vec<_> = entetes.into_iter().take(borne).collect();
    let ids: Vec<Uuid> = entetes.iter().map(|e| e.id).collect();
    let lignes = sqlx::query!(
        r#"
        SELECT l.ecriture_id, l.compte_numero, l.sens, l.montant::text AS "montant!", l.devise,
               l.montant_devise::text AS montant_devise, l.cours::text AS cours, l.tiers_id,
               l.fiscal_nature, l.fiscal_sens, l.fiscal_regime,
               l.fiscal_taux::text AS fiscal_taux, l.fiscal_exigibilite, l.fiscal_motif
        FROM ecriture_validee_ligne l
        WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.ecriture_id = ANY($3)
        ORDER BY l.ecriture_id, l.position
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let pieces = sqlx::query!(
        r#"
        SELECT v.ecriture_id, p.empreinte
        FROM ecriture_validee_piece v
        JOIN piece p ON p.cabinet_id = v.cabinet_id AND p.dossier_id = v.dossier_id
                    AND p.id = v.piece_id
        WHERE v.cabinet_id = $1 AND v.dossier_id = $2 AND v.ecriture_id = ANY($3)
        ORDER BY v.ecriture_id, v.position
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut empreintes: HashMap<Uuid, Vec<String>> = HashMap::new();
    for p in pieces {
        empreintes
            .entry(p.ecriture_id)
            .or_default()
            .push(hex(&p.empreinte));
    }
    let mut par_ecriture: HashMap<Uuid, Vec<LigneStockee>> = HashMap::new();
    for l in lignes {
        let ligne = ligne_lue(Colonnes {
            compte: l.compte_numero,
            sens: l.sens,
            montant: l.montant,
            devise: l.devise,
            montant_devise: l.montant_devise,
            cours: l.cours,
            tiers: l.tiers_id,
            nature: l.fiscal_nature,
            sens_fiscal: l.fiscal_sens,
            regime: l.fiscal_regime,
            taux: l.fiscal_taux,
            exigibilite: l.fiscal_exigibilite,
            motif: l.fiscal_motif,
        })?;
        par_ecriture.entry(l.ecriture_id).or_default().push(ligne);
    }
    let elements = entetes
        .into_iter()
        .map(|e| ValideeTiers {
            id: e.id,
            rang: e.rang,
            ecriture: ValideeLue {
                lignes: par_ecriture.remove(&e.id).unwrap_or_default(),
                empreintes: empreintes.remove(&e.id).unwrap_or_default(),
                numero: e.numero,
                journal: e.journal,
                date: e.date_comptable,
                date_valeur_comptable: e.date_valeur_comptable,
                libelle: e.libelle,
                version_parametres: e.version_parametres,
                date_validation: e.date_validation,
                origine_numero: e.origine_numero,
            },
        })
        .collect();
    Ok(Lecture { elements, depasse })
}

/// Échéances initiales et révisions des lignes des écritures validées `ecritures` du dossier du
/// contexte (ADR 0033, points 1 et 2), en deux requêtes.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn echeances(
    tx: &mut TransactionTenant,
    ecritures: &[Uuid],
) -> Result<Echeances, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let initiales = sqlx::query!(
        "SELECT ecriture_id, position, date_echeance FROM echeance_ligne \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND ecriture_id = ANY($3)",
        cabinet.uuid(),
        dossier.uuid(),
        ecritures,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|e| ((e.ecriture_id, e.position), e.date_echeance))
    .collect();
    let mut revisions: HashMap<Uuid, Vec<RevisionLue>> = HashMap::new();
    for r in sqlx::query!(
        "SELECT ecriture_id, position, rang, nouvelle_echeance, date_operation, motif, auteur, \
                cree_le \
         FROM echeance_report \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND ecriture_id = ANY($3) \
         ORDER BY ecriture_id, position, rang",
        cabinet.uuid(),
        dossier.uuid(),
        ecritures,
    )
    .fetch_all(tx.connexion())
    .await?
    {
        let cree_le: OffsetDateTime = r.cree_le;
        revisions
            .entry(r.ecriture_id)
            .or_default()
            .push(RevisionLue {
                position: r.position,
                rang: r.rang,
                nouvelle_echeance: r.nouvelle_echeance,
                date_operation: r.date_operation,
                motif: r.motif,
                auteur: r.auteur,
                cree_le,
            });
    }
    Ok(Echeances {
        initiales,
        revisions,
    })
}

/// Brouillons du dossier du contexte datés dans `[du, au]` qui portent au moins une ligne de
/// tiers (de l'un de `tiers` s'il est donné), avec leurs lignes et leurs échéances saisies, dans
/// l'ordre (date comptable, identifiant), au plus `borne`.
///
/// # Errors
/// Contexte sans dossier, ligne relue incohérente, erreur de PostgreSQL.
pub async fn brouillons_de_tiers(
    tx: &mut TransactionTenant,
    du: Date,
    au: Date,
    tiers: Option<&[Uuid]>,
    borne: i64,
) -> Result<Lecture<BrouillonTiers>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let filtre: Option<Vec<Uuid>> = tiers.map(<[Uuid]>::to_vec);
    let entetes = sqlx::query!(
        r#"
        SELECT b.id, b.journal_id, j.code AS journal, b.date_comptable, b.date_valeur_comptable,
               b.libelle, b.devise_tenue, b.decimales_tenue, b.version_parametres
        FROM brouillon b
        JOIN journal j ON j.cabinet_id = b.cabinet_id AND j.dossier_id = b.dossier_id
                      AND j.id = b.journal_id
        WHERE b.cabinet_id = $1 AND b.dossier_id = $2 AND b.date_comptable BETWEEN $3 AND $4
          AND EXISTS (
            SELECT 1 FROM brouillon_ligne t
            WHERE t.cabinet_id = b.cabinet_id AND t.dossier_id = b.dossier_id
              AND t.brouillon_id = b.id AND t.tiers_id IS NOT NULL
              AND ($5::uuid[] IS NULL OR t.tiers_id = ANY($5::uuid[])))
        ORDER BY b.date_comptable, b.id
        LIMIT $6
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        du,
        au,
        filtre.as_deref(),
        borne.saturating_add(1),
    )
    .fetch_all(tx.connexion())
    .await?;
    let borne = usize::try_from(borne).unwrap_or(usize::MAX);
    let depasse = entetes.len() > borne;
    let entetes: Vec<_> = entetes.into_iter().take(borne).collect();
    let ids: Vec<Uuid> = entetes.iter().map(|e| e.id).collect();
    let lignes = sqlx::query!(
        r#"
        SELECT l.brouillon_id, l.compte_numero, l.sens, l.montant::text AS "montant!", l.devise,
               l.montant_devise::text AS montant_devise, l.cours::text AS cours, l.tiers_id,
               l.fiscal_nature, l.fiscal_sens, l.fiscal_regime,
               l.fiscal_taux::text AS fiscal_taux, l.fiscal_exigibilite, l.fiscal_motif,
               l.date_echeance
        FROM brouillon_ligne l
        WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.brouillon_id = ANY($3)
        ORDER BY l.brouillon_id, l.position
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        &ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut par_brouillon: HashMap<Uuid, (Vec<LigneStockee>, Vec<Option<Date>>)> = HashMap::new();
    for l in lignes {
        let ligne = ligne_lue(Colonnes {
            compte: l.compte_numero,
            sens: l.sens,
            montant: l.montant,
            devise: l.devise,
            montant_devise: l.montant_devise,
            cours: l.cours,
            tiers: l.tiers_id,
            nature: l.fiscal_nature,
            sens_fiscal: l.fiscal_sens,
            regime: l.fiscal_regime,
            taux: l.fiscal_taux,
            exigibilite: l.fiscal_exigibilite,
            motif: l.fiscal_motif,
        })?;
        let entree = par_brouillon.entry(l.brouillon_id).or_default();
        entree.0.push(ligne);
        entree.1.push(l.date_echeance);
    }
    let elements = entetes
        .into_iter()
        .map(|b| {
            let (lignes, echeances) = par_brouillon.remove(&b.id).unwrap_or_default();
            Ok(BrouillonTiers {
                contenu: ContenuStocke {
                    lignes,
                    journal_id: b.journal_id,
                    journal: b.journal,
                    date: b.date_comptable,
                    date_valeur_comptable: b.date_valeur_comptable,
                    libelle: b.libelle,
                    devise_tenue: b.devise_tenue,
                    decimales_tenue: u8::try_from(b.decimales_tenue)
                        .map_err(|_| ErreurBase::Donnee("échelle de brouillon invalide"))?,
                    version_parametres: b.version_parametres,
                },
                echeances,
            })
        })
        .collect::<Result<Vec<_>, ErreurBase>>()?;
    Ok(Lecture { elements, depasse })
}

/// Date comptable de la dernière écriture validée d'un journal d'à-nouveaux du dossier du
/// contexte datée au plus tard `au` qui porte une **ligne de tiers** sur l'un des comptes
/// collectifs `comptes` : seuls des à-nouveaux « détaillés par tiers » (spec §15.3) reprennent
/// les soldes de tiers des exercices antérieurs. Des à-nouveaux sans ligne de tiers (reprise
/// agrégée) ne comptent pas.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn dernier_a_nouveaux(
    tx: &mut TransactionTenant,
    au: Date,
    comptes: &[String],
) -> Result<Option<Date>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT max(e.date_comptable) FROM ecriture_validee e \
         JOIN journal j ON j.cabinet_id = e.cabinet_id AND j.dossier_id = e.dossier_id \
                       AND j.id = e.journal_id \
         WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND j.type = 'a_nouveaux' \
           AND e.date_comptable <= $3 \
           AND EXISTS ( \
             SELECT 1 FROM ecriture_validee_ligne l \
             WHERE l.cabinet_id = e.cabinet_id AND l.dossier_id = e.dossier_id \
               AND l.ecriture_id = e.id AND l.tiers_id IS NOT NULL \
               AND l.compte_numero = ANY($4))",
        cabinet.uuid(),
        dossier.uuid(),
        au,
        comptes,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Nombre de lignes **sans tiers** sur les comptes collectifs `comptes`, datées dans
/// `[du, au]` : validées, plus celles du brouillard si `provisoire`. Elles n'entrent dans aucune
/// édition de tiers (comme Tryton, qui n'âge que les lignes portant un tiers,
/// `account.py:3043`) ; leur nombre est signalé.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_collectives_sans_tiers(
    tx: &mut TransactionTenant,
    du: Date,
    au: Date,
    comptes: &[String],
    provisoire: bool,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT (
             SELECT count(*) FROM ecriture_validee_ligne l
             JOIN ecriture_validee e ON e.cabinet_id = l.cabinet_id
                                    AND e.dossier_id = l.dossier_id AND e.id = l.ecriture_id
             WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.tiers_id IS NULL
               AND l.compte_numero = ANY($5) AND e.date_comptable BETWEEN $3 AND $4)
           + (SELECT count(*) FROM brouillon_ligne l
             JOIN brouillon b ON b.cabinet_id = l.cabinet_id
                             AND b.dossier_id = l.dossier_id AND b.id = l.brouillon_id
             WHERE $6 AND l.cabinet_id = $1 AND l.dossier_id = $2 AND l.tiers_id IS NULL
               AND l.compte_numero = ANY($5) AND b.date_comptable BETWEEN $3 AND $4)
           AS "nombre!""#,
        cabinet.uuid(),
        dossier.uuid(),
        du,
        au,
        comptes,
        provisoire,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Identifiants des comptes `numeros` du dossier du contexte, par numéro.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn ids_des_comptes(
    tx: &mut TransactionTenant,
    numeros: &[String],
) -> Result<HashMap<String, Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT numero, id FROM compte \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND numero = ANY($3)",
        cabinet.uuid(),
        dossier.uuid(),
        numeros,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|c| (c.numero, c.id))
    .collect())
}
