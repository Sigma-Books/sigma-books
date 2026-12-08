//! Constats des alertes de dossier de L3 (L3-25, PR 15 de `docs/lots/L3.md` ; ADR 0025 amendé le
//! 2026-11-30, 0033, 0034 ; décisions B3 et D2) et membres destinataires.
//!
//! Chaque constat est une lecture **sous la RLS du dossier du contexte** (transaction de tenant
//! ouverte par la surveillance, acteur « système », ADR 0022 point 2) qui rend un booléen : la
//! situation existe-t-elle **aujourd'hui** (jour du dossier dans son fuseau, ADR 0027) ? Aucun
//! constat ne rend une ligne, un montant ou un nom : l'alerte est **une par dossier et par
//! sujet**, quel que soit le nombre de lignes en cause (10 000 échéances en retard donnent une
//! alerte), et le détail reste dans l'application (échéancier, rapprochement). Aucune écriture,
//! aucun brouillon : lecture seule.

use rust_decimal::Decimal;
use time::Date;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

fn contexte(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("alerte hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

/// Vrai si une ligne de tiers validée **au sens normal de son compte** (débit d'un compte
/// débiteur : créance ; crédit d'un compte créditeur : dette) a un **résiduel non nul** (montant
/// moins les liens des lettrages non rompus, comme l'échéancier) et une **échéance effective**
/// strictement antérieure à `limite` (ADR 0033 point 2 : dernière révision d'opération au plus
/// `jour`, à défaut l'échéance copiée à la validation, à défaut la date comptable).
///
/// Le sens exclut les règlements, avoirs et acomptes non lettrés (crédit d'un compte client,
/// débit d'un compte fournisseur), comme Tryton ne relance que `debit > 0` ou `credit < 0`
/// (`account_dunning/dunning.py:229-233`) et Odoo ne classe que les échéances d'une facture
/// (`account/models/account_move_line.py:3395`). Un compte au sens **variable** n'a pas de sens
/// de créance ou de dette : ses lignes ne sont pas retenues (ADR 0025, précision du
/// 2026-12-08). Le sens vient du plan du dossier (paquet du pays), jamais d'un numéro.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn echeance_en_retard(
    tx: &mut TransactionTenant,
    jour: Date,
    limite: Date,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM ecriture_validee_ligne l
               JOIN ecriture_validee e
                 ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                AND e.id = l.ecriture_id
               JOIN compte c
                 ON c.cabinet_id = l.cabinet_id AND c.dossier_id = l.dossier_id
                AND c.numero = l.compte_numero
               LEFT JOIN echeance_ligne x
                 ON x.cabinet_id = l.cabinet_id AND x.dossier_id = l.dossier_id
                AND x.ecriture_id = l.ecriture_id AND x.position = l.position
              WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.tiers_id IS NOT NULL
                AND ((c.sens = 'debiteur' AND l.sens = 'debit')
                     OR (c.sens = 'crediteur' AND l.sens = 'credit'))
                AND COALESCE(
                      (SELECT r.nouvelle_echeance FROM echeance_report r
                        WHERE r.cabinet_id = l.cabinet_id AND r.dossier_id = l.dossier_id
                          AND r.ecriture_id = l.ecriture_id AND r.position = l.position
                          AND r.date_operation <= $3
                        ORDER BY r.rang DESC LIMIT 1),
                      x.date_echeance, e.date_comptable) < $4
                AND l.montant <> COALESCE((
                      SELECT sum(k.montant) FROM lettrage_lien k
                       WHERE k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                         AND ((k.debit_ecriture_id = l.ecriture_id
                               AND k.debit_position = l.position)
                              OR (k.credit_ecriture_id = l.ecriture_id
                                  AND k.credit_position = l.position))
                         AND NOT EXISTS (
                             SELECT 1 FROM lettrage_rupture u
                              WHERE u.cabinet_id = k.cabinet_id AND u.dossier_id = k.dossier_id
                                AND u.lettrage_id = k.lettrage_id)), 0)
           ) AS "existe!""#,
        cabinet,
        dossier,
        jour,
        limite,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Vrai si un compte de trésorerie **non archivé** n'a pas d'état de rapprochement figé au
/// dernier jour d'un mois échu (B3 : alerte, jamais un refus). Mois surveillés : du mois du
/// premier mouvement validé du compte, ou de sa création s'il est antérieur, jusqu'au dernier
/// mois dont la fin plus `delai_jours` précède `jour`. `decalage_secondes` : fuseau du dossier
/// (date de création du compte dans ce fuseau).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn etat_rapprochement_absent(
    tx: &mut TransactionTenant,
    jour: Date,
    delai_jours: i32,
    decalage_secondes: i32,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM compte_tresorerie t
               JOIN compte c
                 ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
                AND c.id = t.compte_id
              CROSS JOIN LATERAL (
                  SELECT LEAST(
                      ((t.cree_le AT TIME ZONE 'UTC') + make_interval(secs => $5))::date,
                      (SELECT min(e.date_comptable)
                         FROM ecriture_validee_ligne l
                         JOIN ecriture_validee e
                           ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                          AND e.id = l.ecriture_id
                        WHERE l.cabinet_id = t.cabinet_id AND l.dossier_id = t.dossier_id
                          AND l.compte_numero = c.numero)) AS debut) d
              CROSS JOIN LATERAL generate_series(date_trunc('month', d.debut),
                                                 $3::date::timestamp,
                                                 interval '1 month') AS m(mois)
              WHERE t.cabinet_id = $1 AND t.dossier_id = $2 AND NOT t.archive
                AND (m.mois + interval '1 month' - interval '1 day')::date + $4::int < $3
                AND NOT EXISTS (
                    SELECT 1 FROM etat_rapprochement r
                     WHERE r.cabinet_id = t.cabinet_id AND r.dossier_id = t.dossier_id
                       AND r.compte_tresorerie_id = t.id
                       AND r.date_etat = (m.mois + interval '1 month' - interval '1 day')::date)
           ) AS "existe!""#,
        cabinet,
        dossier,
        jour,
        delai_jours,
        f64::from(decalage_secondes),
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Compte de trésorerie non archivé et son solde validé à une date, pour les avertissements de
/// solde (D2), calculés par `compta_core::rapprochement::avertissements_solde`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoldeTresorerie {
    /// `banque`, `caisse` ou `portefeuille`.
    pub type_tresorerie: String,
    /// Plafond fixé par le dossier (caisse), s'il y en a un.
    pub plafond: Option<Decimal>,
    /// Solde des écritures validées de date comptable au plus le jour (débit positif).
    pub solde: Decimal,
}

