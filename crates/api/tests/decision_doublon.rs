//! Décision humaine sur un doublon proposé (L4, PR 10b ; ADR 0040 point 3 ; spec §9.3 et §20 ;
//! règles absolues 5 et 6).
//!
//! Ce que le fichier prouve : une fusion joint l'autre pièce, en complémentaire, au brouillon de la
//! pièce conservée, sans rien supprimer ni écarter ; sur une écriture **validée**, le lien est
//! verrouillé (rien n'est modifié, la chaîne reste valide) ; `lien` et `distinct` ne modifient rien ;
//! une seule décision par proposition (la seconde de deux simultanées : 409, sans effet) ; un refus
//! (pièce écartée) n'écrit rien ; seuls l'administrateur, le valideur et le collaborateur décident ;
//! une proposition d'un autre dossier ou d'un autre cabinet donne le **même 404** que l'inexistante
//! (F3.5) ; le motif reste hors de l'audit ; droits des rôles sur les tables (ajout seul, l'IA n'en
//! a aucun sur les décisions, RLS). Aucune valeur de pays : rien ici ne dépend du paquet du pays.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use api::base::decision_doublon::paire_canonique;
use api::base::{ContexteTenant, ouvrir_transaction};
use axum::http::StatusCode;
use commun::banc::{Banc, banc, code};
use commun::pieces::doter;
use commun::serveur::{Reponse, envoyer, lire};
use commun::{ROLE_IA, creer_cabinet, pool_sous_role};
use serde_json::{Value, json};
use uuid::Uuid;

const MOTIF: &str = "Mêmes émetteur et numéro, deux formats du même document";

fn decision_url(b: &Banc, piece: Uuid) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{piece}/doublons/decision",
        b.c.cabinet, b.c.dossier
    )
}

fn liste_url(b: &Banc, piece: Uuid) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{piece}/doublons",
        b.c.cabinet, b.c.dossier
    )
}

/// Proposition de la couche `couche` entre deux pièces d'un dossier (écrite sous le rôle
/// d'administration : la proposition est celle du pipeline).
async fn proposer(
    b: &Banc,
    cabinet: Uuid,
    dossier: Uuid,
    x: Uuid,
    y: Uuid,
    couche: i16,
    proposition: &str,
) {
    let (a, z) = paire_canonique(x, y);
    sqlx::query(
        "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
         proposition, cree_le) VALUES ($1, $2, $3, $4, $5, 'logique_probable', $6, now())",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(a)
    .bind(z)
    .bind(couche)
    .bind(proposition)
    .execute(&b.env.admin)
    .await
    .unwrap();
}

fn corps(autre: Uuid, couche: i16, decision: &str, conservee: Option<Uuid>) -> String {
    json!({
        "autre": autre, "couche": couche, "decision": decision,
        "conservee": conservee, "motif": MOTIF,
    })
    .to_string()
}

async fn decider(b: &Banc, u: api::base::IdUtilisateur, piece: Uuid, corps: &str) -> Reponse {
    envoyer(&b.routeur, &decision_url(b, piece), Some(u), corps, None).await
}

async fn nombre(b: &Banc, table: &str) -> i64 {
    b.compter(table).await
}

/// Une pièce neuve du dossier du banc.
async fn piece(b: &Banc) -> Uuid {
    doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await
}

