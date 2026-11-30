//! Rapprochement bancaire, partie 2/2 (L3-23, PR 13b de `docs/lots/L3.md` ; ADR 0034 point 9,
//! amendements et précisions de la PR 13b ; spec §9.5, §15.1, §20) : état à une date (ouvertures,
//! suspens, écart nul), figement en pièce interne `etat-rapprochement-v1` (forme canonique et
//! empreinte, mention D3, ajout seul), lecture paginée, rôle refusé, avertissement
//! `pointage_fige` sans refus (B3), concurrence et ordre des verrous (`pg_blocking_pids`), RLS et
//! seconde barrière avec le rôle applicatif, audit sans valeur.
//!
//! Relevé **synthétique** (`commun::releves` : 150 000, −2 500 et 12 345,50, les 2, 3 et 5
//! décembre) importé sur la caisse fixe, solde de début déclaré posé par le super-utilisateur ;
//! écritures de caisse insérées par le super-utilisateur. L'horloge de l'application est avancée
//! au 10 janvier suivant : décembre est échu. Aucun numéro de compte écrit ici.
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
use api::pieces::etat_rapprochement::EtatFige;
use axum::http::StatusCode;
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::{Banc, banc_avec, code};
use commun::rapprochement::{
    corps_pointer, ecriture_de_caisse, ecriture_de_caisse_au_journal, ligne_de_montant,
};
use commun::serveur::{HorlogeTest, Reponse, envoyer, lire};
use integrite::Empreinte;
use serde_json::Value;
use uuid::Uuid;

const MOTIF: &str = "Chèque pointé sur la mauvaise remise";

fn base(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/rapprochement",
        b.c.cabinet, b.c.dossier
    )
}

fn annee() -> i32 {
    time::OffsetDateTime::now_utc().year()
}

/// Jour `jour` de décembre de l'année courante (les dates du relevé synthétique).
fn decembre(jour: u8) -> time::Date {
    time::Date::from_calendar_date(annee(), time::Month::December, jour).unwrap()
}

/// Banc dont l'horloge est au 10 janvier de l'année suivante.
async fn banc_en_janvier() -> (Banc, HorlogeTest) {
    let horloge = HorlogeTest::default();
    let b = banc_avec(Some(&horloge)).await;
    let cible = time::Date::from_calendar_date(annee() + 1, time::Month::January, 10).unwrap();
    horloge.avancer(cible - time::OffsetDateTime::now_utc().date());
    (b, horloge)
}

/// Caisse fixe, profil, dépôt et import du relevé synthétique, **solde de début déclaré** de
/// 1 000 : (caisse, import, lignes de 150 000, −2 500 et 12 345,50).
async fn pret(b: &Banc) -> (Uuid, Uuid, [Uuid; 3]) {
    let (admin, cab, dos, u) = (&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur);
    let caisse = commun::tresorerie::doter(admin, cab, dos, u).await;
    let (profil, _) = commun::releves::doter(admin, cab, dos, u, caisse).await;
    let (import, _) = commun::releves::doter_import(admin, cab, dos, u, caisse, profil).await;
    sqlx::query(
        "UPDATE releve_import SET solde_debut = 1000, solde_fin = 160845.5, \
         source_soldes = 'declares' WHERE id = $1",
    )
    .bind(import)
    .execute(admin)
    .await
    .unwrap();
    let lignes = [
        ligne_de_montant(admin, caisse, "150000").await,
        ligne_de_montant(admin, caisse, "-2500").await,
        ligne_de_montant(admin, caisse, "12345.5").await,
    ];
    (caisse, import, lignes)
}

async fn ecriture(b: &Banc, montant: i64, date: time::Date) -> Uuid {
    ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        montant,
        date,
        "Mouvement de caisse",
    )
    .await
}

/// Ajoute au relevé une ligne de `montant`, datée du `jour` de décembre (super-utilisateur).
async fn ligne_ajoutee(b: &Banc, caisse: Uuid, import: Uuid, montant: &str, jour: u8) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id, \
         ligne, date, libelle, montant, brut, empreinte, rang, confirmee) \
         VALUES ($1, $2, $3, $4, $5, 90 + $8, $6, 'Chèque encaissé', $7::numeric, 'brut', $9, 1, \
                 false)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(import)
    .bind(caisse)
    .bind(decembre(jour))
    .bind(montant)
    .bind(i32::from(jour))
    .bind(id.as_bytes().repeat(2))
    .execute(&b.env.admin)
    .await
    .unwrap();
    id
}

