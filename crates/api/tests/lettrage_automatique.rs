//! Lettrage automatique (L3-19, PR 9b de `docs/lots/L3.md` ; ADR 0032 point 7 ; spec §10.1) :
//! propositions dans l'ordre des règles sans rien inscrire, proposition validée par la route du
//! lettrage manuel, application automatique sous paramètre du dossier (désactivée par défaut),
//! paramétrage versionné en ajout seul, tiers résolu, pagination, concurrence sous le verrou du
//! compte, RLS avec le rôle applicatif, audit sans valeur personnelle.
//!
//! Aucun numéro de compte écrit en dur (`commun::referentiel::comptes`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use api::base::referentiel::TypeTiers;
use api::base::{ContexteTenant, IdUtilisateur, ouvrir_transaction};
use axum::http::StatusCode;
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, aujourd, banc, caisse, code};
use commun::brouillard::{journal_de_saisie, ligne};
use commun::referentiel::comptes;
use commun::serveur::{Reponse, envoyer, lire};
use compta_core::TexteCourt;
use serde_json::{Value, json};
use uuid::Uuid;

fn chemin(b: &Banc, suffixe: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/lettrage{suffixe}",
        b.c.cabinet, b.c.dossier
    )
}

/// Identifiant du compte collectif des tiers de test.
async fn collectif(b: &Banc) -> Uuid {
    sqlx::query_scalar("SELECT id FROM compte WHERE dossier_id = $1 AND numero = $2")
        .bind(b.c.dossier.uuid())
        .bind(comptes().collectif.to_string())
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

/// Valide par les routes une écriture du jour de libellé `libelle` : ligne 1 au compte collectif
/// pour `tiers`, au sens `sens`, ligne 2 à la caisse ; rend son identifiant.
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

async fn facture(b: &Banc, libelle: &str, montant: &str, tiers: Uuid) -> Uuid {
    ecriture(b, libelle, "debit", montant, tiers).await
}

async fn reglement(b: &Banc, libelle: &str, montant: &str, tiers: Uuid) -> Uuid {
    ecriture(b, libelle, "credit", montant, tiers).await
}

async fn propositions(b: &Banc, parametres: &str) -> Value {
    let r = lire(
        &b.routeur,
        &chemin(
            b,
            &format!("/comptes/{}/propositions{parametres}", collectif(b).await),
        ),
        Some(b.c.collaborateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

async fn parametrer(b: &Banc, u: IdUtilisateur, corps: &Value) -> Reponse {
    envoyer(
        &b.routeur,
        &chemin(b, "/regles"),
        Some(u),
        &corps.to_string(),
        None,
    )
    .await
}

fn regles(combinaison: bool, application: bool) -> Value {
    json!({"combinaison": combinaison, "lignes_max": 6, "budget": 100_000,
           "application_automatique": application})
}

async fn appliquer(b: &Banc, u: IdUtilisateur, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &chemin(b, &format!("/comptes/{}/application", collectif(b).await)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn lettrer(b: &Banc, u: IdUtilisateur, lignes: &[Uuid], proposition: bool) -> Reponse {
    let corps = json!({
        "lignes": lignes.iter().map(|e| json!({"ecriture": e.to_string(), "position": 1}))
            .collect::<Vec<_>>(),
        "proposition": proposition,
    });
    envoyer(
        &b.routeur,
        &chemin(b, "/lettrages"),
        Some(u),
        &corps.to_string(),
        None,
    )
    .await
}

/// Écritures (ligne 1) d'une proposition, triées.
fn ecritures_de(p: &Value) -> Vec<String> {
    let mut v: Vec<String> = p["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["ecriture"].as_str().unwrap().to_owned())
        .collect();
    v.sort();
    v
}

fn triees(ids: &[Uuid]) -> Vec<String> {
    let mut v: Vec<String> = ids.iter().map(ToString::to_string).collect();
    v.sort();
    v
}

/// Un autre tiers client du dossier (code de la production, sans l'API).
async fn autre_tiers(b: &Banc, nom: &str) -> Uuid {
    let id = Uuid::new_v4();
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    api::base::tiers::creer(
        &mut tx,
        &api::base::tiers::NouveauTiers {
            id,
            code: None,
            nom: TexteCourt::parse(nom).unwrap(),
            genre: TypeTiers::Client,
            compte_collectif: comptes().collectif.clone(),
            devise: None,
            assujetti_tva: false,
            soumis_retenue: false,
        },
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    id
}

/// Jeu commun : référence (1 000), montant exact (700), combinaison (300 + 200 = 500) et une
/// ambiguïté (deux factures de 100, un règlement de 100).
struct Jeu {
    ref_f: Uuid,
    ref_r: Uuid,
    exact_f: Uuid,
    exact_r: Uuid,
    comb: [Uuid; 3],
    ambigu: [Uuid; 3],
}

async fn jeu(b: &Banc, t: Uuid) -> Jeu {
    Jeu {
        ref_f: facture(b, "Facture FA-0042", "1000", t).await,
        ref_r: reglement(b, "Virement facture FA-0042 reçu", "1000", t).await,
        exact_f: facture(b, "Vente du marché", "700", t).await,
        exact_r: reglement(b, "Encaissement espèces", "700", t).await,
        comb: [
            facture(b, "Vente lot A", "300", t).await,
            facture(b, "Vente lot B", "200", t).await,
            reglement(b, "Virement global", "500", t).await,
        ],
        ambigu: [
            facture(b, "Vente lot C", "100", t).await,
            facture(b, "Vente lot D", "100", t).await,
            reglement(b, "Petit virement", "100", t).await,
        ],
    }
}

async fn compter_lettrages(b: &Banc) -> i64 {
    b.compter("lettrage").await
}

#[tokio::test]
async fn propositions_dans_l_ordre_des_regles_sans_rien_inscrire() {
    let b = banc().await;
    let t = b.f.tiers;
    let j = jeu(&b, t).await;
    let p = propositions(&b, "").await;
    assert_eq!(p["version_regles"], 0, "{p}");
    let liste = p["propositions"].as_array().unwrap();
    assert_eq!(liste.len(), 3, "{p}");
    assert_eq!(liste[0]["regle"], "reference");
    assert_eq!(ecritures_de(&liste[0]), triees(&[j.ref_f, j.ref_r]));
    assert_eq!(liste[1]["regle"], "montant_exact");
    assert_eq!(ecritures_de(&liste[1]), triees(&[j.exact_f, j.exact_r]));
    assert_eq!(liste[2]["regle"], "combinaison");
    assert_eq!(ecritures_de(&liste[2]), triees(&j.comb));
    for x in liste {
        assert_eq!(x["tiers"], t.to_string());
    }
    // Deux factures de 100 pour un règlement de 100 : ambigu, rien de proposé (unicité
    // réciproque), l'ambiguïté est rendue.
    let ambigues = p["ambiguites"].as_array().unwrap();
    assert!(
        ambigues
            .iter()
            .any(|a| a["regle"] == "montant_exact"
                && a["candidats"].as_array().unwrap().len() == 2),
        "{p}"
    );
    assert!(
        !liste
            .iter()
            .any(|x| ecritures_de(x).contains(&j.ambigu[2].to_string()))
    );
    assert_eq!(p["groupes"].as_array().unwrap().len(), 1);
    assert_eq!(p["groupes"][0]["epuise"], false);
    assert!(p["suivant"].is_null());
    // Rien n'est inscrit ; le calcul est déterministe.
    assert_eq!(compter_lettrages(&b).await, 0);
    assert_eq!(propositions(&b, "").await, p);
    // Combinaison désactivée par le paramétrage : seules les règles 1 et 2.
    let r = parametrer(&b, b.c.administrateur, &regles(false, false)).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let p = propositions(&b, "").await;
    assert_eq!(p["version_regles"], 1);
    assert_eq!(p["propositions"].as_array().unwrap().len(), 2, "{p}");
    // L'auditeur ne demande pas de propositions (`Lettrer`).
    let r = lire(
        &b.routeur,
        &chemin(
            &b,
            &format!("/comptes/{}/propositions", collectif(&b).await),
        ),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn proposition_validee_par_la_route_du_lettrage_manuel() {
    let b = banc().await;
    let t = b.f.tiers;
    let j = jeu(&b, t).await;
    // Une proposition, validée : origine `proposition_validee`, mêmes contrôles que le manuel.
    let r = lettrer(&b, b.c.collaborateur, &j.comb, true).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["origine"], "proposition_validee");
    assert_eq!(r.json()["total"], true);
    // Une sélection qui n'est pas une proposition : 409, rien d'écrit ; la même en manuel passe.
    let partielle = [j.ambigu[0], j.ambigu[2]];
    let r = lettrer(&b, b.c.collaborateur, &partielle, true).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "lettrage_proposition_perimee");
    assert_eq!(compter_lettrages(&b).await, 1);
    // Les contrôles du lettrage manuel passent avant : une ligne soldée reste 409 précis.
    let r = lettrer(&b, b.c.collaborateur, &[j.comb[0], j.comb[2]], true).await;
    assert_eq!(code(&r), "lettrage_ligne_soldee");
    let r = lettrer(&b, b.c.collaborateur, &partielle, false).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["origine"], "manuelle");
    // La facture D reste seule au débit : les deux propositions de tête subsistent.
    let p = propositions(&b, "").await;
    assert_eq!(p["propositions"].as_array().unwrap().len(), 2, "{p}");
    let auteurs: Vec<Option<Uuid>> =
        sqlx::query_scalar("SELECT auteur FROM lettrage WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    assert!(auteurs.iter().all(Option::is_some));
}

#[tokio::test]
async fn application_automatique_seulement_sous_parametre_du_dossier() {
    let b = banc().await;
    let t = b.f.tiers;
    let j = jeu(&b, t).await;
    // Désactivée par défaut (spec §10.1).
    let r = appliquer(&b, b.c.collaborateur, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "lettrage_automatique_desactive");
    // Le collaborateur ne paramètre pas (`ParametrerLettrage`) ; le valideur, oui.
    let r = parametrer(&b, b.c.collaborateur, &regles(true, true)).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let r = parametrer(&b, b.valideur, &regles(true, true)).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["version"], 1);
    assert_eq!(r.json()["application_automatique"], true);
    let avant = instantane_valide(&b).await;
    let r = appliquer(&b, b.c.collaborateur, "{}").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    let lettrages = v["lettrages"].as_array().unwrap();
    assert_eq!(lettrages.len(), 3, "{v}");
    assert_eq!(v["origine"], "automatique");
    let regles_appliquees: Vec<&str> = lettrages
        .iter()
        .map(|l| l["regle"].as_str().unwrap())
        .collect();
    assert_eq!(
        regles_appliquees,
        ["reference", "montant_exact", "combinaison"]
    );
    // Origine `automatique`, sans auteur (acteur `systeme`) ; lettres suivies.
    let lus: Vec<(String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT lettre, origine, auteur FROM lettrage WHERE dossier_id = $1 ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        lus,
        ["A", "B", "C"]
            .map(|l| (l.to_owned(), "automatique".to_owned(), None))
            .to_vec()
    );
    // Aucune écriture validée touchée ; l'ambiguïté reste ouverte ; rejouer n'ajoute rien.
    assert_eq!(instantane_valide(&b).await, avant);
    let r = appliquer(&b, b.c.collaborateur, "{}").await;
    assert_eq!(r.json()["lettrages"], json!([]), "{}", r.texte());
    assert_eq!(compter_lettrages(&b).await, 3);
    let _ = j.ambigu;
    // L'auditeur n'applique pas.
    let r = appliquer(&b, b.auditeur, "{}").await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    // Audit : une entrée par lettrage, sans valeur personnelle.
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1          AND (contenu LIKE '%ressource=lettrage:%' OR contenu LIKE '%ressource=regle_lettrage:%')          ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 4, "{entrees:?}");
    for e in &entrees {
        verifier_sans_valeur_metier(
            e,
            &["Facture FA-0042", "Vente lot A", "Tiers fixe"],
            &["1000", "700"],
        );
    }
    assert!(entrees[1].contains("automatique") && entrees[1].contains("reference"));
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

#[tokio::test]
async fn parametrage_versionne_en_ajout_seul_et_borne() {
    let b = banc().await;
    let r = lire(&b.routeur, &chemin(&b, "/regles"), Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        r.json(),
        json!({"id": b.c.dossier.uuid().to_string(), "version": 0, "combinaison": true,
               "lignes_max": 6, "budget": 100_000, "application_automatique": false,
               "cree_par": null, "cree_le": null})
    );
    for (lignes, budget) in [(7, 10), (1, 10), (6, 100_001), (6, 0)] {
        let r = parametrer(
            &b,
            b.c.administrateur,
            &json!({"combinaison": true, "lignes_max": lignes, "budget": budget,
                    "application_automatique": false}),
        )
        .await;
        assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
        assert_eq!(code(&r), "lettrage_regles_invalides");
    }
    let r = parametrer(&b, b.c.administrateur, &json!({"combinaison": true})).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    for attendue in 1..=2 {
        let r = parametrer(&b, b.c.administrateur, &regles(attendue == 1, false)).await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
        assert_eq!(r.json()["version"], attendue);
    }
    let r = lire(&b.routeur, &chemin(&b, "/regles"), Some(b.c.collaborateur)).await;
    assert_eq!(r.json()["version"], 2);
    assert_eq!(r.json()["combinaison"], false);
    // Ajout seul pour le rôle applicatif ; RLS : un autre dossier ne voit rien.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    for requete in [
        "UPDATE regle_lettrage SET application_automatique = true",
        "DELETE FROM regle_lettrage",
    ] {
        let e = sqlx::query(requete)
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("permission denied"), "{e}");
        tx.annuler().await.unwrap();
        tx = ouvrir_transaction(
            &b.env.application,
            ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
        )
        .await
        .unwrap();
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM regle_lettrage")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(n, 2);
    tx.annuler().await.unwrap();
    let autre = banc().await;
    let mut tx = ouvrir_transaction(
        &autre.env.application,
        ContexteTenant::dossier(autre.c.cabinet, autre.c.dossier, autre.c.administrateur),
    )
    .await
    .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM regle_lettrage")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(n, 0);
    // Insérer dans le dossier de A depuis le contexte de B : refusé par la RLS.
    let e = sqlx::query(
        "INSERT INTO regle_lettrage (cabinet_id, dossier_id, version, combinaison, lignes_max, \
         budget, application_automatique, cree_par, cree_le) \
         VALUES ($1, $2, 3, true, 6, 10, true, $3, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(autre.c.administrateur.uuid())
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert!(e.to_string().contains("row-level security"), "{e}");
    tx.annuler().await.unwrap();
}

#[tokio::test]
async fn groupes_par_tiers_resolu_et_pages() {
    let b = banc().await;
    let t = b.f.tiers;
    let s = autre_tiers(&b, "Doublon du client").await;
    let u = autre_tiers(&b, "Troisième client").await;
    // Facture sur la cible, règlement sur la source : rapprochés après la fusion seulement.
    let f = facture(&b, "Vente au doublon", "400", t).await;
    let r = reglement(&b, "Règlement reçu", "400", s).await;
    let fu = facture(&b, "Vente U", "250", u).await;
    let ru = reglement(&b, "Règlement U", "250", u).await;
    let p = propositions(&b, "").await;
    assert_eq!(p["propositions"].as_array().unwrap().len(), 1, "{p}");
    assert_eq!(p["groupes"].as_array().unwrap().len(), 3);
    let rep = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/tiers/{s}/fusion",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        &format!(r#"{{"cible":"{t}","motif":"Doublon constaté"}}"#),
        None,
    )
    .await;
    assert!(rep.statut.is_success(), "{}", rep.texte());
    // Deux groupes (t et u), une page chacun.
    let p1 = propositions(&b, "?limite=1").await;
    let suivant = p1["suivant"].as_str().unwrap().to_owned();
    let p2 = propositions(&b, &format!("?limite=1&apres={suivant}")).await;
    assert!(p2["suivant"].is_null(), "{p2}");
    let mut vues: Vec<Vec<String>> = [&p1, &p2]
        .iter()
        .flat_map(|p| {
            p["propositions"]
                .as_array()
                .unwrap()
                .iter()
                .map(ecritures_de)
        })
        .collect();
    vues.sort();
    let mut attendues = vec![triees(&[f, r]), triees(&[fu, ru])];
    attendues.sort();
    assert_eq!(vues, attendues);
    // Filtre par tiers : la source rend le groupe de la cible.
    let ps = propositions(&b, &format!("?tiers={s}")).await;
    assert_eq!(ps["propositions"][0]["tiers"], t.to_string());
    assert_eq!(ecritures_de(&ps["propositions"][0]), triees(&[f, r]));
    // Paramètres stricts.
    let c = collectif(&b).await;
    for invalide in ["?limite=0", "?apres=x", "?inconnu=1"] {
        let rep = lire(
            &b.routeur,
            &chemin(&b, &format!("/comptes/{c}/propositions{invalide}")),
            Some(b.c.collaborateur),
        )
        .await;
        assert_eq!(rep.statut, StatusCode::BAD_REQUEST, "{invalide}");
    }
}

/// Transaction du rôle applicatif qui tient le verrou du compte de la ligne `(ecriture, 1)`
/// (compteur `FOR UPDATE`), et son pid.
async fn tenir_le_compte(b: &Banc, ecriture: Uuid) -> (api::base::TransactionTenant, i32) {
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert!(
        api::base::lettrage::verrouiller_compte_de_ligne(&mut tx, ecriture, 1)
            .await
            .unwrap()
            .is_some()
    );
    (tx, pid)
}

/// Attend (sans mesure de durée) que `n` connexions au moins attendent un verrou tenu, directement
/// ou par une file d'attente, par la connexion `pid`.
async fn attendre_bloques(b: &Banc, pid: i32, n: i64) {
    loop {
        let bloques: i64 = sqlx::query_scalar(
            "WITH RECURSIVE bloques (pid) AS ( \
               SELECT pid FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)) \
               UNION \
               SELECT a.pid FROM pg_stat_activity a \
                 JOIN bloques x ON x.pid = ANY(pg_blocking_pids(a.pid))) \
             SELECT count(*) FROM bloques",
        )
        .bind(pid)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        if bloques >= n {
            return;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn application_et_lettrage_concurrents_se_suivent_sous_le_compteur() {
    let b = banc().await;
    let t = b.f.tiers;
    let r = parametrer(&b, b.c.administrateur, &regles(true, true)).await;
    assert_eq!(r.statut, StatusCode::CREATED);

    // 1. Lettrage manuel puis application automatique de la même paire, dans cet ordre dans la
    // file du verrou du compte (le second ne part qu'une fois le premier observé bloqué) : le
    // manuel passe ; l'application, calculée avant les verrous, revalide le groupe sous eux et
    // écarte la proposition périmée.
    let f = facture(&b, "Vente concurrente", "900", t).await;
    let g = reglement(&b, "Règlement concurrent", "900", t).await;
    let paire = [f, g];
    // Compteur du compte créé d'abord : sinon les deux attendent l'insertion du compteur par la
    // transaction qui le tient (attente sur la transaction, sans file ordonnée).
    let (h, _) = tenir_le_compte(&b, f).await;
    h.confirmer().await.unwrap();
    let (h, pid) = tenir_le_compte(&b, f).await;
    let (x, y, ()) = tokio::join!(
        lettrer(&b, b.valideur, &paire, false),
        async {
            attendre_bloques(&b, pid, 1).await;
            appliquer(&b, b.c.collaborateur, "{}").await
        },
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::OK, "{}", y.texte());
    assert_eq!(y.json()["lettrages"], json!([]), "{}", y.texte());
    assert_eq!(y.json()["perimees"], 1);
    assert_eq!(compter_lettrages(&b).await, 1);

    // 2. Deux validations de la même proposition, dans cet ordre : la première passe, la seconde
    // trouve les lignes soldées (contrôle du lettrage manuel, avant la proposition).
    let f = facture(&b, "Vente bis", "650", t).await;
    let g = reglement(&b, "Règlement bis", "650", t).await;
    let (paire, inverse) = ([f, g], [g, f]);
    let (h, pid) = tenir_le_compte(&b, f).await;
    let (x, y, ()) = tokio::join!(
        lettrer(&b, b.c.collaborateur, &paire, true),
        async {
            attendre_bloques(&b, pid, 1).await;
            lettrer(&b, b.valideur, &inverse, true).await
        },
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::CONFLICT, "{}", y.texte());
    assert_eq!(code(&y), "lettrage_ligne_soldee");
    assert_eq!(compter_lettrages(&b).await, 2);

    // 3. Application seule, chevauchée par un verrou tenu : elle attend puis applique.
    let f = facture(&b, "Vente ter", "333", t).await;
    let g = reglement(&b, "Règlement ter", "333", t).await;
    let (h, pid) = tenir_le_compte(&b, f).await;
    let (y, ()) = tokio::join!(appliquer(&b, b.c.collaborateur, "{}"), async {
        attendre_bloques(&b, pid, 1).await;
        h.confirmer().await.unwrap();
    });
    assert_eq!(
        y.json()["lettrages"].as_array().unwrap().len(),
        1,
        "{}",
        y.texte()
    );
    let _ = g;
    assert_eq!(compter_lettrages(&b).await, 3);
    // Aucun résiduel négatif.
    let depasses: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ecriture_validee_ligne l WHERE l.dossier_id = $1 AND l.montant < \
         (SELECT COALESCE(sum(k.montant), 0) FROM lettrage_lien k WHERE k.dossier_id = l.dossier_id \
          AND ((k.debit_ecriture_id, k.debit_position) = (l.ecriture_id, l.position) \
               OR (k.credit_ecriture_id, k.credit_position) = (l.ecriture_id, l.position)) \
          AND NOT EXISTS (SELECT 1 FROM lettrage_rupture x WHERE x.lettrage_id = k.lettrage_id))",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(depasses, 0);
}

/// Jeu synthétique inséré en bloc par le super-utilisateur : `tiers` tiers, `ecritures`
/// écritures validées de deux lignes (ligne 1 : compte collectif, tiers ; ligne 2 : caisse).
async fn jeu_synthetique(b: &Banc, tiers: i32, ecritures: i32) {
    let (cabinet, dossier) = (b.c.cabinet.uuid(), b.c.dossier.uuid());
    sqlx::query(
        "INSERT INTO tiers (cabinet_id, dossier_id, id, nom, type, compte_collectif, actif, code) \
         SELECT $1, $2, gen_random_uuid(), 'Client ' || i, 'client', $3, true, \
                'M' || lpad(i::text, 6, '0') \
         FROM generate_series(1, $4) AS i",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(comptes().collectif.to_string())
    .bind(tiers)
    .execute(&b.env.admin)
    .await
    .unwrap();
    let code = journal_de_saisie();
    sqlx::query(
        "WITH j AS (SELECT id FROM journal WHERE dossier_id = $2 AND code = $3), \
              x AS (SELECT id FROM exercice WHERE dossier_id = $2 ORDER BY debut LIMIT 1) \
         INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
             sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
             empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         SELECT $1, $2, gen_random_uuid(), (SELECT id FROM j), (SELECT id FROM x), i, \
                $3 || '-2025-' || lpad(i::text, 6, '0'), \
                DATE '2025-01-01' + (i % 330), 'Facture F' || (i / 2), 1, 'fictif', \
                sha256(i::text::bytea), sha256((i - 1)::text::bytea), i, $4, \
                DATE '2025-01-01' + (i % 330), now() \
         FROM generate_series(1, $5) AS i",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(&code)
    .bind(b.c.administrateur.uuid())
    .bind(ecritures)
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "WITH t AS (SELECT id, row_number() OVER (ORDER BY id) - 1 AS k FROM tiers \
                    WHERE dossier_id = $2 AND code LIKE 'M%'), \
              e AS (SELECT id, rang FROM ecriture_validee WHERE dossier_id = $2) \
         INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant, tiers_id) \
         SELECT $1, $2, e.id, p.position, \
                CASE p.position WHEN 1 THEN $3 ELSE $4 END, \
                CASE WHEN (e.rang % 2 = 0) = (p.position = 1) THEN 'credit' ELSE 'debit' END, \
                100 + (e.rang / 2) % 900, \
                CASE p.position WHEN 1 THEN (SELECT id FROM t WHERE k = (e.rang / 2) % $5) END \
         FROM e CROSS JOIN (VALUES (1::int2), (2::int2)) AS p (position)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(comptes().collectif.to_string())
    .bind(caisse())
    .bind(i64::from(tiers))
    .execute(&b.env.admin)
    .await
    .unwrap();
    // Statistiques à jour des grandes tables (comme après l'autovacuum) ; `compte`, petite et
    // dotée d'un bloc, reste sans statistiques : c'est le cas mesuré à 7 s par la PR 10 (#271).
    for table in ["ecriture_validee", "ecriture_validee_ligne", "tiers"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("ANALYZE {table}")))
            .execute(&b.env.admin)
            .await
            .unwrap();
    }
}

/// Lignes relues par un oracle naïf (jointure simple, super-utilisateur, filtrée par dossier),
/// dans l'ordre (rang, position) : (écriture, position, rang, numéro, date, compte, numéro du
/// compte, sens, montant canonique, devise, tiers).
type LigneOracle = (
    Uuid,
    i16,
    i64,
    String,
    time::Date,
    Uuid,
    String,
    String,
    String,
    Option<String>,
    Option<Uuid>,
);

async fn oracle_lignes(b: &Banc, refs: &[(Uuid, i16)]) -> Vec<LigneOracle> {
    let (ecritures, positions): (Vec<Uuid>, Vec<i16>) = refs.iter().copied().unzip();
    let lues: Vec<LigneOracle> = sqlx::query_as(
        "SELECT l.ecriture_id, l.position, e.rang, e.numero, e.date_comptable, c.id, \
                    l.compte_numero, l.sens, l.montant::text, l.devise, l.tiers_id \
             FROM ecriture_validee_ligne l \
             JOIN ecriture_validee e ON e.dossier_id = l.dossier_id AND e.id = l.ecriture_id \
             JOIN compte c ON c.dossier_id = l.dossier_id AND c.numero = l.compte_numero \
             WHERE l.dossier_id = $1 AND (l.ecriture_id, l.position) IN \
                   (SELECT * FROM unnest($2::uuid[], $3::int2[])) \
             ORDER BY e.rang, l.position",
    )
    .bind(b.c.dossier.uuid())
    .bind(&ecritures)
    .bind(&positions)
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    lues.into_iter()
        .map(|mut l| {
            l.8 = api::base::brouillard::decimal_canonique(&l.8);
            l
        })
        .collect()
}

fn vers_oracle(lues: &[api::base::lettrage::LigneLue]) -> Vec<LigneOracle> {
    lues.iter()
        .map(|l| {
            (
                l.ecriture_id,
                l.position,
                l.rang,
                l.numero.clone(),
                l.date,
                l.compte_id,
                l.compte.clone(),
                l.sens.clone(),
                l.montant.clone(),
                l.devise.as_ref().map(|d| d.code.clone()),
                l.tiers,
            )
        })
        .collect()
}

/// La lecture réécrite (`base::lettrage::lignes`) rend exactement ce que rend un oracle naïf,
/// dans le même ordre ; les échéances effectives lues en bloc égalent celles de l'implémentation
/// de la PR 9a (une lecture par écriture), révisions comprises.
#[tokio::test]
async fn lignes_et_echeances_egales_aux_implementations_de_reference() {
    let b = banc().await;
    let t = b.f.tiers;
    let s = autre_tiers(&b, "Client second").await;
    let mut ecritures = Vec::new();
    for (i, (sens, tiers)) in [("debit", t), ("credit", s), ("debit", s), ("credit", t)]
        .into_iter()
        .enumerate()
    {
        ecritures.push(
            ecriture(
                &b,
                &format!("Écriture {i}"),
                sens,
                &format!("{}", 100 + i),
                tiers,
            )
            .await,
        );
    }
    // Une révision d'échéance sur la première écriture.
    let nouvelle = commun::brouillard::texte_date(
        commun::brouillard::aujourd_hui() + time::Duration::days(45),
    );
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/echeances/{}/revisions",
            b.c.cabinet, b.c.dossier, ecritures[0]
        ),
        Some(b.c.collaborateur),
        &json!({"position": 1, "nouvelle_echeance": nouvelle, "motif": "Report accordé"})
            .to_string(),
        None,
    )
    .await;
    assert!(r.statut.is_success(), "{}", r.texte());
    // Une écriture d'un autre dossier, une référence inconnue, des doublons, dans le désordre.
    let autre = banc().await;
    let etrangere = ecriture(&autre, "Ailleurs", "debit", "5", autre.f.tiers).await;
    let mut refs: Vec<(Uuid, i16)> = ecritures
        .iter()
        .rev()
        .flat_map(|e| [(*e, 2), (*e, 1)])
        .collect();
    refs.extend([
        (ecritures[1], 1),
        (etrangere, 1),
        (Uuid::new_v4(), 1),
        (ecritures[2], 9),
    ]);
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let lues = api::base::lettrage::lignes(&mut tx, &refs).await.unwrap();
    let oracle = oracle_lignes(&b, &refs).await;
    assert_eq!(oracle.len(), 8);
    assert_eq!(vers_oracle(&lues), oracle);
    for jours in [0, 30, 90] {
        let date = commun::brouillard::aujourd_hui() + time::Duration::days(jours);
        let bloc =
            api::serveur::routes::lettrage::echeances_effectives_pour_test(&mut tx, &lues, date)
                .await
                .unwrap();
        let reference =
            api::serveur::routes::lettrage::echeances_effectives_reference(&mut tx, &lues, date)
                .await
                .unwrap();
        assert_eq!(bloc.len(), 4, "une échéance par ligne de tiers");
        assert_eq!(bloc, reference, "au jour {date}");
    }
    tx.annuler().await.unwrap();
}

/// Une proposition dont une ligne est dans un exercice clos n'est jamais appliquée
/// automatiquement (le lettrage ne pourrait plus être rompu) : elle reste proposée avec
/// l'avertissement `lettrage_non_rompable` et se valide à la main.
#[tokio::test]
async fn application_ecarte_les_propositions_d_un_exercice_clos() {
    let b = banc().await;
    let t = b.f.tiers;
    // Paire de N (tiers fixe), par les routes.
    let f = facture(&b, "Vente de N", "500", t).await;
    let g = reglement(&b, "Règlement de N", "500", t).await;
    // N+1 ouvert, paire d'un autre tiers datée dans N+1.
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
    let u = autre_tiers(&b, "Client de N+1").await;
    let mut suivantes = Vec::new();
    for sens in ["debit", "credit"] {
        suivantes.push(
            commun::lettrage::ecriture_lettrable_datee(
                &b.env.admin,
                b.c.cabinet,
                b.c.dossier,
                b.c.administrateur,
                u,
                sens,
                debut_suivant + time::Duration::days(10),
            )
            .await,
        );
    }
    // N clos.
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
    let p = propositions(&b, "").await;
    let liste = p["propositions"].as_array().unwrap();
    assert_eq!(liste.len(), 2, "{p}");
    let de_n = liste
        .iter()
        .find(|x| ecritures_de(x) == triees(&[f, g]))
        .unwrap();
    assert_eq!(de_n["avertissements"], json!(["lettrage_non_rompable"]));
    let de_suivant = liste
        .iter()
        .find(|x| ecritures_de(x) == triees(&suivantes))
        .unwrap();
    assert_eq!(de_suivant["avertissements"], json!([]));
    let r = parametrer(&b, b.c.administrateur, &regles(true, true)).await;
    assert_eq!(r.statut, StatusCode::CREATED);
    let r = appliquer(&b, b.c.collaborateur, "{}").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        r.json()["lettrages"].as_array().unwrap().len(),
        1,
        "{}",
        r.texte()
    );
    assert_eq!(r.json()["non_rompables"], 1);
    assert_eq!(compter_lettrages(&b).await, 1);
    // À la main : accepté, averti.
    let r = lettrer(&b, b.c.collaborateur, &[f, g], true).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["avertissements"], json!(["lettrage_non_rompable"]));
}

/// Pire cas de la combinaison, à taille réduite (toujours lancé) : budget du dossier abaissé, un
/// groupe qui l'épuise ; la recherche s'arrête au budget et le dit.
#[tokio::test]
async fn budget_de_combinaison_epuise_et_signale() {
    let b = banc().await;
    let t = b.f.tiers;
    let r = parametrer(
        &b,
        b.c.administrateur,
        &json!({"combinaison": true, "lignes_max": 6, "budget": 2_000,
                "application_automatique": true}),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    for i in 0..14 {
        facture(&b, "Vente", &(1_000 + 7 * i).to_string(), t).await;
    }
    reglement(&b, "Règlement", "999999", t).await;
    let p = propositions(&b, "").await;
    assert_eq!(p["propositions"], json!([]), "{p}");
    assert_eq!(p["groupes"][0]["epuise"], true);
    assert_eq!(p["groupes"][0]["evaluations"]["combinaison"], 2_000);
    // L'application ne lettre rien et le dit.
    let r = appliquer(&b, b.c.collaborateur, "{}").await;
    assert_eq!(r.json()["lettrages"], json!([]), "{}", r.texte());
}

/// Mesure (non bloquante, jamais lancée en CI) : `base::lettrage::lignes` sur 10 000
/// références. `cargo test -p api --all-features --test lettrage_automatique -- --ignored
/// --nocapture mesure`.
#[tokio::test]
#[ignore = "mesure de performance, lancée à la main"]
async fn mesure_lecture_de_10000_lignes() {
    let b = banc().await;
    jeu_synthetique(&b, 2_000, 10_000).await;
    let refs: Vec<(Uuid, i16)> = sqlx::query_as(
        "SELECT ecriture_id, position FROM ecriture_validee_ligne \
         WHERE dossier_id = $1 AND position = 1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(refs.len(), 10_000);
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    for essai in 1..=7 {
        let debut = std::time::Instant::now();
        let lues = api::base::lettrage::lignes(&mut tx, &refs).await.unwrap();
        println!(
            "base::lettrage::lignes, essai {essai} : {} lignes lues en {:?}",
            lues.len(),
            debut.elapsed()
        );
        assert_eq!(lues.len(), 10_000);
    }
    // Mêmes lignes, même ordre que l'oracle naïf.
    let lues = api::base::lettrage::lignes(&mut tx, &refs).await.unwrap();
    assert_eq!(vers_oracle(&lues), oracle_lignes(&b, &refs).await);
    tx.annuler().await.unwrap();
}

/// Mesure (non bloquante, jamais lancée en CI ; plan L3, critère « Performance ») : propositions
/// et application automatique sur 50 000 écritures (100 000 lignes, dont 50 000 de tiers sur le
/// compte collectif, 10 000 tiers), par pages de 100 groupes, puis un groupe qui épuise son
/// budget de combinaison. N'affirme aucune durée.
#[tokio::test]
#[ignore = "mesure de performance, lancée à la main"]
async fn mesure_propositions_100000_lignes() {
    let b = banc().await;
    jeu_synthetique(&b, 10_000, 50_000).await;
    let debut = std::time::Instant::now();
    let mut apres = String::new();
    let (mut pages, mut nombre) = (0, 0);
    loop {
        let p = propositions(&b, &format!("?limite=100{apres}")).await;
        pages += 1;
        nombre += p["propositions"].as_array().unwrap().len();
        match p["suivant"].as_str() {
            Some(s) => apres = format!("&apres={s}"),
            None => break,
        }
    }
    println!(
        "propositions : {pages} pages de 100 groupes, {nombre} propositions en {:?}",
        debut.elapsed()
    );
    let r = parametrer(&b, b.c.administrateur, &regles(true, true)).await;
    assert_eq!(r.statut, StatusCode::CREATED);
    let debut = std::time::Instant::now();
    let r = appliquer(&b, b.c.collaborateur, r#"{"limite":100}"#).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    println!(
        "application automatique, une page de 100 groupes : {} lettrages en {:?}",
        r.json()["lettrages"].as_array().unwrap().len(),
        debut.elapsed()
    );
    // Pire cas de la combinaison (dossier neuf : le jeu synthétique n'a pas de chaîne réelle) :
    // un tiers, 60 factures de montants distincts, un règlement qu'aucune combinaison n'atteint
    // (budget épuisé).
    let b = banc().await;
    let t = b.f.tiers;
    for i in 0..60 {
        facture(&b, "Vente", &(1_000 + 7 * i).to_string(), t).await;
    }
    reglement(&b, "Règlement", "1", t).await;
    reglement(&b, "Règlement", "999999", t).await;
    let debut = std::time::Instant::now();
    let p = propositions(&b, &format!("?tiers={t}")).await;
    println!(
        "groupe de 62 lignes : épuisé {}, évaluations {}, en {:?}",
        p["groupes"][0]["epuise"],
        p["groupes"][0]["evaluations"],
        debut.elapsed()
    );
}
