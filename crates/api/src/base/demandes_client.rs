//! Demandes du cabinet au client (L4, PR 13b-1 ; migration `0671` ; spec §9.6 et §19 ; ADR 0042
//! point 3) : création d'une demande groupée de « mouvements à justifier » (ou d'une question
//! libre), annulation, lecture par le cabinet et lecture par le client destinataire.
//!
//! Deux populations d'appelants, comme [`super::portail`] :
//! - le **cabinet** (rôle applicatif) crée, annule et lit toutes les demandes du dossier ;
//! - le **client** (rôle `sigma_portail`) ne lit que **les demandes qui lui sont adressées**, et
//!   seulement leur **instantané** (date, montant, devise, libellé nettoyé) : jamais `ligne_releve`.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par cabinet **et** dossier du
//! contexte, en plus de la RLS ; la lecture du client filtre en outre par son utilisateur.

use std::collections::BTreeMap;

use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::brouillard::decimal_canonique;
use super::{ErreurBase, TransactionTenant};

/// Longueur maximale (en caractères) du libellé copié pour le client (celle de la table).
pub const LIBELLE_MAX: usize = 200;

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("demande hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

/// Libellé de relevé tel que le client le lira : sans caractère de contrôle, de format ni
/// bidirectionnel (remplacés par une espace), espaces ramenées à une, borné à [`LIBELLE_MAX`]
/// caractères ; un libellé vide devient `-`. Le texte du fichier de relevé n'est jamais copié tel
/// quel dans une surface exposée au client (F7.6).
#[must_use]
pub fn libelle_pour_client(brut: &str) -> String {
    let propre: String = brut
        .chars()
        .map(|c| {
            if crate::pieces::caractere_interdit(c) || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut libelle = String::new();
    for mot in propre.split_whitespace() {
        if !libelle.is_empty() {
            libelle.push(' ');
        }
        libelle.push_str(mot);
        if libelle.chars().count() >= LIBELLE_MAX {
            break;
        }
    }
    let libelle: String = libelle.chars().take(LIBELLE_MAX).collect();
    let libelle = libelle.trim_end().to_owned();
    if libelle.is_empty() {
        "-".to_owned()
    } else {
        libelle
    }
}

/// Devise copiée pour le client : trois lettres majuscules, sinon absente (le client lit alors la
/// devise du dossier).
#[must_use]
pub fn devise_pour_client(brute: Option<&str>) -> Option<String> {
    brute
        .map(str::trim)
        .filter(|d| d.len() == 3 && d.bytes().all(|o| o.is_ascii_uppercase()))
        .map(str::to_owned)
}

// --- Cabinet -------------------------------------------------------------------------------------

/// Ligne de relevé candidate à une demande (relue sous la RLS du dossier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneCandidate {
    /// Identifiant de la ligne de relevé.
    pub id: Uuid,
    /// Date du mouvement.
    pub date: Date,
    /// Libellé du relevé (brut : à nettoyer avant copie).
    pub libelle: String,
    /// Montant signé, décimal canonique.
    pub montant: String,
    /// Devise du fichier, brute.
    pub devise: Option<String>,
    /// Vrai si la ligne est « à justifier » au sens de L3 (statut `a_justifier`, spec §9.6).
    pub a_justifier: bool,
}

/// Lignes de relevé `ids` du dossier du contexte (une ligne d'un autre dossier ou inexistante est
/// absente), avec leur statut « à justifier ».
///
/// **Règle** (celle de L3 : `docs/lots/L3.md:56`, statut `a_justifier` de
/// `routes/releves/import.rs`, `statut`) : la **dernière** proposition de la ligne (proposition de
/// relevé ou d'opération de prélèvement, la plus récente) est de nature `attente` (contrepartie
/// sur le compte d'attente désigné par le dossier) et son brouillon existe encore ou a été validé.
/// Le pointage bancaire n'y change rien : il apparie la ligne à une écriture de trésorerie, pas à
/// une justification.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_candidates(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<LigneCandidate>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lues = sqlx::query!(
        r#"SELECT l.id, l.date, l.libelle, l.montant::text AS "montant!", l.devise,
                  (p.nature = 'attente'
                   AND (EXISTS (SELECT 1 FROM ecriture_validee e
                                 WHERE e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                                   AND e.id = p.brouillon_id)
                        OR EXISTS (SELECT 1 FROM brouillon b
                                    WHERE b.cabinet_id = l.cabinet_id
                                      AND b.dossier_id = l.dossier_id
                                      AND b.id = p.brouillon_id))) AS "a_justifier"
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
            WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.id = ANY($3::uuid[])
            ORDER BY l.date, l.id"#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lues
        .into_iter()
        .map(|l| LigneCandidate {
            id: l.id,
            date: l.date,
            libelle: l.libelle,
            montant: decimal_canonique(&l.montant),
            devise: l.devise,
            a_justifier: l.a_justifier.unwrap_or(false),
        })
        .collect())
}

