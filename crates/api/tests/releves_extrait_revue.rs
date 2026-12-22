//! Relevés PDF ou image lus par l'IA : revue humaine et import par la voie de L3 (L4-25, PR 12a-2 ;
//! ADR 0034 points 5 et 7, ADR 0039). Le solde est bloquant (spec §8.4) : une correction qui le
//! rompt affiche l'écart et l'import est refusé ; l'import ne passe que par le cœur d'import de L3
//! (doublons, soldes, `releve_import`, `ligne_releve`), après une revue humaine, **pour la version
//! relue**, sans aucune écriture comptable (règle 6) ; le relevé importé est figé ; soldes ou devise
//! non lus : confirmation explicite. Aucune valeur de pays : la devise est celle du compte.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use api::base::{ContexteTenant, ouvrir_transaction};
use axum::http::StatusCode;
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc, code};
use commun::serveur::{Reponse, envoyer, lire};
use commun::{ROLE_IA, pool_sous_role};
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

/// Import citant la version `version` du relevé ; `extra` : champs supplémentaires du corps.
async fn importer_v(
    b: &Banc,
    u: api::base::IdUtilisateur,
    compte: Uuid,
    extrait: Uuid,
    version: i64,
    extra: &str,
) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/comptes/{compte}/extraits/{extrait}/import", base(b)),
        Some(u),
        &format!(r#"{{"version":{version}{extra}}}"#),
        None,
    )
    .await
}

/// Version courante d'un relevé, telle que la lecture la rend.
async fn version_de(b: &Banc, extrait: Uuid) -> i64 {
    lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.auditeur),
    )
    .await
    .json()["version"]
        .as_i64()
        .unwrap()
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

async fn caisse(b: &Banc) -> Uuid {
    commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await
}

const LIGNES_COHERENTES: [Ligne; 2] = [
    (Some("2026-02-03"), "Versement client", Some("200000")),
    (Some("2026-02-04"), "Frais de tenue", Some("-30000")),
];

/// Transaction au contexte du dossier du banc, sous un rôle donné.
async fn tx_du_dossier(pool: &sqlx::PgPool, b: &Banc) -> api::base::TransactionTenant {
    let mut tx = ouvrir_transaction(
        pool,
        ContexteTenant::cabinet(b.c.cabinet, b.c.administrateur),
    )
    .await
    .unwrap();
    tx.restreindre_au_dossier(b.c.dossier).await.unwrap();
    tx
}

fn sqlstate(e: &sqlx::Error) -> Option<String> {
    e.as_database_error()
        .and_then(|d| d.code().map(|c| c.to_string()))
}

