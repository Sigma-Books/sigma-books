//! Application automatique du lettrage par événements (L3, ADR 0034 amendé le 2026-12-08 ; ADR
//! 0022, 0025 point 9, 0032 point 7) : événements déclencheurs (validation d'une écriture
//! touchant un compte lettrable, fin d'import de relevé) sous le paramètre du dossier, exécution
//! par la file en acteur « système », exercices clos exclus, un dossier à la fois, idempotence,
//! audit chaîné sans valeur personnelle. Rejoué avec le pays CD (devise, échelle et fuseau
//! propres) en plus de SN : aucune valeur de pays en dur.
//!
//! Aucun numéro de compte écrit en dur (`commun::referentiel::comptes`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use std::sync::Arc;

use api::base::taches::planifier_lettrage_automatique;
use api::base::{ContexteTenant, ouvrir_transaction};
use api::serveur::routes::lettrage::evenements::{Applicateur, ReglagesEvenements};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, aujourd, banc, caisse};
use commun::brouillard::{journal_de_saisie, ligne};
use commun::referentiel::comptes;
use commun::releves::{corps_profil, releve_annee};
use commun::serveur::{EN_TETE_UTILISATEUR, HorlogeTest, ORIGINE, appeler, envoyer};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// La file est unique pour l'instance : un test à la fois la manipule.
static FILE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn vider_la_file(admin: &PgPool) {
    sqlx::query(
        "UPDATE tache SET etat = 'terminee', termine_le = now(), reserve_jusqua = NULL, \
                          prise = NULL \
         WHERE etat <> 'terminee'",
    )
    .execute(admin)
    .await
    .unwrap();
}

fn lettrage(b: &Banc, suffixe: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/lettrage{suffixe}",
        b.c.cabinet, b.c.dossier
    )
}

