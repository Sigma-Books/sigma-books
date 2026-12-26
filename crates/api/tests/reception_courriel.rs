//! Réception du dépôt par courriel : purge de la file, abandons, plafonds de la file, acteur
//! d'audit (L4 PR 14b-2b-1 ; ADR 0044 amendements du 2026-12-23 au 2026-12-25), sous les rôles
//! réels (`sigma_courriel` par `SET ROLE`, `sigma_application` pour la seule résolution de
//! l'utilisateur technique).
//!
//! Les tests partagent la file (table globale) : ils se **sérialisent** par un verrou de binaire
//! et vident la file avant de commencer, pour qu'aucun ne purge le message d'un autre.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod commun;

use std::sync::Arc;

use api::base::audit::PorteeAudit;
use api::base::reception_courriel::{
    CodeCompteur, Consignation, NouvelleAttente, VerdictRelais, ouvrir_transaction_courriel,
    verifier_role_courriel,
};
use api::base::{ContexteTenant, ErreurBase, ouvrir_transaction};
use api::reception_courriel::config::ReglagesReception;
use api::reception_courriel::{Echec, Purgeur, depuis_base};
use api::serveur::audit::{ActeurCourriel, Trace, inscrire_traces_courriel};
use authz::{ActionCourriel, Autorisation, IdCabinet, IdDepotCourriel, IdDossier};
use commun::serveur::{HorlogeTest, capture_globale, verifier_liste_blanche};
use commun::{CabinetTest, ROLE_COURRIEL, ROLE_IA, code_sql, creer_cabinet, env, pool_sous_role};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

static VERROU: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const PIECE_TAILLE: usize = 20 * 1024 * 1024;

fn jeton_neuf() -> Vec<u8> {
    let mut e = Uuid::new_v4().as_bytes().to_vec();
    e.extend_from_slice(Uuid::new_v4().as_bytes());
    e
}

struct Adresse {
    id: Uuid,
    jeton: Vec<u8>,
}

/// Adresse de dépôt (super-utilisateur : mise en place seulement).
async fn adresse(admin: &PgPool, c: &CabinetTest, dossier: Uuid, vivante: bool) -> Adresse {
    let id = Uuid::new_v4();
    let jeton = jeton_neuf();
    sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par, \
         revoquee_le, revoquee_par, motif_revocation) \
         VALUES ($1, $2, $3, $4, now(), $5, CASE WHEN $6 THEN NULL ELSE now() END, \
                 CASE WHEN $6 THEN NULL ELSE $5 END, CASE WHEN $6 THEN NULL ELSE 'revoquee' END)",
    )
    .bind(c.cabinet.uuid())
    .bind(dossier)
    .bind(id)
    .bind(&jeton)
    .bind(c.administrateur.uuid())
    .bind(vivante)
    .execute(admin)
    .await
    .unwrap();
    Adresse { id, jeton }
}

struct Banc {
    admin: PgPool,
    application: PgPool,
    pool: PgPool,
    horloge: HorlogeTest,
    reglages: ReglagesReception,
    _verrou: tokio::sync::MutexGuard<'static, ()>,
}

fn reglages_de_test() -> ReglagesReception {
    let mut r = ReglagesReception::pour(PIECE_TAILLE);
    r.lot = 100;
    r
}

async fn banc_avec(reglages: ReglagesReception) -> Banc {
    let verrou = VERROU.lock().await;
    let e = env().await;
    let banc = Banc {
        admin: e.admin,
        application: e.application,
        pool: pool_sous_role(ROLE_COURRIEL).await,
        horloge: HorlogeTest::default(),
        reglages,
        _verrou: verrou,
    };
    sqlx::query("DELETE FROM courriel_attente")
        .execute(&banc.admin)
        .await
        .unwrap();
    banc
}

async fn banc() -> Banc {
    banc_avec(reglages_de_test()).await
}

fn micro(i: OffsetDateTime) -> OffsetDateTime {
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000).unwrap()
}

impl Banc {
    fn maintenant(&self) -> OffsetDateTime {
        use api::serveur::session::Horloge;
        micro(self.horloge.maintenant())
    }

