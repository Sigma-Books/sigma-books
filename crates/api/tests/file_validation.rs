//! File de validation (L4, PR 16a ; ADR 0039 point 6 ; spec §8.7 et §20) : les propositions de l'IA
//! au brouillard, avec le niveau, les raisons et les alertes **portés par la base**, et leur
//! éligibilité à la validation par lot **calculée par l'API**.
//!
//! Validation par lot des « élevés » (PR 16a-2) : éligibilité **rejouée sous verrou**, résultat par
//! brouillon, rejeu, concurrence, dérive entre l'affichage et la validation.
//!
//! Isolation des routes par rôle, dossier et cabinet : `tests/isolation/brouillard.rs`.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use api::base::{IdCabinet, IdDossier};
use axum::http::StatusCode;
use commun::banc::{Banc, banc, code};
use commun::brouillard::{Proposition, proposer_ia, saisie};
use commun::creer_cabinet;
use commun::serveur::{envoyer, lire};
use serde_json::Value;
use uuid::Uuid;

/// Écrit, comme le pipeline, une proposition de l'IA (voir `commun::brouillard::proposer_ia`).
/// Rend (brouillon, pièce).
async fn proposer(b: &Banc, p: &Proposition<'_>) -> (Uuid, Uuid) {
    proposer_dans(b, b.c.cabinet, b.c.dossier, b.f.journal, b.f.tiers, p).await
}

async fn proposer_dans(
    b: &Banc,
    cabinet: IdCabinet,
    dossier: IdDossier,
    journal: Uuid,
    tiers: Uuid,
    p: &Proposition<'_>,
) -> (Uuid, Uuid) {
    proposer_ia(
        &b.env.admin,
        &b.env.application,
        (cabinet, dossier, b.c.administrateur),
        (journal, tiers),
        p,
    )
    .await
}

fn chemin(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/file-validation",
        b.c.cabinet, b.c.dossier
    )
}