// `b` (banc), `r` (réponse), `v`, `i` : les noms courts du scénario, comme dans les autres tests.
#[allow(clippy::many_single_char_names)]
#[tokio::test]
async fn une_correction_rompt_le_solde_puis_le_retablit_et_l_import_cite_la_version_relue() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let devise = devise_du_compte(b, compte).await;
    // 1 000 000 + 200 000 - 30 000 = 1 170 000 : le relevé lu concorde (sinon, il n'arrive pas ici).
    let extrait = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_COHERENTES,
        ("reussi", None),
        Some(&devise),
    )
    .await;
    let (brouillons, ecritures) = (
        compter(b, "brouillon").await,
        compter(b, "ecriture_validee").await,
    );

    // Lecture (auditeur compris) : version 1, solde cohérent, textes avec leurs alertes.
    let r = lire(
        &b.routeur,
        &format!("{}/extraits/{extrait}", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["id"], extrait.to_string());
    assert_eq!(v["version"], 1);
    assert_eq!(v["solde_incoherent"], false);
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
    let r = importer_v(b, b.c.collaborateur, compte, extrait, 1, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_non_revu");
    // L'auditeur ne corrige pas ; un corps d'import sans version est invalide.
    assert_eq!(
        corriger(b, b.auditeur, extrait, "{}").await.statut,
        StatusCode::FORBIDDEN
    );
    let r = envoyer(
        &b.routeur,
        &format!("{}/comptes/{compte}/extraits/{extrait}/import", base(b)),
        Some(b.c.collaborateur),
        "{}",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{}", r.texte());

    // Une correction rompt le solde : l'écart s'affiche (décimal exact), l'import est refusé.
    let r = corriger(
        b,
        b.c.collaborateur,
        extrait,
        r#"{"lignes":[{"rang":2,"montant":"-50000"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["solde_incoherent"], true);
    assert_eq!(r.json()["controle_solde"], "echec");
    assert_eq!(r.json()["ecart_solde"], "20000");
    assert_eq!(r.json()["version"], 2);
    assert_eq!(r.json()["revu_par"], b.c.collaborateur.to_string());
    let r = importer_v(b, b.c.collaborateur, compte, extrait, 2, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_soldes_incoherents");
    assert_eq!(compter(b, "releve_import").await, 0);
    assert_eq!(compter(b, "ligne_releve").await, 0);

    // Le montant rétabli : le contrôle réussit, l'écart disparaît.
    let r = corriger(
        b,
        b.c.collaborateur,
        extrait,
        r#"{"lignes":[{"rang":2,"montant":"-30000"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["controle_solde"], "reussi");
    assert_eq!(r.json()["solde_incoherent"], false);
    assert!(r.json().get("ecart_solde").is_none());
    assert_eq!(r.json()["version"], 3);

    // TOCTOU : le valideur corrige après la revue du collaborateur ; l'import du collaborateur,
    // qui cite la version qu'il avait relue (3), est refusé, rien n'est écrit.
    let r = corriger(
        b,
        b.valideur,
        extrait,
        r#"{"lignes":[{"rang":2,"libelle":"Frais de tenue corriges"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["version"], 4);
    let r = importer_v(b, b.c.collaborateur, compte, extrait, 3, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_modifie");
    assert_eq!(compter(b, "releve_import").await, 0);
    // L'extraction d'origine n'est pas modifiée par la revue.
    let donnees: Value = sqlx::query_scalar(
        "SELECT donnees FROM extraction WHERE piece_id = $1 AND etape = 'extraction'",
    )
    .bind(extrait)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(donnees, json!({}));

    // Relu à jour : import par la voie de L3, jamais d'écriture comptable.
    assert_eq!(version_de(b, extrait).await, 4);
    let r = importer_v(b, b.c.collaborateur, compte, extrait, 4, "").await;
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
    assert_eq!(page["lignes"][1]["libelle"], "Frais de tenue corriges");
    assert_eq!(page["lignes"][0]["statut"], "a_proposer");

    // Figé : ni correction ni second import (409), la lecture dit quel import l'a lu.
    let r = corriger(b, b.c.collaborateur, extrait, "{}").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_fige");
    let r = importer_v(b, b.c.collaborateur, compte, extrait, 4, "").await;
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
    // Le gel tient pour le rôle APPLICATIF (le seul qui ait `UPDATE`), pas seulement pour le
    // super-utilisateur : en-tête et lignes, hors de toute route.
    for requete in [
        "UPDATE releve_extrait SET etablissement = 'autre'",
        "UPDATE releve_extrait_ligne SET libelle = 'autre'",
    ] {
        let mut tx = tx_du_dossier(&b.env.application, b).await;
        let e = sqlx::query(requete)
            .execute(tx.connexion())
            .await
            .expect_err(requete);
        assert_eq!(sqlstate(&e).as_deref(), Some("23514"), "{requete}");
        let _ = tx.annuler().await;
    }
    for requete in [
        "UPDATE releve_extrait SET etablissement = 'autre' WHERE piece_id = $1",
        "UPDATE releve_extrait_ligne SET libelle = 'autre' WHERE piece_id = $1",
    ] {
        assert!(
            sqlx::query(requete)
                .bind(extrait)
                .execute(&b.env.admin)
                .await
                .is_err()
        );
    }

    // Audit : codes, identifiants et nombres ; ni libellé, ni montant, ni solde. Trois corrections
    // et un import ; les refus ne laissent aucune trace.
    let traces: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND (contenu LIKE '%ressource=releve_extrait:%' OR contenu LIKE '%ressource=releve_import:%')",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(traces.len(), 4, "{traces:?}");
    for t in &traces {
        verifier_sans_valeur_metier(
            t,
            &["Versement", "Frais de tenue"],
            &["200000", "-30000", "-50000", "1170000", "1000000", "20000"],
        );
    }
}

#[tokio::test]
async fn deux_imports_simultanes_n_en_laissent_passer_qu_un() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let devise = devise_du_compte(b, compte).await;
    let extrait = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_COHERENTES,
        ("reussi", None),
        Some(&devise),
    )
    .await;
    assert_eq!(
        corriger(b, b.c.collaborateur, extrait, "{}").await.statut,
        StatusCode::OK
    );
    let version = version_de(b, extrait).await;
    let (a, c) = tokio::join!(
        importer_v(b, b.c.collaborateur, compte, extrait, version, ""),
        importer_v(b, b.valideur, compte, extrait, version, ""),
    );
    let mut statuts = [a.statut.as_u16(), c.statut.as_u16()];
    statuts.sort_unstable();
    assert_eq!(statuts, [201, 409], "{} / {}", a.texte(), c.texte());
    let perdant = if a.statut == StatusCode::CONFLICT {
        &a
    } else {
        &c
    };
    assert_eq!(code(perdant), "releve_extrait_fige");
    // Un seul import, deux lignes : rien n'est dédoublé.
    assert_eq!(compter(b, "releve_import").await, 1);
    assert_eq!(compter(b, "ligne_releve").await, 2);
}

#[tokio::test]
async fn soldes_ou_devise_non_lus_exigent_une_confirmation_tracee() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let compte = caisse(b).await;
    let devise = devise_du_compte(b, compte).await;
    // Soldes lus puis effacés en revue : jamais un contrôle contourné en silence.
    let efface = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_COHERENTES,
        ("reussi", None),
        Some(&devise),
    )
    .await;
    let r = corriger(
        b,
        b.c.collaborateur,
        efface,
        r#"{"entete":{"solde_final":null}}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["controle_solde"], "non_applicable");
    let version = version_de(b, efface).await;
    let r = importer_v(b, b.c.collaborateur, compte, efface, version, "").await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "solde_non_controle");
    assert_eq!(compter(b, "releve_import").await, 0);
    // Confirmé explicitement : importé, avec la trace (sans valeur) de l'absence de contrôle.
    let r = importer_v(
        b,
        b.c.collaborateur,
        compte,
        efface,
        version,
        r#","sans_controle_solde":true"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let traces: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%ressource=releve_import:%'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(traces.len(), 1);
    assert!(traces[0].contains("champ=sans_controle_solde\napres=true"));

    // Devise non lue, soldes lus : même exigence (la devise est alors celle du compte).
    let sans_devise = semer(
        b,
        Some(("1000", "1100")),
        &[(Some("2026-06-01"), "Sans devise", Some("100"))],
        ("reussi", None),
        None,
    )
    .await;
    corriger(b, b.c.collaborateur, sans_devise, "{}").await;
    let version = version_de(b, sans_devise).await;
    let r = importer_v(b, b.c.collaborateur, compte, sans_devise, version, "").await;
    assert_eq!(code(&r), "solde_non_controle", "{}", r.texte());
    let r = importer_v(
        b,
        b.c.collaborateur,
        compte,
        sans_devise,
        version,
        r#","sans_controle_solde":true"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());

    // Avec les deux soldes ET la devise, la confirmation n'est pas demandée, et ne dispense pas du
    // contrôle : un écart reste bloquant même confirmé.
    let ecart = semer(
        b,
        Some(("1000", "1100")),
        &[(Some("2026-07-01"), "Ecart", Some("90"))],
        ("reussi", None),
        Some(&devise),
    )
    .await;
    let r = corriger(b, b.c.collaborateur, ecart, "{}").await;
    // Le relevé semé est faux à dessein : le contrôle se refait à l'import, sur l'état courant.
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let version = version_de(b, ecart).await;
    let r = importer_v(
        b,
        b.c.collaborateur,
        compte,
        ecart,
        version,
        r#","sans_controle_solde":true"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "releve_soldes_incoherents");
}

#[tokio::test]
async fn les_corrections_invalides_sont_refusees_et_ne_changent_rien() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let extrait = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_COHERENTES,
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
    let (montant, revu, version): (String, Option<Uuid>, i32) = sqlx::query_as(
        "SELECT l.montant::text, e.revu_par, e.version FROM releve_extrait_ligne l \
         JOIN releve_extrait e USING (cabinet_id, dossier_id, piece_id, tentative) \
         WHERE l.piece_id = $1 AND l.rang = 1",
    )
    .bind(extrait)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!((montant.as_str(), revu, version), ("200000", None, 1));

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
    let compte = caisse(b).await;
    let confirme = r#","sans_controle_solde":true"#;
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
    corriger(b, b.c.collaborateur, incomplet, "{}").await;
    let v = version_de(b, incomplet).await;
    let r = importer_v(b, b.c.collaborateur, compte, incomplet, v, confirme).await;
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
    let v = version_de(b, incomplet).await;
    let r = importer_v(b, b.c.collaborateur, compte, incomplet, v, confirme).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["import"]["lignes_importees"], 2);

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
    let v = version_de(b, etranger).await;
    let r = importer_v(b, b.c.collaborateur, compte, etranger, v, confirme).await;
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
    let v = version_de(b, etranger).await;
    let r = importer_v(b, b.c.collaborateur, compte, etranger, v, confirme).await;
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
    let v = version_de(b, copie).await;
    let avant = compter(b, "ligne_releve").await;
    let r = importer_v(b, b.c.collaborateur, compte, copie, v, confirme).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_deja_importe");
    assert_eq!(compter(b, "ligne_releve").await, avant);
    // Compte d'un autre dossier ou inexistant : 404.
    let r = importer_v(b, b.c.collaborateur, Uuid::new_v4(), copie, v, confirme).await;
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

/// L'acteur IA (`sigma_ia`, principal `AgentIA`) : il lit et écrit les relevés lus **avant** la
/// revue, jamais après, jamais en modification ni en suppression, et n'a aucun droit sur l'import.
/// Les routes de revue et d'import sont des actions d'humains : aucune n'est une action de l'IA.
#[tokio::test]
async fn l_acteur_ia_n_ecrit_pas_apres_la_revue_et_n_a_aucune_route_ni_droit_d_import() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    // Cedar : la liste fermée des actions de l'IA ne contient aucune action de ces routes.
    let actions_ia: Vec<&str> = authz::ActionIa::TOUTES.iter().map(|a| a.nom()).collect();
    let mut vues = 0;
    for route in api::serveur::routes::ROUTES.iter().filter(|r| {
        r.chemin.contains("/releves/extraits") || r.chemin.contains("/extraits/{extrait}/import")
    }) {
        let api::serveur::routes::ActionRoute::Cabinet(action) = route.action else {
            panic!("{} : action de cabinet attendue", route.chemin);
        };
        assert!(!actions_ia.contains(&action.nom()), "{}", route.chemin);
        vues += 1;
    }
    assert_eq!(vues, 4);

    let pool_ia = pool_sous_role(ROLE_IA).await;
    let piece =
        commun::pieces::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
         type_document, donnees, fournisseur, modele, prompt_nom, prompt_version, \
         schema_version, cree_le) VALUES ($1, $2, $3, 1, 'extraction', 'releve_bancaire', '{}', \
         'test', 'test', 'test', 1, 1, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(piece)
    .execute(&b.env.admin)
    .await
    .unwrap();
    let entete = "INSERT INTO releve_extrait (cabinet_id, dossier_id, piece_id, tentative, \
                  type_document, controle_solde, nombre_lignes, cree_le, revu_par, revu_le, \
                  version) \
                  VALUES ($1, $2, $3, 1, 'releve_bancaire', 'non_applicable', 2, now(), $4, $5, $6)";
    // Un relevé neuf n'est ni revu ni à une version avancée : l'IA ne se fabrique pas de revue.
    for (revu, version) in [(Some(b.c.administrateur.uuid()), 1), (None, 2)] {
        let mut tx = tx_du_dossier(&pool_ia, b).await;
        let e = sqlx::query(entete)
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(piece)
            .bind(revu)
            .bind(revu.map(|_| time::OffsetDateTime::now_utc()))
            .bind(version)
            .execute(tx.connexion())
            .await
            .expect_err("relevé neuf revu ou à une version avancée");
        assert_eq!(sqlstate(&e).as_deref(), Some("23514"));
        let _ = tx.annuler().await;
    }
    // Avant la revue : l'en-tête puis sa première ligne s'écrivent.
    let ligne = |rang: i32| {
        sqlx::query(
            "INSERT INTO releve_extrait_ligne (cabinet_id, dossier_id, piece_id, tentative, rang, \
             date, libelle, montant) VALUES ($1, $2, $3, 1, $4, '2026-08-01', 'ia', 5)",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(piece)
        .bind(rang)
    };
    let mut tx = tx_du_dossier(&pool_ia, b).await;
    sqlx::query(entete)
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(piece)
        .bind(None::<Uuid>)
        .bind(None::<time::OffsetDateTime>)
        .bind(1)
        .execute(tx.connexion())
        .await
        .unwrap();
    ligne(1).execute(tx.connexion()).await.unwrap();
    tx.confirmer().await.unwrap();
    // La revue d'un humain ferme le relevé : plus aucune ligne n'y entre, même celle de l'IA.
    let r = corriger(b, b.c.collaborateur, piece, "{}").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let mut tx = tx_du_dossier(&pool_ia, b).await;
    let e = ligne(2)
        .execute(tx.connexion())
        .await
        .expect_err("ligne ajoutée après la revue");
    assert_eq!(sqlstate(&e).as_deref(), Some("23514"));
    let _ = tx.annuler().await;
    // Jamais de modification ni de suppression, aucun droit d'écriture sur l'import et ses lignes.
    for requete in [
        "UPDATE releve_extrait SET etablissement = 'x'",
        "UPDATE releve_extrait_ligne SET libelle = 'x'",
        "DELETE FROM releve_extrait",
        "DELETE FROM releve_extrait_ligne",
        // Depuis la PR 12b-1 : quatre colonnes d'identifiants de chacune (pièce d'un relevé), jamais
        // le reste.
        "SELECT empreinte_fichier FROM releve_import",
        "SELECT depose_par FROM depot_releve",
        "INSERT INTO ligne_releve DEFAULT VALUES",
        "INSERT INTO releve_import DEFAULT VALUES",
    ] {
        let mut tx = tx_du_dossier(&pool_ia, b).await;
        let e = sqlx::query(requete)
            .execute(tx.connexion())
            .await
            .expect_err(requete);
        assert_eq!(sqlstate(&e).as_deref(), Some("42501"), "{requete}");
        let _ = tx.annuler().await;
    }
}

async fn version_en_tx(tx: &mut api::base::TransactionTenant, extrait: Uuid) -> i32 {
    sqlx::query_scalar("SELECT version FROM releve_extrait WHERE piece_id = $1")
        .bind(extrait)
        .fetch_one(tx.connexion())
        .await
        .unwrap()
}

/// La version ne tient pas à la seule route : un `UPDATE` direct sous le rôle applicatif (qui a
/// `UPDATE (version)` et celui des valeurs lues) ne la fige, ne la recule ni ne la saute.
#[tokio::test]
async fn un_update_direct_ne_fige_ni_ne_recule_la_version() {
    let banc_de_test = banc().await;
    let b = &banc_de_test;
    let extrait = semer(
        b,
        Some(("1000000", "1170000")),
        &LIGNES_COHERENTES,
        ("reussi", None),
        None,
    )
    .await;
    // Relu par un humain (sans quoi l'import est refusé avant toute comparaison de version) :
    // `relue` est la version que l'importeur a lue.
    let r = corriger(b, b.c.collaborateur, extrait, "{}").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let relue = i32::try_from(version_de(b, extrait).await).unwrap();
    assert_eq!(relue, 2);
    // (requête, version attendue ensuite) : chaque `UPDATE` vaut une modification, de +1 exactement.
    for (requete, attendu) in [
        ("UPDATE releve_extrait SET version = 2", relue + 1),
        ("UPDATE releve_extrait SET version = 99", relue + 2),
        ("UPDATE releve_extrait SET version = version", relue + 3),
        (
            "UPDATE releve_extrait SET devise = 'ZZZ', version = 1",
            relue + 4,
        ),
        (
            "UPDATE releve_extrait SET solde_final = 5, version = 0",
            relue + 5,
        ),
    ] {
        let mut tx = tx_du_dossier(&b.env.application, b).await;
        sqlx::query(requete).execute(tx.connexion()).await.unwrap();
        assert_eq!(version_en_tx(&mut tx, extrait).await, attendu, "{requete}");
        tx.confirmer().await.unwrap();
    }
    // Une ligne modifiée seule fait avancer la version, une fois par transaction (même pour
    // plusieurs lignes), sans toucher aux autres colonnes de l'en-tête.
    let mut tx = tx_du_dossier(&b.env.application, b).await;
    sqlx::query("UPDATE releve_extrait_ligne SET libelle = 'modifie'")
        .execute(tx.connexion())
        .await
        .unwrap();
    assert_eq!(version_en_tx(&mut tx, extrait).await, relue + 6);
    sqlx::query("UPDATE releve_extrait_ligne SET montant = 1 WHERE rang = 1")
        .execute(tx.connexion())
        .await
        .unwrap();
    assert_eq!(
        version_en_tx(&mut tx, extrait).await,
        relue + 6,
        "une fois par transaction"
    );
    tx.confirmer().await.unwrap();
    // Un import qui citait la version relue, antérieure à ces modifications directes, est refusé
    // pour ce motif exactement (le relevé est revu : ni `non_revu`, ni un autre refus).
    let compte = caisse(b).await;
    let confirme = r#","sans_controle_solde":true"#;
    let r = importer_v(
        b,
        b.c.collaborateur,
        compte,
        extrait,
        relue.into(),
        confirme,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "releve_extrait_modifie");
    // Avec la version courante, ce refus-là n'a plus lieu.
    let courante = version_de(b, extrait).await;
    assert_eq!(courante, i64::from(relue) + 6);
    let r = importer_v(b, b.c.collaborateur, compte, extrait, courante, confirme).await;
    assert_ne!(code(&r), "releve_extrait_modifie", "{}", r.texte());
}
