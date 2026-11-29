//! Lettrage manuel, dé-lettrage par rupture, lettres (L3-18, PR 9a de `docs/lots/L3.md` ;
//! ADR 0032 ; spec §10.1) : lettrage « au kilomètre » partiel puis total, conditions de Tryton,
//! rupture en ajout seul et refus après clôture de l'exercice (B2 option 1), concurrence (verrou
//! du compte), RLS avec le rôle applicatif, seconde barrière, audit sans valeur, aucune écriture
//! validée modifiée.
//!
//! Écritures validées par les routes (chaîne réelle). Aucun numéro de compte écrit en dur : compte
//! collectif des tiers, caisse et banque tirés des données de `syscohada`
//! (`commun::referentiel::comptes`).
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
use commun::banc::{Banc, aujourd, banc, caisse, code, contenu};
use commun::brouillard::{journal_de_saisie, ligne};
use commun::referentiel::comptes;
use commun::serveur::{Reponse, envoyer, lire};
use compta_core::TexteCourt;
use serde_json::{Value, json};
use uuid::Uuid;

const MOTIF: &str = "Règlement imputé sur la mauvaise facture";

fn chemin(b: &Banc, suffixe: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/lettrage{suffixe}",
        b.c.cabinet, b.c.dossier
    )
}

fn ligne_tiers(sens: &str, montant: &str, tiers: Uuid) -> String {
    format!(
        r#"{{"compte":"{}","sens":"{sens}","montant":"{montant}","tiers":"{tiers}"}}"#,
        comptes().collectif
    )
}

/// Valide une écriture du jour par les routes (brouillon, pièce, valideur) ; rend son id.
async fn valider(b: &Banc, lignes: &[String]) -> Uuid {
    let corps = contenu(&journal_de_saisie(), &aujourd(), lignes, "");
    let (id, version) = b.pret_avec(&corps).await;
    let r = b.valider(id, version).await;
    assert!(r.statut.is_success(), "{}", r.texte());
    r.json()["id"].as_str().unwrap().parse().unwrap()
}

/// Facture du tiers : ligne 1 au débit du compte collectif.
async fn facture(b: &Banc, tiers: Uuid, montant: &str) -> Uuid {
    valider(
        b,
        &[
            ligne_tiers("debit", montant, tiers),
            ligne(caisse(), "credit", montant),
        ],
    )
    .await
}

/// Règlement du tiers : ligne 1 au crédit du compte collectif.
async fn reglement(b: &Banc, tiers: Uuid, montant: &str) -> Uuid {
    valider(
        b,
        &[
            ligne_tiers("credit", montant, tiers),
            ligne(caisse(), "debit", montant),
        ],
    )
    .await
}

fn corps_lignes(lignes: &[(Uuid, u16)]) -> String {
    json!({"lignes": lignes
        .iter()
        .map(|(e, p)| json!({"ecriture": e.to_string(), "position": p}))
        .collect::<Vec<_>>()})
    .to_string()
}

async fn lettrer_par(b: &Banc, u: IdUtilisateur, lignes: &[(Uuid, u16)]) -> Reponse {
    envoyer(
        &b.routeur,
        &chemin(b, "/lettrages"),
        Some(u),
        &corps_lignes(lignes),
        None,
    )
    .await
}

async fn lettrer(b: &Banc, lignes: &[(Uuid, u16)]) -> Value {
    let r = lettrer_par(b, b.c.collaborateur, lignes).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()
}

async fn rompre(b: &Banc, lettrage: &str) -> Reponse {
    envoyer(
        &b.routeur,
        &chemin(b, &format!("/lettrages/{lettrage}/rupture")),
        Some(b.valideur),
        &json!({ "motif": MOTIF }).to_string(),
        None,
    )
    .await
}

