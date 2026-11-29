//! Fusion de tiers par lien, rupture de fusion, anonymisation sous délai et tiers résolu, par
//! l'API (lot L3, PR 7b, L3-16 ; ADR 0031 points 6 et 7) : lignes jamais réécrites et chaîne
//! inchangée, profondeur 1, conditions de l'ADR, administrateur et session fraîche, audit sans
//! valeur personnelle, anonymisation qui ne laisse aucune valeur personnelle (toutes les colonnes
//! de toutes les tables qui citent le tiers) ; isolation au niveau de la requête (Cedar forcé) et
//! de la RLS (rôle applicatif, jamais un pool super-utilisateur).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use std::sync::Arc;

use api::base::{ContexteTenant, IdUtilisateur, ouvrir_transaction};
use api::serveur::{Application, Reglages, routeur};
use axum::Router;
use axum::http::StatusCode;
use commun::banc::{Banc, banc, banc_repris, code, contenu};
use commun::brouillard::{aujourd_hui, journal_de_saisie, ligne, texte_date};
use commun::referentiel::comptes;
use commun::serveur::{AuthentificationTest, ORIGINE, Reponse, ToujoursAutorise, envoyer, lire};
use commun::{code_sql, creer_cabinet, env};
use serde_json::Value;
use uuid::Uuid;

fn base_tiers(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/tiers",
        b.c.cabinet, b.c.dossier
    )
}

/// `POST …/tiers{suffixe}`, session fraîche, ou vérifiée il y a `anciennete` secondes.
async fn poster_a(
    b: &Banc,
    suffixe: &str,
    qui: IdUtilisateur,
    corps: &str,
    anciennete: Option<i64>,
) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}{suffixe}", base_tiers(b)),
        Some(qui),
        corps,
        anciennete,
    )
    .await
}

async fn poster(b: &Banc, suffixe: &str, qui: IdUtilisateur, corps: &str) -> Reponse {
    poster_a(b, suffixe, qui, corps, None).await
}

