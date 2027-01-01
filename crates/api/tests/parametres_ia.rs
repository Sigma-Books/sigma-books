//! Paramètres IA du dossier, lecture et écriture (L4, PR 17-2 ; ADR 0036, amendement de la PR 17-2 ;
//! migration `0701`) : rôles, versions, idempotence, bornes, audit, concurrence, droits de la base.

// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use axum::http::StatusCode;
use commun::banc::{Banc, banc, code};
use commun::code_sql;
use commun::serveur::{Reponse, envoyer, lire};
use commun::{ROLE_IA, creer_cabinet, env, pool_sous_role};
use serde_json::{Value, json};

fn chemin(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/parametres-ia",
        b.c.cabinet, b.c.dossier
    )
}

async fn ecrire(b: &Banc, u: api::base::IdUtilisateur, corps: &Value) -> Reponse {
    envoyer(&b.routeur, &chemin(b), Some(u), &corps.to_string(), None).await
}

async fn voir(b: &Banc, u: api::base::IdUtilisateur) -> Reponse {
    lire(&b.routeur, &chemin(b), Some(u)).await
}

async fn audit(b: &Banc) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE '%parametres_ia%' ORDER BY rang",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

/// Le scénario complet, pour un banc (pays) donné.
async fn scenario(b: &Banc) {
    let admin = b.c.administrateur;
    // Lecture : les quatre rôles du cabinet ; rien n'est réglé (version 0, IA désactivée) ; les valeurs
    // par défaut viennent du paquet de données.
    for u in [admin, b.valideur, b.c.collaborateur, b.auditeur] {
        let r = voir(b, u).await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        let v = r.json();
        assert_eq!(v["version"], 0);
        assert_eq!(v["parametres"]["ia_active_dossier"], false);
        assert_eq!(v["parametres"]["corrections_avant_regle"], Value::Null);
        assert_eq!(v["defauts"]["corrections_avant_regle"], 3);
        assert_eq!(v["defauts"]["regle_seuil_suspension"], 20);
        assert_eq!(v["defauts"]["regle_fenetre_suspension"], 30);
        assert_eq!(v["defauts"]["regle_echantillon_suspension"], 5);
    }
    // Écriture : administrateur seul (Cedar) ; rien ne change pour les autres.
    let corps = json!({"version": 0, "ia_active_dossier": true, "corrections_avant_regle": 5,
                       "regle_seuil_suspension": 10});
    for u in [b.valideur, b.c.collaborateur, b.auditeur] {
        let r = ecrire(b, u, &corps).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    }
    assert_eq!(voir(b, admin).await.json()["version"], 0);
    // Création (version 0) : l'interrupteur et deux réglages ; version 1.
    let r = ecrire(b, admin, &corps).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["version"], 1);
    assert_eq!(v["inchange"], false);
    assert_eq!(v["parametres"]["ia_active_dossier"], true);
    assert_eq!(v["parametres"]["corrections_avant_regle"], 5);
    assert_eq!(v["parametres"]["regle_seuil_suspension"], 10);
    assert_eq!(v["parametres"]["regle_fenetre_suspension"], Value::Null);
    assert_eq!(v["modifie_par"], admin.to_string());
    // Idempotence : le même corps, même sur la version périmée 0, ne change rien (200, inchangé).
    let r = ecrire(b, admin, &corps).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["inchange"], true);
    assert_eq!(r.json()["version"], 1);
    // Version périmée avec un vrai changement : 409, rien d'écrit.
    let r = ecrire(
        b,
        admin,
        &json!({"version": 0, "corrections_avant_regle": 6}),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "parametre_ia_perime");
    assert_eq!(
        voir(b, admin).await.json()["parametres"]["corrections_avant_regle"],
        5
    );
    // Modification sur la bonne version ; `null` revient à la valeur du paquet ; décimaux en texte,
    // listes de restriction, contrôle de montant posé ensemble.
    let r = ecrire(
        b,
        admin,
        &json!({"version": 1, "corrections_avant_regle": null, "ia_active_dossier": false,
                "seuil_immobilisation": "500000.50", "etapes": ["imputation"],
                "fournisseurs": [], "montant_comparables_min": 10,
                "montant_ecarts_types": "2.5", "montant_fenetre_max": 30,
                "engagement_frais_montants": ["100", "250.5"], "engagement_ecart_pourcent": "1.5",
                "doublon_fenetre_jours": 30, "exemples_historique_max": 3}),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["version"], 2);
    let p = &v["parametres"];
    assert_eq!(p["corrections_avant_regle"], Value::Null);
    assert_eq!(p["ia_active_dossier"], false);
    assert_eq!(p["seuil_immobilisation"], "500000.5");
    assert_eq!(p["etapes"], json!(["imputation"]));
    assert_eq!(p["fournisseurs"], json!([]));
    assert_eq!(p["regions"], Value::Null);
    assert_eq!(p["montant_ecarts_types"], "2.5");
    assert_eq!(p["engagement_frais_montants"], json!(["100", "250.5"]));
    assert_eq!(p["engagement_ecart_pourcent"], "1.5");
    // Audit : ancienne et nouvelle valeur de chaque paramètre changé, jamais rien d'autre.
    let entrees = audit(b).await;
    assert_eq!(
        entrees.len(),
        3,
        "création, rejeu, modification : {entrees:?}"
    );
    assert!(entrees[0].contains("ia_active_dossier"), "{}", entrees[0]);
    assert!(
        entrees[0].contains("corrections_avant_regle"),
        "{}",
        entrees[0]
    );
    assert!(entrees[1].contains("rejeu"), "{}", entrees[1]);
    assert!(
        entrees[2].contains("seuil_immobilisation"),
        "{}",
        entrees[2]
    );
    for attendu in [
        "action=ParametrerIaDossier",
        "donnee=version\nvaleur=2",
        "champ=ia_active_dossier\navant=true\napres=false",
        "champ=corrections_avant_regle\navant=5\n",
        "champ=engagement_frais_montants\napres=100,250.5",
    ] {
        assert!(entrees[2].contains(attendu), "{attendu} : {}", entrees[2]);
    }
    assert!(
        entrees[0].contains("champ=regle_seuil_suspension\napres=10"),
        "{}",
        entrees[0]
    );
    // Bornes : les CHECK de la table, `ligne` = rang du paramètre dans la lecture.
    let refus = |corps: Value, ligne: u64| async move {
        let r = ecrire(b, admin, &corps).await;
        assert_eq!(
            r.statut,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{corps} {}",
            r.texte()
        );
        assert_eq!(code(&r), "parametre_ia_invalide", "{corps}");
        assert_eq!(r.json()["ligne"], ligne, "{corps}");
    };
    refus(json!({"version": 2, "corrections_avant_regle": 0}), 17).await;
    refus(json!({"version": 2, "corrections_avant_regle": 101}), 17).await;
    refus(json!({"version": 2, "regle_seuil_suspension": 100}), 18).await;
    refus(json!({"version": 2, "regle_fenetre_suspension": 366}), 19).await;
    refus(json!({"version": 2, "regle_echantillon_suspension": 0}), 20).await;
    refus(json!({"version": 2, "seuil_immobilisation": "0"}), 6).await;
    refus(json!({"version": 2, "seuil_immobilisation": "abc"}), 6).await;
    refus(
        json!({"version": 2, "seuil_immobilisation": "1.123456789"}),
        6,
    )
    .await;
    refus(json!({"version": 2, "seuil_immobilisation": "1e30"}), 6).await;
    // Dépassement de la colonne numérique (`numeric(20, 8)`) : refusé avant l'écriture, avec son rang.
    refus(
        json!({"version": 2, "seuil_immobilisation": "1000000000000"}),
        6,
    )
    .await;
    refus(json!({"version": 2, "montant_ecarts_types": "1000"}), 9).await;
    refus(
        json!({"version": 2, "engagement_ecart_pourcent": "1000"}),
        15,
    )
    .await;
    refus(json!({"version": 2, "exemples_historique_max": 21}), 7).await;
    refus(json!({"version": 2, "doublon_fenetre_jours": 3651}), 11).await;
    refus(json!({"version": 2, "engagement_ecart_pourcent": "51"}), 15).await;
    refus(
        json!({"version": 2, "engagement_frais_montants": ["-1"]}),
        16,
    )
    .await;
    refus(json!({"version": 2, "etapes": ["autre"]}), 4).await;
    refus(json!({"version": 2, "fournisseurs": ["Majuscule"]}), 2).await;
    refus(json!({"version": 2, "classes": ["a\u{0}b"]}), 5).await;
    let trop: Vec<String> = (0..21).map(|i| format!("f{i}")).collect();
    refus(json!({"version": 2, "regions": trop}), 3).await;
    // Le contrôle de montant va ensemble : un seul des trois paramètres est refusé par la base.
    refus(json!({"version": 2, "montant_fenetre_max": null}), 8).await;
    // Refus de forme : champ inconnu, version absente ou négative, type faux, corps illisible (400).
    for corps in [
        json!({"version": 2, "inconnu": 1}),
        json!({"ia_active_dossier": true}),
        json!({"version": -1, "ia_active_dossier": true}),
        json!({"version": 2, "corrections_avant_regle": "3"}),
        json!({"version": 2, "ia_active_dossier": null}),
    ] {
        let r = ecrire(b, admin, &corps).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps} {}", r.texte());
    }
    let r = envoyer(&b.routeur, &chemin(b), Some(admin), "pas du json", None).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    // Rien de tout cela n'a écrit : toujours la version 2 ; les refus n'ont laissé aucune trace.
    assert_eq!(voir(b, admin).await.json()["version"], 2);
    assert_eq!(audit(b).await.len(), 3);
    // Un autre cabinet ne voit ni n'écrit ce dossier : 404 uniforme.
    let autre = creer_cabinet(&b.env.admin, "Cabinet voisin des paramètres").await;
    let hors = format!(
        "/api/cabinets/{}/dossiers/{}/parametres-ia",
        b.c.cabinet, autre.dossier
    );
    for r in [
        lire(&b.routeur, &hors, Some(admin)).await,
        envoyer(&b.routeur, &hors, Some(admin), r#"{"version":0}"#, None).await,
    ] {
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    }
}

