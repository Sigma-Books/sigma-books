//! Adresse de dépôt par courriel d'un dossier (L4, PR 14b-1 ; migration `0680` ; ADR 0042 point 6
//! et ADR 0044, amendement du 2026-12-23 ; menaces F10.1 et F10.4).
//!
//! Ce que le fichier prouve : l'adresse n'est rendue qu'à l'émission, jamais relue ni journalisée,
//! et seule son empreinte est stockée ; la régénération ferme l'ancienne sans rien supprimer ;
//! la révocation est définitive ; seul l'administrateur gère l'adresse (le client du portail n'a
//! aucune de ces routes) ; sans domaine d'instance, les routes n'existent pas ; la base elle-même
//! refuse la lecture de l'empreinte, la réouverture, une seconde adresse vivante, la suppression et
//! tout droit à `sigma_ia` et `sigma_portail`.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use api::base::depot_courriel::JetonDepot;
use api::base::session::NatureSession;
use api::base::{ContexteTenant, IdDossier, IdUtilisateur, ouvrir_transaction};
use api::serveur::routes::{CasUsage, ROUTES, Route, depot_courriel::Cas};
use api::serveur::{Reglages, routeur};
use authz::Autorisation;
use axum::Router;
use axum::http::StatusCode;
use commun::serveur::{
    HorlogeTest, ORIGINE, Reponse, appeler_route, appeler_route_session, application_base,
    application_sessions_avec, lire, ouvrir, reglages_de_test, routeur_de,
};
use commun::{
    CabinetTest, Env, ROLE_IA, ROLE_PORTAIL, ajouter_affecte, code_sql, creer_cabinet, env,
    pool_sous_role,
};
use std::sync::Arc;
use uuid::Uuid;

const DOMAINE: &str = "depot.exemple.invalid";

struct Banc {
    env: Env,
    c: CabinetTest,
    routeur: Router,
    valideur: IdUtilisateur,
    auditeur: IdUtilisateur,
}

fn reglages(domaine: Option<&str>) -> Reglages {
    let mut r = Reglages::new(ORIGINE.to_owned());
    r.debit_utilisateur.capacite = 20_000;
    r.debit_adresse.capacite = 20_000;
    r.depot_courriel.domaine = domaine.map(str::to_owned);
    r
}

async fn banc_avec(domaine: Option<&str>) -> Banc {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet").await;
    let valideur = ajouter_affecte(&env.admin, &c, "valideur").await;
    let auditeur = ajouter_affecte(&env.admin, &c, "auditeur").await;
    let routeur = routeur(&application_base(&env, reglages(domaine)));
    Banc {
        env,
        c,
        routeur,
        valideur,
        auditeur,
    }
}

async fn banc() -> Banc {
    banc_avec(Some(DOMAINE)).await
}

fn route(cas: Cas) -> &'static Route {
    ROUTES
        .iter()
        .find(|r| r.cas_usage == CasUsage::DepotCourriel(cas))
        .unwrap()
}

fn chemin(b: &Banc, dossier: IdDossier, suffixe: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{dossier}/depot-courriel{suffixe}",
        b.c.cabinet
    )
}

async fn appel(b: &Banc, cas: Cas, dossier: IdDossier, par: IdUtilisateur) -> Reponse {
    let suffixe = if cas == Cas::Lire { "" } else { "/adresse" };
    appeler_route(
        &b.routeur,
        route(cas),
        &chemin(b, dossier, suffixe),
        Some(par),
    )
    .await
}

/// Partie locale de l'adresse rendue par une émission.
fn partie_locale(r: &Reponse) -> String {
    let adresse = r.json()["adresse"].as_str().unwrap().to_owned();
    let (local, domaine) = adresse.split_once('@').unwrap();
    assert_eq!(domaine, DOMAINE);
    local.to_owned()
}

#[derive(Debug)]
struct Ligne {
    id: Uuid,
    jeton_hache: Vec<u8>,
    revoquee: bool,
    motif: Option<String>,
}

