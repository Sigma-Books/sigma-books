//! Images rasterisées servies à la visionneuse (L4 PR 16a-3), contre PostgreSQL, avec un
//! compartiment de dérivés **en mémoire** accessible en lecture seule (`LectureDerives`).
//!
//! Couvert : en-têtes exacts, type fixe même si l'objet n'est pas un PNG, 404 uniforme
//! (autre dossier, autre cabinet, pièce ou page absente, dérivé purgé), refus par défaut (client,
//! sans session), objet absent, altéré ou trop grand (refus sans octet), quarantaine, `Range`
//! ignoré, paramètres stricts, absence de la clé de stockage dans les réponses.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use api::base::{IdCabinet, IdDossier};
use api::pieces::derives::CleDerive;
use api::pieces::stockage::Futur;
use api::pieces::{ErreurStockage, LectureDerives, Pieces, ReglagesPieces};
use api::serveur::{Application, Etat, Reglages, routeur};
use authz::Autorisation;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use commun::pieces::StockageMemoire;
use commun::serveur::{AuthentificationTest, EN_TETE_UTILISATEUR, ORIGINE, appeler, lire};
use commun::{CabinetTest, ajouter_affecte, creer_cabinet, env};
use integrite::Empreinte;
use sqlx::PgPool;
use uuid::Uuid;

const SIGNATURE_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Compartiment des dérivés en mémoire, en lecture seule : le type n'a ni écriture ni suppression
/// côté serveur (celles du test passent par `deposer`, hors du trait).
#[derive(Debug, Clone, Default)]
struct Derives {
    objets: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// Purge « en cours » : à la lecture d'un objet absent, marque la page purgée (la purge
    /// supprime les objets avant de marquer les lignes).
    purge: Arc<Mutex<Option<(PgPool, Uuid)>>>,
}

impl Derives {
    fn deposer(&self, cle: &str, octets: &[u8]) {
        self.objets
            .lock()
            .unwrap()
            .insert(cle.to_owned(), octets.to_vec());
    }
}

impl LectureDerives for Derives {
    fn lire<'a>(
        &'a self,
        cle: &'a CleDerive,
        taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>> {
        Box::pin(async move {
            let objet = self.objets.lock().unwrap().get(cle.as_str()).cloned();
            match objet {
                None => {
                    let purge = self.purge.lock().unwrap().clone();
                    if let Some((admin, piece)) = purge {
                        sqlx::query(
                            "UPDATE derive_piece SET purgee_le = now() + interval '1 second' \
                             WHERE piece_id = $1",
                        )
                        .bind(piece)
                        .execute(&admin)
                        .await
                        .unwrap();
                    }
                    Err(ErreurStockage::Absent)
                }
                Some(o) if o.len() > taille_max => Err(ErreurStockage::TropGrand),
                Some(o) => Ok(o),
            }
        })
    }
}

/// Taille maximale d'une image servie dans les tests (réglage d'instance).
const BORNE: usize = 4096;

fn application(env: &commun::Env, derives: Option<&Derives>) -> (Router, Etat) {
    application_bornee(env, derives, BORNE)
}

fn application_bornee(
    env: &commun::Env,
    derives: Option<&Derives>,
    taille_max: usize,
) -> (Router, Etat) {
    let etat = Application::new(
        env.application.clone(),
        env.lecture_audit.clone(),
        Arc::new(Autorisation::charger().unwrap()),
        Arc::new(AuthentificationTest::default()),
        Reglages::new(ORIGINE.to_owned()),
    );
    let pieces = Pieces::new(
        Arc::new(StockageMemoire::default()),
        ReglagesPieces::default(),
    );
    if let Some(d) = derives {
        assert!(
            pieces
                .brancher_derives(Arc::new(d.clone()), taille_max)
                .is_ok()
        );
    }
    etat.brancher_pieces(pieces).unwrap();
    (routeur(&etat), etat)
}

fn png(marque: &str) -> Vec<u8> {
    [SIGNATURE_PNG, marque.as_bytes()].concat()
}

/// Inscrit un dérivé de la pièce (ligne et objet) ; rend la clé de l'objet.
#[allow(clippy::too_many_arguments)]
async fn inscrire(
    admin: &PgPool,
    derives: &Derives,
    cabinet: IdCabinet,
    dossier: IdDossier,
    piece: Uuid,
    tentative: i32,
    page: i32,
    octets: &[u8],
) -> String {
    let cle = CleDerive::nouvelle(cabinet, dossier).as_str().to_owned();
    derives.deposer(&cle, octets);
    inscrire_ligne(
        admin,
        (cabinet, dossier, piece),
        (tentative, page),
        &cle,
        i32::try_from(octets.len()).unwrap(),
        &Empreinte::calculer(octets),
    )
    .await;
    cle
}

