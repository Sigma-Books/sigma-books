//! Portail client (L4 PR 13a ; ADR 0042 ; spec §19 et §20 ; menaces F1.27 à F1.29, R28) : invitation
//! et affectation du client, session courte, dépôt idempotent, suivi, isolation. Sessions
//! **réelles** (cookie, jeton anti-CSRF), horloge réglable, politiques Cedar réelles ; le pool du
//! portail est celui du rôle `sigma_portail` (`SET ROLE` depuis le super-utilisateur de test : seuls
//! ses droits et la RLS s'appliquent).
//!
//! Les cas d'isolation par route (membres du cabinet : 404 uniforme) sont dans
//! `isolation/portail.rs`.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod commun;

use std::sync::Arc;

use api::base::liens::{self, NatureLien};
use api::base::portail::{ouvrir_pool_portail, verifier_role_portail};
use api::base::session::NatureSession;
use api::base::{ContexteTenant, IdDossier, IdUtilisateur, ReglagesPool, ouvrir_transaction};
use api::serveur::routes::{Portee, ROUTES};
use api::serveur::session::SessionOuverte;
use api::serveur::{Decideur, Horloge, Reglages, routeur};
use authz::Autorisation;
use axum::Router;
use axum::http::StatusCode;
use commun::serveur::{
    HorlogeTest, ORIGINE, Reponse, ToujoursAutorise, appeler, appeler_route_session,
    appeler_session_corps, application_sessions_avec, brancher_pieces_memoire, cookie_de, ouvrir,
    reglages_de_test,
};
use commun::{
    CabinetTest, ROLE_PORTAIL, code_sql, creer_cabinet, creer_utilisateur, env, pool_sous_role,
};
use serde_json::{Value, json};
use time::Duration;
use uuid::Uuid;

const PDF: &str = "%PDF-1.7\n1 0 obj << >> endobj\n%%EOF\n";
const ACCES_REFUSE: &str = "42501";

struct Banc {
    env: commun::Env,
    horloge: HorlogeTest,
    routeur: Router,
    a: CabinetTest,
    b: CabinetTest,
}

/// Cookie et jeton anti-CSRF d'une session.
type Session = (String, String);

fn reglages() -> Reglages {
    let mut r = reglages_de_test();
    r.debit_adresse.capacite = 20_000;
    r.debit_utilisateur.capacite = 20_000;
    r
}

async fn banc_avec(decideur: Arc<dyn Decideur>, reglages: Reglages, portail: bool) -> Banc {
    banc_complet(decideur, reglages, portail, true).await
}

/// `analyse` : l'analyse des pièces (bac à sable) est activée ; sinon, aucun dépôt n'est admis.
async fn banc_complet(
    decideur: Arc<dyn Decideur>,
    reglages: Reglages,
    portail: bool,
    analyse: bool,
) -> Banc {
    let env = env().await;
    let a = creer_cabinet(&env.admin, "Cabinet A").await;
    let b = creer_cabinet(&env.admin, "Cabinet B").await;
    let horloge = HorlogeTest::default();
    let etat = application_sessions_avec(&env, &horloge, decideur, reglages);
    brancher_pieces_memoire(&etat);
    if analyse {
        etat.pieces().unwrap().activer_analyse();
    }
    if portail {
        assert!(
            etat.brancher_portail(pool_sous_role(ROLE_PORTAIL).await)
                .is_ok()
        );
    }
    let routeur = routeur(&etat);
    Banc {
        env,
        horloge,
        routeur,
        a,
        b,
    }
}

async fn banc() -> Banc {
    banc_avec(Arc::new(Autorisation::charger().unwrap()), reglages(), true).await
}

