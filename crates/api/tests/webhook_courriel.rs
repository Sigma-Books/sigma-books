//! Webhook du dépôt par courriel : route, signature, secrets, fenêtre, rejeu, réponse uniforme,
//! débit par source, de bout en bout jusqu'au dépôt (L4 PR 14b-2b-2 ; ADR 0044 amendements du
//! 2026-12-23 et du 2026-12-27), sous les rôles réels (`sigma_courriel` par `SET ROLE`).
//!
//! Les secrets des tests sont **tirés au vol** (aucun secret, même factice, dans le dépôt). Les
//! tests partagent la file (table globale) : ils se **sérialisent** par un verrou de binaire et
//! vident la file et les compteurs avant de commencer.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::unwrap_used
)]

mod commun;

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use api::base::depot_courriel::JetonDepot;
use api::base::reception_courriel::CodeCompteur;
use api::reception_courriel::config::{ReglagesReception, ReglagesWebhook};
use api::reception_courriel::signature::{EnTetesSignes, SecretRelais, SecretsRelais};
use api::reception_courriel::webhook::{CHEMIN, Composants, Webhook};
use api::reception_courriel::{Composants as ComposantsTraiteur, Traiteur};
use api::serveur::reseaux::ListeReseaux;
use authz::Autorisation;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderName, Request, StatusCode};
use base64ct::{Base64, Encoding};
use commun::pieces::{StockageMemoire, pieces_memoire};
use commun::serveur::{
    HorlogeTest, appeler, application_base, capture_globale, reglages_de_test, routeur_de,
    verifier_liste_blanche,
};
use commun::{CabinetTest, ROLE_COURRIEL, creer_cabinet, env, pool_sous_role};
use hyper::body::{Body as HttpBody, Frame};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

static VERROU: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const PIECE_TAILLE: usize = 20 * 1024 * 1024;
const DOMAINE: &str = "depot.exemple.invalid";

fn hex(o: &[u8]) -> String {
    o.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn octets_aleatoires() -> Vec<u8> {
    let mut o = vec![0u8; 32];
    getrandom::fill(&mut o).unwrap();
    o
}

fn secrets(courant: &[u8], precedent: Option<&[u8]>) -> Arc<SecretsRelais> {
    Arc::new(
        SecretsRelais::new(
            SecretRelais::depuis_octets(courant.to_vec()).unwrap(),
            precedent.map(|p| SecretRelais::depuis_octets(p.to_vec()).unwrap()),
        )
        .unwrap(),
    )
}

/// Message de test : une pièce jointe PDF et un objet reconnaissable (pour la fuite).
fn message(marqueur: &str) -> Vec<u8> {
    let pdf = format!("%PDF-1.4\n% piece {}\n", Uuid::new_v4());
    let b64 = Base64::encode_string(pdf.as_bytes());
    format!(
        "From: Jean <secret.expediteur@exemple.org>\r\nMessage-ID: <{marqueur}@exemple.org>\r\n\
         Date: Mon, 1 Jan 2001 00:00:00 +0000\r\nSubject: objet secret {marqueur}\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"FR\"\r\n\r\npreambule\r\n\
         --FR\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nbonjour\r\n\
         --FR\r\nContent-Type: application/pdf; name=\"f.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\
         Content-Disposition: attachment; filename=\"f.pdf\"\r\n\r\n{b64}\r\n--FR--\r\n"
    )
    .into_bytes()
}

struct Adresse {
    destinataire: String,
    jeton: String,
}

/// Adresse de dépôt réelle (empreinte du vrai jeton), créée par le super-utilisateur.
async fn adresse(admin: &PgPool, c: &CabinetTest, dossier: Uuid, vivante: bool) -> Adresse {
    let jeton = JetonDepot::tirer().unwrap();
    let empreinte = jeton.empreinte();
    sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par, \
         revoquee_le, revoquee_par, motif_revocation) \
         VALUES ($1, $2, $3, $4, now(), $5, CASE WHEN $6 THEN NULL ELSE now() END, \
                 CASE WHEN $6 THEN NULL ELSE $5 END, CASE WHEN $6 THEN NULL ELSE 'revoquee' END)",
    )
    .bind(c.cabinet.uuid())
    .bind(dossier)
    .bind(Uuid::new_v4())
    .bind(&empreinte.octets()[..])
    .bind(c.administrateur.uuid())
    .bind(vivante)
    .execute(admin)
    .await
    .unwrap();
    Adresse {
        destinataire: format!("{}@{DOMAINE}", jeton.partie_locale()),
        jeton: jeton.partie_locale(),
    }
}

/// Une requête du relais, avec ce qu'il faut pour la signer.
#[derive(Clone)]
struct Envoi {
    horodatage: String,
    destinataire: String,
    verdicts: [String; 3],
    corps: Vec<u8>,
}

impl Envoi {
    fn nouveau(horloge: &HorlogeTest, destinataire: &str, corps: Vec<u8>) -> Self {
        use api::serveur::session::Horloge;
        Self {
            horodatage: horloge.maintenant().unix_timestamp().to_string(),
            destinataire: destinataire.to_owned(),
            verdicts: ["pass".to_owned(), "pass".to_owned(), "pass".to_owned()],
            corps,
        }
    }

    fn signature(&self, s: &SecretsRelais) -> String {
        let e = EnTetesSignes {
            horodatage: &self.horodatage,
            destinataire: &self.destinataire,
            spf: &self.verdicts[0],
            dkim: &self.verdicts[1],
            dmarc: &self.verdicts[2],
        };
        format!("v1={}", hex(&s.signer(&e, &self.corps)))
    }

    /// Requête complète, signée (la signature peut être remplacée).
    fn requete(&self, signature: &str) -> Request<Body> {
        self.constructeur(Some(signature))
            .header("content-length", self.corps.len())
            .body(Body::from(self.corps.clone()))
            .unwrap()
    }

    fn constructeur(&self, signature: Option<&str>) -> axum::http::request::Builder {
        let mut r = Request::post(CHEMIN)
            .header("content-type", "message/rfc822")
            .header("x-sigma-horodatage", &self.horodatage)
            .header("x-sigma-destinataire", &self.destinataire)
            .header("x-sigma-spf", &self.verdicts[0])
            .header("x-sigma-dkim", &self.verdicts[1])
            .header("x-sigma-dmarc", &self.verdicts[2]);
        if let Some(s) = signature {
            r = r.header("x-sigma-signature", s);
        }
        r
    }
}