async fn parametrer(b: &Banc, application: bool) {
    let r = envoyer(
        &b.routeur,
        &lettrage(b, "/regles"),
        Some(b.c.administrateur),
        &json!({"combinaison": true, "lignes_max": 6, "budget": 100_000,
                "application_automatique": application})
        .to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
}

/// Valide par les routes une écriture du jour : ligne 1 au compte collectif pour `tiers`, ligne 2
/// à la caisse ; rend son identifiant.
async fn ecriture(b: &Banc, libelle: &str, sens: &str, montant: &str, tiers: Uuid) -> Uuid {
    let oppose = if sens == "debit" { "credit" } else { "debit" };
    let corps = json!({
        "journal": journal_de_saisie(),
        "date": aujourd(),
        "libelle": libelle,
        "lignes": [
            serde_json::from_str::<Value>(&format!(
                r#"{{"compte":"{}","sens":"{sens}","montant":"{montant}","tiers":"{tiers}"}}"#,
                comptes().collectif
            ))
            .unwrap(),
            serde_json::from_str::<Value>(&ligne(caisse(), oppose, montant)).unwrap(),
        ],
    })
    .to_string();
    let (id, version) = b.pret_avec(&corps).await;
    let r = b.valider(id, version).await;
    assert!(r.statut.is_success(), "{}", r.texte());
    r.json()["id"].as_str().unwrap().parse().unwrap()
}

/// Écriture validée hors de tout compte lettrable : caisse contre caisse n'est pas admis, on
/// utilise donc deux comptes sans tiers (caisse et sous-compte fixe).
async fn ecriture_non_lettrable(b: &Banc) {
    let corps = json!({
        "journal": journal_de_saisie(),
        "date": aujourd(),
        "libelle": "Sans tiers",
        "lignes": [
            serde_json::from_str::<Value>(&ligne(caisse(), "debit", "10")).unwrap(),
            serde_json::from_str::<Value>(&ligne(
                &commun::referentiel::sous_compte_fixe().to_string(), "credit", "10")).unwrap(),
        ],
    })
    .to_string();
    let (id, version) = b.pret_avec(&corps).await;
    let r = b.valider(id, version).await;
    assert!(r.statut.is_success(), "{}", r.texte());
}

async fn taches(b: &Banc) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT etat, sujet, derniere_issue FROM tache \
         WHERE nature = 'lettrage' AND dossier_cible = $1 ORDER BY cree_le",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

async fn en_attente(b: &Banc) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM tache WHERE nature = 'lettrage' AND dossier_cible = $1 \
         AND etat = 'en_attente'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

async fn lettrages(b: &Banc) -> Vec<(String, String, Option<Uuid>)> {
    sqlx::query_as(
        "SELECT lettre, origine, auteur FROM lettrage WHERE dossier_id = $1 ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

fn applicateur(b: &Banc) -> Applicateur {
    Applicateur::new(
        b.env.application.clone(),
        Arc::new(HorlogeTest::default()),
        ReglagesEvenements::default(),
    )
}

/// Empreinte de toutes les écritures validées et de leurs lignes du dossier.
async fn instantane_valide(b: &Banc) -> String {
    sqlx::query_scalar(
        "SELECT md5(COALESCE(string_agg(t, '|' ORDER BY t), '')) FROM ( \
           SELECT e::text AS t FROM ecriture_validee e WHERE dossier_id = $1 \
           UNION ALL SELECT l::text FROM ecriture_validee_ligne l WHERE dossier_id = $1) x",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

/// Planifie la tâche dans une transaction de tenant ordinaire (comme les événements).
async fn planifier(b: &Banc) -> bool {
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let n = planifier_lettrage_automatique(&mut tx).await.unwrap();
    tx.confirmer().await.unwrap();
    n
}

/// Le parcours complet, pour le banc `b` (pays de son dossier) : événement, paramètre, acteur
/// système, audit, idempotence.
async fn parcours(b: &Banc) {
    let t = b.f.tiers;
    // Sans paramètre (désactivé par défaut) : la validation ne planifie rien.
    let f = ecriture(b, "Facture FA-0042", "debit", "1000", t).await;
    assert_eq!(taches(b).await.len(), 0);
    assert!(!planifier(b).await);

    // Paramètre activé : une écriture sans compte lettrable ne planifie rien, une validation qui
    // touche le compte collectif en planifie une seule, quelle que soit leur nombre.
    parametrer(b, true).await;
    ecriture_non_lettrable(b).await;
    assert_eq!(taches(b).await.len(), 0);
    let r = ecriture(b, "Virement facture FA-0042 reçu", "credit", "1000", t).await;
    assert_eq!(en_attente(b).await, 1);
    let autre = ecriture(b, "Vente du marché", "debit", "700", t).await;
    assert_eq!(
        en_attente(b).await,
        1,
        "une seule tâche en attente par dossier"
    );
    let (etat, sujet, _) = taches(b).await.remove(0);
    assert_eq!((etat.as_str(), sujet.as_str()), ("en_attente", "evenement"));
    // Aucune écriture validée n'est lettrée avant le passage de la file.
    assert_eq!(lettrages(b).await.len(), 0);
    let avant = instantane_valide(b).await;

    // Passage de la file : un lettrage, origine automatique, sans auteur.
    let bilan = applicateur(b).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages, bilan.erreurs), (1, 1, 0));
    assert_eq!(
        lettrages(b).await,
        vec![("A".to_owned(), "automatique".to_owned(), None)]
    );
    let t0 = taches(b).await.remove(0);
    assert_eq!(
        (t0.0.as_str(), t0.2.as_deref()),
        ("terminee", Some("appliquee"))
    );
    // Règle absolue 5 : aucune écriture validée touchée.
    assert_eq!(instantane_valide(b).await, avant);
    let _ = (f, r, autre);

    // Audit chaîné : acteur « système », action propre, aucune valeur personnelle.
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%AppliquerLettrageParEvenement%' ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert!(entrees.len() >= 2, "{entrees:?}");
    assert!(entrees.iter().any(|e| e.contains("ressource=lettrage:")));
    assert!(entrees.iter().any(|e| e.contains("lettrage_application")));
    assert!(entrees.iter().any(|e| e.contains("declencheur")));
    for e in &entrees {
        assert!(e.to_lowercase().contains("systeme"), "{e}");
        verifier_sans_valeur_metier(
            e,
            &[
                "Facture FA-0042",
                "Virement facture",
                "Vente du marché",
                "Tiers fixe",
            ],
            &["1000", "700"],
        );
    }

    // Idempotence : un nouvel événement sans nouvelle paire ne lettre rien de plus.
    assert!(planifier(b).await);
    let bilan = applicateur(b).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages, bilan.erreurs), (1, 0, 0));
    assert_eq!(lettrages(b).await.len(), 1);
    assert_eq!(applicateur(b).passer().await.unwrap().prises, 0);

    // Paramètre retiré avant le passage : rien n'est appliqué (relu sous le verrou du dossier).
    ecriture(b, "Encaissement espèces", "credit", "700", t).await;
    assert_eq!(en_attente(b).await, 1);
    parametrer(b, false).await;
    let bilan = applicateur(b).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages), (1, 0));
    assert_eq!(lettrages(b).await.len(), 1);
    let derniere = taches(b).await.pop().unwrap();
    assert_eq!(derniere.2.as_deref(), Some("desactive"));
    // Et plus aucun événement ne planifie.
    ecriture(b, "Autre", "debit", "5", t).await;
    assert_eq!(en_attente(b).await, 0);
}