async fn pointe(b: &Banc, caisse: Uuid, corps: &str) -> Value {
    let r = envoyer(
        &b.routeur,
        &format!("{}/comptes/{caisse}/pointages", base(b)),
        Some(b.c.collaborateur),
        corps,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()
}

async fn rompre(b: &Banc, pointage: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/pointages/{pointage}/rupture", base(b)),
        Some(b.valideur),
        &serde_json::json!({ "motif": MOTIF }).to_string(),
        None,
    )
    .await
}

async fn figer_par(b: &Banc, u: api::base::IdUtilisateur, caisse: Uuid, date: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/comptes/{caisse}/etats", base(b)),
        Some(u),
        &format!(r#"{{"date":"{date}"}}"#),
        None,
    )
    .await
}

async fn fige(b: &Banc, caisse: Uuid, date: &str) -> Value {
    let r = figer_par(b, b.valideur, caisse, date).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()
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

fn texte_date(d: time::Date) -> String {
    commun::brouillard::texte_date(d)
}

/// Texte stocké de la pièce, relu par la route des pièces (l'empreinte y est recalculée).
async fn contenu_piece(b: &Banc, piece: &str) -> String {
    let r = lire(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{piece}/contenu",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.texte()
}

#[tokio::test]
async fn etat_a_date_ouvertures_suspens_et_ecart_nul() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, import, [l1, l2, l3]) = pret(&b).await;
    // Comptabilité : à-nouveaux de 1 000 (journal d'à-nouveaux du référentiel), chèque de 300
    // émis le 30 novembre (avant le départ du relevé, en transit), recette du 2, frais du 3,
    // chèque de 5 000 du 6 décembre non encore encaissé.
    let an: String = sqlx::query_scalar(
        "SELECT code FROM journal WHERE dossier_id = $1 AND type = 'a_nouveaux' LIMIT 1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    ecriture_de_caisse_au_journal(
        &b.env.admin,
        (b.c.cabinet, b.c.dossier, b.c.administrateur),
        &an,
        1000,
        time::Date::from_calendar_date(annee(), time::Month::January, 1).unwrap(),
        "À-nouveaux",
    )
    .await;
    let cheque = ecriture(
        &b,
        -300,
        time::Date::from_calendar_date(annee(), time::Month::November, 30).unwrap(),
    )
    .await;
    let (e1, e2, e3) = (
        ecriture(&b, 150_000, decembre(2)).await,
        ecriture(&b, -2_500, decembre(3)).await,
        ecriture(&b, -5_000, decembre(6)).await,
    );
    let l4 = ligne_ajoutee(&b, caisse, import, "-300", 4).await;
    pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    pointe(&b, caisse, &corps_pointer(&[(l2, None)], &[(e2, 2, None)])).await;

    // 1. Chèque antérieur au départ non pointé : il est dans l'ouverture comptable (700 contre
    // 1 000 au relevé) ; l'écart le montre, la ligne de relevé qui l'encaisse est en suspens.
    let fin = texte_date(decembre(31));
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat?date={fin}")).await;
    assert_eq!(v["depart"], texte_date(decembre(2)));
    assert_eq!(v["ouverture"]["releve"], "1000");
    assert_eq!(v["ouverture"]["releve_source"], "declare");
    assert_eq!(v["ouverture"]["comptable"], "700");
    assert_eq!(v["ecart"], "-300");
    assert_eq!(v["ecart_nul"], false);
    // Écart sans suspens qui l'explique ; à-nouveaux dans l'ouverture (limite avant L6).
    assert_eq!(
        v["avertissements"],
        serde_json::json!(["a_nouveaux_presents", "ouvertures_discordantes"])
    );
    assert_eq!(v["qualite_releve"], "importe-non-certifie");
    let ids = |v: &Value, cote: &str, cle: &str| -> Vec<String> {
        v[cote]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s[cle].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        ids(&v, "suspens_releve", "ligne"),
        [l4.to_string(), l3.to_string()]
    );
    assert_eq!(ids(&v, "suspens_comptable", "ecriture"), [e3.to_string()]);

    // 2. Chèque pointé avec son encaissement : il quitte l'ouverture, l'écart est nul ; les
    // suspens restants expliquent la différence des soldes.
    pointe(
        &b,
        caisse,
        &corps_pointer(&[(l4, None)], &[(cheque, 2, None)]),
    )
    .await;
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat?date={fin}")).await;
    assert_eq!(v["ouverture"]["comptable"], "1000");
    assert_eq!(v["solde_releve"], "160545.5");
    assert_eq!(v["solde_comptable"], "143200");
    assert_eq!(v["non_pointe_releve"], "12345.5");
    assert_eq!(v["non_pointe_comptable"], "-5000");
    assert_eq!(v["ecart"], "0");
    assert_eq!(v["ecart_nul"], true);
    assert_eq!(v["suspens_releve"][0]["ligne"], l3.to_string());
    assert_eq!(v["suspens_releve"][0]["non_pointe"], "12345.5");
    assert_eq!(v["suspens_comptable"][0]["ecriture"], e3.to_string());
    assert_eq!(
        v["avertissements"],
        serde_json::json!(["a_nouveaux_presents"])
    );

    // 3. Au 3 décembre, le pointage du chèque enjambe la date (encaissement le 4) : il ne compte
    // pas ; le chèque est un suspens (chevauchement de dates, fiche 52), l'écart reste nul.
    let v = lire_json(
        &b,
        &format!("/comptes/{caisse}/etat?date={}", texte_date(decembre(3))),
    )
    .await;
    assert_eq!(v["ecart"], "0");
    assert_eq!(
        ids(&v, "suspens_comptable", "ecriture"),
        [cheque.to_string()]
    );
    assert_eq!(v["suspens_releve"], serde_json::json!([]));

    // 4. Sans date : le jour du dossier ; avant tout relevé : ouverture du relevé du premier
    // relevé, rien à pointer.
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat")).await;
    assert_eq!(
        v["date"],
        texte_date(decembre(31) + time::Duration::days(10))
    );
    let v = lire_json(
        &b,
        &format!("/comptes/{caisse}/etat?date={}", texte_date(decembre(1))),
    )
    .await;
    assert_eq!(v["releves"], serde_json::json!([]));
    // Paramètres invalides : 400.
    for p in [
        "date=2026-13-01",
        "date=x",
        "autre=1",
        "date=2026-01-01&date=2026-01-02",
    ] {
        let r = lire(
            &b.routeur,
            &format!("{}/comptes/{caisse}/etat?{p}", base(&b)),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{p}");
    }
}

#[tokio::test]
async fn compte_sans_releve_et_ouverture_inconnue() {
    let (b, _h) = banc_en_janvier().await;
    let caisse =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    ecriture(&b, 4_000, decembre(2)).await;
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat")).await;
    assert_eq!(v["avertissements"], serde_json::json!(["aucun_releve"]));
    assert_eq!(v["depart"], Value::Null);
    assert_eq!(v["ouverture"]["releve_source"], "inconnu");
    assert_eq!(v["suspens_comptable"].as_array().unwrap().len(), 1);
    // Premier relevé sans solde : ouverture inconnue, 0.
    let (profil, _) = commun::releves::doter(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        caisse,
    )
    .await;
    commun::releves::doter_import(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        caisse,
        profil,
    )
    .await;
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat")).await;
    assert_eq!(
        v["avertissements"],
        serde_json::json!(["ouverture_releve_inconnue"])
    );
    assert_eq!(v["ouverture"]["releve"], "0");
    // Figé quand même (jamais de refus) : la pièce porte l'avertissement.
    let f = fige(&b, caisse, &texte_date(decembre(31))).await;
    let texte = contenu_piece(&b, f["piece"].as_str().unwrap()).await;
    assert!(
        texte.contains("\nouverture_releve_source=inconnu\n"),
        "{texte}"
    );
    assert!(
        texte.contains("\navertissement=ouverture_releve_inconnue\n"),
        "{texte}"
    );
}

#[tokio::test]
async fn figement_piece_canonique_ajout_seul_et_lecture_paginee() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, [l1, _, _]) = pret(&b).await;
    let e1 = ecriture(&b, 150_000, decembre(2)).await;
    pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    let fin = texte_date(decembre(31));

    // Rôle refusé : le collaborateur ne fige pas (403, rien d'écrit).
    let r = figer_par(&b, b.c.collaborateur, caisse, &fin).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    assert_eq!(b.compter("etat_rapprochement").await, 0);
    // Date après le jour du dossier : 422 ; corps invalide : 400.
    let r = figer_par(&b, b.valideur, caisse, "2999-12-31").await;
    assert_eq!(code(&r), "etat_rapprochement_date_future", "{}", r.texte());
    let r = figer_par(&b, b.valideur, caisse, "31/12/2026").await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);

    // Figement : pièce interne canonique, empreinte, mention D3, montants de l'état calculé.
    let calcule = lire_json(&b, &format!("/comptes/{caisse}/etat?date={fin}")).await;
    let f = fige(&b, caisse, &fin).await;
    for cle in [
        "solde_releve",
        "solde_comptable",
        "ecart",
        "suspens_releve",
        "suspens_comptable",
        "ouverture",
    ] {
        assert_eq!(f[cle], calcule[cle], "{cle}");
    }
    let texte = contenu_piece(&b, f["piece"].as_str().unwrap()).await;
    let etat = EtatFige::lire(&texte).unwrap();
    assert_eq!(
        Empreinte::calculer(texte.as_bytes()).to_string(),
        f["empreinte"].as_str().unwrap()
    );
    assert!(texte.starts_with("sigma-books etat-rapprochement v1\n"));
    assert!(texte.contains("\nqualite_releve=importe-non-certifie\n"));
    let fichier: Vec<u8> = sqlx::query_scalar(
        "SELECT empreinte_fichier FROM releve_import WHERE compte_tresorerie_id = $1",
    )
    .bind(caisse)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        etat.contenu().releves,
        [Empreinte::depuis_octets(fichier.try_into().unwrap())]
    );
    assert_eq!(etat.contenu().rang_registre, 1);
    assert_eq!(etat.contenu().compte_tresorerie, caisse);
    let (nature, type_contenu): (String, String) =
        sqlx::query_as("SELECT nature, type_contenu FROM piece WHERE id = $1")
            .bind(Uuid::parse_str(f["piece"].as_str().unwrap()).unwrap())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(
        (nature.as_str(), type_contenu.as_str()),
        ("interne", "text/plain; charset=utf-8")
    );

    // Ajout seul : un second figement de la même date s'ajoute ; un troisième, d'une autre date.
    let f2 = fige(&b, caisse, &fin).await;
    assert_ne!(f2["id"], f["id"]);
    let f3 = fige(&b, caisse, &texte_date(decembre(15))).await;
    assert_eq!(b.compter("etat_rapprochement").await, 3);
    let page = lire_json(&b, &format!("/comptes/{caisse}/etats?limite=2")).await;
    let etats = page["etats"].as_array().unwrap();
    assert_eq!(etats.len(), 2);
    assert!(etats.iter().all(|e| e["date"] == fin.as_str()));
    let suivant = page["suivant"].as_str().unwrap().to_owned();
    let suite = lire_json(&b, &format!("/comptes/{caisse}/etats?apres={suivant}")).await;
    assert_eq!(suite["etats"][0]["id"], f3["id"]);
    assert_eq!(suite["suivant"], Value::Null);
    assert_eq!(etats[0]["empreinte"].as_str().unwrap().len(), 64);
}