/// Soldes à `jour` des caisses et portefeuilles **non archivés** du dossier du contexte (les
/// banques n'ont pas d'avertissement de solde : D2, ADR 0034 point 2).
///
/// # Errors
/// Contexte sans dossier, décimal stocké illisible, erreur de PostgreSQL.
pub async fn soldes_de_tresorerie(
    tx: &mut TransactionTenant,
    jour: Date,
) -> Result<Vec<SoldeTresorerie>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let lignes = sqlx::query!(
        r#"SELECT t.type AS type_tresorerie, t.plafond::text AS plafond,
                  COALESCE((
                    SELECT sum(CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END)
                      FROM ecriture_validee_ligne l
                      JOIN ecriture_validee e
                        ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                       AND e.id = l.ecriture_id
                     WHERE l.cabinet_id = t.cabinet_id AND l.dossier_id = t.dossier_id
                       AND l.compte_numero = c.numero AND e.date_comptable <= $3), 0)::text
                    AS "solde!"
             FROM compte_tresorerie t
             JOIN compte c
               ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
              AND c.id = t.compte_id
            WHERE t.cabinet_id = $1 AND t.dossier_id = $2 AND NOT t.archive
              AND t.type IN ('caisse', 'portefeuille')
            ORDER BY t.id"#,
        cabinet,
        dossier,
        jour,
    )
    .fetch_all(tx.connexion())
    .await?;
    let decimal = |texte: &str| {
        Decimal::from_str_exact(texte).map_err(|_| ErreurBase::Donnee("solde de trésorerie"))
    };
    lignes
        .into_iter()
        .map(|l| {
            Ok(SoldeTresorerie {
                type_tresorerie: l.type_tresorerie,
                plafond: l.plafond.as_deref().map(decimal).transpose()?,
                solde: decimal(&l.solde)?,
            })
        })
        .collect()
}

