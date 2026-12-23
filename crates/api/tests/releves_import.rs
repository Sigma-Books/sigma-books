//! Relevés importés, partie 2/2 (L3-22, PR 12b de `docs/lots/L3.md` ; ADR 0034 points 5, 7 et
//! 8) : import des lignes brutes **sans aucune écriture**, doublons (ligne ignorée et signalée,
//! fichier sans ligne nouvelle refusé, confirmation journalisée), soldes, concurrence, règles de
//! suggestion, compte d'attente, propositions **au brouillard seulement**, RLS et ajout seul.
//!
//! Fichiers **synthétiques** (`commun::releves`, `crates/formats/tests/releves/`) ; aucun numéro de
//! compte écrit ici : contrepartie et compte d'attente sont le sous-compte fixe du référentiel de
//! test.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use api::base::{ContexteTenant, IdDossier, IdUtilisateur, ouvrir_transaction};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc, code};
use commun::code_sql;
use commun::releves::{
    compte_contrepartie, corps_compte_attente, corps_profil, corps_regle, releve_annee,
};
use commun::serveur::{EN_TETE_UTILISATEUR, ORIGINE, Reponse, appeler, envoyer, lire};
use commun::{ROLE_IA, pool_sous_role};
use formats::releve::{ProfilBrut, ProfilReleve};
use serde_json::{Value, json};
use uuid::Uuid;

fn base(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/releves",
        b.c.cabinet, b.c.dossier
    )
}

async fn caisse(b: &Banc) -> Uuid {
    commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await
}

async fn deposer(b: &Banc, compte: Uuid, octets: &[u8]) -> String {
    let requete = Request::post(format!("{}/comptes/{compte}/depots", base(b)))
        .header("origin", ORIGINE)
        .header("sec-fetch-site", "same-origin")
        .header("x-sigma-csrf", "1")
        .header("content-type", "text/csv")
        .header(EN_TETE_UTILISATEUR, b.c.collaborateur.to_string())
        .body(Body::from(octets.to_vec()))
        .unwrap();
    let r = appeler(&b.routeur, requete).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()["id"].as_str().unwrap().to_owned()
}