    async fn purgeur_sur(&self, pool: PgPool) -> Purgeur {
        Purgeur::nouveau(
            pool,
            &self.application,
            Arc::new(self.horloge.clone()),
            self.reglages,
        )
        .await
        .unwrap()
    }

    async fn purgeur(&self) -> Purgeur {
        self.purgeur_sur(self.pool.clone()).await
    }

    /// Consigne un message `corps` reçu à `recu_le`, qui vit `vie`.
    async fn consigner(
        &self,
        a: &Adresse,
        corps: &[u8],
        recu_le: OffsetDateTime,
        vie: time::Duration,
    ) -> Consignation {
        let mut tx = ouvrir_transaction_courriel(&self.pool).await.unwrap();
        let r = tx
            .consigner(&NouvelleAttente {
                recu_le,
                expire_le: recu_le + vie,
                jeton_hache: &a.jeton,
                spf: VerdictRelais::Pass,
                dkim: VerdictRelais::Aucun,
                dmarc: VerdictRelais::Pass,
                empreinte: &Sha256::digest(corps),
                corps,
            })
            .await
            .unwrap();
        tx.confirmer().await.unwrap();
        r
    }

    /// Message expiré depuis une heure.
    async fn consigner_expire(&self, a: &Adresse, corps: &[u8]) {
        let recu = self.maintenant() - time::Duration::hours(3);
        let r = self
            .consigner(a, corps, recu, time::Duration::hours(1))
            .await;
        assert!(matches!(r, Consignation::Consignee(_)));
    }

    /// Laisse la file vide : `depot_courriel_base` y compte ses lignes une à une (2 000 d'un coup).
    async fn vider(&self) {
        sqlx::query("DELETE FROM courriel_attente")
            .execute(&self.admin)
            .await
            .unwrap();
    }

    async fn file(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM courriel_attente")
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }

    async fn compteur(&self, code: CodeCompteur) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(nombre), 0)::bigint FROM courriel_compteur WHERE code = $1",
        )
        .bind(code.nom())
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }

    async fn technique(&self) -> Uuid {
        sqlx::query_scalar("SELECT id FROM utilisateur WHERE technique = 'depot_courriel'")
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }

    async fn recus(&self, dossier: Uuid) -> Vec<(String, Option<String>, Option<String>)> {
        sqlx::query_as(
            "SELECT issue, motif_abandon, expediteur FROM courriel_recu WHERE dossier_id = $1 \
             ORDER BY recu_le, id",
        )
        .bind(dossier)
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }

    async fn audit(&self, dossier: Uuid) -> String {
        sqlx::query_scalar::<_, String>(
            "SELECT COALESCE(string_agg(contenu, E'\\n' ORDER BY rang), '') FROM audit_dossier \
             WHERE dossier_id = $1",
        )
        .bind(dossier)
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }
}

/// Fait échouer toute écriture de `courriel_recu` du dossier (contrainte inventée, code propre au
/// test), le temps d'un test : l'abandon ne peut pas être consigné.
async fn casser_consignation(admin: &PgPool, dossier: Uuid) -> String {
    let nom = format!("test_courriel_{}", dossier.simple());
    sqlx::query(AssertSqlSafe(format!(
        "CREATE FUNCTION {nom}() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'echec du test' USING ERRCODE = '23514'; END $$"
    )))
    .execute(admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "CREATE TRIGGER {nom} BEFORE INSERT ON courriel_recu FOR EACH ROW \
         WHEN (NEW.dossier_id = '{dossier}') EXECUTE FUNCTION {nom}()"
    )))
    .execute(admin)
    .await
    .unwrap();
    nom
}

async fn reparer_consignation(admin: &PgPool, nom: &str) {
    sqlx::query(AssertSqlSafe(format!(
        "DROP TRIGGER {nom} ON courriel_recu"
    )))
    .execute(admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!("DROP FUNCTION {nom}()")))
        .execute(admin)
        .await
        .unwrap();
}

// --- Purge ----------------------------------------------------------------------------------