/// Vrai si un compte **descendant** d'une des `racines` (comptes de la liste officielle marqués
/// `virement_interne`, 585 : un descendant est un numéro dont la racine est un préfixe, comme
/// `syscohada::Referentiel::est_virement_interne`) a un solde non nul sur les écritures validées
/// de date comptable au plus `jour` (spec §9.3). Un seul agrégat SQL, sans charger le plan.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn virement_interne_non_solde(
    tx: &mut TransactionTenant,
    jour: Date,
    racines: &[String],
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM ecriture_validee_ligne l
               JOIN ecriture_validee e
                 ON e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                AND e.id = l.ecriture_id
              WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND e.date_comptable <= $3
                AND EXISTS (SELECT 1 FROM unnest($4::text[]) AS r(racine)
                             WHERE starts_with(l.compte_numero, r.racine))
              GROUP BY l.compte_numero
             HAVING sum(CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END) <> 0
           ) AS "existe!""#,
        cabinet,
        dossier,
        jour,
        racines,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Vrai si un import de relevé d'un compte non archivé a des **soldes ambigus** (sens du fichier
/// indéterminable, ADR 0034 point 7, précision du 2026-11-29) et qu'**aucun état figé** du compte
/// ne le couvre encore (rang d'import lu par l'état au moins le sien, date de l'état au moins sa
/// dernière date) : figer l'état de la période vaut traitement (choix Sigma).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn releve_soldes_ambigus(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM releve_import i
               JOIN compte_tresorerie t
                 ON t.cabinet_id = i.cabinet_id AND t.dossier_id = i.dossier_id
                AND t.id = i.compte_tresorerie_id
              WHERE i.cabinet_id = $1 AND i.dossier_id = $2 AND i.soldes_ambigus
                AND NOT t.archive
                AND NOT EXISTS (
                    SELECT 1 FROM etat_rapprochement r
                     WHERE r.cabinet_id = i.cabinet_id AND r.dossier_id = i.dossier_id
                       AND r.compte_tresorerie_id = i.compte_tresorerie_id
                       AND r.rang_imports >= i.rang
                       AND r.date_etat >= COALESCE(i.derniere_date, r.date_etat))
           ) AS "existe!""#,
        cabinet,
        dossier,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Vrai si une ligne de relevé d'un compte non archivé, datée d'un **mois échu** (fin du mois
/// plus `delai_jours` avant `jour`, même cycle que l'état mensuel, B3), n'est pas entièrement
/// pointée (montant moins les liens des pointages non rompus non nul, ADR 0034 amendement du
/// 2026-11-28).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn releve_lignes_en_attente(
    tx: &mut TransactionTenant,
    jour: Date,
    delai_jours: i32,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM ligne_releve l
               JOIN compte_tresorerie t
                 ON t.cabinet_id = l.cabinet_id AND t.dossier_id = l.dossier_id
                AND t.id = l.compte_tresorerie_id
              WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND NOT t.archive
                AND (date_trunc('month', l.date) + interval '1 month' - interval '1 day')::date
                    + $4::int < $3
                AND l.montant <> COALESCE((
                      SELECT sum(p.montant) FROM pointage_releve p
                       WHERE p.cabinet_id = l.cabinet_id AND p.dossier_id = l.dossier_id
                         AND p.ligne_releve_id = l.id
                         AND NOT EXISTS (
                             SELECT 1 FROM pointage_rupture u
                              WHERE u.cabinet_id = p.cabinet_id AND u.dossier_id = p.dossier_id
                                AND u.pointage_id = p.pointage_id)), 0)
           ) AS "existe!""#,
        cabinet,
        dossier,
        jour,
        delai_jours,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Vrai si un pointage pris dans un état figé (rang au plus le rang du registre de l'état, toutes
/// ses lignes datées au plus la date de l'état : même règle que l'avertissement `pointage_fige`)
/// a été **rompu après** ce figement et qu'aucun état n'a été figé depuis à la même date pour le
/// compte (ADR 0034 point 9 : la rupture avertit, jamais de refus ; refiger l'état résout).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pointage_fige_rompu(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1
               FROM pointage_rupture u
               JOIN pointage p
                 ON p.cabinet_id = u.cabinet_id AND p.dossier_id = u.dossier_id
                AND p.id = u.pointage_id
               JOIN compte_tresorerie t
                 ON t.cabinet_id = p.cabinet_id AND t.dossier_id = p.dossier_id
                AND t.id = p.compte_tresorerie_id
              CROSS JOIN LATERAL (
                  SELECT GREATEST(
                      (SELECT max(lr.date) FROM pointage_releve pr
                         JOIN ligne_releve lr
                           ON lr.cabinet_id = pr.cabinet_id AND lr.dossier_id = pr.dossier_id
                          AND lr.id = pr.ligne_releve_id
                        WHERE pr.cabinet_id = p.cabinet_id AND pr.dossier_id = p.dossier_id
                          AND pr.pointage_id = p.id),
                      (SELECT max(e.date_comptable) FROM pointage_ecriture pe
                         JOIN ecriture_validee e
                           ON e.cabinet_id = pe.cabinet_id AND e.dossier_id = pe.dossier_id
                          AND e.id = pe.ecriture_id
                        WHERE pe.cabinet_id = p.cabinet_id AND pe.dossier_id = p.dossier_id
                          AND pe.pointage_id = p.id)) AS date_max) d
               JOIN etat_rapprochement s
                 ON s.cabinet_id = p.cabinet_id AND s.dossier_id = p.dossier_id
                AND s.compte_tresorerie_id = p.compte_tresorerie_id
                AND s.rang_registre >= p.rang AND s.rang_registre < u.rang
                AND s.date_etat >= d.date_max
              WHERE u.cabinet_id = $1 AND u.dossier_id = $2 AND NOT t.archive
                AND NOT EXISTS (
                    SELECT 1 FROM etat_rapprochement n
                     WHERE n.cabinet_id = s.cabinet_id AND n.dossier_id = s.dossier_id
                       AND n.compte_tresorerie_id = s.compte_tresorerie_id
                       AND n.date_etat = s.date_etat AND n.rang_registre >= u.rang)
           ) AS "existe!""#,
        cabinet,
        dossier,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Vrai si le dossier du contexte a de quoi être surveillé : un compte de trésorerie non archivé,