struct Banc {
    admin: PgPool,
    routeur: Router,
    horloge: HorlogeTest,
    secrets: Arc<SecretsRelais>,
    octets: Vec<u8>,
    reglages: ReglagesReception,
    traiteur: Traiteur,
    _verrou: tokio::sync::MutexGuard<'static, ()>,
}

async fn banc() -> Banc {
    banc_avec(ReglagesWebhook::default(), None).await
}

async fn banc_avec(webhook: ReglagesWebhook, precedent: Option<&[u8]>) -> Banc {
    banc_variante(Variante {
        webhook,
        precedent: precedent.map(<[u8]>::to_vec),
        ..Variante::default()
    })
    .await
}

/// Configuration d'un banc : réglages du webhook, secret précédent, listes de réseaux, en-tête.
#[derive(Default)]
struct Variante {
    webhook: ReglagesWebhook,
    precedent: Option<Vec<u8>>,
    adresses_relais: ListeReseaux,
    mandataires: ListeReseaux,
    en_tete: Option<HeaderName>,
}

async fn banc_variante(v: Variante) -> Banc {
    let Variante {
        webhook,
        precedent,
        adresses_relais,
        mandataires,
        en_tete,
    } = v;
    let precedent = precedent.as_deref();
    let verrou = VERROU.lock().await;
    let mut reglages = ReglagesReception::pour(PIECE_TAILLE);
    reglages.lot = 100;
    let e = env().await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let horloge = HorlogeTest::default();
    // Horloge figée : la fenêtre d'horodatage se teste sans dépendre du temps qui passe.
    horloge.fixer(OffsetDateTime::now_utc());
    let octets = octets_aleatoires();
    let webhook = Webhook::nouveau(Composants {
        pool: pool.clone(),
        horloge: Arc::new(horloge.clone()),
        reglages,
        webhook,
        secrets: secrets(&octets, precedent),
        domaine: DOMAINE.to_owned(),
        en_tete_adresse_client: en_tete,
        mandataires_confiance: mandataires,
        adresses_relais,
    });
    let etat = application_base(&e, reglages_de_test());
    etat.brancher_webhook_courriel(webhook)
        .unwrap_or_else(|_| panic!("webhook déjà branché"));
    let routeur = routeur_de(&etat);
    let stockage = StockageMemoire::default();
    let pieces = Arc::new(pieces_memoire(&stockage));
    pieces.activer_analyse();
    let traiteur = Traiteur::nouveau(ComposantsTraiteur {
        pool,
        pool_application: e.application.clone(),
        pieces,
        registre: Arc::new(fiscal::Registre::officiel().unwrap()),
        autorisation: Arc::new(Autorisation::charger().unwrap()),
        horloge: Arc::new(horloge.clone()),
        reglages,
    })
    .await
    .unwrap();
    let banc = Banc {
        admin: e.admin,
        routeur,
        horloge,
        secrets: secrets(&octets, None),
        octets,
        reglages,
        traiteur,
        _verrou: verrou,
    };
    sqlx::query("DELETE FROM courriel_attente")
        .execute(&banc.admin)
        .await
        .unwrap();
    sqlx::query("DELETE FROM courriel_compteur")
        .execute(&banc.admin)
        .await
        .unwrap();
    banc
}

impl Banc {
    /// Laisse la file et les compteurs vides pour les autres binaires de test (plafonds de la file).
    async fn nettoyer(&self) {
        sqlx::query("DELETE FROM courriel_attente")
            .execute(&self.admin)
            .await
            .unwrap();
        sqlx::query("DELETE FROM courriel_compteur")
            .execute(&self.admin)
            .await
            .unwrap();
    }

    fn envoi(&self, a: &Adresse, corps: Vec<u8>) -> Envoi {
        Envoi::nouveau(&self.horloge, &a.destinataire, corps)
    }

