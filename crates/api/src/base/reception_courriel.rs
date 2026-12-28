//! Réception du dépôt par courriel côté base (L4, PR 14b-2b ; migrations `0681` à `0684` ; ADR 0044
//! amendements du 2026-12-23, du 2026-12-24 et du 2026-12-25) : pool distinct sous le rôle
//! **`sigma_courriel`**, contrôle de ce rôle au démarrage, file transitoire `courriel_attente`
//! (consigner, prendre les messages expirés, supprimer), compteurs agrégés, et lignes de
//! `courriel_recu` et de son registre.
//!
//! Trois contextes de RLS, trois sortes de transactions :
//! - [`TransactionCourriel`] : **sans cabinet**, `sigma.travail = 'courriel'` ; la seule qui voit la
//!   file et les compteurs (tables d'instance) ;
//! - la recherche de l'adresse par l'empreinte du jeton ([`rechercher_adresse`]) : ni cabinet ni
//!   dossier, le réglage `sigma.jeton_adresse` (politique « porteur » de `0683`) ;
//! - [`TransactionTenant`] ordinaire, au contexte du dossier de l'adresse trouvée et de
//!   l'utilisateur technique `depot_courriel` : tout le reste (courriels reçus, registre, pièces).
//!
//! **Aucune donnée du message** n'est une valeur de journal ou d'erreur : seuls des codes de listes
//! fermées sortent d'ici (F2.11). Niveau « requête » de l'isolation (ADR 0011) : chaque requête de
//! tenant filtre par le cabinet **et** le dossier du contexte, en plus de la RLS.

use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions};
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, ReglagesPool, TransactionTenant, verifier_role_application};

/// Tables que le rôle du courriel peut **lire** (catalogue `catalogue/courriel.toml`). Seconde
/// vérification, sur la base réelle, avant de servir : une table lisible hors de cette liste
/// refuse le démarrage. **`piece` n'y est pas** : ses pièces sont les lignes de son registre.
const LECTURES_COURRIEL: &[&str] = &[
    "adresse\\_depot",
    "dossier",
    "parametres\\_fiscaux\\_dossier",
    "courriel\\_recu",
    "courriel\\_recu\\_piece",
    "courriel\\_attente",
    "courriel\\_compteur",
    "traitement\\_piece",
    "depot\\_portail",
    "audit\\_tete\\_dossier",
];

/// Tables que le rôle du courriel peut **écrire** (`INSERT` ou `UPDATE` de colonnes).
const ECRITURES_COURRIEL: &[&str] = &[
    "courriel\\_recu",
    "courriel\\_recu\\_piece",
    "courriel\\_attente",
    "courriel\\_compteur",
    "piece",
    "traitement\\_piece",
    "tache",
    "audit\\_dossier",
    "audit\\_tete\\_dossier",
];

/// Ouvre le pool de connexions du rôle **`sigma_courriel`** (ADR 0044 point 6), distinct de celui
/// du rôle applicatif.
///
/// # Errors
/// Connexion impossible, ou rôle inattendu ou trop privilégié
/// ([`ErreurBase::RoleTropPrivilegie`]).
pub async fn ouvrir_pool_courriel(url: &str, reglages: ReglagesPool) -> Result<PgPool, ErreurBase> {
    let pool = PgPoolOptions::new()
        .max_connections(reglages.connexions_max)
        .acquire_timeout(reglages.attente_max)
        .connect(url)
        .await?;
    verifier_role_courriel(&pool).await?;
    Ok(pool)
}

/// Vérifie que le rôle courant des connexions du pool est bien `sigma_courriel`, au plus
/// privilégié que prévu : les contrôles de [`verifier_role_application`], ni membre de
/// `sigma_application`, `sigma_ia` ou `sigma_portail`, aucun `TRUNCATE`, `DELETE` **seulement** sur
/// la file transitoire (`courriel_attente`), aucun droit de lecture hors [`LECTURES_COURRIEL`],
/// aucun droit d'écriture hors [`ECRITURES_COURRIEL`].
///
/// # Errors
/// [`ErreurBase::RoleTropPrivilegie`], ou erreur de PostgreSQL.
pub async fn verifier_role_courriel(pool: &PgPool) -> Result<(), ErreurBase> {
    verifier_role_application(pool).await?;
    let lectures: Vec<String> = LECTURES_COURRIEL.iter().map(|m| (*m).to_owned()).collect();
    let ecritures: Vec<String> = ECRITURES_COURRIEL.iter().map(|m| (*m).to_owned()).collect();
    let role = sqlx::query!(
        r#"
        SELECT
            (current_user::text = 'sigma_courriel') AS "est_courriel!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_roles m
                WHERE m.rolname IN ('sigma_application', 'sigma_ia', 'sigma_portail')
                  AND pg_has_role(current_user, m.oid, 'MEMBER')
            ) AS "membre_autre_role!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
                  AND (has_table_privilege(current_user, c.oid, 'TRUNCATE')
                       OR (c.relname <> 'courriel_attente'
                           AND has_table_privilege(current_user, c.oid, 'DELETE')))
            ) AS "supprime_trop!",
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
            ) AS "ecrit_trop!",
            (has_table_privilege(current_user, 'public.piece'::regclass, 'SELECT')
             OR has_any_column_privilege(current_user, 'public.piece'::regclass, 'SELECT'))
                AS "lit_les_pieces!",
            has_any_column_privilege(current_user, 'public.adresse_depot'::regclass, 'SELECT')
             AND (has_column_privilege(current_user, 'public.adresse_depot'::regclass,
                                       'jeton_hache', 'SELECT')) AS "lit_l_empreinte!"
        "#,
        &lectures,
        &ecritures
    )
    .fetch_one(pool)
    .await?;
    if !role.est_courriel {
        return Err(ErreurBase::RoleTropPrivilegie("pas le rôle sigma_courriel"));
    }
    if role.membre_autre_role {
        return Err(ErreurBase::RoleTropPrivilegie(
            "membre de sigma_application, de sigma_ia ou de sigma_portail",
        ));
    }
    if role.supprime_trop {
        return Err(ErreurBase::RoleTropPrivilegie(
            "TRUNCATE, ou DELETE hors de la file transitoire",
        ));
    }
    if role.lit_trop {
        return Err(ErreurBase::RoleTropPrivilegie(
            "lecture d'une table hors de la liste du courriel",
        ));
    }
    if role.ecrit_trop {
        return Err(ErreurBase::RoleTropPrivilegie(
            "écriture d'une table hors de la liste du courriel",
        ));
    }
    if role.lit_les_pieces {
        return Err(ErreurBase::RoleTropPrivilegie(
            "lecture de la table des pièces",
        ));
    }
    if role.lit_l_empreinte {
        return Err(ErreurBase::RoleTropPrivilegie(
            "lecture de l'empreinte du jeton d'adresse",
        ));
    }
    Ok(())
}