async fn file(b: &Banc, parametres: &str) -> Value {
    let r = lire(
        &b.routeur,
        &format!("{}{parametres}", chemin(b)),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

fn ligne(page: &Value, brouillon: Uuid) -> &Value {
    page["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["brouillon"] == brouillon.to_string())
        .unwrap_or_else(|| panic!("proposition {brouillon} absente : {page}"))
}

fn motifs(p: &Value) -> Vec<&str> {
    p["motifs_ineligibilite"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn la_file_rend_le_niveau_les_raisons_et_l_eligibilite_portes_par_la_base() {
    let b = banc().await;
    let (eleve, piece) = proposer(&b, &Proposition::default()).await;
    let (moyen, _) = proposer(
        &b,
        &Proposition {
            niveau: "moyen",
            ..Proposition::default()
        },
    )
    .await;
    let (alerte, _) = proposer(
        &b,
        &Proposition {
            alertes: &["tiers_nouveau"],
            ..Proposition::default()
        },
    )
    .await;
    // Un brouillon humain n'est jamais dans la file.
    let humain = b.creer(&saisie("Saisie humaine", None)).await;

    let page = file(&b, "").await;
    assert_eq!(page["propositions"].as_array().unwrap().len(), 3, "{page}");
    assert!(page["suivant"].is_null());
    assert!(
        page["propositions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["brouillon"] != humain.to_string())
    );

    let p = ligne(&page, eleve);
    assert_eq!(p["niveau"], "eleve");
    assert_eq!(
        p["raisons"],
        serde_json::json!(["regle_validee", "tiers_connu"])
    );
    assert_eq!(p["alertes"], serde_json::json!([]));
    assert_eq!(p["origine_imputation"], "historique");
    assert_eq!(p["piece"], piece.to_string());
    assert_eq!(p["etat_piece"], "proposee");
    assert_eq!(p["tiers"], b.f.tiers.to_string());
    assert_eq!(p["total_debit"], "1000");
    assert_eq!(p["version"], 1);
    assert_eq!(p["eligible_lot"], true, "{p}");
    assert_eq!(motifs(p), Vec::<&str>::new());
    // Le libellé est rendu tel quel : texte non fiable, jamais interprété par l'API.
    assert_eq!(
        p["libelle"],
        "<img src=x onerror=alert(1)> Facture proposée"
    );

    let p = ligne(&page, moyen);
    assert_eq!(
        (p["niveau"].as_str(), p["eligible_lot"].as_bool()),
        (Some("moyen"), Some(false))
    );
    assert_eq!(motifs(p), ["niveau_non_eleve"]);

    let p = ligne(&page, alerte);
    assert_eq!(p["eligible_lot"], false);
    assert_eq!(p["alertes"], serde_json::json!(["tiers_nouveau"]));
    assert_eq!(motifs(p), ["alertes_presentes"]);
}

#[tokio::test]
async fn ce_qui_change_apres_la_proposition_rend_inelligible() {
    let b = banc().await;
    let (retouche, _) = proposer(&b, &Proposition::default()).await;
    let (a_revoir, _) = proposer(&b, &Proposition::default()).await;
    let (doublon, piece_doublon) = proposer(&b, &Proposition::default()).await;
    let (retraitee, _) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "analysee", "classee", "extraite"],
            ..Proposition::default()
        },
    )
    .await;
    let (quarantaine, _) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "quarantaine"],
            ..Proposition::default()
        },
    )
    .await;
    let (archive, _) = proposer(&b, &Proposition::default()).await;
    let toutes = file(&b, "").await;
    for id in [retouche, a_revoir, doublon, retraitee, quarantaine, archive] {
        assert_eq!(
            ligne(&toutes, id)["eligible_lot"],
            retraitee != id && quarantaine != id,
            "{id}"
        );
    }

    // Retouche humaine (nouvelle version, un contributeur de plus) : le niveau inscrit ne vaut plus.
    let r = envoyer(
        &b.routeur,
        &format!("{}/{retouche}/modification", b.base()),
        Some(b.c.collaborateur),
        &saisie("Retouchée", Some(1)),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Drapeau « à revoir ».
    let r = envoyer(
        &b.routeur,
        &format!("{}/{a_revoir}/a-revoir", b.base()),
        Some(b.valideur),
        "{}",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Doublon proposé depuis, sans décision.
    let autre =
        commun::pieces::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let (x, y) = if piece_doublon < autre {
        (piece_doublon, autre)
    } else {
        (autre, piece_doublon)
    };
    sqlx::query(
        "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
         proposition, cree_le) VALUES ($1, $2, $3, $4, 2, 'logique_probable', 'fusion', now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(x)
    .bind(y)
    .execute(&b.env.admin)
    .await
    .unwrap();
    // Tiers archivé.
    sqlx::query(
        "UPDATE tiers SET actif = false, motif_archivage = 'archivé', archive_le = now(), \
         archive_par = $2 WHERE id = $1",
    )
    .bind(b.f.tiers)
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();

    let page = file(&b, "").await;
    assert_eq!(
        motifs(ligne(&page, retouche)),
        ["retouche_humaine", "tiers_inutilisable"]
    );
    assert_eq!(
        motifs(ligne(&page, a_revoir)),
        ["a_revoir", "tiers_inutilisable"]
    );
    assert_eq!(
        motifs(ligne(&page, doublon)),
        ["tiers_inutilisable", "doublon_en_attente"]
    );
    assert_eq!(ligne(&page, doublon)["doublons_en_attente"], 1);
    assert_eq!(
        motifs(ligne(&page, retraitee)),
        ["tiers_inutilisable", "piece_non_proposee"]
    );
    assert_eq!(
        motifs(ligne(&page, quarantaine)),
        ["tiers_inutilisable", "piece_non_proposee"]
    );
    assert_eq!(ligne(&page, quarantaine)["etat_piece"], "quarantaine");
    assert_eq!(motifs(ligne(&page, archive)), ["tiers_inutilisable"]);
    for p in page["propositions"].as_array().unwrap() {
        assert_eq!(p["eligible_lot"], false);
    }
}

#[tokio::test]
async fn la_file_se_pagine_par_curseur() {
    let b = banc().await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(proposer(&b, &Proposition::default()).await.0);
    }
    ids.sort();
    let p1 = file(&b, "?limite=2").await;
    assert_eq!(p1["propositions"].as_array().unwrap().len(), 2);
    let suivant = p1["suivant"].as_str().expect("page suivante").to_owned();
    let p2 = file(&b, &format!("?limite=2&apres={suivant}")).await;
    assert_eq!(p2["propositions"].as_array().unwrap().len(), 1);
    assert!(p2["suivant"].is_null());
    // Même date comptable : l'ordre est celui de l'identifiant.
    let lus: Vec<String> = [p1, p2]
        .iter()
        .flat_map(|p| p["propositions"].as_array().unwrap().clone())
        .map(|p| p["brouillon"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(lus, ids.iter().map(ToString::to_string).collect::<Vec<_>>());
}

#[tokio::test]
async fn les_parametres_invalides_sont_refuses() {
    let b = banc().await;
    for mauvais in [
        "?limite=0",
        "?limite=101",
        "?apres=hier",
        "?autre=1",
        "?limite=1&limite=2",
    ] {
        let r = lire(
            &b.routeur,
            &format!("{}{mauvais}", chemin(&b)),
            Some(b.c.administrateur),
        )
        .await;
        assert_eq!(
            r.statut,
            StatusCode::BAD_REQUEST,
            "{mauvais} : {}",
            r.texte()
        );
        assert_eq!(code(&r), "requete_invalide", "{mauvais}");
    }
}

#[tokio::test]
async fn la_file_d_un_dossier_ne_montre_rien_d_un_autre_dossier_ni_d_un_autre_cabinet() {
    let b = banc().await;
    let (a, _) = proposer(&b, &Proposition::default()).await;
    // Autre dossier du même cabinet : il a sa propre proposition, invisible depuis le dossier de `a`.
    let f = commun::referentiel::doter(
        &b.env.application,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    let (autre_dossier, _) = proposer_dans(
        &b,
        b.c.cabinet,
        b.c.autre_dossier,
        f.journal,
        f.tiers,
        &Proposition::default(),
    )
    .await;
    // Autre cabinet.
    let c2 = creer_cabinet(&b.env.admin, "Autre cabinet").await;
    let f2 = commun::referentiel::doter(
        &b.env.application,
        c2.cabinet,
        c2.dossier,
        c2.administrateur,
    )
    .await;
    let (autre_cabinet, _) = proposer_dans(
        &b,
        c2.cabinet,
        c2.dossier,
        f2.journal,
        f2.tiers,
        &Proposition::default(),
    )
    .await;

    let page = file(&b, "").await;
    let ids: Vec<&str> = page["propositions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["brouillon"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [a.to_string()]);
    assert!(!page.to_string().contains(&autre_dossier.to_string()));
    assert!(!page.to_string().contains(&autre_cabinet.to_string()));
}

/// Paire de pièces proposée en doublon (couche 2), dans l'ordre canonique.
async fn proposer_doublon(b: &Banc, x: Uuid, y: Uuid, proposition: &str) {
    let (a, z) = if x < y { (x, y) } else { (y, x) };
    sqlx::query(
        "INSERT INTO doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche, motif, \
         proposition, cree_le) VALUES ($1, $2, $3, $4, 2, 'logique_probable', $5, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(a)
    .bind(z)
    .bind(proposition)
    .execute(&b.env.admin)
    .await
    .unwrap();
}

/// Décision humaine sur la paire, rendue du point de vue de la pièce `piece`.
async fn decider(b: &Banc, piece: Uuid, autre: Uuid, decision: &str, conservee: Option<Uuid>) {
    let conservee = conservee.map_or(String::new(), |c| format!(r#","conservee":"{c}""#));
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{piece}/doublons/decision",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        &format!(
            r#"{{"autre":"{autre}","couche":2,"decision":"{decision}","motif":"Décision du test"{conservee}}}"#
        ),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

#[tokio::test]
async fn un_doublon_decide_ne_bloque_plus_mais_une_fusion_exclut_la_piece_absorbee() {
    let b = banc().await;
    let (garde, piece_garde) = proposer(&b, &Proposition::default()).await;
    let (absorbe, piece_absorbee) = proposer(&b, &Proposition::default()).await;
    let (d1, piece_d1) = proposer(&b, &Proposition::default()).await;
    let (d2, piece_d2) = proposer(&b, &Proposition::default()).await;
    let (lien_a, piece_lien_a) = proposer(&b, &Proposition::default()).await;
    let (lien_b, piece_lien_b) = proposer(&b, &Proposition::default()).await;
    proposer_doublon(&b, piece_garde, piece_absorbee, "fusion").await;
    proposer_doublon(&b, piece_d1, piece_d2, "fusion").await;
    proposer_doublon(&b, piece_lien_a, piece_lien_b, "lien").await;

    // Avant toute décision : les six sont inéligibles (doublon sans décision).
    let page = file(&b, "").await;
    for id in [garde, absorbe, d1, d2, lien_a, lien_b] {
        assert_eq!(motifs(ligne(&page, id)), ["doublon_en_attente"], "{id}");
    }

    // Fusion : A garde, B est absorbée dans le brouillon de A.
    decider(&b, piece_garde, piece_absorbee, "fusion", Some(piece_garde)).await;
    // « Distinct » et « lien » : les deux documents restent deux documents.
    decider(&b, piece_d1, piece_d2, "distinct", None).await;
    decider(&b, piece_lien_a, piece_lien_b, "lien", None).await;

    let page = file(&b, "").await;
    // Le brouillon propre à la pièce absorbée n'est plus éligible : l'humain vient de déclarer
    // son document en double d'un autre.
    assert_eq!(motifs(ligne(&page, absorbe)), ["piece_absorbee"]);
    assert_eq!(ligne(&page, absorbe)["doublons_en_attente"], 0);
    // La pièce conservée : la fusion a joint l'autre pièce à son brouillon (version 2, retouché par
    // l'humain qui a décidé) : inéligible pour cette seule raison, pas comme « absorbé ».
    assert_eq!(motifs(ligne(&page, garde)), ["retouche_humaine"]);
    assert_eq!(ligne(&page, garde)["version"], 2);
    // `distinct` et `lien` : décidés, donc éligibles, aucune retouche.
    for id in [d1, d2, lien_a, lien_b] {
        let p = ligne(&page, id);
        assert_eq!(p["eligible_lot"], true, "{id} : {p}");
        assert_eq!(p["doublons_en_attente"], 0);
    }
}

#[tokio::test]
async fn un_tiers_inactif_meme_sans_archivage_rend_inelligible() {
    let b = banc().await;
    let (id, _) = proposer(&b, &Proposition::default()).await;
    assert_eq!(ligne(&file(&b, "").await, id)["eligible_lot"], true);
    sqlx::query("UPDATE tiers SET actif = false WHERE id = $1")
        .bind(b.f.tiers)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let page = file(&b, "").await;
    assert_eq!(motifs(ligne(&page, id)), ["tiers_inutilisable"]);
}

// --- Validation par lot des « élevés » (PR 16a-2) ------------------------------------------------

fn chemin_lot(b: &Banc) -> String {
    format!("{}/validation-par-lot", chemin(b))
}

async fn lot_eleves(
    b: &Banc,
    u: api::base::IdUtilisateur,
    anciennete: Option<i64>,
    elements: &[(Uuid, i32)],
) -> commun::serveur::Reponse {
    let liste: Vec<String> = elements
        .iter()
        .map(|(id, v)| format!(r#"{{"brouillon":"{id}","version":{v}}}"#))
        .collect();
    envoyer(
        &b.routeur,
        &chemin_lot(b),
        Some(u),
        &format!(r#"{{"brouillons":[{}]}}"#, liste.join(",")),
        anciennete,
    )
    .await
}

/// Résultat du brouillon `id` dans la réponse d'un lot accepté : (résultat, numéro présent).
fn resultat(r: &Value, id: Uuid) -> (String, bool) {
    let e = r["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["brouillon"] == id.to_string())
        .unwrap_or_else(|| panic!("élément {id} absent : {r}"));
    (
        e["resultat"].as_str().unwrap().to_owned(),
        e["numero"].as_str().is_some(),
    )
}

/// Refus d'un lot refusé (`409 lot_refuse`), dans l'ordre de la réponse : (brouillon, code).
fn refus(r: &commun::serveur::Reponse) -> Vec<(Uuid, String)> {
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let j = r.json();
    assert_eq!(j["erreur"], "lot_refuse", "{j}");
    j["refus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["ecriture"].as_str().unwrap().parse().unwrap(),
                x["code"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

async fn nombre_d_ecritures(b: &Banc) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ecriture_validee WHERE dossier_id = $1")
        .bind(b.c.dossier.uuid())
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

/// Tout ce qu'un lot refusé ne doit pas toucher : écritures, brouillons, tête de chaîne, compteurs
/// (première valeur) et journal d'audit du dossier (seconde).
async fn etat_du_dossier(b: &Banc) -> (String, i64) {
    let d = b.c.dossier.uuid();
    let admin = &b.env.admin;
    let ecritures = nombre_d_ecritures(b).await;
    let brouillons: i64 =
        sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE dossier_id = $1")
            .bind(d)
            .fetch_one(admin)
            .await
            .unwrap();
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_dossier WHERE dossier_id = $1")
            .bind(d)
            .fetch_one(admin)
            .await
            .unwrap();
    let tete: Option<String> =
        sqlx::query_scalar("SELECT row_to_json(t)::text FROM chaine_tete t WHERE dossier_id = $1")
            .bind(d)
            .fetch_optional(admin)
            .await
            .unwrap();
    let compteurs: String = sqlx::query_scalar(
        "SELECT coalesce(json_agg(row_to_json(c) ORDER BY journal_id, exercice_id)::text, '[]') \
         FROM compteur_ecriture c WHERE dossier_id = $1",
    )
    .bind(d)
    .fetch_one(admin)
    .await
    .unwrap();
    (
        format!("{ecritures}|{brouillons}|{tete:?}|{compteurs}"),
        audits,
    )
}

#[tokio::test]
async fn le_lot_valide_les_eleves_et_rejoue_sans_rien_ecrire() {
    let b = banc().await;
    let (e1, _) = proposer(&b, &Proposition::default()).await;
    let (e2, _) = proposer(&b, &Proposition::default()).await;
    let (e3, _) = proposer(&b, &Proposition::default()).await;
    // L'éligibilité affichée est celle que le lot reconnaît.
    let page = file(&b, "").await;
    assert_eq!(ligne(&page, e1)["eligible_lot"], true);

    let r = lot_eleves(&b, b.valideur, None, &[(e2, 1), (e1, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["valides"].clone(), j["deja_valides"].clone()),
        (2.into(), 0.into())
    );
    // L'ordre de la réponse est celui de la requête.
    assert_eq!(j["elements"][0]["brouillon"], e2.to_string());
    assert_eq!(resultat(&j, e1), ("valide".into(), true));
    assert_eq!(resultat(&j, e2), ("valide".into(), true));
    // Les validés sont des écritures : le brouillon disparaît, le troisième reste.
    assert_eq!(nombre_d_ecritures(&b).await, 2);
    let restants: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM brouillon WHERE dossier_id = $1")
        .bind(b.c.dossier.uuid())
        .fetch_all(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(restants, [e3]);
    // Audit : une entrée par validation et une de synthèse qui liste les identifiants validés.
    let audits: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let lots: Vec<&String> = audits
        .iter()
        .filter(|a| a.contains("validation_lot_eleves"))
        .collect();
    assert_eq!(lots.len(), 3, "{lots:?}");
    let synthese = lots
        .iter()
        .find(|a| a.contains("donnee=demandes"))
        .expect("synthèse");
    assert!(synthese.contains(&e1.to_string()) && synthese.contains(&e2.to_string()));
    assert!(!synthese.contains(&e3.to_string()));
    assert!(audits.iter().all(|a| !a.contains("Facture proposée")));

    // Rejeu intégral : idempotent, `200` sans nouvelle écriture (la trace de synthèse suffit).
    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(&b, b.valideur, None, &[(e1, 1), (e2, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["valides"].clone(), j["deja_valides"].clone()),
        (0.into(), 2.into())
    );
    assert_eq!(resultat(&j, e1), ("deja_valide".into(), false));
    let apres = etat_du_dossier(&b).await;
    assert_eq!(apres.0, avant.0);
    assert_eq!(apres.1, avant.1 + 1, "seule la synthèse est inscrite");

    // Rejeu partiel : le déjà validé est reconnu, le nouveau est validé.
    let r = lot_eleves(&b, b.valideur, None, &[(e1, 1), (e3, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(resultat(&j, e1).0, "deja_valide");
    assert_eq!(resultat(&j, e3), ("valide".into(), true));
    assert_eq!(nombre_d_ecritures(&b).await, 3);
}

#[tokio::test]
async fn un_seul_refus_n_ecrit_rien_et_le_409_les_liste_tous() {
    let b = banc().await;
    let (bon1, _) = proposer(&b, &Proposition::default()).await;
    let (bon2, _) = proposer(&b, &Proposition::default()).await;
    let (perime, _) = proposer(&b, &Proposition::default()).await;
    let (valide, _) = proposer(&b, &Proposition::default()).await;
    let (moyen, _) = proposer(
        &b,
        &Proposition {
            niveau: "moyen",
            ..Proposition::default()
        },
    )
    .await;
    let humain = b.creer(&saisie("Saisie humaine", None)).await;
    let inconnu = Uuid::new_v4();
    // Un brouillon déjà validé n'est pas un refus : il ne figure pas dans la liste.
    let r = lot_eleves(&b, b.valideur, None, &[(valide, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());

    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(
        &b,
        b.valideur,
        None,
        &[
            (bon1, 1),
            (moyen, 1),
            (valide, 1),
            (humain, 1),
            (inconnu, 1),
            (perime, 7),
            (bon2, 1),
        ],
    )
    .await;
    assert_eq!(
        refus(&r),
        [
            (moyen, "niveau_non_eleve".to_owned()),
            (humain, "origine_non_ia".to_owned()),
            (inconnu, "brouillon_absent".to_owned()),
            (perime, "brouillon_perime".to_owned()),
        ]
    );
    // Rien n'est écrit : ni écriture, ni brouillon retiré, ni tête de chaîne, ni compteur, ni audit.
    assert_eq!(etat_du_dossier(&b).await, avant);
    let encore: i64 = sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE id = ANY($1)")
        .bind(vec![bon1, bon2, perime, moyen, humain])
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(encore, 5);

    // Sans les refusés, le même lot est accepté : le refus n'a rien consommé.
    let r = lot_eleves(&b, b.valideur, None, &[(bon1, 1), (valide, 1), (bon2, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["valides"].clone(), j["deja_valides"].clone()),
        (2.into(), 1.into())
    );
    assert_eq!(nombre_d_ecritures(&b).await, 3);
}

#[tokio::test]
async fn refus_par_defaut_reauthentification_et_plafond() {
    let b = banc().await;
    let (e, _) = proposer(&b, &Proposition::default()).await;
    for u in [b.auditeur, b.c.collaborateur] {
        let r = lot_eleves(&b, u, None, &[(e, 1)]).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    }
    // Session non fraîche : refusée, rien n'est validé.
    let r = lot_eleves(&b, b.valideur, Some(3600), &[(e, 1)]).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    // Lot vide, doublon dans le corps, au-delà du plafond : 400.
    let r = lot_eleves(&b, b.valideur, None, &[]).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    let r = lot_eleves(&b, b.valideur, None, &[(e, 1), (e, 1)]).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    let trop: Vec<(Uuid, i32)> = (0..51).map(|_| (Uuid::new_v4(), 1)).collect();
    let r = lot_eleves(&b, b.valideur, None, &trop).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    // Le dépassement a son code (PR 16a-5) ; les autres 400 restent `requete_invalide`.
    assert_eq!(code(&r), "lot_trop_grand");
    assert_eq!(
        code(&lot_eleves(&b, b.valideur, None, &[]).await),
        "requete_invalide"
    );
    assert_eq!(
        code(&lot_eleves(&b, b.valideur, None, &[(e, 1), (e, 1)]).await),
        "requete_invalide"
    );
    assert_eq!(nombre_d_ecritures(&b).await, 0);
    // Le lot L2 (tout ou rien) refuse toujours un brouillon qu'il ne connaît pas : un identifiant
    // inconnu annule le lot, le brouillon valide qui l'accompagne reste au brouillard.
    let humain = b.creer(&saisie("Saisie humaine", None)).await;
    let r = envoyer(
        &b.routeur,
        &format!(
            "{}/brouillard/validation-par-lot",
            chemin(&b).trim_end_matches("/file-validation")
        ),
        Some(b.valideur),
        &format!(
            r#"{{"ecritures":[{{"ecriture":"{humain}","version":1}},{{"ecriture":"{}","version":1}}]}}"#,
            Uuid::new_v4()
        ),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 0);
    let restant: i64 = sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE id = $1")
        .bind(humain)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(restant, 1);
}

#[tokio::test]
async fn ce_qui_change_entre_l_affichage_et_la_validation_refuse_tout_le_lot() {
    let b = banc().await;
    let mut ids = Vec::new();
    for _ in 0..6 {
        ids.push(proposer(&b, &Proposition::default()).await);
    }
    let page = file(&b, "").await;
    assert!(
        ids.iter()
            .all(|(id, _)| ligne(&page, *id)["eligible_lot"] == true)
    );
    let [
        (bon, _),
        (abaisse, _),
        (alerte, _),
        (doublon, p_doublon),
        (tiers, _),
        (version, _),
    ] = ids[..]
    else {
        unreachable!()
    };
    let admin = &b.env.admin;
    sqlx::query("UPDATE brouillon SET confiance = 'moyen' WHERE id = $1")
        .bind(abaisse)
        .execute(admin)
        .await
        .unwrap();
    sqlx::query("UPDATE brouillon SET alertes = ARRAY['tiers_nouveau'] WHERE id = $1")
        .bind(alerte)
        .execute(admin)
        .await
        .unwrap();
    let (_, autre_piece) = proposer(&b, &Proposition::default()).await;
    proposer_doublon(&b, p_doublon, autre_piece, "fusion").await;
    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(
        &b,
        b.valideur,
        None,
        &[
            (bon, 1),
            (abaisse, 1),
            (alerte, 1),
            (doublon, 1),
            (version, 7),
        ],
    )
    .await;
    assert_eq!(
        refus(&r),
        [
            (abaisse, "niveau_incoherent".to_owned()),
            (abaisse, "niveau_non_eleve".to_owned()),
            (alerte, "alertes_presentes".to_owned()),
            (doublon, "doublon_en_attente".to_owned()),
            (version, "brouillon_perime".to_owned()),
        ]
    );
    // Le brouillon sans défaut n'est pas validé à part : tout ou rien.
    assert_eq!(etat_du_dossier(&b).await, avant);
    // Tiers désactivé entre l'affichage et la validation : refus de tout le lot.
    sqlx::query("UPDATE tiers SET actif = false WHERE id = $1")
        .bind(b.f.tiers)
        .execute(admin)
        .await
        .unwrap();
    let r = lot_eleves(&b, b.valideur, None, &[(bon, 1), (tiers, 1)]).await;
    assert_eq!(
        refus(&r),
        [
            (bon, "tiers_inutilisable".to_owned()),
            (tiers, "tiers_inutilisable".to_owned())
        ]
    );
    assert_eq!(etat_du_dossier(&b).await, avant);
    // Une fois la cause levée, le lot est accepté.
    sqlx::query("UPDATE tiers SET actif = true WHERE id = $1")
        .bind(b.f.tiers)
        .execute(admin)
        .await
        .unwrap();
    let r = lot_eleves(&b, b.valideur, None, &[(bon, 1), (tiers, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 2);
}

#[tokio::test]
async fn une_piece_absorbee_par_une_fusion_refuse_le_lot() {
    let b = banc().await;
    let (garde, piece_garde) = proposer(&b, &Proposition::default()).await;
    let (absorbe, piece_absorbee) = proposer(&b, &Proposition::default()).await;
    let (autre, _) = proposer(&b, &Proposition::default()).await;
    proposer_doublon(&b, piece_garde, piece_absorbee, "fusion").await;
    decider(&b, piece_garde, piece_absorbee, "fusion", Some(piece_garde)).await;
    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(&b, b.valideur, None, &[(autre, 1), (absorbe, 1)]).await;
    assert_eq!(refus(&r), [(absorbe, "piece_absorbee".to_owned())]);
    assert_eq!(etat_du_dossier(&b).await, avant);
    // Le brouillon de la pièce conservée a été retouché par la fusion (version 2).
    let r = lot_eleves(&b, b.valideur, None, &[(garde, 1)]).await;
    assert_eq!(refus(&r), [(garde, "brouillon_perime".to_owned())]);
}

#[tokio::test]
async fn le_lot_verrouille_le_tiers_de_la_proposition_avant_de_relire_les_faits() {
    use std::time::Duration;
    let b = banc().await;
    // Les lignes du brouillon ne portent aucun tiers : seul `proposition_ia.tiers_id` le désigne.
    let (e, _) = proposer(&b, &Proposition::default()).await;
    let lignes_avec_tiers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM brouillon_ligne WHERE brouillon_id = $1 AND tiers_id IS NOT NULL",
    )
    .bind(e)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(lignes_avec_tiers, 0);
    // Un autre acteur désactive le tiers sans encore valider sa transaction.
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query("UPDATE tiers SET actif = false WHERE id = $1")
        .bind(b.f.tiers)
        .execute(&mut *tx)
        .await
        .unwrap();
    let elements = [(e, 1)];
    let lot = lot_eleves(&b, b.valideur, None, &elements);
    tokio::pin!(lot);
    // Sans verrou du tiers, le lot verrait « actif » (lecture committed) et validerait aussitôt.
    let attente = tokio::time::timeout(Duration::from_millis(1500), &mut lot).await;
    assert!(attente.is_err(), "le lot doit attendre le verrou du tiers");
    tx.commit().await.unwrap();
    let r = lot.await;
    assert_eq!(refus(&r), [(e, "tiers_inutilisable".to_owned())]);
    assert_eq!(nombre_d_ecritures(&b).await, 0);
}

#[tokio::test]
async fn deux_lots_simultanes_sur_les_memes_elements_n_en_valident_qu_un() {
    let b = banc().await;
    let (x, _) = proposer(&b, &Proposition::default()).await;
    let (y, _) = proposer(&b, &Proposition::default()).await;
    let (xy, yx) = ([(x, 1), (y, 1)], [(y, 1), (x, 1)]);
    let (r1, r2) = tokio::join!(
        lot_eleves(&b, b.valideur, None, &xy),
        lot_eleves(&b, b.c.administrateur, None, &yx),
    );
    assert_eq!(
        (r1.statut, r2.statut),
        (StatusCode::OK, StatusCode::OK),
        "{} {}",
        r1.texte(),
        r2.texte()
    );
    // Un seul lot valide les deux ; l'autre les trouve déjà validés (rejeu), sans rien écrire.
    let (j1, j2) = (r1.json(), r2.json());
    let valides = j1["valides"].as_i64().unwrap() + j2["valides"].as_i64().unwrap();
    let deja = j1["deja_valides"].as_i64().unwrap() + j2["deja_valides"].as_i64().unwrap();
    assert_eq!((valides, deja), (2, 2), "{j1} {j2}");
    assert_eq!(nombre_d_ecritures(&b).await, 2);
}

#[tokio::test]
async fn deux_lots_qui_se_chevauchent_ne_valident_chaque_element_qu_une_fois() {
    let b = banc().await;
    let (x, _) = proposer(&b, &Proposition::default()).await;
    let (y, _) = proposer(&b, &Proposition::default()).await;
    let (z, _) = proposer(&b, &Proposition::default()).await;
    let (moyen, _) = proposer(
        &b,
        &Proposition {
            niveau: "moyen",
            ..Proposition::default()
        },
    )
    .await;
    let (xy, yz) = ([(x, 1), (y, 1)], [(z, 1), (y, 1)]);
    let (r1, r2) = tokio::join!(
        lot_eleves(&b, b.valideur, None, &xy),
        lot_eleves(&b, b.c.administrateur, None, &yz),
    );
    assert_eq!(
        (r1.statut, r2.statut),
        (StatusCode::OK, StatusCode::OK),
        "{} {}",
        r1.texte(),
        r2.texte()
    );
    let (j1, j2) = (r1.json(), r2.json());
    let valides = j1["valides"].as_i64().unwrap() + j2["valides"].as_i64().unwrap();
    let deja = j1["deja_valides"].as_i64().unwrap() + j2["deja_valides"].as_i64().unwrap();
    assert_eq!((valides, deja), (3, 1), "{j1} {j2}");
    assert_eq!(nombre_d_ecritures(&b).await, 3);
    // Un lot refusé en concurrence d'un lot accepté : le second seul est annulé.
    let (a, _) = proposer(&b, &Proposition::default()).await;
    let (c, _) = proposer(&b, &Proposition::default()).await;
    let (l1, l2) = ([(a, 1), (c, 1)], [(c, 1), (moyen, 1)]);
    let (ok, ko) = tokio::join!(
        lot_eleves(&b, b.valideur, None, &l1),
        lot_eleves(&b, b.c.administrateur, None, &l2),
    );
    // Selon l'ordre d'arrivée : `ko` passe d'abord et refuse `moyen` (rien écrit), ou `ok` passe
    // d'abord et `ko` trouve `c` déjà validé puis refuse `moyen` : dans les deux cas `ko` est refusé.
    assert_eq!(refus(&ko), [(moyen, "niveau_non_eleve".to_owned())]);
    assert_eq!(ok.statut, StatusCode::OK, "{}", ok.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 5);
}

#[tokio::test]
async fn un_brouillon_d_un_autre_dossier_ou_cabinet_est_refuse_comme_un_inconnu() {
    let b = banc().await;
    let (propre, _) = proposer(&b, &Proposition::default()).await;
    let f = commun::referentiel::doter(
        &b.env.application,
        b.c.cabinet,
        b.c.autre_dossier,
        b.c.administrateur,
    )
    .await;
    let (autre_dossier, _) = proposer_dans(
        &b,
        b.c.cabinet,
        b.c.autre_dossier,
        f.journal,
        f.tiers,
        &Proposition::default(),
    )
    .await;
    let c2 = creer_cabinet(&b.env.admin, "Autre cabinet").await;
    let f2 = commun::referentiel::doter(
        &b.env.application,
        c2.cabinet,
        c2.dossier,
        c2.administrateur,
    )
    .await;
    let (autre_cabinet, _) = proposer_dans(
        &b,
        c2.cabinet,
        c2.dossier,
        f2.journal,
        f2.tiers,
        &Proposition::default(),
    )
    .await;
    let inconnu = Uuid::new_v4();
    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(
        &b,
        b.valideur,
        None,
        &[
            (autre_dossier, 1),
            (propre, 1),
            (autre_cabinet, 1),
            (inconnu, 1),
        ],
    )
    .await;
    // Même code, même réponse qu'un identifiant inexistant : rien ne distingue les trois.
    assert_eq!(
        refus(&r),
        [
            (autre_dossier, "brouillon_absent".to_owned()),
            (autre_cabinet, "brouillon_absent".to_owned()),
            (inconnu, "brouillon_absent".to_owned()),
        ]
    );
    assert_eq!(etat_du_dossier(&b).await, avant);
    let restants: i64 = sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE id = ANY($1)")
        .bind(vec![autre_dossier, autre_cabinet])
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(restants, 2);
}

/// Registre du Sénégal et du paquet **factice** `ZZ` (`crates/fiscal/tests/fixtures/zz/2026.1`,
/// valeurs inventées), rendu applicable à l'année en cours. Aucune valeur n'est écrite ici.
fn registre_factice_zz(annee: i32) -> fiscal::Registre {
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
async fn le_lot_vaut_aussi_pour_un_dossier_d_un_autre_pays() {
    let annee = time::OffsetDateTime::now_utc().year();
    let b = commun::banc::banc_avec_registre(registre_factice_zz(annee)).await;
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(b.c.cabinet.to_string())
    .bind(b.c.dossier.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE dossier SET pays = 'ZZ' WHERE cabinet_id = $1 AND id = $2")
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (e1, _) = proposer(&b, &Proposition::default()).await;
    let (e2, _) = proposer(&b, &Proposition::default()).await;
    let (moyen, _) = proposer(
        &b,
        &Proposition {
            niveau: "moyen",
            ..Proposition::default()
        },
    )
    .await;
    let avant = etat_du_dossier(&b).await;
    let r = lot_eleves(&b, b.valideur, None, &[(e1, 1), (moyen, 1)]).await;
    assert_eq!(refus(&r), [(moyen, "niveau_non_eleve".to_owned())]);
    assert_eq!(etat_du_dossier(&b).await, avant);
    let r = lot_eleves(&b, b.valideur, None, &[(e1, 1), (e2, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 2);
}

// --- Rejet d'une proposition de l'IA (L4 PR 16a-4 ; migration `0699`) ------------------------------

fn chemin_rejet(b: &Banc, brouillon: Uuid) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/file-validation/{brouillon}/rejet",
        b.c.cabinet, b.c.dossier
    )
}

async fn rejeter(
    b: &Banc,
    u: api::base::IdUtilisateur,
    brouillon: Uuid,
    version: i32,
    motif: &str,
) -> commun::serveur::Reponse {
    let corps = serde_json::json!({"version": version, "motif": motif}).to_string();
    envoyer(
        &b.routeur,
        &chemin_rejet(b, brouillon),
        Some(u),
        &corps,
        None,
    )
    .await
}

/// État courant de traitement de la pièce : (état, code, tentative).
async fn traitement(b: &Banc, piece: Uuid) -> (String, Option<String>, i32) {
    sqlx::query_as(
        "SELECT etat, code, tentative FROM traitement_piece WHERE piece_id = $1 \
         ORDER BY rang DESC LIMIT 1",
    )
    .bind(piece)
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

async fn brouillons(b: &Banc, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE id = $1")
        .bind(id)
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

async fn rejets(b: &Banc, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM rejet_proposition WHERE brouillon_id = $1")
        .bind(id)
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

#[tokio::test]
async fn le_rejet_supprime_le_brouillon_libere_la_piece_et_garde_le_rejet() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    assert_eq!(traitement(&b, piece).await.0, "proposee");
    let motif = "Montant illisible, facture à ressaisir";
    let r = rejeter(&b, b.c.collaborateur, x, 1, motif).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["rejetee"].as_bool(), j["deja_rejetee"].as_bool()),
        (Some(true), Some(false))
    );
    // Le brouillon n'existe plus ; aucune écriture n'est née ; la pièce est en traitement manuel,
    // code `rejetee`, même tentative.
    assert_eq!(brouillons(&b, x).await, 0);
    assert_eq!(nombre_d_ecritures(&b).await, 0);
    assert_eq!(
        traitement(&b, piece).await,
        ("manuelle".to_owned(), Some("rejetee".to_owned()), 1)
    );
    // Le rejet, relié à la proposition : motif, auteur, niveau et tiers lisibles par jointure.
    let (m, par, niveau, tiers): (String, Uuid, String, Uuid) = sqlx::query_as(
        "SELECT r.motif, r.rejete_par, p.niveau, p.tiers_id FROM rejet_proposition r \
           JOIN proposition_ia p ON p.cabinet_id = r.cabinet_id AND p.dossier_id = r.dossier_id \
            AND p.piece_id = r.piece_id AND p.tentative = r.tentative \
          WHERE r.brouillon_id = $1",
    )
    .bind(x)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        (m.as_str(), par, niveau.as_str(), tiers),
        (motif, b.c.collaborateur.uuid(), "eleve", b.f.tiers)
    );
    // L'audit porte la suppression, le rejet et la transition ; jamais le motif de l'humain.
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert!(audit.iter().any(|c| c.contains("rejet_proposition")));
    assert!(audit.iter().any(|c| c.contains("manuelle:rejetee")));
    assert!(audit.iter().all(|c| !c.contains("illisible")));
    // La pièce se retraite (nouvelle tentative) : `manuelle -> recue`, tâche d'analyse planifiée.
    let mut tx = api::base::ouvrir_transaction(
        &b.env.application,
        api::base::ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    assert!(
        api::base::traitement::recevoir_piece(&mut tx, piece, time::OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
    tx.confirmer().await.unwrap();
    assert_eq!(traitement(&b, piece).await, ("recue".to_owned(), None, 2));
}

#[tokio::test]
async fn un_rejeu_rend_le_resultat_initial_et_un_autre_motif_est_un_conflit() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let premier = rejeter(&b, b.valideur, x, 1, "Doublon d'une facture déjà saisie").await;
    assert_eq!(premier.statut, StatusCode::OK, "{}", premier.texte());
    let r = rejeter(&b, b.valideur, x, 1, "Doublon d'une facture déjà saisie").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["deja_rejetee"], true);
    // Le rejeu rend le résultat initial : le brouillon et la pièce libérée.
    assert_eq!(r.json()["piece"], piece.to_string());
    assert_eq!(r.json()["piece"], premier.json()["piece"]);
    assert_eq!(r.json()["brouillon"], premier.json()["brouillon"]);
    let r = rejeter(&b, b.valideur, x, 1, "Autre motif").await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(r.json()["erreur"], "proposition_deja_rejetee");
    assert_eq!(rejets(&b, x).await, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM traitement_piece WHERE piece_id = $1")
            .bind(piece)
            .fetch_one(&b.env.admin)
            .await
            .unwrap(),
        6
    );
}

#[tokio::test]
async fn le_rejet_refuse_sans_rien_ecrire_ce_qui_n_est_pas_une_proposition_rejetable() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let humain =
        commun::brouillard::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let (hors_etat, piece_hors_etat) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "analysee", "classee", "extraite"],
            ..Proposition::default()
        },
    )
    .await;
    let motif_ok = "Mauvais fournisseur";
    // Auditeur : refusé ; version périmée : 409 ; brouillon saisi par un humain, inconnu : 404 ;
    // pièce qui n'est plus `proposee` : 409.
    let r = rejeter(&b, b.auditeur, x, 1, motif_ok).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    let r = rejeter(&b, b.valideur, x, 7, motif_ok).await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(r.json()["erreur"], "brouillon_perime");
    for id in [humain, Uuid::new_v4()] {
        let r = rejeter(&b, b.valideur, id, 1, motif_ok).await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    }
    let r = rejeter(&b, b.valideur, hors_etat, 1, motif_ok).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["erreur"], "proposition_non_rejetable");
    // Motif absent, vide, blanc, trop long, à caractère de contrôle, champ inconnu : 400.
    let long = "a".repeat(1001);
    for corps in [
        serde_json::json!({"version": 1}),
        serde_json::json!({"version": 1, "motif": ""}),
        serde_json::json!({"version": 1, "motif": "  \t "}),
        serde_json::json!({"version": 1, "motif": long}),
        serde_json::json!({"version": 1, "motif": "a\u{0007}b"}),
        serde_json::json!({"version": 1, "motif": "x", "piece": piece}),
        serde_json::json!({"motif": "x"}),
    ] {
        let r = envoyer(
            &b.routeur,
            &chemin_rejet(&b, x),
            Some(b.valideur),
            &corps.to_string(),
            None,
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps} : {}", r.texte());
    }
    // Rien n'a changé : brouillons intacts, pièces à leur état, aucun rejet.
    assert_eq!(brouillons(&b, x).await, 1);
    assert_eq!(brouillons(&b, humain).await, 1);
    assert_eq!(brouillons(&b, hors_etat).await, 1);
    assert_eq!(traitement(&b, piece).await.0, "proposee");
    assert_eq!(traitement(&b, piece_hors_etat).await.0, "extraite");
    assert_eq!(rejets(&b, x).await + rejets(&b, hors_etat).await, 0);
}

/// Ajoute un état de traitement sous le rôle `pool`, dans le contexte du dossier du banc.
async fn ajouter_etat_sous(
    pool: &sqlx::PgPool,
    b: &Banc,
    piece: Uuid,
    (rang, tentative): (i32, i32),
    (etat, code): (&str, Option<&str>),
) -> Result<(), sqlx::Error> {
    let mut tx = tx_contexte(pool, &b.c.cabinet.to_string(), &b.c.dossier.to_string()).await;
    sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
         code, cree_le) VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(piece)
    .bind(rang)
    .bind(tentative)
    .bind(etat)
    .bind(code)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

fn code_de(e: &sqlx::Error) -> String {
    commun::code_sql(e).unwrap_or_default()
}

#[tokio::test]
async fn la_base_garde_la_seule_sortie_de_proposee_et_la_reserve_a_l_humain() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let app = &b.env.application;
    let ia = commun::pool_sous_role(commun::ROLE_IA).await;
    // Depuis `proposee` (rang 5) : ni reprise, ni autre code, ni autre tentative ; le code
    // `rejetee` sans rejet inscrit est refusé même au rôle applicatif (23514).
    for (etat, code, tentative) in [
        ("recue", None, 2),
        ("manuelle", Some("schema"), 1),
        ("manuelle", Some("rejetee"), 2),
        ("analysee", None, 1),
        ("manuelle", Some("rejetee"), 1),
    ] {
        let e = ajouter_etat_sous(app, &b, piece, (6, tentative), (etat, code))
            .await
            .expect_err(etat);
        assert_eq!(code_de(&e), "23514", "{etat} {code:?} : {e}");
    }
    // Règle absolue 6 : ni l'IA ni le superutilisateur (tout rôle autre que `sigma_application`)
    // ne posent `rejetee` : 42501, même avec le rejet inscrit.
    for avec_rejet in [false, true] {
        if avec_rejet {
            sqlx::query(
                "INSERT INTO rejet_proposition (cabinet_id, dossier_id, brouillon_id, piece_id, \
                 tentative, motif, rejete_par, rejete_le) \
                 VALUES ($1, $2, $3, $4, 1, 'Rejet', $5, now())",
            )
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(x)
            .bind(piece)
            .bind(b.c.administrateur.uuid())
            .execute(&b.env.admin)
            .await
            .unwrap();
        }
        let e = ajouter_etat_sous(&ia, &b, piece, (6, 1), ("manuelle", Some("rejetee")))
            .await
            .expect_err("sigma_ia");
        assert_eq!(code_de(&e), "42501", "{e}");
        let e = sqlx::query(
            "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
             etat, code, cree_le) VALUES ($1, $2, $3, 6, 1, 'manuelle', 'rejetee', now())",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(piece)
        .execute(&b.env.admin)
        .await
        .expect_err("superutilisateur");
        assert_eq!(code_de(&e), "42501", "{e}");
    }
    // Le seul passage admis : rôle applicatif, rejet inscrit, `proposee -> manuelle:rejetee`.
    ajouter_etat_sous(app, &b, piece, (6, 1), ("manuelle", Some("rejetee")))
        .await
        .unwrap();
    // Le code `rejetee` n'est admis que depuis `proposee`.
    let (_, autre) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "analysee", "classee", "extraite"],
            ..Proposition::default()
        },
    )
    .await;
    let e = ajouter_etat_sous(app, &b, autre, (5, 1), ("manuelle", Some("rejetee")))
        .await
        .expect_err("rejetee hors de proposee");
    assert_eq!(code_de(&e), "23514", "{e}");
    // Même trou fermé pour la libération de la quarantaine (`0690`) : l'IA ne libère pas.
    let (_, en_quarantaine) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "quarantaine"],
            ..Proposition::default()
        },
    )
    .await;
    let e = ajouter_etat_sous(
        &ia,
        &b,
        en_quarantaine,
        (3, 1),
        ("manuelle", Some("liberee")),
    )
    .await
    .expect_err("liberee par sigma_ia");
    assert_eq!(code_de(&e), "42501", "{e}");
    let e = sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
         code, cree_le) VALUES ($1, $2, $3, 3, 1, 'manuelle', 'liberee', now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(en_quarantaine)
    .execute(&b.env.admin)
    .await
    .expect_err("liberee par le superutilisateur");
    assert_eq!(code_de(&e), "42501", "{e}");
    ajouter_etat_sous(
        app,
        &b,
        en_quarantaine,
        (3, 1),
        ("manuelle", Some("liberee")),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn la_table_des_rejets_est_en_ajout_seul_fermee_a_l_ia_et_bornee_par_ses_contraintes() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let (cabinet, dossier) = (b.c.cabinet.to_string(), b.c.dossier.to_string());
    let inserer = |motif: String| {
        let admin = b.env.admin.clone();
        let (cabinet, dossier, par) = (cabinet.clone(), dossier.clone(), b.c.administrateur.uuid());
        async move {
            sqlx::query(
                "INSERT INTO rejet_proposition (cabinet_id, dossier_id, brouillon_id, piece_id, \
                 tentative, motif, rejete_par, rejete_le) \
                 VALUES ($1::uuid, $2::uuid, $3, $4, 1, $5, $6, now())",
            )
            .bind(cabinet)
            .bind(dossier)
            .bind(x)
            .bind(piece)
            .bind(motif)
            .bind(par)
            .execute(&admin)
            .await
        }
    };
    // Motif vide, blanc, trop long, à caractère de contrôle (y compris `\n` et `\t`) : la
    // contrainte `CHECK` du motif refuse (23514), avant toute clé étrangère.
    for motif in [
        String::new(),
        "  ".to_owned(),
        "a".repeat(1001),
        "a\u{0007}b".to_owned(),
        "a\nb".to_owned(),
        "a\tb".to_owned(),
    ] {
        let e = inserer(motif.clone()).await.expect_err("motif invalide");
        assert_eq!(code_de(&e), "23514", "{motif:?} : {e}");
        assert_eq!(
            e.as_database_error().and_then(|d| d.constraint()),
            Some("rejet_proposition_motif_check"),
            "{motif:?} : {e}"
        );
    }
    inserer("a".repeat(1000)).await.unwrap();
    // Ajout seul pour le rôle applicatif ; rien du tout pour l'IA.
    for (pool, sql) in [
        (
            &b.env.application,
            "UPDATE rejet_proposition SET motif = 'autre'",
        ),
        (&b.env.application, "DELETE FROM rejet_proposition"),
    ] {
        let mut tx = tx_contexte(pool, &cabinet, &dossier).await;
        let e = sqlx::query(sql).execute(&mut *tx).await.expect_err(sql);
        assert_eq!(code_de(&e), "42501", "{sql} : {e}");
    }
    let ia = commun::pool_sous_role(commun::ROLE_IA).await;
    for sql in [
        "SELECT count(*) FROM rejet_proposition",
        "DELETE FROM rejet_proposition",
    ] {
        let mut tx = tx_contexte(&ia, &cabinet, &dossier).await;
        let e = sqlx::query(sql).execute(&mut *tx).await.expect_err(sql);
        assert_eq!(code_de(&e), "42501", "{sql} : {e}");
    }
}

async fn tx_contexte(
    pool: &sqlx::PgPool,
    cabinet: &str,
    dossier: &str,
) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(cabinet)
    .bind(dossier)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx
}

async fn entrees_d_audit(b: &Banc, contient: &str) -> usize {
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    audit.iter().filter(|c| c.contains(contient)).count()
}

#[tokio::test]
async fn deux_rejets_simultanes_n_en_inscrivent_qu_un_et_aucun_ne_donne_500() {
    for brouillon_present in [true, false] {
        let b = banc().await;
        let (x, piece) = proposer(&b, &Proposition::default()).await;
        if !brouillon_present {
            // Brouillon supprimé avant le rejet : la pièce reste `proposee` (récupération).
            let r = envoyer(
                &b.routeur,
                &format!(
                    "/api/cabinets/{}/dossiers/{}/brouillard/{x}/suppression",
                    b.c.cabinet, b.c.dossier
                ),
                Some(b.c.administrateur),
                r#"{"version":1}"#,
                None,
            )
            .await;
            assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        }
        // Deux rejets de deux utilisateurs, motifs différents : un seul s'inscrit ; l'autre voit le
        // rejet du premier (409), jamais un 500, jamais deux traces.
        let (r1, r2) = tokio::join!(
            rejeter(&b, b.valideur, x, 1, "Premier motif"),
            rejeter(&b, b.c.administrateur, x, 1, "Second motif"),
        );
        let mut statuts = [r1.statut, r2.statut];
        statuts.sort();
        assert_eq!(
            statuts,
            [StatusCode::OK, StatusCode::CONFLICT],
            "{} / {}",
            r1.texte(),
            r2.texte()
        );
        assert_eq!(rejets(&b, x).await, 1);
        assert_eq!(entrees_d_audit(&b, "rejet_proposition").await, 1);
        assert_eq!(traitement(&b, piece).await.1.as_deref(), Some("rejetee"));
        // Deux rejets simultanés du même motif : un seul s'inscrit, l'autre rejoue (200).
        let (y, piece_y) = proposer(&b, &Proposition::default()).await;
        let (r1, r2) = tokio::join!(
            rejeter(&b, b.valideur, y, 1, "Même motif"),
            rejeter(&b, b.c.administrateur, y, 1, "Même motif"),
        );
        assert_eq!(
            (r1.statut, r2.statut),
            (StatusCode::OK, StatusCode::OK),
            "{} / {}",
            r1.texte(),
            r2.texte()
        );
        let rejoues = [r1.json(), r2.json()]
            .iter()
            .filter(|j| j["deja_rejetee"] == true)
            .count();
        assert_eq!(rejoues, 1);
        assert_eq!(rejets(&b, y).await, 1);
        assert_eq!(traitement(&b, piece_y).await.1.as_deref(), Some("rejetee"));
    }
}

#[tokio::test]
async fn un_rejet_et_une_validation_simultanes_n_ont_qu_un_gagnant() {
    for _ in 0..3 {
        let b = banc().await;
        let (y, piece_y) = proposer(&b, &Proposition::default()).await;
        let lot = [(y, 1)];
        let (rejet, validation) = tokio::join!(
            rejeter(&b, b.valideur, y, 1, "Rejet concurrent"),
            lot_eleves(&b, b.c.administrateur, None, &lot),
        );
        for r in [&rejet, &validation] {
            assert_ne!(r.statut, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.texte());
            assert_ne!(r.statut, StatusCode::TOO_MANY_REQUESTS, "{}", r.texte());
        }
        let ecritures = nombre_d_ecritures(&b).await;
        let rejetes = rejets(&b, y).await;
        // Jamais une écriture et un rejet à la fois ; le perdant est refusé (404, 409).
        assert_eq!(
            ecritures + rejetes,
            1,
            "{} / {}",
            rejet.texte(),
            validation.texte()
        );
        assert_eq!(
            (
                rejet.statut == StatusCode::OK,
                validation.statut == StatusCode::OK
            ),
            (rejetes == 1, ecritures == 1)
        );
        assert_eq!(brouillons(&b, y).await, 0);
        assert_eq!(traitement(&b, piece_y).await.0 == "manuelle", rejetes == 1);
    }
}

#[tokio::test]
async fn le_rejet_vaut_aussi_pour_un_dossier_d_un_autre_pays() {
    let annee = time::OffsetDateTime::now_utc().year();
    let b = commun::banc::banc_avec_registre(registre_factice_zz(annee)).await;
    let mut tx = tx_contexte(
        &b.env.admin,
        &b.c.cabinet.to_string(),
        &b.c.dossier.to_string(),
    )
    .await;
    sqlx::query("UPDATE dossier SET pays = 'ZZ' WHERE cabinet_id = $1 AND id = $2")
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let r = rejeter(&b, b.valideur, x, 1, "Pays ZZ").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(traitement(&b, piece).await.1.as_deref(), Some("rejetee"));
}

#[tokio::test]
async fn un_brouillon_d_un_autre_dossier_ou_cabinet_ne_se_rejette_pas() {
    let b = banc().await;
    let autre_cabinet = creer_cabinet(&b.env.admin, "Autre cabinet").await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    let (cabinet, dossier) = (b.c.cabinet, autre_cabinet.dossier);
    // Dossier d'un autre cabinet : 404 uniforme, la proposition reste intacte.
    let chemin = format!("/api/cabinets/{cabinet}/dossiers/{dossier}/file-validation/{x}/rejet");
    let r = envoyer(
        &b.routeur,
        &chemin,
        Some(b.valideur),
        r#"{"version":1,"motif":"Intrus"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/file-validation/{x}/rejet",
        autre_cabinet.cabinet, autre_cabinet.dossier
    );
    let r = envoyer(
        &b.routeur,
        &chemin,
        Some(autre_cabinet.administrateur),
        r#"{"version":1,"motif":"Intrus"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(brouillons(&b, x).await, 1);
    assert_eq!(traitement(&b, piece).await.0, "proposee");
}

/// Rejette `brouillon` sans passer par le brouillard : supprime (route `DELETE`-équivalente de
/// suppression) le brouillon, qui laisse la pièce `proposee`.
async fn supprimer_le_brouillon(b: &Banc, brouillon: Uuid) {
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/brouillard/{brouillon}/suppression",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
        r#"{"version":1}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

#[tokio::test]
async fn une_piece_bloquee_proposee_sans_brouillon_se_libere_par_le_rejet_et_se_rejoue() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    supprimer_le_brouillon(&b, x).await;
    // Le brouillon n'existe plus ; la pièce est restée `proposee` pour toujours.
    assert_eq!(brouillons(&b, x).await, 0);
    assert_eq!(traitement(&b, piece).await.0, "proposee");
    let r = rejeter(&b, b.valideur, x, 99, "Brouillon supprimé à tort").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["piece"], piece.to_string());
    assert_eq!(r.json()["deja_rejetee"], false);
    assert_eq!(
        traitement(&b, piece).await,
        ("manuelle".to_owned(), Some("rejetee".to_owned()), 1)
    );
    assert_eq!(rejets(&b, x).await, 1);
    assert_eq!(entrees_d_audit(&b, "brouillon_deja_supprime").await, 1);
    // Rejeu : même résultat (la pièce), même motif : 200 ; autre motif : 409 ; rien d'écrit.
    let r2 = rejeter(&b, b.valideur, x, 99, "Brouillon supprimé à tort").await;
    assert_eq!(r2.statut, StatusCode::OK, "{}", r2.texte());
    assert_eq!(r2.json()["piece"], r.json()["piece"]);
    assert_eq!(r2.json()["deja_rejetee"], true);
    let r3 = rejeter(&b, b.valideur, x, 99, "Autre motif").await;
    assert_eq!(r3.statut, StatusCode::CONFLICT, "{}", r3.texte());
    assert_eq!(rejets(&b, x).await, 1);
    assert_eq!(traitement(&b, piece).await.2, 1);
}

#[tokio::test]
async fn le_rejet_sans_brouillon_refuse_ce_qui_n_est_pas_une_proposition_bloquee() {
    let b = banc().await;
    // Brouillon validé (devenu écriture) : une écriture validée est définitive (règle 5), la pièce
    // reste justifiée : 404 uniforme, aucun rejet.
    let (v, piece_v) = proposer(&b, &Proposition::default()).await;
    let r = lot_eleves(&b, b.valideur, None, &[(v, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 1);
    let r = rejeter(&b, b.valideur, v, 1, "Trop tard").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(rejets(&b, v).await, 0);
    assert_eq!(nombre_d_ecritures(&b).await, 1);
    assert_eq!(traitement(&b, piece_v).await.1, None);
    // Une pièce `proposee` ne se libère que par le rejet : sans rejet inscrit, la base refuse.
    let (s, piece_s) = proposer(&b, &Proposition::default()).await;
    supprimer_le_brouillon(&b, s).await;
    ajouter_etat_sous(
        &b.env.application,
        &b,
        piece_s,
        (6, 1),
        ("manuelle", Some("rejetee")),
    )
    .await
    .expect_err("sans rejet");
    // Aucune proposition pour cet identifiant : 404.
    let r = rejeter(&b, b.valideur, Uuid::new_v4(), 1, "Inconnu").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    // Proposition dont la pièce n'est pas `proposee` et dont le brouillon est absent : 404.
    let (f, piece_f) = proposer(
        &b,
        &Proposition {
            etats: &["recue", "analysee", "classee", "extraite"],
            ..Proposition::default()
        },
    )
    .await;
    supprimer_le_brouillon(&b, f).await;
    let r = rejeter(&b, b.valideur, f, 1, "Pas proposee").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(traitement(&b, piece_f).await.0, "extraite");
    assert_eq!(rejets(&b, f).await, 0);
}

#[tokio::test]
async fn une_proposition_forgee_vers_un_brouillon_humain_ne_le_rend_pas_rejetable() {
    let b = banc().await;
    let humain =
        commun::brouillard::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    // `sigma_ia` écrit `proposition_ia` et `brouillon_id` n'y a pas de clé étrangère (`0625`) : une
    // proposition forgée peut désigner le brouillon d'un humain, pièce `proposee` comprise.
    let (forge, piece) = proposer(
        &b,
        &Proposition {
            forge_vers: Some(humain),
            ..Proposition::default()
        },
    )
    .await;
    assert_eq!(forge, humain);
    assert_eq!(traitement(&b, piece).await.0, "proposee");
    let r = rejeter(&b, b.valideur, humain, 1, "Brouillon humain").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(brouillons(&b, humain).await, 1);
    assert_eq!(traitement(&b, piece).await.0, "proposee");
    assert_eq!(rejets(&b, humain).await, 0);
}

/// Justifie les pièces par une écriture validée minimale (insertion en superutilisateur ; rang 1 :
/// une seule écriture par dossier de test).
async fn justifier_par_une_ecriture(b: &Banc, pieces: &[Uuid]) {
    let ecriture = commun::brouillard::doter_validee(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
    )
    .await;
    for (position, piece) in (150i16..).zip(pieces) {
        sqlx::query(
            "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
             position, role) VALUES ($1, $2, $3, $4, $5, 'complementaire')",
        )
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .bind(ecriture)
        .bind(piece)
        .bind(position)
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn une_piece_deja_justifiee_par_une_ecriture_validee_ne_se_libere_jamais() {
    let b = banc().await;
    let (x, piece) = proposer(&b, &Proposition::default()).await;
    supprimer_le_brouillon(&b, x).await;
    let (y, piece_y) = proposer(&b, &Proposition::default()).await;
    // Les deux pièces sont justifiées par une AUTRE écriture validée.
    justifier_par_une_ecriture(&b, &[piece, piece_y]).await;
    // Brouillon supprimé : 404 uniforme.
    let r = rejeter(&b, b.valideur, x, 1, "Déjà comptabilisée").await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    // Brouillon présent : 409, rien n'est supprimé.
    let r = rejeter(&b, b.valideur, y, 1, "Déjà comptabilisée").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["erreur"], "proposition_non_rejetable");
    assert_eq!(brouillons(&b, y).await, 1);
    for (id, p) in [(x, piece), (y, piece_y)] {
        assert_eq!(traitement(&b, p).await.0, "proposee");
        assert_eq!(rejets(&b, id).await, 0);
    }
}

// --- Plafond du lot exposé à l'interface (PR 16a-5) ----------------------------------------------

/// Clés d'un objet JSON, triées.
fn cles(v: &Value) -> Vec<&str> {
    let mut c: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    c.sort_unstable();
    c
}

#[tokio::test]
async fn la_file_expose_le_plafond_du_lot_par_defaut_et_rien_d_autre() {
    let b = banc().await;
    // Même sans proposition : le champ est présent dans la réponse à toute page.
    let vide = file(&b, "").await;
    assert_eq!(vide["limites"]["lot_eleves_max"], 50);
    let _ = proposer(&b, &Proposition::default()).await;
    let page = file(&b, "").await;
    assert_eq!(page["limites"]["lot_eleves_max"], 50);
    // Un seul plafond, aucun autre réglage d'instance (ni IA, ni coût, ni secret).
    assert_eq!(cles(&page["limites"]), ["lot_eleves_max"]);
    assert_eq!(cles(&page), ["limites", "propositions", "suivant"]);
    // Page suivante : le champ y est aussi.
    let (_, _) = proposer(&b, &Proposition::default()).await;
    let p1 = file(&b, "?limite=1").await;
    let curseur = p1["suivant"].as_str().unwrap().to_owned();
    let p2 = file(&b, &format!("?limite=1&apres={curseur}")).await;
    assert_eq!(p2["limites"]["lot_eleves_max"], 50);
    // Même autorisation que la file : l'auditeur la lit aussi, le client n'y a pas accès.
    let r = lire(&b.routeur, &chemin(&b), Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["limites"]["lot_eleves_max"], 50);
}

#[tokio::test]
async fn le_plafond_regle_est_celui_de_la_file_et_du_lot_meme_pour_un_autre_pays() {
    let b = banc().await;
    // Dossier du pays factice `ZZ` : le plafond est un réglage d'instance, indépendant du pays.
    let mut tx = b.env.admin.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(b.c.cabinet.to_string())
    .bind(b.c.dossier.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE dossier SET pays = 'ZZ' WHERE cabinet_id = $1 AND id = $2")
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (e1, _) = proposer(&b, &Proposition::default()).await;
    let (e2, _) = proposer(&b, &Proposition::default()).await;
    let (e3, _) = proposer(&b, &Proposition::default()).await;

    let mut reglages = api::serveur::Reglages::new(commun::serveur::ORIGINE.to_owned());
    reglages.lot_eleves_max = 2;
    let etat = commun::serveur::application_base(&b.env, reglages);
    let routeur = api::serveur::routeur(&etat);
    let r = lire(&routeur, &chemin(&b), Some(b.c.administrateur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["limites"]["lot_eleves_max"], 2);

    let envoyer_lot = |elements: &[(Uuid, i32)]| {
        let liste: Vec<String> = elements
            .iter()
            .map(|(id, v)| format!(r#"{{"brouillon":"{id}","version":{v}}}"#))
            .collect();
        let corps = format!(r#"{{"brouillons":[{}]}}"#, liste.join(","));
        let chemin = chemin_lot(&b);
        let routeur = routeur.clone();
        let valideur = b.valideur;
        async move { envoyer(&routeur, &chemin, Some(valideur), &corps, None).await }
    };
    // Au-delà du plafond réglé : refusé, code propre, rien n'est écrit.
    let r = envoyer_lot(&[(e1, 1), (e2, 1), (e3, 1)]).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(code(&r), "lot_trop_grand");
    assert_eq!(nombre_d_ecritures(&b).await, 0);
    // Au plafond : accepté (la sémantique du lot, tout ou rien, est inchangée).
    let r = envoyer_lot(&[(e1, 1), (e2, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(nombre_d_ecritures(&b).await, 2);
}