/// Crée un tiers (type et compte collectif donnés) ; rend son identifiant.
async fn creer(b: &Banc, nom: &str, genre: &str, compte: &str) -> String {
    let r = poster(
        b,
        "",
        b.c.administrateur,
        &format!(r#"{{"nom":"{nom}","type":"{genre}","compte_collectif":"{compte}"}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    r.json()["id"].as_str().unwrap().to_owned()
}

async fn creer_client(b: &Banc, nom: &str) -> String {
    creer(b, nom, "client", comptes().collectif.as_str()).await
}

async fn fusionner(b: &Banc, source: &str, cible: &str) -> Reponse {
    fusionner_motif(b, source, cible, "Doublon constaté").await
}

async fn fusionner_motif(b: &Banc, source: &str, cible: &str, motif: &str) -> Reponse {
    poster(
        b,
        &format!("/{source}/fusion"),
        b.c.administrateur,
        &format!(r#"{{"cible":"{cible}","motif":"{motif}"}}"#),
    )
    .await
}

async fn rompre(b: &Banc, source: &str, motif: &str) -> Reponse {
    poster(
        b,
        &format!("/{source}/fusion/rupture"),
        b.c.administrateur,
        &format!(r#"{{"motif":"{motif}"}}"#),
    )
    .await
}

/// Fusion d'un fournisseur dans un client (types et comptes collectifs différents) : **admise**,
/// avec les seuls avertissements de Tryton (ADR 0031 point 6, amendement du 2026-11-28 : Tryton
/// `party/party.py:1191-1274` ne pose aucune condition de compte ni de type ; Dolibarr réunit les
/// drapeaux client et fournisseur). Chaque ligne garde son compte ; le tiers résolu est la cible.
#[tokio::test]
async fn fusion_sans_condition_de_type_ni_de_compte_collectif() {
    let b = banc().await;
    let client = creer_client(&b, "Diallo et fils").await;
    let fournisseur = creer(
        &b,
        "Diallo & fils",
        "fournisseur",
        comptes().fournisseur.as_str(),
    )
    .await;
    let r = fusionner(&b, &fournisseur, &client).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["source_archivee"], true);
    let vue = r.json();
    let codes: Vec<&str> = vue["avertissements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["noms_differents"]);
    assert_eq!(
        resolu(&b, &fournisseur).await,
        Some(client.parse().unwrap())
    );
    // Le type et le compte collectif de chacun restent les siens (aucune réécriture).
    let f = fiche(&b, &fournisseur).await;
    assert_eq!(f["type"], "fournisseur");
    assert_eq!(f["compte_collectif"], comptes().fournisseur.as_str());
}

/// Motifs non effacés des fusions (et de leurs ruptures) qui citent `id`.
async fn motifs_restants(b: &Banc, id: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM tiers_fusion f \
                  WHERE (f.source_id = $1::uuid OR f.cible_id = $1::uuid) \
                    AND f.motif IS NOT NULL) \
              + (SELECT count(*) FROM tiers_fusion_rupture r JOIN tiers_fusion f \
                     ON f.dossier_id = r.dossier_id AND f.id = r.fusion_id \
                  WHERE (f.source_id = $1::uuid OR f.cible_id = $1::uuid) \
                    AND r.motif IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

async fn archiver(b: &Banc, id: &str, motif: &str) {
    let r = poster(
        b,
        &format!("/{id}/archivage"),
        b.c.collaborateur,
        &format!(r#"{{"motif":"{motif}"}}"#),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

/// Valide une écriture datée `date` : `montant` au `sens` donné sur le compte collectif du tiers
/// (position 1), contrepartie en caisse ; rend l'écriture validée.
async fn ecriture_du_tiers(b: &Banc, date: &str, tiers: &str, sens: &str, montant: &str) -> Uuid {
    ecriture_echeance(b, date, tiers, sens, montant, None).await
}

/// Comme [`ecriture_du_tiers`], avec une échéance saisie sur la ligne du tiers.
async fn ecriture_echeance(
    b: &Banc,
    date: &str,
    tiers: &str,
    sens: &str,
    montant: &str,
    echeance: Option<&str>,
) -> Uuid {
    let contre = if sens == "debit" { "credit" } else { "debit" };
    let echeance = echeance.map_or(String::new(), |e| format!(r#","date_echeance":"{e}""#));
    let corps = contenu(
        &journal_de_saisie(),
        date,
        &[
            format!(
                r#"{{"compte":"{}","sens":"{sens}","montant":"{montant}","tiers":"{tiers}"{echeance}}}"#,
                comptes().collectif
            ),
            ligne(commun::banc::caisse(), contre, montant),
        ],
        "",
    );
    let (id, version) = b.pret_avec(&corps).await;
    let r = b.valider(id, version).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()["id"].as_str().unwrap().parse().unwrap()
}

/// Lettre ensemble les lignes de tiers (position 1) des écritures `ecritures`.
async fn lettrer(b: &Banc, ecritures: &[Uuid]) -> Reponse {
    let lignes: Vec<String> = ecritures
        .iter()
        .map(|e| format!(r#"{{"ecriture":"{e}","position":1}}"#))
        .collect();
    envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/lettrage/lettrages",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.collaborateur),
        &format!(r#"{{"lignes":[{}]}}"#, lignes.join(",")),
        None,
    )
    .await
}

/// Tiers résolu, lu par la fonction unique de `base` sous le rôle applicatif et la RLS.
async fn resolu(b: &Banc, id: &str) -> Option<Uuid> {
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    api::base::tiers::resoudre(&mut tx, id.parse().unwrap())
        .await
        .unwrap()
}

async fn audit_depuis(b: &Banc, depuis: i64) -> String {
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 AND rang > $2 ORDER BY rang",
    )
    .bind(b.c.dossier.uuid())
    .bind(depuis)
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    entrees.join("\n")
}

async fn rang_audit(b: &Banc) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(max(rang), 0)::bigint FROM audit_dossier WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

async fn audit_integre(b: &Banc) -> bool {
    let r = lire(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/audit/verification",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.administrateur),
    )
    .await;
    r.json()["integre"] == true
}

async fn fiche(b: &Banc, id: &str) -> Value {
    let r = lire(
        &b.routeur,
        &format!("{}/{id}", base_tiers(b)),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    r.json()
}

/// Fusion par lien (ADR 0031 point 6) : la source est archivée, ses lignes validées ne sont pas
/// réécrites (chaîne inchangée), le tiers résolu est la cible ; avertissements comme Tryton ;
/// profondeur 1 ; rupture en ajout seul, puis nouvelle fusion.
#[tokio::test]
async fn fusion_par_lien_sans_reecriture_profondeur_un_et_rupture() {
    let b = banc().await;
    let cible = b.f.tiers.to_string();
    let source = creer_client(&b, "Tiers fixe bis").await;
    let r = poster(
        &b,
        &format!("/{source}/modification"),
        b.c.collaborateur,
        r#"{"identifiants":[{"type":"NINEA","valeur":"0012345 2G3"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Une écriture validée cite la source.
    let ecriture_source =
        ecriture_du_tiers(&b, &texte_date(aujourd_hui()), &source, "debit", "1000").await;
    let chaine_avant = b.chaine().await;
    assert_eq!(resolu(&b, &source).await, Some(source.parse().unwrap()));
    let rang = rang_audit(&b).await;

    // Refus avant toute fusion : même tiers (400), cible inconnue ou d'un autre dossier (404).
    let r = fusionner(&b, &source, &source).await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    let r = fusionner(&b, &source, &Uuid::new_v4().to_string()).await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // Motif exigé, sans caractère de format (F11.8) ; aucun champ de plus.
    for corps in [
        format!(r#"{{"cible":"{cible}"}}"#),
        format!(r#"{{"cible":"{cible}","motif":"x","force":true}}"#),
    ] {
        let r = poster(&b, &format!("/{source}/fusion"), b.c.administrateur, &corps).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps}");
    }
    let r = poster(
        &b,
        &format!("/{source}/fusion"),
        b.c.administrateur,
        &format!("{{\"cible\":\"{cible}\",\"motif\":\"a\\u202Eb\"}}"),
    )
    .await;
    assert_eq!(code(&r), "tiers_caractere_invalide");

    // Rôles : administrateur seul ; session non fraîche refusée (ré-authentification).
    for qui in [b.valideur, b.c.collaborateur, b.auditeur] {
        let r = poster(
            &b,
            &format!("/{source}/fusion"),
            qui,
            &format!(r#"{{"cible":"{cible}","motif":"Doublon"}}"#),
        )
        .await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    }
    let r = poster_a(
        &b,
        &format!("/{source}/fusion"),
        b.c.administrateur,
        &format!(r#"{{"cible":"{cible}","motif":"Doublon"}}"#),
        Some(3600),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    assert_eq!(b.compter("tiers_fusion").await, 0);

    // Fusion : la source est archivée, avertissements (noms et NINEA différents) non bloquants.
    let r = fusionner(&b, &source, &cible).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["id"], source.as_str());
    assert_eq!(v["cible"], cible.as_str());
    assert_eq!(v["source_archivee"], true);
    let codes: Vec<(&str, Option<&str>)> = v["avertissements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["code"].as_str().unwrap(), a["type"].as_str()))
        .collect();
    assert_eq!(
        codes,
        [
            ("noms_differents", None),
            ("identifiants_differents", Some("NINEA"))
        ]
    );
    assert_eq!(fiche(&b, &source).await["actif"], false);
    // Lignes jamais réécrites, chaîne inchangée ; le tiers résolu de la source est la cible.
    assert_eq!(b.chaine().await, chaine_avant);
    assert!(b.chaine_valide().await);
    let tiers_des_lignes: Vec<Uuid> = sqlx::query_scalar(
        "SELECT tiers_id FROM ecriture_validee_ligne \
         WHERE dossier_id = $1 AND tiers_id IS NOT NULL",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(tiers_des_lignes, [source.parse::<Uuid>().unwrap()]);
    assert_eq!(resolu(&b, &source).await, Some(cible.parse().unwrap()));
    assert_eq!(resolu(&b, &cible).await, Some(cible.parse().unwrap()));
    assert_eq!(resolu(&b, &Uuid::new_v4().to_string()).await, None);

    // Profondeur 1 : la source ne refusionne pas, la cible n'est pas source, une source n'est
    // pas cible. Une autre source vers la même cible reste admise.
    let troisieme = creer_client(&b, "Troisième").await;
    for (s, c) in [
        (source.as_str(), troisieme.as_str()),
        (cible.as_str(), troisieme.as_str()),
        (troisieme.as_str(), source.as_str()),
    ] {
        let r = fusionner(&b, s, c).await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{s} -> {c}");
        assert_eq!(code(&r), "fusion_chainee");
    }
    let r = fusionner(&b, &troisieme, &cible).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(resolu(&b, &troisieme).await, Some(cible.parse().unwrap()));

    // Lettrage d'une ligne de la source avec une ligne de la cible : admis par la fusion (même
    // tiers résolu : `base::lettrage::tiers_resolus` et déclencheur `lettrage_lien_controle`,
    // migration 0595) ; il rend la fusion non rompable tant qu'il n'est pas rompu.
    let ecriture_cible =
        ecriture_du_tiers(&b, &texte_date(aujourd_hui()), &cible, "credit", "1000").await;
    let r = lettrer(&b, &[ecriture_source, ecriture_cible]).await;
    assert!(r.statut.is_success(), "{}", r.texte());
    let lettrage = r.json()["id"].as_str().unwrap().to_owned();
    let r = poster(
        &b,
        &format!("/{source}/fusion/rupture"),
        b.c.administrateur,
        r#"{"motif":"Fusion faite par erreur"}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "fusion_non_rompable");
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/lettrage/lettrages/{lettrage}/rupture",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.collaborateur),
        r#"{"motif":"Lettrage à refaire"}"#,
        None,
    )
    .await;
    assert!(r.statut.is_success(), "{}", r.texte());

    // Rupture : administrateur et session fraîche ; une ligne en ajout seul ; la source redevient
    // son propre tiers résolu et reste archivée ; une seconde rupture ne change rien.
    let rupture = |qui, anciennete| {
        let (b, source) = (&b, &source);
        async move {
            poster_a(
                b,
                &format!("/{source}/fusion/rupture"),
                qui,
                r#"{"motif":"Fusion faite par erreur"}"#,
                anciennete,
            )
            .await
        }
    };
    assert_eq!(
        rupture(b.valideur, None).await.statut,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        rupture(b.c.administrateur, Some(3600)).await.statut,
        StatusCode::FORBIDDEN
    );
    let r = rupture(b.c.administrateur, None).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["rompue"], true);
    assert_eq!(resolu(&b, &source).await, Some(source.parse().unwrap()));
    assert_eq!(fiche(&b, &source).await["actif"], false);
    let r = rupture(b.c.administrateur, None).await;
    assert_eq!(code(&r), "aucun_changement");
    assert_eq!(b.compter("tiers_fusion").await, 2);
    assert_eq!(b.compter("tiers_fusion_rupture").await, 1);
    // Rompue, la fusion peut être refaite (nouvelle ligne).
    let r = fusionner(&b, &source, &cible).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["source_archivee"], false);
    assert_eq!(b.compter("tiers_fusion").await, 3);

    // Chaîne d'écritures : les écritures d'avant la fusion sont inchangées (une seule s'est
    // ajoutée, celle de la cible) et la chaîne se vérifie ; audit : identifiants, jamais le
    // motif ni un nom.
    let chaine = b.chaine().await;
    assert_eq!(chaine[..chaine_avant.len()], chaine_avant[..]);
    assert_eq!(chaine.len(), chaine_avant.len() + 1);
    assert!(b.chaine_valide().await);
    let tout = audit_depuis(&b, rang).await;
    for (rang_saisie, saisie) in ["Doublon", "par erreur", "fixe bis", "0012345"]
        .iter()
        .enumerate()
    {
        assert!(
            !tout.contains(saisie),
            "valeur n° {rang_saisie} dans l'audit"
        );
    }
    assert!(tout.contains("donnee=operation\nvaleur=fusion\n"), "{tout}");
    assert!(
        tout.contains("donnee=operation\nvaleur=rupture\n"),
        "{tout}"
    );
    assert!(
        tout.contains(&format!("donnee=source\nvaleur={source}\n")),
        "{tout}"
    );
    assert!(audit_integre(&b).await);
}

/// Données de contact saisies par [`remplir_fiche`] (et motif d'archivage personnel) : effacées
/// dès l'étape `contact`.
const CONTACT: [&str; 8] = [
    "rue Secrète",
    "Ziguinchor",
    "awa.perso@",
    "77 123 45",
    "Moussa Contact",
    "SN099 99999",
    "Banque Personnelle",
    "Départ de Awa",
];
/// Identité (nom, identifiants légaux) : conservée à l'étape `contact` (pièces justificatives),
/// effacée à l'étape `complete`.
const IDENTITE: [&str; 3] = ["Awa Ndiaye", "0099887", "SN-ZIG-2001"];

async fn remplir_fiche(b: &Banc, id: &str) {
    let r = poster(
        b,
        &format!("/{id}/modification"),
        b.c.collaborateur,
        r#"{"nom":"Awa Ndiaye",
            "identifiants":[{"type":"NINEA","valeur":"0099887 7Z1"},{"type":"RCCM","valeur":"SN-ZIG-2001-A-9"}],
            "adresses":[{"libelle":"Domicile","rue":"12 rue Secrète","code_postal":"27000","ville":"Ziguinchor","region":"Casamance","pays":"SN"}],
            "contacts":[{"type":"courriel","valeur":"awa.perso@exemple.sn","nom":"Moussa Contact"},
                        {"type":"mobile","valeur":"+221 77 123 45 67"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = poster(
        b,
        &format!("/{id}/comptes-bancaires"),
        b.c.collaborateur,
        r#"{"comptes":[{"type":"RIB","numero":"SN099 99999 999999999999 99","etablissement":"Banque Personnelle","devise":"XOF"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

/// Tout le texte des lignes qui citent le tiers `id`, dans **toutes** les tables (et vues) qui ont
/// une colonne `tiers_id`, plus sa ligne de `tiers` : chaque colonne, sérialisée.
async fn tout_ce_qui_cite(b: &Banc, id: &str) -> String {
    let tables: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns \
         WHERE table_schema = 'public' AND column_name IN ('tiers_id', 'source_id', 'cible_id') \
         ORDER BY 1, 2",
    )
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert!(tables.len() >= 8, "{tables:?}");
    let mut tout: String =
        sqlx::query_scalar("SELECT row_to_json(t)::text FROM tiers t WHERE id = $1::uuid")
            .bind(id)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    for (table, colonne) in tables {
        let texte: String = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT coalesce(string_agg(row_to_json(x)::text, ' '), '') FROM {table} x \
             WHERE {colonne} = $1::uuid"
        )))
        .bind(id)
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        tout.push_str(&texte);
    }
    // Ruptures des fusions qui citent le tiers (elles le citent par leur fusion).
    let texte: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(row_to_json(r)::text, ' '), '') FROM tiers_fusion_rupture r \
         JOIN tiers_fusion f ON f.dossier_id = r.dossier_id AND f.id = r.fusion_id \
         WHERE f.source_id = $1::uuid OR f.cible_id = $1::uuid",
    )
    .bind(id)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    tout.push_str(&texte);
    tout
}

/// Étapes inscrites pour le tiers `id`, par nom.
async fn etapes(b: &Banc, id: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT etape FROM tiers_anonymisation WHERE tiers_id = $1::uuid ORDER BY etape",
    )
    .bind(id)
    .fetch_all(&b.env.admin)
    .await
    .unwrap()
}

async fn anonymiser_par(
    b: &Banc,
    id: &str,
    etape: &str,
    qui: IdUtilisateur,
    anciennete: Option<i64>,
) -> Reponse {
    poster_a(
        b,
        &format!("/{id}/anonymisation"),
        qui,
        &format!(r#"{{"etape":"{etape}"}}"#),
        anciennete,
    )
    .await
}

async fn anonymiser(b: &Banc, id: &str, etape: &str) -> Reponse {
    anonymiser_par(b, id, etape, b.c.administrateur, None).await
}

/// Après l'étape `contact` seule : plus aucune donnée de contact, dans aucune colonne d'aucune
/// table qui cite le tiers ; le nom et les identifiants légaux sont intacts.
async fn verifier_contacts_effaces(b: &Banc, id: &str) {
    let apres = tout_ce_qui_cite(b, id).await;
    for (rang, valeur) in CONTACT.iter().enumerate() {
        assert!(
            !apres.contains(valeur),
            "donnée de contact n° {rang} restée"
        );
    }
    for (rang, valeur) in IDENTITE.iter().enumerate() {
        assert!(
            apres.contains(valeur),
            "identité n° {rang} effacée trop tôt"
        );
    }
    let f = fiche(b, id).await;
    assert_eq!(f["nom"], "Awa Ndiaye");
    assert_eq!(f["identifiants"].as_array().map(Vec::len), Some(2));
    assert_eq!(f["motif_archivage"], "Anonymisé");
    for liste in ["adresses", "contacts"] {
        assert_eq!(f[liste], serde_json::json!([]), "{liste}");
    }
    let r = lire(
        &b.routeur,
        &format!("{}/{id}/comptes-bancaires", base_tiers(b)),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(r.json()["comptes"], serde_json::json!([]));
    assert_eq!(etapes(b, id).await, ["contact"]);
}

/// Après l'étape `complete` : aucune valeur personnelle ne reste, dans aucune colonne ; la ligne
/// du tiers, son code, son type et son compte collectif restent ; les deux étapes sont inscrites.
async fn verifier_anonymise(b: &Banc, id: &str) {
    let apres = tout_ce_qui_cite(b, id).await;
    for (rang, valeur) in CONTACT.iter().chain(&IDENTITE).enumerate() {
        assert!(!apres.contains(valeur), "valeur n° {rang} restée");
    }
    let f = fiche(b, id).await;
    assert_eq!(f["nom"], "Tiers anonymisé");
    assert_eq!(f["motif_archivage"], "Anonymisé");
    assert_eq!(f["actif"], false);
    assert_eq!(f["type"], "client");
    assert_eq!(f["compte_collectif"], comptes().collectif.as_str());
    assert!(f["code"].as_str().is_some_and(|c| c.starts_with('T')));
    for liste in ["identifiants", "adresses", "contacts"] {
        assert_eq!(f[liste], serde_json::json!([]), "{liste}");
    }
    assert_eq!(etapes(b, id).await, ["complete", "contact"]);
}

/// Anonymisation en deux étapes (ADR 0031 point 7, amendement du 2026-11-28) : conditions
/// communes (archivé, solde nul, aucune échéance saisie ouverte), étape `contact` tout de suite,
/// étape `complete` refusée avant la rétention ; chaque colonne personnelle vidée à l'étape voulue
/// et seulement à celle-là ; idempotence ; administrateur et session fraîche ; audit sans valeur.
#[tokio::test]
async fn anonymisation_en_deux_etapes_sous_conditions() {
    let b = banc().await;
    let id = creer_client(&b, "Provisoire").await;
    remplir_fiche(&b, &id).await;
    let jour = texte_date(aujourd_hui());
    ecriture_du_tiers(&b, &jour, &id, "debit", "1000").await;
    // Actif : refusé, pour les deux étapes.
    for etape in ["contact", "complete"] {
        let r = anonymiser(&b, &id, etape).await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
        assert_eq!(code(&r), "tiers_non_archive");
    }
    // Archivé, solde de 1 000 : refusé.
    archiver(&b, &id, "Départ de Awa").await;
    for etape in ["contact", "complete"] {
        assert_eq!(
            code(&anonymiser(&b, &id, etape).await),
            "tiers_solde_non_nul"
        );
    }
    // Soldé.
    let r = poster(&b, &format!("/{id}/desarchivage"), b.c.collaborateur, "{}").await;
    assert_eq!(r.statut, StatusCode::OK);
    ecriture_du_tiers(&b, &jour, &id, "credit", "1000").await;
    archiver(&b, &id, "Départ de Awa").await;
    // Étape inconnue, absente, passage en force : 400 ; rôles et fraîcheur : 403.
    for corps in [
        r#"{"etape":"tout"}"#,
        "{}",
        r#"{"etape":"complete","force":true}"#,
    ] {
        let r = poster(
            &b,
            &format!("/{id}/anonymisation"),
            b.c.administrateur,
            corps,
        )
        .await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps}");
    }
    for qui in [b.valideur, b.c.collaborateur, b.auditeur] {
        let r = anonymiser_par(&b, &id, "contact", qui, None).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN);
    }
    let r = anonymiser_par(&b, &id, "contact", b.c.administrateur, Some(3600)).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    // Dernière écriture du jour : l'anonymisation complète attend la rétention (10 ans).
    let r = anonymiser(&b, &id, "complete").await;
    assert_eq!(code(&r), "anonymisation_delai_non_ecoule");
    assert_eq!(fiche(&b, &id).await["nom"], "Awa Ndiaye");
    assert_eq!(etapes(&b, &id).await, Vec::<String>::new());

    // Étape `contact` tout de suite : contacts effacés, identité conservée.
    let rang = rang_audit(&b).await;
    let r = anonymiser(&b, &id, "contact").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["etape"], "contact");
    assert_eq!(r.json()["anonymises"], serde_json::json!([id.clone()]));
    verifier_contacts_effaces(&b, &id).await;
    // Idempotence : refaite, aucun changement ; l'étape complète attend toujours.
    assert_eq!(
        code(&anonymiser(&b, &id, "contact").await),
        "aucun_changement"
    );
    assert_eq!(
        code(&anonymiser(&b, &id, "complete").await),
        "anonymisation_delai_non_ecoule"
    );
    let tout = audit_depuis(&b, rang).await;
    assert!(
        tout.contains("donnee=etape\nvaleur=contact\n")
            && tout.contains(
                "donnee=tables\nvaleur=tiers,tiers_adresse,tiers_contact,tiers_compte_bancaire\n"
            ),
        "{tout}"
    );
    for (rang_valeur, valeur) in CONTACT.iter().chain(&IDENTITE).enumerate() {
        assert!(
            !tout.contains(valeur),
            "valeur n° {rang_valeur} dans l'audit"
        );
    }

    // Échéance saisie encore ouverte (non lettrée) : refusée même à solde nul.
    let du = creer_client(&b, "Débiteur").await;
    ecriture_echeance(&b, &jour, &du, "debit", "500", Some(&jour)).await;
    ecriture_du_tiers(&b, &jour, &du, "credit", "500").await;
    archiver(&b, &du, "Départ").await;
    assert_eq!(
        code(&anonymiser(&b, &du, "contact").await),
        "tiers_echeance_ouverte"
    );

    // Un brouillon qui cite le tiers : mouvement en cours, aucune étape (Tryton, Odoo).
    let brouille = creer_client(&b, "Brouillé").await;
    b.creer(&contenu(
        &journal_de_saisie(),
        &jour,
        &[
            format!(
                r#"{{"compte":"{}","sens":"debit","montant":"300","tiers":"{brouille}"}}"#,
                comptes().collectif
            ),
            ligne(commun::banc::caisse(), "credit", "300"),
        ],
        "",
    ))
    .await;
    archiver(&b, &brouille, "Départ").await;
    for etape in ["contact", "complete"] {
        assert_eq!(
            code(&anonymiser(&b, &brouille, etape).await),
            "tiers_brouillon_en_cours"
        );
    }

    // Un tiers sans aucune écriture (créé par erreur) : rien à conserver, l'anonymisation
    // complète est admise d'emblée et inscrit aussi l'étape `contact`.
    let sans = creer_client(&b, "Sans écriture").await;
    remplir_fiche(&b, &sans).await;
    archiver(&b, &sans, "Départ de Awa").await;
    let avant = tout_ce_qui_cite(&b, &sans).await;
    for valeur in CONTACT.iter().chain(&IDENTITE) {
        assert!(avant.contains(valeur), "{valeur} absente avant");
    }
    let r = anonymiser(&b, &sans, "complete").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    verifier_anonymise(&b, &sans).await;
    for etape in ["contact", "complete"] {
        assert_eq!(
            code(&anonymiser(&b, &sans, etape).await),
            "aucun_changement"
        );
    }
    // Une ligne saisie ensuite sur le tiers anonymisé reste admise, avec l'avertissement distinct
    // `tiers_anonymise` (il remplace `tiers_archive` sur sa ligne) ; un tiers seulement archivé
    // garde `tiers_archive` (ADR 0031 point 5, amendement du 2026-11-28).
    let r = envoyer(
        &b.routeur,
        &b.base(),
        Some(b.c.collaborateur),
        &contenu(
            &journal_de_saisie(),
            &jour,
            &[
                format!(
                    r#"{{"compte":"{}","sens":"debit","montant":"10","tiers":"{sans}"}}"#,
                    comptes().collectif
                ),
                format!(
                    r#"{{"compte":"{}","sens":"credit","montant":"10","tiers":"{brouille}"}}"#,
                    comptes().collectif
                ),
            ],
            "",
        ),
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(
        r.json()["avertissements"],
        serde_json::json!([
            {"code": "tiers_anonymise", "ligne": 1},
            {"code": "tiers_archive", "ligne": 2}
        ])
    );
    // La ligne du tiers n'est jamais supprimée.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tiers WHERE id = ANY($1::uuid[])")
        .bind(vec![id.parse::<Uuid>().unwrap(), sans.parse().unwrap()])
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
    assert_eq!(n, 2);
    assert!(audit_integre(&b).await);
}

/// Après la rétention : un dossier repris sur 2014, des écritures de 2014 ; la cible et la source
/// de sa fusion sont traitées ensemble (Tryton `party/party.py:1326-1334`), le solde étant
/// apprécié sur l'ensemble (débit chez la source, crédit chez la cible) ; étape `contact` puis
/// `complete` ; la chaîne des écritures est inchangée et vérifiable.
#[tokio::test]
async fn anonymisation_complete_apres_la_retention_avec_les_sources_de_fusion() {
    let b = banc_repris(time::macros::date!(2014 - 06 - 15)).await;
    let cible = creer_client(&b, "Cible").await;
    let source = creer_client(&b, "Source").await;
    remplir_fiche(&b, &cible).await;
    remplir_fiche(&b, &source).await;
    ecriture_du_tiers(&b, "2014-06-10", &source, "debit", "2500").await;
    ecriture_du_tiers(&b, "2014-06-12", &cible, "credit", "2500").await;
    let chaine_avant = b.chaine().await;
    // Seul, chacun a un solde non nul ; fusionnés, l'ensemble est soldé.
    archiver(&b, &cible, "Départ de Awa").await;
    assert_eq!(
        code(&anonymiser(&b, &cible, "contact").await),
        "tiers_solde_non_nul"
    );
    // Les motifs de fusion et de rupture, textes libres, nomment la personne.
    let r = fusionner_motif(&b, &source, &cible, "Doublon de Awa Ndiaye").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = rompre(&b, &source, "Awa Ndiaye fusionnée trop tôt").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let r = fusionner_motif(&b, &source, &cible, "Doublon de Awa Ndiaye").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Une source désarchivée bloque l'anonymisation de sa cible (chacun soumis aux conditions).
    let r = poster(
        &b,
        &format!("/{source}/desarchivage"),
        b.c.collaborateur,
        "{}",
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        code(&anonymiser(&b, &cible, "contact").await),
        "tiers_non_archive"
    );
    archiver(&b, &source, "Départ de Awa").await;
    let mut attendus = [cible.clone(), source.clone()];
    attendus.sort();
    // Étape `contact`, puis `complete` (rétention écoulée depuis 2014).
    let r = anonymiser(&b, &cible, "contact").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["anonymises"], serde_json::json!(attendus));
    verifier_contacts_effaces(&b, &cible).await;
    verifier_contacts_effaces(&b, &source).await;
    // Les motifs (identité) restent jusqu'à l'anonymisation complète, ni avant ni plus.
    assert_eq!(motifs_restants(&b, &cible).await, 3);
    // Session périmée : l'étape complète exige la ré-authentification.
    let r = anonymiser_par(&b, &cible, "complete", b.c.administrateur, Some(3600)).await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let rang = rang_audit(&b).await;
    let r = anonymiser(&b, &cible, "complete").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["anonymises"], serde_json::json!(attendus));
    verifier_anonymise(&b, &cible).await;
    verifier_anonymise(&b, &source).await;
    assert_eq!(motifs_restants(&b, &cible).await, 0);
    // Audit : noms des tables touchées, dont les motifs de fusion ; aucune valeur.
    let tout = audit_depuis(&b, rang).await;
    assert!(
        tout.contains("tiers_fusion,tiers_fusion_rupture\n")
            && tout.contains("donnee=etape\nvaleur=complete\n"),
        "{tout}"
    );
    for (rang_valeur, valeur) in CONTACT.iter().chain(&IDENTITE).enumerate() {
        assert!(
            !tout.contains(valeur),
            "valeur n° {rang_valeur} dans l'audit"
        );
    }
    // Aucune écriture validée touchée.
    assert_eq!(b.chaine().await, chaine_avant);
    assert!(b.chaine_valide().await);
    assert!(audit_integre(&b).await);
}

/// Cedar forcé à « autorisé » : le rôle relu en base refuse la fusion, la rupture et
/// l'anonymisation à tout autre rôle qu'administrateur ; un tiers d'un autre cabinet reste absent.
#[tokio::test]
async fn la_requete_tient_quand_cedar_se_trompe() {
    let b = banc().await;
    let routeur: Router = routeur(&Application::new(
        b.env.application.clone(),
        b.env.lecture_audit.clone(),
        Arc::new(ToujoursAutorise),
        Arc::new(AuthentificationTest::default()),
        Reglages::new(ORIGINE.to_owned()),
    ));
    let base = base_tiers(&b);
    let id = b.f.tiers;
    let autre = creer_client(&b, "Autre").await;
    for qui in [b.valideur, b.c.collaborateur, b.auditeur] {
        for (suffixe, corps) in [
            (
                "fusion",
                format!(r#"{{"cible":"{autre}","motif":"Pirate"}}"#),
            ),
            ("fusion/rupture", r#"{"motif":"Pirate"}"#.to_owned()),
            ("anonymisation", r#"{"etape":"contact"}"#.to_owned()),
        ] {
            let r = envoyer(
                &routeur,
                &format!("{base}/{id}/{suffixe}"),
                Some(qui),
                &corps,
                None,
            )
            .await;
            assert_eq!(r.statut, StatusCode::FORBIDDEN, "{suffixe}");
        }
    }
    // Tiers d'un autre cabinet comme source ou comme cible : absent, rien n'est écrit.
    let ailleurs = creer_cabinet(&b.env.admin, "Ailleurs").await;
    let f = commun::referentiel::doter(
        &b.env.application,
        ailleurs.cabinet,
        ailleurs.dossier,
        ailleurs.administrateur,
    )
    .await;
    for (source, cible) in [
        (f.tiers.to_string(), autre.clone()),
        (autre.clone(), f.tiers.to_string()),
    ] {
        let r = envoyer(
            &routeur,
            &format!("{base}/{source}/fusion"),
            Some(b.c.administrateur),
            &format!(r#"{{"cible":"{cible}","motif":"Pirate"}}"#),
            None,
        )
        .await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    }
    let r = envoyer(
        &routeur,
        &format!("{base}/{}/anonymisation", f.tiers),
        Some(b.c.administrateur),
        r#"{"etape":"contact"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    assert_eq!(b.compter("tiers_fusion").await, 0);
    assert_eq!(b.compter("tiers_anonymisation").await, 0);
}

/// RLS forcée et ajout seul des tables de fusion et d'anonymisation, sous le **rôle applicatif** :
/// rien d'un autre dossier n'est visible (tables et vues `security_invoker`), une insertion pour
/// un autre dossier est refusée (`WITH CHECK`), une clé composite ne cite pas le tiers d'un autre
/// dossier, ni `UPDATE` ni `DELETE` ; le déclencheur refuse une profondeur 2.
#[tokio::test]
async fn rls_ajout_seul_et_profondeur_en_base() {
    let env = env().await;
    let a = creer_cabinet(&env.admin, "A").await;
    let b = creer_cabinet(&env.admin, "B").await;
    let fa =
        commun::referentiel::doter(&env.application, a.cabinet, a.dossier, a.administrateur).await;
    let fb =
        commun::referentiel::doter(&env.application, b.cabinet, b.dossier, b.administrateur).await;
    let contexte =
        |c: &commun::CabinetTest| ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur);
    // Deux tiers de plus dans chaque dossier, par le rôle applicatif.
    let mut ids = Vec::new();
    for (c, fixe) in [(&a, fa.tiers), (&b, fb.tiers)] {
        let mut tx = ouvrir_transaction(&env.application, contexte(c))
            .await
            .unwrap();
        let mut du_dossier = vec![fixe];
        for nom in ["Deux", "Trois"] {
            let id = Uuid::new_v4();
            api::base::tiers::creer(
                &mut tx,
                &api::base::tiers::NouveauTiers {
                    id,
                    code: None,
                    nom: compta_core::TexteCourt::parse(nom).unwrap(),
                    genre: api::base::referentiel::TypeTiers::Client,
                    compte_collectif: comptes().collectif.clone(),
                    devise: None,
                    assujetti_tva: false,
                    soumis_retenue: false,
                },
            )
            .await
            .unwrap();
            du_dossier.push(id);
        }
        tx.confirmer().await.unwrap();
        ids.push(du_dossier);
    }
    let (ta, tb) = (&ids[0], &ids[1]);
    // Dans B : une fusion, sa rupture, une anonymisation (rôle applicatif, contexte de B).
    let mut tx = ouvrir_transaction(&env.application, contexte(&b))
        .await
        .unwrap();
    let fusion_b = Uuid::new_v4();
    api::base::tiers::fusionner(
        &mut tx,
        &api::base::tiers::NouvelleFusion {
            id: fusion_b,
            source: tb[1],
            cible: tb[0],
            motif: "Doublon B",
            auteur: b.administrateur.uuid(),
        },
    )
    .await
    .unwrap();
    api::base::tiers::rompre(
        &mut tx,
        Uuid::new_v4(),
        fusion_b,
        "Erreur B",
        b.administrateur.uuid(),
    )
    .await
    .unwrap();
    api::base::tiers::effacer_contacts(&mut tx, tb[2])
        .await
        .unwrap();
    api::base::tiers::inscrire_etape(
        &mut tx,
        tb[2],
        api::base::tiers::EtapeAnonymisation::Contact,
        b.administrateur.uuid(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();

    // Depuis A : rien de B, ni dans les tables ni dans les vues.
    let mut tx = ouvrir_transaction(&env.application, contexte(&a))
        .await
        .unwrap();
    for requete in [
        "SELECT count(*) FROM tiers_fusion",
        "SELECT count(*) FROM tiers_fusion_rupture",
        "SELECT count(*) FROM tiers_anonymisation",
        "SELECT count(*) FROM tiers_fusion_active",
    ] {
        let n: i64 = sqlx::query_scalar(requete)
            .fetch_one(tx.connexion())
            .await
            .unwrap();
        assert_eq!(n, 0, "{requete}");
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tiers_resolu WHERE tiers_id = ANY($1)")
        .bind(tb.clone())
        .fetch_one(tx.connexion())
        .await
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(
        api::base::tiers::resoudre(&mut tx, tb[1]).await.unwrap(),
        None
    );
    // Ajout seul, même sur ses propres lignes : aucun DELETE, aucun UPDATE hors du motif des
    // fusions et ruptures (droits : 42501) ; le motif ne peut qu'être mis à NULL (déclencheur
    // `tiers_fusion_motif_efface` : 23514).
    for (requete, attendu) in [
        ("UPDATE tiers_fusion SET source_id = cible_id", "42501"),
        ("UPDATE tiers_fusion SET fusionne_le = now()", "42501"),
        ("DELETE FROM tiers_fusion", "42501"),
        ("UPDATE tiers_fusion SET motif = 'x'", "23514"),
        ("UPDATE tiers_fusion_rupture SET rompu_le = now()", "42501"),
        ("DELETE FROM tiers_fusion_rupture", "42501"),
        ("UPDATE tiers_fusion_rupture SET motif = 'x'", "23514"),
        (
            "UPDATE tiers_anonymisation SET anonymise_le = now()",
            "42501",
        ),
        ("DELETE FROM tiers_anonymisation", "42501"),
    ] {
        let mut tx = ouvrir_transaction(&env.application, contexte(&b))
            .await
            .unwrap();
        let erreur = sqlx::query(requete)
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&erreur).as_deref(), Some(attendu), "{requete}");
    }
    // Mise à NULL du motif : admise (effacement de l'anonymisation complète), une fois.
    let mut tx = ouvrir_transaction(&env.application, contexte(&b))
        .await
        .unwrap();
    for requete in [
        "UPDATE tiers_fusion SET motif = NULL",
        "UPDATE tiers_fusion_rupture SET motif = NULL",
    ] {
        let n = sqlx::query(requete)
            .execute(tx.connexion())
            .await
            .unwrap()
            .rows_affected();
        assert_eq!(n, 1, "{requete}");
    }
    drop(tx);
    // Insertions pour le dossier de B depuis le contexte de A : refusées par `WITH CHECK`.
    for requete in [
        "INSERT INTO tiers_fusion (cabinet_id, dossier_id, id, source_id, cible_id, motif, \
         fusionne_par) VALUES ($1, $2, gen_random_uuid(), $3, $4, 'x', $5)",
        "INSERT INTO tiers_fusion_rupture (cabinet_id, dossier_id, id, fusion_id, motif, \
         rompu_par) VALUES ($1, $2, gen_random_uuid(), $6, 'x', $5)",
        "INSERT INTO tiers_anonymisation (cabinet_id, dossier_id, tiers_id, etape, \
         anonymise_par) VALUES ($1, $2, $4, 'contact', $5)",
    ] {
        let mut tx = ouvrir_transaction(&env.application, contexte(&a))
            .await
            .unwrap();
        let erreur = sqlx::query(requete)
            .bind(b.cabinet.uuid())
            .bind(b.dossier.uuid())
            .bind(tb[2])
            .bind(tb[0])
            .bind(a.administrateur.uuid())
            .bind(fusion_b)
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&erreur).as_deref(), Some("42501"), "{requete}");
    }
    // Clé composite : une fusion du dossier de A ne cite pas un tiers de B ; une rupture de A ne
    // cite pas la fusion de B.
    for (requete, autre) in [
        (
            "INSERT INTO tiers_fusion (cabinet_id, dossier_id, id, source_id, cible_id, motif, \
             fusionne_par) VALUES ($1, $2, gen_random_uuid(), $3, $4, 'x', $5)",
            tb[0],
        ),
        (
            "INSERT INTO tiers_fusion_rupture (cabinet_id, dossier_id, id, fusion_id, motif, \
             rompu_par) VALUES ($1, $2, gen_random_uuid(), $4, 'x', $5)",
            fusion_b,
        ),
    ] {
        let mut tx = ouvrir_transaction(&env.application, contexte(&a))
            .await
            .unwrap();
        let erreur = sqlx::query(requete)
            .bind(a.cabinet.uuid())
            .bind(a.dossier.uuid())
            .bind(ta[1])
            .bind(autre)
            .bind(a.administrateur.uuid())
            // Même nombre de paramètres que la même requête plus haut (cache des requêtes
            // préparées de la connexion).
            .bind(fusion_b)
            .execute(tx.connexion())
            .await
            .unwrap_err();
        assert_eq!(code_sql(&erreur).as_deref(), Some("23503"), "{requete}");
    }
    // Profondeur 1 en base : A1 → A0 puis A0 → A2 (la cible deviendrait source) et A2 → A1 (la
    // source deviendrait cible) : refusées par le déclencheur, même hors de l'API.
    let inserer = |source: Uuid, cible: Uuid| {
        let env = &env;
        let a = &a;
        async move {
            let mut tx = ouvrir_transaction(&env.application, contexte(a))
                .await
                .unwrap();
            let r = sqlx::query(
                "INSERT INTO tiers_fusion (cabinet_id, dossier_id, id, source_id, cible_id, \
                 motif, fusionne_par) VALUES ($1, $2, gen_random_uuid(), $3, $4, 'profondeur', $5)",
            )
            .bind(a.cabinet.uuid())
            .bind(a.dossier.uuid())
            .bind(source)
            .bind(cible)
            .bind(a.administrateur.uuid())
            .execute(tx.connexion())
            .await;
            if r.is_ok() {
                tx.confirmer().await.unwrap();
            }
            r.map(|_| ())
        }
    };
    inserer(ta[1], ta[0]).await.unwrap();
    for (source, cible) in [(ta[0], ta[2]), (ta[2], ta[1]), (ta[1], ta[2])] {
        let erreur = inserer(source, cible).await.unwrap_err();
        assert_eq!(code_sql(&erreur).as_deref(), Some("23514"));
    }
    // Les lignes de B sont intactes.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tiers_fusion WHERE dossier_id = $1")
        .bind(b.dossier.uuid())
        .fetch_one(&env.admin)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

/// Deux sources A et Y fusionnées dans C : leurs lignes se lettrent ensemble (même tiers résolu) ;
/// rompre l'une ou l'autre fusion casserait l'invariant « même tiers » du lettrage : 409
/// `fusion_non_rompable` tant que le lettrage n'est pas rompu (garde d'invariant : aucun moteur
/// n'a de rupture de fusion). `tiers_rattaches(C)` rend C, A et Y.
#[tokio::test]
async fn deux_sources_lettrees_entre_elles_bloquent_la_rupture() {
    let b = banc().await;
    let jour = texte_date(aujourd_hui());
    let cible = creer_client(&b, "Cible").await;
    let a = creer_client(&b, "Source A").await;
    let y = creer_client(&b, "Source Y").await;
    let ea = ecriture_du_tiers(&b, &jour, &a, "debit", "700").await;
    let ey = ecriture_du_tiers(&b, &jour, &y, "credit", "700").await;
    // Avant fusion : tiers différents, le lettrage est refusé.
    let r = lettrer(&b, &[ea, ey]).await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "lettrage_tiers_differents");
    for s in [&a, &y] {
        let r = fusionner(&b, s, &cible).await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    }
    let mut tx = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let mut attendus: Vec<Uuid> = [&cible, &a, &y]
        .iter()
        .map(|t| t.parse().unwrap())
        .collect();
    attendus.sort();
    assert_eq!(
        api::base::lettrage::tiers_rattaches(&mut tx, cible.parse().unwrap())
            .await
            .unwrap(),
        attendus
    );
    // Une source n'a plus de lignes propres : elles sont rattachées à la cible.
    assert_eq!(
        api::base::lettrage::tiers_rattaches(&mut tx, a.parse().unwrap())
            .await
            .unwrap(),
        Vec::<Uuid>::new()
    );
    drop(tx);
    let r = lettrer(&b, &[ea, ey]).await;
    assert!(r.statut.is_success(), "{}", r.texte());
    let lettrage = r.json()["id"].as_str().unwrap().to_owned();
    for s in [&a, &y] {
        let r = rompre(&b, s, "Erreur").await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
        assert_eq!(code(&r), "fusion_non_rompable");
    }
    let r = envoyer(
        &b.routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/lettrage/lettrages/{lettrage}/rupture",
            b.c.cabinet, b.c.dossier
        ),
        Some(b.c.collaborateur),
        r#"{"motif":"À refaire"}"#,
        None,
    )
    .await;
    assert!(r.statut.is_success(), "{}", r.texte());
    let r = rompre(&b, &a, "Erreur").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

/// Concurrence : une rupture de fusion tient les tiers `FOR UPDATE` ; un lettrage des lignes de
/// la source et de la cible attend (constaté par `pg_blocking_pids`, sans mesure de durée), puis
/// relit le tiers résolu après la rupture et est refusé : il ne se glisse jamais entre le contrôle
/// `fusion_non_rompable` et la rupture.
#[tokio::test]
async fn un_lettrage_concurrent_attend_la_rupture_de_fusion() {
    let b = banc().await;
    let jour = texte_date(aujourd_hui());
    let cible = b.f.tiers.to_string();
    let source = creer_client(&b, "Source").await;
    let es = ecriture_du_tiers(&b, &jour, &source, "debit", "400").await;
    let ec = ecriture_du_tiers(&b, &jour, &cible, "credit", "400").await;
    let r = fusionner(&b, &source, &cible).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let fusion: Uuid = r.json()["fusion"].as_str().unwrap().parse().unwrap();
    // Rupture en cours (comme la route) : verrous des deux tiers, contrôle, ligne de rupture.
    let mut rupture = ouvrir_transaction(
        &b.env.application,
        ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur),
    )
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(rupture.connexion())
        .await
        .unwrap();
    let (s, c): (Uuid, Uuid) = (source.parse().unwrap(), cible.parse().unwrap());
    assert_eq!(
        api::base::tiers::verrouiller_ensemble(&mut rupture, &[s, c])
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        !api::base::tiers::fusion_lettree(&mut rupture, s)
            .await
            .unwrap()
    );
    let lignes = [es, ec];
    let lettrage = lettrer(&b, &lignes);
    let rupture_terminee = async {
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
        api::base::tiers::rompre(
            &mut rupture,
            Uuid::new_v4(),
            fusion,
            "Rupture concurrente",
            b.c.administrateur.uuid(),
        )
        .await
        .unwrap();
        rupture.confirmer().await.unwrap();
    };
    let (rep, ()) = tokio::join!(lettrage, rupture_terminee);
    assert_eq!(
        rep.statut,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        rep.texte()
    );
    assert_eq!(code(&rep), "lettrage_tiers_differents");
    assert_eq!(b.compter("lettrage_lien").await, 0);
}

/// Migration `0595` et vues de `0505`, en base, sous le rôle applicatif : `tiers_fusion_active`
/// et `tiers_resolu` suivent fusion et rupture ; le déclencheur `lettrage_lien_controle` admet un
/// lien entre une ligne de la source et une ligne de la cible, refuse un lien avec un tiers non
/// fusionné (23514).
#[tokio::test]
async fn declencheur_du_lettrage_et_vues_du_tiers_resolu() {
    let b = banc().await;
    let jour = texte_date(aujourd_hui());
    let cible = b.f.tiers;
    let source: Uuid = creer_client(&b, "Source").await.parse().unwrap();
    let autre: Uuid = creer_client(&b, "Autre").await.parse().unwrap();
    let es = ecriture_du_tiers(&b, &jour, &source.to_string(), "debit", "100").await;
    let ec = ecriture_du_tiers(&b, &jour, &cible.to_string(), "credit", "100").await;
    let ea = ecriture_du_tiers(&b, &jour, &autre.to_string(), "credit", "100").await;
    let contexte = || ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte())
        .await
        .unwrap();
    let mut attendu = vec![(source, source), (autre, autre)];
    attendu.sort();
    assert_eq!(resolus(&mut tx, &[source, autre]).await, attendu);
    drop(tx);
    let r = fusionner(&b, &source.to_string(), &cible.to_string()).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let mut tx = ouvrir_transaction(&b.env.application, contexte())
        .await
        .unwrap();
    let mut attendu = vec![(source, cible), (autre, autre)];
    attendu.sort();
    assert_eq!(resolus(&mut tx, &[source, autre]).await, attendu);
    let actives: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tiers_fusion_active WHERE source_id = $1 AND cible_id = $2",
    )
    .bind(source)
    .bind(cible)
    .fetch_one(tx.connexion())
    .await
    .unwrap();
    assert_eq!(actives, 1);
    drop(tx);
    // Lien direct en base (sans l'API ni `compta-core`) : seule barrière, le déclencheur.
    let compte: Uuid =
        sqlx::query_scalar("SELECT id FROM compte WHERE dossier_id = $1 AND numero = $2")
            .bind(b.c.dossier.uuid())
            .bind(comptes().collectif.as_str())
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    let lier = |credit: Uuid, rang: i64| {
        let b = &b;
        async move {
            let mut tx = ouvrir_transaction(&b.env.application, contexte())
                .await
                .unwrap();
            let lettrage = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO lettrage (cabinet_id, dossier_id, id, compte_id, lettre, rang, \
                 date_operation, origine, auteur, cree_le) \
                 VALUES ($1, $2, $3, $4, $5, $6, current_date, 'manuelle', $7, now())",
            )
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(lettrage)
            .bind(compte)
            .bind(if rang == 1 { "ZZ" } else { "ZY" })
            .bind(rang + 100)
            .bind(b.c.administrateur.uuid())
            .execute(tx.connexion())
            .await
            .unwrap();
            let r = sqlx::query(
                "INSERT INTO lettrage_lien (cabinet_id, dossier_id, lettrage_id, position, \
                 debit_ecriture_id, debit_position, credit_ecriture_id, credit_position, \
                 montant) VALUES ($1, $2, $3, 1, $4, 1, $5, 1, 100)",
            )
            .bind(b.c.cabinet.uuid())
            .bind(b.c.dossier.uuid())
            .bind(lettrage)
            .bind(es)
            .bind(credit)
            .execute(tx.connexion())
            .await
            .map(|_| ());
            drop(tx);
            r
        }
    };
    // Tiers non fusionné : refusé ; cible de la fusion : admis.
    let erreur = lier(ea, 2).await.unwrap_err();
    assert_eq!(code_sql(&erreur).as_deref(), Some("23514"));
    lier(ec, 1).await.unwrap();
}

/// (tiers, tiers résolu) lus dans la vue `tiers_resolu`, par tiers.
async fn resolus(tx: &mut api::base::TransactionTenant, ids: &[Uuid]) -> Vec<(Uuid, Uuid)> {
    sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT tiers_id, resolu_id FROM tiers_resolu WHERE tiers_id = ANY($1) ORDER BY tiers_id",
    )
    .bind(ids.to_vec())
    .fetch_all(tx.connexion())
    .await
    .unwrap()
}

async fn apercu(b: &Banc, source: &str, parametres: &str, qui: IdUtilisateur) -> Reponse {
    lire(
        &b.routeur,
        &format!("{}/{source}/fusion/apercu{parametres}", base_tiers(b)),
        Some(qui),
    )
    .await
}

/// Codes des avertissements d'une réponse.
fn codes_avertissements(v: &Value) -> Vec<String> {
    v["avertissements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            format!(
                "{}:{}",
                a["code"].as_str().unwrap(),
                a["type"].as_str().unwrap_or("")
            )
        })
        .collect()
}

/// Aperçu d'une fusion (lecture, sans effet) : les avertissements de la fusion **avant** l'action
/// (Tryton `party/party.py:1191-1225`), mêmes refus, administrateur seul ; la fiche expose
/// ensuite la fusion (source, cible) et les étapes d'anonymisation faites.
#[tokio::test]
async fn apercu_de_fusion_sans_effet_et_etat_de_la_fiche() {
    let b = banc().await;
    let source = creer_client(&b, "Diallo et fils").await;
    let cible = creer_client(&b, "Diallo & fils").await;
    let r = poster(
        &b,
        &format!("/{cible}/modification"),
        b.c.collaborateur,
        r#"{"identifiants":[{"type":"NINEA","valeur":"0012345 2G3"}]}"#,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Fiche avant : aucune fusion, aucune étape.
    let f = fiche(&b, &source).await;
    assert_eq!(f["fusion"], Value::Null);
    assert_eq!(f["sources_fusion"], serde_json::json!([]));
    assert_eq!(f["anonymisation"], serde_json::json!([]));
    // Aperçu : avertissements, sans rien écrire (ni fusion, ni archivage, ni trace).
    let avant = rang_audit(&b).await;
    let r = apercu(&b, &source, &format!("?cible={cible}"), b.c.administrateur).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let vue = r.json();
    assert_eq!(
        (vue["id"].as_str(), vue["cible"].as_str()),
        (Some(source.as_str()), Some(cible.as_str()))
    );
    let annonces = codes_avertissements(&vue);
    assert_eq!(
        annonces,
        ["noms_differents:", "identifiants_differents:NINEA"]
    );
    assert_eq!(rang_audit(&b).await, avant);
    assert_eq!(resolu(&b, &source).await, Some(source.parse().unwrap()));
    assert_eq!(fiche(&b, &source).await["actif"], true);
    // Refus : rôles autres que l'administrateur (403), paramètres (400), cible absente (404).
    for qui in [b.valideur, b.c.collaborateur, b.auditeur] {
        let r = apercu(&b, &source, &format!("?cible={cible}"), qui).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN);
    }
    for parametres in [
        String::new(),
        "?cible=x".to_owned(),
        format!("?cible={source}"),
        format!("?cible={cible}&cible={cible}"),
        format!("?autre={cible}"),
    ] {
        let r = apercu(&b, &source, &parametres, b.c.administrateur).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{parametres}");
    }
    let r = apercu(
        &b,
        &source,
        &format!("?cible={}", Uuid::new_v4()),
        b.c.administrateur,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    // La fusion rend exactement les avertissements annoncés.
    let r = fusionner(&b, &source, &cible).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(codes_avertissements(&r.json()), annonces);
    let fusion = r.json()["fusion"].clone();
    // La fiche de la source dit sa fusion ; celle de la cible, ses sources.
    let f = fiche(&b, &source).await;
    assert_eq!(f["fusion"]["id"], fusion);
    assert_eq!(f["fusion"]["cible"], cible.as_str());
    let c = fiche(&b, &cible).await;
    assert_eq!(c["fusion"], Value::Null);
    assert_eq!(c["sources_fusion"], serde_json::json!([source]));
    // Profondeur 1 : l'aperçu refuse comme la fusion (409 `fusion_chainee`).
    let tiers_libre = creer_client(&b, "Autre client").await;
    for (s, ci) in [(&source, &tiers_libre), (&tiers_libre, &source)] {
        let r = apercu(&b, s, &format!("?cible={ci}"), b.c.administrateur).await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
        assert_eq!(code(&r), "fusion_chainee");
    }
    // Rupture : la fiche ne dit plus de fusion.
    assert_eq!(rompre(&b, &source, "Erreur").await.statut, StatusCode::OK);
    assert_eq!(fiche(&b, &source).await["fusion"], Value::Null);
    assert_eq!(
        fiche(&b, &cible).await["sources_fusion"],
        serde_json::json!([])
    );
    // Étapes d'anonymisation faites, lues sur la fiche.
    archiver(&b, &tiers_libre, "Fin de relation").await;
    let r = anonymiser(&b, &tiers_libre, "contact").await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        fiche(&b, &tiers_libre).await["anonymisation"],
        serde_json::json!(["contact"])
    );
}

/// L'aperçu ne livre rien d'un autre dossier, même si Cedar se trompait.
#[tokio::test]
async fn apercu_de_fusion_isole_quand_cedar_se_trompe() {
    let b = banc().await;
    let routeur: Router = routeur(&Application::new(
        b.env.application.clone(),
        b.env.lecture_audit.clone(),
        Arc::new(ToujoursAutorise),
        Arc::new(AuthentificationTest::default()),
        Reglages::new(ORIGINE.to_owned()),
    ));
    let source = creer_client(&b, "Client A").await;
    let autre = creer_cabinet(&b.env.admin, "Autre").await;
    let f = commun::referentiel::doter(
        &b.env.application,
        autre.cabinet,
        autre.dossier,
        autre.administrateur,
    )
    .await;
    // Cible d'un autre cabinet : absente ; rôle relu en base : le valideur est refusé.
    let r = lire(
        &routeur,
        &format!(
            "{}/{source}/fusion/apercu?cible={}",
            base_tiers(&b),
            f.tiers
        ),
        Some(b.c.administrateur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND);
    let r = lire(
        &routeur,
        &format!(
            "{}/{source}/fusion/apercu?cible={}",
            base_tiers(&b),
            b.f.tiers
        ),
        Some(b.valideur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
}