    async fn poster(&self, e: &Envoi) -> commun::serveur::Reponse {
        appeler(&self.routeur, e.requete(&e.signature(&self.secrets))).await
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

    async fn traiter(&self) {
        for _ in 0..5 {
            if self.traiteur.passer().await.unwrap().prises == 0 {
                return;
            }
        }
    }

    async fn recus(&self, dossier: Uuid) -> Vec<(String, i32, i32, bool)> {
        sqlx::query_as(
            "SELECT issue, pieces_deposees, pieces_ecartees, marque FROM courriel_recu \
             WHERE dossier_id = $1 ORDER BY recu_le, id",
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

/// Réponse sans l'identifiant de requête, seul en-tête qui diffère d'une réponse à l'autre.
fn forme(r: &commun::serveur::Reponse) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let mut entetes: Vec<(String, String)> = r
        .entetes
        .iter()
        .filter(|(n, _)| n.as_str() != "x-sigma-requete")
        .map(|(n, v)| (n.as_str().to_owned(), v.to_str().unwrap().to_owned()))
        .collect();
    entetes.sort();
    (r.statut, entetes, r.corps.clone())
}

// --- Route absente --------------------------------------------------------------------------

#[tokio::test]
async fn sans_configuration_complete_la_route_n_existe_pas() {
    let e = env().await;
    // Webhook non branché (pas de secret, ou réception inactive) : 404, comme toute route inconnue.
    let etat = application_base(&e, reglages_de_test());
    let routeur = routeur_de(&etat);
    let envoi = Envoi::nouveau(
        &HorlogeTest::default(),
        "x@depot.exemple.invalid",
        b"m".to_vec(),
    );
    let mut requete = envoi.requete("v1=00");
    // Avec les en-têtes anti-CSRF d'une mutation, pour passer l'intergiciel qui précède le routage.
    for (nom, valeur) in [
        ("origin", commun::serveur::ORIGINE),
        ("sec-fetch-site", "same-origin"),
        ("x-sigma-csrf", "1"),
    ] {
        requete.headers_mut().insert(nom, valeur.parse().unwrap());
    }
    assert_eq!(
        appeler(&routeur, requete).await.statut,
        StatusCode::NOT_FOUND
    );
    let lecture = Request::get(CHEMIN).body(Body::empty()).unwrap();
    assert_eq!(
        appeler(&routeur, lecture).await.statut,
        StatusCode::NOT_FOUND
    );
}

// --- Nominal, de bout en bout ---------------------------------------------------------------

#[tokio::test]
async fn un_message_signe_arrive_est_consigne_traite_et_depose() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let capture = capture_globale();
    let avant = capture.0.lock().unwrap().len();
    // Le message porte une date de 2001 : `recu_le` est l'horloge du serveur, jamais l'en-tête.
    let instant = OffsetDateTime::now_utc() - time::Duration::hours(2);
    b.horloge.fixer(instant);
    let envoi = b.envoi(&a, message("marqueur-secret-1"));
    let r = b.poster(&envoi).await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    assert_eq!(r.corps, Vec::<u8>::new());
    assert_eq!(b.file().await, 1);
    let recu: OffsetDateTime = sqlx::query_scalar("SELECT recu_le FROM courriel_attente")
        .fetch_one(&b.admin)
        .await
        .unwrap();
    let attendu = instant
        .replace_nanosecond(instant.nanosecond() / 1000 * 1000)
        .unwrap();
    assert_eq!(recu, attendu);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 1);
    // Rien d'audité par la réception : le webhook n'écrit que dans la file et les compteurs.
    assert_eq!(b.audit(c.dossier.uuid()).await, "");

    b.traiter().await;
    assert_eq!(b.file().await, 0);
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("depose".to_owned(), 1, 0, false)]
    );

    // Aucune fuite : ni le jeton, ni la signature, ni le secret, ni l'objet, ni l'expéditeur, ni
    // le destinataire, dans les journaux (tous les événements de la période) ni à l'audit.
    let interdits = vec![
        a.jeton.clone(),
        a.destinataire.clone(),
        envoi.signature(&b.secrets),
        hex(&b.octets),
        Base64::encode_string(&b.octets),
        "marqueur-secret-1".to_owned(),
        "secret.expediteur".to_owned(),
    ];
    let evenements: Vec<_> = capture.0.lock().unwrap()[avant..].to_vec();
    verifier_liste_blanche(&evenements, &interdits);
    let audit = b.audit(c.dossier.uuid()).await;
    for interdit in &interdits {
        assert!(!audit.contains(interdit.as_str()), "{interdit}");
    }
    b.nettoyer().await;
}

#[tokio::test]
async fn deux_dossiers_d_un_meme_cabinet_restent_cloisonnes() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook deux dossiers").await;
    let a1 = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let a2 = adresse(&b.admin, &c, c.autre_dossier.uuid(), true).await;
    let corps = message("meme-message");
    assert_eq!(
        b.poster(&b.envoi(&a1, corps.clone())).await.statut,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        b.poster(&b.envoi(&a2, corps)).await.statut,
        StatusCode::ACCEPTED
    );
    // Même corps, deux jetons : deux lignes (le cloisonnement l'exige, F3.5).
    assert_eq!(b.file().await, 2);
    b.traiter().await;
    for (rang, dossier) in [c.dossier.uuid(), c.autre_dossier.uuid()]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            b.recus(dossier).await,
            vec![("depose".to_owned(), 1, 0, false)],
            "dossier de rang {rang}"
        );
    }
    b.nettoyer().await;
}

// --- Signature, forme, fenêtre --------------------------------------------------------------

#[tokio::test]
async fn une_signature_ou_une_forme_refusee_rend_401_sans_rien_consigner() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook 401").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let envoi = b.envoi(&a, message("m401"));
    let bonne = envoi.signature(&b.secrets);
    let hexa = bonne.strip_prefix("v1=").unwrap().to_owned();
    let autre_secret = secrets(&octets_aleatoires(), None);

    let mut cas: Vec<(&str, Request<Body>)> = vec![
        (
            "absente",
            envoi
                .constructeur(None)
                .header("content-length", envoi.corps.len())
                .body(Body::from(envoi.corps.clone()))
                .unwrap(),
        ),
        ("tiers", envoi.requete(&envoi.signature(&autre_secret))),
        (
            "majuscules",
            envoi.requete(&format!("v1={}", hexa.to_uppercase())),
        ),
        ("trop courte", envoi.requete(&format!("v1={}", &hexa[..62]))),
        ("trop longue", envoi.requete(&format!("v1={hexa}00"))),
        ("version", envoi.requete(&format!("v2={hexa}"))),
        ("sans préfixe", envoi.requete(&hexa)),
        (
            "non hexadécimale",
            envoi.requete(&format!("v1={}", "z".repeat(64))),
        ),
    ];
    // Signature valide mais corps modifié après la signature.
    let mut modifie = envoi.clone();
    modifie.corps.push(b'x');
    cas.push((
        "corps modifié",
        Request::post(CHEMIN)
            .header("x-sigma-horodatage", &envoi.horodatage)
            .header("x-sigma-destinataire", &envoi.destinataire)
            .header("x-sigma-spf", "pass")
            .header("x-sigma-dkim", "pass")
            .header("x-sigma-dmarc", "pass")
            .header("x-sigma-signature", &bonne)
            .header("content-length", modifie.corps.len())
            .body(Body::from(modifie.corps.clone()))
            .unwrap(),
    ));
    // Signature dupliquée, et chacun des autres en-têtes dupliqués (même valeur, même signature).
    for nom in [
        "x-sigma-signature",
        "x-sigma-horodatage",
        "x-sigma-destinataire",
        "x-sigma-spf",
        "x-sigma-dkim",
        "x-sigma-dmarc",
    ] {
        let valeur = match nom {
            "x-sigma-signature" => bonne.clone(),
            "x-sigma-horodatage" => envoi.horodatage.clone(),
            "x-sigma-destinataire" => envoi.destinataire.clone(),
            _ => "pass".to_owned(),
        };
        cas.push((
            nom,
            envoi
                .constructeur(Some(&bonne))
                .header(nom, valeur)
                .header("content-length", envoi.corps.len())
                .body(Body::from(envoi.corps.clone()))
                .unwrap(),
        ));
    }
    // En-tête signé absent.
    for nom in [
        "x-sigma-horodatage",
        "x-sigma-destinataire",
        "x-sigma-spf",
        "x-sigma-dkim",
        "x-sigma-dmarc",
    ] {
        let mut r = envoi.requete(&bonne);
        r.headers_mut().remove(nom);
        cas.push((nom, r));
    }
    // Horodatage non numérique ou non canonique (signé tel quel : la forme est refusée avant tout).
    for mauvais in [
        "abc",
        "+1792065615",
        "0792065615",
        "1792065615.0",
        " 1792065615",
        "17920656150",
        "",
    ] {
        let mut e = envoi.clone();
        mauvais.clone_into(&mut e.horodatage);
        cas.push(("horodatage mal formé", e.requete(&e.signature(&b.secrets))));
    }
    // Horodatage hors fenêtre, passé et futur (de 301 s), signé correctement.
    for ecart in [-301i64, 301, -86_400, 86_400] {
        let mut e = envoi.clone();
        e.horodatage = (b.horloge_unix() + ecart).to_string();
        cas.push((
            "horodatage hors fenêtre",
            e.requete(&e.signature(&b.secrets)),
        ));
    }
    let attendu = {
        let r = appeler(&b.routeur, cas.remove(0).1).await;
        forme(&r)
    };
    assert_eq!(attendu.0, StatusCode::UNAUTHORIZED);
    for (nom, requete) in cas {
        let r = appeler(&b.routeur, requete).await;
        assert_eq!(r.statut, StatusCode::UNAUTHORIZED, "{nom}");
        // Corps et en-têtes identiques d'un refus à l'autre (aucun détail).
        assert_eq!(forme(&r), attendu, "{nom}");
    }
    assert_eq!(b.file().await, 0);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 0);
    // Les bornes de la fenêtre sont incluses : ±300 s passent.
    for ecart in [-300i64, 300, 0] {
        let mut e = b.envoi(&a, message(&format!("fenetre{ecart}")));
        e.horodatage = (b.horloge_unix() + ecart).to_string();
        let r = appeler(&b.routeur, e.requete(&e.signature(&b.secrets))).await;
        assert_eq!(r.statut, StatusCode::ACCEPTED, "{ecart}");
    }
    assert_eq!(b.file().await, 3);
    b.nettoyer().await;
}