#[tokio::test]
async fn la_piece_est_un_instantane_borne_de_son_calcul() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, _) = pret(&b).await;
    ecriture(&b, 150_000, decembre(2)).await;
    let fin = texte_date(decembre(31));
    let avant = time::OffsetDateTime::now_utc();
    let f = fige(&b, caisse, &fin).await;
    let texte = contenu_piece(&b, f["piece"].as_str().unwrap()).await;
    let etat = EtatFige::lire(&texte).unwrap();
    let chaine: i64 =
        sqlx::query_scalar("SELECT max(rang) FROM ecriture_validee WHERE dossier_id = $1")
            .bind(b.c.dossier.uuid())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    // Bornes : la chaîne et les imports visibles à l'instant du calcul ; `calcule_le` est cet
    // instant (horloge de l'application, avancée au 10 janvier).
    assert_eq!(etat.contenu().rang_chaine, u64::try_from(chaine).unwrap());
    assert_eq!(etat.contenu().rang_imports, 1);
    assert_eq!(f["rang_chaine"], chaine);
    assert_eq!(
        f["calcule_le"].as_str().unwrap(),
        api::pieces::interne::instant(etat.contenu().calcule_le)
    );
    assert!(etat.contenu().calcule_le > avant);
    // Une écriture validée ensuite mais datée au plus tard D change l'état recalculé, pas la
    // pièce : l'état figé est un instantané, non une promesse de rejeu.
    ecriture(&b, -700, decembre(10)).await;
    let v = lire_json(&b, &format!("/comptes/{caisse}/etat?date={fin}")).await;
    assert_eq!(v["rang_chaine"], chaine + 1);
    assert_ne!(
        v["solde_comptable"].as_str().unwrap(),
        f["solde_comptable"].as_str().unwrap()
    );
    assert_eq!(contenu_piece(&b, f["piece"].as_str().unwrap()).await, texte);
    let liste = lire_json(&b, &format!("/comptes/{caisse}/etats")).await;
    assert_eq!(liste["etats"][0]["rang_chaine"], chaine);
    assert_eq!(liste["etats"][0]["rang_imports"], 1);
}