#[tokio::test]
async fn les_parametres_ia_se_lisent_et_s_ecrivent_avec_version_et_audit_au_senegal() {
    scenario(&banc().await).await;
}

#[tokio::test]
async fn les_parametres_ia_se_lisent_et_s_ecrivent_avec_version_et_audit_dans_un_autre_pays() {
    use commun::paquets_de_test::registre_cm;
    let annee = time::OffsetDateTime::now_utc().year();
    let registre = registre_cm(&[(
        "2024.1",
        time::Date::from_calendar_date(annee - 1, time::Month::January, 1).unwrap(),
        "15",
    )]);
    scenario(&commun::banc::banc_avec_registre(registre).await).await;
}

#[tokio::test]
async fn deux_ecritures_simultanees_se_serialisent_sur_la_version() {
    // Ligne absente : les deux lisent la version 0, une seule crée, l'autre reçoit 409.
    let b = banc().await;
    let (a1, a2) = (
        json!({"version": 0, "corrections_avant_regle": 4}),
        json!({"version": 0, "corrections_avant_regle": 7}),
    );
    let (x, y) = tokio::join!(
        ecrire(&b, b.c.administrateur, &a1),
        ecrire(&b, b.c.administrateur, &a2)
    );
    let mut statuts = [x.statut, y.statut];
    statuts.sort();
    assert_eq!(
        statuts,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} {}",
        x.texte(),
        y.texte()
    );
    assert_eq!(voir(&b, b.c.administrateur).await.json()["version"], 1);
    // Ligne existante : même issue, une seule écriture passe.
    let (a1, a2) = (
        json!({"version": 1, "regle_seuil_suspension": 30}),
        json!({"version": 1, "regle_seuil_suspension": 40}),
    );
    let (x, y) = tokio::join!(
        ecrire(&b, b.c.administrateur, &a1),
        ecrire(&b, b.c.administrateur, &a2)
    );
    let mut statuts = [x.statut, y.statut];
    statuts.sort();
    assert_eq!(
        statuts,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} {}",
        x.texte(),
        y.texte()
    );
    assert_eq!(voir(&b, b.c.administrateur).await.json()["version"], 2);
}

