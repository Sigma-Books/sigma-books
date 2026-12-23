//! Relevés importés, lignes brutes, règles de suggestion, comptes désignés et propositions en
//! base (L3-22, PR 12b de `docs/lots/L3.md` ; migrations `0570` à `0574` ; ADR 0034 points 5, 7
//! et 8).
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet et le
//! dossier du contexte, en plus de la RLS. Toutes les tables sont en **ajout seul**, sauf le
//! compteur de pointage (état dérivé, pris `FOR UPDATE`). Les montants passent en texte décimal
//! exact (`NUMERIC` en base, jamais de flottant).

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::super::{ErreurBase, TransactionTenant};
use super::contexte;

// --- Compteur de pointage (rang 8 de l'ordre des verrous, ADR 0032 point 8) -------------------

/// Verrouille `FOR UPDATE` le compteur de pointage du compte de trésorerie, créé à la demande :
/// les imports et les propositions d'un même compte se suivent. Rend le nombre d'imports.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (compte de trésorerie absent).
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
        "SELECT imports FROM compteur_pointage \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3 FOR UPDATE",
        cabinet,
        dossier,
        compte_tresorerie,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Inscrit le nombre d'imports (sous le verrou de [`verrouiller_compteur`]).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn avancer_compteur(
    tx: &mut TransactionTenant,
    compte_tresorerie: Uuid,
    imports: i64,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    sqlx::query!(
        "UPDATE compteur_pointage SET imports = $4 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3",
        cabinet,
        dossier,
        compte_tresorerie,
        imports,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Verrouille `FOR SHARE` le compte de trésorerie `id` (rang 3 de l'ordre des verrous, ADR 0032
/// point 8) et rend son état d'archivage relu sous ce verrou (un archivage concurrent attend, ou
/// est vu) ; `None` s'il est absent du dossier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn verrouiller_compte_tresorerie(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<bool>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT archive FROM compte_tresorerie \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 FOR SHARE",
        cabinet,
        dossier,
        id,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

// --- Imports ----------------------------------------------------------------------------------

/// Import de relevé relu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLu {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Dépôt lu (import d'un fichier lu par un profil ; `None` pour un relevé extrait).
    pub depot_id: Option<Uuid>,
    /// Profil (`None` pour un relevé extrait).
    pub profil_id: Option<Uuid>,
    /// Version du profil (`None` pour un relevé extrait).
    pub profil_version: Option<i32>,
    /// Pièce du relevé extrait relu par un humain (L4 PR 12a ; `None` pour un fichier lu).
    pub extrait_piece_id: Option<Uuid>,
    /// Tentative de traitement de ce relevé extrait.
    pub extrait_tentative: Option<i32>,
    /// SHA-256 du fichier (ou de la pièce PDF ou image d'un relevé extrait).
    pub empreinte_fichier: Vec<u8>,
    /// Rang de l'import dans le compte.
    pub rang: i64,
    /// Solde de début connu (texte décimal).
    pub solde_debut: Option<String>,
    /// Solde de fin connu (texte décimal).
    pub solde_fin: Option<String>,
    /// `declares` ou `lus`.
    pub source_soldes: Option<String>,
    /// Date de la première opération.
    pub premiere_date: Option<Date>,
    /// Date de la dernière opération.
    pub derniere_date: Option<Date>,
    /// Lignes lues dans le fichier.
    pub lignes_lues: i32,
    /// Lignes nouvelles importées.
    pub lignes_importees: i32,
    /// Lignes déjà importées, ignorées (confirmées comprises).
    pub lignes_ignorees: i32,
    /// Lignes en doublon confirmées distinctes et importées.
    pub lignes_confirmees: i32,
    /// Auteur.
    pub importe_par: Uuid,
    /// Instant.
    pub importe_le: OffsetDateTime,
}

/// D'où viennent les lignes d'un import : une seule voie d'import, deux sources (L4, PR 12a-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceImport {
    /// Fichier d'un dépôt lu par un profil de dossier (L3).
    Depot {
        /// Dépôt.
        depot: Uuid,
        /// Profil.
        profil: Uuid,
        /// Version du profil.
        version: i32,
    },
    /// Relevé PDF ou image lu par l'IA, **relu et corrigé par un humain** (L4).
    Extrait {
        /// Pièce du relevé.
        piece: Uuid,
        /// Tentative de traitement.
        tentative: i32,
    },
}