#[tokio::test]
async fn evenements_et_application_par_la_file_au_senegal() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    parcours(&b).await;
}

/// Même parcours dans un dossier d'un autre pays : devise de tenue, échelle et fuseau propres.
#[tokio::test]
async fn evenements_et_application_par_la_file_dans_un_autre_pays() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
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
    parcours(&b).await;
}

/// Une paire dans un exercice clos n'est jamais appliquée par événement ; celle de l'exercice
/// ouvert l'est.
#[tokio::test]
async fn exercices_clos_exclus() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let t = b.f.tiers;
    ecriture(&b, "Vente de N", "debit", "500", t).await;
    ecriture(&b, "Règlement de N", "credit", "500", t).await;
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/exercices/suivant",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        "{}",
        Some(10),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let debut_suivant: time::Date = sqlx::query_scalar(
        "SELECT debut FROM exercice WHERE dossier_id = $1 ORDER BY debut DESC LIMIT 1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    for sens in ["debit", "credit"] {
        commun::lettrage::ecriture_lettrable_datee(
            &b.env.admin,
            b.c.cabinet,
            b.c.dossier,
            b.c.administrateur,
            t,
            sens,
            debut_suivant + time::Duration::days(10),
        )
        .await;
    }
    b.sql(&format!(
        "UPDATE periode SET statut = 'cloturee', statut_par = '{}', statut_le = now() \
         WHERE dossier_id = $1 AND debut < '{debut_suivant}'",
        b.c.administrateur
    ))
    .await;
    b.sql(&format!(
        "UPDATE exercice SET statut = 'cloture' WHERE dossier_id = $1 AND debut < '{debut_suivant}'"
    ))
    .await;
    parametrer(&b, true).await;
    assert!(planifier(&b).await);
    let bilan = applicateur(&b).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages, bilan.erreurs), (1, 1, 0));
    // Seule la paire de l'exercice ouvert est lettrée : la paire de N reste ouverte.
    let lettres: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT k.debit_ecriture_id FROM lettrage_lien k WHERE k.dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(lettres.len(), 1);
    let date: time::Date =
        sqlx::query_scalar("SELECT date_comptable FROM ecriture_validee WHERE id = $1")
            .bind(lettres[0].0)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert!(date >= debut_suivant);
}

/// Un dossier à la fois : deux dossiers de deux cabinets, chacun son lettrage, sa tâche, son
/// audit ; rien ne passe de l'un à l'autre.
#[tokio::test]
async fn un_dossier_a_la_fois_sous_rls() {
    let _verrou = FILE.lock().await;
    let a = banc().await;
    let c = banc().await;
    vider_la_file(&a.env.admin).await;
    for b in [&a, &c] {
        parametrer(b, true).await;
        ecriture(b, "Facture FA-7", "debit", "100", b.f.tiers).await;
        ecriture(b, "Règlement facture FA-7", "credit", "100", b.f.tiers).await;
        assert_eq!(en_attente(b).await, 1);
    }
    // Un passage sur les deux : deux prises, un lettrage chacun, dans son propre dossier.
    let bilan = applicateur(&a).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages, bilan.erreurs), (2, 2, 0));
    for b in [&a, &c] {
        assert_eq!(lettrages(b).await.len(), 1);
        let audit: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_dossier WHERE dossier_id = $1 \
             AND contenu LIKE '%AppliquerLettrageParEvenement%'",
        )
        .bind(b.c.dossier.uuid())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        assert!(audit >= 2);
    }
    // Les lettrages du dossier A ne citent que des écritures du dossier A.
    let etrangers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM lettrage_lien k WHERE k.dossier_id = $1 AND NOT EXISTS ( \
           SELECT 1 FROM ecriture_validee e WHERE e.dossier_id = k.dossier_id \
              AND e.id = k.debit_ecriture_id)",
    )
    .bind(a.c.dossier.uuid())
    .fetch_one(&a.env.admin)
    .await
    .unwrap();
    assert_eq!(etrangers, 0);
}