async fn lire_tiers(b: &Banc, tiers: Uuid) -> Value {
    let r = lire(
        &b.routeur,
        &chemin(b, &format!("/tiers/{tiers}")),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

/// Résiduel de la ligne (écriture, position) dans une réponse qui porte `lignes`.
fn residuel(lignes: &Value, ecriture: Uuid, position: i64) -> String {
    lignes
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["ecriture"] == ecriture.to_string() && l["position"] == position)
        .unwrap()["residuel"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn lettres(lignes: &Value, ecriture: Uuid) -> Vec<String> {
    lignes
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["ecriture"] == ecriture.to_string())
        .unwrap()["lettres"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect()
}

/// Empreinte de toutes les écritures validées et de leurs lignes du dossier (tous les champs).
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

/// Un second tiers client du dossier (code de la production, sans l'API).
async fn autre_tiers(b: &Banc) -> Uuid {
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
            nom: TexteCourt::parse("Second client").unwrap(),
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

#[tokio::test]
async fn lettrage_au_kilometre_partiel_puis_total_sans_toucher_les_ecritures() {
    let b = banc().await;
    let t = b.f.tiers;
    let f1 = facture(&b, t, "1000").await;
    let f2 = facture(&b, t, "500").await;
    let r1 = reglement(&b, t, "1200").await;
    let avant = instantane_valide(&b).await;

    // Un appel, trois lignes ; ordre de la sélection indifférent : imputation du plus ancien au
    // plus récent (Tryton `move.py:1873-1874`, Odoo `:2735-2745`).
    let a = lettrer(&b, &[(r1, 1), (f2, 1), (f1, 1)]).await;
    assert_eq!(a["lettre"], "A");
    assert_eq!(a["origine"], "manuelle");
    assert_eq!(a["date"], aujourd());
    assert_eq!(a["total"], false);
    assert_eq!(a["avertissements"], json!([]));
    assert_eq!(
        a["liens"],
        json!([
            {"debit": {"ecriture": f1.to_string(), "position": 1},
             "credit": {"ecriture": r1.to_string(), "position": 1}, "montant": "1000"},
            {"debit": {"ecriture": f2.to_string(), "position": 1},
             "credit": {"ecriture": r1.to_string(), "position": 1}, "montant": "200"},
        ])
    );
    assert_eq!(residuel(&a["lignes"], f1, 1), "0");
    assert_eq!(residuel(&a["lignes"], f2, 1), "300");
    assert_eq!(residuel(&a["lignes"], r1, 1), "0");

    // Le complément : nouvelle lettre ; la facture partielle porte deux lettres.
    assert_eq!(instantane_valide(&b).await, avant);
    let r2 = reglement(&b, t, "300").await;
    let avant = instantane_valide(&b).await;
    let bb = lettrer(&b, &[(f2, 1), (r2, 1)]).await;
    assert_eq!(bb["lettre"], "B");
    assert_eq!(bb["total"], true);
    let lu = lire_tiers(&b, t).await;
    assert_eq!(lu["id"], t.to_string());
    let compte = &lu["comptes"][0];
    assert_eq!(compte["compte"]["numero"], comptes().collectif.to_string());
    for e in [f1, f2, r1, r2] {
        assert_eq!(residuel(&compte["lignes"], e, 1), "0");
    }
    assert_eq!(lettres(&compte["lignes"], f2), ["A", "B"]);
    assert_eq!(lettres(&compte["lignes"], f1), ["A"]);
    let lettrages = compte["lettrages"].as_array().unwrap();
    assert_eq!(lettrages.len(), 2);
    // A est devenu total avec le complément B : statut calculé, jamais stocké.
    assert!(lettrages.iter().all(|l| l["total"] == true));
    assert_eq!(lettrages[0]["date_effet"], aujourd());

    // Somme des liens = montant imputé ; débit imputé = crédit imputé, résiduel jamais négatif.
    let (debit, credit): (String, String) = sqlx::query_as(
        "SELECT sum(montant)::text, sum(montant)::text FROM lettrage_lien WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!((debit.as_str(), credit.as_str()), ("1500", "1500"));
    let negatifs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ecriture_validee_ligne l WHERE l.dossier_id = $1 AND l.montant < \
         (SELECT COALESCE(sum(k.montant), 0) FROM lettrage_lien k WHERE k.dossier_id = l.dossier_id \
          AND ((k.debit_ecriture_id, k.debit_position) = (l.ecriture_id, l.position) \
               OR (k.credit_ecriture_id, k.credit_position) = (l.ecriture_id, l.position)))",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(negatifs, 0);

    // Aucune écriture validée ni aucun contenu haché n'a changé ; la chaîne se recalcule.
    assert_eq!(instantane_valide(&b).await, avant);
    assert!(b.chaine_valide().await);

    // Une ligne soldée ne se relettre pas (Tryton : `msg_line_already_reconciled`).
    let r3 = reglement(&b, t, "100").await;
    let r = lettrer_par(&b, b.c.administrateur, &[(f1, 1), (r3, 1)]).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "lettrage_ligne_soldee");
}

#[tokio::test]
async fn conditions_de_tryton_verifiees() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let refus = |reponse: &Reponse, statut: StatusCode, attendu: &str| {
        assert_eq!(reponse.statut, statut, "{}", reponse.texte());
        assert_eq!(code(reponse), attendu);
    };
    let u = b.c.administrateur;
    let n = StatusCode::UNPROCESSABLE_ENTITY;

    // Ligne inexistante, ou d'un autre dossier : même refus.
    refus(
        &lettrer_par(&b, u, &[(f, 1), (Uuid::new_v4(), 1)]).await,
        n,
        "lettrage_ligne_inconnue",
    );
    commun::referentiel::doter(&b.env.application, b.c.cabinet, b.c.autre_dossier, u).await;
    let ailleurs =
        commun::brouillard::doter_validee(&b.env.admin, b.c.cabinet, b.c.autre_dossier, u).await;
    refus(
        &lettrer_par(&b, u, &[(f, 1), (ailleurs, 2)]).await,
        n,
        "lettrage_ligne_inconnue",
    );
    // Comptes différents (le compte collectif et la caisse).
    refus(
        &lettrer_par(&b, u, &[(f, 1), (f, 2)]).await,
        n,
        "lettrage_comptes_differents",
    );
    // Compte non lettrable (caisse : marque `lettrable` absente des données).
    refus(
        &lettrer_par(&b, u, &[(f, 2), (r, 2)]).await,
        n,
        "lettrage_compte_non_lettrable",
    );
    // Un seul sens ; ligne en double.
    let f2 = facture(&b, t, "200").await;
    refus(
        &lettrer_par(&b, u, &[(f, 1), (f2, 1)]).await,
        n,
        "lettrage_sens_manquant",
    );
    refus(
        &lettrer_par(&b, u, &[(f, 1), (r, 1), (f, 1)]).await,
        n,
        "lettrage_ligne_en_double",
    );
    // Tiers différents (Tryton `move.py:676-682`).
    let autre = autre_tiers(&b).await;
    let r_autre = reglement(&b, autre, "1000").await;
    refus(
        &lettrer_par(&b, u, &[(f, 1), (r_autre, 1)]).await,
        n,
        "lettrage_tiers_differents",
    );
    // Forme : position nulle, champ inconnu, trop de lignes.
    let r0 = envoyer(
        &b.routeur,
        &chemin(&b, "/lettrages"),
        Some(u),
        &json!({"lignes": [{"ecriture": f.to_string(), "position": 0}]}).to_string(),
        None,
    )
    .await;
    assert_eq!(r0.statut, StatusCode::BAD_REQUEST);
    let r0 = envoyer(
        &b.routeur,
        &chemin(&b, "/lettrages"),
        Some(u),
        &json!({"lignes": [], "compte": "x"}).to_string(),
        None,
    )
    .await;
    assert_eq!(r0.statut, StatusCode::BAD_REQUEST);
    let trop: Vec<(Uuid, u16)> = (0..=200).map(|_| (f, 1)).collect();
    refus(
        &lettrer_par(&b, u, &trop).await,
        n,
        "lettrage_trop_de_lignes",
    );
    // Rôle : l'auditeur ne lettre pas (Cedar, puis rôle relu en base).
    let a = lettrer_par(&b, b.auditeur, &[(f, 1), (r, 1)]).await;
    assert_eq!(a.statut, StatusCode::FORBIDDEN);
    // Rien n'a été écrit par les refus.
    assert_eq!(b.compter("lettrage").await, 0);
    assert_eq!(b.compter("lettrage_lien").await, 0);
    // Une ligne d'un compte lettrable sans tiers ni période contrôlée : le lettrage réussit.
    lettrer(&b, &[(f, 1), (r, 1)]).await;
}

#[tokio::test]
async fn rupture_en_ajout_seul_puis_relettrage() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let id = a["id"].as_str().unwrap().to_owned();
    let avant = instantane_valide(&b).await;
    let liens: Vec<(Uuid, i16, String)> = sqlx::query_as(
        "SELECT lettrage_id, position, montant::text FROM lettrage_lien WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();

    // Motif exigé, contrôlé (vide, trop long, caractère de format).
    for motif in ["", "   ", &"x".repeat(401), "a\u{202E}b"] {
        let rep = envoyer(
            &b.routeur,
            &chemin(&b, &format!("/lettrages/{id}/rupture")),
            Some(b.valideur),
            &json!({ "motif": motif }).to_string(),
            None,
        )
        .await;
        assert_eq!(rep.statut, StatusCode::UNPROCESSABLE_ENTITY, "{motif}");
        assert_eq!(code(&rep), "lettrage_motif_invalide");
    }
    let rep = rompre(&b, &id).await;
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    let rupture = rep.json();
    assert_eq!(rupture["lettrage"], id);
    assert_eq!(rupture["lettre"], "A");
    assert_eq!(rupture["date"], aujourd());
    assert_eq!(residuel(&rupture["lignes"], f, 1), "1000");
    assert_eq!(residuel(&rupture["lignes"], r, 1), "1000");

    // Ajout seul : le lettrage et ses liens sont toujours là, intacts ; une rupture de plus.
    assert_eq!(b.compter("lettrage").await, 1);
    let apres: Vec<(Uuid, i16, String)> = sqlx::query_as(
        "SELECT lettrage_id, position, montant::text FROM lettrage_lien WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(apres, liens);
    assert_eq!(b.compter("lettrage_rupture").await, 1);
    assert_eq!(instantane_valide(&b).await, avant);

    // Au plus une rupture.
    let rep = rompre(&b, &id).await;
    assert_eq!(rep.statut, StatusCode::CONFLICT);
    assert_eq!(code(&rep), "lettrage_deja_rompu");

    // Re-lettrer crée un nouveau lettrage, nouvelle lettre ; A n'est jamais réutilisée.
    let bb = lettrer(&b, &[(f, 1), (r, 1)]).await;
    assert_eq!(bb["lettre"], "B");
    let lu = lire_tiers(&b, t).await;
    let compte = &lu["comptes"][0];
    assert_eq!(lettres(&compte["lignes"], f), ["B"]);
    let lettrages = compte["lettrages"].as_array().unwrap();
    assert_eq!(lettrages[0]["lettre"], "A");
    assert_eq!(lettrages[0]["rupture"]["motif"], MOTIF);
    assert_eq!(lettrages[0]["total"], false);
    assert_eq!(lettrages[1]["lettre"], "B");
    assert_eq!(lettrages[1]["rupture"], Value::Null);
    // Rangs d'opération persistés : lettrage A (1), rupture (2), lettrage B (3).
    let rangs: Vec<i64> = sqlx::query_scalar(
        "SELECT rang FROM (SELECT rang FROM lettrage WHERE dossier_id = $1 \
         UNION ALL SELECT rang FROM lettrage_rupture WHERE dossier_id = $1) x ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(rangs, [1, 2, 3]);

    // Le rôle applicatif ne peut ni modifier ni supprimer un lien, un lettrage ou une rupture
    // (F2.15) : la rupture est la seule voie.
    for requete in [
        "UPDATE lettrage_lien SET montant = 1",
        "DELETE FROM lettrage_lien",
        "UPDATE lettrage SET lettre = 'Z'",
        "DELETE FROM lettrage",
        "DELETE FROM lettrage_rupture",
        "UPDATE lettrage_rupture SET motif = 'autre'",
        "DELETE FROM compteur_lettrage",
    ] {
        let mut tx = ouvrir_transaction(
            &b.env.application,
            ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
        )
        .await
        .unwrap();
        let e = sqlx::query(sqlx::AssertSqlSafe(requete.to_owned()))
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("permission denied"),
            "{requete} : {e}"
        );
    }
    // Lecture sans paramètre ; compte non lettrable : 422 ; compte lettrable : ses lignes.
    let collectif: Uuid =
        sqlx::query_scalar("SELECT id FROM compte WHERE dossier_id = $1 AND numero = $2")
            .bind(b.c.dossier.uuid())
            .bind(comptes().collectif.to_string())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    let rep = lire(
        &b.routeur,
        &chemin(&b, &format!("/comptes/{collectif}")),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(rep.statut, StatusCode::OK, "{}", rep.texte());
    assert_eq!(
        rep.json()["comptes"][0]["lettrages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let rep = lire(
        &b.routeur,
        &chemin(&b, &format!("/comptes/{}", b.f.compte)),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(rep.statut, StatusCode::UNPROCESSABLE_ENTITY);
    let rep = lire(
        &b.routeur,
        &chemin(&b, &format!("/tiers/{t}?x=1")),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(rep.statut, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn delettrage_refuse_apres_cloture_de_l_exercice_du_lettrage() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let f2 = facture(&b, t, "400").await;
    let r2 = reglement(&b, t, "400").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let id = a["id"].as_str().unwrap().to_owned();
    // Exercice des pièces (et de l'opération) clos (B2 ; spec §10.1).
    b.sql(&format!(
        "UPDATE periode SET statut = 'cloturee', statut_par = '{}', statut_le = now() \
         WHERE dossier_id = $1",
        b.c.administrateur
    ))
    .await;
    b.sql("UPDATE exercice SET statut = 'cloture' WHERE dossier_id = $1")
        .await;
    let rep = rompre(&b, &id).await;
    assert_eq!(rep.statut, StatusCode::CONFLICT, "{}", rep.texte());
    assert_eq!(code(&rep), "lettrage_exercice_clos");
    assert_eq!(b.compter("lettrage_rupture").await, 0);
    // Lettrer reste possible (aucun contrôle de période au lettrage, consensus des moteurs) ;
    // l'avertissement signale qu'il ne pourra pas être rompu.
    let bb = lettrer(&b, &[(f2, 1), (r2, 1)]).await;
    assert_eq!(bb["lettre"], "B");
    assert_eq!(bb["avertissements"], json!(["lettrage_non_rompable"]));
}

/// Amendement du 2026-11-29 (ADR 0032 point 5) : l'exercice des **pièces** décide, pas la date
/// de l'opération. N est clos, N+1 ouvert ; toutes les opérations sont datées du jour (dans N).
#[tokio::test]
async fn rupture_selon_l_exercice_des_pieces_liees() {
    let b = banc().await;
    let t = b.f.tiers;
    // Pièces de N, validées par les routes.
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let m = facture(&b, t, "1000").await;
    // Exercice N+1 ouvert, trois pièces lettrables datées dedans.
    let rep = envoyer(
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
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    let debut_suivant: time::Date = sqlx::query_scalar(
        "SELECT debut FROM exercice WHERE dossier_id = $1 ORDER BY debut DESC LIMIT 1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let mut suivantes = Vec::new();
    for sens in ["credit", "debit", "credit"] {
        suivantes.push(
            commun::lettrage::ecriture_lettrable_datee(
                &b.env.admin,
                b.c.cabinet,
                b.c.dossier,
                b.c.administrateur,
                t,
                sens,
                debut_suivant + time::Duration::days(14),
            )
            .await,
        );
    }
    // N clos (comme `delettrage_refuse_apres_cloture_de_l_exercice_du_lettrage`).
    b.sql(&format!(
        "UPDATE periode SET statut = 'cloturee', statut_par = '{}', statut_le = now() \
         WHERE dossier_id = $1 AND debut < '{debut_suivant}'",
        b.c.administrateur
    ))
    .await;
    b.sql(&format!(
        "UPDATE exercice SET statut = 'cloture' WHERE dossier_id = $1 \
         AND debut < '{debut_suivant}'"
    ))
    .await;
    // Pièces de N, lettrées après la clôture : accepté, averti, jamais rompu.
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    assert_eq!(a["avertissements"], json!(["lettrage_non_rompable"]));
    let rep = rompre(&b, a["id"].as_str().unwrap()).await;
    assert_eq!(rep.statut, StatusCode::CONFLICT, "{}", rep.texte());
    assert_eq!(code(&rep), "lettrage_exercice_clos");
    // Mélange (une pièce de N, une de N+1) : idem.
    let x = lettrer(&b, &[(m, 1), (suivantes[0], 1)]).await;
    assert_eq!(x["avertissements"], json!(["lettrage_non_rompable"]));
    let rep = rompre(&b, x["id"].as_str().unwrap()).await;
    assert_eq!(code(&rep), "lettrage_exercice_clos");
    // Pièces toutes de N+1, ouvert : rompable sans avertissement, bien que l'opération soit
    // datée dans N, clos (l'ancienne règle la refusait).
    let o = lettrer(&b, &[(suivantes[1], 1), (suivantes[2], 1)]).await;
    assert_eq!(o["avertissements"], json!([]));
    let rep = rompre(&b, o["id"].as_str().unwrap()).await;
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    assert_eq!(b.compter("lettrage_rupture").await, 1);
}

#[tokio::test]
async fn rupture_acceptee_avant_cloture() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    // Une période verrouillée ne gêne ni la rupture ni le lettrage (aucun contrôle de verrou).
    b.sql("UPDATE periode SET statut = 'verrouillee' WHERE dossier_id = $1")
        .await;
    let rep = rompre(&b, a["id"].as_str().unwrap()).await;
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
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

/// Une transaction tient le verrou du compte de la ligne `(ecriture, 1)` (compteur `FOR
/// UPDATE`) ; rend la transaction et son pid.
async fn tenir_le_compte(b: &Banc, ecriture: Uuid) -> (api::base::TransactionTenant, i32) {
    let (mut tx, pid) = transaction(b).await;
    assert!(
        api::base::lettrage::verrouiller_compte_de_ligne(&mut tx, ecriture, 1)
            .await
            .unwrap()
            .is_some()
    );
    (tx, pid)
}

fn tries(x: &Reponse, y: &Reponse) -> [StatusCode; 2] {
    let mut s = [x.statut, y.statut];
    s.sort();
    s
}

#[tokio::test]
async fn operations_concurrentes_chevauchees_sur_un_compte() {
    let b = banc().await;
    let t = b.f.tiers;

    // Chaque scénario : une transaction tient le verrou du compte, les deux requêtes sont
    // observées **bloquées ensemble** (`pg_blocking_pids`), puis le verrou est relâché : elles se
    // sont bien chevauchées, et se suivent sous le compteur.

    // 1. Lettrage / lettrage de la même facture : une seule imputation.
    let f = facture(&b, t, "1000").await;
    let (r1, r2) = (
        reglement(&b, t, "1000").await,
        reglement(&b, t, "1000").await,
    );
    let (s1, s2) = ([(f, 1), (r1, 1)], [(f, 1), (r2, 1)]);
    let (h, pid) = tenir_le_compte(&b, f).await;
    let (x, y, ()) = tokio::join!(
        lettrer_par(&b, b.c.collaborateur, &s1),
        lettrer_par(&b, b.valideur, &s2),
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(
        tries(&x, &y),
        [StatusCode::CREATED, StatusCode::CONFLICT],
        "{} / {}",
        x.texte(),
        y.texte()
    );
    let refus = if x.statut == StatusCode::CONFLICT {
        &x
    } else {
        &y
    };
    assert_eq!(code(refus), "lettrage_ligne_soldee");

    // 2. Lettrage / lettrage de lignes distinctes du même compte : deux lettres distinctes.
    let (f1, f2) = (facture(&b, t, "10").await, facture(&b, t, "20").await);
    let (g1, g2) = (reglement(&b, t, "10").await, reglement(&b, t, "20").await);
    let (s1, s2) = ([(f1, 1), (g1, 1)], [(f2, 1), (g2, 1)]);
    let (h, pid) = tenir_le_compte(&b, f1).await;
    let (x, y, ()) = tokio::join!(
        lettrer_par(&b, b.c.collaborateur, &s1),
        lettrer_par(&b, b.valideur, &s2),
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    assert_eq!(y.statut, StatusCode::CREATED, "{}", y.texte());
    assert_ne!(x.json()["lettre"], y.json()["lettre"]);

    // 3. Rupture / lettrage de la même facture : l'ordre du verrou décide, jamais de double
    // imputation.
    let f3 = facture(&b, t, "500").await;
    let (g3, h3) = (reglement(&b, t, "500").await, reglement(&b, t, "500").await);
    let a = lettrer(&b, &[(f3, 1), (g3, 1)]).await;
    let id = a["id"].as_str().unwrap().to_owned();
    let s3 = [(f3, 1), (h3, 1)];
    let (h, pid) = tenir_le_compte(&b, f3).await;
    let (x, y, ()) = tokio::join!(
        rompre(&b, &id),
        lettrer_par(&b, b.c.collaborateur, &s3),
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(x.statut, StatusCode::CREATED, "{}", x.texte());
    let attendus = if y.statut == StatusCode::CREATED {
        ["0", "500", "0"]
    } else {
        assert_eq!(code(&y), "lettrage_ligne_soldee");
        ["500", "500", "500"]
    };
    assert_eq!(
        residuels_base(&b, &[(f3, 1), (g3, 1), (h3, 1)]).await,
        attendus
    );

    // 4. Rupture / rupture du même lettrage : une seule rupture.
    let f4 = facture(&b, t, "300").await;
    let g4 = reglement(&b, t, "300").await;
    let a = lettrer(&b, &[(f4, 1), (g4, 1)]).await;
    let id = a["id"].as_str().unwrap().to_owned();
    let (h, pid) = tenir_le_compte(&b, f4).await;
    let (x, y, ()) = tokio::join!(rompre(&b, &id), rompre(&b, &id), async {
        attendre_bloques(&b, pid, 2).await;
        h.confirmer().await.unwrap();
    });
    assert_eq!(tries(&x, &y), [StatusCode::CREATED, StatusCode::CONFLICT]);
    let refus = if x.statut == StatusCode::CONFLICT {
        &x
    } else {
        &y
    };
    assert_eq!(code(refus), "lettrage_deja_rompu");
    assert_eq!(b.compter("lettrage_rupture").await, 2);

    // Suite de lettres continue, sans doublon ; aucun résiduel négatif.
    let lettres: Vec<String> =
        sqlx::query_scalar("SELECT lettre FROM lettrage WHERE dossier_id = $1 ORDER BY rang")
            .bind(b.c.dossier.uuid())
            .fetch_all(&b.env.admin)
            .await
            .unwrap();
    let n = lettres.len();
    let suite: Vec<String> = (0..n)
        .map(|i| char::from(b'A' + u8::try_from(i).unwrap()).to_string())
        .collect();
    assert_eq!(lettres, suite);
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

#[tokio::test]
async fn seconde_barriere_autonome_sous_concurrence_et_meme_tiers() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "600").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let lettrage: Uuid = a["id"].as_str().unwrap().parse().unwrap();
    let r2 = reglement(&b, t, "1000").await;
    let (cab, dos) = (b.c.cabinet.uuid(), b.c.dossier.uuid());
    let inserer = "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
                   debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, \
                   montant) VALUES ($1, $2, $3, $4, $5, 1, $6, 1, $7::numeric)";

    // Deux insertions directes concurrentes (sans l'API ni son verrou) de 300 chacune sur la
    // facture, à qui il reste 400 : la seconde attend le compteur pris par le déclencheur de la
    // première, puis voit son lien et refuse le résiduel négatif.
    let (mut t1, pid1) = transaction(&b).await;
    sqlx::query(inserer)
        .bind(cab)
        .bind(dos)
        .bind(lettrage)
        .bind(9_i16)
        .bind(f)
        .bind(r2)
        .bind("300")
        .execute(t1.connexion())
        .await
        .unwrap();
    let (mut t2, _) = transaction(&b).await;
    let (second, ()) = tokio::join!(
        async {
            sqlx::query(inserer)
                .bind(cab)
                .bind(dos)
                .bind(lettrage)
                .bind(10_i16)
                .bind(f)
                .bind(r2)
                .bind("300")
                .execute(t2.connexion())
                .await
        },
        async {
            attendre_bloques(&b, pid1, 1).await;
            t1.confirmer().await.unwrap();
        }
    );
    let e = second.unwrap_err();
    assert!(e.to_string().contains("résiduel négatif"), "{e}");
    drop(t2);

    // Même tiers, en base : une ligne d'un autre tiers dans le lien, ou un lien d'un autre tiers
    // dans un lettrage déjà commencé.
    let autre = autre_tiers(&b).await;
    let fa = facture(&b, autre, "100").await;
    let ra = reglement(&b, autre, "100").await;
    for (debit, credit) in [(f, ra), (fa, ra)] {
        let (mut tx, _) = transaction(&b).await;
        let e = sqlx::query(inserer)
            .bind(cab)
            .bind(dos)
            .bind(lettrage)
            .bind(11_i16)
            .bind(debit)
            .bind(credit)
            .bind("1")
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("tiers différents"), "{e}");
    }
}

#[tokio::test]
async fn un_lettrage_historique_reste_lisible_si_le_tiers_resolu_change() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    lettrer(&b, &[(f, 1), (r, 1)]).await;
    // Simulation de la rupture d'une fusion de tiers (ADR 0031, PR 7b) : le tiers résolu du
    // règlement n'est plus celui de la facture.
    let autre = autre_tiers(&b).await;
    sqlx::query(
        "UPDATE ecriture_validee_ligne SET tiers_id = $1 WHERE ecriture_id = $2 AND position = 1",
    )
    .bind(autre)
    .bind(r)
    .execute(&b.env.admin)
    .await
    .unwrap();
    let lu = lire_tiers(&b, t).await;
    assert_eq!(residuel(&lu["comptes"][0]["lignes"], f, 1), "0");
    let lu = lire_tiers(&b, autre).await;
    assert_eq!(residuel(&lu["comptes"][0]["lignes"], r, 1), "0");
}

#[tokio::test]
async fn lecture_paginee_par_curseur_stable() {
    let b = banc().await;
    let t = b.f.tiers;
    let mut ecritures = Vec::new();
    for montant in ["100", "200", "300"] {
        ecritures.push(facture(&b, t, montant).await);
    }
    let page = |parametres: String| {
        let chemin = chemin(&b, &format!("/tiers/{t}{parametres}"));
        let routeur = b.routeur.clone();
        let auditeur = b.auditeur;
        async move {
            let r = lire(&routeur, &chemin, Some(auditeur)).await;
            assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
            r.json()
        }
    };
    let premiere = page("?limite=2".to_owned()).await;
    let lignes = premiere["comptes"][0]["lignes"].as_array().unwrap().clone();
    assert_eq!(lignes.len(), 2);
    let suivant = premiere["suivant"].as_str().unwrap().to_owned();
    let seconde = page(format!("?limite=2&apres={suivant}")).await;
    let reste = seconde["comptes"][0]["lignes"].as_array().unwrap().clone();
    assert_eq!(reste.len(), 1);
    assert_eq!(seconde["suivant"], Value::Null);
    let vues: Vec<String> = lignes
        .iter()
        .chain(reste.iter())
        .map(|l| l["ecriture"].as_str().unwrap().to_owned())
        .collect();
    let attendues: Vec<String> = ecritures.iter().map(ToString::to_string).collect();
    assert_eq!(vues, attendues);
    // Sans paramètre : une page de 1 000 au plus, ici tout.
    let tout = page(String::new()).await;
    assert_eq!(tout["comptes"][0]["lignes"].as_array().unwrap().len(), 3);
    assert_eq!(tout["suivant"], Value::Null);
    let r = lire(
        &b.routeur,
        &chemin(&b, &format!("/tiers/{t}?limite=5001")),
        Some(b.auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn une_rupture_ne_precede_jamais_son_lettrage() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let id = a["id"].as_str().unwrap();
    // Le fuseau du dossier a changé depuis le lettrage : son jour est postérieur à celui du
    // dossier au moment de la rupture.
    sqlx::query("UPDATE lettrage SET date_operation = date_operation + 1 WHERE id = $1")
        .bind(Uuid::parse_str(id).unwrap())
        .execute(&b.env.admin)
        .await
        .unwrap();
    let demain =
        commun::brouillard::texte_date(commun::brouillard::aujourd_hui() + time::Duration::days(1));
    let rep = rompre(&b, id).await;
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    assert_eq!(rep.json()["date"], demain);
    let entree: String = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%ressource=lettrage_rupture:%'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert!(
        entree.contains(&format!("jour_du_dossier\nvaleur={}", aujourd())),
        "{entree}"
    );
}

#[tokio::test]
async fn rls_et_seconde_barriere_avec_le_role_applicatif() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "600").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let lettrage: Uuid = a["id"].as_str().unwrap().parse().unwrap();
    let r2 = reglement(&b, t, "1000").await;
    // Une écriture validée dans l'autre dossier du cabinet.
    let u = b.c.administrateur;
    commun::referentiel::doter(&b.env.application, b.c.cabinet, b.c.autre_dossier, u).await;
    let ailleurs =
        commun::brouillard::doter_validee(&b.env.admin, b.c.cabinet, b.c.autre_dossier, u).await;
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, u);
    let essai = |requete: &'static str, liaisons: Vec<Uuid>| {
        let pool = b.env.application.clone();
        async move {
            let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
            let mut q = sqlx::query(requete);
            for l in liaisons {
                q = q.bind(l);
            }
            q.execute(tx.connexion()).await.map(|_| ())
        }
    };
    let (cab, dos, autre) = (
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        b.c.autre_dossier.uuid(),
    );
    // Lien vers une ligne d'un autre dossier : clé étrangère composite (dossier compris).
    let e = essai(
        "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
         debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, montant) \
         VALUES ($1, $2, $3, 9, $4, 1, $5, 1, 1)",
        vec![cab, dos, lettrage, ailleurs, r2],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("foreign key"), "{e}");
    // Ligne écrite sous le dossier de l'autre : refusée par la politique (`WITH CHECK`).
    let e = essai(
        "INSERT INTO lettrage (cabinet_id, dossier_id, id, compte_id, lettre, rang, \
         date_operation, origine, auteur, cree_le) \
         SELECT $1, $2, gen_random_uuid(), compte_id, 'ZZ', 99, current_date, 'manuelle', \
                auteur, now() FROM lettrage WHERE id = $3",
        vec![cab, autre, lettrage],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("row-level security"), "{e}");
    // Les tables du lettrage d'un autre dossier sont invisibles.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, u),
    )
    .await
    .unwrap();
    for table in ["lettrage", "lettrage_lien", "compteur_lettrage"] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(tx.connexion())
                .await
                .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    drop(tx);
    // Seconde barrière : un lien qui dépasserait le résiduel (400 restants sur la facture) ou au
    // mauvais sens est refusé par le déclencheur, même sans passer par l'API.
    let e = essai(
        "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
         debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, montant) \
         VALUES ($1, $2, $3, 9, $4, 1, $5, 1, 401)",
        vec![cab, dos, lettrage, f, r2],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("résiduel négatif"), "{e}");
    let e = essai(
        "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
         debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, montant) \
         VALUES ($1, $2, $3, 9, $5, 1, $4, 1, 1)",
        vec![cab, dos, lettrage, f, r2],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("incohérent"), "{e}");
}

#[tokio::test]
async fn audit_chaine_sans_valeur_personnelle() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1234").await;
    let r = reglement(&b, t, "1234").await;
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let rep = rompre(&b, a["id"].as_str().unwrap()).await;
    assert_eq!(rep.statut, StatusCode::CREATED);
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND (contenu LIKE '%ressource=lettrage:%' OR contenu LIKE '%ressource=lettrage_rupture:%') \
         ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 2, "{entrees:?}");
    for e in &entrees {
        verifier_sans_valeur_metier(e, &[MOTIF, "Écriture de test", "Tiers fixe"], &["1234"]);
        assert!(e.contains("lettre"), "{e}");
    }
    assert!(entrees[0].contains("origine"));
    assert!(entrees[1].contains(a["id"].as_str().unwrap()));
    // Les lectures ne s'inscrivent pas ; la chaîne d'audit du dossier se vérifie.
    lire_tiers(&b, t).await;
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

/// Résiduels de l'interface de l'échéancier (`base::lettrage::residuels`), dans le dossier.
async fn residuels_base(b: &Banc, refs: &[(Uuid, i16)]) -> Vec<String> {
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let lus = api::base::lettrage::residuels(&mut tx, refs).await.unwrap();
    refs.iter().map(|r| lus[r].clone()).collect()
}

#[tokio::test]
async fn residuels_par_agregat_egaux_a_ceux_du_registre() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r1 = reglement(&b, t, "250").await;
    let r2 = reglement(&b, t, "100").await;
    let refs = [(f, 1), (r1, 1), (r2, 1)];
    assert_eq!(residuels_base(&b, &refs).await, ["1000", "250", "100"]);
    let a = lettrer(&b, &[(f, 1), (r1, 1)]).await;
    lettrer(&b, &[(f, 1), (r2, 1)]).await;
    let lu = lire_tiers(&b, t).await;
    let lignes = &lu["comptes"][0]["lignes"];
    let du_registre: Vec<String> = refs
        .iter()
        .map(|(e, p)| residuel(lignes, *e, i64::from(*p)))
        .collect();
    assert_eq!(du_registre, ["650", "0", "0"]);
    assert_eq!(residuels_base(&b, &refs).await, du_registre);
    // La rupture rétablit le résiduel, des deux côtés.
    let rep = rompre(&b, a["id"].as_str().unwrap()).await;
    assert_eq!(rep.statut, StatusCode::CREATED);
    assert_eq!(residuels_base(&b, &refs).await, ["900", "250", "0"]);
    // Une ligne d'un autre dossier ou inexistante est absente.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    assert!(
        api::base::lettrage::residuels(&mut tx, &[(Uuid::new_v4(), 1)])
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn revision_d_echeance_et_lettrage_concurrents_se_suivent() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    // Une révision d'échéance (ADR 0033 point 2) tient le verrou du compte de la ligne et lit son
    // résiduel sous ce verrou.
    let mut revision = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(revision.connexion())
        .await
        .unwrap();
    assert!(
        api::base::lettrage::verrouiller_compte_de_ligne(&mut revision, f, 1)
            .await
            .unwrap()
            .is_some()
    );
    let lu = api::base::lettrage::residuels(&mut revision, &[(f, 1)])
        .await
        .unwrap();
    assert_eq!(lu[&(f, 1)], "1000");
    let selection = [(f, 1), (r, 1)];
    let lettrage = lettrer_par(&b, b.c.collaborateur, &selection);
    let revision_terminee = async {
        // Le lettrage attend le verrou tenu par la révision (constaté, sans mesure de durée),
        // puis la révision se termine sur le résiduel lu.
        loop {
            let bloques: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))",
            )
            .bind(pid)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
            if bloques > 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        let relu = api::base::lettrage::residuels(&mut revision, &[(f, 1)])
            .await
            .unwrap();
        assert_eq!(relu[&(f, 1)], "1000");
        revision.confirmer().await.unwrap();
    };
    let (rep, ()) = tokio::join!(lettrage, revision_terminee);
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    // Une révision suivante voit la ligne soldée.
    let mut suivante = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    assert!(
        api::base::lettrage::verrouiller_compte_de_ligne(&mut suivante, f, 1)
            .await
            .unwrap()
            .is_some()
    );
    let lu = api::base::lettrage::residuels(&mut suivante, &[(f, 1)])
        .await
        .unwrap();
    assert_eq!(lu[&(f, 1)], "0");
    assert!(
        api::base::lettrage::verrouiller_compte_de_ligne(&mut suivante, Uuid::new_v4(), 1)
            .await
            .unwrap()
            .is_none()
    );
}