/// Nouvel import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelImport<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Source : dépôt lu par un profil, ou relevé extrait relu par un humain.
    pub source: SourceImport,
    /// SHA-256 du fichier (ou de la pièce d'un relevé extrait).
    pub empreinte_fichier: &'a [u8; 32],
    /// Rang de l'import dans le compte.
    pub rang: i64,
    /// Soldes connus (début, fin, source).
    pub soldes: Option<(String, String, &'static str)>,
    /// Dates extrêmes.
    pub premiere_date: Option<Date>,
    /// Dates extrêmes.
    pub derniere_date: Option<Date>,
    /// Lignes lues, importées, ignorées, confirmées.
    pub lignes: (i32, i32, i32, i32),
    /// Soldes lus écartés, le sens du fichier étant indéterminable (`releve_soldes_ambigus` ;
    /// conservé pour l'alerte de la PR 15 de L3, migration `0590`).
    pub soldes_ambigus: bool,
    /// Instant.
    pub importe_le: OffsetDateTime,
}

/// Inscrit un import, par l'utilisateur du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn inserer_import(
    tx: &mut TransactionTenant,
    i: &NouvelImport<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    let (debut, fin, source) = match &i.soldes {
        Some((d, f, s)) => (Some(d.as_str()), Some(f.as_str()), Some(*s)),
        None => (None, None, None),
    };
    let (depot, profil, version, extrait, tentative) = match i.source {
        SourceImport::Depot {
            depot,
            profil,
            version,
        } => (Some(depot), Some(profil), Some(version), None, None),
        SourceImport::Extrait { piece, tentative } => {
            (None, None, None, Some(piece), Some(tentative))
        }
    };
    sqlx::query!(
        r#"
        INSERT INTO releve_import (cabinet_id, dossier_id, id, compte_tresorerie_id, depot_id,
            profil_id, profil_version, empreinte_fichier, rang, solde_debut, solde_fin,
            source_soldes, premiere_date, derniere_date, lignes_lues, lignes_importees,
            lignes_ignorees, lignes_confirmees, importe_par, importe_le, soldes_ambigus,
            extrait_piece_id, extrait_tentative)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::text::numeric, $11::text::numeric, $12,
                $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23)
        "#,
        cabinet,
        dossier,
        i.id,
        i.compte_tresorerie_id,
        depot,
        profil,
        version,
        i.empreinte_fichier.as_slice(),
        i.rang,
        debut,
        fin,
        source,
        i.premiere_date,
        i.derniere_date,
        i.lignes.0,
        i.lignes.1,
        i.lignes.2,
        i.lignes.3,
        auteur,
        i.importe_le,
        i.soldes_ambigus,
        extrait,
        tentative,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

macro_rules! imports {
    ($filtre:tt, $($arg:expr),* $(,)?) => {
        sqlx::query_as!(
            ImportLu,
            r#"SELECT id, compte_tresorerie_id, depot_id, profil_id, profil_version,
                   extrait_piece_id, extrait_tentative, empreinte_fichier, rang, solde_debut::text AS solde_debut,
                   solde_fin::text AS solde_fin, source_soldes, premiere_date, derniere_date,
                   lignes_lues, lignes_importees, lignes_ignorees, lignes_confirmees, importe_par,
                   importe_le
            FROM releve_import WHERE cabinet_id = $1 AND dossier_id = $2 "#
                + $filtre,
            $($arg),*
        )
    };
}

/// Pièce justificative d'un import : celle de son dépôt (relevé CSV) ou la pièce du relevé extrait
/// (PDF ou image). `None` si le dépôt est absent du dossier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn piece_de_l_import(
    tx: &mut TransactionTenant,
    i: &ImportLu,
) -> Result<Option<Uuid>, ErreurBase> {
    if let Some(piece) = i.extrait_piece_id {
        return Ok(Some(piece));
    }
    let Some(depot) = i.depot_id else {
        return Ok(None);
    };
    Ok(super::lire_depot(tx, depot).await?.map(|d| d.piece_id))
}

/// Import `id` du dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lire_import(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<ImportLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(imports!("AND id = $3", cabinet, dossier, id)
        .fetch_optional(tx.connexion())
        .await?)
}