impl Banc {
    fn horloge_unix(&self) -> i64 {
        use api::serveur::session::Horloge;
        self.horloge.maintenant().unix_timestamp()
    }
}

#[tokio::test]
async fn la_longueur_est_obligatoire_et_le_corps_trop_gros_n_est_pas_lu() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook longueur").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let envoi = b.envoi(&a, message("mlong"));
    let signature = envoi.signature(&b.secrets);

    // Sans `Content-Length` : 411 ; avec `Transfer-Encoding` (chunked), même signée : 411.
    let sans = envoi
        .constructeur(Some(&signature))
        .body(Body::from(envoi.corps.clone()))
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, sans).await.statut,
        StatusCode::LENGTH_REQUIRED
    );
    let chunked = envoi
        .constructeur(Some(&signature))
        .header("transfer-encoding", "chunked")
        .header("content-length", envoi.corps.len())
        .body(Body::from(envoi.corps.clone()))
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, chunked).await.statut,
        StatusCode::LENGTH_REQUIRED
    );
    let double = envoi
        .constructeur(Some(&signature))
        .header("content-length", envoi.corps.len())
        .header("content-length", envoi.corps.len())
        .body(Body::from(envoi.corps.clone()))
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, double).await.statut,
        StatusCode::LENGTH_REQUIRED
    );
    for mauvaise in ["abc", "-5", "+5", "1e3", ""] {
        let r = envoi
            .constructeur(Some(&signature))
            .header("content-length", mauvaise)
            .body(Body::from(envoi.corps.clone()))
            .unwrap();
        assert_eq!(
            appeler(&b.routeur, r).await.statut,
            StatusCode::BAD_REQUEST,
            "{mauvaise}"
        );
    }
    // Longueur annoncée différente du corps réel : refusé (jamais un octet de plus ni de moins).
    for annoncee in [envoi.corps.len() - 1, envoi.corps.len() + 1] {
        let r = envoi
            .constructeur(Some(&signature))
            .header("content-length", annoncee)
            .body(Body::from(envoi.corps.clone()))
            .unwrap();
        assert_eq!(
            appeler(&b.routeur, r).await.statut,
            StatusCode::BAD_REQUEST,
            "{annoncee}"
        );
    }
    // Corps vide : refusé.
    let vide = envoi
        .constructeur(Some(&signature))
        .header("content-length", 0)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, vide).await.statut,
        StatusCode::BAD_REQUEST
    );

    // Corps plus gros que la taille maximale : 413 **sans lire le corps**.
    let lu = Arc::new(AtomicBool::new(false));
    let trop = b.reglages.limites.taille_message + 1;
    let r = envoi
        .constructeur(Some(&signature))
        .header("content-length", trop)
        .body(Body::new(Sentinelle(Arc::clone(&lu))))
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, r).await.statut,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert!(!lu.load(Ordering::SeqCst), "le corps ne doit pas être lu");
    // Un en-tête invalide (401) n'a pas non plus lu le corps.
    let r = envoi
        .constructeur(Some("v1=zz"))
        .header("content-length", 1000)
        .body(Body::new(Sentinelle(Arc::clone(&lu))))
        .unwrap();
    assert_eq!(
        appeler(&b.routeur, r).await.statut,
        StatusCode::UNAUTHORIZED
    );
    assert!(!lu.load(Ordering::SeqCst), "le corps ne doit pas être lu");
    assert_eq!(b.file().await, 0);
    b.nettoyer().await;
}

/// Corps qui note qu'on l'a lu.
struct Sentinelle(Arc<AtomicBool>);

impl HttpBody for Sentinelle {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.0.store(true, Ordering::SeqCst);
        Poll::Ready(None)
    }
}