impl Banc {
    /// Client du cabinet, compte de portail, affecté aux dossiers donnés.
    async fn client(&self, c: &CabinetTest, dossiers: &[IdDossier]) -> IdUtilisateur {
        let client = IdUtilisateur::nouveau();
        let mut tx = self.env.admin.begin().await.unwrap();
        creer_utilisateur(&mut tx, client, "Dirigeant client").await;
        sqlx::query("UPDATE utilisateur SET portail = true WHERE id = $1")
            .bind(client.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        commun::ajouter_membre(&mut tx, c.cabinet, client, "client").await;
        for d in dossiers {
            sqlx::query(
                "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, \
                                           cree_par) VALUES ($1, $2, $3, $4, now(), $5)",
            )
            .bind(c.cabinet.uuid())
            .bind(d.uuid())
            .bind(Uuid::new_v4())
            .bind(client.uuid())
            .bind(c.administrateur.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        client
    }

    async fn ouvrir(&self, u: IdUtilisateur) -> SessionOuverte {
        ouvrir(&self.env, &self.horloge, u, NatureSession::Complete).await
    }

    async fn session(&self, u: IdUtilisateur) -> Session {
        let o = self.ouvrir(u).await;
        (cookie_de(&o), o.jeton.csrf())
    }

    async fn appel(&self, methode: &str, chemin: &str, s: &Session, corps: &str) -> Reponse {
        appeler_session_corps(
            &self.routeur,
            methode,
            chemin,
            Some(&s.0),
            Some(&s.1),
            corps,
        )
        .await
    }

    async fn deposer(
        &self,
        s: &Session,
        c: &CabinetTest,
        dossier: IdDossier,
        parametres: &str,
        contenu: &str,
    ) -> Reponse {
        let chemin = format!(
            "/api/cabinets/{}/dossiers/{dossier}/portail/pieces?{parametres}",
            c.cabinet
        );
        self.appel("POST", &chemin, s, contenu).await
    }

    /// Comme [`Self::deposer`], mais patient : un dépôt du même dossier dont la transaction vient
    /// d'être annulée (refus 409) peut tenir son verrou consultatif un court instant après sa
    /// réponse ; le dépôt suivant reçoit alors 429 avec `Retry-After: 1`, que le client rejoue
    /// (conception du portail : « l'appareil attend »). Seul ce 429-là est rejoué : un plafond de
    /// débit (délai conseillé d'une heure) reste un refus.
    async fn deposer_patient(
        &self,
        s: &Session,
        c: &CabinetTest,
        dossier: IdDossier,
        parametres: &str,
        contenu: &str,
    ) -> Reponse {
        let mut reponse = self.deposer(s, c, dossier, parametres, contenu).await;
        for _ in 0..50 {
            let verrou = reponse.statut == StatusCode::TOO_MANY_REQUESTS
                && reponse
                    .entetes
                    .get("retry-after")
                    .is_some_and(|v| v.as_bytes() == b"1");
            if !verrou {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            reponse = self.deposer(s, c, dossier, parametres, contenu).await;
        }
        reponse
    }

    async fn lister(&self, s: &Session, c: &CabinetTest, dossier: IdDossier) -> Reponse {
        let chemin = format!(
            "/api/cabinets/{}/dossiers/{dossier}/portail/pieces",
            c.cabinet
        );
        self.appel("GET", &chemin, s, "").await
    }

    /// Alertes « droits modifiés » portant sur ce client : `(auteur, dossier cible)`.
    async fn alertes_droits(
        &self,
        c: &CabinetTest,
        client: Uuid,
    ) -> Vec<(Option<Uuid>, Option<Uuid>)> {
        sqlx::query_as(
            "SELECT acteur_cible, dossier_cible FROM tache WHERE cabinet_cible = $1 \
               AND nature = 'notification' AND sujet = 'droits_modifies' AND objet = $2 ORDER BY cree_le, id",
        )
        .bind(c.cabinet.uuid())
        .bind(client)
        .fetch_all(&self.env.admin)
        .await
        .unwrap()
    }

    async fn compter(&self, sql: &'static str, c: &CabinetTest) -> i64 {
        sqlx::query_scalar::<_, i64>(sql)
            .bind(c.cabinet.uuid())
            .fetch_one(&self.env.admin)
            .await
            .unwrap()
    }
}

fn cle() -> String {
    format!("cle={}", Uuid::new_v4())
}

fn id_de(r: &Reponse) -> String {
    r.json()["id"].as_str().unwrap().to_owned()
}

// --- Rôle de base ------------------------------------------------------------------------------

#[tokio::test]
async fn le_role_du_portail_est_controle_au_demarrage() {
    let e = env().await;
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    verifier_role_portail(&pool).await.unwrap();
    // Le rôle applicatif et le super-utilisateur ne sont pas le rôle du portail.
    assert!(verifier_role_portail(&e.application).await.is_err());
    assert!(verifier_role_portail(&e.admin).await.is_err());
    // Sans mot de passe, le rôle du portail ne se connecte pas : l'ouverture refuse proprement.
    assert!(
        ouvrir_pool_portail(
            "postgres://sigma_portail@127.0.0.1:1/inexistante",
            ReglagesPool::default()
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn le_role_du_portail_n_a_que_ses_droits() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    let refus = |r: Result<sqlx::postgres::PgQueryResult, sqlx::Error>, quoi: &str| {
        let e = r.expect_err(quoi);
        assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{quoi} : {e}");
    };
    // Aucune lecture du comptable, des pièces, des sessions, des utilisateurs, de la file.
    for table in [
        "piece",
        "ecriture_validee",
        "brouillon",
        "tiers",
        "compte",
        "utilisateur",
        "session",
        "acces_dossier",
        "tache",
        "audit_dossier",
        "invitation",
        "lien_acces",
    ] {
        refus(
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT 1 FROM {table} LIMIT 1"
            )))
            .execute(&pool)
            .await,
            table,
        );
    }
    // Aucune modification ni suppression de ce qu'il peut lire ou écrire.
    refus(
        sqlx::query("UPDATE depot_portail SET taille = 1")
            .execute(&pool)
            .await,
        "update depot_portail",
    );
    refus(
        sqlx::query("DELETE FROM depot_portail")
            .execute(&pool)
            .await,
        "delete depot_portail",
    );
    refus(
        sqlx::query("UPDATE acces_client SET retire_le = now()")
            .execute(&pool)
            .await,
        "update acces_client",
    );
    refus(
        sqlx::query("INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
                     VALUES ($1, $2, $3, $4, now(), $4)")
            .bind(b.a.cabinet.uuid())
            .bind(b.a.dossier.uuid())
            .bind(Uuid::new_v4())
            .bind(client.uuid())
            .execute(&pool)
            .await,
        "insert acces_client",
    );
    refus(
        sqlx::query("UPDATE piece SET taille = 1")
            .execute(&pool)
            .await,
        "update piece",
    );
    refus(
        sqlx::query(
            "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, cree_le) \
                     VALUES ($1, $2, $3, 'acceptee', now())",
        )
        .bind(b.a.cabinet.uuid())
        .bind(b.a.dossier.uuid())
        .bind(Uuid::new_v4())
        .execute(&pool)
        .await,
        "insert suivi",
    );
}

// --- Dépôt idempotent --------------------------------------------------------------------------

#[tokio::test]
async fn un_depot_rejoue_rend_la_meme_piece_et_ecrit_une_fois() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let k = cle();
    let r = b
        .deposer_patient(&s, &b.a, b.a.dossier, &format!("{k}&nom=releve.pdf"), PDF)
        .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let piece = id_de(&r);
    assert_eq!(r.json()["statut"], "en_cours");
    assert!(r.json().get("traitement").is_none());
    // Rejeu (coupure réseau, reprise de la file hors ligne, **autre session**) : même pièce, 200.
    let autre_session = b.session(client).await;
    let rejeu = b
        .deposer_patient(
            &autre_session,
            &b.a,
            b.a.dossier,
            &format!("{k}&nom=releve.pdf"),
            PDF,
        )
        .await;
    assert_eq!(rejeu.statut, StatusCode::OK, "{}", rejeu.texte());
    assert_eq!(id_de(&rejeu), piece);
    // Une seule pièce, un seul dépôt, une seule tâche d'analyse ; source `portail`, déposée par le
    // client ; première ligne de traitement `recue`.
    assert_eq!(
        b.compter(
            "SELECT count(*) FROM piece WHERE cabinet_id = $1 AND source = 'portail'",
            &b.a
        )
        .await,
        1
    );
    assert_eq!(
        b.compter(
            "SELECT count(*) FROM depot_portail WHERE cabinet_id = $1",
            &b.a
        )
        .await,
        1
    );
    assert_eq!(
        b.compter(
            "SELECT count(*) FROM tache WHERE cabinet_cible = $1 AND nature = 'analyse'",
            &b.a
        )
        .await,
        1
    );
    assert_eq!(
        b.compter(
            "SELECT count(*) FROM traitement_piece WHERE cabinet_id = $1 AND etat = 'recue' \
             AND rang = 1",
            &b.a
        )
        .await,
        1
    );
    let deposant: Uuid = sqlx::query_scalar("SELECT deposee_par FROM piece WHERE id = $1")
        .bind(Uuid::parse_str(&piece).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(deposant, client.uuid());
    // Un autre contenu sous la même clé : refusé, rien n'est écrit.
    let autre = b
        .deposer_patient(&s, &b.a, b.a.dossier, &k, "%PDF-1.7\n% autre contenu\n")
        .await;
    assert_eq!(autre.statut, StatusCode::CONFLICT);
    assert_eq!(autre.json()["erreur"], "cle_depot_autre_contenu");
    // Clé expirée : refusée, même pour le même contenu ; une nouvelle clé est requise.
    sqlx::query(
        "UPDATE depot_portail SET deposee_le = now() - interval '10 days', \
         expire_le = now() - interval '1 day' WHERE piece_id = $1",
    )
    .bind(Uuid::parse_str(&piece).unwrap())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let expiree = b.deposer_patient(&s, &b.a, b.a.dossier, &k, PDF).await;
    assert_eq!(expiree.statut, StatusCode::CONFLICT);
    assert_eq!(expiree.json()["erreur"], "cle_depot_expiree");
    // Même contenu, autre clé : doublon signalé, confirmable.
    let doublon = b.deposer_patient(&s, &b.a, b.a.dossier, &cle(), PDF).await;
    assert_eq!(doublon.statut, StatusCode::CONFLICT);
    assert_eq!(doublon.json()["erreur"], "doublon_portail");
    let confirme = b
        .deposer_patient(
            &s,
            &b.a,
            b.a.dossier,
            &format!("{}&doublon=confirme", cle()),
            PDF,
        )
        .await;
    assert_eq!(confirme.statut, StatusCode::CREATED, "{}", confirme.texte());
    // Audit : exactement une entrée par dépôt effectif (2) ou rejoué (1) ; les refus (409) n'en
    // écrivent aucune ; ni nom de fichier ni courriel.
    let audit: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 ORDER BY rang")
            .bind(b.a.cabinet.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let rejeux = audit.iter().filter(|a| a.contains("rejeu")).count();
    assert_eq!((audit.len(), rejeux), (3, 1), "{audit:?}");
    let texte = audit.join("\n");
    assert!(
        !texte.contains("releve.pdf") && !texte.contains("exemple.invalid"),
        "{texte}"
    );
}

#[tokio::test]
async fn la_cle_est_obligatoire_et_les_entrees_hostiles_sont_refusees() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    for parametres in [
        "",
        "cle=pas-un-uuid",
        "cle=00000000-0000-0000-0000-000000000000",
        &format!("{}&inconnu=1", cle()),
        &format!("{}&doublon=oui", cle()),
        &format!("{}&nom=a%E2%80%AEb.pdf", cle()),
        &format!("{}&empreinte={}", cle(), "0".repeat(64)),
    ] {
        let r = b.deposer(&s, &b.a, b.a.dossier, parametres, PDF).await;
        assert_eq!(
            r.statut,
            StatusCode::BAD_REQUEST,
            "{parametres} : {}",
            r.texte()
        );
    }
    // Corps vide, type non admis (texte, CSV : autre cas d'usage), exécutable.
    for contenu in ["", "a;b\n1;2\n", "MZ\u{90}\u{0}", "<html></html>"] {
        let r = b.deposer(&s, &b.a, b.a.dossier, &cle(), contenu).await;
        assert!(
            matches!(
                r.statut,
                StatusCode::BAD_REQUEST | StatusCode::UNSUPPORTED_MEDIA_TYPE
            ),
            "{contenu:?} : {} {}",
            r.statut,
            r.texte()
        );
    }
    assert_eq!(
        b.compter("SELECT count(*) FROM piece WHERE cabinet_id = $1", &b.a)
            .await,
        0
    );
}

#[tokio::test]
async fn la_taille_et_le_debit_des_depots_sont_bornes() {
    let mut r = reglages();
    r.portail.taille_max = 64;
    r.portail.depots_heure_max = 2;
    r.portail.depots_dossier_jour_max = 3;
    let b = banc_avec(Arc::new(Autorisation::charger().unwrap()), r, true).await;
    let c1 = b.client(&b.a, &[b.a.dossier]).await;
    let c2 = b.client(&b.a, &[b.a.dossier]).await;
    let (s1, s2) = (b.session(c1).await, b.session(c2).await);
    let gros = format!("%PDF-1.7\n{}\n", "x".repeat(200));
    let r = b.deposer(&s1, &b.a, b.a.dossier, &cle(), &gros).await;
    assert_eq!(r.statut, StatusCode::PAYLOAD_TOO_LARGE, "{}", r.texte());
    // Deux dépôts par client et par heure : le troisième est refusé (429, délai conseillé).
    for i in 0..2 {
        let r = b
            .deposer(
                &s1,
                &b.a,
                b.a.dossier,
                &cle(),
                &format!("%PDF-1.7\n% {i}\n"),
            )
            .await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    }
    let r = b
        .deposer(&s1, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% trois\n")
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{}", r.texte());
    assert!(r.entetes.get("retry-after").is_some());
    // Un autre client du même dossier dépose encore, jusqu'au plafond du dossier (3 par jour).
    let r = b
        .deposer_patient(&s2, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% c2\n")
        .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = b
        .deposer(&s2, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% c2 bis\n")
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{}", r.texte());
}

// --- Suivi -------------------------------------------------------------------------------------

#[tokio::test]
async fn le_client_suit_ses_pieces_en_cours_acceptee_ou_refusee() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let admin = b.session(b.a.administrateur).await;
    let mut pieces = Vec::new();
    let mut cles = Vec::new();
    for i in 0..3 {
        let r = b
            .deposer(
                &s,
                &b.a,
                b.a.dossier,
                &cle(),
                &format!("%PDF-1.7\n% facture {i}\n"),
            )
            .await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
        pieces.push(id_de(&r));
        cles.push(r.json()["cle"].as_str().unwrap().to_owned());
    }
    let liste = b.lister(&s, &b.a, b.a.dossier).await;
    assert_eq!(liste.statut, StatusCode::OK, "{}", liste.texte());
    let vue = liste.json();
    let lignes = vue["pieces"].as_array().unwrap();
    assert_eq!(lignes.len(), 3);
    assert!(lignes.iter().all(|p| p["statut"] == "en_cours"));
    // Plus récente d'abord.
    assert_eq!(lignes[0]["id"], pieces[2]);

    // Refus par le cabinet : le motif interne ne sort jamais, le motif du client oui.
    let chemin = |p: &str| {
        format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{p}/ecart",
            b.a.cabinet, b.a.dossier
        )
    };
    // Sans motif pour le client : refusé (400) ; motif hors liste : refusé.
    for corps in [
        json!({"motif": "Secret interne : fraude suspectée"}),
        json!({"motif": "x", "motif_client": {"code": "inconnu"}}),
        json!({"motif": "x", "motif_client": {"code": "autre", "texte": "a\u{202e}b"}}),
    ] {
        let r = b
            .appel("POST", &chemin(&pieces[0]), &admin, &corps.to_string())
            .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps}");
    }
    let r = b
        .appel(
            "POST",
            &chemin(&pieces[0]),
            &admin,
            &json!({
                "motif": "Secret interne : fraude suspectée",
                "motif_client": {"code": "illisible", "texte": "Photo floue, merci de la reprendre."}
            })
            .to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());

    // Acceptation : la pièce est liée à une écriture validée (le client ne voit jamais l'écriture).
    let f = commun::referentiel::doter(&b.env.admin, b.a.cabinet, b.a.dossier, b.a.administrateur)
        .await;
    let _ = f;
    let ecriture = commun::brouillard::doter_validee(
        &b.env.admin,
        b.a.cabinet,
        b.a.dossier,
        b.a.administrateur,
    )
    .await;
    sqlx::query(
        "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
                                             position, role) \
         VALUES ($1, $2, $3, $4, 2, 'complementaire')",
    )
    .bind(b.a.cabinet.uuid())
    .bind(b.a.dossier.uuid())
    .bind(ecriture)
    .bind(Uuid::parse_str(&pieces[1]).unwrap())
    .execute(&b.env.admin)
    .await
    .unwrap();

    let liste = b.lister(&s, &b.a, b.a.dossier).await;
    let texte = liste.texte();
    let vue = liste.json();
    let par_id = |id: &str| -> Value {
        vue["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(par_id(&pieces[0])["statut"], "refusee");
    assert_eq!(par_id(&pieces[0])["motif"]["code"], "illisible");
    assert_eq!(
        par_id(&pieces[0])["motif"]["texte"],
        "Photo floue, merci de la reprendre."
    );
    assert_eq!(par_id(&pieces[1])["statut"], "acceptee");
    assert_eq!(par_id(&pieces[2])["statut"], "en_cours");
    // Le rejeu d'un dépôt rend l'état réel de la pièce (jamais « en cours » en dur).
    for (i, attendu) in [(0, "refusee"), (1, "acceptee"), (2, "en_cours")] {
        let r = b
            .deposer(
                &s,
                &b.a,
                b.a.dossier,
                &format!("cle={}", cles[i]),
                &format!("%PDF-1.7\n% facture {i}\n"),
            )
            .await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        assert_eq!(r.json()["id"], pieces[i]);
        assert_eq!(r.json()["statut"], attendu);
    }
    // Ni le motif interne, ni l'écriture, ni le lien : seulement le suivi.
    assert!(!texte.contains("Secret interne") && !texte.contains(&ecriture.to_string()));
    for p in vue["pieces"].as_array().unwrap() {
        let mut cles: Vec<&String> = p.as_object().unwrap().keys().collect();
        cles.sort();
        assert_eq!(
            cles,
            [
                "cle",
                "deposee_le",
                "empreinte",
                "id",
                "motif",
                "nom",
                "statut",
                "taille",
                "type"
            ]
        );
    }
    // Pagination par curseur.
    let chemin_liste = format!(
        "/api/cabinets/{}/dossiers/{}/portail/pieces?limite=2",
        b.a.cabinet, b.a.dossier
    );
    let page = b.appel("GET", &chemin_liste, &s, "").await.json();
    assert_eq!(page["pieces"].as_array().unwrap().len(), 2);
    let suivant = page["suivant"].as_str().unwrap();
    let page2 = b
        .appel("GET", &format!("{chemin_liste}&apres={suivant}"), &s, "")
        .await
        .json();
    assert_eq!(page2["pieces"].as_array().unwrap().len(), 1);
    assert!(page2["suivant"].is_null());
}

// --- Isolation ---------------------------------------------------------------------------------

#[tokio::test]
async fn le_client_ne_voit_que_ses_dossiers_et_ses_pieces() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let autre_client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let s_autre = b.session(autre_client).await;
    // Un dépôt de l'autre client du même dossier, et un du client dans son dossier.
    let r = b.deposer(&s_autre, &b.a, b.a.dossier, &cle(), PDF).await;
    assert_eq!(r.statut, StatusCode::CREATED);
    let propre = b
        .deposer(&s, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% propre\n")
        .await;
    assert_eq!(propre.statut, StatusCode::CREATED);
    // Sa liste : seulement ses pièces ; son doublon se cherche parmi ses seuls dépôts.
    let liste = b.lister(&s, &b.a, b.a.dossier).await.json();
    assert_eq!(liste["pieces"].as_array().unwrap().len(), 1);
    let r = b.deposer(&s, &b.a, b.a.dossier, &cle(), PDF).await;
    assert_eq!(
        r.statut,
        StatusCode::CREATED,
        "pas de signe du dépôt d'un autre client"
    );

    // Référence : un dossier qui n'existe pas.
    let reference = b.lister(&s, &b.a, IdDossier::nouveau()).await;
    assert_eq!(reference.statut, StatusCode::NOT_FOUND);
    // Autre dossier du même cabinet (non affecté), dossier d'un autre cabinet, cabinet d'autrui
    // sous un dossier existant : même 404, octet pour octet, en lecture comme en dépôt.
    let cibles = [
        (&b.a, b.a.autre_dossier),
        (&b.b, b.b.dossier),
        (&b.b, b.a.dossier),
    ];
    for (c, d) in cibles {
        let lecture = b.lister(&s, c, d).await;
        assert_eq!(lecture.statut, StatusCode::NOT_FOUND, "{}", lecture.texte());
        assert_eq!(lecture.corps, reference.corps);
        let depot = b.deposer(&s, c, d, &cle(), PDF).await;
        assert_eq!(depot.statut, StatusCode::NOT_FOUND, "{}", depot.texte());
        assert_eq!(depot.corps, reference.corps);
    }
    assert_eq!(
        b.compter("SELECT count(*) FROM piece WHERE cabinet_id = $1", &b.b)
            .await,
        0
    );
    // Un membre du cabinet n'a pas accès aux routes du portail (404 uniforme).
    let membre = b.session(b.a.administrateur).await;
    let r = b.lister(&membre, &b.a, b.a.dossier).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(r.corps, reference.corps);
    // Sans session : 401.
    let r = appeler(
        &b.routeur,
        axum::http::Request::get(format!(
            "/api/cabinets/{}/dossiers/{}/portail/pieces",
            b.a.cabinet, b.a.dossier
        ))
        .body(axum::body::Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn une_affectation_retiree_ou_un_client_suspendu_est_refuse_aussitot() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let admin = b.session(b.a.administrateur).await;
    assert_eq!(b.lister(&s, &b.a, b.a.dossier).await.statut, StatusCode::OK);
    // Le cabinet retire l'affectation : la requête suivante, avec la même session, est refusée.
    let r = b
        .appel(
            "DELETE",
            &format!(
                "/api/cabinets/{}/clients/{client}/dossiers/{}",
                b.a.cabinet, b.a.dossier
            ),
            &admin,
            "",
        )
        .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Le retrait alerte les administrateurs : une alerte, de son auteur, sans dossier cible.
    assert_eq!(
        b.alertes_droits(&b.a, client.uuid()).await,
        vec![(Some(b.a.administrateur.uuid()), None)]
    );
    let inconnu = b.lister(&s, &b.a, IdDossier::nouveau()).await;
    let r = b.lister(&s, &b.a, b.a.dossier).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(r.corps, inconnu.corps);
    let r = b.deposer(&s, &b.a, b.a.dossier, &cle(), PDF).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Le cabinet réaffecte : l'accès revient (une affectation retirée se refait).
    let r = b
        .appel(
            "POST",
            &format!("/api/cabinets/{}/clients/{client}/dossiers", b.a.cabinet),
            &admin,
            &json!({ "dossier": b.a.dossier.to_string() }).to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let encore = b
        .appel(
            "POST",
            &format!("/api/cabinets/{}/clients/{client}/dossiers", b.a.cabinet),
            &admin,
            &json!({ "dossier": b.a.dossier.to_string() }).to_string(),
        )
        .await;
    assert_eq!(encore.statut, StatusCode::CONFLICT);
    assert_eq!(encore.json()["erreur"], "client_deja_affecte");
    // La réaffectation a alerté une fois de plus ; le refus (409) n'alerte pas.
    let alertes = b.alertes_droits(&b.a, client.uuid()).await;
    assert_eq!(
        alertes,
        vec![(Some(b.a.administrateur.uuid()), None); 2],
        "une alerte par acte"
    );
    assert_eq!(b.lister(&s, &b.a, b.a.dossier).await.statut, StatusCode::OK);
    // Les clients du dossier, vus par le cabinet.
    let r = b
        .appel(
            "GET",
            &format!("/api/cabinets/{}/clients", b.a.cabinet),
            &admin,
            "",
        )
        .await;
    assert_eq!(r.statut, StatusCode::OK);
    assert_eq!(r.json().as_array().unwrap().len(), 1);
    assert_eq!(r.json()[0]["dossier"], b.a.dossier.to_string());
    // Suspension du client : ses sessions sont révoquées (401), et son compte refusé.
    let r = b
        .appel(
            "POST",
            &format!("/api/cabinets/{}/membres/{client}/suspension", b.a.cabinet),
            &admin,
            "",
        )
        .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        b.lister(&s, &b.a, b.a.dossier).await.statut,
        StatusCode::UNAUTHORIZED
    );
    let neuve = b.session(client).await;
    assert_eq!(
        b.lister(&neuve, &b.a, b.a.dossier).await.statut,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn le_client_n_atteint_aucune_route_du_cabinet() {
    // Cedar réel puis Cedar « qui se trompe » (autorise tout) : la requête et la RLS tiennent.
    for reel in [true, false] {
        let decideur: Arc<dyn Decideur> = if reel {
            Arc::new(Autorisation::charger().unwrap())
        } else {
            Arc::new(ToujoursAutorise)
        };
        let b = banc_avec(decideur, reglages(), true).await;
        let client = b.client(&b.a, &[b.a.dossier]).await;
        let o = b.ouvrir(client).await;
        for route in ROUTES.iter().filter(|r| r.portee.du_cabinet()) {
            if route.portee == Portee::Portail {
                continue;
            }
            // Cedar qui se trompe : le pipeline refuse à un client toute route hors portail (404),
            // sans attendre la décision ; jamais de 2xx pour un client.
            let chemin = commun::chemin_concret(
                route.chemin,
                b.a.cabinet.uuid(),
                b.a.dossier.uuid(),
                |_| Uuid::new_v4(),
            );
            let r = appeler_route_session(&b.routeur, route, &chemin, &o).await;
            assert!(
                !r.statut.is_success(),
                "cedar réel = {reel} : {} {} -> {} : {}",
                route.methode.nom(),
                route.chemin,
                r.statut,
                r.texte()
            );
        }
        // Aucune écriture, aucune pièce du cabinet dans ce que lit le client.
        assert_eq!(
            b.lister(&b.session(client).await, &b.a, b.a.dossier)
                .await
                .statut,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn sans_pool_du_portail_les_routes_du_client_n_existent_pas() {
    let b = banc_avec(
        Arc::new(Autorisation::charger().unwrap()),
        reglages(),
        false,
    )
    .await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let reference = b.lister(&s, &b.a, IdDossier::nouveau()).await;
    let r = b.lister(&s, &b.a, b.a.dossier).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(r.corps, reference.corps);
}

// --- Session courte ----------------------------------------------------------------------------

#[tokio::test]
async fn la_session_d_un_client_est_plus_courte_que_celle_du_cabinet() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let o = b.ouvrir(client).await;
    let session_client: bool =
        sqlx::query_scalar("SELECT portail FROM session WHERE utilisateur_id = $1")
            .bind(client.uuid())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert!(
        session_client,
        "la base copie le drapeau du compte à l'ouverture"
    );
    let membre = b.ouvrir(b.a.collaborateur).await;
    let session_membre: bool =
        sqlx::query_scalar("SELECT portail FROM session WHERE utilisateur_id = $1")
            .bind(b.a.collaborateur.uuid())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert!(!session_membre);
    // Fin absolue : 4 heures pour le client, 12 heures pour un membre.
    let defaut = api::base::session::DureesSession::default();
    let t0 = b.horloge.maintenant();
    assert!(o.fin_absolue <= t0 + defaut.duree_max_portail + Duration::seconds(5));
    assert!(membre.fin_absolue > t0 + defaut.duree_max_portail + Duration::hours(1));
    // 16 minutes d'inactivité : la session du client est expirée, celle du membre vit encore.
    let (cc, csrf_c) = (cookie_de(&o), o.jeton.csrf());
    let (cm, csrf_m) = (cookie_de(&membre), membre.jeton.csrf());
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/portail/pieces",
        b.a.cabinet, b.a.dossier
    );
    let r = appeler_session_corps(&b.routeur, "GET", &chemin, Some(&cc), Some(&csrf_c), "").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    b.horloge.avancer(Duration::minutes(16));
    let r = appeler_session_corps(&b.routeur, "GET", &chemin, Some(&cc), Some(&csrf_c), "").await;
    assert_eq!(r.statut, StatusCode::UNAUTHORIZED);
    let r = appeler_session_corps(
        &b.routeur,
        "GET",
        &format!("/api/cabinets/{}/membres", b.a.cabinet),
        Some(&cm),
        Some(&csrf_m),
        "",
    )
    .await;
    assert_ne!(r.statut, StatusCode::UNAUTHORIZED, "{}", r.texte());
}

// --- Invitation et affectation -----------------------------------------------------------------

#[tokio::test]
async fn l_invitation_d_un_client_est_a_usage_unique_et_cree_un_compte_de_portail() {
    let b = banc().await;
    let admin = b.session(b.a.administrateur).await;
    let collab = b.session(b.a.collaborateur).await;
    let chemin = format!("/api/cabinets/{}/clients/invitations", b.a.cabinet);
    let courriel = format!("dirigeante-{}@client.example", Uuid::new_v4());
    let corps = json!({"courriel": courriel, "nom": "Awa Dirigeante"}).to_string();
    // Réservée à l'administrateur.
    assert_eq!(
        b.appel("POST", &chemin, &collab, &corps).await.statut,
        StatusCode::FORBIDDEN
    );
    let r = b.appel("POST", &chemin, &admin, &corps).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["role"], "client");
    let invitation = Uuid::parse_str(r.json()["id"].as_str().unwrap()).unwrap();
    // La route générique n'admet jamais le rôle client.
    let r = b
        .appel(
            "POST",
            &format!("/api/cabinets/{}/invitations", b.a.cabinet),
            &admin,
            &json!({"courriel": "autre@client.example", "nom": "X", "role": "client"}).to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    // Lien émis (comme le fait la file de tâches) ; usage unique.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.a.cabinet, b.a.administrateur),
    )
    .await
    .unwrap();
    let jeton = liens::emettre(
        &mut tx,
        NatureLien::Invitation,
        invitation,
        b.horloge.maintenant(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    let utiliser = |jeton: String| {
        let requete = axum::http::Request::post("/api/liens/utilisation")
            .header("origin", ORIGINE)
            .header("sec-fetch-site", "same-origin")
            .header("x-sigma-csrf", "1")
            .header("content-type", "application/json")
            .header("user-agent", "Navigateur de test")
            .body(axum::body::Body::from(
                json!({ "jeton": jeton }).to_string(),
            ))
            .unwrap();
        appeler(&b.routeur, requete)
    };
    let r = utiliser(jeton.texte()).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r2 = utiliser(jeton.texte()).await;
    assert_eq!(r2.statut, StatusCode::UNAUTHORIZED, "usage unique");
    let (client, portail): (Uuid, bool) =
        sqlx::query_as("SELECT id, portail FROM utilisateur WHERE courriel = $1")
            .bind(&courriel)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert!(portail);
    let role: String = sqlx::query_scalar(
        "SELECT role FROM appartenance WHERE cabinet_id = $1 AND utilisateur_id = $2",
    )
    .bind(b.a.cabinet.uuid())
    .bind(client)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(role, "client");
    // Un client n'est pas un membre : ni changement de rôle, ni affectation de cabinet.
    for (chemin, corps) in [
        (
            format!("/api/cabinets/{}/membres/{client}/role", b.a.cabinet),
            json!({"role": "collaborateur"}).to_string(),
        ),
        (
            format!("/api/cabinets/{}/membres/{client}/acces", b.a.cabinet),
            json!({"dossier": b.a.dossier.to_string()}).to_string(),
        ),
    ] {
        let r = b.appel("POST", &chemin, &admin, &corps).await;
        assert_eq!(
            r.statut,
            StatusCode::BAD_REQUEST,
            "{chemin} : {}",
            r.texte()
        );
    }
    // Affectation à un dossier : le client invité (compte accepté) puis un identifiant inconnu.
    let affecter = format!("/api/cabinets/{}/clients/{client}/dossiers", b.a.cabinet);
    let corps_dossier = json!({"dossier": b.a.dossier.to_string()}).to_string();
    let r = b.appel("POST", &affecter, &admin, &corps_dossier).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let inconnu = format!(
        "/api/cabinets/{}/clients/{}/dossiers",
        b.a.cabinet,
        Uuid::new_v4()
    );
    let r = b.appel("POST", &inconnu, &admin, &corps_dossier).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Un membre du cabinet n'est pas affectable comme client.
    let membre = format!(
        "/api/cabinets/{}/clients/{}/dossiers",
        b.a.cabinet, b.a.collaborateur
    );
    let r = b.appel("POST", &membre, &admin, &corps_dossier).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Un dossier inconnu du cabinet : 404.
    let r = b
        .appel(
            "POST",
            &affecter,
            &admin,
            &json!({"dossier": Uuid::new_v4().to_string()}).to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Changement de droits : l'arrivée du compte (acceptation de l'invitation, sans auteur) puis
    // **une** alerte propre à l'affectation (objet : le client, auteur : l'administrateur, sans
    // dossier cible) ; les trois refus ci-dessus n'en ont écrit aucune.
    assert_eq!(
        b.alertes_droits(&b.a, client).await,
        vec![(None, None), (Some(b.a.administrateur.uuid()), None)]
    );
    // Le cabinet est audité sans courriel ni nom.
    let audit: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_cabinet WHERE cabinet_id = $1")
            .bind(b.a.cabinet.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let texte = audit.join("\n");
    assert!(
        !texte.contains("client.example") && !texte.contains("Awa"),
        "{texte}"
    );
}

#[tokio::test]
async fn la_base_separe_les_comptes_de_portail_et_les_membres() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let erreur = |r: Result<sqlx::postgres::PgQueryResult, sqlx::Error>, quoi: &str| {
        let e = r.expect_err(quoi);
        assert!(
            matches!(code_sql(&e).as_deref(), Some("23514" | "P0001")),
            "{quoi} : {e}"
        );
    };
    // Un client n'a pas d'affectation de cabinet.
    erreur(
        sqlx::query(
            "INSERT INTO acces_dossier (cabinet_id, dossier_id, utilisateur_id, id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(b.a.cabinet.uuid())
        .bind(b.a.dossier.uuid())
        .bind(client.uuid())
        .bind(Uuid::new_v4())
        .execute(&b.env.admin)
        .await,
        "acces_dossier d'un client",
    );
    // Le rôle ne passe pas de/vers client.
    erreur(
        sqlx::query("UPDATE appartenance SET role = 'collaborateur' WHERE utilisateur_id = $1")
            .bind(client.uuid())
            .execute(&b.env.admin)
            .await,
        "client -> collaborateur",
    );
    erreur(
        sqlx::query("UPDATE appartenance SET role = 'client' WHERE utilisateur_id = $1")
            .bind(b.a.collaborateur.uuid())
            .execute(&b.env.admin)
            .await,
        "collaborateur -> client",
    );
    // Un membre du cabinet (compte hors portail) ne reçoit pas l'appartenance de client.
    let mut tx = b.env.admin.begin().await.unwrap();
    let membre = IdUtilisateur::nouveau();
    creer_utilisateur(&mut tx, membre, "Membre").await;
    let r = sqlx::query(
        "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) VALUES ($1, $2, 'client', $3)",
    )
    .bind(b.b.cabinet.uuid())
    .bind(membre.uuid())
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await;
    erreur(r, "compte hors portail -> client");
    drop(tx);
    // Un compte de portail n'est pas membre d'un cabinet (collaborateur, etc.).
    let mut tx = b.env.admin.begin().await.unwrap();
    let r = sqlx::query(
        "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) \
         VALUES ($1, $2, 'collaborateur', $3)",
    )
    .bind(b.b.cabinet.uuid())
    .bind(client.uuid())
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await;
    erreur(r, "compte de portail -> collaborateur");
    drop(tx);
    // Rôle du portail : une pièce n'est inscrite qu'avec la source `portail` et son dépôt.
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    for source in ["cabinet", "courriel"] {
        let mut tx = pool.begin().await.unwrap();
        contexte_portail(&mut tx, &b.a, client).await;
        let r = sqlx::query(
            "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, empreinte, \
                                cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le, \
                                source) \
             VALUES ($1, $2, $3, 'externe', 'application/pdf', 10, $4, $5, 'v', \
                     now() + interval '11 years', $6, now(), $7)",
        )
        .bind(b.a.cabinet.uuid())
        .bind(b.a.dossier.uuid())
        .bind(Uuid::new_v4())
        .bind(vec![7u8; 32])
        .bind(cle_objet(&b.a))
        .bind(client.uuid())
        .bind(source)
        .execute(&mut *tx)
        .await;
        erreur(r, &format!("pièce de source {source} par le portail"));
    }
    // Une pièce du portail sans ligne au registre de dépôt : refusée à la validation.
    let mut tx = pool.begin().await.unwrap();
    contexte_portail(&mut tx, &b.a, client).await;
    sqlx::query(
        "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, empreinte, \
                            cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le, \
                            source) \
         VALUES ($1, $2, $3, 'externe', 'application/pdf', 10, $4, $5, 'v', \
                 now() + interval '11 years', $6, now(), 'portail')",
    )
    .bind(b.a.cabinet.uuid())
    .bind(b.a.dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(vec![7u8; 32])
    .bind(cle_objet(&b.a))
    .bind(client.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    let e = tx.commit().await.expect_err("pièce sans dépôt au registre");
    assert!(
        matches!(code_sql(&e).as_deref(), Some("23514" | "P0001" | "23503")),
        "{e}"
    );
}

/// Contexte de tenant (cabinet, dossier, utilisateur) d'une transaction du pool du portail.
async fn contexte_portail(tx: &mut sqlx::PgConnection, c: &CabinetTest, client: IdUtilisateur) {
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true), \
                set_config('sigma.utilisateur', $3, true)",
    )
    .bind(c.cabinet.uuid().to_string())
    .bind(c.dossier.uuid().to_string())
    .bind(client.uuid().to_string())
    .execute(tx)
    .await
    .unwrap();
}

/// Clé d'objet de la forme que la base exige (`cabinet/dossier/uuid` v4).
fn cle_objet(c: &CabinetTest) -> String {
    format!("{}/{}/{}", c.cabinet, c.dossier, Uuid::new_v4())
}

// --- Garde-fous du dépôt : analyse, concurrence, quotas, listes blanches --------------------------

#[tokio::test]
async fn sans_analyse_aucun_depot_n_est_admis() {
    let b = banc_complet(
        Arc::new(Autorisation::charger().unwrap()),
        reglages(),
        true,
        false,
    )
    .await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let r = b.deposer(&s, &b.a, b.a.dossier, &cle(), PDF).await;
    assert_eq!(r.statut, StatusCode::SERVICE_UNAVAILABLE, "{}", r.texte());
    for sql in [
        "SELECT count(*) FROM piece WHERE cabinet_id = $1",
        "SELECT count(*) FROM depot_portail WHERE cabinet_id = $1",
        "SELECT count(*) FROM tache WHERE cabinet_cible = $1 AND nature = 'analyse'",
    ] {
        assert_eq!(b.compter(sql, &b.a).await, 0, "{sql}");
    }
}

#[tokio::test]
async fn un_depot_en_cours_ne_fait_pas_attendre_les_autres() {
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let k = cle();
    let r = b.deposer(&s, &b.a, b.a.dossier, &k, PDF).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    // Un autre dépôt tient le verrou du dossier : le nouveau dépôt répond 429 aussitôt (aucune
    // attente sur le verrou), le rejeu d'un dépôt existant ne le demande pas.
    let mut tenu = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('portail:' || $1::text || ':' || $2::text, 0))",
    )
    .bind(b.a.cabinet.uuid().to_string())
    .bind(b.a.dossier.uuid().to_string())
    .execute(&mut *tenu)
    .await
    .unwrap();
    let debut = std::time::Instant::now();
    let r = b
        .deposer(&s, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% autre\n")
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{}", r.texte());
    assert!(r.entetes.get("retry-after").is_some());
    assert!(
        debut.elapsed() < std::time::Duration::from_secs(3),
        "attente sur le verrou"
    );
    let r = b.deposer(&s, &b.a, b.a.dossier, &k, PDF).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    tenu.rollback().await.unwrap();
    let r = b
        .deposer(&s, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% autre\n")
        .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
}

#[tokio::test]
async fn des_depots_concurrents_ne_laissent_que_des_pieces_inscrites() {
    let b = Arc::new(banc().await);
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = Arc::new(b.session(client).await);
    let mut taches = Vec::new();
    for i in 0..8 {
        let (b, s) = (b.clone(), s.clone());
        taches.push(tokio::spawn(async move {
            b.deposer(
                &s,
                &b.a,
                b.a.dossier,
                &cle(),
                &format!("%PDF-1.7\n% concurrent {i}\n"),
            )
            .await
            .statut
        }));
    }
    let mut crees = 0;
    for t in taches {
        let statut = t.await.unwrap();
        assert!(
            statut == StatusCode::CREATED || statut == StatusCode::TOO_MANY_REQUESTS,
            "{statut}"
        );
        crees += i64::from(statut == StatusCode::CREATED);
    }
    assert!(crees >= 1);
    let depots = b
        .compter(
            "SELECT count(*) FROM depot_portail WHERE cabinet_id = $1",
            &b.a,
        )
        .await;
    let pieces = b
        .compter(
            "SELECT count(*) FROM piece WHERE cabinet_id = $1 AND source = 'portail'",
            &b.a,
        )
        .await;
    assert_eq!((depots, pieces), (crees, crees));
}

#[tokio::test]
async fn un_seul_client_n_epuise_pas_le_plafond_du_dossier() {
    let mut r = reglages();
    r.portail.depots_heure_max = 100;
    r.portail.depots_client_jour_max = 2;
    r.portail.depots_dossier_jour_max = 5;
    let b = banc_avec(Arc::new(Autorisation::charger().unwrap()), r, true).await;
    let c1 = b.client(&b.a, &[b.a.dossier]).await;
    let c2 = b.client(&b.a, &[b.a.dossier]).await;
    let (s1, s2) = (b.session(c1).await, b.session(c2).await);
    for i in 0..2 {
        let r = b
            .deposer(
                &s1,
                &b.a,
                b.a.dossier,
                &cle(),
                &format!("%PDF-1.7\n% un {i}\n"),
            )
            .await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    }
    let r = b
        .deposer(&s1, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% un 3\n")
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{}", r.texte());
    // Le second client dépose encore : le plafond du dossier n'est pas consommé par le premier.
    let r = b
        .deposer_patient(&s2, &b.a, b.a.dossier, &cle(), "%PDF-1.7\n% deux\n")
        .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
}

#[tokio::test]
async fn un_client_d_un_autre_cabinet_n_est_pas_affectable() {
    let b = banc().await;
    let etranger = b.client(&b.b, &[b.b.dossier]).await;
    let admin = b.session(b.a.administrateur).await;
    let r = b
        .appel(
            "POST",
            &format!("/api/cabinets/{}/clients/{etranger}/dossiers", b.a.cabinet),
            &admin,
            &json!({"dossier": b.a.dossier.to_string()}).to_string(),
        )
        .await;
    let inconnu = b
        .appel(
            "POST",
            &format!(
                "/api/cabinets/{}/clients/{}/dossiers",
                b.a.cabinet,
                Uuid::new_v4()
            ),
            &admin,
            &json!({"dossier": b.a.dossier.to_string()}).to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(r.corps, inconnu.corps);
    let n = b
        .compter(
            "SELECT count(*) FROM acces_client WHERE cabinet_id = $1",
            &b.a,
        )
        .await;
    assert_eq!(n, 0);
    // Retrait d'un client d'un autre cabinet : même 404, sans effet chez lui.
    let r = b
        .appel(
            "DELETE",
            &format!(
                "/api/cabinets/{}/clients/{etranger}/dossiers/{}",
                b.a.cabinet, b.a.dossier
            ),
            &admin,
            "",
        )
        .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(
        b.compter(
            "SELECT count(*) FROM acces_client WHERE cabinet_id = $1 AND retire_le IS NULL",
            &b.b
        )
        .await,
        1
    );
}

#[tokio::test]
async fn les_routes_du_portail_ne_lisent_que_la_liste_blanche_du_role() {
    // Le rôle `sigma_portail` n'a de droit que sur la liste du catalogue (test `catalogue`) : une
    // route du portail qui lirait une autre table échouerait en 500 (« permission denied »).
    // Chaque route du portail est donc exécutée, dépôt, rejeu, doublon et liste compris.
    let b = banc().await;
    let client = b.client(&b.a, &[b.a.dossier]).await;
    let s = b.session(client).await;
    let k = cle();
    let mut vues = 0;
    for route in ROUTES.iter().filter(|r| r.portee == Portee::Portail) {
        let chemin = route
            .chemin
            .replace("{cabinet}", &b.a.cabinet.to_string())
            .replace("{dossier}", &b.a.dossier.to_string());
        let rep = match route.methode.nom() {
            // Réponse à une demande (PR 13b-2) : sa lecture des tables est exercée, avec de vraies
            // demandes, par `tests/demandes_client.rs` ; ici, une demande inconnue (404).
            "POST" if route.chemin.contains("{demande_client}") => {
                let corps = format!(r#"{{"cle":"{}","texte":"a"}}"#, uuid::Uuid::new_v4());
                let chemin = chemin.replace("{demande_client}", &uuid::Uuid::new_v4().to_string());
                let r = b.appel("POST", &chemin, &s, &corps).await;
                assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
                r
            }
            "POST" => {
                let r1 = b.appel("POST", &format!("{chemin}?{k}"), &s, PDF).await;
                let r2 = b.appel("POST", &format!("{chemin}?{k}"), &s, PDF).await;
                let r3 = b
                    .appel("POST", &format!("{chemin}?{}", cle()), &s, PDF)
                    .await;
                assert!(r1.statut.is_success(), "{}", r1.texte());
                assert!(r2.statut.is_success(), "{}", r2.texte());
                assert_eq!(r3.statut, StatusCode::CONFLICT, "{}", r3.texte());
                r3
            }
            _ => b.appel("GET", &chemin, &s, "").await,
        };
        assert!(!rep.statut.is_server_error(), "{chemin} : {}", rep.texte());
        vues += 1;
    }
    assert!(vues >= 2);
}