/// Imports du dossier, plus récents d'abord (instant, puis identifiant), `limite` au plus, après
/// l'import `apres` (curseur) ; d'un seul compte de trésorerie ou d'un seul dépôt si donnés.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_imports(
    tx: &mut TransactionTenant,
    compte: Option<Uuid>,
    depot: Option<Uuid>,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<ImportLu>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(imports!(
        "AND ($3::uuid IS NULL OR compte_tresorerie_id = $3)
             AND ($4::uuid IS NULL OR depot_id = $4)
             AND ($5::uuid IS NULL OR (importe_le, id) < (
                 SELECT c.importe_le, c.id FROM releve_import c
                 WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.id = $5))
             ORDER BY importe_le DESC, id DESC LIMIT $6",
        cabinet,
        dossier,
        compte,
        depot,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Imports antérieurs **du compte de trésorerie** (dans le dossier) qui ont lu le même fichier
/// (couche 1 des doublons, ADR 0034 point 7), les plus anciens d'abord : même portée que le
/// verrou du compteur de pointage. Jamais d'un autre dossier ni cabinet (F3.5).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn imports_du_fichier(
    tx: &mut TransactionTenant,
    compte: Uuid,
    empreinte: &[u8; 32],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT id FROM releve_import \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3 \
           AND empreinte_fichier = $4 ORDER BY rang",
        cabinet,
        dossier,
        compte,
        empreinte.as_slice(),
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Solde de fin connu du dernier import du compte dont les opérations s'arrêtent au plus tard
/// le `jusqu_au` (relevé précédent, pour l'avertissement de rupture : Odoo
/// `account_bank_statement.py:228-240`). Rend (import, solde de fin).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn solde_precedent(
    tx: &mut TransactionTenant,
    compte: Uuid,
    jusqu_au: Date,
) -> Result<Option<(Uuid, String)>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let ligne = sqlx::query!(
        r#"SELECT id, solde_fin::text AS "solde_fin!" FROM releve_import
           WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3
             AND solde_fin IS NOT NULL AND derniere_date <= $4
           ORDER BY derniere_date DESC, rang DESC LIMIT 1"#,
        cabinet,
        dossier,
        compte,
        jusqu_au,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| (l.id, l.solde_fin)))
}

// --- Lignes -----------------------------------------------------------------------------------

/// Ligne déjà importée de même empreinte : rang et identifiant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneExistante {
    /// Empreinte.
    pub empreinte: Vec<u8>,
    /// Rang d'occurrence.
    pub rang: i32,
    /// Identifiant de la ligne.
    pub id: Uuid,
}