#[tokio::test]
async fn un_message_de_plusieurs_mio_n_est_pas_borne_par_la_limite_des_autres_routes() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook gros").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // 3 Mio de texte : au-dessus de la limite par défaut d'axum (2 Mio) et de celle de l'API (64 Kio).
    let mut corps = message("gros");
    corps.extend(std::iter::repeat_n(b'x', 3 * 1024 * 1024));
    let envoi = b.envoi(&a, corps);
    assert_eq!(b.poster(&envoi).await.statut, StatusCode::ACCEPTED);
    let taille: i32 = sqlx::query_scalar("SELECT taille FROM courriel_attente")
        .fetch_one(&b.admin)
        .await
        .unwrap();
    assert_eq!(usize::try_from(taille).unwrap(), envoi.corps.len());
    b.nettoyer().await;
}

// --- Rotation, rejeu ------------------------------------------------------------------------

#[tokio::test]
async fn la_rotation_accepte_l_ancien_et_le_nouveau_secret_et_refuse_un_tiers() {
    let ancien = octets_aleatoires();
    let b = banc_avec(ReglagesWebhook::default(), Some(&ancien)).await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook rotation").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let ancien = secrets(&ancien, None);
    let tiers = secrets(&octets_aleatoires(), None);
    let envoi = |m: &str| b.envoi(&a, message(m));
    let nouveau = envoi("rot-nouveau");
    assert_eq!(b.poster(&nouveau).await.statut, StatusCode::ACCEPTED);
    let vieux = envoi("rot-ancien");
    let r = appeler(&b.routeur, vieux.requete(&vieux.signature(&ancien))).await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    let inconnu = envoi("rot-tiers");
    let r = appeler(&b.routeur, inconnu.requete(&inconnu.signature(&tiers))).await;
    assert_eq!(r.statut, StatusCode::UNAUTHORIZED);
    assert_eq!(b.file().await, 2);
    // La rotation se vérifie sans valeur : un compteur par secret.
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 1);
    assert_eq!(b.compteur(CodeCompteur::SecretPrecedent).await, 1);
    b.nettoyer().await;
}

#[tokio::test]
async fn un_rejeu_signe_n_entre_qu_une_fois_dans_la_file() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook rejeu").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let envoi = b.envoi(&a, message("rejeu"));
    let premiere = b.poster(&envoi).await;
    let seconde = b.poster(&envoi).await;
    assert_eq!(forme(&premiere), forme(&seconde));
    assert_eq!(b.file().await, 1);
    assert_eq!(b.compteur(CodeCompteur::Rejeu).await, 1);
    // Rejeu après traitement (ligne supprimée) : consigné de nouveau, sans second dépôt.
    b.traiter().await;
    assert_eq!(b.poster(&envoi).await.statut, StatusCode::ACCEPTED);
    b.traiter().await;
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 1);
    assert_eq!(b.file().await, 0);
    b.nettoyer().await;
}

// --- Réponse uniforme -----------------------------------------------------------------------

#[tokio::test]
async fn toute_reponse_apres_une_signature_valide_est_indiscernable() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook uniforme").await;
    let vivante = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let revoquee = adresse(&b.admin, &c, c.autre_dossier.uuid(), false).await;
    let inconnue = format!("{}@{DOMAINE}", JetonDepot::tirer().unwrap().partie_locale());
    let attendu = forme(&b.poster(&b.envoi(&vivante, message("u-ok"))).await);
    assert_eq!(attendu.0, StatusCode::ACCEPTED);
    assert_eq!(attendu.2, Vec::<u8>::new());

    let mut cas: Vec<(&str, Envoi)> = vec![
        ("révoquée", b.envoi(&revoquee, message("u-rev"))),
        (
            "inconnue",
            Envoi::nouveau(&b.horloge, &inconnue, message("u-inc")),
        ),
        (
            "autre domaine",
            Envoi::nouveau(&b.horloge, "x@autre.exemple.invalid", message("u-dom")),
        ),
        (
            "destinataire absurde",
            Envoi::nouveau(&b.horloge, "pas une adresse", message("u-abs")),
        ),
        (
            "jeton avec étiquette",
            Envoi::nouveau(
                &b.horloge,
                &vivante.destinataire.replace('@', "+x@"),
                message("u-tag"),
            ),
        ),
    ];
    let mut verdict = b.envoi(&vivante, message("u-ver"));
    verdict.verdicts[1] = "PASS".to_owned();
    cas.push(("verdict hors liste", verdict));
    for (nom, envoi) in cas {
        assert_eq!(forme(&b.poster(&envoi).await), attendu, "{nom}");
    }
    // Rejeu.
    let rejeu = b.envoi(&vivante, message("u-ok2"));
    b.poster(&rejeu).await;
    assert_eq!(forme(&b.poster(&rejeu).await), attendu, "rejeu");
    // Plafond du jeton (20 lignes) : le 21e message d'une même adresse est perdu, même réponse.
    let mut derniere = None;
    for i in 0..22 {
        derniere = Some(forme(
            &b.poster(&b.envoi(&vivante, message(&format!("u-p{i}"))))
                .await,
        ));
    }
    assert_eq!(derniere.unwrap(), attendu, "plafond du jeton");
    assert!(b.compteur(CodeCompteur::AttenteJetonPlein).await >= 1);
    assert_eq!(b.compteur(CodeCompteur::DestinataireInvalide).await, 3);
    assert_eq!(b.compteur(CodeCompteur::VerdictInvalide).await, 1);
    // La file n'a rien consigné pour les cas refusés : l'adresse vivante (plafond de 20), la
    // révoquée et l'inconnue (jetons présentés, consignés tels quels) : 22 lignes.
    assert_eq!(b.file().await, 22);
    b.nettoyer().await;
}

#[tokio::test]
async fn la_file_pleine_rend_le_meme_202_et_compte() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook file pleine").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let attendu = forme(&b.poster(&b.envoi(&a, message("fp-ok"))).await);
    sqlx::query(
        "INSERT INTO courriel_attente (id, recu_le, expire_le, jeton_hache, spf, dkim, dmarc, \
                                       empreinte, taille, corps, prochaine_tentative) \
         SELECT gen_random_uuid(), now(), now() + interval '1 day', \
                sha256(convert_to('j' || g, 'UTF8')), 'pass', 'pass', 'pass', \
                sha256(convert_to('e' || g, 'UTF8')), 1, '\\x00'::bytea, now() \
         FROM generate_series(1, 1999) AS g",
    )
    .execute(&b.admin)
    .await
    .unwrap();
    assert_eq!(b.file().await, 2000);
    let r = b.poster(&b.envoi(&a, message("fp-plein"))).await;
    assert_eq!(forme(&r), attendu);
    assert_eq!(b.file().await, 2000);
    assert_eq!(b.compteur(CodeCompteur::AttentePleine).await, 1);
    b.nettoyer().await;
}