// --- Listes fermées ----------------------------------------------------------------------------

/// Verdict d'authentification de l'expéditeur lu par le relais (SPF, DKIM ou DMARC), liste
/// fermée du contrat du webhook (ADR 0044 point 3). **Indicatif** : jamais une autorisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictRelais {
    /// `pass`.
    Pass,
    /// `fail`.
    Fail,
    /// `none`.
    Aucun,
    /// `neutral`.
    Neutre,
    /// `temperror`.
    ErreurTemporaire,
    /// `permerror`.
    ErreurPermanente,
}

impl VerdictRelais {
    /// Valeur stockée et échangée (minuscules).
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Aucun => "none",
            Self::Neutre => "neutral",
            Self::ErreurTemporaire => "temperror",
            Self::ErreurPermanente => "permerror",
        }
    }

    /// Lecture **stricte** : minuscules, liste fermée, aucune normalisation (une autre casse ou
    /// une autre valeur est un refus).
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        [
            Self::Pass,
            Self::Fail,
            Self::Aucun,
            Self::Neutre,
            Self::ErreurTemporaire,
            Self::ErreurPermanente,
        ]
        .into_iter()
        .find(|v| v.nom() == nom)
    }
}

/// Code d'un compteur agrégé de l'instance (`courriel_compteur`, `0682`) : aucune valeur du
/// message ni de l'adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeCompteur {
    /// Signature valide sous le secret courant.
    SecretCourant,
    /// Signature valide sous le secret précédent (rotation).
    SecretPrecedent,
    /// Destinataire qui n'a pas la forme d'une adresse de l'instance.
    DestinataireInvalide,
    /// Verdict hors de la liste fermée.
    VerdictInvalide,
    /// Jeton qui ne correspond à aucune adresse.
    AdresseInconnue,
    /// Trace d'une adresse fermée ou d'un quota non écrite (plafond de traces atteint).
    TracePlafonnee,
    /// Rejeu d'un message déjà reçu.
    Rejeu,
    /// File pleine (plafond global) : message non consigné.
    AttentePleine,
    /// Plafond du jeton présenté atteint : message non consigné.
    AttenteJetonPlein,
    /// Message supprimé de la file **sans** que son abandon ait pu être consigné (suppression
    /// forcée de la purge après `tentatives_max` essais). Le jeton sans adresse est compté
    /// `AdresseInconnue`, un message identique déjà abandonné `Rejeu` : le code ne se mélange pas
    /// (la colonne `code` est contrainte par `0682`, aucun code de plus sans migration).
    Abandon,
    /// Débit par source dépassé : le webhook a répondu **429** (le relais réessaie), sans consigner
    /// le message (`0686` ; limitation de débit du relais, ADR 0044 amendement du 2026-12-27).
    DebitSource,
}

impl CodeCompteur {
    /// Code stocké.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::SecretCourant => "secret_courant",
            Self::SecretPrecedent => "secret_precedent",
            Self::DestinataireInvalide => "destinataire_invalide",
            Self::VerdictInvalide => "verdict_invalide",
            Self::AdresseInconnue => "adresse_inconnue",
            Self::TracePlafonnee => "trace_plafonnee",
            Self::Rejeu => "rejeu",
            Self::AttentePleine => "attente_pleine",
            Self::AttenteJetonPlein => "attente_jeton_plein",
            Self::Abandon => "abandon",
            Self::DebitSource => "debit_source",
        }
    }
}

