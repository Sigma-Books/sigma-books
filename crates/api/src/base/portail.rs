//! Portail client côté base (L4, PR 13a ; migrations `0660` à `0664` ; ADR 0042) : pool de
//! connexions **distinct** sous le rôle `sigma_portail`, contrôle de ce rôle au démarrage,
//! affectation d'un client à un dossier, registre de dépôt idempotent et suivi des pièces.
//!
//! Deux populations d'appelants, deux rôles de base :
//! - le **cabinet** (rôle applicatif) invite et affecte un client, retire son affectation, lit ses
//!   clients, et motive le refus d'une pièce du portail ([`affecter_client`], [`retirer_client`],
//!   [`lister_clients`], [`ecrire_refus`]) ;
//! - le **client** (rôle `sigma_portail`, transaction ouverte sur le pool du portail) dépose et lit
//!   ses pièces ([`depot_par_cle`], [`inserer_depot`], [`lister_depots`]…). Ce rôle n'a **aucun**
//!   droit sur `piece` : « ses pièces » sont les lignes de `depot_portail`, jamais celles du
//!   cabinet ni du courriel.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte de la [`TransactionTenant`], en plus de la RLS.

use sqlx::postgres::{PgPool, PgPoolOptions};
use time::OffsetDateTime;
use uuid::Uuid;

use super::organisation::AccesDossier;
use super::{
    ErreurBase, IdAccesDossier, IdCabinet, IdDossier, IdUtilisateur, ReglagesPool,
    TransactionTenant, verifier_role_application,
};

/// Tables que le rôle du portail peut **lire** (catalogue `catalogue/portail.toml`). Seconde
/// vérification, sur la base réelle, avant de servir : une table lisible hors de cette liste
/// refuse le démarrage.
const LECTURES_PORTAIL: &[&str] = &[
    "appartenance",
    "cabinet",
    "dossier",
    "acces\\_client",
    "parametres\\_fiscaux\\_dossier",
    "depot\\_portail",
    "depot\\_portail\\_decompte",
    "suivi\\_piece\\_portail",
    "demande\\_client",
    "demande\\_client\\_ligne",
    "demande\\_client\\_cloture",
    "reponse\\_client",
    "reponse\\_client\\_jointe",
    "traitement\\_piece",
    "audit\\_tete\\_dossier",
];

/// Tables que le rôle du portail peut **écrire** (`INSERT`, ou `UPDATE` des seules colonnes de
/// tête de l'audit).
const ECRITURES_PORTAIL: &[&str] = &[
    "piece",
    "depot\\_portail",
    "depot\\_portail\\_decompte",
    "reponse\\_client",
    "reponse\\_client\\_jointe",
    "traitement\\_piece",
    "tache",
    "audit\\_dossier",
    "audit\\_tete\\_dossier",
];

/// Ouvre le pool de connexions du rôle **`sigma_portail`** (ADR 0042 point 1), distinct de celui
/// du rôle applicatif.
///
/// # Errors
/// Connexion impossible, ou rôle inattendu ou trop privilégié
/// ([`ErreurBase::RoleTropPrivilegie`]).
pub async fn ouvrir_pool_portail(url: &str, reglages: ReglagesPool) -> Result<PgPool, ErreurBase> {
    let pool = PgPoolOptions::new()
        .max_connections(reglages.connexions_max)
        .acquire_timeout(reglages.attente_max)
        .connect(url)
        .await?;
    verifier_role_portail(&pool).await?;
    Ok(pool)
}