/// Vrai si `client` a une affectation vivante au dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn client_affecte(tx: &mut TransactionTenant, client: Uuid) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM acces_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND utilisateur_id = $3
              AND retire_le IS NULL"#,
        cabinet,
        dossier,
        client,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(n > 0)
}

/// Nombre de demandes non closes du dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn nombre_demandes_ouvertes(tx: &mut TransactionTenant) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM demande_client d
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2
              AND NOT EXISTS (SELECT 1 FROM demande_client_cloture c
                               WHERE c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                                 AND c.demande_id = d.id)"#,
        cabinet,
        dossier,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Parmi `ids`, les lignes de relevé déjà citées par une demande **non close** du dossier.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lignes_deja_demandees(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT DISTINCT x.ligne_releve_id AS "id!" FROM demande_client_ligne x
            WHERE x.cabinet_id = $1 AND x.dossier_id = $2 AND x.ligne_releve_id = ANY($3::uuid[])
              AND NOT EXISTS (SELECT 1 FROM demande_client_cloture c
                               WHERE c.cabinet_id = x.cabinet_id AND c.dossier_id = x.dossier_id
                                 AND c.demande_id = x.demande_id)"#,
        cabinet,
        dossier,
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Nouvelle demande.
#[derive(Debug, Clone, Copy)]
pub struct NouvelleDemande<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Client destinataire.
    pub client: Uuid,
    /// `mouvements` ou `question`.
    pub nature: &'a str,
    /// Texte du cabinet.
    pub message: Option<&'a str>,
    /// Auteur (membre du cabinet).
    pub auteur: Uuid,
    /// Instant de création.
    pub instant: OffsetDateTime,
    /// Clé d'idempotence de l'auteur (même motif que le dépôt du portail, `0662`).
    pub cle: Uuid,
    /// SHA-256 du contenu demandé ([`empreinte_demande`]).
    pub empreinte: [u8; 32],
}

/// Empreinte du contenu d'une demande (client, nature, message, lignes dans l'ordre demandé : **l'ordre
/// est significatif**, le rang fait partie de l'instantané lu par le client) :
/// sert à distinguer le rejeu d'une même demande de la réutilisation d'une clé pour une autre.
/// Chaque champ est précédé de sa longueur (aucune ambiguïté de découpage).
#[must_use]
pub fn empreinte_demande(
    client: Uuid,
    nature: &str,
    message: Option<&str>,
    lignes: &[Uuid],
) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    fn champ(h: &mut Sha256, octets: &[u8]) {
        h.update((octets.len() as u64).to_be_bytes());
        h.update(octets);
    }
    let mut h = Sha256::new();
    champ(&mut h, b"sigma-demande-client-v1");
    champ(&mut h, client.as_bytes());
    champ(&mut h, nature.as_bytes());
    champ(&mut h, message.unwrap_or("").as_bytes());
    h.update((lignes.len() as u64).to_be_bytes());
    for l in lignes {
        champ(&mut h, l.as_bytes());
    }
    h.finalize().into()
}

/// Demande déjà créée par `auteur` avec la clé `cle` : son identifiant et son empreinte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn demande_par_cle(
    tx: &mut TransactionTenant,
    auteur: Uuid,
    cle: Uuid,
) -> Result<Option<(Uuid, Vec<u8>)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT id, empreinte FROM demande_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND cree_par = $3 AND cle = $4"#,
        cabinet,
        dossier,
        auteur,
        cle,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|r| (r.id, r.empreinte)))
}

/// Ligne d'une nouvelle demande : instantané déjà nettoyé.
#[derive(Debug, Clone)]
pub struct NouvelleLigne {
    /// Ligne de relevé d'origine.
    pub ligne_releve: Uuid,
    /// Date.
    pub date: Date,
    /// Montant signé, décimal canonique.
    pub montant: String,
    /// Devise (trois lettres) ou absente.
    pub devise: Option<String>,
    /// Libellé nettoyé ([`libelle_pour_client`]).
    pub libelle: String,
}