/// ou une ligne de tiers validée (une échéance peut venir à échéance sans autre événement). Sans
/// l'un ni l'autre, la surveillance se termine ; la prochaine validation ou création de compte de
/// trésorerie la replanifie.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn a_surveiller(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT (EXISTS (SELECT 1 FROM compte_tresorerie
                            WHERE cabinet_id = $1 AND dossier_id = $2 AND NOT archive)
                   OR EXISTS (SELECT 1 FROM ecriture_validee_ligne
                               WHERE cabinet_id = $1 AND dossier_id = $2
                                 AND tiers_id IS NOT NULL)) AS "oui!""#,
        cabinet,
        dossier,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Membre **actif** du cabinet du contexte, candidat destinataire d'une alerte de dossier, avec
/// son affectation éventuelle au dossier du contexte (lue sous RLS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembreDestinataire {
    /// Appartenance (principal de Cedar).
    pub appartenance: Uuid,
    /// Utilisateur.
    pub utilisateur: Uuid,
    /// Rôle enregistré.
    pub role: String,
    /// Nom (corps du courriel seulement).
    pub nom: String,
    /// Courriel.
    pub courriel: String,
    /// Affectation au dossier : identifiant et délégation du droit de valider.
    pub acces: Option<(Uuid, bool)>,
}

/// Membres actifs du cabinet du contexte et leur affectation au dossier du contexte, par nom ;
/// et le paramètre de séparation des tâches du cabinet (entité Cedar).
///
/// # Errors
/// Contexte sans dossier, cabinet absent, erreur de PostgreSQL.
pub async fn membres_destinataires(
    tx: &mut TransactionTenant,
) -> Result<(bool, Vec<MembreDestinataire>), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let separation = sqlx::query_scalar!(
        "SELECT separation_taches FROM cabinet WHERE id = $1",
        cabinet,
    )
    .fetch_optional(tx.connexion())
    .await?
    .ok_or(ErreurBase::Donnee("cabinet de l'alerte absent"))?;
    let lignes = sqlx::query!(
        r#"SELECT a.id, a.utilisateur_id, a.role, u.nom, u.courriel,
                  ad.id AS "acces?", ad.validation_deleguee AS "deleguee?"
             FROM appartenance a
             JOIN utilisateur u ON u.id = a.utilisateur_id
             LEFT JOIN acces_dossier ad
               ON ad.cabinet_id = a.cabinet_id AND ad.utilisateur_id = a.utilisateur_id
              AND ad.dossier_id = $2
            WHERE a.cabinet_id = $1 AND a.actif
            ORDER BY u.nom, u.id"#,
        cabinet,
        dossier,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok((
        separation,
        lignes
            .into_iter()
            .map(|l| MembreDestinataire {
                appartenance: l.id,
                utilisateur: l.utilisateur_id,
                role: l.role,
                nom: l.nom,
                courriel: l.courriel,
                acces: l.acces.map(|id| (id, l.deleguee.unwrap_or(false))),
            })
            .collect(),
    ))
}