/// Vérifie que le rôle courant des connexions du pool est bien `sigma_portail`, au plus privilégié
/// que prévu : les contrôles de [`verifier_role_application`], ni membre de `sigma_application` ni
/// de `sigma_ia`, ni `DELETE` ni `TRUNCATE` nulle part, aucun droit de lecture hors
/// [`LECTURES_PORTAIL`], aucun droit d'écriture hors [`ECRITURES_PORTAIL`].
///
/// # Errors
/// [`ErreurBase::RoleTropPrivilegie`], ou erreur de PostgreSQL.
pub async fn verifier_role_portail(pool: &PgPool) -> Result<(), ErreurBase> {
    verifier_role_application(pool).await?;
    let lectures: Vec<String> = LECTURES_PORTAIL.iter().map(|m| (*m).to_owned()).collect();
    let ecritures: Vec<String> = ECRITURES_PORTAIL.iter().map(|m| (*m).to_owned()).collect();
    let role = sqlx::query!(
        r#"
        SELECT
            (current_user::text = 'sigma_portail') AS "est_portail!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_roles m
                WHERE m.rolname IN ('sigma_application', 'sigma_ia')
                  AND pg_has_role(current_user, m.oid, 'MEMBER')
            ) AS "membre_autre_role!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                CROSS JOIN (VALUES ('DELETE'), ('TRUNCATE')) AS d (droit)
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
                  AND has_table_privilege(current_user, c.oid, d.droit)
            ) AS "supprime!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p', 'v')
                  AND c.relname NOT LIKE ALL (ARRAY(SELECT unnest($1::text[])))
                  AND (has_table_privilege(current_user, c.oid, 'SELECT')
                       OR has_any_column_privilege(current_user, c.oid, 'SELECT'))
            ) AS "lit_trop!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                CROSS JOIN (VALUES ('INSERT'), ('UPDATE')) AS d (droit)
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p', 'v')
                  AND c.relname NOT LIKE ALL (ARRAY(SELECT unnest($2::text[])))
                  AND (has_table_privilege(current_user, c.oid, d.droit)
                       OR has_any_column_privilege(current_user, c.oid, d.droit))
            ) AS "ecrit_trop!"
        "#,
        &lectures,
        &ecritures
    )
    .fetch_one(pool)
    .await?;
    if !role.est_portail {
        return Err(ErreurBase::RoleTropPrivilegie("pas le rôle sigma_portail"));
    }
    if role.membre_autre_role {
        return Err(ErreurBase::RoleTropPrivilegie(
            "membre de sigma_application ou de sigma_ia",
        ));
    }
    if role.supprime {
        return Err(ErreurBase::RoleTropPrivilegie(
            "DELETE ou TRUNCATE sur une table",
        ));
    }
    if role.lit_trop {
        return Err(ErreurBase::RoleTropPrivilegie(
            "lecture d'une table hors de la liste du portail",
        ));
    }
    if role.ecrit_trop {
        return Err(ErreurBase::RoleTropPrivilegie(
            "écriture d'une table hors de la liste du portail",
        ));
    }
    Ok(())
}

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let contexte = tx.contexte();
    let dossier = contexte
        .id_dossier()
        .ok_or(ErreurBase::Donnee("contexte de dossier requis"))?;
    Ok((contexte.id_cabinet(), dossier))
}

// --- Affectation d'un client (cabinet) ---------------------------------------------------------

/// Issue de l'affectation d'un client à un dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueAffectation {
    /// Affecté.
    Affecte(IdAccesDossier),
    /// Le client n'est pas (ou plus) un client actif de ce cabinet.
    ClientInconnu,
    /// Une affectation vivante existe déjà.
    DejaAffecte,
}

/// Affecte le client `client` au dossier `dossier` du cabinet du contexte (contexte de cabinet :
/// la politique de `acces_client` admet alors tout dossier du cabinet, comme `acces_dossier`). Le
/// client doit avoir une appartenance **active** de rôle `client` dans ce cabinet (clé étrangère
/// composite de la table : la ligne ne peut viser qu'un client).
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn affecter_client(
    tx: &mut TransactionTenant,
    client: IdUtilisateur,
    dossier: IdDossier,
    par: IdUtilisateur,
    instant: OffsetDateTime,
) -> Result<IssueAffectation, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet();
    let actif = sqlx::query_scalar!(
        "SELECT actif FROM appartenance \
         WHERE cabinet_id = $1 AND utilisateur_id = $2 AND role = 'client' FOR SHARE",
        cabinet.uuid(),
        client.uuid(),
    )
    .fetch_optional(tx.connexion())
    .await?;
    if actif != Some(true) {
        return Ok(IssueAffectation::ClientInconnu);
    }
    let id = IdAccesDossier::nouveau();
    let n = sqlx::query!(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
        cabinet.uuid(),
        dossier.uuid(),
        id.uuid(),
        client.uuid(),
        instant,
        par.uuid(),
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(if n == 1 {
        IssueAffectation::Affecte(id)
    } else {
        IssueAffectation::DejaAffecte
    })
}