/// Issue d'un courriel reçu (`courriel_recu.issue`, `0681`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueCourriel {
    /// Au moins une pièce déposée.
    Depose,
    /// Aucune pièce admissible (tout écarté ou doublon).
    SansPiece,
    /// Refus de l'analyseur (borne).
    RefusAnalyseur,
    /// Échec d'authentification du relais, réglage « rejeter » : non déposé, verdicts stockés.
    VerdictRejete,
    /// Plafond de dépôt atteint (F3.4).
    Quota,
    /// Adresse fermée : rien du message n'est lu.
    AdresseRevoquee,
    /// Message mis en file puis jamais traité.
    Abandonne,
}

impl IssueCourriel {
    /// Valeur stockée.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Depose => "depose",
            Self::SansPiece => "sans_piece",
            Self::RefusAnalyseur => "refus_analyseur",
            Self::VerdictRejete => "verdict_rejete",
            Self::Quota => "quota",
            Self::AdresseRevoquee => "adresse_revoquee",
            Self::Abandonne => "abandonne",
        }
    }
}

/// Motif d'abandon d'un message mis en file (`courriel_recu.motif_abandon`, `0681`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotifAbandon {
    /// Délai de la file dépassé (purge).
    Expire,
    /// Tentatives de traitement épuisées.
    Tentatives,
    /// Message dont l'empreinte ne correspond plus au corps gardé (altération de la file).
    Illisible,
}

impl MotifAbandon {
    /// Valeur stockée.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Expire => "expire",
            Self::Tentatives => "tentatives",
            Self::Illisible => "illisible",
        }
    }
}

// --- Transaction de la file (sans cabinet) ------------------------------------------------------

/// Résultat de la consignation d'un message dans la file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consignation {
    /// Consigné : un travailleur le traitera.
    Consignee(Uuid),
    /// Même jeton présenté et même corps déjà en file : rejeu, rien d'ajouté (compteur `rejeu`).
    Rejeu,
    /// Plafond global de la file atteint : **rien n'est consigné** (compteur `attente_pleine`).
    FilePleine,
    /// Plafond du jeton présenté atteint : rien n'est consigné (compteur `attente_jeton_plein`).
    JetonPlein,
}

/// Message à consigner. Tous les champs sont **déjà contrôlés** par l'appelant (signature,
/// fenêtre, forme du destinataire, verdicts de la liste fermée).
#[derive(Clone, Copy)]
pub struct NouvelleAttente<'a> {
    /// Instant de la réception.
    pub recu_le: OffsetDateTime,
    /// Fin de vie du message (au plus sept jours après `recu_le`, contrainte de la base).
    pub expire_le: OffsetDateTime,
    /// Empreinte du jeton présenté (32 octets), jamais le jeton.
    pub jeton_hache: &'a [u8],
    /// Verdict SPF du relais.
    pub spf: VerdictRelais,
    /// Verdict DKIM du relais.
    pub dkim: VerdictRelais,
    /// Verdict DMARC du relais.
    pub dmarc: VerdictRelais,
    /// SHA-256 du corps reçu.
    pub empreinte: &'a [u8],
    /// Corps brut du message (au plus 64 Mio, contrainte de la base).
    pub corps: &'a [u8],
}

impl std::fmt::Debug for NouvelleAttente<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NouvelleAttente")
            .field("taille", &self.corps.len())
            .finish_non_exhaustive()
    }
}

/// Message pris dans la file par un travailleur. `Debug` ne montre ni le corps, ni le jeton, ni
/// l'empreinte.
pub struct Prise {
    /// Identifiant de la ligne.
    pub id: Uuid,
    /// Jeton de prise de ce passage : seul celui qui l'a tiré termine ou reporte la ligne.
    pub prise: Uuid,
    /// Empreinte du jeton présenté.
    pub jeton_hache: Vec<u8>,
    /// Verdict SPF du relais.
    pub spf: VerdictRelais,
    /// Verdict DKIM du relais.
    pub dkim: VerdictRelais,
    /// Verdict DMARC du relais.
    pub dmarc: VerdictRelais,
    /// SHA-256 du corps, calculée à la réception.
    pub empreinte: Vec<u8>,
    /// Corps brut. **Donnée non fiable** : jamais journalisé ni interprété comme instruction.
    pub corps: Vec<u8>,
    /// Instant de la réception.
    pub recu_le: OffsetDateTime,
    /// Fin de vie.
    pub expire_le: OffsetDateTime,
    /// Nombre de prises, celle-ci comprise.
    pub tentatives: i32,
}

impl std::fmt::Debug for Prise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prise")
            .field("tentatives", &self.tentatives)
            .finish_non_exhaustive()
    }
}

/// Message expiré pris pour être purgé : aucun corps, seulement de quoi consigner son abandon.
pub struct Expiree {
    /// Identifiant de la ligne.
    pub id: Uuid,
    /// Jeton de prise de ce passage.
    pub prise: Uuid,
    /// Empreinte du jeton présenté.
    pub jeton_hache: Vec<u8>,
    /// SHA-256 du corps.
    pub empreinte: Vec<u8>,
    /// Verdict SPF du relais.
    pub spf: VerdictRelais,
    /// Verdict DKIM du relais.
    pub dkim: VerdictRelais,
    /// Verdict DMARC du relais.
    pub dmarc: VerdictRelais,
    /// Instant de la réception.
    pub recu_le: OffsetDateTime,
    /// Nombre de prises par la purge, celle-ci comprise (la suppression forcée en dépend).
    pub tentatives: i32,
}

