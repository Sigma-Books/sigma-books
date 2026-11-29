//! Rapprochement bancaire, partie 1/2 (L3-23, PR 13a de `docs/lots/L3.md` ; ADR 0034 point 9,
//! amendement et précisions du 2026-11-28) : pointage manuel et **partiel** en ajout seul,
//! refus de `compta-core` en réponse, rupture et repointage, pointage des propositions validées
//! par route explicite, suggestions (certain, probable, possible, à justifier), concurrence et
//! ordre des verrous (`pg_blocking_pids`), RLS et seconde barrière avec le rôle applicatif, audit
//! sans valeur, aucune écriture validée ni ligne de relevé modifiée.
//!
//! Relevé **synthétique** (`commun::releves` : 150 000, −2 500 et 12 345,50 en décembre) importé
//! sur la caisse fixe ; écritures de caisse insérées par le super-utilisateur
//! (`commun::rapprochement::ecriture_de_caisse`). Aucun numéro de compte écrit ici.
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
use axum::http::StatusCode;
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc, code};
use commun::rapprochement::{corps_pointer, ecriture_de_caisse, ligne_de_montant};
use commun::serveur::{Reponse, envoyer, lire};
use serde_json::Value;
use uuid::Uuid;

const MOTIF: &str = "Chèque pointé sur la mauvaise remise";

fn base(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/rapprochement",
        b.c.cabinet, b.c.dossier
    )
}

/// Jour `jour` de décembre de l'année courante (les dates du relevé synthétique).
fn decembre(jour: u8) -> time::Date {
    let annee = time::OffsetDateTime::now_utc().year();
    time::Date::from_calendar_date(annee, time::Month::December, jour).unwrap()
}

/// Caisse fixe, profil, dépôt et import du relevé synthétique : (caisse, import, lignes de
/// 150 000, −2 500 et 12 345,50).
async fn pret(b: &Banc) -> (Uuid, Uuid, [Uuid; 3]) {
    let (admin, cab, dos, u) = (&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur);
    let caisse = commun::tresorerie::doter(admin, cab, dos, u).await;
    let (profil, _) = commun::releves::doter(admin, cab, dos, u, caisse).await;
    let (import, _) = commun::releves::doter_import(admin, cab, dos, u, caisse, profil).await;
    let lignes = [
        ligne_de_montant(admin, caisse, "150000").await,
        ligne_de_montant(admin, caisse, "-2500").await,
        ligne_de_montant(admin, caisse, "12345.5").await,
    ];
    (caisse, import, lignes)
}

/// Écriture validée de caisse de `montant` (positif : entrée), datée du `jour` de décembre ; sa
/// ligne de caisse est en position 2.
async fn ecriture(b: &Banc, montant: i64, jour: u8) -> Uuid {
    ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        montant,
        decembre(jour),
        &format!("Mouvement de caisse {jour}"),
    )
    .await
}

async fn pointer_par(b: &Banc, u: api::base::IdUtilisateur, caisse: Uuid, corps: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/comptes/{caisse}/pointages", base(b)),
        Some(u),
        corps,
        None,
    )
    .await
}

async fn pointer(b: &Banc, caisse: Uuid, corps: &str) -> Reponse {
    pointer_par(b, b.c.collaborateur, caisse, corps).await
}

async fn pointe(b: &Banc, caisse: Uuid, corps: &str) -> Value {
    let r = pointer(b, caisse, corps).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()
}

async fn rompre(b: &Banc, pointage: &str, motif: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/pointages/{pointage}/rupture", base(b)),
        Some(b.valideur),
        &serde_json::json!({ "motif": motif }).to_string(),
        None,
    )
    .await
}