/// Inscrit la demande et ses lignes (rangs à partir de 1, dans l'ordre donné).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (client inconnu, ligne d'un autre dossier : clés
/// étrangères).
pub async fn inserer_demande(
    tx: &mut TransactionTenant,
    demande: &NouvelleDemande<'_>,
    lignes: &[NouvelleLigne],
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO demande_client (cabinet_id, dossier_id, id, utilisateur_id, nature, message, \
                                     cree_le, cree_par, cle, empreinte) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        cabinet,
        dossier,
        demande.id,
        demande.client,
        demande.nature,
        demande.message,
        demande.instant,
        demande.auteur,
        demande.cle,
        demande.empreinte.as_slice(),
    )
    .execute(tx.connexion())
    .await?;
    for (i, l) in lignes.iter().enumerate() {
        let rang = i16::try_from(i + 1).map_err(|_| ErreurBase::Donnee("trop de lignes"))?;
        sqlx::query!(
            "INSERT INTO demande_client_ligne (cabinet_id, dossier_id, demande_id, utilisateur_id, \
                                               rang, ligne_releve_id, date, montant, devise, \
                                               libelle) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::text::numeric, $9, $10)",
            cabinet,
            dossier,
            demande.id,
            demande.client,
            rang,
            l.ligne_releve,
            l.date,
            l.montant,
            l.devise,
            l.libelle,
        )
        .execute(tx.connexion())
        .await?;
    }
    Ok(())
}

/// Clôt la demande `id` (une seule fois). Faux si elle n'existe pas dans le dossier ou est déjà
/// close.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn cloturer_demande(
    tx: &mut TransactionTenant,
    id: Uuid,
    motif: &str,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query!(
        "INSERT INTO demande_client_cloture (cabinet_id, dossier_id, demande_id, utilisateur_id, \
                                             motif, cree_le, cree_par) \
         SELECT d.cabinet_id, d.dossier_id, d.id, d.utilisateur_id, $4, $5, $6 \
           FROM demande_client d \
          WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.id = $3 \
         ON CONFLICT DO NOTHING",
        cabinet,
        dossier,
        id,
        motif,
        instant,
        par,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Vrai si la demande existe dans le dossier du contexte.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn demande_existe(tx: &mut TransactionTenant, id: Uuid) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM demande_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3"#,
        cabinet,
        dossier,
        id,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(n > 0)
}

// --- Lecture (cabinet et client) ------------------------------------------------------------------

/// Ligne d'une demande, telle que le client la lit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneDemande {
    /// Rang dans la demande (à partir de 1).
    pub rang: i16,
    /// Date du mouvement.
    pub date: Date,
    /// Montant signé, décimal canonique.
    pub montant: String,
    /// Devise (trois lettres) ou absente.
    pub devise: Option<String>,
    /// Libellé nettoyé.
    pub libelle: String,
}

/// Une demande et ses lignes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeLue {
    /// Identifiant.
    pub id: Uuid,
    /// Client destinataire.
    pub client: Uuid,
    /// `mouvements` ou `question`.
    pub nature: String,
    /// Texte du cabinet.
    pub message: Option<String>,
    /// Création.
    pub cree_le: OffsetDateTime,
    /// Auteur (membre du cabinet).
    pub cree_par: Uuid,
    /// Motif de clôture (`annulee`, `traitee`), absent si la demande n'est pas close.
    pub cloture: Option<String>,
    /// Nombre de réponses du client (« répondue » : au moins une, sans clôture).
    pub reponses: i64,
    /// Lignes, par rang.
    pub lignes: Vec<LigneDemande>,
}

