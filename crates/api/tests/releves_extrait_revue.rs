//! Relevés PDF ou image lus par l'IA : revue humaine et import par la voie de L3 (L4-25, PR 12a-2 ;
//! ADR 0034 points 5 et 7, ADR 0039). Un solde incohérent entre en revue avec son écart (Tryton
//! `statement.py:405-420`, Odoo `account_bank_statement.py:190-194`) et bloque seulement l'import ;
//! l'import ne passe que par le cœur d'import de L3 (doublons, soldes, `releve_import`,
//! `ligne_releve`), après une revue humaine, sans aucune écriture comptable (règle 6) ; le relevé
//! importé est figé. Aucune valeur de pays : la devise est celle du compte de trésorerie.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use axum::http::StatusCode;
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc, code};
use commun::serveur::{Reponse, envoyer, lire};
use serde_json::{Value, json};
use uuid::Uuid;

fn base(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/releves",
        b.c.cabinet, b.c.dossier
    )
}

/// Ligne semée : (date, libellé, montant), `None` quand la valeur n'a pas été lue.
type Ligne = (Option<&'static str>, &'static str, Option<&'static str>);

/// Relevé lu par l'IA, semé par le super-utilisateur (la voie de l'IA est celle de
/// `tests/extraction.rs`) : soldes, lignes, contrôle du solde tel que le code le calcule.
async fn semer(
    b: &Banc,
    soldes: Option<(&str, &str)>,
    lignes: &[Ligne],
    controle: (&str, Option<&str>),
    devise: Option<&str>,
) -> Uuid {
    let piece =
        commun::pieces::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let maintenant = time::OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
         type_document, donnees, fournisseur, modele, prompt_nom, prompt_version, \
         schema_version, cree_le) VALUES ($1, $2, $3, 1, 'extraction', 'releve_bancaire', '{}', \
         'test', 'test', 'test', 1, 1, $4)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(piece)
    .bind(maintenant)
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO releve_extrait (cabinet_id, dossier_id, piece_id, tentative, type_document, \
         solde_initial, solde_final, devise, controle_solde, ecart_solde, nombre_lignes, cree_le) \
         VALUES ($1, $2, $3, 1, 'releve_bancaire', $4::text::numeric, $5::text::numeric, $6, $7, \
         $8::text::numeric, $9, $10)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(piece)
    .bind(soldes.map(|s| s.0))
    .bind(soldes.map(|s| s.1))
    .bind(devise)
    .bind(controle.0)
    .bind(controle.1)
    .bind(i32::try_from(lignes.len()).unwrap())
    .bind(maintenant)
    .execute(&b.env.admin)
    .await
    .unwrap();
    for (i, (date, libelle, montant)) in lignes.iter().enumerate() {
        let mut alertes = Vec::new();
        if date.is_none() {
            alertes.push("date_manquante");
        }
        if montant.is_none() {
            alertes.push("montant_manquant");
        }
        sqlx::query(
            "INSERT INTO releve_extrait_ligne (cabinet_id, dossier_id, piece_id, tentative, rang, \
             date, libelle, montant, alertes) \
             VALUES ($1, $2, $3, 1, $4, $5::text::date, $6, $7::text::numeric, $8)",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(piece)
        .bind(i32::try_from(i + 1).unwrap())
        .bind(*date)
        .bind(*libelle)
        .bind(*montant)
        .bind(&alertes)
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
    piece
}

async fn corriger(b: &Banc, u: api::base::IdUtilisateur, extrait: Uuid, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/extraits/{extrait}/corrections", base(b)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn importer(
    b: &Banc,
    u: api::base::IdUtilisateur,
    compte: Uuid,
    extrait: Uuid,
    corps: &str,
) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/comptes/{compte}/extraits/{extrait}/import", base(b)),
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

async fn devise_du_compte(b: &Banc, compte: Uuid) -> String {
    sqlx::query_scalar("SELECT devise FROM compte_tresorerie WHERE id = $1")
        .bind(compte)
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

const LIGNES_ECART: [Ligne; 2] = [
    (Some("2026-02-03"), "Versement client", Some("200000")),
    (Some("2026-02-04"), "Frais de tenue", Some("-30000")),
];

#[tokio::test]
async fn un_solde_incoherent_se_revoit_se_corrige_puis_s_importe_et_se_fige() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    // 1000 000 + 200 000 - 30 000 = 1 170 000 attendu ; le relevé annonce 1 150 000.
    let extrait = semer(
        b,
        Some(("1000000", "1150000")),
        &LIGNES_ECART,
        ("echec", Some("-20000")),
        None,
    )
    .await;
    let (brouillons, ecritures) = (
        compter(b, "brouillon").await,
        compter(b, "ecriture_validee").await,
    );

    // Lecture (auditeur compris) : entre en revue avec l'indicateur et l'écart exact.
    let r = lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["id"], extrait.to_string());
    assert_eq!(v["solde_incoherent"], true);
    assert_eq!(v["controle_solde"], "echec");
    assert_eq!(v["ecart_solde"], "-20000");
    assert_eq!(v["lignes"].as_array().unwrap().len(), 2);
    assert_eq!(v["lignes"][1]["montant"], "-30000");
    assert_eq!(v["lignes"][0]["libelle"]["valeur"], "Versement client");
    let liste = lire(
        &b.routeur,
        &format!("{}/extraits?limite=1", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(liste["extraits"][0]["id"], extrait.to_string());

    // Revue obligatoire : sans relecture, l'import est refusé (409), rien n'est écrit.
    let r = importer(b, b.c.collaborateur, compte, extrait, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_non_revu");
    // L'auditeur ne corrige pas.
    let r = corriger(b, b.auditeur, extrait, "{}").await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);

    // Relu sans rien corriger : le solde incohérent bloque l'import (422), pas la revue.
    let r = corriger(b, b.c.collaborateur, extrait, "").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["solde_incoherent"], true);
    assert_eq!(r.json()["revu_par"], b.c.collaborateur.to_string());
    let r = importer(b, b.c.collaborateur, compte, extrait, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_soldes_incoherents");
    assert_eq!(compter(b, "releve_import").await, 0);
    assert_eq!(compter(b, "ligne_releve").await, 0);

    // Correction du solde de clôture réel : le contrôle réussit, l'écart disparaît.
    let r = corriger(
        b,
        b.c.collaborateur,
        extrait,
        r#"{"entete":{"solde_final":"1170000"}}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["controle_solde"], "reussi");
    assert_eq!(r.json()["solde_incoherent"], false);
    assert!(r.json().get("ecart_solde").is_none());
    // L'extraction d'origine n'est pas modifiée par la revue.
    let donnees: Value = sqlx::query_scalar(
        "SELECT donnees FROM extraction WHERE piece_id = $1 AND etape = 'extraction'",
    )
    .bind(extrait)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(donnees, json!({}));

    // Import par la voie de L3 : `releve_import` et `ligne_releve`, jamais d'écriture.
    let r = importer(b, b.c.collaborateur, compte, extrait, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let i = r.json();
    assert_eq!(i["import"]["lignes_lues"], 2);
    assert_eq!(i["import"]["lignes_importees"], 2);
    assert_eq!(i["import"]["compte_tresorerie"], compte.to_string());
    assert_eq!(i["import"]["extrait"], extrait.to_string());
    assert!(i["import"].get("depot").is_none());
    assert_eq!(i["import"]["source_soldes"], "declares");
    assert_eq!(i["import"]["solde_debut"], "1000000");
    assert_eq!(i["import"]["solde_fin"], "1170000");
    assert_eq!(compter(b, "ligne_releve").await, 2);
    assert_eq!(compter(b, "brouillon").await, brouillons);
    assert_eq!(compter(b, "ecriture_validee").await, ecritures);
    let empreinte_piece: Vec<u8> = sqlx::query_scalar("SELECT empreinte FROM piece WHERE id = $1")
        .bind(extrait)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    let empreinte_import: Vec<u8> =
        sqlx::query_scalar("SELECT empreinte_fichier FROM releve_import WHERE id = $1::uuid")
            .bind(i["import"]["id"].as_str().unwrap())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(empreinte_piece, empreinte_import);
    // Les lignes importées se lisent et se proposent comme celles d'un CSV.
    let id = i["import"]["id"].as_str().unwrap().to_owned();
    let page = lire(
        &b.routeur,
        &format!("{}/imports/{id}/lignes", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(page["lignes"].as_array().unwrap().len(), 2);
    assert_eq!(page["lignes"][0]["libelle"], "Versement client");
    assert_eq!(page["lignes"][0]["statut"], "a_proposer");

    // Figé : ni correction ni second import (409), la lecture dit quel import l'a lu.
    let r = corriger(b, b.c.collaborateur, extrait, "{}").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_fige");
    let r = importer(b, b.c.collaborateur, compte, extrait, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_fige");
    let v = lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(v["import"], id.as_str());
    // Même le super-utilisateur ne modifie plus un relevé importé (déclencheur de gel).
    let echec =
        sqlx::query("UPDATE releve_extrait SET etablissement = 'autre' WHERE piece_id = $1")
            .bind(extrait)
            .execute(&b.env.admin)
            .await;
    assert!(echec.is_err());
    let echec =
        sqlx::query("UPDATE releve_extrait_ligne SET libelle = 'autre' WHERE piece_id = $1")
            .bind(extrait)
            .execute(&b.env.admin)
            .await;
    assert!(echec.is_err());

    // Audit : codes, identifiants et nombres ; ni libellé, ni montant, ni solde.
    let traces: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND (contenu LIKE '%ressource=releve_extrait:%' OR contenu LIKE '%ressource=releve_import:%')",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(traces.len(), 3, "{traces:?}");
    for t in &traces {
        verifier_sans_valeur_metier(
            t,
            &["Versement", "Frais de tenue"],
            &["200000", "-30000", "1170000", "1150000", "1000000", "20000"],
        );
    }
}

#[tokio::test]
async fn les_corrections_invalides_sont_refusees_et_ne_changent_rien() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let extrait = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_ECART,
        ("reussi", None),
        None,
    )
    .await;
    for corps in [
        r#"{"lignes":[{"rang":9,"montant":"1"}]}"#,
        r#"{"lignes":[{"rang":1,"montant":"1"},{"rang":1,"montant":"2"}]}"#,
        r#"{"lignes":[{"rang":1,"montant":"1,5"}]}"#,
        r#"{"lignes":[{"rang":1,"montant":"1e3"}]}"#,
        r#"{"lignes":[{"rang":1,"date":"2026-13-40"}]}"#,
        r#"{"lignes":[{"rang":1,"libelle":"a\u0000b"}]}"#,
        r#"{"entete":{"devise":"xof"}}"#,
        r#"{"entete":{"solde_final":"abc"}}"#,
    ] {
        let r = corriger(b, b.c.collaborateur, extrait, corps).await;
        assert_eq!(
            r.statut,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{corps} {}",
            r.texte()
        );
        assert_eq!(code(&r), "releve_extrait_correction_invalide", "{corps}");
    }
    // Champ inconnu ou forme invalide : 400.
    for corps in [
        r#"{"entete":{"inconnu":1}}"#,
        r#"{"lignes":[{"rang":1,"empreinte":"x"}]}"#,
        r#"{"lignes":"x"}"#,
    ] {
        let r = corriger(b, b.c.collaborateur, extrait, corps).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps}");
    }
    let (montant, revu): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT l.montant::text, e.revu_par FROM releve_extrait_ligne l \
         JOIN releve_extrait e USING (cabinet_id, dossier_id, piece_id, tentative) \
         WHERE l.piece_id = $1 AND l.rang = 1",
    )
    .bind(extrait)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(montant, "200000");
    assert_eq!(revu, None);

    // Une correction valide recalcule contrôle et alertes : effacer le montant rend le contrôle
    // inapplicable (jamais de valeur inventée), la ligne reste signalée.
    let r = corriger(
        b,
        b.c.collaborateur,
        extrait,
        r#"{"lignes":[{"rang":1,"montant":null}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["controle_solde"], "non_applicable");
    let page = lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.auditeur),
    )
    .await
    .json();
    assert_eq!(page["lignes"][0]["montant"], Value::Null);
    assert_eq!(
        page["lignes"][0]["alertes"],
        json!([{"champ": "montant", "code": "montant_manquant"}])
    );
}

#[tokio::test]
async fn une_ligne_incomplete_une_devise_differente_et_un_doublon_refusent_l_import() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    // Ligne sans date : refusée à l'import avec son rang, jusqu'à ce que la revue la saisisse.
    let incomplet = semer(
        b,
        None,
        &[
            (Some("2026-03-01"), "Ligne complete", Some("100")),
            (None, "Ligne sans date", Some("50")),
        ],
        ("non_applicable", None),
        None,
    )
    .await;
    assert_eq!(
        corriger(b, b.c.collaborateur, incomplet, "{}").await.statut,
        StatusCode::OK
    );
    let r = importer(b, b.c.collaborateur, compte, incomplet, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_incomplet");
    assert_eq!(r.json()["ligne"], 2);
    let r = corriger(
        b,
        b.c.collaborateur,
        incomplet,
        r#"{"lignes":[{"rang":2,"date":"2026-03-02"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = importer(b, b.c.collaborateur, compte, incomplet, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_importees"], 2);
    assert!(
        r.json()["import"].get("solde_debut").is_none()
            || r.json()["import"]["solde_debut"].is_null()
    );

    // Devise du relevé différente de celle du compte : refusée (aucune conversion).
    let devise = devise_du_compte(b, compte).await;
    let autre = if devise == "ZZZ" { "YYY" } else { "ZZZ" };
    let etranger = semer(
        b,
        None,
        &[(Some("2026-04-01"), "Autre devise", Some("10"))],
        ("non_applicable", None),
        Some(autre),
    )
    .await;
    corriger(b, b.c.collaborateur, etranger, "{}").await;
    let r = importer(b, b.c.collaborateur, compte, etranger, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_devise_differente");
    // Devise corrigée à celle du compte : l'import passe.
    let r = corriger(
        b,
        b.c.collaborateur,
        etranger,
        &format!(r#"{{"entete":{{"devise":"{devise}"}}}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = importer(b, b.c.collaborateur, compte, etranger, "").await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());

    // Mêmes lignes sur une autre pièce : aucune ligne nouvelle (voie unique de L3), 409.
    let copie = semer(
        b,
        None,
        &[
            (Some("2026-03-01"), "Ligne complete", Some("100")),
            (Some("2026-03-02"), "Ligne sans date", Some("50")),
        ],
        ("non_applicable", None),
        None,
    )
    .await;
    corriger(b, b.c.collaborateur, copie, "{}").await;
    let avant = compter(b, "ligne_releve").await;
    let r = importer(b, b.c.collaborateur, compte, copie, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_deja_importe");
    assert_eq!(compter(b, "ligne_releve").await, avant);
    // Compte d'un autre dossier ou inexistant : 404.
    let r = importer(b, b.c.collaborateur, Uuid::new_v4(), copie, "").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn les_textes_lus_sont_rendus_avec_leurs_alertes() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let extrait = semer(
        b,
        None,
        &[(Some("2026-05-01"), "=HYPERLINK(\"x\")", Some("1"))],
        ("non_applicable", None),
        None,
    )
    .await;
    let v = lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.c.collaborateur),
    )
    .await
    .json();
    assert_eq!(
        v["lignes"][0]["libelle"]["alertes"],
        json!(["libelle_formule"])
    );
    assert_eq!(
        v["lignes"][0]["alertes"],
        json!([{"champ": "libelle", "code": "libelle_formule"}])
    );
    for p in ["?limite=0", "?limite=501", "?apres=-1", "?autre=1"] {
        let r = lire(
            &b.routeur,
            &format!("{}/extraits/{extrait}{p}", base(b)),
            Some(b.c.collaborateur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{p}");
    }
}