async fn inscrire_ligne(
    admin: &PgPool,
    (cabinet, dossier, piece): (IdCabinet, IdDossier, Uuid),
    (tentative, page): (i32, i32),
    cle: &str,
    taille: i32,
    empreinte: &Empreinte,
) {
    sqlx::query(
        "INSERT INTO derive_piece (cabinet_id, dossier_id, piece_id, tentative, page, cle_objet, \
         taille, empreinte, largeur, hauteur, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 640, 480, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(tentative)
    .bind(page)
    .bind(cle)
    .bind(taille)
    .bind(empreinte.octets().to_vec())
    .execute(admin)
    .await
    .expect("dérivé de test");
}

/// Contenus des entrées d'audit du dossier de `c`, dans l'ordre.
async fn audit_du_dossier(admin: &PgPool, c: &CabinetTest) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 ORDER BY rang",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_all(admin)
    .await
    .unwrap()
}

/// La dernière entrée d'audit du dossier est l'alerte `code` de la pièce `p` : action de
/// consultation, page et empreinte attendue, jamais une clé de stockage.
async fn alerte_auditee(admin: &PgPool, c: &CabinetTest, p: Uuid, code: &str) {
    let audit = audit_du_dossier(admin, c).await;
    let derniere = audit.last().expect("entrée d'audit");
    assert!(
        derniere.contains("action=ConsulterEditions\n"),
        "{derniere}"
    );
    assert!(
        derniere.contains(&format!("ressource=piece:{p}\n")),
        "{derniere}"
    );
    assert!(
        derniere.contains(&format!("donnee=alerte\nvaleur={code}\n")),
        "{derniere}"
    );
    assert!(derniere.contains("donnee=page\nvaleur=1\n"), "{derniere}");
    assert!(
        derniere.contains("donnee=empreinte_attendue\n"),
        "{derniere}"
    );
    assert!(!derniere.contains("derive/"), "{derniere}");
}

fn chemin(c: &CabinetTest, dossier: IdDossier, piece: Uuid, fin: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{dossier}/pieces/{piece}/{fin}",
        c.cabinet
    )
}

async fn piece(admin: &PgPool, c: &CabinetTest, dossier: IdDossier) -> Uuid {
    commun::pieces::doter(admin, c.cabinet, dossier, c.administrateur).await
}

#[tokio::test]
async fn l_image_est_servie_avec_les_en_tetes_exacts() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &c, c.dossier).await;
    let page1 = png("page un");
    let page2 = png("page deux");
    inscrire(&env.admin, &derives, c.cabinet, c.dossier, p, 1, 1, &page1).await;
    inscrire(&env.admin, &derives, c.cabinet, c.dossier, p, 1, 2, &page2).await;
    let auditeur = ajouter_affecte(&env.admin, &c, "auditeur").await;
    for u in [c.administrateur, c.collaborateur, auditeur] {
        let r = lire(&routeur, &chemin(&c, c.dossier, p, "image"), Some(u)).await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        assert_eq!(r.corps, page1);
        let h = &r.entetes;
        assert_eq!(h[header::CONTENT_TYPE], "image/png");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(h[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            h[header::CONTENT_DISPOSITION],
            "inline; filename=\"page.png\""
        );
        assert_eq!(h[header::ACCEPT_RANGES], "none");
        assert!(h.get(header::LOCATION).is_none());
        assert!(
            h[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("default-src 'none'")
        );
    }
    let r = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image?page=2"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!((r.statut, r.corps), (StatusCode::OK, page2));
    let r = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "pages"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK);
    let liste = r.json();
    assert_eq!(liste["pages"].as_array().unwrap().len(), 2);
    assert_eq!(liste["pages"][1]["page"], 2);
    assert_eq!(liste["pages"][1]["largeur"], 640);
    // Les métadonnées ne portent ni clé ni URL de stockage.
    assert!(!r.texte().contains("derive/"));
    assert!(!r.texte().contains("cle"));
}