/// Retire l'affectation vivante du client au dossier `dossier` (l'historique reste). Faux si le
/// client n'y était pas affecté.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn retirer_client(
    tx: &mut TransactionTenant,
    client: IdUtilisateur,
    dossier: IdDossier,
    par: IdUtilisateur,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet();
    let n = sqlx::query!(
        "UPDATE acces_client SET retire_le = $4, retire_par = $5 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND utilisateur_id = $3 AND retire_le IS NULL",
        cabinet.uuid(),
        dossier.uuid(),
        client.uuid(),
        instant,
        par.uuid(),
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Un client affecté au dossier, tel que le voit le cabinet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientAffecte {
    /// Identifiant de l'utilisateur.
    pub utilisateur: IdUtilisateur,
    /// Nom.
    pub nom: String,
    /// Dossier de l'affectation.
    pub dossier: IdDossier,
    /// Affecté depuis.
    pub depuis: OffsetDateTime,
}

/// Les affectations vivantes des clients du cabinet du contexte, par nom puis par dossier.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn lister_clients(tx: &mut TransactionTenant) -> Result<Vec<ClientAffecte>, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet();
    let lignes = sqlx::query!(
        "SELECT u.id, u.nom, a.dossier_id, a.cree_le FROM acces_client a \
         JOIN utilisateur u ON u.id = a.utilisateur_id \
         WHERE a.cabinet_id = $1 AND a.retire_le IS NULL \
         ORDER BY u.nom, u.id, a.dossier_id",
        cabinet.uuid(),
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes
        .into_iter()
        .map(|l| ClientAffecte {
            utilisateur: IdUtilisateur::depuis_uuid(l.id),
            nom: l.nom,
            dossier: IdDossier::depuis_uuid(l.dossier_id),
            depuis: l.cree_le,
        })
        .collect())
}

/// Affectation vivante de l'utilisateur du contexte au dossier `dossier`, lue sur `acces_client`
/// (jamais sur `acces_dossier`, qui sert aux politiques du cabinet). Une affectation retirée est
/// absente. Sert à décider (Cedar) et à relire l'affectation à **chaque** requête (F1.29).
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn lire_acces_client(
    tx: &mut TransactionTenant,
    dossier: IdDossier,
) -> Result<Option<AccesDossier>, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet().uuid();
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    let contexte = tx.contexte().id_dossier().map(IdDossier::uuid);
    let ligne = sqlx::query!(
        "SELECT id, dossier_id FROM acces_client \
         WHERE cabinet_id = $1 AND utilisateur_id = $2 AND dossier_id = $3 AND retire_le IS NULL \
           AND ($4::uuid IS NULL OR dossier_id = $4)",
        cabinet,
        utilisateur,
        dossier.uuid(),
        contexte,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| AccesDossier {
        id: IdAccesDossier::depuis_uuid(l.id),
        dossier: IdDossier::depuis_uuid(l.dossier_id),
        validation_deleguee: false,
    }))
}

// --- Dépôt idempotent (client) ------------------------------------------------------------------

/// Un dépôt du registre du portail : la pièce telle que le client la connaît.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Depot {
    /// Identifiant de la pièce.
    pub piece: Uuid,
    /// Clé d'idempotence de l'appareil.
    pub cle: Uuid,
    /// Empreinte SHA-256 du contenu.
    pub empreinte: Vec<u8>,
    /// Type de contenu.
    pub type_contenu: String,
    /// Taille en octets.
    pub taille: i64,
    /// Nom d'origine, métadonnée du client.
    pub nom_origine: Option<String>,
    /// Instant du dépôt.
    pub deposee_le: OffsetDateTime,
    /// Fin de vie de la clé d'idempotence.
    pub expire_le: OffsetDateTime,
}

/// Nouvelle ligne du registre de dépôt.
#[derive(Debug, Clone, Copy)]
pub struct NouveauDepot<'a> {
    /// Pièce déposée.
    pub piece: Uuid,
    /// Clé d'idempotence.
    pub cle: Uuid,
    /// Empreinte SHA-256.
    pub empreinte: &'a [u8],
    /// Type de contenu stocké.
    pub type_contenu: &'a str,
    /// Taille.
    pub taille: i64,
    /// Nom d'origine.
    pub nom_origine: Option<&'a str>,
    /// Instant du dépôt.
    pub deposee_le: OffsetDateTime,
    /// Fin de vie de la clé.
    pub expire_le: OffsetDateTime,
}

/// Tente de prendre le verrou **non bloquant** de dépôt du dossier (tenu jusqu'à la fin de la
/// transaction) : un seul dépôt s'écrit à la fois par dossier, pour que rejeu, doublon et débit se
/// lisent sur un état stable. Faux si un autre dépôt est en cours : l'appelant répond aussitôt
/// (429), sans attendre ni garder une connexion du pool partagé entre cabinets.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn essayer_verrou_depots(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let pris = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock(hashtextextended('portail:' || $1::text || ':' || $2::text, 0)) AS "pris!""#,
        cabinet.uuid().to_string(),
        dossier.uuid().to_string(),
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(pris)
}