async fn liens(b: &Banc, brouillon: Uuid) -> Vec<(Uuid, String)> {
    sqlx::query_as(
        "SELECT piece_id, role FROM brouillon_piece WHERE brouillon_id = $1 ORDER BY role",
    )
    .bind(brouillon)
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

#[tokio::test]
async fn une_fusion_joint_l_autre_piece_au_brouillon_sans_rien_supprimer() {
    let b = banc().await;
    let (brouillon, version, conservee) = b.pret("Facture du fournisseur").await;
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    let pieces_avant = nombre(&b, "piece").await;

    // L'auditeur lit les propositions, ne décide pas.
    let l = lire(&b.routeur, &liste_url(&b, autre), Some(b.auditeur)).await;
    assert_eq!(l.statut, StatusCode::OK, "{}", l.texte());
    assert_eq!(l.json().as_array().unwrap().len(), 1);
    assert_eq!(l.json()[0]["autre"], conservee.to_string());
    assert_eq!(l.json()[0]["decision"], Value::Null);
    let c = corps(conservee, 2, "fusion", Some(conservee));
    assert_eq!(
        decider(&b, b.auditeur, autre, &c).await.statut,
        StatusCode::FORBIDDEN
    );
    assert_eq!(nombre(&b, "decision_doublon").await, 0);

    // Le collaborateur décide ; la paire peut être donnée dans l'un ou l'autre ordre.
    let r = decider(&b, b.c.collaborateur, autre, &c).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["effet"], "brouillon_lie");
    assert_eq!(r.json()["brouillons"][0], brouillon.to_string());
    assert_eq!(liens(&b, brouillon).await, {
        let mut v = vec![
            (autre, "complementaire".to_owned()),
            (conservee, "principale".to_owned()),
        ];
        v.sort_by(|x, y| x.1.cmp(&y.1));
        v
    });
    let apres: i32 = sqlx::query_scalar("SELECT version FROM brouillon WHERE id = $1")
        .bind(brouillon)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(apres, version + 1);
    // Rien n'est supprimé ni écarté.
    assert_eq!(nombre(&b, "piece").await, pieces_avant);
    let ecartees: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM piece WHERE dossier_id = $1 AND ecartee_le IS NOT NULL",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(ecartees, 0);
    // La décision est lisible, avec son auteur.
    let l = lire(
        &b.routeur,
        &liste_url(&b, conservee),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(l.json()[0]["decision"]["decision"], "fusion");
    assert_eq!(
        l.json()[0]["decision"]["decide_par"],
        b.c.collaborateur.uuid().to_string()
    );

    // Rejeu de la même décision (depuis l'autre pièce de la paire) : la réponse initiale, sans rien
    // écrire de plus.
    let rejeu = decider(
        &b,
        b.valideur,
        conservee,
        &corps(autre, 2, "fusion", Some(conservee)),
    )
    .await;
    assert_eq!(rejeu.statut, StatusCode::OK, "{}", rejeu.texte());
    assert_eq!(rejeu.json(), r.json());
    assert_eq!(nombre(&b, "decision_doublon").await, 1);
    assert_eq!(liens(&b, brouillon).await.len(), 2);
    // Une autre pièce conservée est une autre décision : refusée.
    let autrement = decider(
        &b,
        b.valideur,
        conservee,
        &corps(autre, 2, "fusion", Some(autre)),
    )
    .await;
    assert_eq!(autrement.statut, StatusCode::CONFLICT);
    assert_eq!(code(&autrement), "doublon_deja_decide");
    // Une seule décision : la seconde est refusée, sans effet.
    let encore = decider(
        &b,
        b.valideur,
        conservee,
        &corps(autre, 2, "distinct", None),
    )
    .await;
    assert_eq!(encore.statut, StatusCode::CONFLICT);
    assert_eq!(code(&encore), "doublon_deja_decide");
    assert_eq!(nombre(&b, "decision_doublon").await, 1);
    assert_eq!(liens(&b, brouillon).await.len(), 2);

    // L'audit : la décision et le lien du brouillon ; jamais le motif.
    let entrees: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let decision = entrees
        .iter()
        .find(|e| e.contains("action=DecideDoublon"))
        .expect("entrée de la décision");
    assert!(decision.contains("valeur=brouillon_lie"), "{decision}");
    assert!(
        decision.contains(&format!("ressource=piece:{autre}")),
        "{decision}"
    );
    assert!(
        entrees.iter().any(|e| e.contains("valeur=lien_piece")),
        "le lien du brouillon est journalisé"
    );
    assert!(entrees.iter().all(|e| !e.contains(MOTIF)));
}

#[tokio::test]
async fn deux_decisions_simultanees_une_seule_gagne() {
    let b = banc().await;
    let (brouillon, _, conservee) = b.pret("Facture").await;
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    let fusion = corps(autre, 2, "fusion", Some(conservee));
    let distinct = corps(autre, 2, "distinct", None);
    let (x, y) = tokio::join!(
        decider(&b, b.c.administrateur, conservee, &fusion),
        decider(&b, b.valideur, conservee, &distinct),
    );
    let mut statuts = [x.statut, y.statut];
    statuts.sort();
    assert_eq!(
        statuts,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} / {}",
        x.texte(),
        y.texte()
    );
    assert_eq!(nombre(&b, "decision_doublon").await, 1);
    // L'effet correspond à la seule décision retenue.
    let decision: String =
        sqlx::query_scalar("SELECT decision FROM decision_doublon WHERE dossier_id = $1")
            .bind(b.c.dossier.uuid())
            .fetch_optional(&b.env.admin)
            .await
            .unwrap()
            .expect("une décision");
    let attendu = if decision == "fusion" { 2 } else { 1 };
    assert_eq!(liens(&b, brouillon).await.len(), attendu);
}