#[tokio::test]
async fn le_cloisonnement_donne_un_404_uniforme() {
    let env = env().await;
    let a = creer_cabinet(&env.admin, "A").await;
    let b = creer_cabinet(&env.admin, "B").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &a, a.dossier).await;
    inscrire(
        &env.admin,
        &derives,
        a.cabinet,
        a.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    let absent = lire(
        &routeur,
        &chemin(&a, a.dossier, Uuid::new_v4(), "image"),
        Some(a.administrateur),
    )
    .await;
    assert_eq!(absent.statut, StatusCode::NOT_FOUND);
    let cas = [
        // Pièce du dossier A lue sous l'autre dossier de A.
        chemin(&a, a.autre_dossier, p, "image"),
        // Page inexistante.
        chemin(&a, a.dossier, p, "image?page=9"),
    ];
    for uri in cas {
        let r = lire(&routeur, &uri, Some(a.administrateur)).await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(r.corps, absent.corps, "{uri}");
    }
    // Un membre du cabinet B, sur le chemin de A puis sur le sien : la réponse est **identique**
    // (statut, corps, en-têtes) à celle d'une pièce qui n'existe pas.
    for fin in ["image", "pages"] {
        for (cab, dossier, etranger) in [
            (a.cabinet, a.dossier, b.administrateur),
            (b.cabinet, b.dossier, b.administrateur),
            (b.cabinet, a.dossier, b.administrateur),
            (a.cabinet, a.autre_dossier, a.administrateur),
        ] {
            let uri = |piece: Uuid| {
                format!("/api/cabinets/{cab}/dossiers/{dossier}/pieces/{piece}/{fin}")
            };
            let reel = lire(&routeur, &uri(p), Some(etranger)).await;
            let neuf = lire(&routeur, &uri(Uuid::new_v4()), Some(etranger)).await;
            assert!(!reel.corps.starts_with(SIGNATURE_PNG));
            assert!(
                matches!(reel.statut, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
                "{fin} : {}",
                reel.statut
            );
            assert_eq!(vue(&reel), vue(&neuf), "{fin} {cab} {dossier}");
        }
    }
    // Les trois voies d'une pièce du dossier de A qui n'est pas servable donnent aussi la même
    // réponse qu'une pièce inexistante : autre dossier, page absente (corps identiques).
    let r = lire(
        &routeur,
        &chemin(&a, a.autre_dossier, p, "image"),
        Some(a.administrateur),
    )
    .await;
    assert_eq!(vue(&r), vue(&absent));
}

/// Ce que voit un appelant : statut, corps et en-têtes (hors identifiant de requête, propre à
/// chaque appel).
fn vue(r: &commun::serveur::Reponse) -> (StatusCode, Vec<u8>, Vec<(String, String)>) {
    let mut entetes: Vec<_> = r
        .entetes
        .iter()
        .filter(|(n, _)| n.as_str() != "x-sigma-requete")
        .map(|(n, v)| (n.to_string(), v.to_str().unwrap_or("?").to_owned()))
        .collect();
    entetes.sort();
    (r.statut, r.corps.clone(), entetes)
}

#[tokio::test]
async fn refus_par_defaut_client_et_sans_session() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &c, c.dossier).await;
    inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    let client =
        commun::demandes_client::client(&env.admin, c.cabinet, c.dossier, c.administrateur).await;
    for fin in ["image", "pages"] {
        let r = lire(&routeur, &chemin(&c, c.dossier, p, fin), Some(client)).await;
        // Refus par défaut : le client n'a aucun droit sur ces routes (403 ou 404 uniforme).
        assert!(
            matches!(r.statut, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{fin} : {}",
            r.statut
        );
        assert!(!r.corps.starts_with(SIGNATURE_PNG));
        let r = lire(&routeur, &chemin(&c, c.dossier, p, fin), None).await;
        assert_eq!(r.statut, StatusCode::UNAUTHORIZED, "{fin}");
    }
}