#[tokio::test]
async fn la_purge_supprime_les_messages_expires_et_garde_les_autres() {
    let b = banc().await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel purge").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let inconnue = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    b.consigner_expire(
        &a,
        b"Subject: objet secret\r\nFrom: secret.expediteur@exemple.org\r\n\r\nx",
    )
    .await;
    b.consigner_expire(&inconnue, b"message pour une adresse inventee")
        .await;
    let vivant = b"message encore vivant";
    let r = b
        .consigner(&a, vivant, b.maintenant(), time::Duration::hours(24))
        .await;
    assert!(matches!(r, Consignation::Consignee(_)));
    assert_eq!(b.file().await, 3);
    let abandons = b.compteur(CodeCompteur::Abandon).await;
    let inconnues = b.compteur(CodeCompteur::AdresseInconnue).await;

    let bilan = purgeur.passer().await.unwrap();
    assert_eq!((bilan.purges, bilan.forcees), (2, 0));
    assert_eq!(b.file().await, 1);
    let reste: Vec<u8> = sqlx::query_scalar("SELECT empreinte FROM courriel_attente")
        .fetch_one(&b.admin)
        .await
        .unwrap();
    assert_eq!(reste, Sha256::digest(vivant).to_vec());
    // Adresse connue : une ligne `abandonne` / `expire`, sans expéditeur ; inconnue : compteur.
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("abandonne".to_owned(), Some("expire".to_owned()), None)]
    );
    let sans_donnee: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM courriel_recu WHERE dossier_id = $1 AND (identifiant_hache IS NOT NULL \
         OR expediteur IS NOT NULL OR marque OR pieces_deposees <> 0 OR pieces_ecartees <> 0)",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(sans_donnee, 0);
    // Compteurs distincts : jeton sans adresse = `adresse_inconnue` ; `abandon` est réservé aux
    // suppressions forcées.
    assert_eq!(
        b.compteur(CodeCompteur::AdresseInconnue).await,
        inconnues + 1
    );
    assert_eq!(b.compteur(CodeCompteur::Abandon).await, abandons);
    let audit = b.audit(c.dossier.uuid()).await;
    assert!(audit.contains("consigner_abandon_courriel"), "{audit}");
    for personnelle in ["secret.expediteur", "objet secret", "exemple.org"] {
        assert!(!audit.contains(personnelle), "donnée personnelle à l'audit");
    }
    // Un second passage ne trouve plus rien (idempotent).
    assert_eq!(purgeur.passer().await.unwrap().purges, 0);
    b.vider().await;
}

#[tokio::test]
async fn la_purge_n_emporte_pas_un_message_dont_le_bail_court_et_reprend_un_bail_passe() {
    let b = banc().await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel en cours").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.consigner_expire(&a, b"message en cours").await;
    // Pris par un autre passage (bail d'une heure) : la purge n'y touche pas.
    sqlx::query(
        "UPDATE courriel_attente SET etat = 'en_cours', prise = gen_random_uuid(), \
         reserve_jusqua = now() + interval '1 hour'",
    )
    .execute(&b.admin)
    .await
    .unwrap();
    assert_eq!(purgeur.passer().await.unwrap().purges, 0);
    assert_eq!(b.file().await, 1);
    // Le bail passé (arrêt du processus qui l'avait pris) : la purge le reprend.
    sqlx::query("UPDATE courriel_attente SET reserve_jusqua = now() - interval '1 minute'")
        .execute(&b.admin)
        .await
        .unwrap();
    assert_eq!(purgeur.passer().await.unwrap().purges, 1);
    assert_eq!(b.file().await, 0);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 1);
}

#[tokio::test]
async fn deux_purges_concurrentes_n_abandonnent_chaque_message_qu_une_fois() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel concurrence").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    for i in 0..12 {
        b.consigner_expire(&a, format!("message {i}").as_bytes())
            .await;
    }
    let (p1, p2) = (b.purgeur().await, b.purgeur().await);
    let (r1, r2) = tokio::join!(p1.passer(), p2.passer());
    assert_eq!(r1.unwrap().purges + r2.unwrap().purges, 12);
    assert_eq!(b.file().await, 0);
    let lignes = b.recus(c.dossier.uuid()).await;
    assert_eq!(lignes.len(), 12);
    assert!(
        lignes
            .iter()
            .all(|(i, m, _)| i == "abandonne" && m.as_deref() == Some("expire"))
    );
}