#[tokio::test]
async fn la_base_reserve_l_ecriture_des_parametres_au_role_applicatif() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet droits des paramètres").await;
    sqlx::query(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, modifie_par, modifie_le) \
         VALUES ($1, $2, $3, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(c.administrateur.uuid())
    .execute(&env.admin)
    .await
    .unwrap();
    // Règle absolue 6 : l'IA ne s'active pas et ne règle pas ses seuils ; aucun rôle hors l'application
    // n'écrit (`42501`, jamais absorbé).
    let ia = pool_sous_role(ROLE_IA).await;
    for sql in [
        "UPDATE parametre_ia_dossier SET ia_active = true",
        "UPDATE parametre_ia_dossier SET corrections_avant_regle = 1",
        "UPDATE parametre_ia_dossier SET regle_seuil_suspension = 99",
        "UPDATE parametre_ia_dossier SET version = version + 1",
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, ia_active) \
         SELECT cabinet_id, dossier_id, true FROM parametre_ia_dossier",
        "DELETE FROM parametre_ia_dossier",
    ] {
        let e = sqlx::query(sql).execute(&ia).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
    }
    // La version d'une ligne créée vaut 1 et ne descend pas sous 1.
    let version: i32 =
        sqlx::query_scalar("SELECT version FROM parametre_ia_dossier WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_one(&env.admin)
            .await
            .unwrap();
    assert_eq!(version, 1);
    let e = sqlx::query("UPDATE parametre_ia_dossier SET version = 0 WHERE dossier_id = $1")
        .bind(c.dossier.uuid())
        .execute(&env.admin)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23514"));
}