impl std::fmt::Debug for Expiree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Expiree(..)")
    }
}

fn verdict(texte: &str) -> Result<VerdictRelais, ErreurBase> {
    VerdictRelais::depuis_nom(texte).ok_or(ErreurBase::Donnee("verdict du relais"))
}

/// Transaction **de travail** du courriel : contexte `sigma.travail = 'courriel'`, aucun cabinet.
/// Sous RLS, elle ne voit que `courriel_attente` et `courriel_compteur`.
#[derive(Debug)]
pub struct TransactionCourriel {
    tx: Transaction<'static, Postgres>,
}

/// Ouvre la transaction de travail du courriel.
///
/// # Errors
/// Connexion indisponible ou erreur de PostgreSQL.
pub async fn ouvrir_transaction_courriel(pool: &PgPool) -> Result<TransactionCourriel, ErreurBase> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "SELECT set_config('sigma.cabinet', '', true) AS cabinet, \
                set_config('sigma.dossier', '', true) AS dossier, \
                set_config('sigma.utilisateur', '', true) AS utilisateur, \
                set_config('sigma.travail', 'courriel', true) AS travail",
    )
    .fetch_one(&mut *tx)
    .await?;
    Ok(TransactionCourriel { tx })
}

impl TransactionCourriel {
    fn connexion(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// Valide la transaction.
    ///
    /// # Errors
    /// Erreur de PostgreSQL à la validation.
    pub async fn confirmer(self) -> Result<(), ErreurBase> {
        self.tx.commit().await?;
        Ok(())
    }

    /// Incrémente le compteur de l'heure (UTC) de `instant` pour `code`.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn compter(
        &mut self,
        code: CodeCompteur,
        instant: OffsetDateTime,
    ) -> Result<(), ErreurBase> {
        sqlx::query!(
            "INSERT INTO courriel_compteur (heure, code, nombre) \
             VALUES (date_trunc('hour', $1::timestamptz, 'UTC'), $2, 1) \
             ON CONFLICT (heure, code) DO UPDATE SET nombre = courriel_compteur.nombre + 1",
            instant,
            code.nom(),
        )
        .execute(self.connexion())
        .await?;
        Ok(())
    }

    /// Consigne un message dans la file. Un dépassement d'un plafond de la base (`SB011`, `SB012`)
    /// n'est **pas** une erreur : le message n'est pas consigné et le compteur correspondant
    /// progresse (le webhook répond 202 quand même, ADR 0044 point 5). Un rejeu (même jeton, même
    /// corps) n'ajoute rien. Toute autre erreur (dont `42501`) est rendue.
    ///
    /// # Errors
    /// Erreur de PostgreSQL autre que les deux plafonds.
    pub async fn consigner(
        &mut self,
        message: &NouvelleAttente<'_>,
    ) -> Result<Consignation, ErreurBase> {
        let id = Uuid::new_v4();
        let taille = i32::try_from(message.corps.len())
            .map_err(|_| ErreurBase::Donnee("taille du corps"))?;
        // Point de sauvegarde : un plafond refusé par la base ne doit pas abandonner la
        // transaction, qui doit encore incrémenter le compteur.
        let mut essai = sqlx::Connection::begin(self.connexion()).await?;
        let resultat = sqlx::query!(
            "INSERT INTO courriel_attente (id, recu_le, expire_le, jeton_hache, spf, dkim, dmarc, \
                                           empreinte, taille, corps, prochaine_tentative) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $2) \
             ON CONFLICT (jeton_hache, empreinte) DO NOTHING",
            id,
            message.recu_le,
            message.expire_le,
            message.jeton_hache,
            message.spf.nom(),
            message.dkim.nom(),
            message.dmarc.nom(),
            message.empreinte,
            taille,
            message.corps,
        )
        .execute(&mut *essai)
        .await;
        let (consignation, code) = match resultat {
            Ok(r) if r.rows_affected() == 1 => (Consignation::Consignee(id), None),
            Ok(_) => (Consignation::Rejeu, Some(CodeCompteur::Rejeu)),
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("SB011") => {
                (Consignation::FilePleine, Some(CodeCompteur::AttentePleine))
            }
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("SB012") => (
                Consignation::JetonPlein,
                Some(CodeCompteur::AttenteJetonPlein),
            ),
            Err(e) => {
                essai.rollback().await?;
                return Err(e.into());
            }
        };
        if matches!(consignation, Consignation::Consignee(_)) {
            essai.commit().await?;
        } else {
            essai.rollback().await?;
        }
        if let Some(code) = code {
            self.compter(code, message.recu_le).await?;
        }
        Ok(consignation)
    }