#[tokio::test]
async fn le_type_servi_est_png_ou_rien() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    // Un JPEG, un SVG et un HTML inscrits sous une empreinte cohérente : jamais servis.
    for (n, octets) in [
        (1, &b"\xff\xd8\xff\xe0 jpeg"[..]),
        (2, b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        (3, b"<html><script>alert(1)</script>"),
    ] {
        let p = piece(&env.admin, &c, c.dossier).await;
        let cle = inscrire(&env.admin, &derives, c.cabinet, c.dossier, p, 1, 1, octets).await;
        let r = lire(
            &routeur,
            &chemin(&c, c.dossier, p, "image"),
            Some(c.administrateur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR, "cas {n}");
        assert!(
            r.entetes
                .get(header::CONTENT_TYPE)
                .is_none_or(|t| t != "image/jpeg")
        );
        assert!(!r.texte().contains(&cle), "cas {n}");
        assert!(!r.texte().contains("derive/"), "cas {n}");
    }
}

#[tokio::test]
async fn objet_absent_altere_ou_trop_grand_n_est_pas_servi() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let uri = |p| chemin(&c, c.dossier, p, "image");
    // Absent du compartiment alors que la ligne existe.
    let p = piece(&env.admin, &c, c.dossier).await;
    let cle = inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    derives.objets.lock().unwrap().remove(&cle);
    let r = lire(&routeur, &uri(p), Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_absent").await;
    assert!(!r.texte().contains("derive/"));
    // Même taille, autres octets (empreinte différente).
    let p = piece(&env.admin, &c, c.dossier).await;
    let cle = inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("aaaa"),
    )
    .await;
    derives.deposer(&cle, &png("bbbb"));
    let r = lire(&routeur, &uri(p), Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_altere").await;
    assert!(!r.corps.starts_with(SIGNATURE_PNG));
    // Objet plus grand que l'inscription : refusé à la lecture, jamais servi en entier.
    let p = piece(&env.admin, &c, c.dossier).await;
    let cle = inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    derives.deposer(&cle, &png(&"x".repeat(5_000)));
    let r = lire(&routeur, &uri(p), Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_altere").await;
    assert!(r.corps.len() < 200, "corps d'erreur uniforme");
    // Taille inscrite au-delà de la borne du serveur : refus sans lecture.
    let p = piece(&env.admin, &c, c.dossier).await;
    let cle = CleDerive::nouvelle(c.cabinet, c.dossier)
        .as_str()
        .to_owned();
    derives.deposer(&cle, &png("a"));
    inscrire_ligne(
        &env.admin,
        (c.cabinet, c.dossier, p),
        (1, 1),
        &cle,
        40_000_000,
        &Empreinte::calculer(&png("a")),
    )
    .await;
    let r = lire(&routeur, &uri(p), Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_incoherent").await;
    // Clé d'un autre dossier inscrite sur la ligne : refusée avant toute lecture.
    let p = piece(&env.admin, &c, c.dossier).await;
    let etrangere = CleDerive::nouvelle(c.cabinet, c.autre_dossier)
        .as_str()
        .to_owned();
    derives.deposer(&etrangere, &png("a"));
    inscrire_ligne(
        &env.admin,
        (c.cabinet, c.dossier, p),
        (1, 1),
        &etrangere,
        i32::try_from(png("a").len()).unwrap(),
        &Empreinte::calculer(&png("a")),
    )
    .await;
    let r = lire(&routeur, &uri(p), Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_incoherent").await;
    assert!(!r.corps.starts_with(SIGNATURE_PNG));
}

#[tokio::test]
async fn derive_purge_et_derniere_tentative() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &c, c.dossier).await;
    inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("ancienne"),
    )
    .await;
    inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        2,
        1,
        &png("recente"),
    )
    .await;
    let lu = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(lu.corps, png("recente"));
    sqlx::query("UPDATE derive_piece SET purgee_le = now() + interval '1 second' WHERE piece_id = $1 AND tentative = 2")
        .bind(p)
        .execute(&env.admin)
        .await
        .unwrap();
    // La dernière tentative purgée : la précédente (non purgée) est la plus récente servable.
    let lu = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(lu.corps, png("ancienne"));
    sqlx::query("UPDATE derive_piece SET purgee_le = now() + interval '1 second' WHERE piece_id = $1 AND tentative = 1")
        .bind(p)
        .execute(&env.admin)
        .await
        .unwrap();
    let lu = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(lu.statut, StatusCode::NOT_FOUND);
    let lu = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "pages"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(lu.json()["pages"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn parametres_stricts_range_ignore_et_quarantaine() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &c, c.dossier).await;
    let octets = png(&"y".repeat(1_000));
    inscrire(&env.admin, &derives, c.cabinet, c.dossier, p, 1, 1, &octets).await;
    for q in [
        "page=0",
        "page=abc",
        "page=10001",
        "page=1&page=1",
        "x=1",
        "page",
    ] {
        let r = lire(
            &routeur,
            &chemin(&c, c.dossier, p, &format!("image?{q}")),
            Some(c.administrateur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{q}");
    }
    // `Range` : ignoré (réponse entière, aucune plage), jamais une réponse partielle.
    let requete = Request::get(chemin(&c, c.dossier, p, "image"))
        .header(EN_TETE_UTILISATEUR, c.administrateur.to_string())
        .header(header::RANGE, "bytes=0-9")
        .body(Body::empty())
        .unwrap();
    let r = appeler(&routeur, requete).await;
    assert_eq!(r.statut, StatusCode::OK);
    assert_eq!(r.corps, octets);
    assert!(r.entetes.get(header::CONTENT_RANGE).is_none());
    // Quarantaine : jamais servie (409), comme le contenu de la pièce.
    sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, cree_le) \
         VALUES ($1, $2, $3, 1, 1, 'recue', now()), ($1, $2, $3, 2, 1, 'quarantaine', now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(p)
    .execute(&env.admin)
    .await
    .unwrap();
    for fin in ["image", "pages"] {
        let r = lire(
            &routeur,
            &chemin(&c, c.dossier, p, fin),
            Some(c.administrateur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{fin}");
        assert!(!r.corps.starts_with(SIGNATURE_PNG));
    }
}

#[tokio::test]
async fn sans_lecture_des_derives_la_configuration_n_est_pas_absorbee() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, None);
    let p = piece(&env.admin, &c, c.dossier).await;
    // Sans dérivé inscrit : 404 (rien à servir).
    let r = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Avec un dérivé inscrit mais aucune lecture branchée : erreur de configuration (500).
    inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    let r = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn une_purge_en_cours_n_est_pas_une_alerte() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &c, c.dossier).await;
    let cle = inscrire(
        &env.admin,
        &derives,
        c.cabinet,
        c.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    derives.objets.lock().unwrap().remove(&cle);
    // La purge a supprimé l'objet et marque la ligne pendant la lecture : page absente, sans
    // alerte ni entrée d'audit.
    *derives.purge.lock().unwrap() = Some((env.admin.clone(), p));
    let avant = audit_du_dossier(&env.admin, &c).await.len();
    let r = lire(
        &routeur,
        &chemin(&c, c.dossier, p, "image"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(audit_du_dossier(&env.admin, &c).await.len(), avant);
}

#[tokio::test]
async fn la_borne_de_taille_est_un_reglage_d_instance() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "A").await;
    let derives = Derives::default();
    let grosse = png(&"z".repeat(3_000));
    let p = piece(&env.admin, &c, c.dossier).await;
    inscrire(&env.admin, &derives, c.cabinet, c.dossier, p, 1, 1, &grosse).await;
    let uri = chemin(&c, c.dossier, p, "image");
    // Au-dessus de la borne de l'instance : refus (la page est pourtant listée par `/pages`).
    let (strict, _) = application_bornee(&env, Some(&derives), 2_048);
    let r = lire(&strict, &uri, Some(c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::INTERNAL_SERVER_ERROR);
    alerte_auditee(&env.admin, &c, p, "derive_incoherent").await;
    let r = lire(
        &strict,
        &chemin(&c, c.dossier, p, "pages"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(r.json()["pages"].as_array().unwrap().len(), 1);
    // Une borne plus large (celle du bac à sable de l'instance) sert la même page.
    let (large, _) = application_bornee(&env, Some(&derives), 8_192);
    let r = lire(&large, &uri, Some(c.administrateur)).await;
    assert_eq!((r.statut, r.corps), (StatusCode::OK, grosse));
}

#[tokio::test]
async fn head_ne_sert_aucun_octet_et_suit_les_memes_controles() {
    let env = env().await;
    let a = creer_cabinet(&env.admin, "A").await;
    let b = creer_cabinet(&env.admin, "B").await;
    let derives = Derives::default();
    let (routeur, _) = application(&env, Some(&derives));
    let p = piece(&env.admin, &a, a.dossier).await;
    inscrire(
        &env.admin,
        &derives,
        a.cabinet,
        a.dossier,
        p,
        1,
        1,
        &png("a"),
    )
    .await;
    let uri = chemin(&a, a.dossier, p, "image");
    let head = |u: String, qui: Option<api::base::IdUtilisateur>| {
        let mut r = Request::head(u);
        if let Some(q) = qui {
            r = r.header(EN_TETE_UTILISATEUR, q.to_string());
        }
        appeler(&routeur, r.body(Body::empty()).unwrap())
    };
    for (qui, attendu) in [
        (Some(a.administrateur), vec![StatusCode::OK]),
        (
            Some(b.administrateur),
            vec![StatusCode::NOT_FOUND, StatusCode::FORBIDDEN],
        ),
        (None, vec![StatusCode::UNAUTHORIZED]),
    ] {
        let r = head(uri.clone(), qui).await;
        assert!(attendu.contains(&r.statut), "{}", r.statut);
        assert!(r.corps.is_empty(), "HEAD ne porte aucun corps");
        if r.statut == StatusCode::OK {
            assert_eq!(r.entetes[header::CONTENT_TYPE], "image/png");
            assert_eq!(r.entetes[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        }
    }
    // Pièce absente : le même refus qu'en `GET`.
    let neuf = chemin(&a, a.dossier, Uuid::new_v4(), "image");
    let r = head(neuf, Some(a.administrateur)).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
}