#[tokio::test]
async fn le_rejeu_concurrent_de_la_meme_decision_rend_deux_reponses_identiques() {
    let b = banc().await;
    let (brouillon, _, conservee) = b.pret("Facture").await;
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    // La même décision, demandée depuis l'une puis l'autre pièce de la paire.
    let (c, inverse) = (
        corps(autre, 2, "fusion", Some(conservee)),
        corps(conservee, 2, "fusion", Some(conservee)),
    );
    let (x, y) = tokio::join!(
        decider(&b, b.c.administrateur, conservee, &c),
        decider(&b, b.valideur, autre, &inverse),
    );
    assert_eq!(x.statut, StatusCode::OK, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::OK, "{}", y.texte());
    // La même réponse, sauf l'instant et l'auteur qui ne figurent pas dans la réponse de décision.
    assert_eq!(x.json(), y.json());
    assert_eq!(nombre(&b, "decision_doublon").await, 1);
    // Un seul lien ajouté ; l'audit : une décision, un lien de brouillon, un rejeu tracé à part.
    let compte = |motif: &'static str| {
        let (env, dossier) = (b.env.admin.clone(), b.c.dossier.uuid());
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit_dossier WHERE dossier_id = $1 \
                 AND contenu LIKE '%action=DecideDoublon%' AND contenu LIKE $2",
            )
            .bind(dossier)
            .bind(motif)
            .fetch_one(&env)
            .await
            .unwrap()
        }
    };
    assert_eq!(liens(&b, brouillon).await.len(), 2);
    assert_eq!(compte("%valeur=lien_piece%").await, 1);
    assert_eq!(compte("%donnee=rejeu%").await, 1);
    assert_eq!(compte("%champ=decision%").await, 1);
}

#[tokio::test]
async fn sur_une_ecriture_validee_le_lien_est_verrouille_et_rien_ne_change() {
    let b = banc().await;
    let (brouillon, version, conservee) = b.pret("Facture validée").await;
    let v = b.valider(brouillon, version).await;
    assert_eq!(v.statut, StatusCode::OK, "{}", v.texte());
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    let chaine = b.chaine().await;
    let liens_valides = nombre(&b, "ecriture_validee_piece").await;

    let r = decider(
        &b,
        b.valideur,
        autre,
        &corps(conservee, 2, "fusion", Some(conservee)),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["effet"], "ecriture_validee");
    assert_eq!(r.json()["brouillons"].as_array().unwrap().len(), 0);
    // Règle 5 : l'écriture validée, ses liens et la chaîne sont intacts.
    assert_eq!(b.chaine().await, chaine);
    assert!(b.chaine_valide().await);
    assert_eq!(nombre(&b, "ecriture_validee_piece").await, liens_valides);
    assert_eq!(nombre(&b, "brouillon_piece").await, 0);
    // La relation se lit par la proposition et sa décision.
    let l = lire(&b.routeur, &liste_url(&b, autre), Some(b.c.administrateur)).await;
    assert_eq!(
        l.json()[0]["decision"]["piece_conservee"],
        conservee.to_string()
    );
}