// --- Raccord avec l'échéancier (ADR 0033 point 2 ; PR 8, #266) --------------------------------

fn chemin_echeances(b: &Banc, ecriture: Uuid) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/echeances/{ecriture}",
        b.c.cabinet, b.c.dossier
    )
}

/// Révision de l'échéance de la ligne 1 de `ecriture`, par la route de l'échéancier.
async fn reviser_echeance(b: &Banc, ecriture: Uuid, jours: i64) -> Reponse {
    let nouvelle = commun::brouillard::texte_date(
        commun::brouillard::aujourd_hui() + time::Duration::days(jours),
    );
    envoyer(
        &b.routeur,
        &format!("{}/revisions", chemin_echeances(b, ecriture)),
        Some(b.c.collaborateur),
        &json!({"position": 1, "nouvelle_echeance": nouvelle, "motif": "Report accordé"})
            .to_string(),
        None,
    )
    .await
}

async fn echeance_lue(b: &Banc, ecriture: Uuid) -> Value {
    let r = lire(&b.routeur, &chemin_echeances(b, ecriture), Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()["lignes"][0].clone()
}

#[tokio::test]
async fn l_echeancier_lit_le_residuel_reel_du_lettrage() {
    let b = banc().await;
    let t = b.f.tiers;
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "400").await;
    assert_eq!(echeance_lue(&b, f).await["statut"], "ouverte");
    let a = lettrer(&b, &[(f, 1), (r, 1)]).await;
    let ligne = echeance_lue(&b, f).await;
    assert_eq!(ligne["residuel"], "600");
    assert_eq!(ligne["statut"], "partiellement_reglee");
    let r2 = reglement(&b, t, "600").await;
    lettrer(&b, &[(f, 1), (r2, 1)]).await;
    assert_eq!(echeance_lue(&b, f).await["statut"], "soldee");
    // Une échéance soldée ne se révise plus (ADR 0033 point 2).
    let rep = reviser_echeance(&b, f, 30).await;
    assert_eq!(rep.statut, StatusCode::CONFLICT, "{}", rep.texte());
    assert_eq!(code(&rep), "echeance_soldee");
    // La rupture rétablit le résiduel lu par l'échéancier.
    assert_eq!(
        rompre(&b, a["id"].as_str().unwrap()).await.statut,
        StatusCode::CREATED
    );
    assert_eq!(echeance_lue(&b, f).await["residuel"], "400");
}

