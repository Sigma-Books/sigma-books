//! Éditions de tiers par l'API (L3-20, PR 10 de `docs/lots/L3.md` ; ADR 0033, points 4 et 5) :
//! balance âgée à une date (cas de référence chiffré, oracle indépendant « somme des tranches =
//! solde du compte auxiliaire », lettrage dont une ligne est postérieure à la date, bornes
//! paramétrables), modes définitif et provisoire, grand livre et balance auxiliaires, relevé de
//! compte, pagination par curseur stable, borne de volume, lecture sans écriture, RLS.
//!
//! Écritures validées par les routes (chaîne réelle), sur un dossier repris en 2025 (dates fixes).
//! Aucun numéro de compte écrit en dur : compte collectif des tiers et caisse tirés des données de
//! `syscohada` (`commun::referentiel::comptes`). Isolation de chaque route :
//! `tests/isolation/editions_tiers.rs`.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use std::sync::Arc;

use api::base::referentiel::TypeTiers;
use api::base::{ContexteTenant, IdDossier, ouvrir_transaction};
use api::serveur::{Application, routeur};
use authz::Autorisation;
use axum::http::StatusCode;
use commun::banc::{Banc, banc_repris, banque, caisse, contenu};
use commun::brouillard::journal_de_saisie;
use commun::referentiel::comptes;
use commun::serveur::{AuthentificationTest, HorlogeTest, envoyer, lire};
use compta_core::TexteCourt;
use serde_json::{Value, json};
use time::{Date, Month};
use uuid::Uuid;

fn jour(annee: i32, mois: u8, j: u8) -> Date {
    Date::from_calendar_date(annee, Month::try_from(mois).unwrap(), j).unwrap()
}

/// Banc d'un dossier repris sur 2025 : toutes les dates des tests sont passées.
async fn banc() -> Banc {
    banc_repris(jour(2025, 12, 1)).await
}