#[tokio::test]
async fn rompre_un_pointage_fige_avertit_sans_refuser() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (e1, e2) = (
        ecriture(&b, 150_000, decembre(2)).await,
        ecriture(&b, -2_500, decembre(3)).await,
    );
    let p1 = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    let f = fige(&b, caisse, &texte_date(decembre(31))).await;
    // Pointage fait après le figement : son rang dépasse le registre de l'état.
    let p2 = pointe(&b, caisse, &corps_pointer(&[(l2, None)], &[(e2, 2, None)])).await;
    let r = rompre(&b, p2["id"].as_str().unwrap()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(r.json()["avertissements"], serde_json::json!([]));
    let piece_avant = contenu_piece(&b, f["piece"].as_str().unwrap()).await;
    let r = rompre(&b, p1["id"].as_str().unwrap()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(
        r.json()["avertissements"],
        serde_json::json!(["pointage_fige"])
    );
    // L'état figé reste tel quel ; l'état recalculé liste de nouveau la ligne.
    assert_eq!(
        contenu_piece(&b, f["piece"].as_str().unwrap()).await,
        piece_avant
    );
    let v = lire_json(
        &b,
        &format!("/comptes/{caisse}/etat?date={}", texte_date(decembre(31))),
    )
    .await;
    assert!(
        v["suspens_releve"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["ligne"] == l1.to_string())
    );
    // Un pointage dont une ligne est postérieure à la date de l'état n'y est pas pris.
    let p3 = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    fige(&b, caisse, &texte_date(decembre(1))).await;
    let r = rompre(&b, p3["id"].as_str().unwrap()).await;
    assert_eq!(r.json()["avertissements"], serde_json::json!([]));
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

#[tokio::test]
async fn concurrence_figement_pointage_et_ordre_des_verrous() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (e1, e2) = (
        ecriture(&b, 150_000, decembre(2)).await,
        ecriture(&b, -2_500, decembre(3)).await,
    );
    let fin = texte_date(decembre(31));

    // 1. Figement et pointage concurrents, observés bloqués ensemble sur le compteur du compte
    // (rang 8) : ils se suivent ; l'état figé est celui du registre de son instant (rang 0 sans
    // le pointage, rang 1 avec), jamais un mélange.
    let (mut h, pid) = transaction(&b).await;
    api::base::rapprochement::verrouiller_compteur(&mut h, caisse)
        .await
        .unwrap();
    let corps = corps_pointer(&[(l1, None)], &[(e1, 2, None)]);
    let (x, y, ()) = tokio::join!(
        figer_par(&b, b.valideur, caisse, &fin),
        async {
            envoyer(
                &b.routeur,
                &format!("{}/comptes/{caisse}/pointages", base(&b)),
                Some(b.c.collaborateur),
                &corps,
                None,
            )
            .await
        },
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::CREATED, "{}", y.texte());
    let f = x.json();
    let pris = f["rang_registre"].as_i64().unwrap();
    let suspens = f["suspens_releve"].as_array().unwrap().len();
    assert!(
        (pris == 0 && suspens == 3) || (pris == 1 && suspens == 2),
        "{pris} / {suspens}"
    );

    // 2. Ordre des verrous (ADR 0032 point 8) : le figement prend le compte de trésorerie (rang
    // 3) avant le compteur (rang 8). Compte tenu en exclusif (`FOR NO KEY UPDATE`, qui laisse
    // passer les clés étrangères) : le figement attend au rang 3 **sans tenir le compteur** ; une
    // rupture, qui ne prend que le calendrier et le compteur, passe pendant ce temps.
    let p = pointe(&b, caisse, &corps_pointer(&[(l2, None)], &[(e2, 2, None)])).await;
    let mut verrou = b.env.admin.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *verrou)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM compte_tresorerie WHERE id = $1 FOR NO KEY UPDATE")
        .bind(caisse)
        .execute(&mut *verrou)
        .await
        .unwrap();
    let (r, ()) = tokio::join!(figer_par(&b, b.valideur, caisse, &fin), async {
        attendre_bloques(&b, pid, 1).await;
        let rupture = rompre(&b, p["id"].as_str().unwrap()).await;
        assert_eq!(rupture.statut, StatusCode::CREATED, "{}", rupture.texte());
        verrou.commit().await.unwrap();
    });
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    // Le figement a relu le registre après la rupture.
    let dernier: i64 = sqlx::query_scalar(
        "SELECT dernier_rang FROM compteur_pointage WHERE compte_tresorerie_id = $1",
    )
    .bind(caisse)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(r.json()["rang_registre"].as_i64().unwrap(), dernier);
}