#[tokio::test]
async fn imputation_dans_l_ordre_des_echeances_effectives() {
    let b = banc().await;
    let t = b.f.tiers;
    // La première facture (rang de chaîne inférieur) voit son échéance reportée : la seconde,
    // échue plus tôt, est imputée d'abord (ADR 0032 point 1 ; Tryton `move.py:1873-1874`).
    let f1 = facture(&b, t, "1000").await;
    let f2 = facture(&b, t, "1000").await;
    let rep = reviser_echeance(&b, f1, 60).await;
    assert_eq!(rep.statut, StatusCode::CREATED, "{}", rep.texte());
    let r = reglement(&b, t, "1000").await;
    let a = lettrer(&b, &[(f1, 1), (f2, 1), (r, 1)]).await;
    assert_eq!(residuel(&a["lignes"], f2, 1), "0");
    assert_eq!(residuel(&a["lignes"], f1, 1), "1000");
}

#[tokio::test]
async fn revision_reelle_et_lettrage_concurrents_se_suivent() {
    let b = banc().await;
    let t = b.f.tiers;
    let collectif: Uuid =
        sqlx::query_scalar("SELECT id FROM compte WHERE dossier_id = $1 AND numero = $2")
            .bind(b.c.dossier.uuid())
            .bind(comptes().collectif.to_string())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();

    // 1. Un lettrage en cours tient le verrou du compte (inscrit, non validé) : la révision de la
    // facture est observée bloquée, puis relit le résiduel **après** le lettrage : soldée.
    let f = facture(&b, t, "1000").await;
    let r = reglement(&b, t, "1000").await;
    let (mut h, pid) = tenir_le_compte(&b, f).await;
    let lettrage = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO lettrage (cabinet_id, dossier_id, id, compte_id, lettre, rang, \
         date_operation, origine, auteur, cree_le) \
         VALUES ($1, $2, $3, $4, 'A', 1, current_date, 'manuelle', $5, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(lettrage)
    .bind(collectif)
    .bind(b.c.administrateur.uuid())
    .execute(h.connexion())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
         debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, montant) \
         VALUES ($1, $2, $3, 1, $4, 1, $5, 1, 1000)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(lettrage)
    .bind(f)
    .bind(r)
    .execute(h.connexion())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE compteur_lettrage SET derniere_lettre = 'A', dernier_rang = 1 \
         WHERE compte_id = $1",
    )
    .bind(collectif)
    .execute(h.connexion())
    .await
    .unwrap();
    let (rep, ()) = tokio::join!(reviser_echeance(&b, f, 30), async {
        attendre_bloques(&b, pid, 1).await;
        h.confirmer().await.unwrap();
    });
    assert_eq!(rep.statut, StatusCode::CONFLICT, "{}", rep.texte());
    assert_eq!(code(&rep), "echeance_soldee");

    // 2. Révision et lettrage par les routes, chevauchés (un verrou tenu les retient ensemble) :
    // ils se suivent, dans un ordre ou dans l'autre, sans état incohérent.
    let f2 = facture(&b, t, "500").await;
    let r2 = reglement(&b, t, "500").await;
    let s2 = [(f2, 1), (r2, 1)];
    let (h, pid) = tenir_le_compte(&b, f2).await;
    let (revision, lettre, ()) = tokio::join!(
        reviser_echeance(&b, f2, 30),
        lettrer_par(&b, b.c.collaborateur, &s2),
        async {
            attendre_bloques(&b, pid, 2).await;
            h.confirmer().await.unwrap();
        }
    );
    assert_eq!(lettre.statut, StatusCode::CREATED, "{}", lettre.texte());
    if revision.statut == StatusCode::CONFLICT {
        // Lettrage d'abord : la révision a relu une échéance soldée.
        assert_eq!(code(&revision), "echeance_soldee");
    } else {
        assert_eq!(revision.statut, StatusCode::CREATED, "{}", revision.texte());
    }
    assert_eq!(echeance_lue(&b, f2).await["statut"], "soldee");
}