/// Dépôt de l'utilisateur du contexte portant la clé `cle`, dans le dossier du contexte, avec son
/// sort réel (rejeu d'un dépôt : le client reçoit l'état véritable de sa pièce).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn depot_par_cle(
    tx: &mut TransactionTenant,
    cle: Uuid,
) -> Result<Option<PieceSuivie>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    let l = sqlx::query!(
        r#"
        SELECT d.piece_id, d.cle, d.empreinte, d.type_contenu, d.taille, d.nom_origine,
               d.deposee_le, d.expire_le,
               s.statut AS "statut?", s.motif_code AS "motif_code?",
               s.motif_texte AS "motif_texte?"
        FROM depot_portail d
        LEFT JOIN suivi_piece_portail s
               ON s.cabinet_id = d.cabinet_id AND s.dossier_id = d.dossier_id
              AND s.piece_id = d.piece_id
        WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3 AND d.cle = $4
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        utilisateur,
        cle,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(l.map(|l| PieceSuivie {
        depot: Depot {
            piece: l.piece_id,
            cle: l.cle,
            empreinte: l.empreinte,
            type_contenu: l.type_contenu,
            taille: l.taille,
            nom_origine: l.nom_origine,
            deposee_le: l.deposee_le,
            expire_le: l.expire_le,
        },
        statut: l.statut,
        motif_code: l.motif_code,
        motif_texte: l.motif_texte,
    }))
}

/// Dépôts **du client du contexte**, dans le dossier du contexte, de même empreinte et **non
/// refusés** : le registre ne contient que des pièces du portail, et le client ne voit pas le
/// dépôt d'un autre client ; jamais le signe d'une pièce du cabinet ou du courriel (F3.5).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn depots_de_meme_empreinte(
    tx: &mut TransactionTenant,
    empreinte: &[u8],
) -> Result<Vec<Depot>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    let lignes = sqlx::query_as!(
        Depot,
        "SELECT d.piece_id AS piece, d.cle, d.empreinte, d.type_contenu, d.taille, d.nom_origine, \
                d.deposee_le, d.expire_le \
         FROM depot_portail d \
         LEFT JOIN suivi_piece_portail s \
                ON s.cabinet_id = d.cabinet_id AND s.dossier_id = d.dossier_id \
               AND s.piece_id = d.piece_id \
         WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3 \
           AND d.empreinte = $4 AND COALESCE(s.statut, '') <> 'refusee' \
         ORDER BY d.deposee_le, d.piece_id",
        cabinet.uuid(),
        dossier.uuid(),
        utilisateur,
        empreinte,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes)
}

/// Nombre de dépôts du client du contexte depuis `depuis_heure`, du client depuis `depuis_jour`,
/// et du dossier entier depuis `depuis_jour` : `(client par heure, client par jour, dossier par
/// jour)`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn compter_depots(
    tx: &mut TransactionTenant,
    depuis_heure: OffsetDateTime,
    depuis_jour: OffsetDateTime,
) -> Result<(i64, i64, i64), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    let l = sqlx::query!(
        r#"
        SELECT count(*) FILTER (WHERE utilisateur_id = $3 AND deposee_le >= $4) AS "heure!",
               count(*) FILTER (WHERE utilisateur_id = $3 AND deposee_le >= $5) AS "jour!",
               (SELECT count(*) FROM depot_portail_decompte x
                 WHERE x.cabinet_id = $1 AND x.dossier_id = $2
                   AND x.heure >= date_trunc('hour', $5::timestamptz, 'UTC'))
                   AS "dossier!"
        FROM depot_portail
        WHERE cabinet_id = $1 AND dossier_id = $2
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        utilisateur,
        depuis_heure,
        depuis_jour,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok((l.heure, l.jour, l.dossier))
}