#[tokio::test]
async fn un_abandon_impossible_n_garde_pas_le_corps_au_dela_des_tentatives() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages).await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel borne dure").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let autre = adresse(&b.admin, &c, c.autre_dossier.uuid(), true).await;
    let trigger = casser_consignation(&b.admin, c.dossier.uuid()).await;
    b.consigner_expire(&a, b"message empoisonne").await;
    b.consigner_expire(&autre, b"message sain").await;
    let abandons = b.compteur(CodeCompteur::Abandon).await;

    // Passage 1 : le message sain est purgé, l'autre reste (corps compris), l'erreur est rendue.
    let e = purgeur.passer().await.unwrap_err();
    assert_eq!(e, Echec::Fatale("contrainte"));
    assert_eq!(b.file().await, 1);
    assert_eq!(b.recus(c.autre_dossier.uuid()).await.len(), 1);
    // Tant que le bail court, rien n'est repris.
    assert_eq!(purgeur.passer().await.unwrap().purges, 0);
    // Passage 2, bail passé : deuxième essai = le dernier ; ligne et corps disparaissent, seul le
    // compteur anonyme reste, et l'erreur n'est pas absorbée pour autant.
    b.horloge
        .avancer(b.reglages.bail + time::Duration::seconds(1));
    let e = purgeur.passer().await.unwrap_err();
    assert_eq!(e, Echec::Fatale("contrainte"));
    assert_eq!(b.file().await, 0);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.compteur(CodeCompteur::Abandon).await, abandons + 1);
    reparer_consignation(&b.admin, &trigger).await;
}

/// Un déclencheur qui refuse toute écriture des compteurs (`23514`, contrainte).
async fn casser_compteurs(admin: &PgPool) -> String {
    let nom = "test_courriel_compteurs".to_owned();
    sqlx::query(AssertSqlSafe(format!(
        "CREATE FUNCTION {nom}() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'echec du test' USING ERRCODE = '23514'; END $$"
    )))
    .execute(admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "CREATE TRIGGER {nom} BEFORE INSERT OR UPDATE ON courriel_compteur FOR EACH ROW \
         EXECUTE FUNCTION {nom}()"
    )))
    .execute(admin)
    .await
    .unwrap();
    nom
}

async fn reparer_compteurs(admin: &PgPool, nom: &str) {
    sqlx::query(AssertSqlSafe(format!(
        "DROP TRIGGER {nom} ON courriel_compteur"
    )))
    .execute(admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!("DROP FUNCTION {nom}()")))
        .execute(admin)
        .await
        .unwrap();
}

#[tokio::test]
async fn un_compteur_impossible_ne_garde_jamais_le_corps_et_n_arrete_pas_le_lot() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages).await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel compteur").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let autre = adresse(&b.admin, &c, c.autre_dossier.uuid(), true).await;
    let inconnue = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    // (1) Abandon impossible à consigner **et** compteur impossible à écrire (suppression forcée).
    let abandon = casser_consignation(&b.admin, c.dossier.uuid()).await;
    let compteurs = casser_compteurs(&b.admin).await;
    b.consigner_expire(&a, b"message empoisonne").await;
    // (2) Jeton sans adresse : le compteur `adresse_inconnue` est impossible à écrire.
    b.consigner_expire(&inconnue, b"message pour une adresse inventee")
        .await;
    // (3) Un message sain du lot : purgé quoi qu'il arrive aux autres.
    b.consigner_expire(&autre, b"message sain").await;
    let avant = b.compteur(CodeCompteur::Abandon).await;

    let e = purgeur.passer().await.unwrap_err();
    assert_eq!(e, Echec::Fatale("contrainte"));
    assert_eq!(
        b.file().await,
        2,
        "les deux messages en échec restent un bail"
    );
    assert_eq!(b.recus(c.autre_dossier.uuid()).await.len(), 1);
    b.horloge
        .avancer(b.reglages.bail + time::Duration::seconds(1));
    // Dernière prise : les corps disparaissent, même si ni l'abandon ni le compteur ne passent ;
    // l'erreur reste rendue (jamais absorbée).
    let e = purgeur.passer().await.unwrap_err();
    assert_eq!(e, Echec::Fatale("contrainte"));
    assert_eq!(b.file().await, 0);
    assert_eq!(b.compteur(CodeCompteur::Abandon).await, avant);
    reparer_compteurs(&b.admin, &compteurs).await;
    reparer_consignation(&b.admin, &abandon).await;
}