#[tokio::test]
async fn rls_seconde_barriere_et_ajout_seul_avec_le_role_applicatif() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, _) = pret(&b).await;
    let f = fige(&b, caisse, &texte_date(decembre(31))).await;
    let (etat, piece): (Uuid, Uuid) = (
        f["id"].as_str().unwrap().parse().unwrap(),
        f["piece"].as_str().unwrap().parse().unwrap(),
    );
    let u = b.c.administrateur;
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, u);
    let essai = |requete: String, dossier: Uuid, rang: i64, piece: Uuid| {
        let pool = b.env.application.clone();
        let (cab, caisse) = (b.c.cabinet.uuid(), caisse);
        async move {
            let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
            sqlx::query(sqlx::AssertSqlSafe(requete))
                .bind(cab)
                .bind(dossier)
                .bind(caisse)
                .bind(rang)
                .bind(piece)
                .bind(u.uuid())
                .execute(tx.connexion())
                .await
                .map(|_| ())?;
            tx.confirmer()
                .await
                .map_err(|e| sqlx::Error::Protocol(format!("{e:?}")))
        }
    };
    let inserer = "INSERT INTO etat_rapprochement (cabinet_id, dossier_id, id, \
         compte_tresorerie_id, date_etat, rang_registre, ouverture_releve, ouverture_comptable, \
         solde_releve, solde_comptable, non_pointe_releve, non_pointe_comptable, ecart, \
         suspens_releve, suspens_comptable, piece_id, fige_par, fige_le, rang_imports, \
         rang_chaine) \
         VALUES ($1, $2, gen_random_uuid(), $3, current_date, $4, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
         $5, $6, now(), COALESCE((SELECT imports FROM compteur_pointage \
                                   WHERE compte_tresorerie_id = $3), 0), 0)"
        .to_owned();
    let dos = b.c.dossier.uuid();
    // Registre périmé (rang différent du compteur) : refusé par le déclencheur.
    let e = essai(inserer.clone(), dos, 7, piece).await.unwrap_err();
    assert!(e.to_string().contains("périmé"), "{e}");
    // Imports périmés (rang d'import différent du compteur) : refusé de même.
    let e = essai(
        inserer.replace("COALESCE((SELECT imports", "99 + COALESCE((SELECT imports"),
        dos,
        0,
        piece,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("périmé"), "{e}");
    // Pièce externe (le relevé) : refusée.
    let externe: Uuid = sqlx::query_scalar(
        "SELECT id FROM piece WHERE dossier_id = $1 AND nature = 'externe' LIMIT 1",
    )
    .bind(dos)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let e = essai(inserer.clone(), dos, 0, externe).await.unwrap_err();
    assert!(e.to_string().contains("pièce interne"), "{e}");
    // Identité du rapprochement violée : refusée par la contrainte.
    let e = essai(
        inserer.replace("0, 0, 0, 0, 0, 0, 0, 0, 0,", "1, 0, 0, 0, 0, 0, 0, 0, 0,"),
        dos,
        0,
        piece,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("violates check constraint"), "{e}");
    // Écrit sous le dossier de l'autre (rangs nuls : sous RLS, le déclencheur n'y voit aucun
    // compteur) : le déclencheur n'y voit pas non plus la pièce et refuse le premier, pour cette
    // cause précise.
    let croise = inserer.replace(
        "COALESCE((SELECT imports FROM compteur_pointage \
                                   WHERE compte_tresorerie_id = $3), 0)",
        "0",
    );
    assert_ne!(croise, inserer);
    let e = essai(croise, b.c.autre_dossier.uuid(), 0, piece)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("pièce interne attendue"), "{e}");
    // `WITH CHECK` seul : PostgreSQL exécute les déclencheurs `BEFORE` avant la politique, qui
    // n'est donc jamais la première barrière ici. Pour l'éprouver isolément **sans affaiblir la
    // migration**, le test seul désactive le déclencheur dans une transaction du
    // super-utilisateur, **annulée**, puis insère en rôle applicatif (`SET LOCAL ROLE`), au
    // contexte du dossier A, une ligne du dossier B : seule la politique peut la refuser.
    let mut tx = b.env.admin.begin().await.unwrap();
    for (requete, valeur) in [
        (
            "ALTER TABLE etat_rapprochement DISABLE TRIGGER etat_rapprochement_controle",
            None,
        ),
        ("SET LOCAL ROLE sigma_application", None),
        (
            "SELECT set_config('sigma.cabinet', $1, true)",
            Some(b.c.cabinet.uuid().to_string()),
        ),
        (
            "SELECT set_config('sigma.dossier', $1, true)",
            Some(dos.to_string()),
        ),
    ] {
        let mut q = sqlx::query(requete);
        if let Some(v) = valeur {
            q = q.bind(v);
        }
        q.execute(&mut *tx).await.unwrap();
    }
    let e = sqlx::query(sqlx::AssertSqlSafe(inserer))
        .bind(b.c.cabinet.uuid())
        .bind(b.c.autre_dossier.uuid())
        .bind(caisse)
        .bind(0_i64)
        .bind(piece)
        .bind(u.uuid())
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert!(
        e.to_string()
            .contains("new row violates row-level security policy"),
        "{e}"
    );
    tx.rollback().await.unwrap();
    let actif: String = sqlx::query_scalar(
        "SELECT tgenabled::text FROM pg_trigger WHERE tgname = 'etat_rapprochement_controle'",
    )
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(actif, "O", "déclencheur rétabli par l'annulation");
    // Ajout seul : ni modification ni suppression.
    for requete in [
        "UPDATE etat_rapprochement SET ecart = 0 WHERE id = $1",
        "DELETE FROM etat_rapprochement WHERE id = $1",
    ] {
        let mut tx = ouvrir_transaction(&b.env.application, contexte)
            .await
            .unwrap();
        let e = sqlx::query(requete)
            .bind(etat)
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("permission denied"), "{e}");
    }
    // Invisible depuis un autre dossier ; un compte de trésorerie d'un autre dossier est absent.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, u),
    )
    .await
    .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM etat_rapprochement")
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(n, 0);
    drop(tx);
    let r = lire(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/rapprochement/comptes/{caisse}/etats",
            b.c.cabinet, b.c.autre_dossier
        ),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn audit_du_figement_sans_valeur() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, _, [l1, _, _]) = pret(&b).await;
    let e1 = ecriture(&b, 150_000, decembre(2)).await;
    pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    let f = fige(&b, caisse, &texte_date(decembre(31))).await;
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%ressource=etat_rapprochement:%' ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 1, "{entrees:?}");
    let e = &entrees[0];
    verifier_sans_valeur_metier(
        e,
        &["Versement espèces", "FRAIS TENUE", "Mouvement de caisse"],
        &["150000", "12345.5", "160845.5", "-2500"],
    );
    assert!(e.contains(&caisse.to_string()), "{e}");
    assert!(e.contains(f["piece"].as_str().unwrap()), "{e}");
    assert!(e.contains("ecart_nul"), "{e}");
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