// --- Débit par source -----------------------------------------------------------------------

fn source(ip: &str) -> ConnectInfo<SocketAddr> {
    ConnectInfo(format!("{ip}:4000").parse().unwrap())
}

impl Banc {
    /// Poste un message signé depuis la source `ip`.
    async fn poster_depuis(&self, ip: &str, envoi: &Envoi) -> commun::serveur::Reponse {
        let mut requete = envoi.requete(&envoi.signature(&self.secrets));
        requete.extensions_mut().insert(source(ip));
        appeler(&self.routeur, requete).await
    }
}

#[tokio::test]
async fn le_debit_par_source_limite_les_requetes_puis_les_messages() {
    let reglages = ReglagesWebhook {
        debit_requetes_minute: 6,
        debit_depot_minute: 2,
        ..ReglagesWebhook::default()
    };
    let b = banc_avec(reglages, None).await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook débit").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let attendu = forme(
        &b.poster_depuis("192.0.2.1", &b.envoi(&a, message("d0")))
            .await,
    );
    assert_eq!(attendu.0, StatusCode::ACCEPTED);
    let r = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("d1")))
        .await;
    assert_eq!(forme(&r), attendu);
    assert_eq!(b.file().await, 2);
    // Messages : au-delà de deux par minute, **429** après la signature (le relais garde le
    // message et réessaie : aucune perte), rien de consigné, compteur anonyme `debit_source`.
    for i in 2..4 {
        let r = b
            .poster_depuis("192.0.2.1", &b.envoi(&a, message(&format!("d{i}"))))
            .await;
        assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{i}");
        assert!(r.entetes.contains_key("retry-after"));
    }
    assert_eq!(b.file().await, 2);
    assert_eq!(b.compteur(CodeCompteur::DebitSource).await, 2);
    // Ce 429 suit une signature valide : il ne dit rien de l'adresse. Une adresse inconnue, une
    // révoquée et une vivante reçoivent le même 429 (forme comprise) au-delà du débit.
    let inconnue = format!("{}@{DOMAINE}", JetonDepot::tirer().unwrap().partie_locale());
    let sur_inconnue = Envoi::nouveau(&b.horloge, &inconnue, message("d-inc"));
    let r1 = b.poster_depuis("192.0.2.1", &sur_inconnue).await;
    let r2 = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("d-viv")))
        .await;
    assert_eq!(forme(&r1).0, StatusCode::TOO_MANY_REQUESTS);
    let sans_delai = |r: &commun::serveur::Reponse| {
        let mut f = forme(r);
        f.1.retain(|(n, _)| n != "retry-after");
        f
    };
    assert_eq!(sans_delai(&r1), sans_delai(&r2));
    // Une autre source a son propre débit.
    let r = b
        .poster_depuis("192.0.2.2", &b.envoi(&a, message("d-autre")))
        .await;
    assert_eq!(forme(&r), attendu);
    assert_eq!(b.file().await, 3);
    // Requêtes : six par minute et par source (six déjà faites par 192.0.2.1) ; la septième est
    // refusée avant toute lecture du corps, sans compter `debit_source`.
    let avant = b.compteur(CodeCompteur::DebitSource).await;
    let r = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("d6")))
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.entetes.contains_key("retry-after"));
    assert_eq!(b.compteur(CodeCompteur::DebitSource).await, avant);
    // Une autre source n'est pas touchée.
    let r = b
        .poster_depuis("192.0.2.3", &b.envoi(&a, message("d7")))
        .await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    b.nettoyer().await;
}

// --- Disponibilité : lectures lentes, liste du relais ------------------------------------------

/// Corps qui ne livre jamais rien (client qui garde sa connexion ouverte), et note qu'il a été lu.
struct Muet(Arc<AtomicBool>);

impl HttpBody for Muet {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.0.store(true, Ordering::SeqCst);
        Poll::Pending
    }
}

impl Banc {
    /// Lance une requête de forme valide dont le corps ne vient jamais ; rend de quoi attendre
    /// qu'elle tienne sa place de lecture, et sa tâche.
    async fn lecture_muette(
        &self,
        ip: &str,
        a: &Adresse,
    ) -> tokio::task::JoinHandle<commun::serveur::Reponse> {
        let envoi = self.envoi(a, message("muet"));
        let lu = Arc::new(AtomicBool::new(false));
        let mut requete = envoi
            .constructeur(Some(&envoi.signature(&self.secrets)))
            .header("content-length", 1000)
            .body(Body::new(Muet(Arc::clone(&lu))))
            .unwrap();
        requete.extensions_mut().insert(source(ip));
        let routeur = self.routeur.clone();
        let tache = tokio::spawn(async move { appeler(&routeur, requete).await });
        for _ in 0..250 {
            if lu.load(Ordering::SeqCst) {
                return tache;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("la lecture n'a pas commencé");
    }
}

#[tokio::test]
async fn les_places_de_lecture_sont_limitees_par_source_et_rendues() {
    // Silence admis long : seules les places comptent dans ce test.
    let reglages = ReglagesWebhook {
        attente_trame: std::time::Duration::from_secs(25),
        delai_corps: std::time::Duration::from_secs(30),
        lectures_par_source: 2,
        lectures_simultanees: 8,
        ..ReglagesWebhook::default()
    };
    let b = banc_avec(reglages, None).await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook places").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let t1 = b.lecture_muette("192.0.2.1", &a).await;
    let t2 = b.lecture_muette("192.0.2.1", &a).await;
    // Une troisième lecture de la même source est refusée (429), sans bloquer l'API...
    let r = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("p3")))
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS);
    // ... et une autre source (le relais légitime) passe : un attaquant n'occupe pas tout.
    let r = b
        .poster_depuis("192.0.2.9", &b.envoi(&a, message("p-relais")))
        .await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    // Les places sont rendues quand la lecture s'arrête (ici : requête abandonnée).
    t1.abort();
    t2.abort();
    let _ = t1.await;
    let _ = t2.await;
    let r = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("p4")))
        .await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    b.nettoyer().await;
}