    /// Prend au plus `limite` messages **non expirés** et échus (en attente à l'échéance, ou en
    /// cours dont le bail est passé), les marque en cours jusqu'à `maintenant + bail` avec un
    /// jeton de prise neuf et comptent la tentative. `SKIP LOCKED` : deux travailleurs ne prennent
    /// jamais le même message.
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<Prise>, ErreurBase> {
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM courriel_attente \
                 WHERE expire_le > $1 \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= $1) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE courriel_attente a SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                                           tentatives = a.tentatives + 1 \
             FROM choisies WHERE a.id = choisies.id \
             RETURNING a.id, a.jeton_hache, a.spf, a.dkim, a.dmarc, a.empreinte, a.corps, \
                       a.recu_le, a.expire_le, a.tentatives",
            maintenant,
            maintenant + bail,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        lignes
            .into_iter()
            .map(|l| {
                Ok(Prise {
                    id: l.id,
                    prise,
                    jeton_hache: l.jeton_hache,
                    spf: verdict(&l.spf)?,
                    dkim: verdict(&l.dkim)?,
                    dmarc: verdict(&l.dmarc)?,
                    empreinte: l.empreinte,
                    corps: l.corps,
                    recu_le: l.recu_le,
                    expire_le: l.expire_le,
                    tentatives: l.tentatives,
                })
            })
            .collect()
    }

    /// Prend au plus `limite` messages **expirés** non réservés pour la purge (même bail, même
    /// jeton de prise) : aucun corps n'est lu.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn prendre_expirees(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<Expiree>, ErreurBase> {
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM courriel_attente \
                 WHERE expire_le <= $1 \
                   AND (etat = 'en_attente' OR reserve_jusqua <= $1) \
                 ORDER BY expire_le, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE courriel_attente a SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                 tentatives = a.tentatives + 1 \
             FROM choisies WHERE a.id = choisies.id \
             RETURNING a.id, a.jeton_hache, a.empreinte, a.spf, a.dkim, a.dmarc, a.recu_le, \
                       a.tentatives",
            maintenant,
            maintenant + bail,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        lignes
            .into_iter()
            .map(|l| {
                Ok(Expiree {
                    id: l.id,
                    prise,
                    jeton_hache: l.jeton_hache,
                    empreinte: l.empreinte,
                    spf: verdict(&l.spf)?,
                    dkim: verdict(&l.dkim)?,
                    dmarc: verdict(&l.dmarc)?,
                    recu_le: l.recu_le,
                    tentatives: l.tentatives,
                })
            })
            .collect()
    }

    /// Rend un message à la file, à rejouer à `prochaine`, avec `tentatives` tentatives comptées
    /// (la valeur que l'appelant choisit : l'actuelle pour un échec compté, une de moins pour un
    /// passage qui n'a rien tenté). Sans effet si la prise n'est plus la sienne (bail repris par un
    /// autre travailleur) ; rend alors faux.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn reporter(
        &mut self,
        id: Uuid,
        prise: Uuid,
        prochaine: OffsetDateTime,
        tentatives: i32,
    ) -> Result<bool, ErreurBase> {
        let n = sqlx::query!(
            "UPDATE courriel_attente \
             SET etat = 'en_attente', reserve_jusqua = NULL, prise = NULL, \
                 prochaine_tentative = $3, tentatives = $4 \
             WHERE id = $1 AND prise = $2",
            id,
            prise,
            prochaine,
            tentatives.max(0),
        )
        .execute(self.connexion())
        .await?
        .rows_affected();
        Ok(n == 1)
    }

    /// Supprime le message traité (ou abandonné, ou purgé). Faux si la prise n'est plus la
    /// sienne.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn supprimer(&mut self, id: Uuid, prise: Uuid) -> Result<bool, ErreurBase> {
        let n = sqlx::query!(
            "DELETE FROM courriel_attente WHERE id = $1 AND prise = $2",
            id,
            prise,
        )
        .execute(self.connexion())
        .await?
        .rows_affected();
        Ok(n == 1)
    }
}

// --- Recherche de l'adresse par l'empreinte ----------------------------------------------------

/// Adresse de dépôt trouvée par l'empreinte de son jeton.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdresseTrouvee {
    /// Cabinet de l'adresse.
    pub cabinet: Uuid,
    /// Dossier de l'adresse.
    pub dossier: Uuid,
    /// Identifiant de l'adresse.
    pub id: Uuid,
    /// L'adresse est vivante (ni révoquée ni régénérée).
    pub vivante: bool,
}

fn hexa(octets: &[u8]) -> String {
    use std::fmt::Write as _;
    octets.iter().fold(String::new(), |mut s, o| {
        let _ = write!(s, "{o:02x}");
        s
    })
}

/// Cherche l'adresse de l'empreinte `jeton_hache` (32 octets), **sans cabinet ni dossier connus** :
/// l'empreinte est présentée à la politique « porteur » de `0683` (`sigma.jeton_adresse`), qui ne
/// laisse voir que la ligne de cette empreinte, que le rôle ne peut pas lire. Aucun filtre ni tri
/// sur l'empreinte (refusés en `42501`). `None` : aucune adresse (inconnue).
///
/// # Errors
/// Empreinte de longueur incorrecte, ligne incohérente (plus d'une), ou erreur de PostgreSQL.
pub async fn rechercher_adresse(
    pool: &PgPool,
    jeton_hache: &[u8],
) -> Result<Option<AdresseTrouvee>, ErreurBase> {
    if jeton_hache.len() != 32 {
        return Err(ErreurBase::Donnee("empreinte de jeton"));
    }
    let mut tx = pool.begin().await?;
    let present = hexa(jeton_hache);
    sqlx::query!(
        "SELECT set_config('sigma.cabinet', '', true) AS cabinet, \
                set_config('sigma.dossier', '', true) AS dossier, \
                set_config('sigma.jeton_adresse', $1, true) AS jeton",
        present,
    )
    .fetch_one(&mut *tx)
    .await?;
    let lignes =
        sqlx::query!("SELECT cabinet_id, dossier_id, id, revoquee_le FROM adresse_depot LIMIT 2",)
            .fetch_all(&mut *tx)
            .await?;
    tx.commit().await?;
    let mut lignes = lignes.into_iter();
    let Some(l) = lignes.next() else {
        return Ok(None);
    };
    if lignes.next().is_some() {
        return Err(ErreurBase::Donnee("adresse de dépôt ambiguë"));
    }
    Ok(Some(AdresseTrouvee {
        cabinet: l.cabinet_id,
        dossier: l.dossier_id,
        id: l.id,
        vivante: l.revoquee_le.is_none(),
    }))
}