#[tokio::test]
async fn lien_et_distinct_ne_modifient_rien_et_fusion_exige_une_proposition_de_fusion() {
    let b = banc().await;
    let (brouillon, _, conservee) = b.pret("Facture").await;
    let (x, y, z) = (piece(&b).await, piece(&b).await, piece(&b).await);
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        x,
        3,
        "lien",
    )
    .await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        y,
        2,
        "fusion",
    )
    .await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        z,
        2,
        "fusion",
    )
    .await;
    let admin = b.c.administrateur;

    // Fusion d'une paire proposée en lien : refusée (confirmer plus que la proposition).
    let r = decider(
        &b,
        admin,
        x,
        &corps(conservee, 3, "fusion", Some(conservee)),
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(nombre(&b, "decision_doublon").await, 0);
    // Lien et distinct : admis, sans effet sur le brouillon.
    let r = decider(&b, admin, x, &corps(conservee, 3, "lien", None)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["effet"], "aucun");
    let r = decider(&b, admin, y, &corps(conservee, 2, "distinct", None)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(liens(&b, brouillon).await.len(), 1);
    // `lien` sur une proposition de fusion est admis (moins que la proposition).
    let r = decider(&b, admin, z, &corps(conservee, 2, "lien", None)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre(&b, "decision_doublon").await, 3);
    assert_eq!(liens(&b, brouillon).await.len(), 1);

    // Formes refusées (400), sans rien écrire.
    let (u, v) = (piece(&b).await, Uuid::new_v4());
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        u,
        2,
        "fusion",
    )
    .await;
    let mauvais = [
        corps(u, 2, "fusion", None),      // fusion sans pièce conservée
        corps(u, 2, "fusion", Some(v)),   // conservée hors de la paire
        corps(u, 2, "distinct", Some(u)), // conservée hors fusion
        corps(u, 2, "supprimer", None),   // décision inconnue
        corps(u, 0, "distinct", None),    // couche hors des quatre
        corps(u, 5, "distinct", None),
        json!({"autre": u, "couche": 2, "decision": "distinct", "motif": "  "}).to_string(),
        json!({"autre": "x", "couche": 2, "decision": "distinct", "motif": "m"}).to_string(),
        json!({"autre": u, "couche": 2, "decision": "distinct", "motif": "m", "x": 1}).to_string(),
    ];
    for m in mauvais {
        let r = decider(&b, admin, conservee, &m).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{m} : {}", r.texte());
    }
    assert_eq!(nombre(&b, "decision_doublon").await, 3);
}