fn ligne_tiers(sens: &str, montant: &str, tiers: Uuid, echeance: Option<&str>) -> String {
    let echeance = echeance.map_or(String::new(), |e| format!(r#","date_echeance":"{e}""#));
    format!(
        r#"{{"compte":"{}","sens":"{sens}","montant":"{montant}","tiers":"{tiers}"{echeance}}}"#,
        comptes().collectif
    )
}

fn ligne_caisse(sens: &str, montant: &str) -> String {
    format!(
        r#"{{"compte":"{}","sens":"{sens}","montant":"{montant}"}}"#,
        caisse()
    )
}

/// Valide une écriture datée `date` (ligne 1 au compte collectif pour le tiers) ; rend son id.
async fn valider(
    b: &Banc,
    date: &str,
    sens: &str,
    montant: &str,
    tiers: Uuid,
    echeance: Option<&str>,
) -> Uuid {
    let oppose = if sens == "debit" { "credit" } else { "debit" };
    let corps = contenu(
        &journal_de_saisie(),
        date,
        &[
            ligne_tiers(sens, montant, tiers, echeance),
            ligne_caisse(oppose, montant),
        ],
        "",
    );
    let (id, version) = b.pret_avec(&corps).await;
    let r = b.valider(id, version).await;
    assert!(r.statut.is_success(), "{}", r.texte());
    r.json()["id"].as_str().unwrap().parse().unwrap()
}

async fn facture(b: &Banc, date: &str, montant: &str, t: Uuid, echeance: Option<&str>) -> Uuid {
    valider(b, date, "debit", montant, t, echeance).await
}

async fn reglement(b: &Banc, date: &str, montant: &str, t: Uuid) -> Uuid {
    valider(b, date, "credit", montant, t, None).await
}

/// Lettre les lignes 1 des écritures données (route du lettrage, collaborateur).
async fn lettrer(b: &Banc, ecritures: &[Uuid]) {
    let corps = json!({"lignes": ecritures
        .iter()
        .map(|e| json!({"ecriture": e.to_string(), "position": 1}))
        .collect::<Vec<_>>()})
    .to_string();
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/lettrage/lettrages",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.collaborateur),
        &corps,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
}

fn chemin(b: &Banc, suffixe: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/editions-tiers/{suffixe}",
        b.c.cabinet, b.c.dossier
    )
}

/// Lecture par l'auditeur (rôle de lecture seule) ; 200 attendu.
async fn lu(b: &Banc, suffixe: &str) -> Value {
    let r = lire(&b.routeur, &chemin(b, suffixe), Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{suffixe} : {}", r.texte());
    r.json()
}

async fn statut(b: &Banc, suffixe: &str) -> StatusCode {
    lire(&b.routeur, &chemin(b, suffixe), Some(b.auditeur))
        .await
        .statut
}

/// Second tiers client du dossier (code de la production, sans l'API).
async fn autre_tiers(b: &Banc, nom: &str) -> Uuid {
    tiers_d_id(b, Uuid::new_v4(), nom).await
}

/// Tiers client d'identifiant choisi : l'ordre des blocs (compte, tiers) est alors connu.
async fn tiers_d_id(b: &Banc, id: Uuid, nom: &str) -> Uuid {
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

/// Oracle indépendant : solde (débit − crédit) des lignes validées du tiers au compte collectif
/// datées au plus tard `au`, sommé par PostgreSQL sans passer par l'API ni `compta-core`.
async fn solde_auxiliaire(b: &Banc, tiers: Uuid, au: &str) -> String {
    sqlx::query_scalar::<_, String>(
        "SELECT COALESCE(sum(CASE l.sens WHEN 'debit' THEN l.montant ELSE -l.montant END), 0) \
                ::numeric(20, 0)::text \
         FROM ecriture_validee_ligne l \
         JOIN ecriture_validee e ON e.dossier_id = l.dossier_id AND e.id = l.ecriture_id \
         WHERE l.dossier_id = $1 AND l.tiers_id = $2 AND l.compte_numero = $3 \
           AND e.date_comptable <= $4::date",
    )
    .bind(b.c.dossier.uuid())
    .bind(tiers)
    .bind(comptes().collectif.to_string())
    .bind(au)
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

fn colonnes(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["debit"].as_str().unwrap().to_owned(),
                c["credit"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn paire(d: &str, c: &str) -> (String, String) {
    (d.to_owned(), c.to_owned())
}

fn tiers_de(balance: &Value, tiers: Uuid) -> &Value {
    balance["tiers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tiers"] == tiers.to_string())
        .unwrap_or_else(|| panic!("tiers {tiers} absent : {balance}"))
}

/// Somme des soldes (débit − crédit) des colonnes, en entier (XOF, sans décimale).
fn somme_colonnes(colonnes: &[(String, String)]) -> i64 {
    colonnes
        .iter()
        .map(|(d, c)| d.parse::<i64>().unwrap() - c.parse::<i64>().unwrap())
        .sum()
}

/// Cas de référence chiffré (tranches par défaut 30, 60, 90 ; Tryton `account.py:2937-2938`) :
/// - client T : F1 1 000 du 10/01, échéance 09/02 (retard 50 j au 31/03 : 31-60), réglée
///   partiellement de 400 le 25/03 (lettrage fait aujourd'hui : sa date d'opération, postérieure,
///   n'intervient pas, amendement ADR 0032) ; F2 500 du 01/03 sans échéance (repli sur la date
///   comptable, Tryton `account.py:3020` : 30 j, 1-30) ; F3 300 du 20/03, échéance 30/04 (non
///   échu) ;
/// - client U : facture 200 du 05/01 sans échéance (85 j : 61-90) et règlement de 50 du 01/02 non
///   lettré (58 j : 31-60, **au crédit**, jamais compensé avec les débits).
#[tokio::test]
async fn balance_agee_cas_de_reference_et_oracle_du_solde_auxiliaire() {
    let b = banc().await;
    let t = b.f.tiers;
    let u = autre_tiers(&b, "Second client").await;
    let f1 = facture(&b, "2025-01-10", "1000", t, Some("2025-02-09")).await;
    facture(&b, "2025-03-01", "500", t, None).await;
    facture(&b, "2025-03-20", "300", t, Some("2025-04-30")).await;
    let r1 = reglement(&b, "2025-03-25", "400", t).await;
    lettrer(&b, &[f1, r1]).await;
    facture(&b, "2025-01-05", "200", u, None).await;
    reglement(&b, "2025-02-01", "50", u).await;
    // Hors date : une facture d'avril n'entre pas dans la balance au 31 mars.
    facture(&b, "2025-04-02", "9999", t, None).await;

    let bal = lu(&b, "balance-agee?date=2025-03-31").await;
    assert_eq!(bal["au"], "2025-03-31");
    assert_eq!(bal["mode"], "definitif");
    assert_eq!(bal["bornes"], json!([30, 60, 90]));
    assert_eq!(
        bal["colonnes"],
        json!([
            {"nature": "non_echu", "de": null, "a": null},
            {"nature": "retard", "de": 1, "a": 30},
            {"nature": "retard", "de": 31, "a": 60},
            {"nature": "retard", "de": 61, "a": 90},
            {"nature": "retard", "de": 91, "a": null},
        ])
    );
    let bt = tiers_de(&bal, t);
    assert_eq!(
        colonnes(&bt["colonnes"]),
        [
            paire("300", "0"),
            paire("500", "0"),
            paire("600", "0"),
            paire("0", "0"),
            paire("0", "0"),
        ]
    );
    assert_eq!(bt["solde"], "1400");
    // Le règlement entièrement imputé n'apparaît pas ; F1 a son résiduel et son retard.
    let lignes = bt["lignes"].as_array().unwrap();
    assert_eq!(lignes.len(), 3);
    let l1 = lignes
        .iter()
        .find(|l| l["ecriture"] == f1.to_string())
        .unwrap();
    assert_eq!(l1["residuel"], "600");
    assert_eq!(l1["montant"], "1000");
    assert_eq!(l1["retard_jours"], 50);
    assert_eq!(l1["echeance"], "2025-02-09");
    let bu = tiers_de(&bal, u);
    assert_eq!(
        colonnes(&bu["colonnes"]),
        [
            paire("0", "0"),
            paire("0", "0"),
            paire("0", "50"),
            paire("200", "0"),
            paire("0", "0"),
        ]
    );
    assert_eq!(bu["solde"], "150");
    // Aucune compensation : débits et crédits séparés dans les totaux.
    assert_eq!(
        colonnes(&bal["totaux"]["colonnes"]),
        [
            paire("300", "0"),
            paire("500", "0"),
            paire("600", "50"),
            paire("200", "0"),
            paire("0", "0"),
        ]
    );
    assert_eq!(bal["totaux"]["soldes_debiteurs"], "1550");
    assert_eq!(bal["totaux"]["soldes_crediteurs"], "0");
    assert_eq!(bal["comptes"][0]["compte"], comptes().collectif.to_string());
    // Oracle indépendant : somme des tranches = solde du compte auxiliaire (SQL direct).
    for (tiers, vue) in [(t, bt), (u, bu)] {
        let oracle: i64 = solde_auxiliaire(&b, tiers, "2025-03-31")
            .await
            .parse()
            .unwrap();
        assert_eq!(somme_colonnes(&colonnes(&vue["colonnes"])), oracle);
        assert_eq!(
            vue["solde"].as_str().unwrap().parse::<i64>().unwrap(),
            oracle
        );
    }
    // Le relevé des lignes ouvertes à la même date donne le même solde ouvert.
    let releve = lu(&b, &format!("releves/{t}?contenu=ouvertes&date=2025-03-31")).await;
    assert_eq!(releve["id"], t.to_string());
    assert_eq!(releve["blocs"][0]["solde_final"], "1400");
    assert_eq!(releve["blocs"][0]["lignes"].as_array().unwrap().len(), 3);
}

/// Bornes paramétrables (ADR 0033, amendement du 2026-11-28) : une à quatre, strictement
/// croissantes et positives (Tryton `account.py:2885-2892`, OCA
/// `account_age_report_configuration.py:35-41`) ; toutes les ventilations gardent le même solde.
/// Liste vide, borne nulle, bornes égales, décroissantes ou trop nombreuses : 422
/// `bornes_invalides` ; valeur non entière : 400.
#[tokio::test]
async fn bornes_parametrables() {
    let b = banc().await;
    let t = b.f.tiers;
    facture(&b, "2025-03-01", "500", t, None).await; // 30 j
    facture(&b, "2025-03-20", "300", t, Some("2025-04-30")).await; // non échu
    facture(&b, "2025-01-10", "1000", t, Some("2025-02-09")).await; // 50 j

    let une = lu(&b, "balance-agee?date=2025-03-31&bornes=15").await;
    assert_eq!(une["bornes"], json!([15]));
    assert_eq!(
        colonnes(&tiers_de(&une, t)["colonnes"]),
        [paire("300", "0"), paire("0", "0"), paire("1500", "0")]
    );
    let quatre = lu(&b, "balance-agee?date=2025-03-31&bornes=10,30,45,60").await;
    assert_eq!(
        colonnes(&tiers_de(&quatre, t)["colonnes"]),
        [
            paire("300", "0"),
            paire("0", "0"),
            paire("500", "0"),
            paire("0", "0"),
            paire("1000", "0"),
            paire("0", "0"),
        ]
    );
    for refusees in ["", "0", "0,30", "30,30", "30,15", "10,20,30,40,50"] {
        let r = lire(
            &b.routeur,
            &chemin(
                &b,
                &format!("balance-agee?date=2025-03-31&bornes={refusees}"),
            ),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{refusees}");
        assert_eq!(r.json()["erreur"], "bornes_invalides", "{refusees}");
    }
    for malformees in ["x", "-5", "1.5"] {
        assert_eq!(
            statut(
                &b,
                &format!("balance-agee?date=2025-03-31&bornes={malformees}")
            )
            .await,
            StatusCode::BAD_REQUEST,
            "{malformees}"
        );
    }
}

/// Un lettrage dont une ligne est postérieure à la date ne solde pas la ligne à cette date ; il
/// est marqué dans les éditions (ADR 0032 et 0033, amendements du 2026-11-27).
#[tokio::test]
async fn lettrage_posterieur_a_la_date_ignore_et_marque() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, "2025-03-10", "1000", t, None).await;
    let r = reglement(&b, "2025-04-05", "1000", t).await;
    lettrer(&b, &[f, r]).await;

    let mars = lu(&b, "balance-agee?date=2025-03-31").await;
    let bt = tiers_de(&mars, t);
    assert_eq!(bt["solde"], "1000");
    assert_eq!(bt["lignes"][0]["residuel"], "1000");
    let avril = lu(&b, "balance-agee?date=2025-04-30").await;
    assert_eq!(avril["tiers"], json!([]));
    assert_eq!(avril["totaux"]["soldes_debiteurs"], "0");

    // Grand livre auxiliaire au 31 mars : lettre marquée postérieure, résiduel entier.
    let gl = lu(&b, "grand-livre?exercice=2025&au=2025-03-31").await;
    let ligne = &gl["blocs"][0]["lignes"][0];
    assert_eq!(
        ligne["lettres"],
        json!([{"lettre": "A", "posterieure": true}])
    );
    assert_eq!(ligne["residuel"], "1000");
    assert_eq!(ligne["statut"], "ouverte");
    // Au 30 avril : lettre non marquée, ligne soldée.
    let gl = lu(&b, "grand-livre?exercice=2025&au=2025-04-30").await;
    let ligne = &gl["blocs"][0]["lignes"][0];
    assert_eq!(
        ligne["lettres"],
        json!([{"lettre": "A", "posterieure": false}])
    );
    assert_eq!(ligne["statut"], "soldee");
}

/// Mode provisoire : le brouillard équilibré entre dans l'édition (comme L2), pas en définitif.
#[tokio::test]
async fn mode_provisoire_avec_le_brouillard() {
    let b = banc().await;
    let t = b.f.tiers;
    facture(&b, "2025-03-01", "500", t, None).await;
    let corps = contenu(
        &journal_de_saisie(),
        "2025-03-15",
        &[
            ligne_tiers("debit", "700", t, Some("2025-04-15")),
            ligne_caisse("credit", "700"),
        ],
        "",
    );
    b.pret_avec(&corps).await;

    let definitif = lu(&b, "balance-agee?date=2025-03-31").await;
    assert_eq!(tiers_de(&definitif, t)["solde"], "500");
    let provisoire = lu(&b, "balance-agee?date=2025-03-31&mode=provisoire").await;
    assert_eq!(provisoire["mode"], "provisoire");
    let bt = tiers_de(&provisoire, t);
    assert_eq!(bt["solde"], "1200");
    assert_eq!(colonnes(&bt["colonnes"])[0], paire("700", "0"));
    let brouillon = bt["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["provisoire"] == true)
        .unwrap();
    assert_eq!(brouillon["echeance"], "2025-04-15");
    assert_eq!(brouillon["numero"], Value::Null);
    assert_eq!(provisoire["brouillons_exclus"]["desequilibres"], 0);
    let gl = lu(&b, "grand-livre?exercice=2025&mode=provisoire").await;
    assert_eq!(gl["blocs"][0]["lignes"].as_array().unwrap().len(), 2);
}

/// Grand livre et balance auxiliaires : filtres de L2 (période, ouverture), totaux par compte et
/// généraux, filtre de tiers, relevé d'activité.
#[tokio::test]
async fn grand_livre_et_balance_auxiliaires() {
    let b = banc().await;
    let t = b.f.tiers;
    let u = autre_tiers(&b, "Second client").await;
    let v = autre_tiers(&b, "Troisième client").await;
    facture(&b, "2025-01-10", "1000", t, None).await;
    reglement(&b, "2025-02-10", "400", t).await;
    facture(&b, "2025-02-15", "200", u, None).await;
    facture(&b, "2025-03-15", "50", v, None).await;

    // Période de février : janvier en ouverture.
    let bal = lu(&b, "balance?exercice=2025&du=2025-02-01&au=2025-02-28").await;
    assert_eq!(bal["format"], 6);
    let ligne_t = bal["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["tiers"] == t.to_string())
        .unwrap();
    assert_eq!(
        ligne_t["valeurs"],
        json!(["1000", "0", "0", "400", "600", "0"])
    );
    assert_eq!(
        bal["totaux"],
        json!(["1000", "0", "200", "400", "800", "0"])
    );
    assert_eq!(bal["totaux_comptes"][0]["totaux"], bal["totaux"]);
    // Grand livre filtré sur un tiers : un bloc, solde cumulé.
    let gl = lu(
        &b,
        &format!("grand-livre?exercice=2025&tiers={t}&au=2025-02-28"),
    )
    .await;
    let blocs = gl["blocs"].as_array().unwrap();
    assert_eq!(blocs.len(), 1);
    assert_eq!(blocs[0]["tiers"], t.to_string());
    let soldes: Vec<&str> = blocs[0]["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["solde"].as_str().unwrap())
        .collect();
    assert_eq!(soldes, ["1000", "600"]);
    assert_eq!(blocs[0]["solde_final"], "600");
    // Relevé d'activité du tiers : mêmes lignes.
    let releve = lu(&b, &format!("releves/{t}?au=2025-02-28")).await;
    assert_eq!(releve["contenu"], "activite");
    assert_eq!(releve["blocs"][0]["lignes"], blocs[0]["lignes"]);
}

/// Identifiant de tiers d'ordre connu (`<n>0000000-0000-4000-8000-000000000000`).
fn id_ordonne(prefixe: &str) -> Uuid {
    Uuid::try_parse(&format!("{prefixe:0<8}-0000-4000-8000-000000000000")).unwrap()
}

fn cles(page: &Value, liste: &str) -> Vec<String> {
    page[liste]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["tiers"].as_str().unwrap().to_owned())
        .collect()
}

/// Pagination imposée par curseur stable (compte, tiers) : tiers d'identifiants ordonnés, pages
/// de la balance auxiliaire et de la balance âgée ; un bloc inséré **avant** le curseur
/// n'apparaît pas dans la page suivante, un bloc inséré **après** y apparaît ; une écriture
/// ajoutée à un bloc ne déplace pas le curseur ; les totaux portent sur toute l'édition.
#[tokio::test]
async fn pagination_stable_par_curseur() {
    let b = banc().await;
    let (u1, u2, u3) = (id_ordonne("1"), id_ordonne("2"), id_ordonne("3"));
    for (id, nom) in [(u1, "Client 1"), (u2, "Client 2"), (u3, "Client 3")] {
        tiers_d_id(&b, id, nom).await;
        facture(&b, "2025-02-15", "100", id, None).await;
    }
    for (edition, liste) in [
        ("balance?exercice=2025", "lignes"),
        ("balance-agee?date=2025-03-31", "tiers"),
    ] {
        let premiere = lu(&b, &format!("{edition}&limite=2")).await;
        assert_eq!(cles(&premiere, liste), [u1.to_string(), u2.to_string()]);
        let suivant = premiere["suivant"].as_str().unwrap().to_owned();
        assert_eq!(suivant, format!("{}_{u2}", comptes().collectif));
        let seconde = lu(&b, &format!("{edition}&limite=2&apres={suivant}")).await;
        assert_eq!(cles(&seconde, liste), [u3.to_string()]);
        assert_eq!(seconde["suivant"], Value::Null);
        assert_eq!(seconde["totaux"], premiere["totaux"]);
    }
    // Entre deux pages : un bloc avant le curseur (u0), un après (u25), une écriture sur u1.
    let (u0, u25) = (id_ordonne("0"), id_ordonne("25"));
    tiers_d_id(&b, u0, "Client 0").await;
    tiers_d_id(&b, u25, "Client 2 bis").await;
    facture(&b, "2025-02-16", "7", u0, None).await;
    facture(&b, "2025-02-16", "9", u25, None).await;
    facture(&b, "2025-02-16", "11", u1, None).await;
    let curseur = format!("{}_{u2}", comptes().collectif);
    for (edition, liste) in [
        ("balance?exercice=2025", "lignes"),
        ("balance-agee?date=2025-03-31", "tiers"),
    ] {
        let page = lu(&b, &format!("{edition}&limite=2&apres={curseur}")).await;
        assert_eq!(cles(&page, liste), [u25.to_string(), u3.to_string()]);
    }
}

/// Périmètre d'une édition à une date (choix Sigma, ADR 0033 amendement du 2026-11-28) : sans
/// à-nouveaux, ou avec des à-nouveaux **sans ligne de tiers** (reprise agrégée), toutes les
/// lignes depuis le premier exercice ; avec des à-nouveaux **détaillés par tiers** (spec §15.3),
/// depuis leur exercice : la facture de N reprise en à-nouveaux de N+1 n'est pas comptée deux
/// fois. Un règlement de N+1 lettré avec la facture de N déclenche l'avertissement
/// `lettrage_hors_perimetre` (écart possible, résolu en L6).
#[tokio::test]
async fn perimetre_des_a_nouveaux_et_lettrage_hors_perimetre() {
    let b = banc().await;
    let t = b.f.tiers;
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
    let f = facture(&b, "2025-03-10", "1000", t, None).await;
    let reg = reglement(&b, "2026-02-01", "400", t).await;

    // Sans à-nouveaux : depuis le premier exercice.
    let sans = lu(&b, "balance-agee?date=2026-03-31").await;
    assert_eq!(sans["du"], "2025-01-01");
    assert_eq!(tiers_de(&sans, t)["solde"], "600");
    assert_eq!(sans["avertissements"], json!([]));

    // À-nouveaux agrégés, sans ligne de tiers : ignorés comme point de départ.
    ecriture_a_nouveaux(
        &b,
        "2026-01-01",
        &[
            (caisse(), "debit", "5", None),
            (banque(), "credit", "5", None),
        ],
    )
    .await;
    let agreges = lu(&b, "balance-agee?date=2026-03-31").await;
    assert_eq!(agreges["du"], "2025-01-01");
    assert_eq!(tiers_de(&agreges, t)["solde"], "600");

    // À-nouveaux détaillés par tiers (reprise de la facture ouverte) : depuis 2026.
    let collectif = comptes().collectif.to_string();
    ecriture_a_nouveaux(
        &b,
        "2026-01-01",
        &[
            (&collectif, "debit", "1000", Some(t)),
            (caisse(), "credit", "1000", None),
        ],
    )
    .await;
    let detailles = lu(&b, "balance-agee?date=2026-03-31").await;
    assert_eq!(detailles["du"], "2026-01-01");
    let bt = tiers_de(&detailles, t);
    assert_eq!(bt["solde"], "600");
    let oracle: i64 = solde_auxiliaire_depuis(&b, t, "2026-01-01", "2026-03-31").await;
    assert_eq!(somme_colonnes(&colonnes(&bt["colonnes"])), oracle);
    assert_eq!(detailles["avertissements"], json!([]));
    // Une date de 2025 lit toujours 2025 (les à-nouveaux de 2026 sont postérieurs).
    let en_2025 = lu(&b, "balance-agee?date=2025-12-31").await;
    assert_eq!(en_2025["du"], "2025-01-01");
    assert_eq!(tiers_de(&en_2025, t)["solde"], "1000");

    // Règlement de 2026 lettré avec la facture de 2025 : avertissement typé.
    lettrer(&b, &[f, reg]).await;
    let croise = lu(&b, "balance-agee?date=2026-03-31").await;
    assert_eq!(
        croise["avertissements"],
        json!([{"code": "lettrage_hors_perimetre", "nombre": 1}])
    );
    assert_eq!(tiers_de(&croise, t)["solde"], "1000");
    let gl = lu(&b, "grand-livre?exercice=2026").await;
    assert_eq!(
        gl["avertissements"],
        json!([{"code": "lettrage_hors_perimetre", "nombre": 1}])
    );
}

/// Lignes sans tiers d'un compte collectif (donnée reprise hors des routes, l'invariant 4 les
/// interdisant à la validation) : écartées comme chez Tryton (`account.py:3043`), leur nombre est
/// rendu (`lignes_collectives_sans_tiers`).
#[tokio::test]
async fn lignes_collectives_sans_tiers_signalees() {
    let b = banc().await;
    let t = b.f.tiers;
    facture(&b, "2025-02-01", "300", t, None).await;
    let collectif = comptes().collectif.to_string();
    ecriture_sql(
        &b,
        &journal_de_saisie(),
        "2025-02-02",
        &[
            (&collectif, "debit", "70", None),
            (caisse(), "credit", "70", None),
        ],
    )
    .await;
    let bal = lu(&b, "balance-agee?date=2025-03-31").await;
    assert_eq!(bal["lignes_collectives_sans_tiers"], 1);
    assert_eq!(tiers_de(&bal, t)["solde"], "300");
    let gl = lu(&b, "grand-livre?exercice=2025").await;
    assert_eq!(gl["lignes_collectives_sans_tiers"], 1);
    let autre = lu(&b, "balance-agee?date=2025-01-31").await;
    assert_eq!(autre["lignes_collectives_sans_tiers"], 0);
}

/// Ligne d'une écriture insérée par le super-utilisateur : (compte, sens, montant, tiers).
type LigneSql<'a> = (&'a str, &'a str, &'a str, Option<Uuid>);

/// Écriture validée insérée par le super-utilisateur (contenu canonique et empreintes fictifs,
/// pièce liée), au journal `code`, à la date `date`. À n'appeler qu'après les validations par les
/// routes du test (le rang de chaîne est pris au-delà du dernier).
async fn ecriture_sql(b: &Banc, code: &str, date: &str, lignes: &[LigneSql<'_>]) -> Uuid {
    let id = Uuid::new_v4();
    let dossier = b.c.dossier.uuid();
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
             sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
             empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         SELECT $1, $2, $3, j.id, x.id, s.n, $4 || '-' || x.code || '-' || lpad(s.n::text, 6, '0'), \
                $5::date, 'Écriture reprise', 1, 'fictif', sha256($3::text::bytea), \
                sha256(s.n::text::bytea), s.n, $6, $5::date, now() \
         FROM journal j, exercice x, \
              (SELECT COALESCE(max(rang), 0) + 1 AS n FROM ecriture_validee WHERE dossier_id = $2) s \
         WHERE j.dossier_id = $2 AND j.code = $4 \
           AND x.dossier_id = $2 AND x.debut <= $5::date AND x.fin >= $5::date",
    )
    .bind(b.c.cabinet.uuid())
    .bind(dossier)
    .bind(id)
    .bind(code)
    .bind(date)
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    for (position, (compte, sens, montant, tiers)) in (1i16..).zip(lignes) {
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant, tiers_id) VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8)",
        )
        .bind(b.c.cabinet.uuid())
        .bind(dossier)
        .bind(id)
        .bind(position)
        .bind(*compte)
        .bind(*sens)
        .bind(*montant)
        .bind(*tiers)
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
    let piece =
        commun::pieces::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    sqlx::query(
        "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
         position, role) VALUES ($1, $2, $3, $4, 1, 'principale')",
    )
    .bind(b.c.cabinet.uuid())
    .bind(dossier)
    .bind(id)
    .bind(piece)
    .execute(&b.env.admin)
    .await
    .unwrap();
    id
}

/// À-nouveaux validés (générés et validés automatiquement en L6, spec §15.3), insérés par le
/// super-utilisateur dans le journal d'à-nouveaux du dossier.
async fn ecriture_a_nouveaux(b: &Banc, date: &str, lignes: &[LigneSql<'_>]) -> Uuid {
    let code: String = sqlx::query_scalar(
        "SELECT code FROM journal WHERE dossier_id = $1 AND type = 'a_nouveaux' ORDER BY code \
         LIMIT 1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    ecriture_sql(b, &code, date, lignes).await
}

/// Oracle : solde des lignes validées du tiers au compte collectif datées dans `[du, au]`.
async fn solde_auxiliaire_depuis(b: &Banc, tiers: Uuid, du: &str, au: &str) -> i64 {
    sqlx::query_scalar::<_, String>(
        "SELECT COALESCE(sum(CASE l.sens WHEN 'debit' THEN l.montant ELSE -l.montant END), 0) \
                ::numeric(20, 0)::text \
         FROM ecriture_validee_ligne l \
         JOIN ecriture_validee e ON e.dossier_id = l.dossier_id AND e.id = l.ecriture_id \
         WHERE l.dossier_id = $1 AND l.tiers_id = $2 AND l.compte_numero = $3 \
           AND e.date_comptable BETWEEN $4::date AND $5::date",
    )
    .bind(b.c.dossier.uuid())
    .bind(tiers)
    .bind(comptes().collectif.to_string())
    .bind(du)
    .bind(au)
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
    .parse()
    .unwrap()
}

/// Paramètres et ressources refusés : tiers inconnu (404), paramètre inconnu ou mal formé (400).
#[tokio::test]
async fn refus_des_parametres_et_tiers_inconnu() {
    let b = banc().await;
    let inconnu = Uuid::new_v4();
    assert_eq!(
        statut(&b, &format!("releves/{inconnu}")).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        statut(&b, &format!("balance-agee?tiers={inconnu}")).await,
        StatusCode::NOT_FOUND
    );
    for suffixe in [
        "balance-agee?inconnu=1",
        "balance-agee?exercice=2025",
        "grand-livre?bornes=30",
        "balance?format=3",
        "grand-livre?exercice=2025&du=2025-03-01&au=2025-02-01",
        "grand-livre?exercice=2025&au=2026-01-15",
        "balance?limite=0",
    ] {
        assert_eq!(
            statut(&b, suffixe).await,
            StatusCode::BAD_REQUEST,
            "{suffixe}"
        );
    }
}

/// Plus d'écritures que la borne de l'instance : 409 `edition_trop_volumineuse` (comme L2).
#[tokio::test]
async fn edition_trop_volumineuse() {
    let b = banc().await;
    let t = b.f.tiers;
    facture(&b, "2025-01-10", "100", t, None).await;
    facture(&b, "2025-01-11", "100", t, None).await;
    let mut reglages = commun::serveur::reglages_de_test();
    reglages.facteurs.cle_instance = Some(commun::serveur::cle_de_test());
    reglages.editions_ecritures_max = 1;
    let etat = Application::avec_horloge(
        b.env.application.clone(),
        b.env.lecture_audit.clone(),
        Arc::new(Autorisation::charger().unwrap()),
        Arc::new(AuthentificationTest::default()),
        reglages,
        Arc::new(HorlogeTest::default()),
    );
    let borne = routeur(&etat);
    let r = lire(
        &borne,
        &chemin(&b, "balance-agee?date=2025-03-31"),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["erreur"], "edition_trop_volumineuse");
}

/// Lecture seule : aucune ligne ajoutée ni modifiée, ni au journal d'audit ni ailleurs.
#[tokio::test]
async fn lecture_sans_aucune_ecriture() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, "2025-01-10", "1000", t, None).await;
    let r = reglement(&b, "2025-01-20", "1000", t).await;
    lettrer(&b, &[f, r]).await;
    let audit = b.compter("audit_dossier").await;
    let lettrages = b.compter("lettrage").await;
    for suffixe in [
        "balance-agee?date=2025-03-31".to_owned(),
        "grand-livre?exercice=2025".to_owned(),
        "balance?exercice=2025".to_owned(),
        format!("releves/{t}"),
        format!("releves/{t}?contenu=ouvertes"),
    ] {
        lu(&b, &suffixe).await;
    }
    assert_eq!(b.compter("audit_dossier").await, audit);
    assert_eq!(b.compter("lettrage").await, lettrages);
}

/// RLS : sans contexte de tenant, le rôle applicatif ne voit aucune ligne lue par ces éditions ;
/// au contexte d'un autre dossier, les lectures de `base::editions_tiers` ne rendent rien.
#[tokio::test]
async fn rls_sans_contexte_ne_voit_rien() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, "2025-01-10", "1000", t, Some("2025-02-10")).await;
    // Transaction ouverte sans `ouvrir_transaction` : aucun contexte de tenant.
    let mut nue = b.env.application.begin().await.unwrap();
    for (table, requete) in [
        ("ecriture_validee", "SELECT count(*) FROM ecriture_validee"),
        (
            "ecriture_validee_ligne",
            "SELECT count(*) FROM ecriture_validee_ligne",
        ),
        ("echeance_ligne", "SELECT count(*) FROM echeance_ligne"),
        ("lettrage", "SELECT count(*) FROM lettrage"),
    ] {
        let n: i64 = sqlx::query_scalar(requete)
            .fetch_one(&mut *nue)
            .await
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    nue.rollback().await.unwrap();
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, IdDossier::nouveau(), b.c.administrateur),
    )
    .await
    .unwrap();
    let lues = api::base::editions_tiers::validees_de_tiers(
        &mut tx,
        jour(2025, 1, 1),
        jour(2025, 12, 31),
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(lues.elements, Vec::new());
    let echeances = api::base::editions_tiers::echeances(&mut tx, &[f])
        .await
        .unwrap();
    assert_eq!(echeances.initiales.len(), 0);
    tx.annuler().await.unwrap();
}