/// Mesure (hors CI : `--ignored --nocapture`) du coût de l'état à une date sur un compte chargé :
/// 20 000 écritures de caisse de décembre, chacune pointée avec sa ligne de relevé (20 000
/// pointages, registre de 40 000 lignes), plus les 3 lignes de relevé du jeu fixe en suspens.
/// Relevé le 2026-11-30 (compilation de développement) : 7,4 à 7,6 s avec la recherche linéaire
/// des lignes ajoutées par `charger`, 0,9 à 1,0 s avec la table construite une fois.
#[tokio::test]
#[ignore = "mesure de performance, lancée à la main"]
async fn mesure_etat() {
    let (b, _h) = banc_en_janvier().await;
    let (caisse, import, _) = pret(&b).await;
    let caisse_numero = commun::referentiel::comptes().caisse.to_string();
    let autre = commun::referentiel::sous_compte_fixe().to_string();
    let mut tx = b.env.admin.begin().await.unwrap();
    // Mise en place seulement : les déclencheurs de contrôle (différés, un par lien) sont
    // suspendus pour cette transaction du super-utilisateur ; les données sont cohérentes par
    // construction (un pointage équilibré par ligne, rangs continus).
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
         sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
         empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         SELECT $1, $2, gen_random_uuid(), j.id, x.id, base.s + g, \
                $3 || '-' || x.code || '-' || lpad((base.s + g)::text, 6, '0'), \
                make_date(extract(year FROM current_date)::int, 12, 2) + (g % 29), \
                'Mouvement ' || g, 1, 'fictif', decode(repeat('03', 32), 'hex'), \
                decode(repeat('00', 32), 'hex'), base.r + g, $4, \
                make_date(extract(year FROM current_date)::int, 12, 2) + (g % 29), now() \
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
    .execute(&mut *tx)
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
    .execute(&mut *tx)
    .await
    .unwrap();
    // Une ligne de relevé et un pointage par écriture (montants égaux, rangs 1 à 20 000).
    for requete in [
        "CREATE TEMP TABLE m ON COMMIT DROP AS \
         SELECT row_number() OVER (ORDER BY e.rang) AS n, l.ecriture_id, l.position, l.montant, \
                e.date_comptable AS jour, gen_random_uuid() AS lr, gen_random_uuid() AS p \
           FROM ecriture_validee_ligne l JOIN ecriture_validee e ON e.id = l.ecriture_id \
          WHERE l.dossier_id = $2 AND l.position = 2 AND e.libelle LIKE 'Mouvement %'",
        "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, compte_tresorerie_id, \
         ligne, date, libelle, montant, brut, empreinte, rang, confirmee) \
         SELECT $1, $2, lr, $3, $4, 1000 + n, jour, 'Remise ' || n, montant, 'brut', \
                decode(md5(n::text || 'a') || md5(n::text || 'b'), 'hex'), 1, false FROM m",
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) \
         SELECT $1, $2, p, $4, n, current_date, 'manuelle', $5, now() FROM m",
        "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id, \
         ligne_releve_id, montant) SELECT $1, $2, p, $4, lr, montant FROM m",
        "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, \
         compte_tresorerie_id, ecriture_id, position, montant) \
         SELECT $1, $2, p, $4, ecriture_id, position, montant FROM m",
        "UPDATE compteur_pointage SET dernier_rang = 20000 \
          WHERE dossier_id = $2 AND compte_tresorerie_id = $4 AND $1::uuid IS NOT NULL \
            AND $3::uuid IS NOT NULL AND $5::uuid IS NOT NULL",
    ] {
        sqlx::query(requete)
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(import)
            .bind(caisse)
            .bind(b.c.administrateur.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    sqlx::query("ANALYZE").execute(&b.env.admin).await.unwrap();
    let fin = texte_date(decembre(31));
    for essai in 1..=3 {
        let debut = std::time::Instant::now();
        let v = lire_json(&b, &format!("/comptes/{caisse}/etat?date={fin}")).await;
        let duree = debut.elapsed();
        assert_eq!(v["suspens_releve"].as_array().unwrap().len(), 3);
        assert_eq!(v["rang_registre"], 20_000);
        println!("mesure état (essai {essai}) : {} ms", duree.as_millis());
    }
}

/// Alertes de L3 (PR 15) : rompre un pointage pris dans un état figé fait constater
/// `pointage_fige_rompu` par la surveillance du dossier ; figer de nouveau l'état à la même date
/// résout la situation. Un pointage postérieur à l'état ne compte pas.
#[tokio::test]
async fn la_surveillance_constate_un_pointage_fige_rompu_jusqu_au_nouveau_figement() {
    use api::alertes::{Reglages, constater};
    use api::base::taches::SujetNotification as S;
    let (b, h) = banc_en_janvier().await;
    let (caisse, _, [l1, l2, _]) = pret(&b).await;
    let (e1, e2) = (
        ecriture(&b, 150_000, decembre(2)).await,
        ecriture(&b, -2_500, decembre(3)).await,
    );
    let p1 = pointe(&b, caisse, &corps_pointer(&[(l1, None)], &[(e1, 2, None)])).await;
    fige(&b, caisse, &texte_date(decembre(31))).await;
    let p2 = pointe(&b, caisse, &corps_pointer(&[(l2, None)], &[(e2, 2, None)])).await;
    let constat = || async {
        use api::serveur::Horloge;
        constater(
            &b.env.application,
            &Reglages::default(),
            b.c.cabinet.uuid(),
            b.c.dossier.uuid(),
            h.maintenant(),
        )
        .await
        .unwrap()
        .unwrap()
    };
    assert!(constat().await.absents.contains(&S::PointageFigeRompu));
    // Rupture du pointage postérieur à l'état : rien.
    let r = rompre(&b, p2["id"].as_str().unwrap()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert!(constat().await.absents.contains(&S::PointageFigeRompu));
    // Rupture du pointage figé : constatée, l'alerte est créée.
    let r = rompre(&b, p1["id"].as_str().unwrap()).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert!(constat().await.presents.contains(&S::PointageFigeRompu));
    // Figer de nouveau l'état au 31 décembre : résolu.
    fige(&b, caisse, &texte_date(decembre(31))).await;
    assert!(constat().await.absents.contains(&S::PointageFigeRompu));
}