/// Demandes du dossier du contexte, plus récentes d'abord, avec leurs lignes. `client` : seules
/// celles adressées à ce client (le client lit toujours avec son propre identifiant, et la RLS
/// l'impose en plus) ; `ouvertes` : seules les demandes non closes. Curseur : la dernière demande
/// vue (une demande inconnue ne rend rien). `limite` demandes au plus.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_demandes(
    tx: &mut TransactionTenant,
    client: Option<Uuid>,
    ouvertes: bool,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<DemandeLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let entetes = sqlx::query!(
        r#"SELECT d.id, d.utilisateur_id, d.nature, d.message, d.cree_le, d.cree_par,
                  c.motif AS "cloture?",
                  (SELECT count(*) FROM reponse_client r
                    WHERE r.cabinet_id = d.cabinet_id AND r.dossier_id = d.dossier_id
                      AND r.demande_id = d.id) AS "reponses!"
             FROM demande_client d
             LEFT JOIN demande_client_cloture c
                    ON c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                   AND c.demande_id = d.id
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2
              AND ($3::uuid IS NULL OR d.utilisateur_id = $3)
              AND (NOT $4 OR c.motif IS NULL)
              AND ($5::uuid IS NULL OR (d.cree_le, d.id) < (
                    SELECT p.cree_le, p.id FROM demande_client p
                     WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.id = $5
                       AND ($3::uuid IS NULL OR p.utilisateur_id = $3)))
            ORDER BY d.cree_le DESC, d.id DESC
            LIMIT $6"#,
        cabinet,
        dossier,
        client,
        ouvertes,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    let ids: Vec<Uuid> = entetes.iter().map(|e| e.id).collect();
    let lignes = sqlx::query!(
        r#"SELECT demande_id, rang, date, montant::text AS "montant!", devise, libelle
             FROM demande_client_ligne
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = ANY($3::uuid[])
              AND ($4::uuid IS NULL OR utilisateur_id = $4)
            ORDER BY demande_id, rang"#,
        cabinet,
        dossier,
        &ids,
        client,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut par_demande: BTreeMap<Uuid, Vec<LigneDemande>> = BTreeMap::new();
    for l in lignes {
        par_demande
            .entry(l.demande_id)
            .or_default()
            .push(LigneDemande {
                rang: l.rang,
                date: l.date,
                montant: decimal_canonique(&l.montant),
                devise: l.devise,
                libelle: l.libelle,
            });
    }
    Ok(entetes
        .into_iter()
        .map(|e| DemandeLue {
            id: e.id,
            client: e.utilisateur_id,
            nature: e.nature,
            message: e.message,
            cree_le: e.cree_le,
            cree_par: e.cree_par,
            cloture: e.cloture,
            reponses: e.reponses,
            lignes: par_demande.remove(&e.id).unwrap_or_default(),
        })
        .collect())
}

/// Demande telle que le **client** la lit : ni l'auteur au cabinet, ni la clé d'idempotence, ni
/// l'empreinte, ni le motif de clôture (colonnes que `sigma_portail` n'a pas le droit de lire,
/// `0671`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeDuClient {
    /// Identifiant.
    pub id: Uuid,
    /// `mouvements` ou `question`.
    pub nature: String,
    /// Texte du cabinet.
    pub message: Option<String>,
    /// Instant de création.
    pub cree_le: OffsetDateTime,
    /// Lignes, par rang.
    pub lignes: Vec<LigneDemande>,
}

/// Demandes **ouvertes** adressées à `client` dans le dossier du contexte, plus récentes d'abord,
/// avec leurs lignes ; curseur : la dernière demande vue ; `limite` demandes au plus. Ne lit que
/// les colonnes ouvertes au rôle du portail.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn demandes_ouvertes_du_client(
    tx: &mut TransactionTenant,
    client: Uuid,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<DemandeDuClient>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let entetes = sqlx::query!(
        r#"SELECT d.id, d.nature, d.message, d.cree_le
             FROM demande_client d
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3
              AND NOT EXISTS (SELECT 1 FROM demande_client_cloture c
                               WHERE c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                                 AND c.demande_id = d.id)
              AND ($4::uuid IS NULL OR (d.cree_le, d.id) < (
                    SELECT p.cree_le, p.id FROM demande_client p
                     WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.id = $4
                       AND p.utilisateur_id = $3))
            ORDER BY d.cree_le DESC, d.id DESC
            LIMIT $5"#,
        cabinet,
        dossier,
        client,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    let ids: Vec<Uuid> = entetes.iter().map(|e| e.id).collect();
    let lignes = sqlx::query!(
        r#"SELECT demande_id, rang, date, montant::text AS "montant!", devise, libelle
             FROM demande_client_ligne
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = ANY($3::uuid[])
              AND utilisateur_id = $4
            ORDER BY demande_id, rang"#,
        cabinet,
        dossier,
        &ids,
        client,
    )
    .fetch_all(tx.connexion())
    .await?;
    let mut par_demande: BTreeMap<Uuid, Vec<LigneDemande>> = BTreeMap::new();
    for l in lignes {
        par_demande
            .entry(l.demande_id)
            .or_default()
            .push(LigneDemande {
                rang: l.rang,
                date: l.date,
                montant: decimal_canonique(&l.montant),
                devise: l.devise,
                libelle: l.libelle,
            });
    }
    Ok(entetes
        .into_iter()
        .map(|e| DemandeDuClient {
            id: e.id,
            nature: e.nature,
            message: e.message,
            cree_le: e.cree_le,
            lignes: par_demande.remove(&e.id).unwrap_or_default(),
        })
        .collect())
}