// --- Contexte du dossier de l'adresse (tenant) ---------------------------------------------------

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let contexte = tx.contexte();
    let dossier = contexte
        .id_dossier()
        .ok_or(ErreurBase::Donnee("contexte de dossier requis"))?;
    Ok((contexte.id_cabinet().uuid(), dossier.uuid()))
}

/// Ce que le dépôt par courriel lit du dossier : son pays (paquet du pays) et son fuseau (date du
/// jour du dossier, ADR 0027).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DossierCourriel {
    /// Cabinet du dossier, relu en base sous RLS (décision Cedar).
    pub cabinet: Uuid,
    /// Identifiant du dossier, relu en base sous RLS.
    pub id: Uuid,
    /// Pays (ISO 3166-1 alpha-2).
    pub pays: String,
    /// Fuseau (nom IANA du pack).
    pub fuseau: String,
}

/// Le dossier du contexte (colonnes que le rôle a le droit de lire : `0684`, `0685`).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_dossier(
    tx: &mut TransactionTenant,
) -> Result<Option<DossierCourriel>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let l = sqlx::query!(
        "SELECT cabinet_id, id, pays, fuseau FROM dossier WHERE cabinet_id = $1 AND id = $2",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(l.map(|l| DossierCourriel {
        cabinet: l.cabinet_id,
        id: l.id,
        pays: l.pays,
        fuseau: l.fuseau,
    }))
}

/// Versions propres de paramètres fiscaux du dossier du contexte, rebâties et **contrôlées** (ADR
/// 0030 : l'empreinte du contenu doit être celle de la colonne), par numéro croissant. Lit les
/// **seules colonnes accordées** au rôle (`0684`, `0685`) : ni `id`, ni `motif`, ni auteur.
///
/// # Errors
/// [`ErreurBase::VersionParametresIllisible`] si une ligne est altérée ; hors du contexte d'un
/// dossier, ou erreur de PostgreSQL.
pub async fn lire_propres_courriel(
    tx: &mut TransactionTenant,
    registre: &fiscal::Registre,
) -> Result<Vec<fiscal::ParametresFiscaux>, ErreurBase> {
    let (cabinet, dossier) = {
        let c = tx.contexte();
        (
            c.id_cabinet().uuid(),
            c.id_dossier().ok_or(ErreurBase::ContexteDeDossier)?.uuid(),
        )
    };
    let lignes = sqlx::query!(
        "SELECT numero, pays, version, date_effet, date_fin, contenu, empreinte \
         FROM parametres_fiscaux_dossier WHERE cabinet_id = $1 AND dossier_id = $2 ORDER BY numero",
        cabinet,
        dossier,
    )
    .fetch_all(tx.connexion())
    .await?;
    lignes
        .iter()
        .map(|l| {
            crate::parametres_fiscaux::version_depuis_colonnes(
                registre,
                &crate::parametres_fiscaux::ColonnesVersion {
                    numero: l.numero,
                    pays: &l.pays,
                    version: &l.version,
                    date_effet: l.date_effet,
                    date_fin: l.date_fin,
                    contenu: &l.contenu,
                    empreinte: &l.empreinte,
                },
            )
        })
        .collect()
}

/// Tente de prendre le verrou **non bloquant** de réception du dossier (tenu jusqu'à la fin de la
/// transaction) : une réception à la fois par dossier, pour que rejeu, plafonds et doublons se
/// lisent sur un état stable. Faux si une autre réception est en cours : l'appelant reporte le
/// message (aucune connexion ne dort sur un verrou). Espace de clés propre au courriel,
/// borné au dossier (F3.5). Le verrou de ligne du dossier (`FOR NO KEY UPDATE`) n'est pas
/// utilisable : le rôle n'a aucun `UPDATE` sur `dossier`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn essayer_verrou_reception(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let pris = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock(hashtextextended('courriel:' || $1::text || ':' || $2::text, 0)) AS "pris!""#,
        cabinet.to_string(),
        dossier.to_string(),
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(pris)
}

/// Le message d'empreinte `empreinte` est-il déjà consigné pour cette adresse (rejeu) ? Les
/// messages abandonnés n'y comptent pas : leur relivraison est un nouvel essai.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn deja_recu(
    tx: &mut TransactionTenant,
    adresse: Uuid,
    empreinte: &[u8],
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let existe = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM courriel_recu
                          WHERE cabinet_id = $1 AND dossier_id = $2 AND adresse_id = $3
                            AND empreinte = $4 AND issue <> 'abandonne') AS "existe!""#,
        cabinet,
        dossier,
        adresse,
        empreinte,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(existe)
}

