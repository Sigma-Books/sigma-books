//! Prélèvement de 0,5 % (CGI art. 220 ter) et taxe sur les transferts d'argent (art. 395 s.) par
//! l'API (L3-24, PR 14 de `docs/lots/L3.md` ; ADR 0034 point 10, décision B5) : paramétrage d'une
//! règle de suggestion, comptes désignés (refus clair tant qu'ils ne le sont pas), reconnaissance,
//! contrôle du calcul à la date de l'opération (version des paramètres fiscaux enregistrée),
//! propositions **au brouillard seulement**, lignes partagées avec les propositions de relevé,
//! audit sans valeur, RLS et ajout seul.
//!
//! Relevés **synthétiques** (montants et libellés inventés). Aucun numéro de compte écrit ici : les
//! comptes sont des sous-comptes du compte de base du référentiel de test ; aucun taux ni plafond
//! (paquet du pays, `crates/fiscal`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use api::base::{ContexteTenant, ouvrir_transaction};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc, banc_avec_horloge_et_registre, banc_avec_registre, code};
use commun::code_sql;
use commun::prelevements::corps_designation;
use commun::referentiel::comptes;
use commun::releves::{compte_contrepartie, corps_profil};
use commun::serveur::{EN_TETE_UTILISATEUR, HorlogeTest, ORIGINE, Reponse, appeler, envoyer, lire};
use serde_json::{Value, json};
use uuid::Uuid;

const MARCHAND: &str = "PRELEVEMENT_PAIEMENT_RECU";
const TTA: &str = "TAXE_TRANSFERT_ARGENT";

fn racine(b: &Banc) -> String {
    format!("/api/cabinets/{}/dossiers/{}", b.c.cabinet, b.c.dossier)
}

/// Relevé mobile money synthétique, daté de décembre de l'année en cours (dernière période de
/// l'exercice des dossiers de test) : deux paiements marchands, chacun suivi du prélèvement
/// retenu par l'opérateur, des frais, un versement sans règle.
fn releve_mobile(marque: &str) -> String {
    let a = time::OffsetDateTime::now_utc().year();
    format!(
        "Date;Libellé;Montant;Solde\r\n\
         10/12/{a};PAIEMENT MARCHAND client A {marque};12500,00;12500,00\r\n\
         10/12/{a};PRELEVEMENT client A;-62,00;12438,00\r\n\
         10/12/{a};FRAIS OPERATEUR;-100,00;12338,00\r\n\
         11/12/{a};PAIEMENT MARCHAND client B;10000,00;22338,00\r\n\
         11/12/{a};PRELEVEMENT client B;-50,00;22288,00\r\n\
         12/12/{a};Versement espèces;5000,00;27288,00\r\n"
    )
}

async fn poster(b: &Banc, u: api::base::IdUtilisateur, chemin: &str, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}{chemin}", racine(b)),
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