async fn lignes(b: &Banc, dossier: IdDossier) -> Vec<Ligne> {
    let l: Vec<(Uuid, Vec<u8>, bool, Option<String>)> = sqlx::query_as(
        "SELECT id, jeton_hache, revoquee_le IS NOT NULL, motif_revocation FROM adresse_depot \
         WHERE dossier_id = $1 ORDER BY cree_le, id",
    )
    .bind(dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    l.into_iter()
        .map(|(id, jeton_hache, revoquee, motif)| Ligne {
            id,
            jeton_hache,
            revoquee,
            motif,
        })
        .collect()
}

async fn audit_du_dossier(b: &Banc, dossier: IdDossier) -> Vec<String> {
    sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
        .bind(dossier.uuid())
        .fetch_all(&b.env.admin)
        .await
        .unwrap()
}

// --- Routes ------------------------------------------------------------------------------------

#[tokio::test]
async fn l_adresse_est_rendue_une_fois_et_seule_son_empreinte_est_gardee() {
    let b = banc().await;
    let (dossier, admin) = (b.c.dossier, b.c.administrateur);
    // Aucune adresse au départ.
    let r = appel(&b, Cas::Lire, dossier, admin).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["active"], false);

    let r = appel(&b, Cas::Emettre, dossier, admin).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["remplace"], false);
    let jeton = partie_locale(&r);
    assert_eq!(jeton.len(), 32);
    assert!(
        jeton
            .bytes()
            .all(|o| o.is_ascii_lowercase() || (b'2'..=b'7').contains(&o))
    );

    // Stockage : l'empreinte du jeton, jamais le jeton (ni dans la ligne, ni dans l'audit).
    let l = lignes(&b, dossier).await;
    assert_eq!(l.len(), 1);
    assert_eq!(
        l[0].jeton_hache,
        JetonDepot::depuis_partie_locale(&jeton)
            .unwrap()
            .empreinte()
            .octets()
            .to_vec()
    );
    assert_eq!(l[0].id.to_string(), r.json()["id"].as_str().unwrap());
    let ligne_texte: String =
        sqlx::query_scalar("SELECT adresse_depot::text FROM adresse_depot WHERE dossier_id = $1")
            .bind(dossier.uuid())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert!(!ligne_texte.contains(&jeton));
    let audit = audit_du_dossier(&b, dossier).await;
    assert_ne!(audit.len(), 0);
    for e in &audit {
        assert!(!e.contains(&jeton) && !e.contains(DOMAINE), "{e}");
    }

    // L'état ne rend jamais l'adresse.
    let r = appel(&b, Cas::Lire, dossier, admin).await;
    assert_eq!(r.json()["active"], true);
    assert!(!r.texte().contains(&jeton) && !r.texte().contains('@'));
    // Aucune requête ne fait entrer l'adresse dans un journal technique ni dans une URL : la
    // route ne reçoit aucun paramètre, aucun corps.
    let r = commun::serveur::envoyer(
        &b.routeur,
        &chemin(&b, dossier, "/adresse?x=1"),
        Some(admin),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{}", r.texte());
    let r = commun::serveur::envoyer(
        &b.routeur,
        &chemin(&b, dossier, "/adresse"),
        Some(admin),
        "{}",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{}", r.texte());
}

#[tokio::test]
async fn la_regeneration_ferme_l_ancienne_et_la_revocation_est_definitive() {
    let b = banc().await;
    let (dossier, admin) = (b.c.dossier, b.c.administrateur);
    let premiere = appel(&b, Cas::Emettre, dossier, admin).await;
    let seconde = appel(&b, Cas::Emettre, dossier, admin).await;
    assert_eq!(seconde.statut, StatusCode::CREATED, "{}", seconde.texte());
    assert_eq!(seconde.json()["remplace"], true);
    assert_ne!(partie_locale(&premiere), partie_locale(&seconde));
    let l = lignes(&b, dossier).await;
    assert_eq!(l.len(), 2);
    assert!(l[0].revoquee && l[0].motif.as_deref() == Some("regeneree"));
    assert!(!l[1].revoquee);
    assert_ne!(l[0].jeton_hache, l[1].jeton_hache);

    // Révocation seule : plus d'adresse vivante ; la ligne reste (historique).
    let r = appel(&b, Cas::Revoquer, dossier, admin).await;
    assert_eq!(r.statut, StatusCode::NO_CONTENT, "{}", r.texte());
    assert_eq!(r.corps.len(), 0);
    assert_eq!(
        appel(&b, Cas::Lire, dossier, admin).await.json()["active"],
        false
    );
    let l = lignes(&b, dossier).await;
    assert_eq!(l.len(), 2);
    assert!(l.iter().all(|x| x.revoquee));
    assert_eq!(l[1].motif.as_deref(), Some("revoquee"));
    // Idempotent : rien à fermer, 204 encore, aucune ligne touchée ; l'appel sans effet laisse
    // une trace (issue `aucune`), pas un secret.
    let avant = audit_du_dossier(&b, dossier).await.len();
    let r = appel(&b, Cas::Revoquer, dossier, admin).await;
    assert_eq!(r.statut, StatusCode::NO_CONTENT, "{}", r.texte());
    assert_eq!(lignes(&b, dossier).await.len(), 2);
    assert!(lignes(&b, dossier).await.iter().all(|x| x.revoquee));
    let audit = audit_du_dossier(&b, dossier).await;
    assert_eq!(audit.len(), avant + 1);
    assert!(audit.last().unwrap().contains("aucune"));
    // Un dossier qui n'a jamais eu d'adresse : 204 aussi.
    let autre = b.c.autre_dossier;
    let r = appel(&b, Cas::Revoquer, autre, admin).await;
    assert_eq!(r.statut, StatusCode::NO_CONTENT, "{}", r.texte());
    assert!(lignes(&b, autre).await.is_empty());
    // Dossier inconnu : 404 uniforme, comme pour un dossier d'autrui.
    let r = appel(
        &b,
        Cas::Revoquer,
        IdDossier::depuis_uuid(Uuid::new_v4()),
        admin,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    // Une émission après révocation ouvre une adresse neuve, sans remplacement.
    let r = appel(&b, Cas::Emettre, dossier, admin).await;
    assert_eq!(r.json()["remplace"], false);
    assert_eq!(lignes(&b, dossier).await.len(), 3);
    // L'audit porte identifiants et motifs, jamais les jetons.
    let audit = audit_du_dossier(&b, dossier).await;
    for jeton in [
        partie_locale(&premiere),
        partie_locale(&seconde),
        partie_locale(&r),
    ] {
        assert!(audit.iter().all(|e| !e.contains(&jeton)));
    }
}

/// Pile **réelle** : authentification par session (cookie, jeton anti-CSRF), vrai décideur Cedar,
/// toutes les couches du routeur. L'adresse n'est rendue qu'une fois : la réponse ne doit être
/// ni mise en cache ni conservée (`Cache-Control: no-store`), pas plus que la lecture de l'état.
#[tokio::test]
async fn la_reponse_d_emission_n_est_jamais_mise_en_cache_dans_la_pile_reelle() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet").await;
    let horloge = HorlogeTest::alignee_sur_un_pas();
    let mut r = reglages_de_test();
    r.depot_courriel.domaine = Some(DOMAINE.to_owned());
    let routeur = routeur_de(&application_sessions_avec(
        &env,
        &horloge,
        Arc::new(Autorisation::charger().unwrap()),
        r,
    ));
    let session = ouvrir(&env, &horloge, c.administrateur, NatureSession::Complete).await;
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/depot-courriel",
        c.cabinet, c.dossier
    );
    let route_de = |cas| {
        ROUTES
            .iter()
            .find(|r| r.cas_usage == CasUsage::DepotCourriel(cas))
            .unwrap()
    };
    let emission = appeler_route_session(
        &routeur,
        route_de(Cas::Emettre),
        &format!("{chemin}/adresse"),
        &session,
    )
    .await;
    assert_eq!(emission.statut, StatusCode::CREATED, "{}", emission.texte());
    assert!(
        emission.json()["adresse"]
            .as_str()
            .unwrap()
            .ends_with(DOMAINE)
    );
    for reponse in [
        &emission,
        &appeler_route_session(&routeur, route_de(Cas::Lire), &chemin, &session).await,
        &appeler_route_session(
            &routeur,
            route_de(Cas::Revoquer),
            &format!("{chemin}/adresse"),
            &session,
        )
        .await,
    ] {
        assert_eq!(
            reponse
                .entetes
                .get("cache-control")
                .map(|v| v.to_str().unwrap()),
            Some("no-store")
        );
    }
}