#[tokio::test]
async fn les_places_globales_sont_bornees() {
    let reglages = ReglagesWebhook {
        attente_trame: std::time::Duration::from_secs(25),
        delai_corps: std::time::Duration::from_secs(30),
        lectures_par_source: 1,
        lectures_simultanees: 2,
        ..ReglagesWebhook::default()
    };
    let b = banc_avec(reglages, None).await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook places globales").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let t1 = b.lecture_muette("192.0.2.1", &a).await;
    let t2 = b.lecture_muette("192.0.2.2", &a).await;
    let r = b
        .poster_depuis("192.0.2.3", &b.envoi(&a, message("g")))
        .await;
    assert_eq!(r.statut, StatusCode::TOO_MANY_REQUESTS);
    t1.abort();
    t2.abort();
    let _ = t1.await;
    let _ = t2.await;
    b.nettoyer().await;
}

#[tokio::test]
async fn un_corps_qui_ne_vient_pas_est_abandonne_et_rend_sa_place() {
    let reglages = ReglagesWebhook {
        attente_trame: std::time::Duration::from_secs(1),
        delai_corps: std::time::Duration::from_secs(5),
        lectures_par_source: 1,
        ..ReglagesWebhook::default()
    };
    let b = banc_avec(reglages, None).await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook corps muet").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let debut = std::time::Instant::now();
    let tache = b.lecture_muette("192.0.2.1", &a).await;
    let r = tokio::time::timeout(std::time::Duration::from_secs(4), tache)
        .await
        .expect("la lecture muette doit être abandonnée")
        .unwrap();
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert!(debut.elapsed() < std::time::Duration::from_secs(4));
    // La place est rendue : la source peut de nouveau déposer.
    let r = b
        .poster_depuis("192.0.2.1", &b.envoi(&a, message("apres")))
        .await;
    assert_eq!(r.statut, StatusCode::ACCEPTED);
    b.nettoyer().await;
}

#[tokio::test]
async fn la_liste_du_relais_refuse_toute_autre_source_comme_une_route_absente() {
    // Débit des requêtes réduit à 3 par minute : les refus de la liste, plus nombreux, ne doivent
    // jamais devenir des 429 (l'étape 0 précède le limiteur et ne le consomme pas).
    let b = banc_variante(Variante {
        webhook: ReglagesWebhook {
            debit_requetes_minute: 3,
            debit_depot_minute: 2,
            ..ReglagesWebhook::default()
        },
        adresses_relais: ListeReseaux::lire("192.0.2.0/24").unwrap(),
        ..Variante::default()
    })
    .await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook liste").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    assert_eq!(
        b.poster_depuis("192.0.2.77", &b.envoi(&a, message("l-ok")))
            .await
            .statut,
        StatusCode::ACCEPTED
    );
    // Hors liste, même signature valide : 403 uniforme, rien de consigné, rien de compté, et
    // même sans information de connexion.
    let envoi = b.envoi(&a, message("l-hors"));
    let hors = b.poster_depuis("198.51.100.4", &envoi).await;
    let sans_pair = appeler(&b.routeur, envoi.requete(&envoi.signature(&b.secrets))).await;
    assert_eq!(hors.statut, StatusCode::FORBIDDEN);
    assert_eq!(forme(&hors), forme(&sans_pair));
    assert_eq!(b.file().await, 1);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 1);
    // Ce 403 est celui d'une instance **sans** route : une mutation sans en-têtes anti-CSRF.
    let e = env().await;
    let sans_route = routeur_de(&application_base(&e, reglages_de_test()));
    let r = appeler(&sans_route, envoi.requete(&envoi.signature(&b.secrets))).await;
    assert_eq!(forme(&r), forme(&hors));
    // Le débit n'est pas entamé par les refus de la liste (étape 0, avant le limiteur).
    for i in 0..8 {
        let r = b.poster_depuis("198.51.100.4", &envoi).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "refus n°{i}");
        assert!(!r.entetes.contains_key("retry-after"));
    }
    // Rien n'a été consigné ni compté par ces refus, et le relais légitime n'est pas gêné.
    assert_eq!(b.file().await, 1);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 1);
    assert_eq!(
        b.poster_depuis("192.0.2.77", &b.envoi(&a, message("l-ok2")))
            .await
            .statut,
        StatusCode::ACCEPTED
    );
    b.nettoyer().await;
}

#[tokio::test]
async fn l_en_tete_d_adresse_n_est_cru_que_d_un_mandataire_de_confiance() {
    let b = banc_variante(Variante {
        adresses_relais: ListeReseaux::lire("192.0.2.0/24").unwrap(),
        mandataires: ListeReseaux::lire("10.0.0.0/8").unwrap(),
        en_tete: Some(HeaderName::from_static("x-adresse-client")),
        ..Variante::default()
    })
    .await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook mandataire").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let avec = |pair: &str, adresse: &str, m: &str| {
        let envoi = b.envoi(&a, message(m));
        let mut requete = envoi.requete(&envoi.signature(&b.secrets));
        requete
            .headers_mut()
            .insert("x-adresse-client", adresse.parse().unwrap());
        requete.extensions_mut().insert(source(pair));
        let routeur = b.routeur.clone();
        async move { appeler(&routeur, requete).await.statut }
    };
    // Pair = mandataire : l'en-tête compte (relais dans la liste : accepté ; autre : refusé).
    assert_eq!(
        avec("10.1.1.1", "192.0.2.5", "m1").await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        avec("10.1.1.1", "198.51.100.9", "m2").await,
        StatusCode::FORBIDDEN
    );
    // Pair quelconque qui joint l'API directement : l'en-tête forgé est ignoré, c'est le pair
    // (hors liste) qui compte : l'attaquant ne se fait pas passer pour le relais.
    assert_eq!(
        avec("198.51.100.4", "192.0.2.5", "m3").await,
        StatusCode::FORBIDDEN
    );
    b.nettoyer().await;
}