/// L'abandon de ce message est-il déjà consigné (reprise après un arrêt entre la consignation et
/// la suppression de la ligne) ?
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn abandon_deja_consigne(
    tx: &mut TransactionTenant,
    adresse: Uuid,
    empreinte: &[u8],
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let existe = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM courriel_recu
                          WHERE cabinet_id = $1 AND dossier_id = $2 AND adresse_id = $3
                            AND empreinte = $4 AND issue = 'abandonne') AS "existe!""#,
        cabinet,
        dossier,
        adresse,
        empreinte,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(existe)
}

/// Plafond mesuré : par quoi on compte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerimetrePlafond<'a> {
    /// Messages lus de l'adresse.
    Adresse(Uuid),
    /// Messages lus du dossier (toutes adresses).
    Dossier,
    /// Messages lus de l'expéditeur indiqué (dans le dossier). Donnée personnelle : jamais
    /// journalisée.
    Expediteur(&'a str),
}

/// Nombre de courriels **lus** (hors adresse fermée et abandonné, qui n'ont rien consommé) reçus
/// depuis `depuis`, dans le périmètre donné, pour les plafonds de dépôt (F3.4).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn compter_recus(
    tx: &mut TransactionTenant,
    perimetre: PerimetrePlafond<'_>,
    depuis: OffsetDateTime,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let (adresse, expediteur) = match perimetre {
        PerimetrePlafond::Adresse(a) => (Some(a), None),
        PerimetrePlafond::Dossier => (None, None),
        PerimetrePlafond::Expediteur(e) => (None, Some(e)),
    };
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM courriel_recu
           WHERE cabinet_id = $1 AND dossier_id = $2 AND recu_le >= $3
             AND issue NOT IN ('adresse_revoquee', 'abandonne')
             AND ($4::uuid IS NULL OR adresse_id = $4)
             AND ($5::text IS NULL OR expediteur = $5)"#,
        cabinet,
        dossier,
        depuis,
        adresse,
        expediteur,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(n)
}

/// Nombre de lignes d'une même issue de trace (`adresse_revoquee`, `quota`) consignées pour cette
/// adresse depuis `depuis` : le plafond des traces (la table ne doit pas grossir au gré de celui
/// qui connaît une adresse fermée ou qui inonde une adresse).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn compter_traces(
    tx: &mut TransactionTenant,
    adresse: Uuid,
    issue: IssueCourriel,
    depuis: OffsetDateTime,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM courriel_recu
           WHERE cabinet_id = $1 AND dossier_id = $2 AND adresse_id = $3
             AND issue = $4 AND recu_le >= $5"#,
        cabinet,
        dossier,
        adresse,
        issue.nom(),
        depuis,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(n)
}

/// Un courriel reçu à consigner (`courriel_recu`, `0681`). Les contraintes de la base (une issue
/// et ses champs, l'état de l'adresse par déclencheur) sont la dernière garde.
#[derive(Clone, Copy)]
pub struct NouveauCourrielRecu<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Adresse qui a reçu le message.
    pub adresse: Uuid,
    /// Instant de réception (celui de la file).
    pub recu_le: OffsetDateTime,
    /// Issue.
    pub issue: IssueCourriel,
    /// Motif, pour un message abandonné.
    pub motif_abandon: Option<MotifAbandon>,
    /// Code du refus de l'analyseur (liste fermée de la base).
    pub refus: Option<&'static str>,
    /// SHA-256 du message : absente pour une adresse fermée.
    pub empreinte: Option<&'a [u8]>,
    /// `Message-ID` haché (indicatif).
    pub identifiant_hache: Option<&'a [u8]>,
    /// Adresse `From` normalisée (indicative ; donnée personnelle).
    pub expediteur: Option<&'a str>,
    /// Verdict SPF du relais.
    pub spf: VerdictRelais,
    /// Verdict DKIM du relais.
    pub dkim: VerdictRelais,
    /// Verdict DMARC du relais.
    pub dmarc: VerdictRelais,
    /// Déposé marqué (échec d'authentification, réglage « marquer »).
    pub marque: bool,
    /// Pièces déposées.
    pub deposees: i32,
    /// Parties non déposées (écartées ou doublons).
    pub ecartees: i32,
}

impl std::fmt::Debug for NouveauCourrielRecu<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NouveauCourrielRecu")
            .field("issue", &self.issue)
            .finish_non_exhaustive()
    }
}

/// Inscrit un courriel reçu dans le dossier du contexte.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL (contrainte, déclencheur).
pub async fn inserer_courriel_recu(
    tx: &mut TransactionTenant,
    c: &NouveauCourrielRecu<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO courriel_recu (cabinet_id, dossier_id, id, adresse_id, recu_le, issue, \
                                    motif_abandon, refus, empreinte, identifiant_hache, \
                                    expediteur, spf, dkim, dmarc, marque, pieces_deposees, \
                                    pieces_ecartees) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
        cabinet,
        dossier,
        c.id,
        c.adresse,
        c.recu_le,
        c.issue.nom(),
        c.motif_abandon.map(MotifAbandon::nom),
        c.refus,
        c.empreinte,
        c.identifiant_hache,
        c.expediteur,
        c.spf.nom(),
        c.dkim.nom(),
        c.dmarc.nom(),
        c.marque,
        c.deposees,
        c.ecartees,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Verdict d'une partie du message (`courriel_recu_piece.verdict`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictPiece {
    /// Pièce déposée.
    Deposee,
    /// Doublon d'une pièce du dossier déjà reçue par courriel.
    Doublon,
    /// Partie écartée.
    Ecartee,
}

