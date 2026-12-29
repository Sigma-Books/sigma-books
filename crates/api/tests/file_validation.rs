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

use api::base::acteur_ia::{FonctionTechnique, utilisateur_technique};
use api::base::{IdCabinet, IdDossier};
use axum::http::StatusCode;
use commun::banc::{Banc, banc, code};
use commun::brouillard::saisie;
use commun::referentiel::comptes;
use commun::serveur::{envoyer, lire};
use commun::{ROLE_IA, creer_cabinet, pool_sous_role};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Ce que le test fait varier d'une proposition à l'autre.
struct Proposition<'a> {
    niveau: &'a str,
    alertes: &'a [&'a str],
    /// États de traitement de la pièce, dans l'ordre (la dernière ligne est l'état courant).
    etats: &'a [&'a str],
}

impl Default for Proposition<'_> {
    fn default() -> Self {
        Self {
            niveau: "eleve",
            alertes: &[],
            etats: &["recue", "analysee", "classee", "extraite", "proposee"],
        }
    }
}

async fn tx_ia(
    pool: &sqlx::PgPool,
    cabinet: Uuid,
    dossier: Uuid,
) -> Transaction<'static, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(cabinet.to_string())
    .bind(dossier.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx
}

/// Écrit, comme le pipeline, une proposition de l'IA : pièce, états, extraction, brouillon d'origine
/// `ia` (sous le rôle `sigma_ia`), pièce principale et `proposition_ia`. Rend (brouillon, pièce).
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
    let admin = &b.env.admin;
    let (cabinet_id, dossier_id) = (cabinet, dossier);
    let (cabinet, dossier) = (cabinet.uuid(), dossier.uuid());
    let ia = utilisateur_technique(&b.env.application, FonctionTechnique::Ia)
        .await
        .unwrap()
        .expect("utilisateur technique ia")
        .uuid();
    let piece = commun::pieces::doter(admin, cabinet_id, dossier_id, b.c.administrateur).await;
    for (rang, etat) in (1..).zip(p.etats) {
        sqlx::query(
            "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
             etat, cree_le) VALUES ($1, $2, $3, $4, 1, $5, now())",
        )
        .bind(cabinet)
        .bind(dossier)
        .bind(piece)
        .bind(rang)
        .bind(*etat)
        .execute(admin)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
         type_document, donnees, fournisseur, modele, prompt_nom, prompt_version, \
         schema_version, cree_le) \
         VALUES ($1, $2, $3, 1, 'extraction', 'facture_achat', '{}', 'modele_ouvert', \
         'modele_ouvert_v1', 'extraction', 1, 1, now())",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(piece)
    .execute(admin)
    .await
    .unwrap();
    let id = Uuid::new_v4();
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let mut tx = tx_ia(&pool_ia, cabinet, dossier).await;
    sqlx::query(
        "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, libelle, \
         cree_par, cree_le, modifie_par, modifie_le, devise_tenue, decimales_tenue, origine, \
         confiance, confiance_raisons, alertes) \
         VALUES ($1, $2, $3, $4, current_date, $5, $6, now(), $6, now(), 'XOF', 0, 'ia', $7, \
                 ARRAY['regle_validee', 'tiers_connu'], $8)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(id)
    .bind(journal)
    .bind("<img src=x onerror=alert(1)> Facture proposée")
    .bind(ia)
    .bind(p.niveau)
    .bind(
        p.alertes
            .iter()
            .map(|a| (*a).to_owned())
            .collect::<Vec<_>>(),
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (position, compte, sens) in [
        (1i16, comptes().caisse.as_str(), "debit"),
        (2, comptes().banque.as_str(), "credit"),
    ] {
        sqlx::query(
            "INSERT INTO brouillon_ligne (cabinet_id, dossier_id, brouillon_id, position, \
             compte_numero, sens, montant) VALUES ($1, $2, $3, $4, $5, $6, 1000)",
        )
        .bind(cabinet)
        .bind(dossier)
        .bind(id)
        .bind(position)
        .bind(compte)
        .bind(sens)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO brouillon_contributeur (cabinet_id, dossier_id, brouillon_id, utilisateur_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(id)
    .bind(ia)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO brouillon_piece (cabinet_id, dossier_id, brouillon_id, piece_id, role, \
         lie_par) VALUES ($1, $2, $3, $4, 'principale', $5)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(id)
    .bind(piece)
    .bind(ia)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    sqlx::query(
        "INSERT INTO proposition_ia (cabinet_id, dossier_id, piece_id, tentative, brouillon_id, \
         tiers_id, niveau, raisons, alertes, origine_imputation, ecriture_type, cree_le, \
         journal_code, comptes_imputation, comptes_tva) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, ARRAY['regle_validee'], $7, 'historique', 'essai', now(), \
                 'AC', $8, '{}')",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(piece)
    .bind(id)
    .bind(tiers)
    .bind(p.niveau)
    .bind(
        p.alertes
            .iter()
            .map(|a| (*a).to_owned())
            .collect::<Vec<_>>(),
    )
    .bind(vec![comptes().base.as_str().to_owned()])
    .execute(admin)
    .await
    .unwrap();
    (id, piece)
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

/// Résultat du brouillon `id` dans la réponse du lot : (résultat, motifs).
fn resultat(r: &Value, id: Uuid) -> (String, Vec<String>) {
    let e = r["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["brouillon"] == id.to_string())
        .unwrap_or_else(|| panic!("élément {id} absent : {r}"));
    (
        e["resultat"].as_str().unwrap().to_owned(),
        e["motifs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap().to_owned())
            .collect(),
    )
}

async fn nombre_d_ecritures(b: &Banc) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ecriture_validee WHERE dossier_id = $1")
        .bind(b.c.dossier.uuid())
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

#[tokio::test]
async fn le_lot_valide_les_eleves_et_refuse_le_reste_par_element() {
    let b = banc().await;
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
    let humain = b.creer(&saisie("Saisie humaine", None)).await;
    let inconnu = Uuid::new_v4();
    // L'éligibilité affichée est celle que le lot reconnaît.
    let page = file(&b, "").await;
    assert_eq!(ligne(&page, e1)["eligible_lot"], true);
    assert_eq!(ligne(&page, moyen)["eligible_lot"], false);

    let r = lot_eleves(
        &b,
        b.valideur,
        None,
        &[(moyen, 1), (e2, 1), (humain, 1), (inconnu, 1), (e1, 1)],
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["valides"].clone(), j["refuses"].clone()),
        (2.into(), 3.into())
    );
    assert_eq!(resultat(&j, e1), ("valide".into(), vec![]));
    assert_eq!(resultat(&j, e2), ("valide".into(), vec![]));
    assert_eq!(
        resultat(&j, moyen),
        ("refuse".into(), vec!["niveau_non_eleve".into()])
    );
    assert_eq!(
        resultat(&j, humain),
        ("refuse".into(), vec!["origine_non_ia".into()])
    );
    assert_eq!(
        resultat(&j, inconnu),
        ("refuse".into(), vec!["brouillon_absent".into()])
    );
    // L'ordre de la réponse est celui de la requête ; les numéros suivent l'attribution du lot L2.
    assert_eq!(j["elements"][0]["brouillon"], moyen.to_string());
    assert!(j["elements"][4]["numero"].as_str().is_some());
    // Les validés sont des écritures (le brouillon disparaît), les refusés restent au brouillard.
    assert_eq!(nombre_d_ecritures(&b).await, 2);
    let restants: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM brouillon WHERE dossier_id = $1")
        .bind(b.c.dossier.uuid())
        .fetch_all(&b.env.admin)
        .await
        .unwrap();
    assert!(restants.contains(&moyen) && restants.contains(&humain));
    assert!(!restants.contains(&e1) && !restants.contains(&e2));
    // Audit : une entrée par validation et une de synthèse, nombres seulement.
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
    assert!(
        lots.iter()
            .any(|a| a.contains("donnee=valides\nvaleur=2\n"))
    );
    assert!(audits.iter().all(|a| !a.contains("Facture proposée")));

    // Rejeu : rien n'est validé deux fois, les validés sont « déjà validés » (pas une erreur).
    let r = lot_eleves(&b, b.valideur, None, &[(e1, 1), (e2, 1), (moyen, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(resultat(&j, e1).0, "deja_valide");
    assert_eq!(resultat(&j, e2).0, "deja_valide");
    assert_eq!(resultat(&j, moyen).0, "refuse");
    assert_eq!(nombre_d_ecritures(&b).await, 2);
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
    // Lot vide, doublon dans le corps, identifiant non canonique, au-delà du plafond : 400.
    let r = lot_eleves(&b, b.valideur, None, &[]).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    let r = lot_eleves(&b, b.valideur, None, &[(e, 1), (e, 1)]).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    let trop: Vec<(Uuid, i32)> = (0..51).map(|_| (Uuid::new_v4(), 1)).collect();
    let r = lot_eleves(&b, b.valideur, None, &trop).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(nombre_d_ecritures(&b).await, 0);
    // Le lot L2 (tout ou rien) refuse toujours un brouillon que ce lot-ci ne connaît pas.
    let r = envoyer(
        &b.routeur,
        &format!(
            "{}/brouillard/validation-par-lot",
            chemin(&b).trim_end_matches("/file-validation")
        ),
        Some(b.valideur),
        r#"{"ecritures":[]}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn ce_qui_change_entre_l_affichage_et_la_validation_est_refuse_sans_toucher_aux_autres() {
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
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(resultat(&j, bon).0, "valide");
    assert_eq!(
        resultat(&j, abaisse).1,
        ["niveau_non_eleve", "niveau_incoherent"]
    );
    assert_eq!(resultat(&j, alerte).1, ["alertes_presentes"]);
    assert_eq!(resultat(&j, doublon).1, ["doublon_en_attente"]);
    assert_eq!(
        resultat(&j, version),
        ("refuse".into(), vec!["brouillon_perime".into()])
    );
    assert_eq!(nombre_d_ecritures(&b).await, 1);
    // Tiers désactivé entre l'affichage et la validation : le dernier brouillon est refusé.
    sqlx::query("UPDATE tiers SET actif = false WHERE id = $1")
        .bind(b.f.tiers)
        .execute(admin)
        .await
        .unwrap();
    let r = lot_eleves(&b, b.valideur, None, &[(tiers, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(resultat(&r.json(), tiers).1, ["tiers_inutilisable"]);
    assert_eq!(nombre_d_ecritures(&b).await, 1);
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
    let (j1, j2) = (r1.json(), r2.json());
    let valides = j1["valides"].as_i64().unwrap() + j2["valides"].as_i64().unwrap();
    let deja = j1["deja_valides"].as_i64().unwrap() + j2["deja_valides"].as_i64().unwrap();
    assert_eq!((valides, deja), (2, 2), "{j1} {j2}");
    assert_eq!(nombre_d_ecritures(&b).await, 2);
}

#[tokio::test]
async fn un_brouillon_d_un_autre_dossier_ou_cabinet_est_refuse_sans_effet() {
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
    let r = lot_eleves(
        &b,
        b.valideur,
        None,
        &[(autre_dossier, 1), (propre, 1), (autre_cabinet, 1)],
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(resultat(&j, propre).0, "valide");
    for id in [autre_dossier, autre_cabinet] {
        assert_eq!(
            resultat(&j, id),
            ("refuse".into(), vec!["brouillon_absent".into()])
        );
    }
    let restants: i64 = sqlx::query_scalar("SELECT count(*) FROM brouillon WHERE id = ANY($1)")
        .bind(vec![autre_dossier, autre_cabinet])
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(restants, 2);
}

#[tokio::test]
async fn un_lot_sans_aucun_eligible_n_est_pas_une_erreur_et_laisse_sa_trace() {
    let b = banc().await;
    let (moyen, _) = proposer(
        &b,
        &Proposition {
            niveau: "moyen",
            ..Proposition::default()
        },
    )
    .await;
    let r = lot_eleves(&b, b.valideur, None, &[(moyen, 1)]).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let j = r.json();
    assert_eq!(
        (j["valides"].clone(), j["refuses"].clone()),
        (0.into(), 1.into())
    );
    let traces: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_dossier WHERE dossier_id = $1 AND contenu LIKE '%validation_lot_eleves%'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(traces, 1);
}