/// Une tâche de lettrage n'est visible que de sa cible, et un tenant ne la modifie pas (RLS de la
/// file, ADR 0022 point 2).
#[tokio::test]
async fn la_tache_est_isolee_par_la_rls_de_la_file() {
    let _verrou = FILE.lock().await;
    let a = banc().await;
    let c = banc().await;
    vider_la_file(&a.env.admin).await;
    parametrer(&a, true).await;
    assert!(planifier(&a).await);
    let mut tx = ouvrir_transaction(
        &c.env.application,
        ContexteTenant::dossier(c.c.cabinet, c.c.dossier, c.c.administrateur),
    )
    .await
    .unwrap();
    let vues: i64 = sqlx::query_scalar("SELECT count(*) FROM tache WHERE nature = 'lettrage'")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(vues, 0);
    let modifiees = sqlx::query(
        "UPDATE tache SET etat = 'terminee', termine_le = now() WHERE nature = 'lettrage'",
    )
    .execute(tx.connexion())
    .await;
    assert!(modifiees.is_err() || modifiees.unwrap().rows_affected() == 0);
    tx.annuler().await.unwrap();
    assert_eq!(en_attente(&a).await, 1);
}

/// Fin d'un import de relevé : des lignes nouvelles planifient le passage (sous le paramètre du
/// dossier) ; sans le paramètre, rien.
#[tokio::test]
async fn la_fin_d_un_import_de_releve_planifie_le_passage() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let compte =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let base = format!(
        "/api/cabinets/{}/dossiers/{}/releves",
        b.c.cabinet, b.c.dossier
    );
    let r = envoyer(
        &b.routeur,
        &format!("{base}/profils"),
        Some(b.valideur),
        &corps_profil("Banque"),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let profil = r.json()["id"].as_str().unwrap().to_owned();
    let depot_de = async |marque: &str| {
        let requete = Request::post(format!("{base}/comptes/{compte}/depots"))
            .header("origin", ORIGINE)
            .header("sec-fetch-site", "same-origin")
            .header("x-sigma-csrf", "1")
            .header("content-type", "text/csv")
            .header(EN_TETE_UTILISATEUR, b.c.collaborateur.to_string())
            .body(Body::from(releve_annee(marque).into_bytes()))
            .unwrap();
        let r = appeler(&b.routeur, requete).await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
        r.json()["id"].as_str().unwrap().to_owned()
    };
    let importer = async |depot: &str| {
        let r = envoyer(
            &b.routeur,
            &format!("{base}/depots/{depot}/imports/{profil}"),
            Some(b.c.collaborateur),
            "",
            None,
        )
        .await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    };
    // Sans paramètre : aucune tâche.
    let d1 = depot_de("un").await;
    importer(&d1).await;
    assert_eq!(taches(&b).await.len(), 0);
    // Avec le paramètre : une tâche, prise puis terminée par la file.
    parametrer(&b, true).await;
    let d2 = depot_de("deux").await;
    importer(&d2).await;
    assert_eq!(en_attente(&b).await, 1);
    let bilan = applicateur(&b).passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.lettrages, bilan.erreurs), (1, 0, 0));
    assert_eq!(taches(&b).await.remove(0).2.as_deref(), Some("appliquee"));
    // Aucune écriture ni brouillon n'est issu de l'import ni du passage (règle absolue 6).
    assert_eq!(b.compter("ecriture_validee").await, 0);
}