async fn creer_profil(b: &Banc, corps: &str) -> String {
    let r = envoyer(
        &b.routeur,
        &format!("{}/profils", base(b)),
        Some(b.valideur),
        corps,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()["id"].as_str().unwrap().to_owned()
}

async fn importer(b: &Banc, u: IdUtilisateur, depot: &str, profil: &str, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/depots/{depot}/imports/{profil}", base(b)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn proposer(b: &Banc, u: IdUtilisateur, import: &str, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/imports/{import}/propositions", base(b)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn poster(b: &Banc, u: IdUtilisateur, chemin: &str, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}{chemin}", base(b)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn compter(b: &Banc, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {table} WHERE cabinet_id = $1"
    )))
    .bind(b.c.cabinet.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

/// Lignes du cabinet dans les tables que l'import et les propositions pourraient toucher.
async fn etat_de_la_base(b: &Banc) -> Vec<i64> {
    let mut v = Vec::new();
    for table in [
        "releve_import",
        "ligne_releve",
        "proposition_releve",
        "brouillon",
        "ecriture_validee",
        "audit_dossier",
    ] {
        v.push(compter(b, table).await);
    }
    v
}

/// Banc prêt : caisse, profil, dépôt du relevé de l'année `marque`. Rend (caisse, profil, dépôt).
async fn pret(b: &Banc, marque: &str) -> (Uuid, String, String) {
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let depot = deposer(b, compte, releve_annee(marque).as_bytes()).await;
    (compte, profil, depot)
}

async fn entrees_audit(b: &Banc, motif: &str) -> Vec<String> {
    let entrees: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    entrees.into_iter().filter(|e| e.contains(motif)).collect()
}

#[tokio::test]
async fn import_de_lignes_brutes_sans_aucune_ecriture() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "import").await;
    let (brouillons, ecritures) = (
        compter(b, "brouillon").await,
        compter(b, "ecriture_validee").await,
    );
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let annee = time::OffsetDateTime::now_utc().year();
    assert_eq!(i["import"]["lignes_lues"], 3);
    assert_eq!(i["import"]["lignes_importees"], 3);
    assert_eq!(i["import"]["lignes_ignorees"], 0);
    assert_eq!(i["import"]["compte_tresorerie"], compte.to_string());
    assert_eq!(i["import"]["source_soldes"], "lus");
    assert_eq!(i["import"]["solde_debut"], "0");
    assert_eq!(i["import"]["solde_fin"], "159845.5");
    assert_eq!(i["import"]["premiere_date"], format!("{annee}-12-02"));
    assert_eq!(i["import"]["statut_probant"], "importe_non_certifie");
    assert_eq!(i["nombre_alertes"], 1);
    assert_eq!(i["avertissements"], json!([]));
    // Relevé sans avis de virement : la réponse n'a aucun champ de mouvement provisoire.
    assert!(i.get("mouvements_provisoires").is_none(), "{i}");
    // Règle absolue 6 : aucune écriture, ni brouillon ni écriture validée.
    assert_eq!(compter(b, "brouillon").await, brouillons);
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);
    assert_eq!(compter(b, "ligne_releve").await, 3);

    // Lecture paginée des lignes (auditeur compris) : textes tels quels, jamais sans alerte.
    let id = i["import"]["id"].as_str().unwrap().to_owned();
    let page = lire(
        &b.routeur,
        &format!("{}/imports/{id}/lignes?limite=2", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(page.statut, StatusCode::OK, "{}", page.texte());
    let p = page.json();
    assert_eq!(p["lignes"].as_array().unwrap().len(), 2);
    assert_eq!(p["suivant"], 3);
    let frais = &p["lignes"][1];
    assert_eq!(frais["libelle"], "=FRAIS TENUE");
    assert_eq!(frais["montant"], "-2500");
    assert_eq!(
        frais["alertes"],
        json!([{"champ": "libelle", "code": "libelle_formule"}])
    );
    assert_eq!(frais["statut"], "a_proposer");
    assert_eq!(frais["rang"], 1);
    let suite = lire(
        &b.routeur,
        &format!("{}/imports/{id}/lignes?apres=3&limite=2", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(suite["lignes"].as_array().unwrap().len(), 1);
    assert_eq!(suite["suivant"], Value::Null);
    for p in ["?limite=0", "?limite=501", "?apres=-1", "?autre=1"] {
        let r = lire(
            &b.routeur,
            &format!("{}/imports/{id}/lignes{p}", base(b)),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{p}");
    }
    let liste = lire(
        &b.routeur,
        &format!("{}/imports?depot={depot}", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(liste["imports"][0]["id"], id.as_str());

    // Audit : identifiants, empreintes, nombres ; ni libellé, ni montant, ni solde.
    let traces = entrees_audit(b, "ressource=releve_import:").await;
    assert_eq!(traces.len(), 1);
    verifier_sans_valeur_metier(
        &traces[0],
        &["Versement", "FRAIS", "Virement"],
        &["150000", "-2500", "12345.5", "159845.5", "147500"],
    );

    // Refus de rôle (auditeur : 403, défense en profondeur relue en base).
    let r = importer(b, b.auditeur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn doublons_ignores_fichier_refuse_et_confirmation_journalisee() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "doublons").await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let premier = r.json()["import"]["id"].as_str().unwrap().to_owned();

    // Même fichier : refusé en bloc, renvoi à l'import précédent, rien n'est écrit.
    let avant = etat_de_la_base(b).await;
    let r = importer(b, b.valideur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_deja_importe");
    assert_eq!(r.json()["imports"], json!([premier]));
    assert_eq!(r.json()["lignes_deja_importees"], 3);
    assert_eq!(etat_de_la_base(b).await, avant);
    // Même fichier lu avec une autre version du profil : toujours refusé (couche 1).
    let v2 = envoyer(
        &b.routeur,
        &format!("{}/profils/{profil}/versions", base(b)),
        Some(b.valideur),
        &corps_profil("Banque v2"),
        None,
    )
    .await;
    assert_eq!(v2.statut, StatusCode::CREATED);
    let r = importer(b, b.valideur, &depot, &profil, "").await;
    assert_eq!(code(&r), "releve_deja_importe");

    // Un autre extrait qui recouvre le premier : lignes déjà importées ignorées et signalées
    // (OCA), lignes nouvelles importées.
    let annee = time::OffsetDateTime::now_utc().year();
    let recouvre = format!(
        "{}06/12/{annee};Remise chèque;5000,00;164845,50\r\n",
        releve_annee("doublons")
    );
    let depot2 = deposer(b, compte, recouvre.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot2, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    assert_eq!(i["import"]["lignes_importees"], 1);
    assert_eq!(i["import"]["lignes_ignorees"], 3);
    assert_eq!(i["ignorees"]["nombre"], 3);
    assert_eq!(i["ignorees"]["lignes"].as_array().unwrap().len(), 3);
    assert_eq!(
        i["avertissements"],
        json!([{"code": "lignes_deja_importees", "nombre": 3}])
    );
    assert_eq!(compter(b, "ligne_releve").await, 4);

    // Fichier différent dont toutes les lignes sont déjà importées : refusé (OCA `:36-40`).
    let depot3 = deposer(b, compte, format!("{recouvre}\r\n").as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot3, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["imports"], json!([]));

    // Confirmation d'une ligne jugée distincte : rang suivant, trace d'audit propre.
    let r = importer(
        b,
        b.c.collaborateur,
        &depot3,
        &profil,
        r#"{"confirmer":[3]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let c = r.json();
    assert_eq!(c["import"]["lignes_importees"], 0);
    assert_eq!(c["import"]["lignes_confirmees"], 1);
    assert_eq!(c["confirmees"][0]["rang"], 2);
    let confirmee = c["confirmees"][0]["ligne_releve"].as_str().unwrap();
    let (rang, drapeau): (i32, bool) =
        sqlx::query_as("SELECT rang, confirmee FROM ligne_releve WHERE id = $1")
            .bind(Uuid::parse_str(confirmee).unwrap())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!((rang, drapeau), (2, true));
    let traces = entrees_audit(b, "confirmation_doublon").await;
    assert_eq!(traces.len(), 1);
    assert!(traces[0].contains(confirmee), "{}", traces[0]);
    verifier_sans_valeur_metier(&traces[0], &["FRAIS"], &["-2500"]);

    // Confirmer une ligne qui n'est pas un doublon, ou absente du fichier : 422.
    let depot4 = deposer(
        b,
        compte,
        format!("{recouvre}07/12/{annee};Autre;1,00;164846,50\r\n").as_bytes(),
    )
    .await;
    for ligne in [6, 99] {
        let r = importer(
            b,
            b.c.collaborateur,
            &depot4,
            &profil,
            &format!(r#"{{"confirmer":[{ligne}]}}"#),
        )
        .await;
        assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
        assert_eq!(code(&r), "releve_confirmation_invalide");
    }
    let r = importer(
        b,
        b.c.collaborateur,
        &depot4,
        &profil,
        r#"{"confirmer":[2,2]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn soldes_bloquants_quand_connus_et_rupture_signalee() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "soldes").await;
    // Soldes déclarés incohérents : 422, rien n'est écrit.
    let avant = etat_de_la_base(b).await;
    let r = importer(
        b,
        b.c.collaborateur,
        &depot,
        &profil,
        r#"{"solde_debut":"0","solde_fin":"1"}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_soldes_incoherents");
    assert_eq!(etat_de_la_base(b).await, avant);
    for corps in [
        r#"{"solde_debut":"0"}"#,
        r#"{"solde_debut":"0","solde_fin":"1e3"}"#,
        r#"{"autre":1}"#,
    ] {
        let r = importer(b, b.c.collaborateur, &depot, &profil, corps).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps}");
    }
    // Soldes déclarés cohérents.
    let r = importer(
        b,
        b.c.collaborateur,
        &depot,
        &profil,
        r#"{"solde_debut":"0.00","solde_fin":"159845.50"}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["source_soldes"], "declares");

    // Soldes lus qui ne se suivent pas : 422 avec la ligne fautive.
    let annee = time::OffsetDateTime::now_utc().year();
    let faux = format!(
        "Date;Libellé;Montant;Solde\r\n08/12/{annee};A;10,00;10,00\r\n09/12/{annee};B;5,00;16,00\r\n"
    );
    let d = deposer(b, compte, faux.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &d, &profil, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(code(&r), "releve_soldes_incoherents");
    assert_eq!(r.json()["ligne"], 3);

    // Relevé suivant dont le solde de début ne suit pas le précédent : avertissement seulement.
    let suivant = format!("Date;Libellé;Montant;Solde\r\n10/12/{annee};C;100,00;200100,00\r\n");
    let d = deposer(b, compte, suivant.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &d, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let precedent = r.json()["avertissements"][0].clone();
    assert_eq!(precedent["code"], "releve_rupture_solde");
    // Soldes lus que les deux ordres suivent (155 puis −155), dates égales : sens indéterminable,
    // aucun solde retenu, avertissement (précision du 2026-11-29 de l'ADR 0034).
    let ambigu = format!(
        "Date;Libellé;Montant;Solde\r\n11/12/{annee};D;155,00;0,00\r\n11/12/{annee};E;-155,00;-155,00\r\n"
    );
    let d = deposer(b, compte, ambigu.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &d, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["source_soldes"], Value::Null);
    assert_eq!(
        r.json()["avertissements"],
        json!([{"code": "releve_soldes_ambigus"}])
    );
    // Ambiguïté tracée à l'audit : un booléen, aucune valeur du relevé.
    let traces = entrees_audit(b, "soldes_ambigus").await;
    assert_eq!(traces.len(), 1, "{traces:?}");
    verifier_sans_valeur_metier(&traces[0], &[], &["155", "-155"]);
    // Dates décroissantes : fichier inverse, soldes retenus (début 0, fin 0).
    let inverse = ambigu
        .replace("11/12/", "13/12/")
        .replacen("13/12/", "14/12/", 1);
    let d = deposer(b, compte, inverse.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &d, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["source_soldes"], "lus");
    assert_eq!(r.json()["import"]["solde_debut"], "0");
    assert_eq!(r.json()["import"]["solde_fin"], "0");
    // Sans colonne de solde ni soldes déclarés : aucun contrôle.
    let sans = corps_profil("Sans solde").replace(r#","solde":"Solde""#, "");
    let profil_sans = creer_profil(b, &sans).await;
    let d = deposer(b, compte, faux.replace("Solde", "Note").as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &d, &profil_sans, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["source_soldes"], Value::Null);
}

#[tokio::test]
async fn piece_ecartee_refusee_et_compte_archive_importable_et_proposable() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "archive").await;
    // Compte archivé : l'import est admis (il n'écrit aucune écriture).
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/tresorerie/comptes/{compte}/modification",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        r#"{"archive":true}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    // … la proposition de brouillon aussi (ADR 0034, amendement du 2026-12-08) : le brouillon
    // n'est qu'une proposition ; Odoo ne refuse un journal archivé qu'à la comptabilisation
    // (`account_move.py:5702-5706`, `_post`), Tryton jamais.
    assert_eq!(
        poster(b, b.valideur, "/compte-attente", &corps_compte_attente())
            .await
            .statut,
        StatusCode::CREATED
    );
    // Proposition sur un second relevé du compte archivé : la pièce du premier, sans brouillon
    // lié, reste écartable ci-dessous.
    let depot2 = deposer(b, compte, releve_annee("archive bis").as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot2, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import2 = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let brouillons = compter(b, "brouillon").await;
    let r = proposer(b, b.c.collaborateur, &import2, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert!(compter(b, "brouillon").await > brouillons);

    // Pièce écartée : ni import ni proposition.
    let piece: Uuid = sqlx::query_scalar("SELECT piece_id FROM depot_releve WHERE id = $1")
        .bind(Uuid::parse_str(&depot).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{piece}/ecart",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        r#"{"motif":"Mauvais relevé"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = importer(
        b,
        b.c.collaborateur,
        &depot,
        &profil,
        r#"{"confirmer":[2]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "piece_ecartee");
    // Compte désarchivé : la proposition est refusée, la pièce étant écartée.
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/tresorerie/comptes/{compte}/modification",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        r#"{"archive":false}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(code(&r), "piece_ecartee");
}

#[tokio::test]
async fn propositions_au_brouillard_seulement() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (_, profil, depot) = pret(b, "propositions").await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let piece: Uuid = sqlx::query_scalar("SELECT piece_id FROM depot_releve WHERE id = $1")
        .bind(Uuid::parse_str(&depot).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();

    // Règle « versement » ; les autres lignes vont au compte d'attente, d'abord non désigné.
    let r = poster(
        b,
        b.valideur,
        "/regles",
        &corps_regle("Versements", 10, Some("VERSEMENT")),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let regle = r.json()["id"].as_str().unwrap().to_owned();
    let avant = etat_de_la_base(b).await;
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_compte_attente_non_designe");
    assert_eq!(etat_de_la_base(b).await, avant);

    // Désignation : un compte collectif ou de trésorerie est refusé ; collaborateur : 403.
    let collectif = format!(
        r#"{{"compte":"{}"}}"#,
        commun::referentiel::comptes().collectif
    );
    let r = poster(b, b.valideur, "/compte-attente", &collectif).await;
    assert_eq!(code(&r), "releve_compte_attente_invalide");
    let r = poster(
        b,
        b.c.collaborateur,
        "/compte-attente",
        &corps_compte_attente(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["designe"]["version"], 1);
    assert_eq!(
        r.json()["suggestions"].as_array().unwrap().len(),
        2,
        "4711 et 4712 (données)"
    );
    let lu = lire(
        &b.routeur,
        &format!("{}/compte-attente", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(
        lu.json()["designe"]["compte"],
        commun::releves::compte_contrepartie()
    );

    // Propositions : deux brouillons (règle, attente) ; la ligne à décimales (échelle de la devise
    // de tenue dépassée, refus permanent) n'est pas sélectionnée par défaut. Aucune écriture
    // validée.
    let validees = compter(b, "ecriture_validee").await;
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let propositions = p["propositions"].as_array().unwrap();
    assert_eq!(propositions.len(), 2, "{p}");
    assert_eq!(propositions[0]["nature"], "regle");
    assert_eq!(propositions[0]["regle"], regle.as_str());
    assert_eq!(propositions[1]["nature"], "attente");
    assert_eq!(
        propositions[1]["alertes"],
        json!([{"champ": "libelle", "code": "libelle_formule"}])
    );
    assert_eq!(p["ignorees"], json!([]), "{p}");
    // Le libellé à formule repris dans le brouillon d'attente est rendu avec son alerte.
    assert_eq!(
        p["avertissements"],
        json!([{
            "ligne_releve": propositions[1]["ligne_releve"],
            "brouillon": propositions[1]["brouillon"],
            "champ": "libelle",
            "code": "libelle_formule"
        }])
    );
    assert_eq!(compter(b, "ecriture_validee").await, validees);
    // Chaque brouillon : journal et compte de la caisse, relevé en pièce principale.
    for prop in propositions {
        let id = prop["brouillon"].as_str().unwrap();
        let brouillon = lire(&b.routeur, &format!("{}/{id}", b.base()), Some(b.valideur)).await;
        assert_eq!(brouillon.statut, StatusCode::OK, "{}", brouillon.texte());
        let (principale,): (Uuid,) = sqlx::query_as(
            "SELECT piece_id FROM brouillon_piece WHERE brouillon_id = $1 AND role = 'principale'",
        )
        .bind(Uuid::parse_str(id).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        assert_eq!(principale, piece);
    }
    let attente = propositions[1]["brouillon"].as_str().unwrap().to_owned();
    // Lignes : statuts « proposee » et « a_justifier ».
    let lignes = lire(
        &b.routeur,
        &format!("{}/imports/{import}/lignes", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    let statuts: Vec<&str> = lignes["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["statut"].as_str().unwrap())
        .collect();
    assert_eq!(statuts, ["proposee", "a_justifier", "a_proposer"]);
    // Audit des propositions : identifiants seulement.
    for e in entrees_audit(b, "ressource=proposition_releve:").await {
        verifier_sans_valeur_metier(&e, &["Versement", "FRAIS"], &["150000", "2500"]);
    }

    // Second appel : rien à proposer (deux lignes en cours, la troisième vouée au refus).
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_aucune_proposition");
    assert_eq!(r.json()["ignorees"], json!([]));
    // Citée explicitement, la ligne à décimales est ignorée avec le code de la saisie.
    let virement = lignes["lignes"][2]["id"].as_str().unwrap();
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &format!(r#"{{"lignes":["{virement}"]}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert!(
        r.json()["ignorees"][0]["code"]
            .as_str()
            .unwrap()
            .contains("echelle"),
        "{}",
        r.texte()
    );
    // Un brouillon supprimé rend sa ligne de nouveau proposable.
    let version = lire(
        &b.routeur,
        &format!("{}/{attente}", b.base()),
        Some(b.valideur),
    )
    .await
    .json()["version"]
        .as_i64()
        .unwrap();
    let r = envoyer(
        &b.routeur,
        &format!("{}/{attente}/suppression", b.base()),
        Some(b.c.collaborateur),
        &format!(r#"{{"version":{version}}}"#),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let ligne = propositions[1]["ligne_releve"].as_str().unwrap();
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &format!(r#"{{"lignes":["{ligne}"]}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(compter(b, "proposition_releve").await, 3);
    // Ligne d'un autre import, ou liste invalide.
    for corps in [
        format!(r#"{{"lignes":["{}"]}}"#, Uuid::new_v4()),
        r#"{"lignes":[]}"#.to_owned(),
        format!(r#"{{"lignes":["{ligne}","{ligne}"]}}"#),
    ] {
        let r = proposer(b, b.c.collaborateur, &import, &corps).await;
        assert!(r.statut.is_client_error(), "{corps}");
        assert_ne!(r.statut, StatusCode::CREATED);
    }
}

#[tokio::test]
async fn regles_versionnees_en_ajout_seul() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let r = poster(
        b,
        b.valideur,
        "/regles",
        &corps_regle("Frais", 20, Some("frais")),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let v1 = r.json();
    let id = v1["id"].as_str().unwrap().to_owned();
    let r = poster(
        b,
        b.c.administrateur,
        "/regles",
        &corps_regle("Tout", 5, None),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED);
    // Désactiver = publier une version ; la version 1 ne change pas.
    let corps = corps_regle("Frais", 20, Some("frais"))
        .replace(r#""rang":20,"#, r#""rang":20,"actif":false,"#);
    let r = poster(b, b.valideur, &format!("/regles/{id}/versions"), &corps).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["version"], 2);
    assert_eq!(r.json()["actif"], false);
    let versions: Vec<(i32, bool)> =
        sqlx::query_as("SELECT version, actif FROM regle_releve WHERE id = $1 ORDER BY version")
            .bind(Uuid::parse_str(&id).unwrap())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(versions, [(1, true), (2, false)]);
    let liste = lire(&b.routeur, &format!("{}/regles", base(b)), Some(b.auditeur))
        .await
        .json();
    let noms: Vec<&str> = liste["regles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["nom"].as_str().unwrap())
        .collect();
    assert_eq!(noms, ["Tout", "Frais"], "ordre d'application");

    // Refus : rôle, expression trop complexe, bornes inversées, compte inconnu, champ inconnu.
    let r = poster(b, b.c.collaborateur, "/regles", &corps_regle("X", 1, None)).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let compte = commun::releves::compte_contrepartie();
    for (corps, attendu) in [
        (
            format!(
                r#"{{"nom":"X","rang":1,"regle":{{"libelle":{{"mode":"expression","valeur":"\\w{{1000}}\\w{{1000}}"}},"effet":{{"compte":"{compte}"}}}}}}"#
            ),
            "releve_regle_motif",
        ),
        (
            format!(
                r#"{{"nom":"X","rang":1,"regle":{{"montant_min":"5","montant_max":"1","effet":{{"compte":"{compte}"}}}}}}"#
            ),
            "releve_regle_invalide",
        ),
        (
            format!(
                r#"{{"nom":"X","rang":1,"regle":{{"compte_tresorerie":"{}","effet":{{"compte":"{compte}"}}}}}}"#,
                Uuid::new_v4()
            ),
            "releve_regle_invalide",
        ),
        (
            format!(r#"{{"nom":"X","rang":1,"regle":{{"effet":{{"compte":"{compte}-ZZ"}}}}}}"#),
            "validation_compte_inconnu",
        ),
        (
            format!(r#"{{"nom":"X","rang":0,"regle":{{"effet":{{"compte":"{compte}"}}}}}}"#),
            "releve_regle_invalide",
        ),
    ] {
        let r = poster(b, b.valideur, "/regles", &corps).await;
        assert_eq!(code(&r), attendu, "{corps} : {}", r.texte());
    }
    let r = poster(
        b,
        b.valideur,
        "/regles",
        &format!(r#"{{"nom":"X","rang":1,"regle":{{"formule":"amount","effet":{{"compte":"{compte}"}}}}}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn deux_imports_concurrents_du_meme_fichier() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (_, profil, depot) = pret(b, "concurrence").await;
    let (r1, r2) = tokio::join!(
        importer(b, b.c.collaborateur, &depot, &profil, ""),
        importer(b, b.valideur, &depot, &profil, ""),
    );
    let mut statuts = [r1.statut, r2.statut];
    statuts.sort();
    assert_eq!(statuts, [StatusCode::CREATED, StatusCode::CONFLICT]);
    assert_eq!(compter(b, "releve_import").await, 1);
    assert_eq!(compter(b, "ligne_releve").await, 3);
    // Seconde barrière : la clé UNIQUE (compte, empreinte, rang) refuse une ligne de même rang,
    // même insérée hors de l'API par le rôle applicatif (sans le verrou du compteur).
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
    let e = sqlx::query(
        "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id, \
         ligne, date, libelle, montant, brut, empreinte, rang, confirmee) \
         SELECT cabinet_id, dossier_id, gen_random_uuid(), import_id, compte_tresorerie_id, \
         ligne + 100, date, libelle, montant, brut, empreinte, rang, false FROM ligne_releve \
         WHERE cabinet_id = $1 LIMIT 1",
    )
    .bind(b.c.cabinet.uuid())
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23505"), "{e}");
}

/// Attend qu'une requête soit bloquée par le processus `bloqueur` (`pg_blocking_pids`).
async fn attendre_bloquee(b: &Banc, bloqueur: i32) {
    for _ in 0..400 {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))",
        )
        .bind(bloqueur)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        if n > 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("aucune requête bloquée par {bloqueur}");
}

/// Appel en tâche de fond (la requête attendra un verrou).
fn en_fond(b: &Banc, chemin: String, u: IdUtilisateur) -> tokio::task::JoinHandle<Reponse> {
    let routeur = b.routeur.clone();
    tokio::spawn(async move { envoyer(&routeur, &chemin, Some(u), "", None).await })
}

#[tokio::test]
async fn ordre_des_verrous_de_la_proposition_sans_interblocage() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "verrous").await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        poster(b, b.valideur, "/compte-attente", &corps_compte_attente())
            .await
            .statut,
        StatusCode::CREATED
    );
    let piece: Uuid = sqlx::query_scalar("SELECT piece_id FROM depot_releve WHERE id = $1")
        .bind(Uuid::parse_str(&depot).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    // Clôture simulée de la période des lignes (rang 1, `FOR UPDATE`), tenue par une autre
    // transaction.
    let annee = time::OffsetDateTime::now_utc().year();
    let date = time::Date::from_calendar_date(annee, time::Month::December, 2).unwrap();
    let mut cloture = b.env.admin.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *cloture)
        .await
        .unwrap();
    sqlx::query(
        "SELECT id FROM periode WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND debut <= $3 AND fin >= $3 FOR UPDATE",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(date)
    .execute(&mut *cloture)
    .await
    .unwrap();
    let appel = en_fond(
        b,
        format!("{}/imports/{import}/propositions", base(b)),
        b.c.collaborateur,
    );
    attendre_bloquee(b, pid).await;
    // La proposition attend au rang 1 sans tenir les rangs 3, 4 et 8 : une rupture de pointage
    // (rang 1 puis 8) ou un archivage ne peut pas l'interbloquer.
    let mut autre = b.env.admin.begin().await.unwrap();
    for (requete, id) in [
        (
            "SELECT 1 FROM compteur_pointage WHERE compte_tresorerie_id = $1 FOR UPDATE NOWAIT",
            compte,
        ),
        (
            "SELECT 1 FROM compte_tresorerie WHERE id = $1 FOR UPDATE NOWAIT",
            compte,
        ),
        ("SELECT 1 FROM piece WHERE id = $1 FOR UPDATE NOWAIT", piece),
    ] {
        sqlx::query(requete)
            .bind(id)
            .execute(&mut *autre)
            .await
            .unwrap_or_else(|e| panic!("{requete} : {e}"));
    }
    autre.rollback().await.unwrap();
    cloture.rollback().await.unwrap();
    let r = appel.await.unwrap();
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
}

#[tokio::test]
async fn ecart_et_archivage_concurrents_vus_sous_verrou() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "concurrents").await;
    let piece: Uuid = sqlx::query_scalar("SELECT piece_id FROM depot_releve WHERE id = $1")
        .bind(Uuid::parse_str(&depot).unwrap())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    // Un second dépôt importé, pour la proposition.
    let depot2 = deposer(b, compte, releve_annee("concurrents bis").as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot2, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        poster(b, b.valideur, "/compte-attente", &corps_compte_attente())
            .await
            .statut,
        StatusCode::CREATED
    );

    // Écart de la pièce en cours (non validé) : l'import attend le verrou de la pièce, puis voit
    // l'écart (409), sans rien écrire.
    let mut ecart = b.env.admin.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *ecart)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE piece SET ecartee_le = now(), ecartee_par = $2, motif_ecart = 'Erreur' \
         WHERE id = $1",
    )
    .bind(piece)
    .bind(b.c.administrateur.uuid())
    .execute(&mut *ecart)
    .await
    .unwrap();
    let lignes = compter(b, "ligne_releve").await;
    let appel = en_fond(
        b,
        format!("{}/depots/{depot}/imports/{profil}", base(b)),
        b.c.collaborateur,
    );
    attendre_bloquee(b, pid).await;
    ecart.commit().await.unwrap();
    let r = appel.await.unwrap();
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "piece_ecartee");
    assert_eq!(compter(b, "ligne_releve").await, lignes);

    // Archivage du compte en cours : la proposition attend le verrou du compte (rang 3), puis
    // propose sur le compte archivé (amendement du 2026-12-08 de l'ADR 0034).
    let mut archivage = b.env.admin.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *archivage)
        .await
        .unwrap();
    sqlx::query("UPDATE compte_tresorerie SET archive = true WHERE id = $1")
        .bind(compte)
        .execute(&mut *archivage)
        .await
        .unwrap();
    let brouillons = compter(b, "brouillon").await;
    let appel = en_fond(
        b,
        format!("{}/imports/{import}/propositions", base(b)),
        b.c.collaborateur,
    );
    attendre_bloquee(b, pid).await;
    archivage.commit().await.unwrap();
    let r = appel.await.unwrap();
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert!(compter(b, "brouillon").await > brouillons);
}

#[tokio::test]
async fn cas_de_reference_des_fichiers_synthetiques_de_formats() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/releves");
    for nom in [
        "banque-utf8-bom",
        "banque-windows-1252",
        "carte-signe-inverse",
        "mobile-money",
    ] {
        let lire_fichier = |ext: &str| std::fs::read(racine.join(format!("{nom}.{ext}"))).unwrap();
        let csv = lire_fichier("csv");
        let toml = String::from_utf8(lire_fichier("toml")).unwrap();
        let attendu = String::from_utf8(lire_fichier("attendu")).unwrap();
        let montants: Vec<String> = attendu
            .lines()
            .filter_map(|l| l.strip_prefix("  montant "))
            .map(|m| {
                m.parse::<rust_decimal::Decimal>()
                    .unwrap()
                    .normalize()
                    .to_string()
            })
            .collect();
        let brut = ProfilBrut::from(ProfilReleve::depuis_toml(&toml).unwrap());
        let profil = creer_profil(b, &json!({"nom": nom, "profil": brut}).to_string()).await;
        let depot = deposer(b, compte, &csv).await;
        let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
        assert_eq!(r.statut, StatusCode::CREATED, "{nom} : {}", r.texte());
        let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
        let lignes = lire(
            &b.routeur,
            &format!("{}/imports/{import}/lignes?limite=500", base(b)),
            Some(b.c.collaborateur),
        )
        .await
        .json();
        let obtenus: Vec<String> = lignes["lignes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["montant"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(obtenus, montants, "{nom}");
        let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
        assert_eq!(code(&r), "releve_deja_importe", "{nom}");
    }
}

#[tokio::test]
async fn rls_ajout_seul_et_cles_composites() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "rls").await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    let import = Uuid::parse_str(r.json()["import"]["id"].as_str().unwrap()).unwrap();
    let ligne: Uuid =
        sqlx::query_scalar("SELECT id FROM ligne_releve WHERE import_id = $1 LIMIT 1")
            .bind(import)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();

    // Contexte d'un autre dossier du même cabinet : rien n'est visible.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.autre_dossier).await.unwrap();
    for table in [
        "releve_import",
        "ligne_releve",
        "regle_releve",
        "compte_role_dossier",
        "proposition_releve",
        "compteur_pointage",
    ] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(tx.connexion())
                .await
                .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    drop(tx);

    // Rôle applicatif au contexte du dossier : une ligne d'un autre dossier est refusée par
    // `WITH CHECK` (42501) ; mise à jour et suppression refusées (ajout seul : 42501).
    let autre = b.c.autre_dossier.uuid();
    let cas: Vec<String> = vec![
        format!(
            "INSERT INTO regle_releve (cabinet_id, dossier_id, id, version, rang, actif, nom, \
             definition, empreinte, cree_par, cree_le) VALUES ($1, '{autre}', gen_random_uuid(), \
             1, 1, true, 'x', '{{}}', sha256('x'), $2, now())"
        ),
        format!(
            "INSERT INTO compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id) \
             VALUES ($1, '{autre}', '{compte}')"
        ),
        format!(
            "INSERT INTO proposition_releve (cabinet_id, dossier_id, id, ligne_releve_id, \
             brouillon_id, nature, cree_par, cree_le) VALUES ($1, '{autre}', \
             gen_random_uuid(), '{ligne}', gen_random_uuid(), 'attente', $2, now())"
        ),
        "UPDATE ligne_releve SET libelle = 'x' WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM ligne_releve WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
        "UPDATE releve_import SET lignes_lues = 0 WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM releve_import WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
        "DELETE FROM compteur_pointage WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
        // Insertions croisées (`WITH CHECK`) : import, ligne et désignation d'un autre dossier.
        format!(
            "INSERT INTO releve_import (cabinet_id, dossier_id, id, compte_tresorerie_id, \
             depot_id, profil_id, profil_version, empreinte_fichier, rang, lignes_lues, \
             lignes_importees, lignes_ignorees, lignes_confirmees, importe_par, importe_le) \
             VALUES ($1, '{autre}', gen_random_uuid(), '{compte}', '{depot}', '{profil}', 1, \
             sha256('x'), 9, 1, 1, 0, 0, $2, now())"
        ),
        format!(
            "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, \
             compte_tresorerie_id, ligne, date, libelle, montant, brut, empreinte, rang, \
             confirmee) SELECT $1, '{autre}', gen_random_uuid(), import_id, \
             compte_tresorerie_id, 999, date, libelle, montant, brut, empreinte, 9, false \
             FROM ligne_releve WHERE id = '{ligne}' AND $2::uuid IS NOT NULL"
        ),
        format!(
            "INSERT INTO compte_role_dossier (cabinet_id, dossier_id, role, version, compte_id, \
             cree_par, cree_le) SELECT $1, '{autre}', 'attente_releve', 1, id, $2, now() \
             FROM compte WHERE cabinet_id = $1 LIMIT 1"
        ),
        // Ajout seul : ni UPDATE ni DELETE sur les règles, désignations et propositions.
        "UPDATE regle_releve SET actif = false WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM regle_releve WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
        "UPDATE compte_role_dossier SET version = 9 WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM compte_role_dossier WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "UPDATE proposition_releve SET nature = 'regle' WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM proposition_releve WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
    ];
    for requete in &cas {
        let mut tx = ouvrir_transaction(
            &b.env.application,
            ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
        )
        .await
        .unwrap();
        tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
        let q = sqlx::query(sqlx::AssertSqlSafe(requete.clone())).bind(b.c.cabinet.uuid());
        let q = if requete.contains("$2") {
            q.bind(b.c.administrateur.uuid())
        } else {
            q
        };
        let e = q.execute(tx.connexion()).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{requete} : {e}");
    }

    // Clés composites : une ligne de relevé ne cite pas un import d'un autre dossier, un import
    // pas le dépôt d'un autre compte ; la clé (compte, empreinte, rang) est unique.
    // Compte de trésorerie qui n'est pas celui du dépôt ni de l'import.
    let compte_autre = Uuid::new_v4();
    let essais = [
        (
            format!(
                "INSERT INTO releve_import (cabinet_id, dossier_id, id, compte_tresorerie_id, \
                 depot_id, profil_id, profil_version, empreinte_fichier, rang, lignes_lues, \
                 lignes_importees, lignes_ignorees, lignes_confirmees, importe_par, importe_le) \
                 VALUES ($1, $2, gen_random_uuid(), '{compte_autre}', '{depot}', '{profil}', 1, \
                 sha256('x'), 9, 1, 1, 0, 0, $3, now())"
            ),
            "23503",
        ),
        (
            format!(
                "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, \
                 compte_tresorerie_id, ligne, date, libelle, montant, brut, empreinte, rang, \
                 confirmee) SELECT $1, $2, gen_random_uuid(), import_id, compte_tresorerie_id, \
                 999, date, libelle, montant, brut, empreinte, rang, false FROM ligne_releve \
                 WHERE id = '{ligne}' AND $3::uuid IS NOT NULL"
            ),
            "23505",
        ),
        (
            format!(
                "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, \
                 compte_tresorerie_id, ligne, date, libelle, montant, brut, empreinte, rang, \
                 confirmee) SELECT $1, $2, gen_random_uuid(), import_id, '{compte_autre}', \
                 998, date, libelle, montant, brut, empreinte, 7, false FROM ligne_releve \
                 WHERE id = '{ligne}' AND $3::uuid IS NOT NULL"
            ),
            "23503",
        ),
    ];
    for (requete, sqlstate) in essais {
        let mut tx = ouvrir_transaction(
            &b.env.application,
            ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
        )
        .await
        .unwrap();
        tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
        let e = sqlx::query(sqlx::AssertSqlSafe(requete.clone()))
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(b.c.administrateur.uuid())
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(sqlstate), "{requete} : {e}");
    }
    // Le relevé de 12a reste lisible : la clé candidate ajoutée au dépôt ne change rien.
    let r = lire(
        &b.routeur,
        &format!("{}/depots/{depot}", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK);
}

/// Texte des lignes d'un relevé synthétique qu'aucune entrée d'audit ne doit contenir.
const TEXTES_DES_LIGNES: [&str; 4] = ["TEMOIN-UN", "TEMOIN-DEUX", "TEMOIN-TROIS", "REF-TEMOIN"];

/// Résidu R23 de la PR 19 (modèle de menaces) : le libellé d'un brouillon **proposé** depuis une
/// ligne de relevé entrait dans l'audit chaîné (traces de création, de modification et de
/// suppression du brouillard). L'audit ne cite plus que l'identifiant de la ligne de relevé
/// (ADR 0034 point 11 : ni libellé de relevé, F2.11). Test générique : après import, propositions,
/// modification d'un brouillon proposé et suppression d'un autre, **aucune** entrée d'audit du
/// dossier ne contient le libellé ni la référence d'une ligne importée.
#[tokio::test]
async fn aucune_entree_d_audit_ne_contient_le_texte_d_une_ligne_importee() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(
        b,
        r#"{"nom":"Avec référence","profil":{"encodage":"utf-8","delimiteur":";",
            "lignes_entete":1,"format_date":"%d/%m/%Y","separateur_decimal":",",
            "colonnes":{"date":"Date","libelle":"Libellé","reference":"Référence",
                        "montant":"Montant","solde":"Solde"}}}"#,
    )
    .await;
    let a = time::OffsetDateTime::now_utc().year();
    let contenu = format!(
        "Date;Libellé;Référence;Montant;Solde\r\n\
         02/12/{a};VIREMENT TEMOIN-UN;REF-TEMOIN-001;1000,00;1000,00\r\n\
         03/12/{a};RETRAIT TEMOIN-DEUX;REF-TEMOIN-002;-200,00;800,00\r\n\
         04/12/{a};REMISE TEMOIN-TROIS;REF-TEMOIN-003;300,00;1100,00\r\n"
    );
    let depot = deposer(b, compte, contenu.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    // Trois propositions vers le compte d'attente : libellés tirés des lignes.
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let brouillons: Vec<String> = r.json()["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["brouillon"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(brouillons.len(), 3);
    // Le brouillon porte bien le libellé de sa ligne (rien n'est retiré du brouillard).
    let lu = lire(
        &b.routeur,
        &format!("{}/{}", b.base(), brouillons[0]),
        Some(b.valideur),
    )
    .await
    .json();
    assert!(
        lu["libelle"].as_str().unwrap().contains("TEMOIN-UN"),
        "{lu}"
    );
    // Modification du libellé du premier : **retouché** à partir de celui de la ligne (il garde
    // son texte) ; il n'entre pas non plus dans l'audit.
    let lignes: Vec<Value> = lu["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| json!({"compte": l["compte"], "sens": l["sens"], "montant": l["montant"]}))
        .collect();
    let corps = json!({"version": lu["version"], "journal": lu["journal"], "date": lu["date"],
                       "libelle": "VIREMENT TEMOIN-UN - justifié", "lignes": lignes});
    let r = envoyer(
        &b.routeur,
        &format!("{}/{}/modification", b.base(), brouillons[0]),
        Some(b.c.collaborateur),
        &corps.to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Suppression du deuxième.
    let version = lire(
        &b.routeur,
        &format!("{}/{}", b.base(), brouillons[1]),
        Some(b.valideur),
    )
    .await
    .json()["version"]
        .clone();
    let r = envoyer(
        &b.routeur,
        &format!("{}/{}/suppression", b.base(), brouillons[1]),
        Some(b.c.collaborateur),
        &json!({ "version": version }).to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());

    let entrees: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    for e in &entrees {
        verifier_sans_valeur_metier(e, &TEXTES_DES_LIGNES, &[]);
    }
    // Les traces du brouillard citent la ligne de relevé dont le libellé provient.
    let lignes_releve: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM ligne_releve WHERE import_id = $1::uuid ORDER BY ligne")
            .bind(&import)
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    // Les traces du brouillard citent la ligne de relevé dont le brouillon est issu, avec la
    // donnée `libelle_reference` ; la modification du libellé reste tracée (champ présent).
    for (operation, brouillon, ligne) in [
        ("creation", &brouillons[0], lignes_releve[0]),
        ("modification", &brouillons[0], lignes_releve[0]),
        ("suppression", &brouillons[1], lignes_releve[1]),
    ] {
        let reference = format!("ligne_releve:{ligne}");
        assert!(
            entrees.iter().any(
                |e| e.contains(&format!("ressource=brouillon:{brouillon}\n"))
                    && e.contains(&format!("donnee=operation\nvaleur={operation}\n"))
                    && e.contains("donnee=libelle_reference\nvaleur=ligne_releve\n")
                    && e.contains("champ=libelle\n")
                    && e.contains(&reference)
            ),
            "{operation} : la trace ne cite pas la ligne de relevé"
        );
    }
}

/// Extrait qui recouvre le précédent (ADR 0034 point 7 ; OCA
/// `account_statement_import_file/wizard/account_statement_import.py:338`, Odoo
/// `account/models/account_bank_statement.py:228-240`) : le solde de début comparé au relevé
/// précédent est celui des lignes **nouvelles** (début du fichier plus les doublons de tête). Un
/// recouvrement partiel cohérent ne signale aucune rupture ; un recouvrement dont les soldes ne
/// suivent pas la signale ; sans recouvrement, rien ne change ; recouvrement total : 409.
#[tokio::test]
async fn un_extrait_qui_recouvre_le_precedent_se_compare_par_ses_lignes_nouvelles() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let a = time::OffsetDateTime::now_utc().year();
    let fichier = |lignes: &[(&str, &str, &str, &str)]| {
        let mut t = "Date;Libellé;Montant;Solde\r\n".to_owned();
        for (jour, libelle, montant, solde) in lignes {
            use std::fmt::Write as _;
            write!(t, "{jour}/12/{a};{libelle};{montant};{solde}\r\n").unwrap();
        }
        t
    };
    let profil = profil.as_str();
    let importer_fichier = |contenu: String| async move {
        let depot = deposer(b, compte, contenu.as_bytes()).await;
        importer(b, b.c.collaborateur, &depot, profil, "").await
    };
    let codes = |r: &Reponse| -> Vec<String> {
        r.json()["avertissements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["code"].as_str().unwrap().to_owned())
            .collect()
    };
    let r = importer_fichier(fichier(&[
        ("02", "Recette A1", "1000,00", "1000,00"),
        ("03", "Frais A2", "-200,00", "800,00"),
        ("04", "Recette A3", "300,00", "1100,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    // Recouvrement partiel cohérent, la première date du fichier étant la dernière du précédent :
    // une ligne ignorée, aucune rupture (avant la correction, le début du fichier, 800, était
    // comparé à la fin du précédent, 1 100 : avertissement à tort).
    let r = importer_fichier(fichier(&[
        ("04", "Recette A3", "300,00", "1100,00"),
        ("05", "Recette B1", "50,00", "1150,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_ignorees"], 1);
    assert_eq!(codes(&r), ["lignes_deja_importees"], "{}", r.texte());
    // Le relevé inscrit garde les soldes de son fichier.
    assert_eq!(r.json()["import"]["solde_debut"], "800");
    // Recouvrement de trois lignes dont les soldes ne suivent pas (décalés de 1 000) : la ligne
    // nouvelle se compare au relevé qui la précède : rupture (avant la correction, la première date
    // du fichier ne trouvait aucun relevé antérieur : rupture manquée).
    let r = importer_fichier(fichier(&[
        ("03", "Frais A2", "-200,00", "1800,00"),
        ("04", "Recette A3", "300,00", "2100,00"),
        ("05", "Recette B1", "50,00", "2150,00"),
        ("06", "Recette C1", "10,00", "2160,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_ignorees"], 3);
    assert_eq!(
        codes(&r),
        ["lignes_deja_importees", "releve_rupture_solde"],
        "{}",
        r.texte()
    );
    // Sans recouvrement, à la suite du précédent : aucune rupture.
    let r = importer_fichier(fichier(&[("07", "Recette D1", "5,00", "2165,00")])).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(codes(&r), Vec::<String>::new(), "{}", r.texte());
    // Recouvrement total (autre fichier, mêmes lignes) : rien de nouveau, 409.
    let r = importer_fichier(fichier(&[
        ("06", "Recette C1", "10,00", "2160,00"),
        ("07", "Recette D1", "5,00", "2165,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_deja_importe");
}

/// Garde de R23 : les routes qui créent un brouillon par `routes::brouillard::proposer` sont
/// exactement celles que les tests d'audit éprouvent. Issues d'un relevé (libellé jamais audité) :
/// propositions de relevé (`aucune_entree_d_audit_ne_contient_le_texte_d_une_ligne_importee`) et
/// de prélèvement (`prelevements.rs`, `le_libelle_d_un_brouillon_de_prelevement_n_entre_jamais_dans_l_audit`) ;
/// hors relevé : l'écart d'un arrêté de caisse (libellé de l'arrêté). Une nouvelle route qui
/// propose un brouillon fait échouer ce test tant qu'elle n'est pas classée ici et éprouvée.
#[test]
fn chaque_route_qui_propose_un_brouillon_est_classee_pour_l_audit() {
    fn parcourir(repertoire: &std::path::Path, appels: &mut Vec<(String, usize)>) {
        for entree in std::fs::read_dir(repertoire).unwrap() {
            let chemin = entree.unwrap().path();
            if chemin.is_dir() {
                parcourir(&chemin, appels);
            } else if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = std::fs::read_to_string(&chemin).unwrap();
                let n = texte.matches("brouillard::proposer(").count();
                if n > 0 {
                    let racine = format!("{}/src/", env!("CARGO_MANIFEST_DIR"));
                    let relatif = chemin.to_str().unwrap().replace(&racine, "");
                    appels.push((relatif, n));
                }
            }
        }
    }
    let mut appels = Vec::new();
    parcourir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut appels,
    );
    appels.sort();
    assert_eq!(
        appels,
        [
            ("serveur/routes/prelevements/propositions.rs".to_owned(), 1),
            ("serveur/routes/releves/propositions.rs".to_owned(), 1),
            ("serveur/routes/tresorerie.rs".to_owned(), 1),
        ]
    );
    // Les deux routes issues d'un relevé passent la ligne dont le brouillon est issu.
    for (fichier, attendu) in [
        ("serveur/routes/releves/propositions.rs", "&vec![l.id],"),
        (
            "serveur/routes/prelevements/propositions.rs",
            "let releve = vec![paiement.id];",
        ),
    ] {
        let texte =
            std::fs::read_to_string(format!("{}/src/{fichier}", env!("CARGO_MANIFEST_DIR")))
                .unwrap();
        assert!(texte.contains(attendu), "{fichier}");
    }
}

/// Suite de `un_extrait_qui_recouvre_le_precedent_se_compare_par_ses_lignes_nouvelles` : fichier
/// dans l'ordre **inverse** dont la tête chronologique recouvre le précédent (aucune rupture),
/// doublon **au milieu** (le début n'est pas déplacé : aucune rupture), vrai écart **sans
/// recouvrement** (rupture).
#[tokio::test]
async fn rupture_de_solde_ordre_inverse_doublon_au_milieu_et_vrai_ecart() {
    use std::fmt::Write as _;
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let profil = profil.as_str();
    let a = time::OffsetDateTime::now_utc().year();
    let fichier = |lignes: &[(&str, &str, &str, &str)]| {
        let mut t = "Date;Libellé;Montant;Solde\r\n".to_owned();
        for (jour, libelle, montant, solde) in lignes {
            write!(t, "{jour}/12/{a};{libelle};{montant};{solde}\r\n").unwrap();
        }
        t
    };
    let importer_fichier = |contenu: String| async move {
        let depot = deposer(b, compte, contenu.as_bytes()).await;
        importer(b, b.c.collaborateur, &depot, profil, "").await
    };
    let codes = |r: &Reponse| -> Vec<String> {
        r.json()["avertissements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["code"].as_str().unwrap().to_owned())
            .collect()
    };
    let r = importer_fichier(fichier(&[
        ("02", "Recette A1", "1000,00", "1000,00"),
        ("03", "Recette A2", "200,00", "1200,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    // Ordre inverse (dates décroissantes) : la plus ancienne ligne, en fin de fichier, est déjà
    // importée ; le début net est 1 200, fin du précédent : aucune rupture.
    let r = importer_fichier(fichier(&[
        ("05", "Recette B2", "30,00", "1280,00"),
        ("04", "Recette B1", "50,00", "1250,00"),
        ("03", "Recette A2", "200,00", "1200,00"),
    ]))
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_ignorees"], 1);
    assert_eq!(codes(&r), ["lignes_deja_importees"], "{}", r.texte());
    // Doublon au milieu (la ligne B1 du 04, déjà importée, entre deux lignes nouvelles) : le début
    // du fichier n'est pas déplacé ; il suit la fin du précédent : aucune rupture.
    let r = importer_fichier(fichier(&[
        ("06", "Recette C1", "10,00", "1290,00"),
        ("04", "Recette B1", "50,00", "1340,00"),
        ("07", "Recette C2", "5,00", "1345,00"),
    ]))
    .await;
    // Dates non monotones et soldes suivis dans l'ordre du fichier : chronologique (seul ordre
    // qui suit les soldes).
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_ignorees"], 1);
    assert_eq!(codes(&r), ["lignes_deja_importees"], "{}", r.texte());
    // Vrai écart sans recouvrement : début 2 345 contre 1 345 : rupture.
    let r = importer_fichier(fichier(&[("08", "Recette D1", "5,00", "2350,00")])).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(codes(&r), ["releve_rupture_solde"], "{}", r.texte());
}

// --- Confirmation du mouvement provisoire à l'import (L4, PR 12b-3 ; spec §9.3) -----------------------

/// Brouillon de trésorerie à écrire : une ligne sur la caisse `compte`, sa contrepartie sur le
/// sous-compte fixe, daté de décembre de l'année en cours.
struct Provisoire<'a> {
    dossier: IdDossier,
    compte: Uuid,
    sens: &'a str,
    montant: &'a str,
    jour: u8,
    /// Écrit sous le rôle `sigma_ia` (seul admis à poser l'origine `ia`), avec l'alerte
    /// `mouvement_provisoire` ; sinon brouillon humain de mêmes données.
    ia: bool,
    devise_tenue: &'a str,
    /// Deux lignes de banque identiques (la contrepartie vaut le double).
    deux_lignes_de_banque: bool,
}

fn provisoire<'a>(
    b: &Banc,
    compte: Uuid,
    sens: &'a str,
    montant: &'a str,
    jour: u8,
) -> Provisoire<'a> {
    Provisoire {
        dossier: b.c.dossier,
        compte,
        sens,
        montant,
        jour,
        ia: true,
        devise_tenue: "XOF",
        deux_lignes_de_banque: false,
    }
}

async fn ecrire(b: &Banc, p: Provisoire<'_>) -> Uuid {
    let annee = time::OffsetDateTime::now_utc().year();
    let (journal, numero): (Uuid, String) = sqlx::query_as(
        "SELECT t.journal_id, c.numero FROM compte_tresorerie t JOIN compte c \
           ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id AND c.id = t.compte_id \
         WHERE t.id = $1",
    )
    .bind(p.compte)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let id = Uuid::new_v4();
    let pool = if p.ia {
        pool_sous_role(ROLE_IA).await
    } else {
        b.env.admin.clone()
    };
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(b.c.cabinet.uuid().to_string())
    .bind(p.dossier.uuid().to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, libelle, \
                                cree_par, cree_le, modifie_par, modifie_le, devise_tenue, \
                                decimales_tenue, origine, confiance, alertes) \
         VALUES ($1, $2, $3, $4, $5::date, 'Avis de virement', $6, now(), $6, now(), $9, 0, \
                 $7, CASE WHEN $8 THEN 'faible' END, \
                 CASE WHEN $8 THEN ARRAY['mouvement_provisoire'] ELSE '{}' END)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(p.dossier.uuid())
    .bind(id)
    .bind(journal)
    .bind(format!("{annee}-12-{:02}", p.jour))
    .bind(b.c.administrateur.uuid())
    .bind(if p.ia { "ia" } else { "manuelle" })
    .bind(p.ia)
    .bind(p.devise_tenue)
    .execute(&mut *tx)
    .await
    .unwrap();
    let contre = if p.sens == "debit" { "credit" } else { "debit" };
    let (banque, contrepartie) = if p.deux_lignes_de_banque {
        let double = p.montant.parse::<i64>().unwrap() * 2;
        (vec![p.montant.to_owned(); 2], double.to_string())
    } else {
        (vec![p.montant.to_owned()], p.montant.to_owned())
    };
    let mut lignes: Vec<(String, &str, String)> = banque
        .into_iter()
        .map(|m| (numero.clone(), p.sens, m))
        .collect();
    lignes.push((compte_contrepartie(), contre, contrepartie));
    for (position, (compte_numero, sens, montant)) in lignes.into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO brouillon_ligne (cabinet_id, dossier_id, brouillon_id, position, \
                                          compte_numero, sens, montant) \
             VALUES ($1, $2, $3, $4, $5, $6, $7::numeric)",
        )
        .bind(b.c.cabinet.uuid())
        .bind(p.dossier.uuid())
        .bind(id)
        .bind(i16::try_from(position + 1).unwrap())
        .bind(compte_numero)
        .bind(sens)
        .bind(montant)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    id
}

async fn ligne_du_fichier(b: &Banc, import: &str, ligne: i32) -> String {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM ligne_releve WHERE import_id = $1 AND ligne = $2")
        .bind(Uuid::parse_str(import).unwrap())
        .bind(ligne)
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
        .to_string()
}

async fn suggestions(b: &Banc, compte: Uuid) -> Value {
    let r = lire(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/rapprochement/comptes/{compte}/suggestions",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

fn provisoires_de(suggestions: &Value, ligne: &str) -> Value {
    let l = suggestions["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["ligne"]["id"] == ligne)
        .expect("ligne suggérée");
    l.get("mouvements_provisoires")
        .cloned()
        .unwrap_or(Value::Null)
}

/// Fichier de relevé daté de décembre de l'année en cours : (jour, libellé, montant, solde).
fn fichier_de_decembre(lignes: &[(&str, &str, &str, &str)]) -> String {
    let annee = time::OffsetDateTime::now_utc().year();
    let corps: Vec<String> = lignes
        .iter()
        .map(|(jour, libelle, montant, solde)| {
            format!("{jour}/12/{annee};{libelle};{montant};{solde}\r\n")
        })
        .collect();
    format!("Date;Libellé;Montant;Solde\r\n{}", corps.concat())
}

/// Avis avant relevé, puis relevé : la ligne importée est signalée avec le brouillon candidat
/// (import et suggestions), la sélection par défaut des propositions ne crée **aucun** second
/// brouillon de trésorerie et rend la ligne dans `ignorees`, une ligne citée est proposée avec
/// l'avertissement ; rien n'est modifié sur le brouillon `ia` ; seuls comptent le compte, le sens,
/// le montant exact, l'origine `ia` et l'alerte.
#[tokio::test]
async fn un_mouvement_provisoire_est_signale_a_la_ligne_importee_sans_second_brouillon() {
    #![allow(clippy::many_single_char_names)]
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "provisoire").await;
    // Candidat : entrée de 150 000 (débit de la caisse) le 4 décembre, ligne du 2 (écart de 2 jours).
    let candidat = ecrire(b, provisoire(b, compte, "debit", "150000", 4)).await;
    // Ni candidats : mauvais sens, montant différent, brouillon humain de mêmes données.
    ecrire(b, provisoire(b, compte, "credit", "150000", 4)).await;
    ecrire(b, provisoire(b, compte, "debit", "150001", 4)).await;
    ecrire(
        b,
        Provisoire {
            ia: false,
            ..provisoire(b, compte, "debit", "150000", 4)
        },
    )
    .await;
    let avant: (i32, String, i64) = sqlx::query_as(
        "SELECT version, libelle, (SELECT count(*) FROM brouillon_ligne WHERE brouillon_id = $1) \
           FROM brouillon WHERE id = $1",
    )
    .bind(candidat)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let brouillons = compter(b, "brouillon").await;
    let ecritures = compter(b, "ecriture_validee").await;

    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    assert_eq!(
        i["mouvements_provisoires"],
        json!([{"ligne_releve": versement, "brouillon": candidat.to_string()}]),
        "{i}"
    );
    assert_eq!(
        i["avertissements"],
        json!([{"code": "mouvement_provisoire_candidat", "nombre": 1}])
    );
    // L'import n'écrit rien de comptable.
    assert_eq!(compter(b, "brouillon").await, brouillons);
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);

    // Suggestions de pointage : la même ligne porte le brouillon candidat, les autres rien.
    let s = suggestions(b, compte).await;
    assert_eq!(
        provisoires_de(&s, &versement),
        json!([candidat.to_string()]),
        "{s}"
    );
    let frais = ligne_du_fichier(b, &import, 3).await;
    assert_eq!(provisoires_de(&s, &frais), Value::Null);

    // Propositions par défaut : compte d'attente désigné ; la ligne décrite par l'avis n'est pas
    // proposée (aucun second brouillon de trésorerie) mais rendue dans `ignorees` avec son
    // brouillon candidat ; celle des frais est proposée (comportement inchangé).
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let lignes: Vec<&str> = p["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["ligne_releve"].as_str().unwrap())
        .collect();
    assert_eq!(lignes, [frais.as_str()], "{p}");
    let ecartee = p["ignorees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["ligne_releve"] == versement.as_str())
        .unwrap_or_else(|| panic!("{p}"));
    assert_eq!(ecartee["code"], "mouvement_provisoire_candidat");
    assert_eq!(
        ecartee["mouvements_provisoires"],
        json!([candidat.to_string()])
    );
    assert_eq!(compter(b, "brouillon").await, brouillons + 1);

    // Ligne citée par l'humain : proposée (on la force), avec l'avertissement et le brouillon
    // candidat ; le candidat lui-même n'est ni modifié ni supprimé (règle absolue 6).
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &json!({"lignes": [versement]}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let nouveau = p["propositions"][0]["brouillon"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(nouveau, candidat.to_string());
    assert_eq!(
        p["avertissements"],
        json!([{"ligne_releve": versement, "brouillon": nouveau, "champ": "mouvement_provisoire",
                "code": "candidat", "mouvement_provisoire": candidat.to_string()}]),
        "{p}"
    );
    let apres: (i32, String, i64) = sqlx::query_as(
        "SELECT version, libelle, (SELECT count(*) FROM brouillon_ligne WHERE brouillon_id = $1) \
           FROM brouillon WHERE id = $1",
    )
    .bind(candidat)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(apres, avant);
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);
}

/// Faux positifs : un loyer mensuel de même montant (un brouillon, deux lignes) et deux lignes
/// identiques pour un seul avis ne sont **pas** cachés : l'import les marque ambigus, la sélection
/// par défaut les rend dans `ignorees` (`mouvement_provisoire_ambigu`), l'humain en force une en la
/// citant. Un brouillon aux deux lignes de banque identiques ne sort qu'une fois.
#[tokio::test]
async fn un_appariement_ambigu_est_signale_et_se_force_en_citant_la_ligne() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    // Loyer répété : un avis (brouillon du 11) pour deux lignes de 150 000 (les 2 et 20).
    let loyer = ecrire(b, provisoire(b, compte, "debit", "150000", 11)).await;
    // Deux lignes identiques (7 000 le 3) pour un seul avis ; brouillon à deux lignes de banque.
    let avis = ecrire(
        b,
        Provisoire {
            deux_lignes_de_banque: true,
            ..provisoire(b, compte, "debit", "7000", 3)
        },
    )
    .await;
    let octets = fichier_de_decembre(&[
        ("02", "Loyer", "150000,00", "150000,00"),
        ("03", "Client", "7000,00", "157000,00"),
        ("03", "Client", "7000,00", "164000,00"),
        ("20", "Loyer", "150000,00", "314000,00"),
    ]);
    let depot = deposer(b, compte, octets.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let mut attendu = Vec::new();
    for (ligne, brouillon) in [(2, loyer), (3, avis), (4, avis), (5, loyer)] {
        attendu.push(json!({
            "ligne_releve": ligne_du_fichier(b, &import, ligne).await,
            "brouillon": brouillon.to_string(),
            "ambigu": true,
        }));
    }
    let mut vus = i["mouvements_provisoires"].as_array().unwrap().clone();
    // Un brouillon à deux lignes de banque identiques ne sort qu'une fois par ligne (4 paires).
    assert_eq!(vus.len(), 4, "{i}");
    let cle = |v: &Value| v["ligne_releve"].as_str().unwrap().to_owned();
    vus.sort_by_key(cle);
    attendu.sort_by_key(cle);
    assert_eq!(vus, attendu, "{i}");

    // Sélection par défaut : aucune ligne proposée, quatre lignes ignorées ambiguës (409 sans
    // proposition) ; rien n'est créé.
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let brouillons = compter(b, "brouillon").await;
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let ignorees = r.json()["ignorees"].as_array().unwrap().clone();
    assert_eq!(ignorees.len(), 4, "{ignorees:?}");
    assert!(
        ignorees
            .iter()
            .all(|x| x["code"] == "mouvement_provisoire_ambigu"
                && x["mouvements_provisoires"].as_array().unwrap().len() == 1)
    );
    assert_eq!(compter(b, "brouillon").await, brouillons);

    // L'humain tranche : il cite la ligne du 20 ; elle est proposée avec l'avertissement `ambigu`.
    let vingt = ligne_du_fichier(b, &import, 5).await;
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &json!({"lignes": [vingt]}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let a = &r.json()["avertissements"][0];
    assert_eq!(a["code"], "ambigu");
    assert_eq!(a["mouvement_provisoire"], loyer.to_string());
}

/// Même devise (absente : devise de tenue du brouillon) : une ligne lue en une autre devise n'est
/// pas décrite par un brouillon de devise de tenue ; la devise de tenue vient du brouillon, jamais
/// d'une constante (dossier d'un autre pays : `ZZD`).
#[tokio::test]
async fn la_devise_de_la_ligne_est_celle_du_brouillon() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "devise").await;
    let xof = ecrire(b, provisoire(b, compte, "debit", "150000", 4)).await;
    let zz = ecrire(
        b,
        Provisoire {
            devise_tenue: "ZZD",
            ..provisoire(b, compte, "debit", "150000", 5)
        },
    )
    .await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    let ligne = Uuid::parse_str(&versement).unwrap();
    // Devise lue absente : celle de tenue de chaque brouillon.
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &versement),
        json!([xof.to_string(), zz.to_string()])
    );
    for (devise, attendu) in [
        (Some("EUR"), Value::Null),
        (Some(" xof "), json!([xof.to_string()])),
        (Some("ZZD"), json!([zz.to_string()])),
    ] {
        sqlx::query("UPDATE ligne_releve SET devise = $2 WHERE id = $1")
            .bind(ligne)
            .bind(devise)
            .execute(&b.env.admin)
            .await
            .unwrap();
        assert_eq!(
            provisoires_de(&suggestions(b, compte).await, &versement),
            attendu,
            "{devise:?}"
        );
    }
}

/// La fenêtre de dates est le réglage du dossier (`rapprochement_fenetre_jours`), 30 jours à
/// défaut. Isolation : un brouillon candidat **dans l'autre dossier du même cabinet** (même compte,
/// même montant, même date) ne signale ni n'exclut rien ici.
#[tokio::test]
async fn la_fenetre_du_mouvement_provisoire_est_celle_du_dossier_et_l_autre_dossier_est_ignore() {
    #![allow(clippy::many_single_char_names)]
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "fenetre").await;
    // Autre dossier du même cabinet : même caisse, brouillon candidat identique (mêmes montant,
    // sens et date que la ligne du 2).
    commun::referentiel::doter(
        &b.env.application,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    let autre_compte = commun::tresorerie::doter(
        &b.env.admin,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    let autre = ecrire(
        b,
        Provisoire {
            dossier: b.c.autre_dossier,
            ..provisoire(b, autre_compte, "debit", "150000", 2)
        },
    )
    .await;
    let candidat = ecrire(b, provisoire(b, compte, "debit", "150000", 12)).await;
    // Réglage du dossier : 5 jours ; la ligne du 2 est à 10 jours du brouillon du 12 : hors fenêtre.
    sqlx::query(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, modifie_par, modifie_le, \
                                           rapprochement_fenetre_jours) \
         VALUES ($1, $2, $3, now(), 5)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    // Ni la fenêtre de 5 jours ni le brouillon de l'autre dossier ne signalent la ligne.
    assert!(i.get("mouvements_provisoires").is_none(), "{i}");
    assert_eq!(i["avertissements"], json!([]));
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &versement),
        Value::Null
    );
    // Sélection par défaut : la ligne du 2 n'est pas écartée par le brouillon de l'autre dossier
    // (elle est proposée, comportement inchangé).
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    assert!(
        p["propositions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["ligne_releve"] == versement.as_str()),
        "{p}"
    );
    assert_eq!(p["ignorees"], json!([]));

    // Fenêtre élargie à 10 jours : la ligne est décrite, par le seul brouillon de CE dossier.
    sqlx::query(
        "UPDATE parametre_ia_dossier SET rapprochement_fenetre_jours = 10 WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let s = suggestions(b, compte).await;
    assert_eq!(
        provisoires_de(&s, &versement),
        json!([candidat.to_string()]),
        "{autre}"
    );

    // Contexte de l'autre dossier : la ligne de celui-ci n'y est pas visible. Défense en profondeur :
    // la RLS suffit seule (le filtre de dossier du SQL est redondant et ne s'exerce pas sans affaiblir
    // la RLS) ; ce contrôle prouve l'effet des deux ensemble.
    let ligne = Uuid::parse_str(&versement).unwrap();
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.autre_dossier).await.unwrap();
    let vus =
        api::base::releves::import::mouvements_provisoires_candidats(&mut tx, &[ligne], 366, 100)
            .await
            .unwrap();
    assert_eq!(vus.len(), 0);
}

// --- Mouvement provisoire VALIDÉ (L4, PR 12b-4 ; spec §9.3) -----------------------------------------

/// Décembre de l'année en cours, au jour `jour`.
fn decembre(jour: u8) -> time::Date {
    time::Date::from_calendar_date(
        time::OffsetDateTime::now_utc().year(),
        time::Month::December,
        jour,
    )
    .unwrap()
}

/// Mouvement provisoire **déjà validé** : une écriture validée de caisse de `montant` (signé : positif
/// = entrée, débit de la caisse) au `jour` de décembre, et l'avis de virement (`mouvement_provisoire`)
/// dont elle est issue : `avis_virement.brouillon_id` porte son identifiant, comme à la validation
/// d'un brouillon (l'écriture reprend l'identifiant du brouillon). Super-utilisateur, sans l'API.
async fn avis_valide(b: &Banc, dossier: IdDossier, tiers: Uuid, montant: i64, jour: u8) -> Uuid {
    let ecriture = commun::rapprochement::ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        dossier,
        b.c.administrateur,
        montant,
        decembre(jour),
        "Avis de virement",
    )
    .await;
    avis_pour(b, dossier, tiers, ecriture, montant).await;
    ecriture
}

/// Avis de virement `mouvement_provisoire` dont le brouillon d'origine est `brouillon`.
async fn avis_pour(b: &Banc, dossier: IdDossier, tiers: Uuid, brouillon: Uuid, montant: i64) {
    let piece = commun::pieces::doter(&b.env.admin, b.c.cabinet, dossier, b.c.administrateur).await;
    let compte: Uuid = sqlx::query_scalar(
        "SELECT id FROM compte_tresorerie WHERE dossier_id = $1 ORDER BY cree_le LIMIT 1",
    )
    .bind(dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
         type_document, donnees, fournisseur, modele, prompt_nom, prompt_version, \
         schema_version, cree_le) VALUES ($1, $2, $3, 1, 'extraction', 'avis_virement', '{}', \
         'test', 'test', 'test', 1, 1, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO avis_virement (cabinet_id, dossier_id, piece_id, tentative, sens, date, \
         montant, devise, tiers_id, compte_tresorerie_id, suite, brouillon_id, cree_le) \
         VALUES ($1, $2, $3, 1, $4, now()::date, $5::numeric, \
                 (SELECT devise_tenue FROM dossier WHERE id = $2), $6, $7, \
                 'mouvement_provisoire', $8, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(if montant >= 0 { "recu" } else { "emis" })
    .bind(montant.abs().to_string())
    .bind(tiers)
    .bind(compte)
    .bind(brouillon)
    .execute(&b.env.admin)
    .await
    .unwrap();
}

/// Pointe la ligne de caisse (position 2) de `ecriture` avec la ligne de relevé `ligne`, sur
/// `montant` (super-utilisateur, sans l'API ; `rang` : rang d'opération du compte).
async fn pointer_avec(
    b: &Banc,
    compte: Uuid,
    ligne: &str,
    ecriture: Uuid,
    montant: i64,
    rang: i64,
) {
    let id = Uuid::new_v4();
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id, \
         dernier_rang) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (cabinet_id, dossier_id, compte_tresorerie_id) DO UPDATE SET dernier_rang = $4",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(compte)
    .bind(rang)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) VALUES ($1, $2, $3, $4, $5, $6, 'manuelle', $7, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(compte)
    .bind(rang)
    .bind(decembre(28))
    .bind(b.c.administrateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id, \
         ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, $6::numeric)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(compte)
    .bind(Uuid::parse_str(ligne).unwrap())
    .bind(montant.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id, \
         ecriture_id, position, montant) VALUES ($1, $2, $3, $4, $5, 2, $6::numeric)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(compte)
    .bind(ecriture)
    .bind(montant.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Contre-passe `ecriture` (super-utilisateur) : une écriture dont `origine_id` la cite.
async fn contre_passer(b: &Banc, ecriture: Uuid, montant: i64, jour: u8) {
    let cp = commun::rapprochement::ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        -montant,
        decembre(jour),
        "Contre-passation",
    )
    .await;
    sqlx::query("UPDATE ecriture_validee SET origine_id = $1 WHERE id = $2")
        .bind(ecriture)
        .bind(cp)
        .execute(&b.env.admin)
        .await
        .unwrap();
}

/// Avis puis **validation** puis relevé (cas nominal : le cabinet valide l'avis vite) : l'écriture
/// validée décrit la ligne comme le faisait le brouillon (PR 12b-3), rien d'autre n'est signalé ; la
/// sélection par défaut des propositions n'écrit **aucun** second brouillon de trésorerie ; une ligne
/// citée est proposée avec l'avertissement ; l'écriture validée n'est pas touchée (règles 5 et 6).
#[tokio::test]
async fn un_mouvement_provisoire_valide_est_signale_a_la_ligne_importee_sans_second_brouillon() {
    #![allow(clippy::many_single_char_names)]
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "valide").await;
    let candidat = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 4).await;
    // Ne décrivent pas la ligne : écriture validée de mêmes données SANS avis (c'est le pointage
    // de L3, pas ce chemin) ; avis validé de sens contraire ou de montant différent.
    commun::rapprochement::ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        150_000,
        decembre(4),
        "Sans avis",
    )
    .await;
    avis_valide(b, b.c.dossier, b.f.tiers, -150_000, 4).await;
    avis_valide(b, b.c.dossier, b.f.tiers, 150_001, 4).await;
    let ecritures = compter(b, "ecriture_validee").await;
    let brouillons = compter(b, "brouillon").await;
    let avant: (Vec<u8>, i32) = sqlx::query_as(
        "SELECT empreinte, (SELECT count(*)::int FROM ecriture_validee_ligne WHERE ecriture_id = $1) \
           FROM ecriture_validee WHERE id = $1",
    )
    .bind(candidat)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();

    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    assert_eq!(
        i["mouvements_provisoires"],
        json!([{"ligne_releve": versement, "brouillon": candidat.to_string(), "validee": true}]),
        "{i}"
    );
    assert_eq!(
        i["avertissements"],
        json!([{"code": "mouvement_provisoire_candidat", "nombre": 1}])
    );
    assert_eq!(compter(b, "brouillon").await, brouillons);
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);

    // Suggestions de pointage : la même ligne porte l'écriture validée candidate, les autres rien.
    let s = suggestions(b, compte).await;
    assert_eq!(
        provisoires_de(&s, &versement),
        json!([candidat.to_string()]),
        "{s}"
    );
    let frais = ligne_du_fichier(b, &import, 3).await;
    assert_eq!(provisoires_de(&s, &frais), Value::Null);

    // Propositions par défaut : la ligne est écartée (aucun second brouillon de trésorerie), celle
    // des frais est proposée (comportement inchangé).
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let lignes: Vec<&str> = p["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["ligne_releve"].as_str().unwrap())
        .collect();
    assert_eq!(lignes, [frais.as_str()], "{p}");
    let ecartee = p["ignorees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["ligne_releve"] == versement.as_str())
        .unwrap_or_else(|| panic!("{p}"));
    assert_eq!(ecartee["code"], "mouvement_provisoire_candidat");
    assert_eq!(
        ecartee["mouvements_provisoires"],
        json!([candidat.to_string()])
    );
    assert_eq!(compter(b, "brouillon").await, brouillons + 1);

    // Ligne citée : proposée (l'humain force), avec l'avertissement et l'écriture candidate.
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &json!({"lignes": [versement]}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let nouveau = p["propositions"][0]["brouillon"].as_str().unwrap();
    assert_eq!(
        p["avertissements"],
        json!([{"ligne_releve": versement, "brouillon": nouveau, "champ": "mouvement_provisoire",
                "code": "candidat", "mouvement_provisoire": candidat.to_string()}]),
        "{p}"
    );
    // Règle absolue 5 : l'écriture validée est intacte, aucun pointage ni lien n'a été créé.
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);
    let apres: (Vec<u8>, i32) = sqlx::query_as(
        "SELECT empreinte, (SELECT count(*)::int FROM ecriture_validee_ligne WHERE ecriture_id = $1) \
           FROM ecriture_validee WHERE id = $1",
    )
    .bind(candidat)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(apres, avant);
    assert_eq!(compter(b, "pointage").await, 0);
}

/// Écriture non candidate : **pointée avec une autre ligne** (elle a déjà son mouvement de relevé :
/// une nouvelle ligne de même montant est un autre mouvement) ou **contre-passée** (annulée : plus
/// de mouvement de trésorerie). Pointée avec **cette** ligne, elle la décrit toujours : la ligne est
/// déjà confirmée et la sélection par défaut ne lui proposera jamais de seconde écriture.
#[tokio::test]
async fn une_ecriture_pointee_ailleurs_ou_contre_passee_ne_decrit_pas_la_ligne() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let candidat = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 4).await;
    let depot = deposer(
        b,
        compte,
        fichier_de_decembre(&[("02", "Versement", "150000,00", "150000,00")]).as_bytes(),
    )
    .await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let premiere = ligne_du_fichier(b, &import, 2).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &premiere),
        json!([candidat.to_string()])
    );

    // Pointée avec cette ligne : elle la décrit toujours (déjà confirmée, jamais de seconde écriture).
    pointer_avec(b, compte, &premiere, candidat, 150_000, 1).await;
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let brouillons = compter(b, "brouillon").await;
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(
        r.json()["ignorees"][0]["code"],
        "mouvement_provisoire_candidat"
    );
    assert_eq!(compter(b, "brouillon").await, brouillons);

    // Autre ligne de même montant le 6 : l'écriture est pointée avec la première, elle ne décrit
    // pas la seconde (aucun avertissement, la ligne est proposée comme une ligne ordinaire).
    let depot2 = deposer(
        b,
        compte,
        fichier_de_decembre(&[("06", "Autre versement", "150000,00", "300000,00")]).as_bytes(),
    )
    .await;
    let r = importer(b, b.c.collaborateur, &depot2, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    assert!(i.get("mouvements_provisoires").is_none(), "{i}");
    let import2 = i["import"]["id"].as_str().unwrap().to_owned();
    let seconde = ligne_du_fichier(b, &import2, 2).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &seconde),
        Value::Null
    );
    let r = proposer(b, b.c.collaborateur, &import2, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["ignorees"], json!([]));

    // Contre-passée : plus de mouvement ; une écriture pointée nulle part mais annulée ne décrit rien.
    let annulee = avis_valide(b, b.c.dossier, b.f.tiers, 70_000, 9).await;
    let depot3 = deposer(
        b,
        compte,
        fichier_de_decembre(&[("10", "Encaissement", "70000,00", "370000,00")]).as_bytes(),
    )
    .await;
    let r = importer(b, b.c.collaborateur, &depot3, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import3 = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let encaissement = ligne_du_fichier(b, &import3, 2).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &encaissement),
        json!([annulee.to_string()])
    );
    contre_passer(b, annulee, 70_000, 11).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &encaissement),
        Value::Null
    );
}

/// Une rupture de pointage libère l'écriture : elle décrit de nouveau la ligne.
#[tokio::test]
async fn une_rupture_de_pointage_libere_l_ecriture_validee() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let candidat = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 4).await;
    let octets = fichier_de_decembre(&[
        ("02", "Versement", "150000,00", "150000,00"),
        ("05", "Versement", "150000,00", "300000,00"),
    ]);
    let depot = deposer(b, compte, octets.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let (a, c) = (
        ligne_du_fichier(b, &import, 2).await,
        ligne_du_fichier(b, &import, 3).await,
    );
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &a),
        json!([candidat.to_string()])
    );
    // L'écriture est pointée avec la seconde ligne : elle ne décrit plus la première.
    pointer_avec(b, compte, &c, candidat, 150_000, 1).await;
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &a),
        Value::Null
    );
    // Rupture du pointage : l'écriture est libre, elle décrit de nouveau la première ligne.
    sqlx::query(
        "INSERT INTO pointage_rupture (cabinet_id, dossier_id, id, pointage_id, \
         compte_tresorerie_id, rang, date_operation, motif, auteur, cree_le) \
         SELECT cabinet_id, dossier_id, gen_random_uuid(), id, compte_tresorerie_id, 2, \
                date_operation, 'erreur de pointage', auteur, now() FROM pointage \
          WHERE cabinet_id = $1 AND dossier_id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &a),
        json!([candidat.to_string()])
    );
}

/// Ambiguïté (loyer répété : une écriture, deux lignes) : signalée et rendue dans `ignorees`
/// (`mouvement_provisoire_ambigu`), jamais exclue en silence ; l'humain en force une en la citant.
#[tokio::test]
async fn un_appariement_ambigu_avec_une_ecriture_validee_est_signale() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let profil = creer_profil(b, &corps_profil("Banque")).await;
    let loyer = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 11).await;
    let octets = fichier_de_decembre(&[
        ("02", "Loyer", "150000,00", "150000,00"),
        ("20", "Loyer", "150000,00", "300000,00"),
    ]);
    let depot = deposer(b, compte, octets.as_bytes()).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let mut vus = i["mouvements_provisoires"].as_array().unwrap().clone();
    assert_eq!(vus.len(), 2, "{i}");
    vus.sort_by_key(|v| v["ligne_releve"].as_str().unwrap().to_owned());
    let mut attendu = Vec::new();
    for ligne in [2, 3] {
        attendu.push(json!({
            "ligne_releve": ligne_du_fichier(b, &import, ligne).await,
            "brouillon": loyer.to_string(),
            "validee": true,
            "ambigu": true,
        }));
    }
    attendu.sort_by_key(|v| v["ligne_releve"].as_str().unwrap().to_owned());
    assert_eq!(vus, attendu, "{i}");
    let r = poster(b, b.valideur, "/compte-attente", &corps_compte_attente()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(b, b.c.collaborateur, &import, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let ignorees = r.json()["ignorees"].as_array().unwrap().clone();
    assert_eq!(ignorees.len(), 2, "{ignorees:?}");
    assert!(
        ignorees
            .iter()
            .all(|x| x["code"] == "mouvement_provisoire_ambigu")
    );
    let vingt = ligne_du_fichier(b, &import, 3).await;
    let r = proposer(
        b,
        b.c.collaborateur,
        &import,
        &json!({"lignes": [vingt]}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let a = &r.json()["avertissements"][0];
    assert_eq!(a["code"], "ambigu");
    assert_eq!(a["mouvement_provisoire"], loyer.to_string());
}

/// Un brouillon et une écriture validée qui décrivent la même ligne sont deux candidats : ambigu.
/// Devise : celle du dossier (jamais une constante) ; dossier d'un autre pays (`ZZD`). Fenêtre :
/// le réglage du dossier. Isolation : l'avis validé d'un **autre dossier du même cabinet** (même
/// compte, même montant, même date) ne décrit rien ici.
#[tokio::test]
async fn devise_fenetre_et_autre_dossier_pour_une_ecriture_validee() {
    #![allow(clippy::many_single_char_names)]
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    // Dossier d'un autre pays : devise de tenue `ZZD`, posée avant toute écriture ou brouillon.
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query("SELECT set_config('sigma.dossier', $1, true)")
        .bind(b.c.dossier.uuid().to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE dossier SET devise_tenue = 'ZZD' WHERE id = $1")
        .bind(b.c.dossier.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (compte, profil, depot) = pret(b, "zzd").await;
    // Autre dossier du même cabinet, même compte (caisse), même avis validé.
    let autre_fixtures = commun::referentiel::doter(
        &b.env.application,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    commun::tresorerie::doter(
        &b.env.admin,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    let autre = avis_valide(b, b.c.autre_dossier, autre_fixtures.tiers, 150_000, 12).await;
    let candidat = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 12).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    let ligne = Uuid::parse_str(&versement).unwrap();
    // Le 2 est à 10 jours du 12 : décrite par la fenêtre par défaut (30), jamais par l'autre dossier.
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &versement),
        json!([candidat.to_string()]),
        "{autre}"
    );
    for (devise, attendu) in [
        (None, json!([candidat.to_string()])),
        (Some("XOF"), Value::Null),
        (Some("EUR"), Value::Null),
        (Some(" zzd "), json!([candidat.to_string()])),
    ] {
        sqlx::query("UPDATE ligne_releve SET devise = $2 WHERE id = $1")
            .bind(ligne)
            .bind(devise)
            .execute(&b.env.admin)
            .await
            .unwrap();
        assert_eq!(
            provisoires_de(&suggestions(b, compte).await, &versement),
            attendu,
            "{devise:?}"
        );
    }
    // Fenêtre du dossier réduite à 5 jours : la ligne du 2 (10 jours du 12) n'est plus décrite.
    sqlx::query("UPDATE ligne_releve SET devise = NULL WHERE id = $1")
        .bind(ligne)
        .execute(&b.env.admin)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, modifie_par, modifie_le, \
                                           rapprochement_fenetre_jours) \
         VALUES ($1, $2, $3, now(), 5)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        provisoires_de(&suggestions(b, compte).await, &versement),
        Value::Null
    );
    // Contexte de l'autre dossier : la ligne n'y est pas visible (la RLS suffit seule ; le filtre
    // SQL de dossier est une défense en profondeur redondante).
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.autre_dossier).await.unwrap();
    let vus =
        api::base::releves::import::mouvements_provisoires_candidats(&mut tx, &[ligne], 366, 100)
            .await
            .unwrap();
    assert_eq!(vus.len(), 0);
}

/// Un brouillon `ia` encore au brouillard et l'écriture validée d'un autre avis qui décrivent la même
/// ligne : deux candidats, donc ambigu ; le brouillon n'est pas `validee`, l'écriture l'est.
#[tokio::test]
async fn un_brouillon_et_une_ecriture_validee_sont_deux_candidats() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (compte, profil, depot) = pret(b, "deux").await;
    let brouillon = ecrire(b, provisoire(b, compte, "debit", "150000", 4)).await;
    let validee = avis_valide(b, b.c.dossier, b.f.tiers, 150_000, 5).await;
    let r = importer(b, b.c.collaborateur, &depot, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    let import = i["import"]["id"].as_str().unwrap().to_owned();
    let versement = ligne_du_fichier(b, &import, 2).await;
    let mut vus: Vec<(String, bool, bool)> = i["mouvements_provisoires"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["brouillon"].as_str().unwrap().to_owned(),
                v["validee"].as_bool().unwrap_or(false),
                v["ambigu"].as_bool().unwrap_or(false),
            )
        })
        .collect();
    vus.sort();
    let mut attendu = vec![
        (brouillon.to_string(), false, true),
        (validee.to_string(), true, true),
    ];
    attendu.sort();
    assert_eq!(vus, attendu, "{i} {versement}");
}