async fn lire_json(b: &Banc, chemin: &str) -> Value {
    let r = lire(
        &b.routeur,
        &format!("{}{chemin}", base(b)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

/// Contenu des écritures validées, de leurs lignes et des lignes de relevé du dossier : ce que le
/// pointage ne doit jamais modifier.
async fn contenu_comptable(b: &Banc) -> String {
    sqlx::query_scalar(
        "SELECT concat( \
           (SELECT string_agg(concat_ws('|', id, rang, numero, date_comptable, libelle, \
                   contenu_canonique, encode(empreinte, 'hex')), ';' ORDER BY rang) \
              FROM ecriture_validee WHERE dossier_id = $1), \
           (SELECT string_agg(concat_ws('|', ecriture_id, position, compte_numero, sens, montant), \
                   ';' ORDER BY ecriture_id, position) \
              FROM ecriture_validee_ligne WHERE dossier_id = $1), \
           (SELECT string_agg(concat_ws('|', id, date, libelle, montant, encode(empreinte, 'hex')), \
                   ';' ORDER BY id) \
              FROM ligne_releve WHERE dossier_id = $1))",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

fn residuel(v: &Value, cote: &str, i: usize) -> String {
    v[cote][i]["residuel"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn pointage_partiel_rupture_et_repointage_sans_rien_modifier() {
    let b = banc().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (e1, e2, e3, e4) = (
        ecriture(&b, 100_000, 2).await,
        ecriture(&b, 50_000, 2).await,
        ecriture(&b, -5_000, 3).await,
        ecriture(&b, 150_000, 2).await,
    );
    let e5 = ecriture(&b, -2_500, 3).await;
    let avant = contenu_comptable(&b).await;

    // 1. Pointage partiel : 100 000 des 150 000 de la ligne de relevé (Tryton `pending_amount`,
    // Odoo `amount_residual`).
    let p1 = pointe(
        &b,
        caisse,
        &corps_pointer(&[(l1, Some("100000"))], &[(e1, 2, None)]),
    )
    .await;
    assert_eq!(p1["partiel"], true);
    assert_eq!(p1["montant"], "100000");
    assert_eq!(p1["rang"], 1);
    assert_eq!(p1["origine"], "manuelle");
    assert_eq!(p1["releve"][0]["montant"], "100000");
    assert_eq!(residuel(&p1, "releve", 0), "50000");
    assert_eq!(residuel(&p1, "ecritures", 0), "0");
    assert_eq!(p1["avertissements"], serde_json::json!([]));

    // 2. Le reste, sans montant : tout le résiduel des deux lignes.
    let p2 = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e2, 2, None)])).await;
    assert_eq!(p2["montant"], "50000");
    assert_eq!(p2["rang"], 2);
    assert_eq!(residuel(&p2, "releve", 0), "0");

    // 3. Refus de `compta-core` et des contrôles de la route, sans rien écrire.
    for (corps, statut, attendu) in [
        (
            corps_pointer(&[(l1, None)], &[(e4, 2, None)]),
            StatusCode::CONFLICT,
            "pointage_ligne_deja_pointee",
        ),
        (
            corps_pointer(&[(l2, Some("3000"))], &[(e3, 2, Some("3000"))]),
            StatusCode::CONFLICT,
            "pointage_residuel_depasse",
        ),
        (
            corps_pointer(&[(l2, None)], &[(e3, 2, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_desequilibre",
        ),
        (
            corps_pointer(&[(l2, None)], &[(e3, 1, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_autre_compte",
        ),
        (
            corps_pointer(&[(Uuid::new_v4(), None)], &[(e3, 2, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_ligne_inconnue",
        ),
        (
            corps_pointer(&[(l2, Some("-5"))], &[(e3, 2, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_montant_invalide",
        ),
        (
            corps_pointer(&[(l2, None), (l2, None)], &[(e3, 2, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_ligne_en_double",
        ),
        (
            corps_pointer(&[], &[(e3, 2, None)]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_selection_vide",
        ),
    ] {
        let r = pointer(&b, caisse, &corps).await;
        assert_eq!(
            (r.statut, code(&r).as_str()),
            (statut, attendu),
            "{}",
            r.texte()
        );
    }
    // L'auditeur ne pointe pas (Cedar, puis rôle relu en base).
    let r = pointer_par(
        &b,
        b.auditeur,
        caisse,
        &corps_pointer(&[(l2, None)], &[(e3, 2, None)]),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    assert_eq!(b.compter("pointage").await, 2);

    // 4. Rupture du pointage partiel : ajoutée ; la ligne de relevé retrouve 100 000.
    let id1 = p1["id"].as_str().unwrap();
    let r = rompre(&b, id1, MOTIF).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let rupture = r.json();
    assert_eq!(rupture["rang"], 3);
    assert_eq!(residuel(&rupture, "releve", 0), "100000");
    assert_eq!(residuel(&rupture, "ecritures", 0), "100000");
    assert_eq!(rupture["avertissements"], serde_json::json!([]));
    for (motif, statut, attendu) in [
        (MOTIF, StatusCode::CONFLICT, "pointage_deja_rompu"),
        (
            "  ",
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_motif_invalide",
        ),
        (
            "a\u{7}b",
            StatusCode::UNPROCESSABLE_ENTITY,
            "pointage_motif_invalide",
        ),
    ] {
        let r = rompre(&b, id1, motif).await;
        assert_eq!(
            (r.statut, code(&r).as_str()),
            (statut, attendu),
            "{}",
            r.texte()
        );
    }
    let r = rompre(&b, &Uuid::new_v4().to_string(), MOTIF).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);

    // 5. Repointage après la rupture.
    let p3 = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    assert_eq!(p3["rang"], 4);
    assert_eq!(p3["partiel"], true);

    // 6. Lectures (auditeur compris) : pointages rompus compris, par rang, page stricte.
    let page = lire_json(&b, &format!("/comptes/{caisse}/pointages?limite=2")).await;
    assert_eq!(page["pointages"].as_array().unwrap().len(), 2);
    assert_eq!(page["suivant"], 2);
    assert_eq!(page["pointages"][0]["rupture"]["motif"], MOTIF);
    assert_eq!(page["pointages"][0]["rupture"]["rang"], 3);
    let suite = lire_json(&b, &format!("/comptes/{caisse}/pointages?apres=2")).await;
    assert_eq!(suite["pointages"].as_array().unwrap().len(), 1);
    assert_eq!(suite["suivant"], Value::Null);
    let ouvertes = lire_json(&b, &format!("/comptes/{caisse}/lignes-comptables")).await;
    let ecritures: Vec<&str> = ouvertes["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["ecriture"].as_str().unwrap())
        .collect();
    assert!(ecritures.contains(&e3.to_string().as_str()));
    assert!(ecritures.contains(&e4.to_string().as_str()));
    assert!(!ecritures.contains(&e1.to_string().as_str()));
    assert!(!ecritures.contains(&e2.to_string().as_str()));
    for invalide in ["?limite=0", "?apres=x", "?autre=1"] {
        let r = lire(
            &b.routeur,
            &format!("{}/comptes/{caisse}/pointages{invalide}", base(&b)),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{invalide}");
    }

    // 7. Compte de trésorerie archivé : pointer reste admis (rien n'est comptabilisé).
    sqlx::query("UPDATE compte_tresorerie SET archive = true WHERE id = $1")
        .bind(caisse)
        .execute(&b.env.admin)
        .await
        .unwrap();
    pointe(&b, caisse, &corps_pointer(&[(l2, None)], &[(e5, 2, None)])).await;

    // Ajout seul : rien n'est supprimé ; aucune écriture validée ni ligne de relevé modifiée.
    assert_eq!(b.compter("pointage").await, 4);
    assert_eq!(b.compter("pointage_rupture").await, 1);
    assert_eq!(b.compter("pointage_releve").await, 4);
    let compteur: i64 = sqlx::query_scalar(
        "SELECT dernier_rang FROM compteur_pointage WHERE compte_tresorerie_id = $1",
    )
    .bind(caisse)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(compteur, 5);
    assert_eq!(contenu_comptable(&b).await, avant);
}

#[tokio::test]
async fn propositions_validees_pointees_par_route_explicite() {
    let b = banc().await;
    let (caisse, import, [l1, l2, _]) = pret(&b).await;
    let chemin = format!("{}/comptes/{caisse}/pointages/propositions", base(&b));
    // Aucune proposition validée : rien à pointer.
    let r = envoyer(&b.routeur, &chemin, Some(b.c.collaborateur), "", None).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "pointage_aucune_proposition");

    // Propositions de brouillon (PR 12b, règle fixe sans critère), puis validation humaine de
    // celle de la ligne de 150 000 par la route de validation (aucune modification de celle-ci).
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/releves/imports/{import}/propositions",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.collaborateur),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let (brouillon, version): (Uuid, i32) = sqlx::query_as(
        "SELECT b.id, b.version FROM proposition_releve p \
         JOIN brouillon b ON b.dossier_id = p.dossier_id AND b.id = p.brouillon_id \
         WHERE p.ligne_releve_id = $1",
    )
    .bind(l1)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let v = b.valider(brouillon, version).await;
    assert!(v.statut.is_success(), "{}", v.texte());

    // Par défaut : les lignes dont la dernière proposition est validée.
    let r = envoyer(&b.routeur, &chemin, Some(b.c.collaborateur), "", None).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["pointages"].as_array().unwrap().len(), 1);
    assert_eq!(v["pointages"][0]["ligne_releve"], l1.to_string());
    assert_eq!(v["pointages"][0]["ecriture"], brouillon.to_string());
    assert_eq!(v["pointages"][0]["montant"], "150000");
    let liste = lire_json(&b, &format!("/comptes/{caisse}/pointages")).await;
    assert_eq!(liste["pointages"][0]["origine"], "proposition_validee");

    // Lignes citées : déjà pointée, ou proposition non validée : 409 avec les motifs.
    let r = envoyer(
        &b.routeur,
        &chemin,
        Some(b.c.collaborateur),
        &serde_json::json!({"lignes": [l1.to_string(), l2.to_string()]}).to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let corps = r.json();
    let codes: Vec<&str> = corps["ignorees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["deja_pointee", "proposition_non_validee"]);
    // Ligne d'un autre compte ou inconnue : 404.
    let r = envoyer(
        &b.routeur,
        &chemin,
        Some(b.c.collaborateur),
        &serde_json::json!({"lignes": [Uuid::new_v4().to_string()]}).to_string(),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
}

/// Import du relevé fixe du compte de trésorerie.
async fn import_du_compte(b: &Banc, caisse: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM releve_import WHERE compte_tresorerie_id = $1 LIMIT 1")
        .bind(caisse)
        .fetch_one(&b.env.admin)
        .await
        .unwrap()
}

/// Ajoute au relevé fixe une ligne de libellé `libelle`, de montant `montant`, datée du `jour` de
/// décembre (super-utilisateur ; empreinte quelconque, rang 1), avec l'alerte `libelle_formule`.
async fn ligne_ajoutee(
    b: &Banc,
    caisse: Uuid,
    import: Uuid,
    libelle: &str,
    montant: &str,
    jour: u8,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id, \
         ligne, date, libelle, montant, brut, empreinte, rang, confirmee, alertes) \
         VALUES ($1, $2, $3, $4, $5, 90 + $9, $6, $7, $8::numeric, 'brut', $10, 1, false, \
                 'libelle:libelle_formule')",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(import)
    .bind(caisse)
    .bind(decembre(jour))
    .bind(libelle)
    .bind(montant)
    .bind(i32::from(jour))
    .bind(id.as_bytes().repeat(2))
    .execute(&b.env.admin)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn suggestions_certain_probable_possible_a_justifier() {
    let b = banc().await;
    let (caisse, import, [l1, l2, l3]) = pret(&b).await;
    let probable = ecriture(&b, 150_000, 5).await;
    let possible = ecriture(&b, -2_480, 3).await;
    let certaine = ecriture(&b, 777, 6).await;
    let numero: String = sqlx::query_scalar("SELECT numero FROM ecriture_validee WHERE id = $1")
        .bind(certaine)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    let l4 = ligne_ajoutee(
        &b,
        caisse,
        import,
        &format!("VIR {}", numero.to_lowercase()),
        "700",
        6,
    )
    .await;

    let v = lire_json(&b, &format!("/comptes/{caisse}/suggestions")).await;
    let lignes = v["lignes"].as_array().unwrap();
    let par_ligne = |id: Uuid| {
        lignes
            .iter()
            .find(|l| l["ligne"]["id"] == id.to_string())
            .unwrap()
            .clone()
    };
    let s1 = par_ligne(l1);
    assert_eq!(s1["niveau"], "probable");
    assert_eq!(s1["candidats"][0]["ecriture"], probable.to_string());
    assert_eq!(s1["candidats"][0]["montant_propose"], "150000");
    let s2 = par_ligne(l2);
    assert_eq!(s2["niveau"], "possible");
    assert_eq!(s2["candidats"][0]["ecriture"], possible.to_string());
    assert_eq!(s2["candidats"][0]["montant_propose"], "-2480");
    assert_eq!(s2["ligne"]["libelle"], "=FRAIS TENUE");
    assert_eq!(par_ligne(l3)["niveau"], "a_justifier");
    assert_eq!(par_ligne(l3)["candidats"], serde_json::json!([]));
    let s4 = par_ligne(l4);
    assert_eq!(s4["niveau"], "certain");
    assert_eq!(s4["candidats"][0]["ecriture"], certaine.to_string());
    assert_eq!(s4["candidats"][0]["montant_propose"], "700");
    // Texte du fichier jamais rendu sans son alerte.
    assert_eq!(
        s4["ligne"]["alertes"],
        serde_json::json!([{"champ": "libelle", "code": "libelle_formule"}])
    );
    assert_eq!(v["candidats_tronques"], false);

    // Les suggestions ne pointent rien ; une ligne entièrement pointée n'est plus proposée.
    assert_eq!(b.compter("pointage").await, 0);
    pointe(
        &b,
        caisse,
        &corps_pointer(&[(l1, None)], &[(probable, 2, None)]),
    )
    .await;
    let page = lire_json(&b, &format!("/comptes/{caisse}/suggestions?limite=2")).await;
    let ids: Vec<&str> = page["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["ligne"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [l2.to_string(), l3.to_string()]);
    let suivant = page["suivant"].as_str().unwrap().to_owned();
    let suite = lire_json(
        &b,
        &format!("/comptes/{caisse}/suggestions?apres={suivant}"),
    )
    .await;
    assert_eq!(suite["lignes"][0]["ligne"]["id"], l4.to_string());
    assert_eq!(suite["suivant"], Value::Null);
}

/// Transaction du rôle applicatif dans le dossier du banc, et le pid de sa connexion.
async fn transaction(b: &Banc) -> (api::base::TransactionTenant, i32) {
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
    (tx, pid)
}

/// Attend (sans mesure de durée) que `n` connexions au moins attendent, directement ou par une
/// file d'attente, un verrou tenu par la connexion `pid`.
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

fn tries(x: &Reponse, y: &Reponse) -> [StatusCode; 2] {
    let mut s = [x.statut, y.statut];
    s.sort();
    s
}

#[tokio::test]
async fn concurrence_et_ordre_des_verrous() {
    let b = banc().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (ea, eb) = (
        ecriture(&b, 150_000, 2).await,
        ecriture(&b, 150_000, 2).await,
    );

    // 1. Deux pointages concurrents de la même ligne, observés bloqués ensemble sur le compteur
    // du compte (rang 8) : un seul passe, l'autre relit le résiduel nul.
    let (mut h, pid) = transaction(&b).await;
    api::base::rapprochement::verrouiller_compteur(&mut h, caisse)
        .await
        .unwrap();
    let (ca, cb) = (
        corps_pointer(&[(l1, None)], &[(ea, 2, None)]),
        corps_pointer(&[(l1, None)], &[(eb, 2, None)]),
    );
    let (x, y, ()) = tokio::join!(pointer(&b, caisse, &ca), pointer(&b, caisse, &cb), async {
        attendre_bloques(&b, pid, 2).await;
        h.confirmer().await.unwrap();
    });
    assert_eq!(
        tries(&x, &y),
        [StatusCode::CREATED, StatusCode::CONFLICT],
        "{} / {}",
        x.texte(),
        y.texte()
    );
    let (gagnant, perdant) = if x.statut == StatusCode::CREATED {
        (&x, &y)
    } else {
        (&y, &x)
    };
    assert_eq!(code(perdant), "pointage_ligne_deja_pointee");
    let pointage = gagnant.json()["id"].as_str().unwrap().to_owned();

    // 2. Ordre des verrous (ADR 0032 point 8) : la rupture prend le calendrier (rang 1) avant le
    // compteur (rang 8). Calendrier tenu en exclusif (comme une clôture) : la rupture attend au
    // rang 1, sans tenir le compteur ; un pointage du même compte passe pendant ce temps.
    let ec = ecriture(&b, -2_500, 3).await;
    let mut cloture = b.env.admin.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *cloture)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM exercice WHERE dossier_id = $1 FOR UPDATE")
        .bind(b.c.dossier.uuid())
        .execute(&mut *cloture)
        .await
        .unwrap();
    let (r, ()) = tokio::join!(rompre(&b, &pointage, MOTIF), async {
        attendre_bloques(&b, pid, 1).await;
        let p = pointer(&b, caisse, &corps_pointer(&[(l2, None)], &[(ec, 2, None)])).await;
        assert_eq!(p.statut, StatusCode::CREATED, "{}", p.texte());
        cloture.commit().await.unwrap();
    });
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());

    // 3. Rupture puis repointage concurrents de la même ligne, dans un ordre fixé : la rupture
    // attend la première sur le compteur, le pointage ensuite (file d'attente du verrou) ; au
    // relâchement, la rupture passe, puis le pointage trouve la ligne libérée.
    let pointage = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(ea, 2, None)])).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (mut h, pid) = transaction(&b).await;
    api::base::rapprochement::verrouiller_compteur(&mut h, caisse)
        .await
        .unwrap();
    let (x, y, ()) = tokio::join!(
        rompre(&b, &pointage, MOTIF),
        async {
            attendre_bloques(&b, pid, 1).await;
            pointer(&b, caisse, &cb).await
        },
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::CREATED, "{}", y.texte());

    // 4. Deux pointages **partiels** concurrents dont la somme dépasse la ligne (600 + 600 sur
    // 1 000) : un seul passe, l'autre relit le résiduel (400) et est refusé.
    let import = import_du_compte(&b, caisse).await;
    let l4 = ligne_ajoutee(&b, caisse, import, "Remise partagée", "1000", 4).await;
    let (e6, e7) = (ecriture(&b, 600, 4).await, ecriture(&b, 600, 4).await);
    let (mut h, pid) = transaction(&b).await;
    api::base::rapprochement::verrouiller_compteur(&mut h, caisse)
        .await
        .unwrap();
    let (c6, c7) = (
        corps_pointer(&[(l4, Some("600"))], &[(e6, 2, None)]),
        corps_pointer(&[(l4, Some("600"))], &[(e7, 2, None)]),
    );
    let (x, y, ()) = tokio::join!(pointer(&b, caisse, &c6), pointer(&b, caisse, &c7), async {
        attendre_bloques(&b, pid, 2).await;
        h.confirmer().await.unwrap();
    });
    assert_eq!(
        tries(&x, &y),
        [StatusCode::CREATED, StatusCode::CONFLICT],
        "{} / {}",
        x.texte(),
        y.texte()
    );
    let perdant = if x.statut == StatusCode::CONFLICT {
        &x
    } else {
        &y
    };
    assert_eq!(code(perdant), "pointage_residuel_depasse");
    let depasses: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ligne_releve l WHERE l.dossier_id = $1 AND abs(l.montant) < \
         abs((SELECT COALESCE(sum(k.montant), 0) FROM pointage_releve k \
              WHERE k.ligne_releve_id = l.id AND NOT EXISTS (SELECT 1 FROM pointage_rupture r \
                                                              WHERE r.pointage_id = k.pointage_id)))",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(depasses, 0);
    // Rangs d'opération continus, sans doublon (pointages et ruptures).
    let rangs: Vec<i64> = sqlx::query_scalar(
        "SELECT rang FROM (SELECT rang FROM pointage WHERE compte_tresorerie_id = $1 \
         UNION ALL SELECT rang FROM pointage_rupture WHERE compte_tresorerie_id = $1) x \
         ORDER BY rang",
    )
    .bind(caisse)
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        rangs,
        (1..=i64::try_from(rangs.len()).unwrap()).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn rls_et_seconde_barriere_avec_le_role_applicatif() {
    let b = banc().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (e1, e2) = (
        ecriture(&b, 150_000, 2).await,
        ecriture(&b, -2_500, 3).await,
    );
    let p = pointe(
        &b,
        caisse,
        &corps_pointer(&[(l1, Some("1000"))], &[(e1, 2, Some("1000"))]),
    )
    .await;
    let pointage: Uuid = p["id"].as_str().unwrap().parse().unwrap();
    let u = b.c.administrateur;
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, u);
    let essai = |requete: &'static str, liaisons: Vec<Uuid>| {
        let pool = b.env.application.clone();
        async move {
            let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
            let mut q = sqlx::query(requete);
            for l in liaisons {
                q = q.bind(l);
            }
            q.execute(tx.connexion()).await.map(|_| ())?;
            tx.confirmer()
                .await
                .map_err(|e| sqlx::Error::Protocol(format!("{e:?}")))
        }
    };
    let (cab, dos, autre) = (
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        b.c.autre_dossier.uuid(),
    );
    // Seconde barrière : lien au-delà du résiduel (149 000 restants), de signe contraire, ligne
    // d'écriture hors du compte de trésorerie.
    for (requete, attendu) in [
        (
            "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, 149001)",
            "résiduel",
        ),
        (
            "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, -1)",
            "résiduel",
        ),
    ] {
        let e = essai(requete, vec![cab, dos, pointage, caisse, l1])
            .await
            .unwrap_err();
        assert!(e.to_string().contains(attendu), "{e}");
    }
    let e = essai(
        "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, \
         compte_tresorerie_id, ecriture_id, position, montant) VALUES ($1, $2, $3, $4, $5, 1, -1)",
        vec![cab, dos, pointage, caisse, e2],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("hors du compte"), "{e}");
    // Pointage sans lien : refusé à la validation de la transaction (contrôle différé).
    let e = essai(
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) \
         VALUES ($1, $2, gen_random_uuid(), $3, 99, current_date, 'manuelle', $4, now())",
        vec![cab, dos, caisse, u.uuid()],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("déséquilibré"), "{e}");
    // Lien ajouté seul, dans une autre transaction, à un pointage équilibré (montant admis par le
    // contrôle avant insertion) : l'équilibre est recontrôlé à la validation (`0584`).
    let e = essai(
        "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, \
         compte_tresorerie_id, ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, -1)",
        vec![cab, dos, pointage, caisse, l2],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("déséquilibré"), "{e}");
    // Rangs d'opération (`0584`) : un pointage équilibré au rang 10, écrit à la main, passe ; une
    // rupture d'un rang antérieur au pointage rompu, ou d'un rang déjà pris, est refusée.
    let brut = Uuid::new_v4();
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    for (requete, liaisons) in [
        (
            "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
             date_operation, origine, auteur, cree_le) \
             VALUES ($1, $2, $3, $4, 10, current_date, 'manuelle', $5, now())",
            vec![cab, dos, brut, caisse, u.uuid()],
        ),
        (
            "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, -1)",
            vec![cab, dos, brut, caisse, l2],
        ),
        (
            "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, \
             compte_tresorerie_id, ecriture_id, position, montant) \
             VALUES ($1, $2, $3, $4, $5, 2, -1)",
            vec![cab, dos, brut, caisse, e2],
        ),
    ] {
        let mut q = sqlx::query(requete);
        for l in liaisons {
            q = q.bind(l);
        }
        q.execute(tx.connexion()).await.unwrap();
    }
    tx.confirmer().await.unwrap();
    for (rang, attendu) in [(5, "antérieur"), (1, "déjà pris"), (10, "déjà pris")] {
        let requete = format!(
            "INSERT INTO pointage_rupture (cabinet_id, dossier_id, id, pointage_id, \
             compte_tresorerie_id, rang, date_operation, motif, auteur, cree_le) \
             VALUES ($1, $2, gen_random_uuid(), $3, $4, {rang}, current_date, 'Essai', $5, now())"
        );
        let mut tx = ouvrir_transaction(&b.env.application, contexte)
            .await
            .unwrap();
        let e = sqlx::query(sqlx::AssertSqlSafe(requete))
            .bind(cab)
            .bind(dos)
            .bind(brut)
            .bind(caisse)
            .bind(u.uuid())
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert!(e.to_string().contains(attendu), "{rang} : {e}");
    }
    // Ligne écrite sous le dossier de l'autre : refusée par la politique (`WITH CHECK`).
    let e = essai(
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) \
         VALUES ($1, $2, gen_random_uuid(), $3, 98, current_date, 'manuelle', $4, now())",
        vec![cab, autre, caisse, u.uuid()],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("row-level security"), "{e}");
    // Ajout seul : ni modification ni suppression pour le rôle applicatif.
    for requete in [
        "UPDATE pointage SET origine = 'manuelle' WHERE id = $1",
        "DELETE FROM pointage_releve WHERE pointage_id = $1",
        "DELETE FROM pointage_ecriture WHERE pointage_id = $1",
        "UPDATE pointage_rupture SET motif = 'x' WHERE pointage_id = $1",
    ] {
        let e = essai(requete, vec![pointage]).await.unwrap_err();
        assert!(
            e.to_string().contains("permission denied"),
            "{requete} : {e}"
        );
    }
    // Les tables du pointage sont invisibles depuis un autre dossier.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, u),
    )
    .await
    .unwrap();
    for table in [
        "pointage",
        "pointage_releve",
        "pointage_ecriture",
        "pointage_rupture",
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
    // Une ligne de relevé ou d'écriture d'un autre dossier est inconnue par l'API (422).
    commun::referentiel::doter(&b.env.application, b.c.cabinet, b.c.autre_dossier, u).await;
    let ailleurs =
        commun::brouillard::doter_validee(&b.env.admin, b.c.cabinet, b.c.autre_dossier, u).await;
    let r = pointer(
        &b,
        caisse,
        &corps_pointer(&[(l2, None)], &[(ailleurs, 2, None)]),
    )
    .await;
    assert_eq!(code(&r), "pointage_ligne_inconnue", "{}", r.texte());
}

#[tokio::test]
async fn audit_chaine_sans_valeur() {
    let b = banc().await;
    let (caisse, _, [l1, _, _]) = pret(&b).await;
    let e1 = ecriture(&b, 150_000, 2).await;
    let p = pointe(
        &b,
        caisse,
        &corps_pointer(&[(l1, Some("1234"))], &[(e1, 2, Some("1234"))]),
    )
    .await;
    let r = rompre(&b, p["id"].as_str().unwrap(), MOTIF).await;
    assert_eq!(r.statut, StatusCode::CREATED);
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND (contenu LIKE '%ressource=pointage:%' OR contenu LIKE '%ressource=pointage_rupture:%') \
         ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 2, "{entrees:?}");
    for e in &entrees {
        verifier_sans_valeur_metier(
            e,
            &[MOTIF, "Versement espèces", "Mouvement de caisse"],
            &["1234", "150000", "148766"],
        );
        assert!(e.contains(&caisse.to_string()), "{e}");
    }
    assert!(entrees[0].contains("partiel"));
    assert!(entrees[1].contains(p["id"].as_str().unwrap()));
    let rep = lire(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/audit/verification",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(rep.statut, StatusCode::OK, "{}", rep.texte());
    assert_eq!(rep.json()["integre"], true);
}

/// Mesure (hors CI : `--ignored --nocapture`) du coût des suggestions sur un compte chargé :
/// 20 000 écritures de caisse et 200 lignes de relevé ouvertes, une page de 200 lignes.
#[tokio::test]
#[ignore = "mesure de performance, lancée à la main"]
async fn mesure_suggestions() {
    let b = banc().await;
    let (caisse, import, _) = pret(&b).await;
    let caisse_numero = commun::referentiel::comptes().caisse.to_string();
    let autre = commun::referentiel::sous_compte_fixe().to_string();
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
         sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
         empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         SELECT $1, $2, gen_random_uuid(), j.id, x.id, base.s + g, \
                $3 || '-' || x.code || '-' || lpad((base.s + g)::text, 6, '0'), \
                make_date(extract(year FROM current_date)::int, 12, 1) - (g % 300), \
                'Mouvement ' || g, 1, 'fictif', decode(repeat('03', 32), 'hex'), \
                decode(repeat('00', 32), 'hex'), base.r + g, $4, \
                make_date(extract(year FROM current_date)::int, 12, 1) - (g % 300), now() \
           FROM generate_series(1, 20000) g, \
                (SELECT id FROM journal WHERE dossier_id = $2 AND code = $3) j, \
                (SELECT id, code FROM exercice WHERE dossier_id = $2 ORDER BY debut LIMIT 1) x, \
                (SELECT COALESCE(max(rang), 0) r, COALESCE(max(sequence), 0) s \
                   FROM ecriture_validee WHERE dossier_id = $2) base",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(commun::brouillard::journal_de_saisie())
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
         compte_numero, sens, montant) \
         SELECT e.cabinet_id, e.dossier_id, e.id, p.position, \
                CASE p.position WHEN 1 THEN $2 ELSE $3 END, \
                CASE p.position WHEN 1 THEN 'credit' ELSE 'debit' END, 1000 + e.rang % 5000 \
           FROM ecriture_validee e, (VALUES (1::int2), (2::int2)) p (position) \
          WHERE e.dossier_id = $1 AND e.libelle LIKE 'Mouvement %'",
    )
    .bind(b.c.dossier.uuid())
    .bind(&autre)
    .bind(&caisse_numero)
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id, \
         ligne, date, libelle, montant, brut, empreinte, rang, confirmee) \
         SELECT $1, $2, gen_random_uuid(), $3, $4, 1000 + g, \
                make_date(extract(year FROM current_date)::int, 12, 1) - (g % 200), \
                'Remise ' || g, 1000 + g * 7, 'brut', \
                decode(md5(g::text || 'a') || md5(g::text || 'b'), 'hex'), 1, false \
           FROM generate_series(1, 200) g",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(import)
    .bind(caisse)
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query("ANALYZE").execute(&b.env.admin).await.unwrap();
    for essai in 1..=3 {
        let debut = std::time::Instant::now();
        let v = lire_json(&b, &format!("/comptes/{caisse}/suggestions?limite=200")).await;
        let duree = debut.elapsed();
        assert_eq!(v["lignes"].as_array().unwrap().len(), 200);
        println!(
            "mesure suggestions (essai {essai}) : {} ms, candidats tronqués : {}",
            duree.as_millis(),
            v["candidats_tronques"]
        );
    }
}