#[tokio::test]
async fn un_message_identique_deja_abandonne_est_compte_comme_un_rejeu() {
    let b = banc().await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel abandon double").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let corps = b"message identique";
    b.consigner_expire(&a, corps).await;
    assert_eq!(purgeur.passer().await.unwrap().purges, 1);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 1);
    // Le même message (même jeton, même corps) arrive de nouveau puis expire : pas de seconde
    // ligne (index d'unicité), mais jamais une perte silencieuse : compteur `rejeu`.
    let rejeux = b.compteur(CodeCompteur::Rejeu).await;
    b.consigner_expire(&a, corps).await;
    assert_eq!(purgeur.passer().await.unwrap().purges, 1);
    assert_eq!(b.file().await, 0);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 1);
    assert_eq!(b.compteur(CodeCompteur::Rejeu).await, rejeux + 1);
}

#[tokio::test]
async fn un_refus_de_droit_de_la_base_n_est_jamais_absorbe_par_la_purge() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel droit").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.consigner_expire(&a, b"message").await;
    // Un rôle qui n'a aucun droit sur la file : le `42501` est rendu, la ligne reste.
    let sans_droit = b.purgeur_sur(pool_sous_role(ROLE_IA).await).await;
    assert_eq!(
        sans_droit.passer().await.unwrap_err(),
        Echec::Fatale("droit_refuse")
    );
    assert_eq!(b.file().await, 1);
    // Le classement : `42501` et audit ne s'absorbent pas, une panne de connexion est passagère.
    let e = sqlx::query("SELECT count(*) FROM piece")
        .execute(&b.pool)
        .await
        .expect_err("42501");
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(e)),
        Echec::Fatale("droit_refuse")
    );
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(sqlx::Error::PoolTimedOut)),
        Echec::Transitoire("base")
    );
    assert_eq!(depuis_base(&ErreurBase::Audit("x")), Echec::Fatale("audit"));
    b.vider().await;
}

#[tokio::test]
async fn les_journaux_de_la_purge_ne_portent_que_des_codes() {
    let capture = capture_globale();
    let mut r = reglages_de_test();
    r.periode_purge = std::time::Duration::from_secs(1);
    let b = banc_avec(r).await;
    let purgeur = b.purgeur().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel journaux").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let trigger = casser_consignation(&b.admin, c.dossier.uuid()).await;
    let secret = "corps-tres-confidentiel-9876";
    b.consigner_expire(
        &a,
        format!("From: jean@exemple.org\r\n\r\n{secret}").as_bytes(),
    )
    .await;
    // La boucle journalise l'erreur du passage (code seul) puis s'arrête.
    purgeur
        .boucler(tokio::time::sleep(std::time::Duration::from_millis(300)))
        .await;
    reparer_consignation(&b.admin, &trigger).await;
    let evenements: Vec<_> = capture
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|e| {
            e.champs
                .iter()
                .any(|(c, v)| c == "erreur" && v == "contrainte")
        })
        .cloned()
        .collect();
    assert!(!evenements.is_empty(), "l'erreur doit être journalisée");
    verifier_liste_blanche(
        &evenements,
        &[
            secret.to_owned(),
            "jean@exemple.org".to_owned(),
            a.id.to_string(),
            c.cabinet.to_string(),
            c.dossier.to_string(),
            hex(&a.jeton),
        ],
    );
    b.vider().await;
}