/// Lignes déjà importées **sur ce compte** dont l'empreinte figure dans `empreintes`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_existantes(
    tx: &mut TransactionTenant,
    compte: Uuid,
    empreintes: &[Vec<u8>],
) -> Result<Vec<LigneExistante>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        LigneExistante,
        "SELECT empreinte, rang, id FROM ligne_releve \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND compte_tresorerie_id = $3 \
           AND empreinte = ANY($4::bytea[])",
        cabinet,
        dossier,
        compte,
        empreintes,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Lignes à inscrire, en colonnes (insertion groupée par `UNNEST`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NouvellesLignes {
    /// Identifiants.
    pub id: Vec<Uuid>,
    /// Lignes physiques.
    pub ligne: Vec<i32>,
    /// Dates d'opération.
    pub date: Vec<Date>,
    /// Dates de valeur.
    pub date_valeur: Vec<Option<Date>>,
    /// Libellés.
    pub libelle: Vec<String>,
    /// Références.
    pub reference: Vec<Option<String>>,
    /// Montants (texte décimal exact).
    pub montant: Vec<String>,
    /// Soldes (texte décimal exact).
    pub solde: Vec<Option<String>>,
    /// Devises lues.
    pub devise: Vec<Option<String>>,
    /// Identifiants de transaction.
    pub identifiant_transaction: Vec<Option<String>>,
    /// Textes bruts.
    pub brut: Vec<String>,
    /// Alertes (`champ:code,…`).
    pub alertes: Vec<String>,
    /// Empreintes.
    pub empreinte: Vec<Vec<u8>>,
    /// Rangs d'occurrence.
    pub rang: Vec<i32>,
    /// Confirmées distinctes.
    pub confirmee: Vec<bool>,
}

/// Inscrit les lignes d'un import (une requête groupée).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (rang déjà pris : clé unique).
pub async fn inserer_lignes(
    tx: &mut TransactionTenant,
    import: Uuid,
    compte: Uuid,
    l: &NouvellesLignes,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    sqlx::query!(
        r#"
        INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id,
            ligne, date, date_valeur, libelle, reference, montant, solde, devise,
            identifiant_transaction, brut, alertes, empreinte, rang, confirmee)
        SELECT $1, $2, u.id, $3, $4, u.ligne, u.date, u.date_valeur, u.libelle, u.reference,
               u.montant::numeric, u.solde::numeric, u.devise, u.identifiant, u.brut, u.alertes,
               u.empreinte, u.rang, u.confirmee
        FROM UNNEST($5::uuid[], $6::int4[], $7::date[], $8::date[], $9::text[], $10::text[],
                    $11::text[], $12::text[], $13::text[], $14::text[], $15::text[], $16::text[],
                    $17::bytea[], $18::int4[], $19::bool[])
             AS u(id, ligne, date, date_valeur, libelle, reference, montant, solde, devise,
                  identifiant, brut, alertes, empreinte, rang, confirmee)
        "#,
        cabinet,
        dossier,
        import,
        compte,
        &l.id,
        &l.ligne,
        &l.date,
        &l.date_valeur as &[Option<Date>],
        &l.libelle,
        &l.reference as &[Option<String>],
        &l.montant,
        &l.solde as &[Option<String>],
        &l.devise as &[Option<String>],
        &l.identifiant_transaction as &[Option<String>],
        &l.brut,
        &l.alertes,
        &l.empreinte,
        &l.rang,
        &l.confirmee,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Ligne de relevé relue, avec sa dernière proposition et l'état de son brouillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneLue {
    /// Identifiant.
    pub id: Uuid,
    /// Import.
    pub import_id: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie_id: Uuid,
    /// Ligne physique.
    pub ligne: i32,
    /// Date d'opération.
    pub date: Date,
    /// Date de valeur.
    pub date_valeur: Option<Date>,
    /// Libellé brut.
    pub libelle: String,
    /// Référence.
    pub reference: Option<String>,
    /// Montant (texte décimal).
    pub montant: String,
    /// Solde (texte décimal).
    pub solde: Option<String>,
    /// Devise lue.
    pub devise: Option<String>,
    /// Identifiant de transaction.
    pub identifiant_transaction: Option<String>,
    /// Alertes (`champ:code,…`).
    pub alertes: String,
    /// Empreinte.
    pub empreinte: Vec<u8>,
    /// Rang d'occurrence.
    pub rang: i32,
    /// Confirmée distincte.
    pub confirmee: bool,
    /// Brouillon de la dernière proposition.
    pub brouillon: Option<Uuid>,
    /// Nature de la dernière proposition (`regle`, `attente`, ou `prelevement` : la ligne
    /// appartient à une opération proposée par le module des prélèvements, PR 14).
    pub nature: Option<String>,
    /// État du brouillon de la dernière proposition : `brouillon`, `validee` ou `abandonnee`.
    pub etat: Option<String>,
}

macro_rules! lignes {
    ($filtre:tt, $($arg:expr),* $(,)?) => {
        sqlx::query_as!(
            LigneLue,
            r#"SELECT l.id, l.import_id, l.compte_tresorerie_id, l.ligne, l.date, l.date_valeur,
                   l.libelle, l.reference, l.montant::text AS "montant!", l.solde::text AS solde,
                   l.devise, l.identifiant_transaction, l.alertes, l.empreinte, l.rang,
                   l.confirmee, p.brouillon_id AS "brouillon?", p.nature AS "nature?",
                   (CASE WHEN p.brouillon_id IS NULL THEN NULL
                         WHEN EXISTS (SELECT 1 FROM ecriture_validee e
                                       WHERE e.cabinet_id = l.cabinet_id
                                         AND e.dossier_id = l.dossier_id
                                         AND e.id = p.brouillon_id) THEN 'validee'
                         WHEN EXISTS (SELECT 1 FROM brouillon b
                                       WHERE b.cabinet_id = l.cabinet_id
                                         AND b.dossier_id = l.dossier_id
                                         AND b.id = p.brouillon_id) THEN 'brouillon'
                         ELSE 'abandonnee' END) AS "etat?"
            FROM ligne_releve l
            LEFT JOIN LATERAL (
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
            WHERE l.cabinet_id = $1 AND l.dossier_id = $2 "#
                + $filtre,
            $($arg),*
        )
    };
}

/// Lignes de l'import `import`, dans l'ordre du fichier, après la ligne physique `apres`,
/// `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_de_l_import(
    tx: &mut TransactionTenant,
    import: Uuid,
    apres: i32,
    limite: i64,
) -> Result<Vec<LigneLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(lignes!(
        "AND l.import_id = $3 AND l.ligne > $4 ORDER BY l.ligne LIMIT $5",
        cabinet,
        dossier,
        import,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Lignes de l'import `import` à proposer par défaut, dans l'ordre du fichier, `limite` au plus :
/// sans proposition en cours (brouillon existant ou écriture validée), et sans motif de refus
/// **permanent** (filtré avant la limite) : montant non nul, devise lue absente ou égale à
/// `devise`, montant à l'échelle de la devise de tenue du dossier, date dans une période non
/// clôturée d'un exercice non clos.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_a_proposer(
    tx: &mut TransactionTenant,
    import: Uuid,
    devise: &str,
    limite: i64,
) -> Result<Vec<LigneLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(lignes!(
        "AND l.import_id = $3
           AND NOT (p.brouillon_id IS NOT NULL AND (
               EXISTS (SELECT 1 FROM ecriture_validee e WHERE e.cabinet_id = l.cabinet_id
                         AND e.dossier_id = l.dossier_id AND e.id = p.brouillon_id)
               OR EXISTS (SELECT 1 FROM brouillon b WHERE b.cabinet_id = l.cabinet_id
                         AND b.dossier_id = l.dossier_id AND b.id = p.brouillon_id)))
           AND l.montant <> 0
           AND (l.devise IS NULL OR upper(btrim(l.devise)) = $4)
           AND EXISTS (SELECT 1 FROM dossier d WHERE d.cabinet_id = l.cabinet_id
                         AND d.id = l.dossier_id
                         AND scale(trim_scale(l.montant)) <= d.decimales_tenue)
           AND EXISTS (SELECT 1 FROM periode q
                         JOIN exercice x ON x.cabinet_id = q.cabinet_id
                                        AND x.dossier_id = q.dossier_id AND x.id = q.exercice_id
                       WHERE q.cabinet_id = l.cabinet_id AND q.dossier_id = l.dossier_id
                         AND q.debut <= l.date AND q.fin >= l.date
                         AND q.statut <> 'cloturee' AND x.statut <> 'cloture')
         ORDER BY l.ligne LIMIT $5",
        cabinet,
        dossier,
        import,
        devise,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Fenêtre de dates, en jours, entre une ligne de relevé et le mouvement provisoire qui la
/// décrit : le réglage du dossier `parametre_ia_dossier.rapprochement_fenetre_jours`, sinon le
/// défaut du code ([`crate::avis::FENETRE_PAR_DEFAUT_JOURS`], choix Sigma, ADR 0040). Même réglage
/// que celui avec lequel l'avis a cherché ses lignes de relevé : l'appariement est symétrique.
///
/// # Errors
/// Contexte sans dossier, réglage illisible, erreur de PostgreSQL.
pub async fn fenetre_mouvement_provisoire(tx: &mut TransactionTenant) -> Result<i32, ErreurBase> {
    let jours = super::super::avis::reglages_de_rapprochement(tx)
        .await?
        .fenetre_jours
        .unwrap_or(crate::avis::FENETRE_PAR_DEFAUT_JOURS);
    i32::try_from(jours).map_err(|_| ErreurBase::Donnee("réglage du rapprochement"))
}

/// Appariements ligne de relevé ↔ mouvement provisoire lus au plus par appel (borne de lecture,
/// choix Sigma ; au-delà, l'avertissement manque pour les lignes les plus récentes de la liste).
pub const PROVISOIRES_MAX: i64 = 1000;

/// Mouvement provisoire (L4, PR 12b-1) qui décrit une ligne de relevé : un brouillon encore au
/// brouillard (PR 12b-3), ou l'écriture **validée** qui en est issue (PR 12b-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouvementProvisoireCandidat {
    /// Ligne de relevé.
    pub ligne: Uuid,
    /// Identifiant du brouillon d'origine `ia`, d'alerte `mouvement_provisoire`, ou, une fois
    /// validé, de l'écriture validée (elle reprend l'identifiant du brouillon, `validation.rs`).
    pub brouillon: Uuid,
    /// Vrai si le brouillon a été validé : `brouillon` est alors une écriture validée.
    pub validee: bool,
}

/// Lignes de relevé dont l'appariement est **ambigu** : plusieurs brouillons candidats pour la ligne,
/// ou un même brouillon candidat pour plusieurs lignes (loyer mensuel de même montant, deux lignes
/// identiques pour un seul avis). Le code ne choisit pas : l'humain tranche.
#[must_use]
pub fn lignes_ambigues(
    candidats: &[MouvementProvisoireCandidat],
) -> std::collections::BTreeSet<Uuid> {
    use std::collections::BTreeMap;
    let mut par_ligne: BTreeMap<Uuid, usize> = BTreeMap::new();
    let mut par_brouillon: BTreeMap<Uuid, usize> = BTreeMap::new();
    for c in candidats {
        *par_ligne.entry(c.ligne).or_default() += 1;
        *par_brouillon.entry(c.brouillon).or_default() += 1;
    }
    candidats
        .iter()
        .filter(|c| par_ligne[&c.ligne] > 1 || par_brouillon[&c.brouillon] > 1)
        .map(|c| c.ligne)
        .collect()
}

/// **Mouvements provisoires** qui décrivent les lignes de relevé `lignes` du dossier (spec §9.3 :
/// « confirmé au rapprochement avec le relevé, sans nouvelle écriture »), de deux sortes :
/// - le **brouillon** d'origine `ia`, d'alerte `mouvement_provisoire`, encore au brouillard (PR 12b-3) ;
/// - l'**écriture validée** issue d'un tel brouillon (PR 12b-4) : celle que `avis_virement.brouillon_id`
///   désigne (son identifiant est celui du brouillon), **non rompue par une contre-passation** et
///   **non pointée**, sauf par cette ligne même (déjà confirmée : elle reste décrite, la sélection par
///   défaut ne lui proposera donc jamais de seconde écriture).
///
/// Dans les deux cas : une ligne de trésorerie du compte de la ligne de relevé, **même sens** (débit
/// pour une entrée), **même montant exact**, date comptable à `± fenetre_jours` de celle de la ligne,
/// **même devise** (devise lue de la ligne ; absente : devise de tenue du brouillon, ou du dossier pour
/// une écriture validée). Une écriture aux deux lignes de banque identiques ne sort qu'une fois. Lecture
/// seule, aucune écriture ni pointage. Par ligne puis date du candidat, `limite` au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn mouvements_provisoires_candidats(
    tx: &mut TransactionTenant,
    lignes: &[Uuid],
    fenetre_jours: i32,
    limite: i64,
) -> Result<Vec<MouvementProvisoireCandidat>, ErreurBase> {
    if lignes.is_empty() {
        return Ok(Vec::new());
    }
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query!(
        r#"SELECT x.ligne AS "ligne!", x.candidat AS "brouillon!", x.validee AS "validee!"
             FROM (
               SELECT l.id AS ligne, b.id AS candidat, false AS validee,
                      l.date AS date_ligne, b.date_comptable AS date_candidat
                 FROM ligne_releve l
                 JOIN compte_tresorerie t ON t.cabinet_id = l.cabinet_id
                                         AND t.dossier_id = l.dossier_id
                                         AND t.id = l.compte_tresorerie_id
                 JOIN compte c ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
                              AND c.id = t.compte_id
                 JOIN brouillon_ligne bl ON bl.cabinet_id = l.cabinet_id
                                        AND bl.dossier_id = l.dossier_id
                                        AND bl.compte_numero = c.numero
                 JOIN brouillon b ON b.cabinet_id = bl.cabinet_id AND b.dossier_id = bl.dossier_id
                                 AND b.id = bl.brouillon_id
                WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.id = ANY($3::uuid[])
                  AND b.origine = 'ia' AND $5 = ANY(b.alertes)
                  AND bl.sens = CASE WHEN l.montant > 0 THEN 'debit' ELSE 'credit' END
                  AND bl.montant = abs(l.montant)
                  AND b.date_comptable BETWEEN l.date - $4::int AND l.date + $4::int
                  AND COALESCE(NULLIF(upper(btrim(l.devise)), ''), b.devise_tenue) = b.devise_tenue
                GROUP BY l.id, l.date, b.id, b.date_comptable
               UNION ALL
               SELECT l.id, e.id, true, l.date, e.date_comptable
                 FROM ligne_releve l
                 JOIN compte_tresorerie t ON t.cabinet_id = l.cabinet_id
                                         AND t.dossier_id = l.dossier_id
                                         AND t.id = l.compte_tresorerie_id
                 JOIN compte c ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
                              AND c.id = t.compte_id
                 JOIN dossier d ON d.cabinet_id = l.cabinet_id AND d.id = l.dossier_id
                 JOIN avis_virement a ON a.cabinet_id = l.cabinet_id AND a.dossier_id = l.dossier_id
                 JOIN ecriture_validee e ON e.cabinet_id = a.cabinet_id
                                        AND e.dossier_id = a.dossier_id
                                        AND e.id = a.brouillon_id AND e.origine_id IS NULL
                 JOIN ecriture_validee_ligne el ON el.cabinet_id = e.cabinet_id
                                               AND el.dossier_id = e.dossier_id
                                               AND el.ecriture_id = e.id
                                               AND el.compte_numero = c.numero
                WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.id = ANY($3::uuid[])
                  AND a.brouillon_id IS NOT NULL
                  AND el.sens = CASE WHEN l.montant > 0 THEN 'debit' ELSE 'credit' END
                  AND el.montant = abs(l.montant)
                  AND e.date_comptable BETWEEN l.date - $4::int AND l.date + $4::int
                  AND COALESCE(NULLIF(upper(btrim(l.devise)), ''), d.devise_tenue) = d.devise_tenue
                  AND NOT EXISTS (SELECT 1 FROM ecriture_validee cp
                                   WHERE cp.cabinet_id = e.cabinet_id
                                     AND cp.dossier_id = e.dossier_id AND cp.origine_id = e.id)
                  AND NOT EXISTS (
                      SELECT 1 FROM pointage_ecriture k
                       WHERE k.cabinet_id = el.cabinet_id AND k.dossier_id = el.dossier_id
                         AND k.ecriture_id = el.ecriture_id AND k.position = el.position
                         AND NOT EXISTS (SELECT 1 FROM pointage_rupture r
                                          WHERE r.cabinet_id = k.cabinet_id
                                            AND r.dossier_id = k.dossier_id
                                            AND r.pointage_id = k.pointage_id)
                         AND NOT EXISTS (SELECT 1 FROM pointage_releve kr
                                          WHERE kr.cabinet_id = k.cabinet_id
                                            AND kr.dossier_id = k.dossier_id
                                            AND kr.pointage_id = k.pointage_id
                                            AND kr.ligne_releve_id = l.id))
                GROUP BY l.id, l.date, e.id, e.date_comptable
             ) x
            ORDER BY x.date_ligne, x.ligne, x.date_candidat, x.candidat
            LIMIT $6"#,
        cabinet,
        dossier,
        lignes,
        fenetre_jours,
        crate::avis::ALERTE_MOUVEMENT_PROVISOIRE,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|r| MouvementProvisoireCandidat {
        ligne: r.ligne,
        brouillon: r.brouillon,
        validee: r.validee,
    })
    .collect())
}

/// Lignes `ids` du dossier (une seule fois chacune), dans l'ordre de leur import puis du fichier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_par_id(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<LigneLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(lignes!(
        "AND l.id = ANY($3::uuid[]) ORDER BY l.import_id, l.ligne",
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}