#[tokio::test]
async fn un_en_tete_illisible_ne_fait_pas_passer_la_source_pour_le_mandataire() {
    // Configuration volontairement **fautive** (refusée au démarrage par `verifier_mandataires`) :
    // la liste du relais recouvre le mandataire. Même ainsi, un en-tête présent mais
    // inexploitable ne donne pas la source du mandataire : 403, sans consommer le quota.
    let b = banc_variante(Variante {
        webhook: ReglagesWebhook {
            debit_requetes_minute: 3,
            debit_depot_minute: 2,
            ..ReglagesWebhook::default()
        },
        adresses_relais: ListeReseaux::lire("10.0.0.0/8").unwrap(),
        mandataires: ListeReseaux::lire("10.0.0.0/8").unwrap(),
        en_tete: Some(HeaderName::from_static("x-forwarded-for")),
        ..Variante::default()
    })
    .await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook en-tête illisible").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let avec = |valeurs: Vec<&[u8]>, m: &str| {
        let envoi = b.envoi(&a, message(m));
        let mut requete = envoi.requete(&envoi.signature(&b.secrets));
        for v in valeurs {
            requete.headers_mut().append(
                "x-forwarded-for",
                axum::http::HeaderValue::from_bytes(v).unwrap(),
            );
        }
        requete.extensions_mut().insert(source("10.1.1.1"));
        let routeur = b.routeur.clone();
        async move { appeler(&routeur, requete).await.statut }
    };
    let cas: Vec<(&str, Vec<&[u8]>)> = vec![
        ("octet non ASCII à droite", vec![b"10.9.9.9, \x80"]),
        ("octet non ASCII à gauche", vec![b"\x80", b"10.9.9.9"]),
        ("valeur vide", vec![b""]),
        ("unknown", vec![b"unknown"]),
        ("que des mandataires", vec![b"10.9.9.9, 10.8.8.8"]),
    ];
    // Bien plus de refus que le débit des requêtes (3) : jamais un 429, jamais de quota entamé.
    for (nom, valeurs) in &cas {
        for _ in 0..2 {
            assert_eq!(
                avec(valeurs.clone(), "illisible").await,
                StatusCode::FORBIDDEN,
                "{nom}"
            );
        }
    }
    assert_eq!(b.file().await, 0);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 0);
    // Un en-tête exploitable donnant un client hors liste est refusé aussi.
    assert_eq!(
        avec(vec![b"198.51.100.9"], "hors").await,
        StatusCode::FORBIDDEN
    );
    b.nettoyer().await;
}

// --- Concurrence, isolation entre cabinets ------------------------------------------------------

#[tokio::test]
async fn des_consignations_concurrentes_aboutissent_toutes() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet webhook concurrence").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Plusieurs gros corps en parallèle : les compteurs ne sont écrits qu'en fin de transaction,
    // aucune consignation n'attend la précédente, aucune n'est perdue.
    let mut gros = message("conc");
    gros.extend(std::iter::repeat_n(b'x', 1024 * 1024));
    let envois: Vec<Envoi> = (0..4)
        .map(|i| {
            let mut corps = gros.clone();
            corps.extend_from_slice(format!("\r\n{i}\r\n").as_bytes());
            b.envoi(&a, corps)
        })
        .collect();
    let reponses = futures_poster(&b, &envois).await;
    assert!(
        reponses.iter().all(|s| *s == StatusCode::ACCEPTED),
        "{reponses:?}"
    );
    assert_eq!(b.file().await, 4);
    assert_eq!(b.compteur(CodeCompteur::SecretCourant).await, 4);
    b.nettoyer().await;
}

/// Poste les envois en parallèle (tâches distinctes) et rend les statuts.
async fn futures_poster(b: &Banc, envois: &[Envoi]) -> Vec<StatusCode> {
    let mut taches = Vec::new();
    for (i, envoi) in envois.iter().enumerate() {
        let mut requete = envoi.requete(&envoi.signature(&b.secrets));
        // Une source par requête : les places de lecture se comptent par source.
        requete
            .extensions_mut()
            .insert(source(&format!("192.0.2.{}", i + 1)));
        let routeur = b.routeur.clone();
        taches.push(tokio::spawn(async move {
            appeler(&routeur, requete).await.statut
        }));
    }
    let mut statuts = Vec::new();
    for t in taches {
        statuts.push(t.await.unwrap());
    }
    statuts
}

#[tokio::test]
async fn un_jeton_d_un_cabinet_ne_depose_jamais_dans_un_autre() {
    let b = banc().await;
    let ca = creer_cabinet(&b.admin, "Cabinet webhook A").await;
    let cb = creer_cabinet(&b.admin, "Cabinet webhook B").await;
    let aa = adresse(&b.admin, &ca, ca.dossier.uuid(), true).await;
    let ab = adresse(&b.admin, &cb, cb.dossier.uuid(), true).await;
    let corps = message("deux-cabinets");
    let ra = b.poster(&b.envoi(&aa, corps.clone())).await;
    // Réponses indiscernables d'un cabinet à l'autre (et d'une adresse inconnue : voir
    // `toute_reponse_apres_une_signature_valide_est_indiscernable`).
    assert_eq!(forme(&ra).0, StatusCode::ACCEPTED);
    b.traiter().await;
    assert_eq!(
        b.recus(ca.dossier.uuid()).await,
        vec![("depose".to_owned(), 1, 0, false)]
    );
    assert_eq!(b.recus(cb.dossier.uuid()).await.len(), 0);
    let pieces_b: i64 = sqlx::query_scalar("SELECT count(*) FROM piece WHERE cabinet_id = $1")
        .bind(cb.cabinet.uuid())
        .fetch_one(&b.admin)
        .await
        .unwrap();
    assert_eq!(pieces_b, 0);
    // Le même message envoyé à B ne dépose que chez B, avec la même réponse.
    let rb = b.poster(&b.envoi(&ab, corps)).await;
    assert_eq!(forme(&ra), forme(&rb));
    b.traiter().await;
    assert_eq!(b.recus(cb.dossier.uuid()).await.len(), 1);
    assert_eq!(b.recus(ca.dossier.uuid()).await.len(), 1);
    b.nettoyer().await;
}