#[tokio::test]
async fn un_refus_de_l_effet_n_ecrit_aucune_decision() {
    let b = banc().await;
    let (brouillon, _, conservee) = b.pret("Facture").await;
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    // L'autre pièce est écartée (dépôt erroné) : elle ne se lie à aucun brouillon.
    let e = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{autre}/ecart",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        r#"{"motif":"Dépôt erroné"}"#,
        None,
    )
    .await;
    assert_eq!(e.statut, StatusCode::OK, "{}", e.texte());
    let r = decider(
        &b,
        b.c.administrateur,
        conservee,
        &corps(autre, 2, "fusion", Some(conservee)),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "piece_ecartee");
    // La transaction est annulée : ni décision, ni lien.
    assert_eq!(nombre(&b, "decision_doublon").await, 0);
    assert_eq!(liens(&b, brouillon).await.len(), 1);
    // Le même refus laisse la possibilité de décider autrement.
    let r = decider(
        &b,
        b.c.administrateur,
        conservee,
        &corps(autre, 2, "distinct", None),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

#[tokio::test]
async fn une_proposition_d_un_autre_dossier_ou_cabinet_est_un_404_uniforme() {
    let b = banc().await;
    let admin = b.c.administrateur;
    let (_, _, conservee) = b.pret("Facture").await;
    let local = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        local,
        2,
        "fusion",
    )
    .await;

    // Un autre dossier du même cabinet, puis un autre cabinet : chacun a sa paire proposée.
    let voisin = doter(&b.env.admin, b.c.cabinet, b.c.autre_dossier, admin).await;
    let voisin2 = doter(&b.env.admin, b.c.cabinet, b.c.autre_dossier, admin).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.autre_dossier.uuid(),
        voisin,
        voisin2,
        2,
        "fusion",
    )
    .await;
    let c2 = creer_cabinet(&b.env.admin, "Autre cabinet").await;
    let etranger = doter(&b.env.admin, c2.cabinet, c2.dossier, c2.administrateur).await;
    let etranger2 = doter(&b.env.admin, c2.cabinet, c2.dossier, c2.administrateur).await;
    proposer(
        &b,
        c2.cabinet.uuid(),
        c2.dossier.uuid(),
        etranger,
        etranger2,
        2,
        "fusion",
    )
    .await;

    // Le même signal pour : pièce inexistante, d'un autre dossier, d'un autre cabinet, paire sans
    // proposition (autre couche), proposition d'un autre dossier désignée avec une pièce locale.
    let cas = [
        corps(Uuid::new_v4(), 2, "distinct", None),
        corps(voisin, 2, "distinct", None),
        corps(etranger, 2, "distinct", None),
        corps(local, 3, "distinct", None),
        corps(voisin2, 2, "distinct", None),
    ];
    let mut reponses = Vec::new();
    for c in &cas {
        reponses.push(decider(&b, admin, conservee, c).await);
    }
    for r in &reponses {
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
        assert_eq!(r.corps, reponses[0].corps, "corps uniformes");
    }
    // La pièce du chemin d'un autre dossier ou cabinet : même 404, en lecture comme en décision.
    for p in [voisin, etranger, Uuid::new_v4()] {
        let l = lire(&b.routeur, &liste_url(&b, p), Some(admin)).await;
        assert_eq!(l.statut, StatusCode::NOT_FOUND);
        let d = decider(&b, admin, p, &corps(local, 2, "distinct", None)).await;
        assert_eq!(d.statut, StatusCode::NOT_FOUND);
        assert_eq!(d.corps, l.corps);
    }
    // Aucune décision n'a été écrite, et la liste d'une pièce ne montre que son dossier.
    assert_eq!(nombre(&b, "decision_doublon").await, 0);
    let l = lire(&b.routeur, &liste_url(&b, conservee), Some(admin)).await;
    assert_eq!(l.json().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn droits_des_roles_et_isolation_des_decisions() {
    let b = banc().await;
    let (_, _, conservee) = b.pret("Facture").await;
    let autre = piece(&b).await;
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    let r = decider(
        &b,
        b.c.administrateur,
        conservee,
        &corps(autre, 2, "distinct", None),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());

    // Rôle applicatif : ajout seul (ni UPDATE ni DELETE), proposition en lecture seule.
    for sql in [
        "UPDATE decision_doublon SET decision = 'lien'",
        "DELETE FROM decision_doublon",
        "DELETE FROM doublon_piece",
        "UPDATE doublon_piece SET motif = 'x'",
    ] {
        let e = sqlx::query(sql).execute(&b.env.application).await;
        assert_eq!(
            commun::code_sql(&e.unwrap_err()).as_deref(),
            Some("42501"),
            "{sql}"
        );
    }
    // `sigma_ia` : aucun droit sur les décisions (il propose, il ne décide pas).
    let ia = pool_sous_role(ROLE_IA).await;
    for sql in [
        "SELECT 1 FROM decision_doublon",
        "INSERT INTO decision_doublon (cabinet_id, dossier_id, piece_a, piece_b, couche, decision, \
         motif, decide_par, decide_le) VALUES (gen_random_uuid(), gen_random_uuid(), \
         gen_random_uuid(), gen_random_uuid(), 2, 'distinct', 'm', gen_random_uuid(), now())",
    ] {
        let e = sqlx::query(sql).execute(&ia).await;
        assert_eq!(
            commun::code_sql(&e.unwrap_err()).as_deref(),
            Some("42501"),
            "{sql}"
        );
    }
    // RLS : sous le contexte d'un autre dossier, la décision est invisible et ne s'écrit pas.
    let pool = &b.env.application;
    let ctx = ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(pool, ctx).await.unwrap();
    let vues: i64 = sqlx::query_scalar("SELECT count(*) FROM decision_doublon")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(vues, 0);
    let e = sqlx::query(
        "INSERT INTO decision_doublon (cabinet_id, dossier_id, piece_a, piece_b, couche, decision, \
         motif, decide_par, decide_le) SELECT cabinet_id, dossier_id, piece_a, piece_b, couche, \
         'lien', 'm', $1, now() FROM doublon_piece",
    )
    .bind(b.c.administrateur.uuid())
    .execute(tx.connexion())
    .await;
    // Aucune proposition visible sous ce contexte : rien à insérer.
    assert_eq!(e.unwrap().rows_affected(), 0);
    let _ = tx.annuler().await;

    // Contraintes : fusion sans pièce conservée, ou conservée hors de la paire, refusées par la base.
    let (a, z) = paire_canonique(conservee, autre);
    for (decision, conservee) in [
        ("fusion", None),
        ("fusion", Some(Uuid::new_v4())),
        ("lien", Some(a)),
    ] {
        let e = sqlx::query(
            "INSERT INTO decision_doublon (cabinet_id, dossier_id, piece_a, piece_b, couche, decision, \
             piece_conservee, motif, decide_par, decide_le) VALUES ($1, $2, $3, $4, 3, $5, $6, 'm', $7, now())",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(a)
        .bind(z)
        .bind(decision)
        .bind(conservee)
        .bind(b.c.administrateur.uuid())
        .execute(&b.env.admin)
        .await;
        // La couche 3 n'a pas de proposition : la clé étrangère refuse avant même la contrainte.
        assert!(e.is_err(), "{decision} {conservee:?}");
    }
}

#[tokio::test]
async fn une_fusion_sans_effet_est_refusee_et_n_enregistre_rien() {
    let b = banc().await;
    // La pièce conservée n'a ni brouillon ni écriture validée (proposition échouée, brouillon pas
    // encore là) : la fusion ne joindrait rien.
    let (conservee, autre) = (piece(&b).await, piece(&b).await);
    proposer(
        &b,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        conservee,
        autre,
        2,
        "fusion",
    )
    .await;
    let c = corps(autre, 2, "fusion", Some(conservee));
    let r = decider(&b, b.c.administrateur, conservee, &c).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "doublon_fusion_sans_effet");
    assert_eq!(nombre(&b, "decision_doublon").await, 0);
    // La décision n'est pas enregistrée : lien, distinct et une fusion ultérieure restent possibles.
    let l = decider(
        &b,
        b.c.administrateur,
        conservee,
        &corps(autre, 2, "lien", None),
    )
    .await;
    assert_eq!(l.statut, StatusCode::OK, "{}", l.texte());
    assert_eq!(l.json()["effet"], "aucun");
    // La base refuse aussi une fusion sans effet (CHECK), quel que soit l'appelant.
    let (a, z) = paire_canonique(conservee, autre);
    let e = sqlx::query(
        "INSERT INTO decision_doublon (cabinet_id, dossier_id, piece_a, piece_b, couche, decision, \
         piece_conservee, effet, motif, decide_par, decide_le) \
         VALUES ($1, $2, $3, $4, 2, 'fusion', $3, 'aucun', 'm', $5, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(a)
    .bind(z)
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await;
    assert!(e.is_err());
}

#[tokio::test]
async fn la_fusion_n_est_pas_transitive_et_une_piece_absorbee_ne_se_conserve_plus() {
    let b = banc().await;
    let (cab, dos) = (b.c.cabinet.uuid(), b.c.dossier.uuid());
    let (brouillon_a, _, a) = b.pret("Facture A").await;
    let (brouillon_c, _, c) = b.pret("Facture C").await;
    let bb = piece(&b).await;
    proposer(&b, cab, dos, a, bb, 2, "fusion").await;
    proposer(&b, cab, dos, bb, c, 2, "fusion").await;
    // A absorbe B.
    let r = decider(&b, b.c.administrateur, a, &corps(bb, 2, "fusion", Some(a))).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // B est absorbée : elle ne se conserve plus, rien n'est écrit.
    let r = decider(&b, b.c.administrateur, bb, &corps(c, 2, "fusion", Some(bb))).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "piece_deja_absorbee");
    assert_eq!(nombre(&b, "decision_doublon").await, 1);
    // C absorbe B : admis ; A et C ne sont jamais reliées (non transitive).
    let r = decider(&b, b.c.administrateur, bb, &corps(c, 2, "fusion", Some(c))).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let jointes_a: Vec<Uuid> = liens(&b, brouillon_a)
        .await
        .into_iter()
        .map(|l| l.0)
        .collect();
    let jointes_c: Vec<Uuid> = liens(&b, brouillon_c)
        .await
        .into_iter()
        .map(|l| l.0)
        .collect();
    assert!(jointes_a.contains(&bb) && !jointes_a.contains(&c));
    assert!(jointes_c.contains(&bb) && !jointes_c.contains(&a));
    let reliees: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM doublon_piece WHERE dossier_id = $1 AND piece_a = $2 AND piece_b = $3",
    )
    .bind(dos)
    .bind(paire_canonique(a, c).0)
    .bind(paire_canonique(a, c).1)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(reliees, 0);
}