// --- Règles de suggestion ---------------------------------------------------------------------

/// Version d'une règle de suggestion, relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegleLue {
    /// Identifiant (commun à ses versions).
    pub id: Uuid,
    /// Version.
    pub version: i32,
    /// Ordre d'application.
    pub rang: i32,
    /// Active.
    pub actif: bool,
    /// Nom.
    pub nom: String,
    /// Définition JSON canonique.
    pub definition: String,
    /// SHA-256 de la définition.
    pub empreinte: Vec<u8>,
    /// Auteur.
    pub cree_par: Uuid,
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Nouvelle version d'une règle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleRegle<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Version.
    pub version: i32,
    /// Ordre.
    pub rang: i32,
    /// Active.
    pub actif: bool,
    /// Nom.
    pub nom: &'a str,
    /// Définition JSON canonique.
    pub definition: &'a str,
    /// SHA-256 de la définition.
    pub empreinte: &'a [u8; 32],
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Nombre de règles (distinctes) du dossier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn nombre_de_regles(tx: &mut TransactionTenant) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(DISTINCT id) AS "n!" FROM regle_releve
           WHERE cabinet_id = $1 AND dossier_id = $2"#,
        cabinet,
        dossier,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Inscrit une version de règle, par l'utilisateur du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn inserer_regle(
    tx: &mut TransactionTenant,
    r: &NouvelleRegle<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO regle_releve (cabinet_id, dossier_id, id, version, rang, actif, nom, \
         definition, empreinte, cree_par, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        cabinet,
        dossier,
        r.id,
        r.version,
        r.rang,
        r.actif,
        r.nom,
        r.definition,
        r.empreinte.as_slice(),
        auteur,
        r.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Version `version` de la règle `id` ; sans version, la dernière.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lire_regle(
    tx: &mut TransactionTenant,
    id: Uuid,
    version: Option<i32>,
) -> Result<Option<RegleLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        RegleLue,
        "SELECT id, version, rang, actif, nom, definition, empreinte, cree_par, cree_le \
         FROM regle_releve WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 \
           AND ($4::integer IS NULL OR version = $4) ORDER BY version DESC LIMIT 1",
        cabinet,
        dossier,
        id,
        version,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Dernière version de chaque règle du dossier, dans l'ordre d'application (rang, identifiant),
/// actives seulement si `actives` ; `limite` au plus, après la règle `apres` (curseur).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_regles(
    tx: &mut TransactionTenant,
    actives: bool,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<RegleLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        RegleLue,
        r#"
        WITH derniere AS (
            SELECT DISTINCT ON (id) id, version, rang, actif, nom, definition, empreinte,
                   cree_par, cree_le
            FROM regle_releve WHERE cabinet_id = $1 AND dossier_id = $2
            ORDER BY id, version DESC
        )
        SELECT d.id AS "id!", d.version AS "version!", d.rang AS "rang!", d.actif AS "actif!",
               d.nom AS "nom!", d.definition AS "definition!", d.empreinte AS "empreinte!",
               d.cree_par AS "cree_par!", d.cree_le AS "cree_le!"
        FROM derniere d
        WHERE (NOT $3 OR d.actif)
          AND ($4::uuid IS NULL
               OR (d.rang, d.id) > (SELECT c.rang, c.id FROM derniere c WHERE c.id = $4))
        ORDER BY d.rang, d.id
        LIMIT $5
        "#,
        cabinet,
        dossier,
        actives,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?)
}