impl VerdictPiece {
    const fn nom(self) -> &'static str {
        match self {
            Self::Deposee => "deposee",
            Self::Doublon => "doublon",
            Self::Ecartee => "ecartee",
        }
    }
}

/// Ligne du registre d'un courriel : une partie du message.
#[derive(Clone, Copy)]
pub struct LigneRegistre<'a> {
    /// Courriel reçu.
    pub courriel: Uuid,
    /// Rang de la partie (celui de l'analyseur).
    pub rang: i32,
    /// Verdict.
    pub verdict: VerdictPiece,
    /// Motif de l'écart (liste fermée de la base), pour une partie écartée.
    pub motif: Option<&'static str>,
    /// Nom assaini (libellé non fiable, jamais un chemin).
    pub nom: Option<&'a str>,
    /// Empreinte de la pièce.
    pub empreinte: Option<&'a [u8]>,
    /// Type réel (MIME canonique).
    pub type_contenu: Option<&'static str>,
    /// Taille.
    pub taille: Option<i64>,
    /// Image « en ligne ».
    pub en_ligne: bool,
    /// Pièce déposée.
    pub piece: Option<Uuid>,
    /// Pièce déjà reçue dont celle-ci est le doublon.
    pub doublon_de: Option<Uuid>,
}

impl std::fmt::Debug for LigneRegistre<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LigneRegistre")
            .field("rang", &self.rang)
            .field("verdict", &self.verdict)
            .finish_non_exhaustive()
    }
}

/// Inscrit une ligne du registre. Une pièce déposée porte la source `courriel` et le déposant
/// **de la transaction** (l'utilisateur technique), jamais un identifiant passé par l'appelant.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn inserer_registre(
    tx: &mut TransactionTenant,
    l: &LigneRegistre<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let deposant = tx.contexte().id_utilisateur().uuid();
    let (source, deposee_par) = if l.piece.is_some() {
        (Some("courriel"), Some(deposant))
    } else {
        (None, None)
    };
    sqlx::query!(
        "INSERT INTO courriel_recu_piece (cabinet_id, dossier_id, courriel_id, rang, verdict, \
                                          motif, nom, empreinte, type_contenu, taille, en_ligne, \
                                          piece_id, source, deposee_par, doublon_de) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        cabinet,
        dossier,
        l.courriel,
        l.rang,
        l.verdict.nom(),
        l.motif,
        l.nom,
        l.empreinte,
        l.type_contenu,
        l.taille,
        l.en_ligne,
        l.piece,
        source,
        deposee_par,
        l.doublon_de,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Nombre maximal de pièces de même empreinte rendues par [`pieces_recues_par_courriel`].
pub const PLAFOND_DOUBLONS: i64 = 20;

/// Pièces **déjà reçues par courriel** et **acceptées** dans le dossier du contexte, de même
/// empreinte (au plus [`PLAFOND_DOUBLONS`]) : sert à **signaler** un doublon à l'audit (comme le
/// portail, avec un autre nom : `meme_empreinte_que`) et à ne pas redéposer les **images en ligne** répétées (logos,
/// signatures) ; un fichier joint, lui, est toujours déposé (ADR 0015 point 3). Le registre
/// seulement, jamais une pièce du cabinet ni du portail, jamais un autre dossier (F3.5, choix
/// Sigma : le rôle n'a aucune lecture de `piece`). Ordre **déterministe mais sans ordre
/// chronologique** (plus petit `courriel_id`, un UUID aléatoire, puis rang) : pour un renvoi vers
/// « une » pièce d'origine, cela suffit.
///
/// **Acceptée** = déposée (verdict `deposee`) et dont la dernière ligne de traitement n'est ni
/// `refusee` (type, antivirus) ni `quarantaine`. Les parties écartées ou signalées doublon n'y
/// comptent jamais (le registre ne leur donne pas de pièce).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn pieces_recues_par_courriel(
    tx: &mut TransactionTenant,
    empreinte: &[u8],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ids = sqlx::query_scalar!(
        "SELECT r.piece_id AS \"piece_id!\" FROM courriel_recu_piece r \
         WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.empreinte = $3 \
           AND r.verdict = 'deposee' \
           AND COALESCE((SELECT t.etat FROM traitement_piece t \
                          WHERE t.cabinet_id = r.cabinet_id AND t.dossier_id = r.dossier_id \
                            AND t.piece_id = r.piece_id \
                          ORDER BY t.rang DESC LIMIT 1), 'recue') NOT IN ('refusee', 'quarantaine') \
         ORDER BY r.courriel_id, r.rang LIMIT $4",
        cabinet,
        dossier,
        empreinte,
        PLAFOND_DOUBLONS,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(ids)
}