/// Couche 4 (PR 10b-2) : un reçu proposé en **lien** à une facture d'achat. Aucun nouveau type de
/// décision : `lien` (le reçu est la preuve du règlement) et `distinct` sont admis, `fusion` est
/// refusée (une facture et un reçu ne sont pas le même document : « jamais deux achats » se tient
/// par le lien, pas par la fusion) ; aucune décision n'a d'effet sur les écritures ni les brouillons.
#[tokio::test]
async fn un_recu_propose_en_lien_se_decide_en_lien_ou_distinct_jamais_en_fusion() {
    let b = banc().await;
    let (brouillon, _, facture) = b.pret("Facture d'achat").await;
    let (recu_a, recu_b, recu_c) = (piece(&b).await, piece(&b).await, piece(&b).await);
    for recu in [recu_a, recu_b, recu_c] {
        let (a, z) = paire_canonique(facture, recu);
        sqlx::query(
            "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
             proposition, cree_le) VALUES ($1, $2, $3, $4, 4, 'recu_facture_achat', 'lien', now())",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(a)
        .bind(z)
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
    let admin = b.c.administrateur;
    // Le reçu voit sa proposition de couche 4, du côté du reçu comme de celui de la facture.
    let l = lire(&b.routeur, &liste_url(&b, recu_a), Some(b.auditeur)).await;
    assert_eq!(l.statut, StatusCode::OK, "{}", l.texte());
    assert_eq!(l.json().as_array().unwrap().len(), 1);
    assert_eq!(l.json()[0]["couche"], 4);
    assert_eq!(l.json()[0]["motif"], "recu_facture_achat");
    assert_eq!(l.json()[0]["proposition"], "lien");
    // Fusion : refusée, rien d'écrit.
    let r = decider(
        &b,
        admin,
        recu_a,
        &corps(facture, 4, "fusion", Some(facture)),
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(nombre(&b, "decision_doublon").await, 0);
    // Lien (reçu = preuve du règlement) et distinct : sans effet sur le brouillon de la facture.
    let r = decider(&b, admin, recu_a, &corps(facture, 4, "lien", None)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["effet"], "aucun");
    let r = decider(&b, admin, recu_b, &corps(facture, 4, "distinct", None)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre(&b, "decision_doublon").await, 2);
    assert_eq!(liens(&b, brouillon).await.len(), 1);
    // Une seule décision par proposition ; l'auditeur ne décide pas.
    let r = decider(&b, admin, recu_a, &corps(facture, 4, "distinct", None)).await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    let r = decider(&b, b.auditeur, recu_c, &corps(facture, 4, "lien", None)).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
}