/// Inscrit le dépôt au registre. Appelée **après** l'insertion de la pièce, dans la même
/// transaction (clé étrangère, et contrôle différé `piece_portail_enregistree`).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (clé déjà prise : violation d'unicité).
pub async fn inserer_depot(
    tx: &mut TransactionTenant,
    depot: &NouveauDepot<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO depot_portail (cabinet_id, dossier_id, utilisateur_id, cle, piece_id, \
                                    empreinte, type_contenu, taille, nom_origine, deposee_le, \
                                    expire_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        cabinet.uuid(),
        dossier.uuid(),
        utilisateur,
        depot.cle,
        depot.piece,
        depot.empreinte,
        depot.type_contenu,
        depot.taille,
        depot.nom_origine,
        depot.deposee_le,
        depot.expire_le,
    )
    .execute(tx.connexion())
    .await?;
    // Décompte du dossier, anonyme (le rôle ne lit que ses propres dépôts, `0670`) : ni pièce ni
    // utilisateur, l'heure arrondie à l'heure entière.
    sqlx::query!(
        "INSERT INTO depot_portail_decompte (cabinet_id, dossier_id, heure) \
         VALUES ($1, $2, date_trunc('hour', $3::timestamptz, 'UTC'))",
        cabinet.uuid(),
        dossier.uuid(),
        depot.deposee_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Reçoit la pièce du portail dans le chemin du traitement (ADR 0039 point 1) : première ligne
/// `recue` de `traitement_piece` et tâche `analyse`, dans la transaction du dépôt. Écriture
/// directe : le rôle du portail ne lit pas `piece`, et ses déclencheurs (`0663`) n'admettent que
/// cette réception.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn recevoir_piece(
    tx: &mut TransactionTenant,
    piece: Uuid,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
                                       cree_le) \
         VALUES ($1, $2, $3, 1, 1, 'recue', $4)",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, \
                            cree_le, prochaine_tentative) \
         VALUES ($1, 'analyse', 'piece', $2, $3, $4, 'en_attente', now(), now()) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

// --- Suivi (client) -----------------------------------------------------------------------------

/// Une pièce du portail et son sort, tels que le client les voit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceSuivie {
    /// Le dépôt.
    pub depot: Depot,
    /// `acceptee` ou `refusee` ; `None` : en cours.
    pub statut: Option<String>,
    /// Code du motif destiné au client (refus).
    pub motif_code: Option<String>,
    /// Texte court du motif destiné au client (refus).
    pub motif_texte: Option<String>,
}

/// Les pièces du portail **du client du contexte** dans le dossier du contexte, plus récentes
/// d'abord, avec leur suivi. Curseur : la dernière pièce vue (une pièce inconnue ne rend rien) ;
/// `limite` lignes au plus.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lister_depots(
    tx: &mut TransactionTenant,
    apres: Option<Uuid>,
    limite: i64,
) -> Result<Vec<PieceSuivie>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let utilisateur = tx.contexte().id_utilisateur().uuid();
    let lignes = sqlx::query!(
        r#"
        SELECT d.piece_id, d.cle, d.empreinte, d.type_contenu, d.taille, d.nom_origine,
               d.deposee_le, d.expire_le,
               s.statut AS "statut?", s.motif_code AS "motif_code?",
               s.motif_texte AS "motif_texte?"
        FROM depot_portail d
        LEFT JOIN suivi_piece_portail s
               ON s.cabinet_id = d.cabinet_id AND s.dossier_id = d.dossier_id
              AND s.piece_id = d.piece_id
        WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3
          AND ($4::uuid IS NULL OR (d.deposee_le, d.piece_id) < (
                SELECT c.deposee_le, c.piece_id FROM depot_portail c
                WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.utilisateur_id = $3
                  AND c.piece_id = $4))
        ORDER BY d.deposee_le DESC, d.piece_id DESC
        LIMIT $5
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        utilisateur,
        apres,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes
        .into_iter()
        .map(|l| PieceSuivie {
            depot: Depot {
                piece: l.piece_id,
                cle: l.cle,
                empreinte: l.empreinte,
                type_contenu: l.type_contenu,
                taille: l.taille,
                nom_origine: l.nom_origine,
                deposee_le: l.deposee_le,
                expire_le: l.expire_le,
            },
            statut: l.statut,
            motif_code: l.motif_code,
            motif_texte: l.motif_texte,
        })
        .collect())
}

// --- Refus d'une pièce du portail (cabinet) ------------------------------------------------------

/// Motifs destinés au client, liste fermée (migration `0662`).
pub const MOTIFS_CLIENT: [&str; 5] = [
    "illisible",
    "incomplete",
    "hors_dossier",
    "doublon",
    "autre",
];

/// Vrai si la pièce du dossier du contexte est de source `portail`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn est_piece_du_portail(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let source = sqlx::query_scalar!(
        "SELECT source FROM piece WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(matches!(source.flatten().as_deref(), Some("portail")))
}

/// Inscrit le refus d'une pièce du portail, avec le motif destiné au client, dans la transaction
/// de l'écart de la pièce.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (motif hors liste : contrainte).
pub async fn ecrire_refus(
    tx: &mut TransactionTenant,
    piece: Uuid,
    code: &str,
    texte: Option<&str>,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, motif_code, \
                                          motif_texte, cree_le) \
         VALUES ($1, $2, $3, 'refusee', $4, $5, $6)",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        code,
        texte,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}