/// Sous-compte `<base>-<suffixe>` créé par l'API (ni collectif ni de trésorerie).
async fn sous_compte(b: &Banc, suffixe: &str) -> String {
    let numero = format!("{}-{suffixe}", comptes().base);
    let r = poster(
        b,
        b.c.administrateur,
        "/comptes",
        &format!(r#"{{"numero":"{numero}","intitule":"Compte {suffixe}","genre":"sous_compte"}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    numero
}

/// Relevé importé : caisse, profil, dépôt, import. Rend (import, identifiants des lignes dans
/// l'ordre du fichier).
async fn importer(b: &Banc, contenu: &str) -> (String, Vec<String>) {
    let caisse =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let r = poster(
        b,
        b.valideur,
        "/releves/profils",
        &corps_profil("Portefeuille"),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let profil = r.json()["id"].as_str().unwrap().to_owned();
    importer_sur(b, caisse, &profil, contenu).await
}

/// Second relevé importé sur la caisse et avec le profil donnés.
async fn importer_sur(
    b: &Banc,
    caisse: Uuid,
    profil: &str,
    contenu: &str,
) -> (String, Vec<String>) {
    let requete = Request::post(format!("{}/releves/comptes/{caisse}/depots", racine(b)))
        .header("origin", ORIGINE)
        .header("sec-fetch-site", "same-origin")
        .header("x-sigma-csrf", "1")
        .header("content-type", "text/csv")
        .header(EN_TETE_UTILISATEUR, b.c.collaborateur.to_string())
        .body(Body::from(contenu.as_bytes().to_vec()))
        .unwrap();
    let r = appeler(&b.routeur, requete).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let depot = r.json()["id"].as_str().unwrap().to_owned();
    let r = poster(
        b,
        b.c.collaborateur,
        &format!("/releves/depots/{depot}/imports/{profil}"),
        "",
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let import = r.json()["import"]["id"].as_str().unwrap().to_owned();
    let lignes = lire(
        &b.routeur,
        &format!("{}/releves/imports/{import}/lignes", racine(b)),
        Some(b.auditeur),
    )
    .await
    .json()["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap().to_owned())
        .collect();
    (import, lignes)
}

/// Règle de suggestion « paiement marchand » vers la contrepartie de test. Rend son identifiant.
async fn regle(b: &Banc) -> String {
    let r = poster(
        b,
        b.valideur,
        "/releves/regles",
        &format!(
            r#"{{"nom":"Paiements marchands","rang":1,"regle":{{"sens":"entree",
               "libelle":{{"mode":"contient","valeur":"paiement marchand"}},
               "effet":{{"compte":"{}","libelle":"Encaissement marchand"}}}}}}"#,
            compte_contrepartie()
        ),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()["id"].as_str().unwrap().to_owned()
}

async fn parametrer(b: &Banc, regle: &str, corps: &str) -> Reponse {
    poster(
        b,
        b.valideur,
        &format!("/prelevements/regles/{regle}"),
        corps,
    )
    .await
}

async fn proposer(b: &Banc, import: &str, corps: &str) -> Reponse {
    poster(
        b,
        b.c.collaborateur,
        &format!("/prelevements/imports/{import}/propositions"),
        corps,
    )
    .await
}

/// Lignes du brouillon `id` : (numéro de compte, sens, montant), par position.
async fn lignes_du_brouillon(b: &Banc, id: &str) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT compte_numero, sens, trim_scale(montant)::text FROM brouillon_ligne \
         WHERE brouillon_id = $1::uuid ORDER BY position",
    )
    .bind(id)
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

fn caisse() -> String {
    comptes().caisse.to_string()
}

#[tokio::test]
async fn paiements_reconnus_controles_et_proposes_au_brouillard() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (import, l) = importer(b, &releve_mobile("scenario")).await;
    let regle = regle(b).await;
    let charge = sous_compte(b, "CHG").await;
    let frais = sous_compte(b, "FRA").await;

    // Paramétrage : prélèvement sur paiements reçus, supporté par le dossier ; frais désignés.
    let r = parametrer(
        b,
        &regle,
        &format!(
            r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}}],
               "compte_frais":"{frais}"}}"#
        ),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["id"], regle);
    assert_eq!(r.json()["version"], 1);

    // Aperçu (auditeur) : les deux paiements sont reconnus, montants attendus à la date.
    let apercu = lire(
        &b.routeur,
        &format!("{}/prelevements/imports/{import}/reconnaissance", racine(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(apercu.statut, StatusCode::OK, "{}", apercu.texte());
    let a = apercu.json();
    let reconnues: Vec<bool> = a["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["reconnue"].as_bool().unwrap())
        .collect();
    assert_eq!(reconnues, [true, false, false, true, false, false]);
    let c = &a["lignes"][0]["controles"][0];
    assert_eq!(c["code"], MARCHAND);
    assert_eq!(c["version_parametres"], "sn-2025.2");
    assert_eq!(c["statut"], "calcule");
    assert_eq!(c["taux"], "0.5");
    // 12 500 × 0,5 % = 62,5 → 63 (la moitié s'éloigne de zéro).
    assert_eq!(c["attendu_avant_arrondi"], "62.5");
    assert_eq!(c["attendu"], "63");
    assert_eq!(c["a_valider"], true);
    assert_eq!(a["lignes"][3]["controles"][0]["attendu"], "50");

    let operations = json!({"operations": [
        {"paiement": l[0], "prelevements": [{"code": MARCHAND, "ligne": l[1]}], "frais": [l[2]]},
        {"paiement": l[3], "prelevements": [{"code": MARCHAND, "ligne": l[4]}]},
    ]})
    .to_string();

    // Compte du rôle non désigné : refus clair, rien n'est écrit.
    let avant = (
        compter(b, "brouillon").await,
        compter(b, "proposition_prelevement").await,
    );
    let r = proposer(b, &import, &operations).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "prelevement_compte_non_designe");
    assert_eq!(
        (
            compter(b, "brouillon").await,
            compter(b, "proposition_prelevement").await
        ),
        avant
    );

    // Désignation (collaborateur : refusée ; valideur : version 1).
    let corps = corps_designation("charge_prelevement", &charge);
    let r = poster(b, b.c.collaborateur, "/prelevements/comptes", &corps).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let r = poster(b, b.valideur, "/prelevements/comptes", &corps).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let roles = r.json()["roles"].clone();
    assert_eq!(roles[0]["role"], "charge_prelevement");
    assert_eq!(roles[0]["designe"]["compte"], charge);
    assert_eq!(roles[0]["suggestions"], json!([]));
    assert_eq!(roles[0]["a_confirmer_par"], "fiscaliste");
    assert_eq!(roles[1]["designe"], Value::Null);

    // Propositions : deux brouillons, aucune écriture validée.
    let validees = compter(b, "ecriture_validee").await;
    let r = proposer(b, &import, &operations).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    assert_eq!(p["propositions"].as_array().unwrap().len(), 2);
    assert_eq!(p["ignorees"], json!([]));
    assert_eq!(compter(b, "brouillon").await, avant.0 + 2);
    assert_eq!(compter(b, "ecriture_validee").await, validees);
    // Opération A : prélèvement lu 62 pour 63 attendu (écart signalé, jamais bloquant).
    let a = &p["propositions"][0];
    assert_eq!(a["version_parametres"], "sn-2025.2");
    let ca = &a["controles"][0];
    assert_eq!(
        (&ca["statut"], &ca["attendu"], &ca["lu"], &ca["ecart"]),
        (&json!("ecart"), &json!("63"), &json!("62"), &json!("-1"))
    );
    // Opération B : 10 000 × 0,5 % = 50, lu 50.
    assert_eq!(p["propositions"][1]["controles"][0]["statut"], "conforme");
    // Brouillon A : net reçu, paiement, prélèvement et frais, montants du relevé.
    let brouillon = a["brouillon"].as_str().unwrap();
    assert_eq!(
        lignes_du_brouillon(b, brouillon).await,
        vec![
            (caisse(), "debit".into(), "12338".into()),
            (compte_contrepartie(), "credit".into(), "12500".into()),
            (charge.clone(), "debit".into(), "62".into()),
            (frais.clone(), "debit".into(), "100".into()),
        ]
    );
    let (libelle, version): (String, Option<String>) =
        sqlx::query_as("SELECT libelle, version_parametres FROM brouillon WHERE id = $1::uuid")
            .bind(brouillon)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(
        (libelle.as_str(), version.as_deref()),
        ("Encaissement marchand", Some("sn-2025.2"))
    );
    // Le relevé est la pièce principale du brouillon.
    let pieces: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM brouillon_piece WHERE brouillon_id = $1::uuid AND role = 'principale'",
    )
    .bind(brouillon)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(pieces, 1);

    // Une ligne n'a qu'un brouillon en cours : second appel ignoré, le module des relevés voit
    // les lignes proposées.
    let r = proposer(b, &import, &operations).await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "prelevement_aucune_proposition");
    assert_eq!(r.json()["ignorees"][0]["code"], "deja_proposee");
    let r = poster(
        b,
        b.c.collaborateur,
        &format!("/releves/imports/{import}/propositions"),
        &json!({"lignes": [l[1]]}).to_string(),
    )
    .await;
    assert_eq!(code(&r), "releve_aucune_proposition");
    assert_eq!(r.json()["ignorees"][0]["code"], "deja_proposee");
    let vue = lire(
        &b.routeur,
        &format!("{}/releves/imports/{import}/lignes", racine(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    let statuts: Vec<&str> = vue["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["statut"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuts,
        [
            "proposee",
            "proposee",
            "proposee",
            "proposee",
            "proposee",
            "a_proposer"
        ]
    );

    // Liste (auditeur) : contrôles inscrits, état du brouillon.
    let liste = lire(
        &b.routeur,
        &format!("{}/prelevements/propositions?import={import}", racine(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(liste.statut, StatusCode::OK, "{}", liste.texte());
    let liste = liste.json();
    assert_eq!(liste["propositions"].as_array().unwrap().len(), 2);
    let ancienne = &liste["propositions"][1];
    assert_eq!(ancienne["etat"], "brouillon");
    assert_eq!(ancienne["lignes"].as_array().unwrap().len(), 3);
    assert_eq!(ancienne["controles"][0]["attendu_avant_arrondi"], "62.5");
    assert_eq!(ancienne["controles"][0]["lu"], "62");
    let page = lire(
        &b.routeur,
        &format!("{}/prelevements/propositions?limite=1", racine(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(page["propositions"].as_array().unwrap().len(), 1);
    let suite = lire(
        &b.routeur,
        &format!(
            "{}/prelevements/propositions?limite=1&apres={}",
            racine(b),
            page["suivant"].as_str().unwrap()
        ),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(suite["propositions"][0]["id"], ancienne["id"]);

    // Audit : identifiants, versions, statuts ; ni libellé ni montant.
    let entrees: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let propres: Vec<&String> = entrees
        .iter()
        .filter(|e| e.contains("proposition_prelevement") || e.contains("regle_prelevement"))
        .collect();
    assert_eq!(propres.len(), 3);
    for e in propres {
        verifier_sans_valeur_metier(
            e,
            &["PAIEMENT MARCHAND", "PRELEVEMENT client", "Encaissement"],
            &["12500", "12338", "62", "63", "100", "10000", "50", "9950"],
        );
    }
    assert!(
        entrees
            .iter()
            .any(|e| e.contains(&format!("{MARCHAND}:ecart")))
    );
}

#[tokio::test]
async fn sans_corps_les_paiements_reconnus_sont_proposes_seuls_et_les_refus_sont_dits() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (import, l) = importer(b, &releve_mobile("seuls")).await;
    let regle = regle(b).await;
    let charge = sous_compte(b, "CHG").await;
    let dette = sous_compte(b, "DET").await;
    let r = parametrer(
        b,
        &regle,
        &format!(
            r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}},
               {{"code":"{TTA}","role":"dette_collectee","exoneration":"{TTA}-3"}}]}}"#
        ),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    for (role, compte) in [("charge_prelevement", &charge), ("dette_collectee", &dette)] {
        let r = poster(
            b,
            b.valideur,
            "/prelevements/comptes",
            &corps_designation(role, compte),
        )
        .await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    }

    // Opérations refusées en bloc (422) : ligne citée deux fois ; 404 : ligne d'un autre import.
    let r = proposer(
        b,
        &import,
        &json!({"operations": [{"paiement": l[0], "frais": [l[0]]}]}).to_string(),
    )
    .await;
    assert_eq!(code(&r), "prelevement_operation_invalide");
    let r = proposer(
        b,
        &import,
        &json!({"operations": [{"paiement": Uuid::new_v4()}]}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);

    // Opérations ignorées, chacune avec son code ; rien n'est écrit.
    let brouillons = compter(b, "brouillon").await;
    let r = proposer(
        b,
        &import,
        &json!({"operations": [
            {"paiement": l[5]},
            {"paiement": l[0], "prelevements": [{"code": "AUTRE", "ligne": l[1]}]},
            {"paiement": l[3], "frais": [l[2]]},
        ]})
        .to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let ignorees = r.json();
    let codes: Vec<&str> = ignorees["ignorees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        [
            "non_reconnue",
            "code_hors_regle",
            "compte_frais_non_designe"
        ]
    );
    let r = proposer(
        b,
        &import,
        &json!({"operations": [
            {"paiement": l[0], "prelevements": [{"code": MARCHAND, "ligne": l[4]}]},
        ]})
        .to_string(),
    )
    .await;
    assert_eq!(r.json()["ignorees"][0]["code"], "dates_differentes");
    assert_eq!(compter(b, "brouillon").await, brouillons);

    // Sans corps : chaque paiement reconnu, seul ; prélèvement attendu non lu (écart), taxe
    // exonérée (virement bancaire, art. 397 3). Compte de trésorerie archivé : proposition admise
    // (ADR 0034, amendement du 2026-12-08).
    sqlx::query(
        "UPDATE compte_tresorerie SET archive = true WHERE cabinet_id = $1 AND dossier_id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let r = proposer(b, &import, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    let props = p["propositions"].as_array().unwrap();
    assert_eq!(props.len(), 2);
    let ctrl = &props[0]["controles"];
    assert_eq!(ctrl[0]["code"], MARCHAND);
    assert_eq!(
        (&ctrl[0]["statut"], &ctrl[0]["lu"], &ctrl[0]["ecart"]),
        (&json!("ecart"), &json!("0"), &json!("-63"))
    );
    assert_eq!(ctrl[1]["code"], TTA);
    assert_eq!(ctrl[1]["statut"], "exonere");
    assert_eq!(ctrl[1]["exoneration"]["retenue"], true);
    assert_eq!(
        lignes_du_brouillon(b, props[0]["brouillon"].as_str().unwrap()).await,
        vec![
            (caisse(), "debit".into(), "12500".into()),
            (compte_contrepartie(), "credit".into(), "12500".into()),
        ]
    );
    // Les lignes de prélèvement et de frais restent proposables par le module des relevés.
    let vue = lire(
        &b.routeur,
        &format!("{}/releves/imports/{import}/lignes", racine(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(vue["lignes"][1]["statut"], "a_proposer");
    assert_eq!(vue["lignes"][0]["statut"], "proposee");
}

#[tokio::test]
async fn parametrage_controle_versionne_et_desactivable() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (import, _) = importer(b, &releve_mobile("parametrage")).await;
    let regle = regle(b).await;

    // Refus de forme : code hors socle, en double, exonération d'un autre prélèvement ou
    // inconnue du pays, aucun prélèvement ; compte de frais collectif ou de trésorerie.
    for corps in [
        r#"{"prelevements":[{"code":"TVA","role":"charge_prelevement"}]}"#.to_owned(),
        format!(
            r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}},
               {{"code":"{MARCHAND}","role":"dette_collectee"}}]}}"#
        ),
        format!(
            r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement",
               "exoneration":"{TTA}-3"}}]}}"#
        ),
        format!(
            r#"{{"prelevements":[{{"code":"{TTA}","role":"charge_prelevement",
               "exoneration":"{TTA}-99"}}]}}"#
        ),
        r#"{"prelevements":[]}"#.to_owned(),
    ] {
        let r = parametrer(b, &regle, &corps).await;
        assert_eq!(code(&r), "prelevement_regle_invalide", "{corps}");
    }
    for compte in [comptes().collectif.to_string(), caisse()] {
        let r = parametrer(
            b,
            &regle,
            &format!(
                r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}}],
                   "compte_frais":"{compte}"}}"#
            ),
        )
        .await;
        assert_eq!(code(&r), "prelevement_compte_invalide", "{compte}");
        let r = poster(
            b,
            b.valideur,
            "/prelevements/comptes",
            &corps_designation("dette_collectee", &compte),
        )
        .await;
        assert_eq!(code(&r), "prelevement_compte_invalide", "{compte}");
    }
    // Règle inconnue : 404 ; collaborateur : 403.
    let r = parametrer(
        b,
        &Uuid::new_v4().to_string(),
        commun::prelevements::PARAMETRAGE,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    let r = poster(
        b,
        b.c.collaborateur,
        &format!("/prelevements/regles/{regle}"),
        commun::prelevements::PARAMETRAGE,
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);

    // Versions en ajout seul : publier, puis désactiver.
    let r = parametrer(b, &regle, commun::prelevements::PARAMETRAGE).await;
    assert_eq!(r.json()["version"], 1);
    let chemin = format!(
        "{}/prelevements/imports/{import}/reconnaissance?limite=1",
        racine(b)
    );
    let r = lire(&b.routeur, &chemin, Some(b.auditeur)).await.json();
    assert_eq!(
        (r["lignes"][0]["reconnue"].clone(), r["suivant"].clone()),
        (json!(true), json!(2))
    );
    let r = parametrer(
        b,
        &regle,
        &format!(
            r#"{{"actif":false,"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}}]}}"#
        ),
    )
    .await;
    assert_eq!(r.json()["version"], 2);
    assert_eq!(r.json()["actif"], false);
    let r = lire(&b.routeur, &chemin, Some(b.auditeur)).await.json();
    assert_eq!(r["lignes"][0]["reconnue"], json!(false));
    let versions: Vec<(i32, bool)> = sqlx::query_as(
        "SELECT version, actif FROM regle_prelevement WHERE regle_id = $1::uuid ORDER BY version",
    )
    .bind(&regle)
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(versions, [(1, true), (2, false)]);
    let liste = lire(
        &b.routeur,
        &format!("{}/prelevements/regles", racine(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(liste["parametrages"][0]["version"], 2);
    assert_eq!(
        liste["parametrages"][0]["parametrage"],
        json!({"prelevements": [{"code": MARCHAND, "role": "charge_prelevement",
                                  "exoneration": null}], "compte_frais": null})
    );
}

#[tokio::test]
async fn rls_ajout_seul_et_cles_composites() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (import, l) = importer(b, &releve_mobile("rls")).await;
    let regle = regle(b).await;
    let charge = sous_compte(b, "CHG").await;
    parametrer(b, &regle, commun::prelevements::PARAMETRAGE).await;
    poster(
        b,
        b.valideur,
        "/prelevements/comptes",
        &corps_designation("charge_prelevement", &charge),
    )
    .await;
    let r = proposer(
        b,
        &import,
        &json!({"operations": [{"paiement": l[0], "prelevements": [{"code": MARCHAND, "ligne": l[1]}]}]})
            .to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let proposition = r.json()["propositions"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Second relevé : ses lignes appartiennent à un autre import.
    let (caisse, profil): (Uuid, Uuid) = sqlx::query_as(
        "SELECT compte_tresorerie_id, profil_id FROM releve_import WHERE id = $1::uuid",
    )
    .bind(&import)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let (autre_import, autres) = importer_sur(
        b,
        caisse,
        &profil.to_string(),
        &releve_mobile("autre import"),
    )
    .await;

    // Contexte d'un autre dossier du même cabinet : rien n'est visible.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.autre_dossier).await.unwrap();
    for table in [
        "regle_prelevement",
        "proposition_prelevement",
        "proposition_prelevement_ligne",
        "proposition_prelevement_controle",
    ] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(tx.connexion())
                .await
                .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    drop(tx);

    // Rôle applicatif au contexte du dossier : insertion dans un autre dossier (`WITH CHECK`),
    // mise à jour et suppression (ajout seul) : 42501.
    let autre = b.c.autre_dossier.uuid();
    let cas: Vec<String> = vec![
        format!(
            "INSERT INTO regle_prelevement (cabinet_id, dossier_id, regle_id, version, actif, \
             definition, empreinte, cree_par, cree_le) VALUES ($1, '{autre}', '{regle}', 9, \
             true, '{{}}', sha256('x'), $2, now())"
        ),
        format!(
            "INSERT INTO proposition_prelevement_controle (cabinet_id, dossier_id, \
             proposition_id, code, statut, assiette, lu) VALUES ($1, '{autre}', \
             '{proposition}', 'X', 'ecart', 1, 1) RETURNING $2::uuid"
        ),
        "UPDATE regle_prelevement SET actif = false WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM regle_prelevement WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL".to_owned(),
        "UPDATE proposition_prelevement SET brouillon_id = gen_random_uuid() \
         WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM proposition_prelevement WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "UPDATE proposition_prelevement_ligne SET nature = 'frais', code = NULL \
         WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM proposition_prelevement_ligne WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "UPDATE proposition_prelevement_controle SET lu = 0 \
         WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
        "DELETE FROM proposition_prelevement_controle \
         WHERE cabinet_id = $1 AND $2::uuid IS NOT NULL"
            .to_owned(),
    ];
    for requete in &cas {
        let mut tx = ouvrir_transaction(
            &b.env.application,
            ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
        )
        .await
        .unwrap();
        tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
        let e = sqlx::query(sqlx::AssertSqlSafe(requete.clone()))
            .bind(b.c.cabinet.uuid())
            .bind(b.c.administrateur.uuid())
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{requete} : {e}");
    }

    // Clés composites : une ligne de proposition ne cite pas une ligne d'un autre import ; un
    // paramétrage ne cite pas une règle absente ; un seul paiement par proposition.
    let essais = [
        (
            format!(
                "INSERT INTO proposition_prelevement_ligne (cabinet_id, dossier_id, \
                 proposition_id, import_id, ligne_releve_id, nature) VALUES ($1, $2, \
                 '{proposition}', '{import}', '{}', 'frais') RETURNING $3::uuid",
                autres[0]
            ),
            "23503",
        ),
        (
            format!(
                "INSERT INTO proposition_prelevement_ligne (cabinet_id, dossier_id, \
                 proposition_id, import_id, ligne_releve_id, nature) VALUES ($1, $2, \
                 '{proposition}', '{autre_import}', '{}', 'frais') RETURNING $3::uuid",
                autres[0]
            ),
            "23503",
        ),
        (
            format!(
                "INSERT INTO proposition_prelevement_ligne (cabinet_id, dossier_id, \
                 proposition_id, import_id, ligne_releve_id, nature) VALUES ($1, $2, \
                 '{proposition}', '{import}', '{}', 'paiement') RETURNING $3::uuid",
                l[2]
            ),
            "23505",
        ),
        (
            "INSERT INTO regle_prelevement (cabinet_id, dossier_id, regle_id, version, \
             actif, definition, empreinte, cree_par, cree_le) VALUES ($1, $2, \
             gen_random_uuid(), 1, true, '{}', sha256('x'), $3, now())"
                .to_owned(),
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

    // Seconde barrière en base : une ligne dont la proposition a encore son brouillon ne
    // s'inscrit dans aucune autre proposition, de prélèvement ou de relevé (23505).
    for requete in [
        format!(
            "WITH p AS (INSERT INTO proposition_prelevement (cabinet_id, dossier_id, id, \
             import_id, brouillon_id, regle_id, regle_version, regle_prelevement_version, \
             cree_par, cree_le) VALUES ($1, $2, gen_random_uuid(), '{import}', \
             gen_random_uuid(), '{regle}', 1, 1, $3, now()) RETURNING id) \
             INSERT INTO proposition_prelevement_ligne (cabinet_id, dossier_id, proposition_id, \
             import_id, ligne_releve_id, nature) SELECT $1, $2, p.id, '{import}', '{}', \
             'paiement' FROM p",
            l[1]
        ),
        format!(
            "INSERT INTO proposition_releve (cabinet_id, dossier_id, id, ligne_releve_id, \
             brouillon_id, nature, cree_par, cree_le) VALUES ($1, $2, gen_random_uuid(), '{}', \
             gen_random_uuid(), 'attente', $3, now())",
            l[0]
        ),
    ] {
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
        assert_eq!(code_sql(&e).as_deref(), Some("23505"), "{requete} : {e}");
    }
    // Une ligne libre (jamais proposée) s'inscrit.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO proposition_releve (cabinet_id, dossier_id, id, ligne_releve_id, \
         brouillon_id, nature, cree_par, cree_le) VALUES ($1, $2, gen_random_uuid(), '{}', \
         gen_random_uuid(), 'attente', $3, now())",
        l[5]
    )))
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(b.c.administrateur.uuid())
    .execute(tx.connexion())
    .await
    .unwrap();
}

/// Registre du Sénégal et du paquet **factice** (`crates/fiscal/tests/fixtures/zz/2026.1`,
/// valeurs inventées : taxe de 1,25 %, plafond 1 500,50 CDF) rattaché au pays CD pour l'année en
/// cours. Aucune valeur n'est écrite ici : elles viennent du paquet de test.
fn registre_factice_cd(annee: i32) -> fiscal::Registre {
    let lire = |f: &str| {
        std::fs::read_to_string(format!(
            "{}/../fiscal/tests/fixtures/zz/2026.1/{f}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let texte = [
        "version.toml",
        "regimes-tva.toml",
        "motifs-exoneration.toml",
        "prelevements.toml",
    ]
    .map(lire)
    .join("\n")
    .replace("pays = \"ZZ\"", "pays = \"CD\"")
    .replace(
        "date_effet = \"2026-07-01\"",
        &format!("date_effet = \"{annee}-01-01\""),
    )
    .replace("fin = \"2026-12-31\"", &format!("fin = \"{annee}-12-31\""));
    let socle = fiscal::Socle::officiel().unwrap();
    let mut versions = fiscal::Registre::officiel()
        .unwrap()
        .versions_du_pays("SN")
        .to_vec();
    versions.push(
        fiscal::ParametresFiscaux::depuis_texte(&socle, fiscal::Portee::Pack, &texte).unwrap(),
    );
    fiscal::Registre::depuis_versions(socle, versions).unwrap()
}

#[tokio::test]
async fn un_autre_pays_s_applique_par_l_api_sans_toucher_au_code() {
    let annee = time::OffsetDateTime::now_utc().year();
    let banc_de_test = banc_avec_registre(registre_factice_cd(annee)).await;
    let b = &banc_de_test;
    // Dossier tenu en CDF à deux décimales (pack pays de `syscohada`), avant toute pièce.
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(b.c.cabinet.to_string())
    .bind(b.c.dossier.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE dossier SET pays = 'CD', devise_tenue = 'CDF', decimales_tenue = 2, \
         fuseau = 'Africa/Kinshasa' WHERE cabinet_id = $1 AND id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let contenu = format!(
        "Date;Libellé;Montant;Solde\r\n\
         10/12/{annee};PAIEMENT MARCHAND client C;-1234,56;-1234,56\r\n\
         10/12/{annee};TAXE TRANSFERT;-15,43;-1249,99\r\n\
         11/12/{annee};PAIEMENT MARCHAND client D;-200000,00;-201249,99\r\n\
         11/12/{annee};TAXE TRANSFERT;-1500,50;-202750,49\r\n"
    );
    let (import, l) = importer(b, &contenu).await;
    // Règle des sorties « paiement marchand » ; la taxe est supportée par le dossier.
    let r = poster(
        b,
        b.valideur,
        "/releves/regles",
        &format!(
            r#"{{"nom":"Transferts","rang":1,"regle":{{"sens":"sortie",
               "libelle":{{"mode":"contient","valeur":"paiement marchand"}},
               "effet":{{"compte":"{}"}}}}}}"#,
            compte_contrepartie()
        ),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let regle = r.json()["id"].as_str().unwrap().to_owned();
    let r = parametrer(
        b,
        &regle,
        &format!(r#"{{"prelevements":[{{"code":"{TTA}","role":"charge_prelevement"}}]}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let charge = sous_compte(b, "CHG").await;
    let r = poster(
        b,
        b.valideur,
        "/prelevements/comptes",
        &corps_designation("charge_prelevement", &charge),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(
        b,
        &import,
        &json!({"operations": [
            {"paiement": l[0], "prelevements": [{"code": TTA, "ligne": l[1]}]},
            {"paiement": l[2], "prelevements": [{"code": TTA, "ligne": l[3]}]},
        ]})
        .to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = r.json();
    // 1 234,56 × 1,25 % = 15,432 → 15,43 ; 200 000 × 1,25 % = 2 500 → plafond 1 500,50.
    let c = &p["propositions"][0]["controles"][0];
    assert_eq!(p["propositions"][0]["version_parametres"], "cd-2026.1");
    assert_eq!(
        (
            &c["taux"],
            &c["attendu_avant_arrondi"],
            &c["attendu"],
            &c["statut"]
        ),
        (
            &json!("1.25"),
            &json!("15.432"),
            &json!("15.43"),
            &json!("conforme")
        )
    );
    let c = &p["propositions"][1]["controles"][0];
    assert_eq!(
        (&c["plafond"], &c["attendu"], &c["statut"]),
        (&json!("1500.5"), &json!("1500.5"), &json!("conforme"))
    );
    // Brouillon : sortie nette au crédit de la caisse, paiement et taxe au débit.
    assert_eq!(
        lignes_du_brouillon(b, p["propositions"][0]["brouillon"].as_str().unwrap()).await,
        vec![
            (caisse(), "credit".into(), "1249.99".into()),
            (compte_contrepartie(), "debit".into(), "1234.56".into()),
            (charge, "debit".into(), "15.43".into()),
        ]
    );
}

/// Résidu R23 de la PR 19 : sans libellé de règle, le brouillon proposé prend le libellé de la
/// ligne de paiement ; ni ce libellé ni un libellé retouché ensuite n'entrent dans l'audit (ADR 0034
/// point 11) : création, modification et suppression citent la ligne de paiement par son
/// identifiant interne (branche `proposition_prelevement_ligne`, nature `paiement`).
#[tokio::test]
async fn le_libelle_d_un_brouillon_de_prelevement_n_entre_jamais_dans_l_audit() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let (import, l) = importer(b, &releve_mobile("audit")).await;
    let r = poster(
        b,
        b.valideur,
        "/releves/regles",
        &format!(
            r#"{{"nom":"Paiements marchands","rang":1,"regle":{{"sens":"entree",
               "libelle":{{"mode":"contient","valeur":"paiement marchand"}},
               "effet":{{"compte":"{}"}}}}}}"#,
            compte_contrepartie()
        ),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let regle = r.json()["id"].as_str().unwrap().to_owned();
    let charge = sous_compte(b, "CHG").await;
    let r = parametrer(
        b,
        &regle,
        &format!(r#"{{"prelevements":[{{"code":"{MARCHAND}","role":"charge_prelevement"}}]}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = poster(
        b,
        b.valideur,
        "/prelevements/comptes",
        &corps_designation("charge_prelevement", &charge),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let r = proposer(
        b,
        &import,
        &json!({"operations": [
            {"paiement": l[0], "prelevements": [{"code": MARCHAND, "ligne": l[1]}]},
            {"paiement": l[3], "prelevements": [{"code": MARCHAND, "ligne": l[4]}]},
        ]})
        .to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let brouillons: Vec<String> = r.json()["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["brouillon"].as_str().unwrap().to_owned())
        .collect();
    let chemin = |id: &str, suite: &str| format!("{}/brouillard/{id}{suite}", racine(b));
    let lu = lire(&b.routeur, &chemin(&brouillons[0], ""), Some(b.valideur))
        .await
        .json();
    assert!(
        lu["libelle"]
            .as_str()
            .unwrap()
            .contains("PAIEMENT MARCHAND"),
        "{lu}"
    );
    // Libellé retouché : il garde le texte de la ligne.
    let lignes: Vec<Value> = lu["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| json!({"compte": x["compte"], "sens": x["sens"], "montant": x["montant"]}))
        .collect();
    let corps = json!({"version": lu["version"], "journal": lu["journal"], "date": lu["date"],
                       "libelle": "PAIEMENT MARCHAND client A - justifié", "lignes": lignes});
    let r = envoyer(
        &b.routeur,
        &chemin(&brouillons[0], "/modification"),
        Some(b.c.collaborateur),
        &corps.to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let version = lire(&b.routeur, &chemin(&brouillons[1], ""), Some(b.valideur))
        .await
        .json()["version"]
        .clone();
    let r = envoyer(
        &b.routeur,
        &chemin(&brouillons[1], "/suppression"),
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
        verifier_sans_valeur_metier(e, &["PAIEMENT MARCHAND", "PRELEVEMENT client"], &[]);
    }
    for (operation, brouillon, ligne) in [
        ("creation", &brouillons[0], &l[0]),
        ("modification", &brouillons[0], &l[0]),
        ("creation", &brouillons[1], &l[3]),
        ("suppression", &brouillons[1], &l[3]),
    ] {
        assert!(
            entrees.iter().any(
                |e| e.contains(&format!("ressource=brouillon:{brouillon}\n"))
                    && e.contains(&format!("donnee=operation\nvaleur={operation}\n"))
                    && e.contains("donnee=libelle_reference\nvaleur=ligne_releve\n")
                    && e.contains(&format!("ligne_releve:{ligne}"))
            ),
            "{operation} {brouillon} : la trace ne cite pas la ligne de paiement"
        );
    }
}

/// `GET …/prelevements/codes` : le socle donne les codes, la version du **pays du dossier** valide
/// à la date en donne le détail ; la lecture est ouverte aux quatre rôles, refusée sans session,
/// et un paramètre inconnu, répété ou une date invalide sont refusés (400).
#[tokio::test]
async fn les_codes_de_prelevement_viennent_du_socle_et_de_la_version_du_pays() {
    let b = &banc().await;
    let chemin = |q: &str| format!("{}/prelevements/codes{q}", racine(b));
    let registre = fiscal::Registre::officiel().unwrap();
    let socle: Vec<&str> = registre
        .socle()
        .prelevements()
        .iter()
        .map(|p| p.code().as_str())
        .collect();
    // Sénégal (dossier de test) à une date explicite : version 2025.2, détail des deux codes.
    for u in [
        b.c.administrateur,
        b.valideur,
        b.c.collaborateur,
        b.auditeur,
    ] {
        let r = lire(&b.routeur, &chemin("?date=2026-03-15"), Some(u)).await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        let j = r.json();
        assert_eq!(j["date"], "2026-03-15");
        assert_eq!(j["version"], "sn-2025.2");
        let codes: Vec<&str> = j["codes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes, socle);
    }
    let j = lire(&b.routeur, &chemin("?date=2026-03-15"), Some(b.auditeur))
        .await
        .json();
    for c in j["codes"].as_array().unwrap() {
        let attendu = registre
            .versions_du_pays("SN")
            .iter()
            .find(|v| v.identifiant() == "sn-2025.2")
            .and_then(|v| v.prelevement(c["code"].as_str().unwrap()))
            .unwrap();
        let d = &c["detail"];
        assert_eq!(d["libelle"], attendu.libelle());
        assert_eq!(d["taux"], attendu.taux().to_string());
        assert_eq!(d["assiette"], attendu.assiette().nom());
        assert_eq!(d["source_taux"], attendu.source_taux());
        assert_eq!(d["source_assiette"], attendu.source_assiette());
        assert_eq!(d["redevable"], attendu.redevable());
        assert_eq!(d["collecte_par"], attendu.collecte_par());
        assert_eq!(d["note"].as_str(), attendu.note());
        assert_eq!(
            d["plafond"].as_str(),
            attendu
                .plafond()
                .map(|m| m.valeur().normalize().to_string())
                .as_deref()
        );
        assert_eq!(
            d["fin"].as_str(),
            attendu.fin().map(|x| x.to_string()).as_deref()
        );
        assert_eq!(
            d["exonerations"].as_array().unwrap().len(),
            attendu.exonerations().len()
        );
        assert_ne!(c["nature"].as_str().unwrap(), "");
    }
    // Avant l'institution des prélèvements (version 2025.1) : codes du socle, sans détail.
    let j = lire(&b.routeur, &chemin("?date=2025-06-01"), Some(b.auditeur))
        .await
        .json();
    assert_eq!(j["version"], "sn-2025.1");
    assert!(
        j["codes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["detail"].is_null())
    );
    // Avant toute version : aucune version, codes du socle quand même.
    let j = lire(&b.routeur, &chemin("?date=2020-01-01"), Some(b.auditeur))
        .await
        .json();
    assert!(j["version"].is_null());
    assert_eq!(j["codes"].as_array().unwrap().len(), socle.len());
    // Sans date : le jour du dossier.
    let r = lire(&b.routeur, &chemin(""), Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["date"].as_str().unwrap().len(), 10);
    // Refus par défaut : sans session, 401 ; paramètres invalides, 400.
    let r = lire(&b.routeur, &chemin(""), None).await;
    assert_eq!(r.statut, StatusCode::UNAUTHORIZED);
    for q in [
        "?date=demain",
        "?date=2026-02-30",
        "?autre=1",
        "?date=2026-03-15&date=2026-03-16",
        "?date",
    ] {
        let r = lire(&b.routeur, &chemin(q), Some(b.auditeur)).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{q}");
    }
}

/// Un autre pays (paquet factice `ZZ`, valeurs inventées, **rattaché au code `CD`** : un dossier ne
/// peut porter qu'un pays du pack `syscohada`, et `ZZ` n'en est pas un, comme dans
/// `un_autre_pays_s_applique_par_l_api_sans_toucher_au_code`) : la route rend ses valeurs sans
/// toucher au code, et SN n'y apparaît pas ; hors validité du prélèvement, aucun détail. Sans
/// `date`, c'est le **jour du dossier dans son fuseau** (Africa/Kinshasa, UTC+1), pas celui de l'UTC.
#[tokio::test]
async fn les_codes_de_prelevement_d_un_autre_pays_sans_toucher_au_code() {
    let annee = time::OffsetDateTime::now_utc().year();
    // 15 juin 23 h 30 UTC : déjà le 16 juin à Kinshasa.
    let horloge = HorlogeTest::default();
    horloge.fixer(
        time::Date::from_calendar_date(annee, time::Month::June, 15)
            .unwrap()
            .with_hms(23, 30, 0)
            .unwrap()
            .assume_utc(),
    );
    let banc_de_test = banc_avec_horloge_et_registre(&horloge, registre_factice_cd(annee)).await;
    let b = &banc_de_test;
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(b.c.cabinet.to_string())
    .bind(b.c.dossier.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE dossier SET pays = 'CD', devise_tenue = 'CDF', decimales_tenue = 2, \
         fuseau = 'Africa/Kinshasa' WHERE cabinet_id = $1 AND id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let chemin = |d: &str| format!("{}/prelevements/codes?date={d}", racine(b));
    let j = lire(
        &b.routeur,
        &chemin(&format!("{annee}-06-15")),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(j["version"], "cd-2026.1");
    let par_code = |code: &str| {
        j["codes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
            .unwrap()
            .clone()
    };
    let t = par_code(TTA);
    assert_eq!(t["detail"]["taux"], "1.25");
    assert_eq!(t["detail"]["plafond"], "1500.5");
    assert_eq!(t["detail"]["fin"], format!("{annee}-12-31"));
    let attendu = registre_factice_cd(annee);
    let propre = attendu.versions_du_pays("CD").last().unwrap();
    let source = propre.prelevement(TTA).unwrap();
    assert_eq!(t["detail"]["source_taux"], source.source_taux());
    assert_eq!(
        t["detail"]["source_plafond"].as_str(),
        source.source_plafond()
    );
    assert_eq!(t["detail"]["source_assiette"], source.source_assiette());
    assert_eq!(t["detail"]["devise"], "CDF");
    assert_eq!(t["detail"]["a_valider"], false);
    assert_eq!(t["detail"]["exonerations"][0]["code"], format!("{TTA}-a"));
    let m = par_code(MARCHAND);
    assert_eq!(m["detail"]["taux"], "2");
    assert_eq!(m["detail"]["a_valider"], true);
    // Les valeurs du Sénégal ne fuient pas : « 0.5 » n'apparaît nulle part.
    assert!(!j.to_string().contains("\"0.5\""));
    // L'année suivante, la taxe du paquet factice n'est plus valide (`fin` du prélèvement) : le
    // code reste listé, sans détail ; l'autre prélèvement, sans fin, garde le sien.
    let j = lire(
        &b.routeur,
        &chemin(&format!("{}-06-15", annee + 1)),
        Some(b.auditeur),
    )
    .await
    .json();
    let detail = |code: &str| {
        j["codes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
            .unwrap()["detail"]
            .clone()
    };
    assert!(detail(TTA).is_null());
    assert_eq!(detail(MARCHAND)["taux"], "2");
    // Sans `date` : le jour du dossier dans son fuseau (16 juin), pas la date UTC (15 juin).
    let r = lire(
        &b.routeur,
        &format!("{}/prelevements/codes", racine(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["date"], format!("{annee}-06-16"));
}