fn hex(o: &[u8]) -> String {
    use std::fmt::Write as _;
    o.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

// --- File : plafonds ------------------------------------------------------------------------

#[tokio::test]
async fn la_file_refuse_au_dela_de_ses_plafonds_et_compte() {
    let b = banc().await;
    let jeton = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    let envoyer = |corps: String| {
        let (b, jeton) = (&b, &jeton);
        async move {
            b.consigner(
                jeton,
                corps.as_bytes(),
                b.maintenant(),
                time::Duration::HOUR,
            )
            .await
        }
    };
    // Un même jeton : 20 lignes, la 21e est refusée (SB012) et comptée.
    let avant = b.compteur(CodeCompteur::AttenteJetonPlein).await;
    for i in 0..20 {
        let r = envoyer(format!("corps {i}")).await;
        assert!(matches!(r, Consignation::Consignee(_)), "{i}");
    }
    assert_eq!(
        envoyer("corps 21".to_owned()).await,
        Consignation::JetonPlein
    );
    assert_eq!(b.compteur(CodeCompteur::AttenteJetonPlein).await, avant + 1);
    // Plein, le plafond du jeton se déclenche avant l'unicité (le déclencheur précède l'insertion).
    assert_eq!(
        envoyer("corps 0".to_owned()).await,
        Consignation::JetonPlein
    );
    // Rejeu : même jeton, même corps = un seul message.
    let neuf = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    for attendu in [true, false] {
        let r = b
            .consigner(&neuf, b"meme corps", b.maintenant(), time::Duration::HOUR)
            .await;
        assert_eq!(matches!(r, Consignation::Consignee(_)), attendu);
        if !attendu {
            assert_eq!(r, Consignation::Rejeu);
        }
    }
    // Cent un jetons inventés atteignent le plafond global de 2 000 lignes (à documenter) :
    // transaction jamais validée, aucune ligne ne survit à ce test.
    sqlx::query("DELETE FROM courriel_attente")
        .execute(&b.admin)
        .await
        .unwrap();
    let mut tx = ouvrir_transaction_courriel(&b.pool).await.unwrap();
    let recu_le = b.maintenant();
    let mut dernier = None;
    'tout: for _ in 0..101 {
        let jeton = jeton_neuf();
        for i in 0..20 {
            let corps = format!("c{i}");
            let r = tx
                .consigner(&NouvelleAttente {
                    recu_le,
                    expire_le: recu_le + time::Duration::HOUR,
                    jeton_hache: &jeton,
                    spf: VerdictRelais::Aucun,
                    dkim: VerdictRelais::Aucun,
                    dmarc: VerdictRelais::Aucun,
                    empreinte: &Sha256::digest(corps.as_bytes()),
                    corps: corps.as_bytes(),
                })
                .await
                .unwrap();
            if r == Consignation::FilePleine {
                dernier = Some(r);
                break 'tout;
            }
        }
    }
    assert_eq!(dernier, Some(Consignation::FilePleine));
    drop(tx);
    assert_eq!(b.file().await, 0);
}

// --- Rôle, acteur d'audit ---------------------------------------------------------------------

#[tokio::test]
async fn le_role_du_courriel_passe_le_controle_et_les_debug_ne_montrent_rien() {
    let b = banc().await;
    verifier_role_courriel(&b.pool).await.unwrap();
    let corps = b"corps secret du message".to_vec();
    let jeton = jeton_neuf();
    let attente = NouvelleAttente {
        recu_le: b.maintenant(),
        expire_le: b.maintenant() + time::Duration::HOUR,
        jeton_hache: &jeton,
        spf: VerdictRelais::Pass,
        dkim: VerdictRelais::Pass,
        dmarc: VerdictRelais::Pass,
        empreinte: &Sha256::digest(&corps),
        corps: &corps,
    };
    let texte = format!("{attente:?} {:?} {:?}", b.purgeur().await, b.reglages);
    assert!(!texte.contains("secret"), "{texte}");
    assert!(!texte.contains(&format!("{jeton:?}")), "{texte}");
}

fn verdict(depot: Uuid, c: &CabinetTest, dossier_cible: Uuid, vivante: bool) -> authz::Verdict {
    let cabinet = IdCabinet::new(c.cabinet.uuid()).unwrap();
    Autorisation::charger().unwrap().verdict_depot_courriel(
        IdDepotCourriel::new(depot).unwrap(),
        ActionCourriel::DeposerPieceParCourriel,
        IdDossier::new(c.dossier.uuid()).unwrap(),
        cabinet,
        IdDossier::new(dossier_cible).unwrap(),
        cabinet,
        vivante,
    )
}