// --- Comptes désignés par le dossier (rôles de `syscohada`) -----------------------------------

/// Désignation d'un rôle relue : version, compte et son numéro, auteur, instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignationLue {
    /// Version.
    pub version: i32,
    /// Compte désigné.
    pub compte_id: Uuid,
    /// Numéro du compte.
    pub numero: String,
    /// Auteur.
    pub cree_par: Uuid,
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Dernière désignation du rôle `role` dans le dossier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn designation(
    tx: &mut TransactionTenant,
    role: &str,
) -> Result<Option<DesignationLue>, ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    Ok(sqlx::query_as!(
        DesignationLue,
        "SELECT d.version, d.compte_id, c.numero, d.cree_par, d.cree_le \
         FROM compte_role_dossier d \
         JOIN compte c ON c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id \
                      AND c.id = d.compte_id \
         WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.role = $3 \
         ORDER BY d.version DESC LIMIT 1",
        cabinet,
        dossier,
        role,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Inscrit la version `version` de la désignation du rôle `role`.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (version déjà prise).
pub async fn inserer_designation(
    tx: &mut TransactionTenant,
    role: &str,
    version: i32,
    compte: Uuid,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO compte_role_dossier (cabinet_id, dossier_id, role, version, compte_id, \
         cree_par, cree_le) VALUES ($1, $2, $3, $4, $5, $6, $7)",
        cabinet,
        dossier,
        role,
        version,
        compte,
        auteur,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

// --- Propositions -----------------------------------------------------------------------------

/// Nouvelle proposition de brouillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleProposition {
    /// Identifiant.
    pub id: Uuid,
    /// Ligne de relevé.
    pub ligne: Uuid,
    /// Brouillon créé.
    pub brouillon: Uuid,
    /// `regle` ou `attente`.
    pub nature: &'static str,
    /// Règle appliquée et sa version.
    pub regle: Option<(Uuid, i32)>,
    /// Instant.
    pub cree_le: OffsetDateTime,
}

/// Inscrit une proposition, par l'utilisateur du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn inserer_proposition(
    tx: &mut TransactionTenant,
    p: &NouvelleProposition,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = contexte(tx)?;
    let auteur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO proposition_releve (cabinet_id, dossier_id, id, ligne_releve_id, \
         brouillon_id, nature, regle_id, regle_version, cree_par, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        cabinet,
        dossier,
        p.id,
        p.ligne,
        p.brouillon,
        p.nature,
        p.regle.map(|(id, _)| id),
        p.regle.map(|(_, v)| v),
        auteur,
        p.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