/// Demande **ouverte** `id` adressée à `client` (ni close, ni adressée à un autre client, ni d'un
/// autre dossier : absente), avec ses lignes. Ne lit que les colonnes ouvertes au rôle du portail.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn demande_ouverte_du_client(
    tx: &mut TransactionTenant,
    client: Uuid,
    id: Uuid,
) -> Result<Option<DemandeDuClient>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let Some(e) = sqlx::query!(
        r#"SELECT d.id, d.nature, d.message, d.cree_le
             FROM demande_client d
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3 AND d.id = $4
              AND NOT EXISTS (SELECT 1 FROM demande_client_cloture c
                               WHERE c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                                 AND c.demande_id = d.id)"#,
        cabinet,
        dossier,
        client,
        id,
    )
    .fetch_optional(tx.connexion())
    .await?
    else {
        return Ok(None);
    };
    let lignes = sqlx::query!(
        r#"SELECT rang, date, montant::text AS "montant!", devise, libelle
             FROM demande_client_ligne
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3 AND utilisateur_id = $4
            ORDER BY rang"#,
        cabinet,
        dossier,
        id,
        client,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(Some(DemandeDuClient {
        id: e.id,
        nature: e.nature,
        message: e.message,
        cree_le: e.cree_le,
        lignes: lignes
            .into_iter()
            .map(|l| LigneDemande {
                rang: l.rang,
                date: l.date,
                montant: decimal_canonique(&l.montant),
                devise: l.devise,
                libelle: l.libelle,
            })
            .collect(),
    }))
}

/// Une demande du dossier du contexte, avec ses lignes.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lire_demande(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Option<DemandeLue>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let e = sqlx::query!(
        r#"SELECT d.id, d.utilisateur_id, d.nature, d.message, d.cree_le, d.cree_par,
                  c.motif AS "cloture?",
                  (SELECT count(*) FROM reponse_client r
                    WHERE r.cabinet_id = d.cabinet_id AND r.dossier_id = d.dossier_id
                      AND r.demande_id = d.id) AS "reponses!"
             FROM demande_client d
             LEFT JOIN demande_client_cloture c
                    ON c.cabinet_id = d.cabinet_id AND c.dossier_id = d.dossier_id
                   AND c.demande_id = d.id
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.id = $3"#,
        cabinet,
        dossier,
        id,
    )
    .fetch_optional(tx.connexion())
    .await?;
    let Some(e) = e else {
        return Ok(None);
    };
    let lignes = sqlx::query!(
        r#"SELECT rang, date, montant::text AS "montant!", devise, libelle
             FROM demande_client_ligne
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3
            ORDER BY rang"#,
        cabinet,
        dossier,
        id,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(Some(DemandeLue {
        id: e.id,
        client: e.utilisateur_id,
        nature: e.nature,
        message: e.message,
        cree_le: e.cree_le,
        cree_par: e.cree_par,
        cloture: e.cloture,
        reponses: e.reponses,
        lignes: lignes
            .into_iter()
            .map(|l| LigneDemande {
                rang: l.rang,
                date: l.date,
                montant: decimal_canonique(&l.montant),
                devise: l.devise,
                libelle: l.libelle,
            })
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_libelle_est_nettoye_et_borne() {
        assert_eq!(
            libelle_pour_client("  VIR  Client\tA \u{202E}evil\n"),
            "VIR Client A evil"
        );
        assert_eq!(libelle_pour_client("\u{0000}\u{202E}"), "-");
        assert_eq!(libelle_pour_client(""), "-");
        let long = "a".repeat(500);
        assert_eq!(libelle_pour_client(&long).chars().count(), LIBELLE_MAX);
        let mots = "mot ".repeat(100);
        let l = libelle_pour_client(&mots);
        assert!(l.chars().count() <= LIBELLE_MAX && !l.ends_with(' '));
    }

    #[test]
    fn la_devise_n_est_copiee_que_si_elle_a_trois_lettres_majuscules() {
        assert_eq!(devise_pour_client(Some(" XOF ")), Some("XOF".to_owned()));
        assert_eq!(devise_pour_client(Some("ZZD")), Some("ZZD".to_owned()));
        assert_eq!(devise_pour_client(Some("xof")), None);
        assert_eq!(devise_pour_client(Some("FCFA")), None);
        assert_eq!(devise_pour_client(None), None);
    }
}