// --- Compléments de lecture demandés par les écrans de L3 (lignes ouvertes, libellé, échéance,
// échéancier d'un tiers) ----------------------------------------------------------------------

fn chemin_echeances_tiers(b: &Banc, tiers: Uuid, parametres: &str) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/echeances/tiers/{tiers}{parametres}",
        b.c.cabinet, b.c.dossier
    )
}

async fn lire_ok(b: &Banc, chemin: &str) -> Value {
    let r = lire(&b.routeur, chemin, Some(b.auditeur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{chemin} : {}", r.texte());
    r.json()
}

fn ecritures_de(lignes: &Value) -> Vec<String> {
    lignes
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["ecriture"].as_str().unwrap().to_owned())
        .collect()
}

/// Lignes d'une lecture du lettrage, toutes pages comprises, en suivant le curseur.
async fn toutes_les_pages(b: &Banc, base: &str, parametres: &str, cle: &str) -> Vec<Value> {
    let mut lues = Vec::new();
    let mut apres = String::new();
    loop {
        let page = lire_ok(b, &format!("{base}?limite=1{parametres}{apres}")).await;
        let lignes = if cle == "comptes" {
            page["comptes"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|c| c["lignes"].as_array().unwrap().clone())
                .collect::<Vec<_>>()
        } else {
            page[cle].as_array().unwrap().clone()
        };
        assert!(lignes.len() <= 1);
        lues.extend(lignes);
        match page["suivant"].as_str() {
            Some(s) => apres = format!("&apres={s}"),
            None => return lues,
        }
    }
}

#[tokio::test]
async fn lecture_des_lignes_ouvertes_avec_libelle_et_echeance() {
    let b = banc().await;
    let t = b.f.tiers;
    let f1 = facture(&b, t, "100").await;
    let f2 = facture(&b, t, "200").await;
    let r = reglement(&b, t, "100").await;
    let f3 = facture(&b, t, "300").await;
    lettrer(&b, &[(f1, 1), (r, 1)]).await;
    // Report de l'échéance de f2 : l'échéance lue est l'effective, celle de f3 la date comptable
    // (aucune échéance saisie : repli, ADR 0033 point 2).
    assert_eq!(
        reviser_echeance(&b, f2, 30).await.statut,
        StatusCode::CREATED
    );
    let reportee = commun::brouillard::texte_date(
        commun::brouillard::aujourd_hui() + time::Duration::days(30),
    );
    // Sans filtre (contrat inchangé) : toutes les lignes, soldées comprises.
    let tout = lire_tiers(&b, t).await;
    let lignes = &tout["comptes"][0]["lignes"];
    let attendues: Vec<String> = [f1, f2, r, f3].iter().map(ToString::to_string).collect();
    assert_eq!(ecritures_de(lignes), attendues);
    for l in lignes.as_array().unwrap() {
        assert_eq!(l["libelle"], "Écriture de test");
        let attendue = if l["ecriture"] == f2.to_string() {
            reportee.clone()
        } else {
            aujourd()
        };
        assert_eq!(l["echeance"], attendue.as_str(), "{l}");
    }
    // Lignes ouvertes : f1 et le règlement, soldés, disparaissent.
    let ouvertes = lire_ok(&b, &chemin(&b, &format!("/tiers/{t}?ouvertes=true"))).await;
    let lignes = &ouvertes["comptes"][0]["lignes"];
    assert_eq!(ecritures_de(lignes), [f2.to_string(), f3.to_string()]);
    assert!(
        lignes
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["residuel"] != "0")
    );
    // `ouvertes=false` : comme sans filtre.
    let explicite = lire_ok(&b, &chemin(&b, &format!("/tiers/{t}?ouvertes=false"))).await;
    assert_eq!(explicite, tout);
    // Pagination stable avec le filtre : une ligne par page, mêmes lignes dans le même ordre.
    let pages = toutes_les_pages(
        &b,
        &chemin(&b, &format!("/tiers/{t}")),
        "&ouvertes=true",
        "comptes",
    )
    .await;
    assert_eq!(
        pages
            .iter()
            .map(|l| l["ecriture"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        [f2.to_string(), f3.to_string()]
    );
    // Même filtre par compte.
    let compte = tout["comptes"][0]["compte"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let par_compte = lire_ok(&b, &chemin(&b, &format!("/comptes/{compte}?ouvertes=true"))).await;
    assert_eq!(
        ecritures_de(&par_compte["comptes"][0]["lignes"]),
        [f2.to_string(), f3.to_string()]
    );
    // Une ligne partiellement lettrée reste ouverte ; soldée, elle sort de la page.
    let r2 = reglement(&b, t, "50").await;
    lettrer(&b, &[(f2, 1), (r2, 1)]).await;
    let ouvertes = lire_ok(&b, &chemin(&b, &format!("/tiers/{t}?ouvertes=true"))).await;
    assert_eq!(
        ecritures_de(&ouvertes["comptes"][0]["lignes"]),
        [f2.to_string(), f3.to_string()]
    );
    assert_eq!(residuel(&ouvertes["comptes"][0]["lignes"], f2, 1), "150");
    // Valeur de filtre invalide : 400.
    for invalide in ["ouvertes=1", "ouvertes=", "ouvertes=true&ouvertes=true"] {
        let r = lire(
            &b.routeur,
            &chemin(&b, &format!("/tiers/{t}?{invalide}")),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{invalide}");
    }
}

/// Fusionne `source` dans `cible` par le code de la production (sans l'API).
async fn fusionner(b: &Banc, source: Uuid, cible: Uuid) {
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    api::base::tiers::verrouiller_ensemble(&mut tx, &[source, cible])
        .await
        .unwrap();
    api::base::tiers::fusionner(
        &mut tx,
        &api::base::tiers::NouvelleFusion {
            id: Uuid::new_v4(),
            source,
            cible,
            motif: "Doublon",
            auteur: b.c.administrateur.uuid(),
        },
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
}

#[tokio::test]
async fn echeancier_d_un_tiers_pagine_resolu_et_calcule() {
    let b = banc().await;
    let t = b.f.tiers;
    let t2 = autre_tiers(&b).await;
    let f1 = facture(&b, t, "1000").await;
    let f2 = facture(&b, t2, "500").await;
    let r = reglement(&b, t, "400").await;
    lettrer(&b, &[(f1, 1), (r, 1)]).await;
    // Avant la fusion : chaque tiers a ses lignes.
    let avant = lire_ok(&b, &chemin_echeances_tiers(&b, t2, "")).await;
    assert_eq!(ecritures_de(&avant["lignes"]), [f2.to_string()]);
    fusionner(&b, t2, t).await;
    // La cible lit aussi les lignes de la source (tiers résolu, ADR 0031 point 6) ; la source
    // n'en a plus de propres.
    let v = lire_ok(&b, &chemin_echeances_tiers(&b, t, "")).await;
    assert_eq!(v["id"], t.to_string());
    assert_eq!(v["au"], aujourd());
    assert_eq!(v["suivant"], Value::Null);
    let lignes = v["lignes"].as_array().unwrap();
    assert_eq!(
        ecritures_de(&v["lignes"]),
        [f1.to_string(), f2.to_string(), r.to_string()]
    );
    let par_ecriture = |e: Uuid| {
        lignes
            .iter()
            .find(|l| l["ecriture"] == e.to_string())
            .unwrap()
            .clone()
    };
    let l1 = par_ecriture(f1);
    assert_eq!(l1["residuel"], "600");
    assert_eq!(l1["statut"], "partiellement_reglee");
    assert_eq!(l1["situation"], "a_echoir");
    assert_eq!(l1["echeance"], aujourd());
    assert_eq!(l1["libelle"], "Écriture de test");
    assert_eq!(l1["date_comptable"], aujourd());
    let numeros = lire_tiers(&b, t).await;
    let numero = numeros["comptes"][0]["lignes"][0]["numero"].clone();
    assert_eq!(l1["numero"], numero);
    let l2 = par_ecriture(f2);
    assert_eq!(l2["tiers"], t2.to_string());
    assert_eq!(l2["statut"], "ouverte");
    let lr = par_ecriture(r);
    assert_eq!(
        (lr["statut"].as_str(), lr["sens"].as_str()),
        (Some("soldee"), Some("credit"))
    );
    let source = lire_ok(&b, &chemin_echeances_tiers(&b, t2, "")).await;
    assert_eq!(source["lignes"], json!([]));
    // Mêmes lignes et mêmes valeurs que l'échéancier de chaque écriture.
    for e in [f1, f2, r] {
        let mut attendue = echeance_lue(&b, e).await;
        let mut lue = par_ecriture(e);
        for cle in ["ecriture", "numero", "date_comptable", "libelle"] {
            lue.as_object_mut().unwrap().remove(cle);
        }
        attendue.as_object_mut().unwrap().remove("revisions");
        lue.as_object_mut().unwrap().remove("revisions");
        assert_eq!(lue, attendue, "{e}");
    }
    // Lignes ouvertes seulement, et pagination stable par curseur (une ligne par page).
    let ouvertes = lire_ok(&b, &chemin_echeances_tiers(&b, t, "?ouvertes=true")).await;
    assert_eq!(
        ecritures_de(&ouvertes["lignes"]),
        [f1.to_string(), f2.to_string()]
    );
    let pages = toutes_les_pages(&b, &chemin_echeances_tiers(&b, t, ""), "", "lignes").await;
    assert_eq!(pages, *lignes);
    // À une date ultérieure : échue, avec son retard.
    let plus_tard = commun::brouillard::texte_date(
        commun::brouillard::aujourd_hui() + time::Duration::days(10),
    );
    let tard = lire_ok(
        &b,
        &chemin_echeances_tiers(&b, t, &format!("?au={plus_tard}")),
    )
    .await;
    assert_eq!(tard["lignes"][0]["retard_jours"], 10);
    // Paramètres invalides : 400.
    for invalide in [
        "?limite=0",
        "?limite=1001",
        "?apres=1",
        "?ouvertes=oui",
        "?au=x",
        "?q=1",
    ] {
        let r = lire(
            &b.routeur,
            &chemin_echeances_tiers(&b, t, invalide),
            Some(b.auditeur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{invalide}");
    }
}

#[tokio::test]
async fn echeancier_d_un_tiers_isole_par_la_requete_et_la_rls() {
    let b = banc().await;
    let t = b.f.tiers;
    facture(&b, t, "1000").await;
    let u = b.c.administrateur;
    // Dans le contexte de l'autre dossier du cabinet, avec le rôle applicatif : rien.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, u),
    )
    .await
    .unwrap();
    let lues = api::base::echeancier::lignes_de_tiers(&mut tx, &[t], (0, 0), 10, false)
        .await
        .unwrap();
    assert_eq!(lues.len(), 0);
    let lues = api::base::lettrage::lignes_des_tiers(&mut tx, &[t], (0, 0), 10, true)
        .await
        .unwrap();
    assert_eq!(lues.len(), 0);
    drop(tx);
    // Sans dossier dans le contexte : la requête refuse ; la RLS ne livre aucune ligne.
    let mut tx = ouvrir_transaction(&b.env.application, ContexteTenant::cabinet(b.c.cabinet, u))
        .await
        .unwrap();
    assert!(
        api::base::echeancier::lignes_de_tiers(&mut tx, &[t], (0, 0), 10, false)
            .await
            .is_err()
    );
    for table in [
        "ecriture_validee_ligne",
        "ecriture_validee",
        "echeance_ligne",
    ] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(tx.connexion())
                .await
                .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    drop(tx);
    // Dans le bon contexte : la ligne.
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, u),
    )
    .await
    .unwrap();
    let lues = api::base::echeancier::lignes_de_tiers(&mut tx, &[t], (0, 0), 10, true)
        .await
        .unwrap();
    assert_eq!(lues.len(), 1);
}