#[tokio::test]
async fn l_audit_du_courriel_a_pour_acteur_l_utilisateur_technique_et_refuse_sans_decision() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel audit").await;
    let technique = b.technique().await;
    let depot = api::base::IdUtilisateur::depuis_uuid(technique);
    let id_courriel = Uuid::new_v4();
    let instant = OffsetDateTime::now_utc();
    let contexte = || ContexteTenant::dossier(c.cabinet, c.dossier, depot);
    let trace = |id| {
        let mut t = Trace::new(PorteeAudit::Dossier(c.dossier), "courriel", id);
        t.donnees.push(("issue", "depose".to_owned()));
        t
    };

    // Décision Cedar autorisée : l'acteur est l'utilisateur technique (même identifiant que
    // `utilisateur.technique = 'depot_courriel'`), rôle `depot_courriel`, jamais un autre.
    let v = verdict(technique, &c, c.dossier.uuid(), true);
    let mut tx = ouvrir_transaction(&b.pool, contexte()).await.unwrap();
    inscrire_traces_courriel(
        &mut tx,
        depot,
        ActeurCourriel::Decide {
            action: ActionCourriel::DeposerPieceParCourriel,
            verdict: &v,
        },
        instant,
        vec![trace(id_courriel)],
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    let audit = b.audit(c.dossier.uuid()).await;
    // Le champ acteur de l'audit est l'UUID de l'utilisateur technique, et lui seul.
    assert_eq!(
        champs(&audit, "acteur"),
        vec![technique.to_string()],
        "{audit}"
    );
    assert_eq!(champs(&audit, "role"), vec!["depot_courriel"], "{audit}");
    assert_eq!(
        champs(&audit, "session"),
        vec![Uuid::nil().to_string()],
        "{audit}"
    );
    for autre in [c.administrateur.uuid(), c.collaborateur.uuid()] {
        assert!(
            !audit.contains(&autre.to_string()),
            "autre acteur à l'audit"
        );
    }

    // Décision refusée (adresse d'un autre dossier) : rien n'est écrit.
    let refus = verdict(technique, &c, c.autre_dossier.uuid(), true);
    let mut tx = ouvrir_transaction(&b.pool, contexte()).await.unwrap();
    let e = inscrire_traces_courriel(
        &mut tx,
        depot,
        ActeurCourriel::Decide {
            action: ActionCourriel::DeposerPieceParCourriel,
            verdict: &refus,
        },
        instant,
        vec![trace(Uuid::new_v4())],
    )
    .await;
    assert!(matches!(e, Err(ErreurBase::Audit(_))));
    tx.annuler().await.unwrap();
    assert_eq!(b.audit(c.dossier.uuid()).await, audit);

    // Sans décision de Cedar (purge, adresse fermée) : l'acteur est le système.
    let mut tx = ouvrir_transaction(&b.pool, contexte()).await.unwrap();
    inscrire_traces_courriel(
        &mut tx,
        depot,
        ActeurCourriel::Systeme {
            action: "consigner_abandon_courriel",
        },
        instant,
        vec![trace(Uuid::new_v4())],
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    let audit = b.audit(c.dossier.uuid()).await;
    assert!(audit.contains("consigner_abandon_courriel"), "{audit}");
    // La ligne sans décision n'a pas pour acteur l'utilisateur technique : deux lignes, deux acteurs.
    let acteurs = champs(&audit, "acteur");
    assert_eq!(acteurs.len(), 2, "{audit}");
    assert_eq!(acteurs[0], technique.to_string());
    assert_ne!(acteurs[1], technique.to_string());
}

/// Valeurs (dans l'ordre) du champ `nom=` des lignes d'audit.
fn champs(audit: &str, nom: &str) -> Vec<String> {
    let debut = format!("{nom}=");
    audit
        .lines()
        .filter_map(|l| l.strip_prefix(&debut))
        .map(str::to_owned)
        .collect()
}