#[tokio::test]
async fn chaque_dossier_du_cabinet_a_sa_propre_adresse() {
    let b = banc().await;
    let admin = b.c.administrateur;
    let (d1, d2) = (b.c.dossier, b.c.autre_dossier);
    let r1 = appel(&b, Cas::Emettre, d1, admin).await;
    let r2 = appel(&b, Cas::Emettre, d2, admin).await;
    assert_ne!(partie_locale(&r1), partie_locale(&r2));
    // Régénérer ou révoquer l'un ne touche pas l'autre.
    appel(&b, Cas::Emettre, d1, admin).await;
    appel(&b, Cas::Revoquer, d1, admin).await;
    let l2 = lignes(&b, d2).await;
    assert_eq!(l2.len(), 1);
    assert!(!l2[0].revoquee);
    assert_eq!(appel(&b, Cas::Lire, d2, admin).await.json()["active"], true);
    assert_eq!(
        appel(&b, Cas::Lire, d1, admin).await.json()["active"],
        false
    );
}

#[tokio::test]
async fn seul_l_administrateur_gere_l_adresse() {
    let b = banc().await;
    let dossier = b.c.dossier;
    // Client du portail réel, affecté au dossier : ni 200 ni 403, un 404 (aucune route du
    // cabinet ne lui existe).
    let client = IdUtilisateur::nouveau();
    {
        let mut tx = b.env.admin.begin().await.unwrap();
        commun::creer_utilisateur(&mut tx, client, "Client").await;
        sqlx::query("UPDATE utilisateur SET portail = true WHERE id = $1")
            .bind(client.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        commun::ajouter_membre(&mut tx, b.c.cabinet, client, "client").await;
        sqlx::query(
            "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
             VALUES ($1, $2, $3, $4, now(), $5)",
        )
        .bind(b.c.cabinet.uuid())
        .bind(dossier.uuid())
        .bind(Uuid::new_v4())
        .bind(client.uuid())
        .bind(b.c.administrateur.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    appel(&b, Cas::Emettre, dossier, b.c.administrateur).await;
    let avant = (
        lignes(&b, dossier).await.len(),
        audit_du_dossier(&b, dossier).await.len(),
    );
    for (qui, attendu) in [
        (b.valideur, StatusCode::FORBIDDEN),
        (b.auditeur, StatusCode::FORBIDDEN),
        (b.c.collaborateur, StatusCode::FORBIDDEN),
        (client, StatusCode::NOT_FOUND),
    ] {
        for cas in [Cas::Lire, Cas::Emettre, Cas::Revoquer] {
            let r = appel(&b, cas, dossier, qui).await;
            assert_eq!(r.statut, attendu, "{cas:?} {}", r.texte());
        }
    }
    // Sans authentification : 401.
    let r = lire(&b.routeur, &chemin(&b, dossier, ""), None).await;
    assert_eq!(r.statut, StatusCode::UNAUTHORIZED);
    // Rien n'a bougé : l'adresse vivante n'a pas été fermée, aucune adresse n'a été émise.
    assert_eq!(
        (
            lignes(&b, dossier).await.len(),
            audit_du_dossier(&b, dossier).await.len()
        ),
        avant
    );
    assert!(!lignes(&b, dossier).await[0].revoquee);
}

#[tokio::test]
async fn sans_domaine_d_instance_les_routes_n_existent_pas() {
    let b = banc_avec(None).await;
    for cas in [Cas::Lire, Cas::Emettre, Cas::Revoquer] {
        let r = appel(&b, cas, b.c.dossier, b.c.administrateur).await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{cas:?}");
    }
    assert!(lignes(&b, b.c.dossier).await.is_empty());
}

#[tokio::test]
async fn des_emissions_concurrentes_laissent_une_seule_adresse_vivante() {
    let b = banc().await;
    let mut taches = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let routeur = b.routeur.clone();
        let chemin = chemin(&b, b.c.dossier, "/adresse");
        let admin = b.c.administrateur;
        taches.spawn(async move {
            appeler_route(&routeur, route(Cas::Emettre), &chemin, Some(admin)).await
        });
    }
    let mut jetons = std::collections::BTreeSet::new();
    while let Some(r) = taches.join_next().await {
        let r = r.unwrap();
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
        assert!(jetons.insert(partie_locale(&r)));
    }
    let l = lignes(&b, b.c.dossier).await;
    assert_eq!(l.len(), 8);
    assert_eq!(l.iter().filter(|x| !x.revoquee).count(), 1);
}

/// L'instant d'une requête est lu avant le verrou du dossier : une émission qui attend ce verrou
/// peut porter un instant **antérieur** à la création de l'adresse qu'une autre vient d'ouvrir.
/// La fermeture ne précède jamais l'ouverture (contrainte de `0680`, sinon 500 intermittent), et
/// l'historique suit l'ordre des verrous : la neuve s'ouvre quand l'ancienne se ferme.
#[tokio::test]
async fn un_instant_anterieur_a_l_adresse_vivante_ne_viole_aucune_contrainte() {
    use api::base::depot_courriel as base;
    let b = banc().await;
    let (dossier, admin) = (b.c.dossier, b.c.administrateur);
    let t2 = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .unwrap();
    let t1 = t2 - time::Duration::seconds(5);
    for (instant, attendu) in [(t2, t2), (t1, t2), (t1, t2)] {
        let mut tx = transaction(&b, dossier).await;
        let e = base::remplacer(
            &mut tx,
            admin.uuid(),
            &JetonDepot::tirer().unwrap().empreinte(),
            instant,
        )
        .await
        .unwrap();
        assert_eq!(e.cree_le, attendu);
        tx.confirmer().await.unwrap();
    }
    // Même chose pour la révocation seule.
    let mut tx = transaction(&b, dossier).await;
    assert!(
        base::revoquer(&mut tx, admin.uuid(), t1)
            .await
            .unwrap()
            .is_some()
    );
    tx.confirmer().await.unwrap();
    let l: Vec<(bool, bool)> = sqlx::query_as(
        "SELECT revoquee_le >= cree_le, revoquee_le = $2 FROM adresse_depot \
         WHERE dossier_id = $1 ORDER BY cree_le, id",
    )
    .bind(dossier.uuid())
    .bind(t2)
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(l.len(), 3);
    assert!(l.iter().all(|(ordre, _)| *ordre));
    assert!(l.iter().all(|(_, egal)| *egal));
}

// --- Base --------------------------------------------------------------------------------------

async fn transaction(b: &Banc, dossier: IdDossier) -> api::base::TransactionTenant {
    ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, dossier, b.c.administrateur),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn la_base_refuse_ce_que_le_code_ne_fait_pas() {
    let b = banc().await;
    let (dossier, autre) = (b.c.dossier, b.c.autre_dossier);
    appel(&b, Cas::Emettre, dossier, b.c.administrateur).await;
    appel(&b, Cas::Emettre, dossier, b.c.administrateur).await; // une fermée, une vivante
    let ferme = lignes(&b, dossier).await[0].id;
    let vivant = lignes(&b, dossier).await[1].id;

    // Le rôle applicatif ne lit jamais l'empreinte (droit par colonnes), même par `*`.
    for sql in [
        "SELECT jeton_hache FROM adresse_depot",
        "SELECT * FROM adresse_depot",
        "SELECT id FROM adresse_depot WHERE jeton_hache IS NOT NULL",
    ] {
        let mut tx = transaction(&b, dossier).await;
        let e = sqlx::query(sql)
            .fetch_all(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
        drop(tx);
    }
    // Ni suppression, ni changement d'empreinte ou d'identité.
    for sql in [
        "DELETE FROM adresse_depot",
        "UPDATE adresse_depot SET jeton_hache = '\\x00'",
        "UPDATE adresse_depot SET cree_le = now()",
        "UPDATE adresse_depot SET dossier_id = gen_random_uuid()",
    ] {
        let mut tx = transaction(&b, dossier).await;
        let e = sqlx::query(sql).execute(tx.connexion()).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
        drop(tx);
    }
    // Une adresse fermée ne se modifie plus ; la vivante ne se « rouvre » ni ne change de motif.
    let mut tx = transaction(&b, dossier).await;
    let e = sqlx::query("UPDATE adresse_depot SET motif_revocation = 'revoquee' WHERE id = $1")
        .bind(ferme)
        .execute(tx.connexion())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23514"));
    drop(tx);
    let mut tx = transaction(&b, dossier).await;
    let e = sqlx::query(
        "UPDATE adresse_depot SET revoquee_le = NULL, revoquee_par = NULL, motif_revocation = NULL \
         WHERE id = $1",
    )
    .bind(ferme)
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23514"));
    drop(tx);
    let mut tx = transaction(&b, dossier).await;
    let e = sqlx::query(
        "UPDATE adresse_depot SET revoquee_le = NULL, revoquee_par = NULL, motif_revocation = NULL \
         WHERE id = $1",
    )
    .bind(vivant)
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23514"));
    drop(tx);

    // Un second jeton vivant sur le dossier, une empreinte trop courte, un cabinet hors contexte :
    // refusés.
    let (cab, admin) = (b.c.cabinet.uuid(), b.c.administrateur.uuid());
    // Seconde vivante dans le même dossier.
    assert_eq!(
        inserer(&b, dossier, cab, dossier.uuid(), vec![7u8; 32], admin).await,
        Err(Some("23505".to_owned()))
    );
    // Empreinte trop courte.
    assert_eq!(
        inserer(&b, autre, cab, autre.uuid(), vec![7u8; 31], admin).await,
        Err(Some("23514".to_owned()))
    );
    // Cabinet hors du contexte : refusé par la RLS (`WITH CHECK`).
    assert_eq!(
        inserer(
            &b,
            dossier,
            Uuid::new_v4(),
            dossier.uuid(),
            vec![9u8; 32],
            admin
        )
        .await,
        Err(Some("42501".to_owned()))
    );
    // Dossier du contexte, mais pas celui de la ligne : RLS.
    let mut tx = transaction(&b, dossier).await;
    let e = sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par) \
         VALUES ($1, $2, gen_random_uuid(), $3, now(), $4)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(autre.uuid())
    .bind(vec![5u8; 32])
    .bind(b.c.administrateur.uuid())
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    drop(tx);

    // Lecture : seul le dossier du contexte ; sans contexte, rien.
    let mut tx = transaction(&b, autre).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM adresse_depot")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(n, 0);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM adresse_depot")
        .fetch_one(&b.env.application)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

async fn inserer(
    b: &Banc,
    contexte: IdDossier,
    cabinet: Uuid,
    dossier: Uuid,
    hache: Vec<u8>,
    par: Uuid,
) -> Result<(), Option<String>> {
    let mut tx = transaction(b, contexte).await;
    sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par) \
         VALUES ($1, $2, gen_random_uuid(), $3, now(), $4)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(hache)
    .bind(par)
    .execute(tx.connexion())
    .await
    .map(|_| ())
    .map_err(|e| code_sql(&e))
}

#[tokio::test]
async fn un_autre_cabinet_ne_voit_ni_ne_ferme_l_adresse() {
    let b = banc().await;
    appel(&b, Cas::Emettre, b.c.dossier, b.c.administrateur).await;
    let autre = creer_cabinet(&b.env.admin, "Autre cabinet").await;
    // Chemin de A, utilisateur de B : 404 (cabinet inconnu de lui), jamais 403.
    let r = appeler_route(
        &b.routeur,
        route(Cas::Revoquer),
        &chemin(&b, b.c.dossier, "/adresse"),
        Some(autre.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert!(!lignes(&b, b.c.dossier).await[0].revoquee);
    // Sous le contexte de B, l'adresse de A est invisible, et son identifiant n'agit sur rien.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(autre.cabinet, autre.dossier, autre.administrateur),
    )
    .await
    .unwrap();
    let touchees = sqlx::query("UPDATE adresse_depot SET revoquee_le = now(), revoquee_par = $1, motif_revocation = 'revoquee'")
        .bind(autre.administrateur.uuid())
        .execute(tx.connexion())
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(touchees, 0);
}

#[tokio::test]
async fn l_ia_et_le_portail_n_ont_aucun_droit_sur_les_adresses() {
    let env = env().await;
    for role in [ROLE_IA, ROLE_PORTAIL] {
        let pool = pool_sous_role(role).await;
        for droit in [
            "SELECT",
            "INSERT",
            "UPDATE",
            "DELETE",
            "TRUNCATE",
            "REFERENCES",
        ] {
            let a: bool =
                sqlx::query_scalar("SELECT has_table_privilege(current_user, 'adresse_depot', $1)")
                    .bind(droit)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert!(!a, "{role} a {droit} sur adresse_depot");
        }
        for droit in ["SELECT", "INSERT", "UPDATE"] {
            let a: bool = sqlx::query_scalar(
                "SELECT bool_or(has_column_privilege(current_user, 'adresse_depot', attname, $1)) \
                 FROM pg_attribute WHERE attrelid = 'adresse_depot'::regclass AND attnum > 0 \
                 AND NOT attisdropped",
            )
            .bind(droit)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert!(!a, "{role} a {droit} sur une colonne d'adresse_depot");
        }
    }
    // Le rôle applicatif, lui, ne lit pas l'empreinte au niveau de la colonne.
    let lit: bool = sqlx::query_scalar(
        "SELECT has_column_privilege(current_user, 'adresse_depot', 'jeton_hache', 'SELECT')",
    )
    .fetch_one(&env.application)
    .await
    .unwrap();
    assert!(!lit);
}