/// Tiers fusionné (ADR 0031 point 4) : les lignes de la source sont lues sous le tiers résolu
/// (la cible), en un seul bloc ; somme des tranches = solde auxiliaire des deux tiers (oracle SQL)
/// ; le relevé et le filtre demandés sur la source rendent la cible.
#[tokio::test]
async fn tiers_fusionne_lu_sous_le_tiers_resolu() {
    let b = banc().await;
    let t = b.f.tiers;
    let s = autre_tiers(&b, "Doublon du client").await;
    facture(&b, "2025-01-10", "1000", t, Some("2025-02-09")).await;
    facture(&b, "2025-03-01", "500", s, None).await;
    reglement(&b, "2025-03-10", "300", s).await;
    let r = envoyer(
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
    assert!(r.statut.is_success(), "{}", r.texte());

    let bal = lu(&b, "balance-agee?date=2025-03-31").await;
    let blocs = bal["tiers"].as_array().unwrap();
    assert_eq!(blocs.len(), 1, "{bal}");
    let bt = tiers_de(&bal, t);
    assert_eq!(bt["solde"], "1200");
    assert_eq!(
        colonnes(&bt["colonnes"]),
        [
            paire("0", "0"),
            paire("500", "300"),
            paire("1000", "0"),
            paire("0", "0"),
            paire("0", "0"),
        ]
    );
    let oracle: i64 = solde_auxiliaire(&b, t, "2025-03-31")
        .await
        .parse::<i64>()
        .unwrap()
        + solde_auxiliaire(&b, s, "2025-03-31")
            .await
            .parse::<i64>()
            .unwrap();
    assert_eq!(somme_colonnes(&colonnes(&bt["colonnes"])), oracle);
    // Le relevé demandé sur la source est celui de la cible.
    let releve = lu(&b, &format!("releves/{s}?contenu=ouvertes&date=2025-03-31")).await;
    assert_eq!(releve["id"], t.to_string());
    assert_eq!(releve["blocs"][0]["solde_final"], "1200");
    // Filtre de tiers sur la source : le bloc de la cible, toutes ses lignes.
    let filtree = lu(&b, &format!("balance?exercice=2025&tiers={s}")).await;
    assert_eq!(filtree["lignes"].as_array().unwrap().len(), 1);
    assert_eq!(filtree["lignes"][0]["tiers"], t.to_string());
    assert_eq!(filtree["totaux"][4], "1200");
}

/// Mesure (ADR 0033 point 4, non bloquante, jamais lancée en CI) : balance âgée sur un jeu
/// synthétique de 10 000 écritures validées (20 000 lignes, 2 000 tiers), insérées en bloc par le
/// super-utilisateur. Affiche la durée de la première page ; n'affirme aucune durée (README,
/// « Tests déterministes sous charge »). `cargo test -p api --all-features --test editions_tiers
/// -- --ignored --nocapture mesure`.
#[tokio::test]
#[ignore = "mesure de performance, lancée à la main"]
async fn mesure_balance_agee_20000_lignes() {
    let b = banc().await;
    let (cabinet, dossier) = (b.c.cabinet.uuid(), b.c.dossier.uuid());
    sqlx::query(
        "INSERT INTO tiers (cabinet_id, dossier_id, id, nom, type, compte_collectif, actif, code) \
         SELECT $1, $2, gen_random_uuid(), 'Client ' || i, 'client', $3, true, \
                'M' || lpad(i::text, 6, '0') \
         FROM generate_series(1, 2000) AS i",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(comptes().collectif.to_string())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let piece =
        commun::pieces::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    let code = journal_de_saisie();
    sqlx::query(
        "WITH j AS (SELECT id FROM journal WHERE dossier_id = $2 AND code = $3), \
              x AS (SELECT id FROM exercice WHERE dossier_id = $2 ORDER BY debut LIMIT 1), \
              t AS (SELECT id, row_number() OVER (ORDER BY id) - 1 AS k FROM tiers \
                    WHERE dossier_id = $2 AND code LIKE 'M%') \
         INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
             sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
             empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         SELECT $1, $2, gen_random_uuid(), (SELECT id FROM j), (SELECT id FROM x), i, \
                $3 || '-2025-' || lpad(i::text, 6, '0'), \
                DATE '2025-01-01' + (i % 330), 'Écriture synthétique', 1, 'fictif', \
                sha256(i::text::bytea), sha256((i - 1)::text::bytea), i, $4, \
                DATE '2025-01-01' + (i % 330), now() \
         FROM generate_series(1, 10000) AS i",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(&code)
    .bind(b.c.administrateur.uuid())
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
                CASE WHEN (e.rang % 3 = 0) = (p.position = 1) THEN 'credit' ELSE 'debit' END, \
                100 + e.rang % 900, \
                CASE p.position WHEN 1 THEN (SELECT id FROM t WHERE k = e.rang % 2000) END \
         FROM e CROSS JOIN (VALUES (1::int2), (2::int2)) AS p (position)",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(comptes().collectif.to_string())
    .bind(caisse())
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
             position, role) \
         SELECT $1, $2, id, $3, 1, 'principale' FROM ecriture_validee WHERE dossier_id = $2",
    )
    .bind(cabinet)
    .bind(dossier)
    .bind(piece)
    .execute(&b.env.admin)
    .await
    .unwrap();
    // Statistiques à jour, comme après le passage de l'autovacuum sur un dossier réel (un insert
    // en bloc sans ANALYZE donne un plan à boucles imbriquées sans rapport avec la production).
    for table in [
        "ecriture_validee",
        "ecriture_validee_ligne",
        "ecriture_validee_piece",
        "tiers",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("ANALYZE {table}")))
            .execute(&b.env.admin)
            .await
            .unwrap();
    }
    // Mémoire résidente du processus de test (Linux, `/proc/self/status`), avant et après.
    let memoire = |champ: &str| -> String {
        std::fs::read_to_string("/proc/self/status")
            .unwrap_or_default()
            .lines()
            .find(|l| l.starts_with(champ))
            .unwrap_or_default()
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_owned()
    };
    let avant = memoire("VmRSS:");
    let debut = std::time::Instant::now();
    let bal = lu(&b, "balance-agee?date=2025-12-31&limite=500").await;
    let duree = debut.elapsed();
    println!(
        "balance âgée : 10 000 écritures, 20 000 lignes, {} tiers ouverts sur la page, {duree:?} ; \
         VmRSS avant {avant} kB, pic du processus (VmHWM) {} kB",
        bal["tiers"].as_array().unwrap().len(),
        memoire("VmHWM:")
    );
    assert!(bal["suivant"].is_string());
}
