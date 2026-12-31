//! Règles d'imputation, corrections observées et propositions de règle (L4, PR 11a ; ADR 0041 ;
//! spec §8.5 et §8.8 ; règle absolue 6).
//!
//! Ce que le fichier prouve : l'observation compare l'imputation proposée par l'IA (instantané de
//! `proposition_ia`) à l'écriture validée, enregistre les corrections et **propose** une règle après
//! `n` corrections identiques (paramètre du dossier, défaut du paquet), sans jamais l'activer ; une
//! règle apprise ne devient active que par une transition d'état faite par un humain et porteuse de
//! ses corrections d'origine ; `sigma_ia` n'a aucun droit sur les règles ; rien ne traverse les
//! dossiers ni les cabinets (RLS forcée) ; la saisie d'une règle par l'API est contrôlée contre le
//! plan du dossier et le paquet, sans mot-clé dans l'audit.
//!
//! Aucun numéro de compte écrit en dur : tous viennent du référentiel de test (`commun::referentiel`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

mod commun;

use api::alertes::{Reglages, constater};
use api::base::{ContexteTenant, ouvrir_transaction};
use axum::http::StatusCode;
use commun::banc::{Banc, banc, code};
use commun::brouillard::journal_de_saisie;
use commun::code_sql;
use commun::referentiel::{Fixtures, comptes};
use commun::serveur::{Reponse, envoyer, lire};
use commun::{CabinetTest, Env, ROLE_IA, creer_cabinet, env, pool_sous_role};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

const CONTRAINTE: &str = "23514";
const ACCES_REFUSE: &str = "42501";

// --- Fixtures ----------------------------------------------------------------------------------

/// Écriture validée de rang `k` : débit du compte de charge de test, crédit du collectif du tiers.
async fn ecriture_validee(env: &Env, c: &CabinetTest, f: &Fixtures, k: i32) -> Uuid {
    ecriture_validee_sur(env, c, f, k, comptes().base.as_str()).await
}

/// Écriture validée de rang `k` dont la charge est imputée au compte `charge`.
async fn ecriture_validee_sur(
    env: &Env,
    c: &CabinetTest,
    f: &Fixtures,
    k: i32,
    charge: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    let code_journal = journal_de_saisie();
    let journal: Uuid =
        sqlx::query_scalar("SELECT id FROM journal WHERE dossier_id = $1 AND code = $2")
            .bind(c.dossier.uuid())
            .bind(&code_journal)
            .fetch_one(&env.admin)
            .await
            .unwrap();
    let (exercice, annee): (Uuid, String) = sqlx::query_as(
        "SELECT id, code FROM exercice WHERE dossier_id = $1 ORDER BY debut LIMIT 1",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
         sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
         empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, current_date, 'Écriture validée', 1, 'fictif', $8, $9, \
                 $6, $10, current_date, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(id)
    .bind(journal)
    .bind(exercice)
    .bind(k)
    .bind(format!("{code_journal}-{annee}-{k:06}"))
    .bind(vec![1u8; 32])
    .bind(vec![0u8; 32])
    .bind(c.administrateur.uuid())
    .execute(&env.admin)
    .await
    .unwrap();
    let k_comptes = comptes();
    for (position, compte, sens, tiers) in [
        (1i16, charge, "debit", None),
        (2, k_comptes.collectif.as_str(), "credit", Some(f.tiers)),
    ] {
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant, tiers_id) VALUES ($1, $2, $3, $4, $5, $6, 1000, $7)",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(id)
        .bind(position)
        .bind(compte)
        .bind(sens)
        .bind(tiers)
        .execute(&env.admin)
        .await
        .unwrap();
    }
    id
}

/// Proposition de l'IA pour une pièce, dont le brouillon est `ecriture` (l'écriture validée reprend
/// son identifiant) ; imputation proposée : le compte `propose`, dans le journal de saisie.
async fn proposition(env: &Env, c: &CabinetTest, f: &Fixtures, ecriture: Uuid, propose: &str) {
    proposition_de(
        env,
        c,
        f,
        ecriture,
        &journal_de_saisie(),
        &[propose.to_owned()],
    )
    .await;
}

/// Proposition au journal `journal` et aux comptes `propose`.
async fn proposition_de(
    env: &Env,
    c: &CabinetTest,
    f: &Fixtures,
    ecriture: Uuid,
    journal: &str,
    propose: &[String],
) {
    proposition_origine(env, c, f, ecriture, journal, propose, None).await;
}

/// Proposition issue d'une règle **active** (`regle`) ou, sans règle, de l'historique.
async fn proposition_origine(
    env: &Env,
    c: &CabinetTest,
    f: &Fixtures,
    ecriture: Uuid,
    journal: &str,
    propose: &[String],
    regle: Option<Uuid>,
) {
    let piece = commun::pieces::doter(&env.admin, c.cabinet, c.dossier, c.administrateur).await;
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, type_document, \
         donnees, fournisseur, modele, prompt_nom, prompt_version, schema_version, cree_le) \
         VALUES ($1, $2, $3, 1, 'extraction', 'facture_achat', '{}', 'modele_ouvert', \
         'modele_ouvert_v1', 'extraction', 1, 1, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(piece)
    .execute(&env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO proposition_ia (cabinet_id, dossier_id, piece_id, tentative, brouillon_id, \
         tiers_id, niveau, raisons, alertes, origine_imputation, ecriture_type, cree_le, \
         journal_code, comptes_imputation, comptes_tva, regle_id, regle_version) \
         VALUES ($1, $2, $3, 1, $4, $5, 'moyen', ARRAY['essai'], '{}', \
                 CASE WHEN $8::uuid IS NULL THEN 'historique' ELSE 'regle' END, 'essai', now(), \
                 $6, $7, '{}', $8, CASE WHEN $8::uuid IS NULL THEN NULL ELSE 1 END)",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(piece)
    .bind(ecriture)
    .bind(f.tiers)
    .bind(journal)
    .bind(propose)
    .bind(regle)
    .execute(&env.admin)
    .await
    .unwrap();
}

/// `n` propositions corrigées (compte proposé ≠ compte validé) à partir du rang `depuis`.
async fn corrections(env: &Env, c: &CabinetTest, f: &Fixtures, depuis: i32, n: i32) {
    for k in depuis..depuis + n {
        let e = ecriture_validee(env, c, f, k).await;
        proposition(env, c, f, e, comptes().banque.as_str()).await;
    }
}

async fn compter(env: &Env, c: &CabinetTest, table: &'static str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {table} WHERE cabinet_id = $1 AND dossier_id = $2"
    )))
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap()
}

/// Un passage de la surveillance du dossier (acteur système) : constat des alertes puis observation.
async fn surveiller(env: &Env, c: &CabinetTest) {
    let constat = constater(
        &env.application,
        &Reglages::default(),
        c.cabinet.uuid(),
        c.dossier.uuid(),
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    assert!(constat.is_some(), "dossier présent");
}

async fn seuil_du_dossier(env: &Env, c: &CabinetTest, n: i32) {
    sqlx::query(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, modifie_par, modifie_le, \
         corrections_avant_regle) VALUES ($1, $2, $3, now(), $4) \
         ON CONFLICT (cabinet_id, dossier_id) DO UPDATE SET corrections_avant_regle = $4",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(c.administrateur.uuid())
    .bind(n)
    .execute(&env.admin)
    .await
    .unwrap();
}

// --- Observation et proposition ----------------------------------------------------------------

#[tokio::test]
async fn trois_corrections_identiques_proposent_une_regle_qui_n_a_aucun_effet() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet règles").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Deux corrections : pas encore de règle (défaut du paquet : 3, spec §8.8).
    corrections(&env, &c, &f, 1, 2).await;
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "observation_proposition").await, 2);
    assert_eq!(compter(&env, &c, "correction").await, 2);
    assert_eq!(compter(&env, &c, "regle_imputation").await, 0);
    // La troisième : une règle apprise, proposée, avec ses trois corrections d'origine.
    corrections(&env, &c, &f, 3, 1).await;
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "correction").await, 3);
    let (id, origine, etat): (Uuid, String, String) =
        sqlx::query_as("SELECT id, origine, etat FROM regle_imputation WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_one(&env.admin)
            .await
            .unwrap();
    assert_eq!((origine.as_str(), etat.as_str()), ("apprise", "proposee"));
    let (tiers, compte, cree_par): (Option<Uuid>, String, Option<Uuid>) = sqlx::query_as(
        "SELECT tiers_id, compte_numero, cree_par FROM regle_imputation_version WHERE regle_id = $1",
    )
    .bind(id)
    .fetch_one(&env.admin)
    .await
    .unwrap();
    assert_eq!(tiers, Some(f.tiers));
    assert_eq!(
        compte,
        comptes().base.as_str(),
        "le compte validé par le cabinet"
    );
    assert_eq!(cree_par, None, "acteur système, aucun humain");
    assert_eq!(compter(&env, &c, "regle_imputation_correction").await, 3);
    // Les corrections portent le valideur et seulement des codes.
    let champs: Vec<String> =
        sqlx::query_scalar("SELECT champs[1] FROM correction WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_all(&env.admin)
            .await
            .unwrap();
    assert_eq!(champs, ["compte", "compte", "compte"]);
    // Aucun effet : la règle n'est pas active, donc lue par aucune imputation (PR 11b).
    let actives: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM regle_imputation WHERE dossier_id = $1 AND etat = 'active'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    assert_eq!(actives, 0);
    // Idempotent : un nouveau passage n'ajoute ni observation, ni correction, ni règle.
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "observation_proposition").await, 3);
    assert_eq!(compter(&env, &c, "regle_imputation").await, 1);
    // Audit chaîné de la proposition : acteur système, sans valeur personnelle.
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE '%ProposerRegleApprise%'",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_all(&env.admin)
    .await
    .unwrap();
    assert_eq!(audit.len(), 1, "une entrée d'audit pour la règle proposée");
    assert!(audit[0].contains("acteur=systeme"), "{}", audit[0]);
    assert!(audit[0].contains(&id.to_string()), "{}", audit[0]);
}

#[tokio::test]
async fn une_proposition_validee_telle_quelle_n_est_pas_une_correction() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet conforme").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    for k in 1..=4 {
        let e = ecriture_validee(&env, &c, &f, k).await;
        proposition(&env, &c, &f, e, comptes().base.as_str()).await;
    }
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "observation_proposition").await, 4);
    let corrigees: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM observation_proposition WHERE dossier_id = $1 AND corrigee",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    assert_eq!(corrigees, 0);
    assert_eq!(compter(&env, &c, "correction").await, 0);
    assert_eq!(compter(&env, &c, "regle_imputation").await, 0);
}

#[tokio::test]
async fn le_seuil_est_celui_du_dossier_et_rien_ne_traverse_les_dossiers() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet seuil").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Second dossier du même cabinet, et dossier d'un autre cabinet : mêmes corrections.
    let g = commun::referentiel::doter(
        &env.application,
        c.cabinet,
        c.autre_dossier,
        c.administrateur,
    )
    .await;
    let autre = creer_cabinet(&env.admin, "Autre cabinet").await;
    let h = commun::referentiel::doter(
        &env.application,
        autre.cabinet,
        autre.dossier,
        autre.administrateur,
    )
    .await;
    // Seuil du dossier : 4. Trois corrections ici, deux dans le second dossier, deux ailleurs :
    // aucune règle nulle part (aucune somme entre dossiers ni entre cabinets).
    seuil_du_dossier(&env, &c, 4).await;
    corrections(&env, &c, &f, 1, 3).await;
    let c2 = CabinetTest {
        dossier: c.autre_dossier,
        ..c
    };
    corrections(&env, &c2, &g, 1, 2).await;
    corrections(&env, &autre, &h, 1, 2).await;
    surveiller(&env, &c).await;
    surveiller(&env, &c2).await;
    surveiller(&env, &autre).await;
    for cible in [&c, &c2, &autre] {
        assert_eq!(compter(&env, cible, "regle_imputation").await, 0);
    }
    // La quatrième correction du premier dossier suffit, et seulement pour lui.
    corrections(&env, &c, &f, 4, 1).await;
    surveiller(&env, &c).await;
    surveiller(&env, &c2).await;
    assert_eq!(compter(&env, &c, "regle_imputation").await, 1);
    assert_eq!(compter(&env, &c2, "regle_imputation").await, 0);
    assert_eq!(compter(&env, &autre, "regle_imputation").await, 0);
    // Une règle est propre à son dossier : le rôle applicatif, au contexte d'un autre dossier ou
    // d'un autre cabinet, n'en voit aucune et n'en peut écrire aucune (RLS forcée).
    for contexte in [
        ContexteTenant::dossier(c.cabinet, c.autre_dossier, c.administrateur),
        ContexteTenant::dossier(autre.cabinet, autre.dossier, autre.administrateur),
    ] {
        let mut tx = ouvrir_transaction(&env.application, contexte)
            .await
            .unwrap();
        for table in [
            "regle_imputation",
            "regle_imputation_version",
            "correction",
            "observation_proposition",
            "regle_imputation_correction",
            "correction_ecartee",
        ] {
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table} WHERE cabinet_id = $1 AND dossier_id = $2"
            )))
            .bind(c.cabinet.uuid())
            .bind(c.dossier.uuid())
            .fetch_one(tx.connexion())
            .await
            .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        let e = sqlx::query(
            "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, \
             cree_par, cree_le, modifie_le) VALUES ($1, $2, gen_random_uuid(), 'saisie', 'active', \
             1, $3, now(), now())",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(c.administrateur.uuid())
        .execute(tx.connexion())
        .await
        .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE));
        let _ = tx.annuler().await;
    }
}

#[tokio::test]
async fn une_imputation_a_plusieurs_comptes_ne_fonde_pas_de_regle() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet multi-comptes").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    for k in 1..=3 {
        let e = ecriture_validee(&env, &c, &f, k).await;
        // Une seconde ligne d'imputation sans tiers : l'écriture impute deux comptes.
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant) VALUES ($1, $2, $3, 3, $4, 'debit', 1000)",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(e)
        .bind(comptes().banque.as_str())
        .execute(&env.admin)
        .await
        .unwrap();
        proposition(&env, &c, &f, e, comptes().banque.as_str()).await;
    }
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "correction").await, 3);
    assert_eq!(compter(&env, &c, "regle_imputation").await, 0);
}

// --- États, origine et droits ------------------------------------------------------------------

async fn tx_tenant(env: &Env, c: &CabinetTest) -> Transaction<'static, Postgres> {
    let mut tx = env.application.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(c.cabinet.uuid().to_string())
    .bind(c.dossier.uuid().to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx
}

async fn inserer_regle(
    tx: &mut Transaction<'static, Postgres>,
    c: &CabinetTest,
    origine: &str,
    etat: &str,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_par, \
         cree_le, modifie_le) VALUES ($1, $2, $3, $4, $5, 1, $6, now(), now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(id)
    .bind(origine)
    .bind(etat)
    .bind((origine == "saisie").then(|| c.administrateur.uuid()))
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

#[tokio::test]
async fn les_etats_d_une_regle_ne_se_forcent_pas_meme_en_sql() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet états").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Naissance : une règle apprise n'est jamais active d'emblée (règle absolue 6), une saisie ne
    // naît ni proposée ni rejetée.
    for (origine, etat) in [
        ("apprise", "active"),
        ("apprise", "suspendue"),
        ("saisie", "proposee"),
    ] {
        let mut tx = tx_tenant(&env, &c).await;
        let e = inserer_regle(&mut tx, &c, origine, etat).await.unwrap_err();
        assert_eq!(
            code_sql(&e).as_deref(),
            Some(CONTRAINTE),
            "{origine} {etat}"
        );
        let _ = tx.rollback().await;
    }
    // Une règle apprise proposée, sans corrections d'origine : jamais active.
    let mut tx = tx_tenant(&env, &c).await;
    let id = inserer_regle(&mut tx, &c, "apprise", "proposee")
        .await
        .unwrap();
    let activer = sqlx::query(
        "UPDATE regle_imputation SET etat = 'active', modifie_par = $2, modifie_le = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(c.collaborateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap_err();
    assert_eq!(code_sql(&activer).as_deref(), Some(CONTRAINTE));
    let _ = tx.rollback().await;
    // Avec trois corrections d'origine (cycle complet de l'observation), l'activation par un humain
    // (transition d'état du rôle applicatif, PR 11b ; ici le collaborateur, qui n'a fait aucune
    // correction) est admise, puis la suspension, puis la
    // réactivation ; la règle archivée ne revient jamais.
    corrections(&env, &c, &f, 1, 3).await;
    surveiller(&env, &c).await;
    let regle: Uuid = sqlx::query_scalar("SELECT id FROM regle_imputation WHERE dossier_id = $1")
        .bind(c.dossier.uuid())
        .fetch_one(&env.admin)
        .await
        .unwrap();
    let mut tx = tx_tenant(&env, &c).await;
    for (vers, attendu_ok) in [
        ("suspendue", false),
        ("active", true),
        ("suspendue", true),
        ("active", true),
        ("archivee", true),
        ("active", false),
    ] {
        let r = sqlx::query(
            "UPDATE regle_imputation SET etat = $2, modifie_par = $3, modifie_le = now() \
             WHERE id = $1",
        )
        .bind(regle)
        .bind(vers)
        // Un humain qui n'est pas l'auteur des corrections (séparation des tâches, `0644`).
        .bind(c.collaborateur.uuid())
        .execute(&mut *tx)
        .await;
        if attendu_ok {
            r.unwrap();
        } else {
            // Une instruction refusée annule la transaction : on la rouvre dans l'état courant.
            assert_eq!(
                code_sql(&r.unwrap_err()).as_deref(),
                Some(CONTRAINTE),
                "{vers}"
            );
            tx.rollback().await.unwrap();
            tx = tx_tenant(&env, &c).await;
            let courant: String =
                sqlx::query_scalar("SELECT etat FROM regle_imputation WHERE id = $1")
                    .bind(regle)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
            // Rejouer les transitions déjà admises pour rester sur la suite attendue.
            assert!(
                ["proposee", "archivee"].contains(&courant.as_str()),
                "{courant}"
            );
            if courant == "archivee" {
                break;
            }
            sqlx::query(
                "UPDATE regle_imputation SET etat = 'active', modifie_par = $2, modifie_le = now() \
                 WHERE id = $1",
            )
            .bind(regle)
            .bind(c.collaborateur.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    let _ = tx.rollback().await;
    // L'origine et l'identité sont immuables, DELETE n'est pas accordé.
    let mut tx = tx_tenant(&env, &c).await;
    let e = sqlx::query("UPDATE regle_imputation SET origine = 'saisie' WHERE id = $1")
        .bind(regle)
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(
        code_sql(&e).as_deref(),
        Some(ACCES_REFUSE),
        "colonne non accordée"
    );
    let _ = tx.rollback().await;
    let mut tx = tx_tenant(&env, &c).await;
    let e = sqlx::query("DELETE FROM regle_imputation WHERE id = $1")
        .bind(regle)
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE));
    let _ = tx.rollback().await;
}

#[tokio::test]
async fn sigma_ia_ne_peut_que_lire_les_regles_et_n_a_aucun_droit_sur_les_corrections() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet droits IA").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    corrections(&env, &c, &f, 1, 3).await;
    surveiller(&env, &c).await;
    let ia = pool_sous_role(ROLE_IA).await;
    // Les règles : lecture seule (PR 11b, application) ; ni création, ni activation, ni suppression.
    for table in ["regle_imputation", "regle_imputation_version"] {
        let mut tx = ia.begin().await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .execute(&mut *tx)
            .await
            .unwrap();
        for requete in [
            format!("INSERT INTO {table} SELECT * FROM {table} WHERE false"),
            format!("UPDATE {table} SET cabinet_id = cabinet_id WHERE false"),
            format!("DELETE FROM {table} WHERE false"),
        ] {
            let mut tx = ia.begin().await.unwrap();
            let e = sqlx::query(sqlx::AssertSqlSafe(requete.clone()))
                .execute(&mut *tx)
                .await
                .unwrap_err();
            assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{requete}");
        }
    }
    for table in [
        "correction",
        "observation_proposition",
        "regle_imputation_correction",
        "correction_ecartee",
    ] {
        for requete in [
            format!("SELECT count(*) FROM {table}"),
            format!("INSERT INTO {table} SELECT * FROM {table} WHERE false"),
            format!("UPDATE {table} SET cabinet_id = cabinet_id WHERE false"),
            format!("DELETE FROM {table} WHERE false"),
        ] {
            let mut tx = ia.begin().await.unwrap();
            let e = sqlx::query(sqlx::AssertSqlSafe(requete.clone()))
                .execute(&mut *tx)
                .await
                .unwrap_err();
            assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{requete}");
        }
    }
}

// --- Routes : saisie et désactivation ----------------------------------------------------------

fn racine(b: &Banc) -> String {
    format!(
        "/api/cabinets/{}/dossiers/{}/regles-imputation",
        b.c.cabinet, b.c.dossier
    )
}

async fn poster(b: &Banc, chemin: &str, corps: &Value) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}{chemin}", racine(b)),
        Some(b.valideur),
        &corps.to_string(),
        None,
    )
    .await
}

fn effet(compte: &str) -> Value {
    json!({ "compte": compte })
}

#[tokio::test]
async fn une_regle_saisie_est_controlee_contre_le_plan_du_dossier_et_le_paquet() {
    let b = banc().await;
    let sous_compte = commun::referentiel::sous_compte_fixe().to_string();
    // Règle de tiers valide : active d'emblée (acte humain d'un valideur), rang à la suite.
    let r = poster(
        &b,
        "",
        &json!({ "tiers": b.f.tiers, "effet": effet(&sous_compte) }),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let v = r.json();
    assert_eq!(v["etat"], "active");
    assert_eq!(v["origine"], "saisie");
    assert_eq!(v["rang"], 1);
    assert_eq!(v["effet"]["compte"], sous_compte.as_str());
    let id = v["id"].as_str().unwrap().to_owned();
    // Mot-clé : le texte est une donnée, jamais une formule ; l'expression est bornée.
    let ok = poster(
        &b,
        "",
        &json!({ "mot_cle": { "mode": "contient", "valeur": "loyer-secret" },
                 "effet": effet(&sous_compte), "rang": 5 }),
    )
    .await;
    assert_eq!(ok.statut, StatusCode::CREATED, "{}", ok.texte());
    let expression = poster(
        &b,
        "",
        &json!({ "mot_cle": { "mode": "expression", "valeur": "^abonnement [0-9]+$" },
                 "effet": effet(&sous_compte) }),
    )
    .await;
    assert_eq!(
        expression.statut,
        StatusCode::CREATED,
        "{}",
        expression.texte()
    );
    let refus = [
        // Ni tiers ni mot-clé.
        (
            json!({ "effet": effet(&sous_compte) }),
            "regle_imputation_invalide",
        ),
        // Expression au programme trop grand (moteur borné, F11.4).
        (
            json!({ "mot_cle": { "mode": "expression", "valeur": r"\w{1000}\w{1000}" },
                    "effet": effet(&sous_compte) }),
            "regle_imputation_motif",
        ),
        (
            json!({ "mot_cle": { "mode": "expression", "valeur": "(" }, "effet": effet(&sous_compte) }),
            "regle_imputation_motif",
        ),
        // Mode inconnu.
        (
            json!({ "mot_cle": { "mode": "formule", "valeur": "1+1" }, "effet": effet(&sous_compte) }),
            "regle_imputation_invalide",
        ),
        // Numéro mal formé, puis numéro bien formé mais hors du plan du dossier.
        (
            json!({ "tiers": b.f.tiers, "effet": effet("zz") }),
            "regle_imputation_invalide",
        ),
        (
            json!({ "tiers": b.f.tiers, "effet": effet(&format!("{}-ABSENT", comptes().base)) }),
            "validation_compte_inconnu",
        ),
        // Compte collectif de tiers : pas un compte d'imputation.
        (
            json!({ "tiers": b.f.tiers, "effet": effet(comptes().collectif.as_str()) }),
            "regle_imputation_invalide",
        ),
        // Tiers d'un autre dossier (inconnu ici).
        (
            json!({ "tiers": Uuid::new_v4(), "effet": effet(&sous_compte) }),
            "tiers_inconnu",
        ),
        // Journal inconnu.
        (
            json!({ "tiers": b.f.tiers, "effet": { "compte": sous_compte, "journal": "ZZZZ" } }),
            "journal_inconnu",
        ),
        // « Compte de TVA » qui n'en est pas un pour le paquet.
        (
            json!({ "tiers": b.f.tiers, "effet": { "compte": sous_compte, "tva": [sous_compte] } }),
            "regle_imputation_invalide",
        ),
    ];
    for (corps, attendu) in refus {
        let r = poster(&b, "", &corps).await;
        assert_eq!(code(&r), attendu, "{corps} : {}", r.texte());
        assert!(r.statut == StatusCode::UNPROCESSABLE_ENTITY, "{corps}");
    }
    // Champ inconnu : refusé (aucune clé ignorée en silence).
    let r = poster(
        &b,
        "",
        &json!({ "tiers": b.f.tiers, "effet": effet(&sous_compte), "formule": "1" }),
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    // Liste dans l'ordre d'application, avec curseur.
    let l = lire(&b.routeur, &racine(&b), Some(b.valideur)).await;
    assert_eq!(l.statut, StatusCode::OK);
    let rangs: Vec<i64> = l.json()["regles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["rang"].as_i64().unwrap())
        .collect();
    assert_eq!(rangs, [1, 5, 6]);
    let p = lire(
        &b.routeur,
        &format!("{}?limite=1", racine(&b)),
        Some(b.valideur),
    )
    .await;
    assert!(p.json()["suivant"].is_string());
    // Désactivation : une fois, puis 409 ; la règle reste lisible, archivée.
    let d = poster(&b, &format!("/{id}/desactivation"), &json!({})).await;
    assert_eq!(d.statut, StatusCode::OK, "{}", d.texte());
    assert_eq!(d.json()["etat"], "archivee");
    let encore = poster(&b, &format!("/{id}/desactivation"), &json!({})).await;
    assert_eq!(encore.statut, StatusCode::CONFLICT);
    assert_eq!(code(&encore), "regle_imputation_etat");
    // Audit chaîné : création et désactivation, jamais le mot-clé (peut être un nom de tiers).
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE '%regle_imputation%' ORDER BY rang",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert!(entrees.len() >= 4, "{entrees:?}");
    for e in &entrees {
        assert!(!e.contains("loyer-secret"), "{e}");
    }
    // Le collaborateur lit mais ne saisit ni ne désactive ; l'auditeur ne lit pas (Cedar).
    let c = envoyer(
        &b.routeur,
        &racine(&b),
        Some(b.c.collaborateur),
        &json!({ "tiers": b.f.tiers, "effet": effet(&sous_compte) }).to_string(),
        None,
    )
    .await;
    assert_eq!(c.statut, StatusCode::FORBIDDEN);
    let a = lire(&b.routeur, &racine(&b), Some(b.auditeur)).await;
    assert_eq!(a.statut, StatusCode::FORBIDDEN);
}

// --- Robustesse de l'observation ---------------------------------------------------------------

#[tokio::test]
async fn une_ecriture_au_maximum_de_lignes_est_observee_sans_bloquer_la_surveillance() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet maximum").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Maximum atteignable : 200 lignes (`LIGNES_MAX`) sur 200 comptes distincts, sans ligne de
    // tiers (le tiers de la proposition n'est pas porté par les lignes).
    let plan: Vec<String> = sqlx::query_scalar(
        "SELECT numero FROM compte WHERE dossier_id = $1 AND numero NOT LIKE '%-%' \
         ORDER BY numero LIMIT 200",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&env.admin)
    .await
    .unwrap();
    assert_eq!(
        plan.len(),
        200,
        "le plan de test compte au moins 200 comptes"
    );
    let e = ecriture_validee(&env, &c, &f, 1).await;
    sqlx::query("DELETE FROM ecriture_validee_ligne WHERE ecriture_id = $1")
        .bind(e)
        .execute(&env.admin)
        .await
        .unwrap();
    for (i, numero) in plan.iter().enumerate() {
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant) VALUES ($1, $2, $3, $4, $5, 'debit', 1)",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(e)
        .bind(i16::try_from(i + 1).unwrap())
        .bind(numero)
        .execute(&env.admin)
        .await
        .unwrap();
    }
    // Proposition aux mêmes 200 comptes mais à un autre journal : le compte n'est pas corrigé, le
    // journal l'est ; les deux tableaux de la correction portent 200 comptes.
    let autre_journal: String = sqlx::query_scalar(
        "SELECT code FROM journal WHERE dossier_id = $1 AND code <> $2 ORDER BY code LIMIT 1",
    )
    .bind(c.dossier.uuid())
    .bind(journal_de_saisie())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    proposition_de(&env, &c, &f, e, &autre_journal, &plan).await;
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "observation_proposition").await, 1);
    let (finaux, proposes): (i32, i32) = sqlx::query_as(
        "SELECT cardinality(comptes_finaux), cardinality(comptes_proposes) FROM correction \
         WHERE dossier_id = $1",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    assert_eq!((finaux, proposes), (200, 200));
}

#[tokio::test]
async fn une_erreur_de_donnee_est_absorbee_et_auditee_sans_bloquer_les_suivantes() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet donnée").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Proposition au journal inconnu du dossier : la clé étrangère de la correction échoue
    // (SQLSTATE 23503, erreur de donnée propre à cette proposition).
    let e1 = ecriture_validee(&env, &c, &f, 1).await;
    proposition_de(
        &env,
        &c,
        &f,
        e1,
        "ZZZZ",
        &[comptes().banque.as_str().to_owned()],
    )
    .await;
    let e2 = ecriture_validee(&env, &c, &f, 2).await;
    proposition(&env, &c, &f, e2, comptes().banque.as_str()).await;
    surveiller(&env, &c).await;
    // Les deux sont notées examinées ; la première est abandonnée (motif constant, jamais
    // réessayée), la seconde est une correction.
    assert_eq!(compter(&env, &c, "observation_proposition").await, 2);
    assert_eq!(compter(&env, &c, "correction").await, 1);
    let abandons: Vec<String> = sqlx::query_scalar(
        "SELECT abandon FROM observation_proposition WHERE dossier_id = $1 \
         AND abandon IS NOT NULL AND ecriture_id = $2",
    )
    .bind(c.dossier.uuid())
    .bind(e1)
    .fetch_all(&env.admin)
    .await
    .unwrap();
    assert_eq!(abandons, ["donnee_invalide"]);
    // Audit chaîné : code constant, aucune valeur (ni journal, ni compte).
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE '%AbandonnerObservation%'",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_all(&env.admin)
    .await
    .unwrap();
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert!(audit[0].contains("donnee_invalide"), "{}", audit[0]);
    assert!(!audit[0].contains("ZZZZ"), "{}", audit[0]);
    assert!(
        !audit[0].contains(comptes().banque.as_str()),
        "{}",
        audit[0]
    );
    // Un second passage ne réessaie pas et n'ajoute rien.
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "observation_proposition").await, 2);
}

#[tokio::test]
async fn les_refus_de_droit_survenus_dans_un_point_de_sauvegarde_sont_propages() {
    let env = env().await;
    // Rôle de test (créé par les seuls tests) : l'écriture de la correction (phase des
    // propositions) ou de la règle (phase des règles), faite dans un point de sauvegarde, est
    // refusée (42501).
    sqlx::query(
        "DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'sigma_test_lecture') \
         THEN CREATE ROLE sigma_test_lecture NOLOGIN; END IF; END $$",
    )
    .execute(&env.admin)
    .await
    .ok();
    sqlx::query("GRANT USAGE ON SCHEMA public TO sigma_test_lecture")
        .execute(&env.admin)
        .await
        .unwrap();
    // Tous les droits d'écriture **sauf** l'insertion dans `correction` et `regle_imputation` : le
    // repli (`observation_proposition`, `correction_ecartee`, audit) reste possible, de sorte que
    // seule la **propagation** du 42501 fait échouer l'observation (un repli élargi au 42501
    // réussirait et masquerait le refus).
    sqlx::query(
        "GRANT SELECT, INSERT, UPDATE ON ALL TABLES IN SCHEMA public TO sigma_test_lecture",
    )
    .execute(&env.admin)
    .await
    .unwrap();
    sqlx::query("REVOKE INSERT ON correction, regle_imputation FROM sigma_test_lecture")
        .execute(&env.admin)
        .await
        .unwrap();
    let lecture = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .after_connect(|connexion, _| {
            Box::pin(async move {
                sqlx::query("SET ROLE sigma_test_lecture")
                    .execute(connexion)
                    .await?;
                Ok(())
            })
        })
        .connect(&std::env::var("SIGMA_TEST_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let refus = |e: api::base::ErreurBase, table: &str| match e {
        api::base::ErreurBase::Sqlx(sqlx::Error::Database(d)) => {
            assert_eq!(d.code().as_deref(), Some(ACCES_REFUSE));
            // C'est bien l'**écriture** (dans le point de sauvegarde) qui est refusée.
            assert!(d.message().contains(table), "{}", d.message());
        }
        autre => panic!("le refus de droit doit être propagé, pas absorbé : {autre:?}"),
    };

    // Phase des propositions : une proposition à observer, première écriture refusée.
    let c = creer_cabinet(&env.admin, "Cabinet droit propositions").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    let e = ecriture_validee(&env, &c, &f, 1).await;
    proposition(&env, &c, &f, e, comptes().banque.as_str()).await;
    let mut tx = ouvrir_transaction(
        &lecture,
        ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur),
    )
    .await
    .unwrap();
    let r = api::base::regles::observer(
        &mut tx,
        api::base::regles::BornesObservation::default(),
        time::OffsetDateTime::now_utc(),
    )
    .await;
    refus(r.unwrap_err(), "correction");
    drop(tx);
    assert_eq!(compter(&env, &c, "observation_proposition").await, 0);

    // Phase des règles : trois corrections au-dessous du seuil, puis seuil atteint ; la première
    // écriture de la règle est refusée.
    let c = creer_cabinet(&env.admin, "Cabinet droit règles").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    seuil_du_dossier(&env, &c, 99).await;
    corrections(&env, &c, &f, 1, 3).await;
    surveiller(&env, &c).await;
    seuil_du_dossier(&env, &c, 3).await;
    let mut tx = ouvrir_transaction(
        &lecture,
        ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur),
    )
    .await
    .unwrap();
    let r = api::base::regles::observer(
        &mut tx,
        api::base::regles::BornesObservation::default(),
        time::OffsetDateTime::now_utc(),
    )
    .await;
    refus(r.unwrap_err(), "regle_imputation");
    drop(tx);
    assert_eq!(compter(&env, &c, "regle_imputation").await, 0);
    assert_eq!(
        compter(&env, &c, "correction_ecartee").await,
        0,
        "rien d'écarté à tort"
    );
}

#[tokio::test]
async fn une_erreur_de_donnee_de_la_phase_des_regles_ecarte_le_groupe_une_seule_fois() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet règle invalide").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    seuil_du_dossier(&env, &c, 99).await;
    corrections(&env, &c, &f, 1, 3).await;
    surveiller(&env, &c).await;
    // Les trois corrections portent désormais un compte final hors du plan : la version de la
    // règle viole la clé étrangère (23503), erreur de donnée propre au groupe.
    sqlx::query("UPDATE correction SET comptes_finaux = $2 WHERE dossier_id = $1")
        .bind(c.dossier.uuid())
        .bind(vec![format!("{}-ABSENT", comptes().base)])
        .execute(&env.admin)
        .await
        .unwrap();
    seuil_du_dossier(&env, &c, 3).await;
    // Une autre proposition, plus tard : l'observation continue après l'abandon.
    let e = ecriture_validee(&env, &c, &f, 10).await;
    proposition(&env, &c, &f, e, comptes().banque.as_str()).await;
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "regle_imputation").await, 0);
    assert_eq!(compter(&env, &c, "correction_ecartee").await, 3);
    assert_eq!(compter(&env, &c, "observation_proposition").await, 4);
    let audit = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
             AND contenu LIKE '%AbandonnerObservation%'",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .fetch_one(&env.admin)
        .await
        .unwrap()
    };
    assert_eq!(audit().await, 1, "une seule inscription pour le groupe");
    // Pas de réessai ni de nouvelle inscription aux passages suivants.
    surveiller(&env, &c).await;
    surveiller(&env, &c).await;
    assert_eq!(audit().await, 1);
    assert_eq!(compter(&env, &c, "correction_ecartee").await, 3);
}

#[tokio::test]
async fn des_corrections_sous_le_seuil_n_affament_pas_les_suivantes() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet famine").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    seuil_du_dossier(&env, &c, 5).await;
    // Quatre corrections d'une clé (compte final : caisse), sous le seuil de 5, plus anciennes ;
    // puis cinq d'une autre clé (compte final : base). Fenêtre de lecture : 5 corrections.
    for k in 1..=4 {
        let e = ecriture_validee_sur(&env, &c, &f, k, comptes().caisse.as_str()).await;
        proposition(&env, &c, &f, e, comptes().banque.as_str()).await;
    }
    for k in 5..=9 {
        let e = ecriture_validee_sur(&env, &c, &f, k, comptes().base.as_str()).await;
        proposition(&env, &c, &f, e, comptes().banque.as_str()).await;
    }
    let reglages = Reglages {
        observation: api::base::regles::BornesObservation {
            propositions: 100,
            corrections: 5,
        },
        ..Reglages::default()
    };
    let constat = constater(
        &env.application,
        &reglages,
        c.cabinet.uuid(),
        c.dossier.uuid(),
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    assert!(constat.is_some());
    let compte: String = sqlx::query_scalar(
        "SELECT v.compte_numero FROM regle_imputation r JOIN regle_imputation_version v \
         ON v.regle_id = r.id WHERE r.dossier_id = $1",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    assert_eq!(compte, comptes().base.as_str());
    // Ni règle répétée ni corrections relues pour la clé qui a déjà sa règle ouverte.
    corrections_de_plus(&env, &c, &f, 10, 3).await;
    surveiller(&env, &c).await;
    assert_eq!(compter(&env, &c, "regle_imputation").await, 1);
}

async fn corrections_de_plus(env: &Env, c: &CabinetTest, f: &Fixtures, depuis: i32, n: i32) {
    for k in depuis..depuis + n {
        let e = ecriture_validee_sur(env, c, f, k, comptes().base.as_str()).await;
        proposition(env, c, f, e, comptes().banque.as_str()).await;
    }
}

#[tokio::test]
async fn le_plafond_de_regles_du_dossier_vaut_aussi_pour_l_observation() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet plafond").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    for _ in 0..api::base::regles::REGLES_MAX {
        commun::regles_imputation::doter(
            &env.admin,
            c.cabinet,
            c.dossier,
            c.administrateur,
            f.tiers,
        )
        .await;
    }
    corrections(&env, &c, &f, 1, 3).await;
    surveiller(&env, &c).await;
    assert_eq!(
        compter(&env, &c, "correction").await,
        3,
        "corrections enregistrées"
    );
    assert_eq!(
        compter(&env, &c, "regle_imputation").await,
        api::base::regles::REGLES_MAX,
        "aucune règle proposée au-delà du plafond"
    );
}

// --- Activation (PR 11b) -----------------------------------------------------------------------

/// Règle apprise proposée : trois corrections validées par l'administrateur du cabinet de test,
/// vers le sous-compte fixe du dossier (un compte de mouvement : le compte de base des autres tests
/// est un compte de regroupement, que l'activation refuse).
async fn regle_proposee(env: &Env, c: &CabinetTest, f: &Fixtures) -> Uuid {
    let cible = commun::regles_imputation::compte_imputation();
    for k in 1..=3 {
        let e = ecriture_validee_sur(env, c, f, k, &cible).await;
        proposition(env, c, f, e, comptes().banque.as_str()).await;
    }
    surveiller(env, c).await;
    sqlx::query_scalar(
        "SELECT id FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap()
}

async fn etat_de(env: &Env, regle: Uuid) -> String {
    sqlx::query_scalar("SELECT etat FROM regle_imputation WHERE id = $1")
        .bind(regle)
        .fetch_one(&env.admin)
        .await
        .unwrap()
}

#[tokio::test]
async fn l_activation_est_un_acte_humain_et_separee_meme_en_sql() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet activation SQL").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    let regle = regle_proposee(&env, &c, &f).await;
    let activer = |par: Option<Uuid>| {
        let env = &env;
        let c = &c;
        async move {
            let mut tx = tx_tenant(env, c).await;
            let r = sqlx::query(
                "UPDATE regle_imputation SET etat = 'active', modifie_par = $2, modifie_le = now() \
                 WHERE id = $1",
            )
            .bind(regle)
            .bind(par)
            .execute(&mut *tx)
            .await;
            let _ = tx.rollback().await;
            r.map(|_| ())
        }
    };
    // Sans acteur humain : l'acteur système ne peut pas activer.
    assert_eq!(
        code_sql(&activer(None).await.unwrap_err()).as_deref(),
        Some(CONTRAINTE)
    );
    // L'auteur des corrections, séparation des tâches active (défaut du cabinet) : refusé.
    let e = activer(Some(c.administrateur.uuid())).await.unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE));
    assert!(e.to_string().contains("séparation des tâches"), "{e}");
    // Un autre humain : admis.
    activer(Some(c.collaborateur.uuid())).await.unwrap();
    // Séparation désactivée par le cabinet : l'auteur peut activer (le déclencheur relit le réglage).
    sqlx::query("UPDATE cabinet SET separation_taches = false WHERE id = $1")
        .bind(c.cabinet.uuid())
        .execute(&env.admin)
        .await
        .unwrap();
    activer(Some(c.administrateur.uuid())).await.unwrap();
    // La réactivation d'une règle suspendue exige aussi un humain.
    sqlx::query("UPDATE regle_imputation SET etat = 'active', modifie_par = $2 WHERE id = $1")
        .bind(regle)
        .bind(c.collaborateur.uuid())
        .execute(&env.admin)
        .await
        .unwrap();
    sqlx::query("UPDATE regle_imputation SET etat = 'suspendue', modifie_par = NULL WHERE id = $1")
        .bind(regle)
        .execute(&env.admin)
        .await
        .unwrap();
    assert_eq!(
        code_sql(&activer(None).await.unwrap_err()).as_deref(),
        Some(CONTRAINTE)
    );
    activer(Some(c.collaborateur.uuid())).await.unwrap();
}

#[tokio::test]
async fn une_regle_apprise_s_active_par_un_autre_que_l_auteur_des_corrections() {
    let b = banc().await;
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let chemin = format!("/{regle}/activation");
    // L'administrateur a fait les corrections (valideur des écritures) : séparation des tâches
    // active par défaut, Cedar refuse (403) ; la règle reste proposée et n'a aucun effet.
    let r = envoyer(
        &b.routeur,
        &format!("{}{chemin}", racine(&b)),
        Some(b.c.administrateur),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    assert_eq!(etat_de(&b.env, regle).await, "proposee");
    // Le collaborateur et l'auditeur n'ont pas l'action (§20).
    for u in [b.c.collaborateur, b.auditeur] {
        let r = envoyer(
            &b.routeur,
            &format!("{}{chemin}", racine(&b)),
            Some(u),
            "",
            None,
        )
        .await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN);
    }
    // Un corps ou un paramètre superflu est refusé, sans rien activer.
    let r = envoyer(
        &b.routeur,
        &format!("{}{chemin}?x=1", racine(&b)),
        Some(b.valideur),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(etat_de(&b.env, regle).await, "proposee");
    // Le valideur, qui n'est l'auteur d'aucune correction : activation, acte humain tracé.
    let r = poster(&b, &chemin, &json!({})).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(
        (v["etat"].as_str(), v["origine"].as_str()),
        (Some("active"), Some("apprise"))
    );
    assert_eq!(v["corrections"], 3);
    let (etat, par): (String, Option<Uuid>) =
        sqlx::query_as("SELECT etat, modifie_par FROM regle_imputation WHERE id = $1")
            .bind(regle)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), par), ("active", Some(b.valideur.uuid())));
    // Déjà active : 409, rien ne change.
    let encore = poster(&b, &chemin, &json!({})).await;
    assert_eq!(encore.statut, StatusCode::CONFLICT);
    assert_eq!(code(&encore), "regle_imputation_etat");
    // Audit chaîné : l'activation, avec l'acteur humain, sans critère ni mot-clé.
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE $3 ORDER BY rang",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(format!("%{regle}%etat%active%"))
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 1, "{entrees:?}");
    assert!(
        entrees[0].contains(&b.valideur.uuid().to_string()),
        "{}",
        entrees[0]
    );
    assert!(entrees[0].contains("ActiverRegleApprise"), "{}", entrees[0]);
    // Suspendue par le système, puis réactivée : humaine, et l'auteur des corrections reste exclu
    // tant que le cabinet maintient la séparation ; il la désactive : l'auteur peut réactiver.
    sqlx::query("UPDATE regle_imputation SET etat = 'suspendue', modifie_par = NULL WHERE id = $1")
        .bind(regle)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let r = envoyer(
        &b.routeur,
        &format!("{}{chemin}", racine(&b)),
        Some(b.c.administrateur),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    sqlx::query("UPDATE cabinet SET separation_taches = false WHERE id = $1")
        .bind(b.c.cabinet.uuid())
        .execute(&b.env.admin)
        .await
        .unwrap();
    let r = envoyer(
        &b.routeur,
        &format!("{}{chemin}", racine(&b)),
        Some(b.c.administrateur),
        "",
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(etat_de(&b.env, regle).await, "active");
}

#[tokio::test]
async fn le_compte_cible_est_reverifie_a_l_activation() {
    let b = banc().await;
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let chemin = format!("/{regle}/activation");
    let cible: String = sqlx::query_scalar(
        "SELECT compte_numero FROM regle_imputation_version WHERE regle_id = $1",
    )
    .bind(regle)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    // Le compte a été archivé depuis la proposition : refus 422, la règle reste proposée.
    sqlx::query("UPDATE compte SET actif = false WHERE dossier_id = $1 AND numero = $2")
        .bind(b.c.dossier.uuid())
        .bind(&cible)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let r = poster(&b, &chemin, &json!({})).await;
    assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    assert_eq!(code(&r), "validation_compte_inactif");
    assert_eq!(etat_de(&b.env, regle).await, "proposee");
    // Compte réactivé : l'activation aboutit.
    sqlx::query("UPDATE compte SET actif = true WHERE dossier_id = $1 AND numero = $2")
        .bind(b.c.dossier.uuid())
        .bind(&cible)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let r = poster(&b, &chemin, &json!({})).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

// --- Suspension automatique et alerte (PR 11b, spec §8.8) ---------------------------------------

/// Règle saisie (naît active) vers le compte d'imputation de test.
async fn regle_active(env: &Env, c: &CabinetTest) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_par, \
                                       cree_le, modifie_le) \
         VALUES ($1, $2, $3, 'saisie', 'active', 1, $4, now(), now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(id)
    .bind(c.administrateur.uuid())
    .execute(&env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO regle_imputation_version (cabinet_id, dossier_id, regle_id, version, mot_cle, \
             mode_mot_cle, compte_numero, cree_par, cree_le) \
         VALUES ($1, $2, $3, 1, 'loyer', 'contient', $4, $5, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(id)
    .bind(commun::regles_imputation::compte_imputation().as_str())
    .bind(c.administrateur.uuid())
    .execute(&env.admin)
    .await
    .unwrap();
    id
}

/// `n` applications de `regle` dont `corrigees` sont corrigées à la validation, à partir du rang
/// `depuis` ; les autres sont validées telles quelles.
async fn applications(
    env: &Env,
    c: &CabinetTest,
    f: &Fixtures,
    regle: Uuid,
    depuis: i32,
    (n, corrigees): (i32, i32),
) {
    let cible = commun::regles_imputation::compte_imputation();
    for k in depuis..depuis + n {
        let validee = if k - depuis < corrigees {
            comptes().banque.to_string()
        } else {
            cible.clone()
        };
        let e = ecriture_validee_sur(env, c, f, k, &validee).await;
        proposition_origine(
            env,
            c,
            f,
            e,
            &journal_de_saisie(),
            std::slice::from_ref(&cible),
            Some(regle),
        )
        .await;
    }
}

async fn parametre_suspension(env: &Env, c: &CabinetTest, colonne: &'static str, n: i32) {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id, modifie_par, modifie_le, {colonne}) \
         VALUES ($1, $2, $3, now(), $4) \
         ON CONFLICT (cabinet_id, dossier_id) DO UPDATE SET {colonne} = $4"
    )))
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(c.administrateur.uuid())
    .bind(n)
    .execute(&env.admin)
    .await
    .unwrap();
}

async fn alertes_de_suspension(env: &Env, c: &CabinetTest) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM tache WHERE sujet = 'regle_suspendue' AND dossier_cible = $1",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap()
}

#[tokio::test]
async fn une_regle_corrigee_au_dela_du_seuil_est_suspendue_auditee_et_alertee_une_fois() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "regle-suspension").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    // Évite la proposition d'une règle apprise à partir de ces corrections : seul l'effet de la
    // suspension est mesuré.
    seuil_du_dossier(&env, &c, 100).await;
    let regle = regle_active(&env, &c).await;
    // 2 corrigées sur 6 : 33 % > 20 % (seuil du paquet), échantillon de 5 atteint.
    applications(&env, &c, &f, regle, 1, (6, 2)).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, regle).await, "suspendue");
    let (par, le): (Option<Uuid>, time::OffsetDateTime) =
        sqlx::query_as("SELECT modifie_par, modifie_le FROM regle_imputation WHERE id = $1")
            .bind(regle)
            .fetch_one(&env.admin)
            .await
            .unwrap();
    assert!(par.is_none(), "acteur système : jamais un humain");
    assert!(le > time::OffsetDateTime::now_utc() - time::Duration::minutes(5));
    assert_eq!(alertes_de_suspension(&env, &c).await, 1);
    // Audit chaîné : acteur système, nombres seulement.
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE '%SuspendreRegleApprise%'",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_all(&env.admin)
    .await
    .unwrap();
    assert_eq!(audit.len(), 1);
    assert!(audit[0].contains("acteur=systeme"), "{}", audit[0]);
    assert!(audit[0].contains(&regle.to_string()), "{}", audit[0]);
    assert!(!audit[0].contains("loyer"), "aucun critère dans l'audit");
    // Un autre passage ne suspend ni n'alerte de nouveau.
    surveiller(&env, &c).await;
    assert_eq!(alertes_de_suspension(&env, &c).await, 1);
    // La règle suspendue n'est plus lue pour l'application.
    let ia = pool_sous_role(ROLE_IA).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM regle_imputation WHERE etat = 'active'")
        .fetch_one(&ia)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn le_seuil_strict_l_echantillon_minimal_et_la_surcharge_du_dossier_sont_respectes() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "regle-seuil").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    seuil_du_dossier(&env, &c, 100).await;
    // Échantillon insuffisant (4 < 5) : toutes corrigées, mais la règle reste active.
    let petite = regle_active(&env, &c).await;
    applications(&env, &c, &f, petite, 1, (4, 4)).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, petite).await, "active", "échantillon minimal");
    // Exactement 20 % (1 sur 5) : « plus de 20 % » est strict.
    sqlx::query("UPDATE regle_imputation SET etat = 'archivee' WHERE id = $1")
        .bind(petite)
        .execute(&env.admin)
        .await
        .unwrap();
    let pile = regle_active(&env, &c).await;
    applications(&env, &c, &f, pile, 10, (5, 1)).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, pile).await, "active", "20 % exactement");
    // Le seuil du dossier (50 %) prime sur celui du paquet : 2 sur 6 (33 %) ne suspend pas.
    parametre_suspension(&env, &c, "regle_seuil_suspension", 50).await;
    applications(&env, &c, &f, pile, 20, (6, 2)).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, pile).await, "active", "seuil du dossier");
    // Remis à 10 % : 3 corrigées sur 11 ; la règle est suspendue.
    parametre_suspension(&env, &c, "regle_seuil_suspension", 10).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, pile).await, "suspendue");
    assert_eq!(alertes_de_suspension(&env, &c).await, 1);
}

#[tokio::test]
async fn apres_une_reactivation_les_anciennes_corrections_ne_comptent_plus() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "regle-reprise").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    seuil_du_dossier(&env, &c, 100).await;
    let regle = regle_active(&env, &c).await;
    applications(&env, &c, &f, regle, 1, (6, 3)).await;
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, regle).await, "suspendue");
    // Réactivation humaine (un autre que l'administrateur auteur de la règle saisie).
    sqlx::query(
        "UPDATE regle_imputation SET etat = 'active', modifie_par = $2, \
         modifie_le = now() + interval '1 minute' WHERE id = $1",
    )
    .bind(regle)
    .bind(c.collaborateur.uuid())
    .execute(&env.admin)
    .await
    .unwrap();
    surveiller(&env, &c).await;
    assert_eq!(etat_de(&env, regle).await, "active", "repart à zéro");
}

// --- Rejet d'une règle apprise proposée (L4, PR 17-1 ; ADR 0041, amendement de la PR 17-1) -------

async fn rejeter(
    b: &Banc,
    regle: Uuid,
    utilisateur: api::base::IdUtilisateur,
    corps: &str,
) -> Reponse {
    envoyer(
        &b.routeur,
        &format!("{}/{regle}/rejet", racine(b)),
        Some(utilisateur),
        corps,
        None,
    )
    .await
}

/// `n` propositions corrigées vers le compte d'imputation des règles de test (le même effet que
/// [`regle_proposee`]) à partir du rang `depuis`.
async fn corrections_vers_la_cible(env: &Env, c: &CabinetTest, f: &Fixtures, depuis: i32, n: i32) {
    let cible = commun::regles_imputation::compte_imputation();
    for k in depuis..depuis + n {
        let e = ecriture_validee_sur(env, c, f, k, &cible).await;
        proposition(env, c, f, e, comptes().banque.as_str()).await;
    }
}

async fn rejets(env: &Env, regle: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM regle_imputation_rejet WHERE regle_id = $1")
        .bind(regle)
        .fetch_one(&env.admin)
        .await
        .unwrap()
}

/// Le scénario complet du rejet, pour un banc (pays) donné.
async fn scenario_du_rejet(b: &Banc) {
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let motif = "Mot-clé trop large pour ce fournisseur";
    let corps = json!({"version": 1, "motif": motif}).to_string();
    let avant = (
        compter(&b.env, &b.c, "proposition_ia").await,
        compter(&b.env, &b.c, "correction").await,
        compter(&b.env, &b.c, "regle_imputation_correction").await,
    );
    // Cedar : le collaborateur et l'auditeur n'ont pas l'action (403) ; rien ne change.
    for u in [b.c.collaborateur, b.auditeur] {
        let r = rejeter(b, regle, u, &corps).await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    }
    // Règle inconnue, ou d'un autre cabinet : le même 404, avant toute lecture du corps.
    let autre = creer_cabinet(&b.env.admin, "Cabinet du rejet voisin").await;
    commun::referentiel::doter(
        &b.env.application,
        autre.cabinet,
        autre.dossier,
        autre.administrateur,
    )
    .await;
    let voisine =
        commun::regles_imputation::proposee(&b.env.admin, autre.cabinet, autre.dossier).await;
    for inconnue in [Uuid::new_v4(), voisine] {
        for c in [corps.as_str(), "pas du json"] {
            let r = rejeter(b, inconnue, b.valideur, c).await;
            assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
        }
    }
    assert_eq!(etat_de(&b.env, voisine).await, "proposee");
    // Corps invalides : 400, rien n'est écrit (motif absent, vide, blanc, de contrôle ou de format,
    // trop long ; version absente ; champ superflu ; paramètre superflu).
    let trop_long = "é".repeat(501);
    for invalide in [
        String::new(),
        "{}".to_owned(),
        json!({"version": 1}).to_string(),
        json!({"motif": "x"}).to_string(),
        json!({"version": 1, "motif": ""}).to_string(),
        json!({"version": 1, "motif": "   "}).to_string(),
        json!({"version": 1, "motif": "a\nb"}).to_string(),
        json!({"version": 1, "motif": "a\u{202e}b"}).to_string(),
        json!({"version": 1, "motif": trop_long}).to_string(),
        json!({"version": "1", "motif": "x"}).to_string(),
        json!({"version": 1, "motif": "x", "etat": "active"}).to_string(),
    ] {
        let r = rejeter(b, regle, b.valideur, &invalide).await;
        assert_eq!(
            r.statut,
            StatusCode::BAD_REQUEST,
            "{invalide} : {}",
            r.texte()
        );
    }
    let r = envoyer(
        &b.routeur,
        &format!("{}/{regle}/rejet?x=1", racine(b)),
        Some(b.valideur),
        &corps,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::BAD_REQUEST);
    assert_eq!(etat_de(&b.env, regle).await, "proposee");
    assert_eq!(rejets(&b.env, regle).await, 0);
    // Verrou optimiste : la version vue n'est plus la courante.
    let r = rejeter(
        b,
        regle,
        b.valideur,
        &json!({"version": 2, "motif": motif}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "regle_imputation_perimee");
    assert_eq!(etat_de(&b.env, regle).await, "proposee");

    // L'administrateur, auteur des corrections d'origine, peut rejeter (la séparation des tâches ne
    // vaut que pour l'activation : rejeter ne donne aucun effet à la règle).
    let r = rejeter(b, regle, b.c.administrateur, &corps).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    let v = r.json();
    assert_eq!(
        (
            v["etat"].as_str(),
            v["origine"].as_str(),
            v["deja_rejetee"].as_bool()
        ),
        (Some("rejetee"), Some("apprise"), Some(false))
    );
    assert_eq!(v["motif"], motif);
    assert_eq!(v["corrections"], 3);
    let (etat, par): (String, Option<Uuid>) =
        sqlx::query_as("SELECT etat, modifie_par FROM regle_imputation WHERE id = $1")
            .bind(regle)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(
        (etat.as_str(), par),
        ("rejetee", Some(b.c.administrateur.uuid()))
    );
    let (version, texte, auteur): (i32, String, Uuid) = sqlx::query_as(
        "SELECT version, motif, rejete_par FROM regle_imputation_rejet WHERE regle_id = $1",
    )
    .bind(regle)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        (version, texte.as_str(), auteur),
        (1, motif, b.c.administrateur.uuid())
    );
    // Ajout seul : ni la proposition de l'IA, ni les corrections, ni leurs liens ne sont touchés.
    assert_eq!(
        avant,
        (
            compter(&b.env, &b.c, "proposition_ia").await,
            compter(&b.env, &b.c, "correction").await,
            compter(&b.env, &b.c, "regle_imputation_correction").await,
        )
    );
    // Audit chaîné : l'action, l'acteur humain, l'état ; jamais le motif ni le critère.
    let entrees: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
         AND contenu LIKE $3 ORDER BY rang",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(format!("%{regle}%rejetee%"))
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(entrees.len(), 1, "{entrees:?}");
    assert!(entrees[0].contains("RejeterRegleApprise"), "{}", entrees[0]);
    assert!(
        entrees[0].contains(&b.c.administrateur.uuid().to_string()),
        "{}",
        entrees[0]
    );
    commun::audit_valeurs::verifier_sans_valeur_metier(&entrees[0], &[motif, "loyer"], &[]);

    // Idempotence : même motif, la réponse initiale (rien d'écrit, une trace de rejeu) ; autre
    // motif ou autre acteur autorisé avec le même motif : voir ci-dessous.
    let r = rejeter(b, regle, b.valideur, &corps).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["deja_rejetee"], true);
    assert_eq!(
        r.json()["rejete_par"],
        b.c.administrateur.uuid().to_string()
    );
    assert_eq!(rejets(&b.env, regle).await, 1);
    let r = rejeter(
        b,
        regle,
        b.valideur,
        &json!({"version": 1, "motif": "Autre"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "regle_imputation_etat");
    // Une règle rejetée est définitive : ni activation ni désactivation (409).
    for chemin in ["activation", "desactivation"] {
        let r = poster(b, &format!("/{regle}/{chemin}"), &json!({})).await;
        assert_eq!(r.statut, StatusCode::CONFLICT, "{chemin}");
        assert_eq!(code(&r), "regle_imputation_etat");
    }
    assert_eq!(etat_de(&b.env, regle).await, "rejetee");
    // Une règle qui n'est pas proposée (active, saisie) ne se rejette pas : 409.
    let active = regle_active(&b.env, &b.c).await;
    let r = rejeter(b, active, b.valideur, &corps).await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(code(&r), "regle_imputation_etat");
}

#[tokio::test]
async fn le_rejet_d_une_regle_proposee_est_humain_trace_et_idempotent_au_senegal() {
    scenario_du_rejet(&banc().await).await;
}

#[tokio::test]
async fn le_rejet_d_une_regle_proposee_est_humain_trace_et_idempotent_dans_un_autre_pays() {
    use commun::paquets_de_test::registre_cm;
    let annee = time::OffsetDateTime::now_utc().year();
    let registre = registre_cm(&[(
        "2024.1",
        time::Date::from_calendar_date(annee - 1, time::Month::January, 1).unwrap(),
        "15",
    )]);
    scenario_du_rejet(&commun::banc::banc_avec_registre(registre).await).await;
}

/// Règles du dossier comptées dans le plafond, par la vraie fonction de l'application.
async fn comptees_au_plafond(env: &Env, c: &CabinetTest) -> i64 {
    let mut tx = ouvrir_transaction(
        &env.application,
        ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur),
    )
    .await
    .unwrap();
    let n = api::base::regles::nombre_de_regles(&mut tx).await.unwrap();
    tx.annuler().await.unwrap();
    n
}

async fn proposees(env: &Env, c: &CabinetTest) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap()
}

#[tokio::test]
async fn une_regle_rejetee_n_est_reproposee_qu_avec_de_nouvelles_corrections() {
    let b = banc().await;
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    // Tant qu'elle est proposée, la même clé n'est pas re-proposée, même avec de nouvelles
    // corrections identiques (règle ouvrante de même effet : décision de la PR 11b).
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 4, 3).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(compter(&b.env, &b.c, "regle_imputation").await, 1);
    let r = rejeter(
        &b,
        regle,
        b.valideur,
        &json!({"version": 1, "motif": "Imputation de ce tiers à revoir"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Les corrections accumulées pendant que la règle était proposée (4 à 6), comme celles d'origine
    // (1 à 3, liées à la règle rejetée), sont antérieures au rejet : **aucune** re-proposition.
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 0);
    assert_eq!(compter(&b.env, &b.c, "regle_imputation").await, 1);
    // Après le rejet : moins que le seuil (3) de corrections nouvelles ne propose rien…
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 7, 2).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 0);
    // … et le seuil atteint par des corrections **postérieures au rejet** propose une nouvelle règle
    // (une règle rejetée n'est pas rebloquée à vie : le contexte change).
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 9, 1).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 1);
    let nouvelle: Uuid = sqlx::query_scalar(
        "SELECT id FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_ne!(nouvelle, regle);
    let liees = |r: Uuid| {
        let admin = b.env.admin.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM regle_imputation_correction WHERE regle_id = $1",
            )
            .bind(r)
            .fetch_one(&admin)
            .await
            .unwrap()
        }
    };
    assert_eq!(
        liees(regle).await,
        3,
        "les corrections d'origine restent liées à la rejetée"
    );
    assert_eq!(
        liees(nouvelle).await,
        3,
        "la nouvelle règle n'a que des corrections postérieures"
    );
    // Une seconde fois : rejetée, elle n'est de nouveau reproposée qu'avec de nouvelles corrections.
    let r = rejeter(
        &b,
        nouvelle,
        b.valideur,
        &json!({"version": 1, "motif": "Toujours à revoir"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 0);
}

#[tokio::test]
async fn une_regle_rejetee_ne_compte_pas_dans_le_plafond_de_regles() {
    let b = banc().await;
    // 499 règles saisies actives + une règle rejetée = 500 lignes, 499 comptées.
    for _ in 1..api::base::regles::REGLES_MAX {
        commun::regles_imputation::doter(
            &b.env.admin,
            b.c.cabinet,
            b.c.dossier,
            b.c.administrateur,
            b.f.tiers,
        )
        .await;
    }
    let rejetee = commun::regles_imputation::proposee(&b.env.admin, b.c.cabinet, b.c.dossier).await;
    let r = rejeter(
        &b,
        rejetee,
        b.valideur,
        &json!({"version": 1, "motif": "Rejetée pour le plafond"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(
        compter(&b.env, &b.c, "regle_imputation").await,
        api::base::regles::REGLES_MAX
    );
    assert_eq!(
        comptees_au_plafond(&b.env, &b.c).await,
        api::base::regles::REGLES_MAX - 1
    );
    // 499 comptées : la saisie suivante est acceptée ; au plafond (500 comptées) : refus.
    let corps: Value = serde_json::from_str(commun::regles_imputation::corps(
        api::serveur::routes::regles_imputation::Cas::Creer,
    ))
    .unwrap();
    let r = poster(&b, "", &corps).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    assert_eq!(
        comptees_au_plafond(&b.env, &b.c).await,
        api::base::regles::REGLES_MAX
    );
    let r = poster(&b, "", &corps).await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(code(&r), "regles_imputation_max");

    // L'observation obéit au même décompte : 499 comptées + une rejetée, elle propose une règle ;
    // au plafond elle n'en propose plus.
    let c = creer_cabinet(&b.env.admin, "Cabinet plafond hors rejetées").await;
    let f = commun::referentiel::doter(&b.env.application, c.cabinet, c.dossier, c.administrateur)
        .await;
    for _ in 1..api::base::regles::REGLES_MAX {
        commun::regles_imputation::doter(
            &b.env.admin,
            c.cabinet,
            c.dossier,
            c.administrateur,
            f.tiers,
        )
        .await;
    }
    let vieille = commun::regles_imputation::proposee(&b.env.admin, c.cabinet, c.dossier).await;
    rejeter_en_sql(&b.env, &c, vieille).await;
    assert_eq!(
        comptees_au_plafond(&b.env, &c).await,
        api::base::regles::REGLES_MAX - 1
    );
    corrections(&b.env, &c, &f, 1, 3).await;
    surveiller(&b.env, &c).await;
    assert_eq!(
        proposees(&b.env, &c).await,
        1,
        "une place au plafond hors rejetées"
    );
    // Au plafond (500 comptées) : trois corrections d'une AUTRE clé (autre compte d'imputation que la
    // règle ouverte, donc éligibles) ne proposent rien : seule la limite de 500 explique le refus.
    corrections_vers_la_cible(&b.env, &c, &f, 4, 3).await;
    surveiller(&b.env, &c).await;
    assert_eq!(
        comptees_au_plafond(&b.env, &c).await,
        api::base::regles::REGLES_MAX
    );
    assert_eq!(proposees(&b.env, &c).await, 1, "refusée au plafond");
    assert_eq!(
        compter(&b.env, &c, "regle_imputation").await,
        api::base::regles::REGLES_MAX + 1
    );
    // Preuve : une place libérée (la règle proposée est rejetée), le même groupe de corrections,
    // inchangé, est proposé au passage suivant.
    let ouverte: Uuid = sqlx::query_scalar(
        "SELECT id FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    rejeter_en_sql(&b.env, &c, ouverte).await;
    assert_eq!(
        comptees_au_plafond(&b.env, &c).await,
        api::base::regles::REGLES_MAX - 1
    );
    surveiller(&b.env, &c).await;
    assert_eq!(
        proposees(&b.env, &c).await,
        1,
        "proposée une fois la place libérée"
    );
    assert_eq!(
        comptees_au_plafond(&b.env, &c).await,
        api::base::regles::REGLES_MAX
    );
}

/// Second tiers du dossier de test (même collectif que le tiers fixe).
async fn second_tiers(env: &Env, c: &CabinetTest) -> Uuid {
    let id = Uuid::new_v4();
    let mut tx = ouvrir_transaction(
        &env.application,
        ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur),
    )
    .await
    .unwrap();
    api::base::tiers::creer(
        &mut tx,
        &api::base::tiers::NouveauTiers {
            id,
            code: None,
            nom: compta_core::TexteCourt::parse("Second tiers").unwrap(),
            genre: api::base::referentiel::TypeTiers::Client,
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

/// Règles `proposee` du dossier de même effet que celles des tests (sous-compte fixe).
async fn liees_a(env: &Env, regle: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM regle_imputation_correction WHERE regle_id = $1")
        .bind(regle)
        .fetch_one(&env.admin)
        .await
        .unwrap()
}

async fn proposee_unique(env: &Env, c: &CabinetTest) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap()
}

/// Pause plus longue que la résolution des horloges comparées (base et application).
async fn pause() {
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
}

#[tokio::test]
async fn une_correction_validee_avant_le_rejet_mais_observee_apres_ne_compte_pas() {
    let b = banc().await;
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    // Trois écritures validées (et corrigées) AVANT le rejet, que la surveillance n'observe qu'APRÈS :
    // leur observation (`correction.cree_le`) est postérieure au rejet, leur validation non.
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 4, 3).await;
    pause().await;
    let r = rejeter(
        &b,
        regle,
        b.valideur,
        &json!({"version": 1, "motif": "Imputation de ce tiers à revoir"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    pause().await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(compter(&b.env, &b.c, "correction").await, 6, "observées");
    assert_eq!(
        proposees(&b.env, &b.c).await,
        0,
        "validées avant le rejet : exclues, bien qu'observées après"
    );
    // Trois écritures validées et observées après le rejet : elles comptent seules.
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 7, 3).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 1);
    assert_eq!(
        liees_a(&b.env, proposee_unique(&b.env, &b.c).await).await,
        3
    );
}

#[tokio::test]
async fn un_second_rejet_est_compare_au_dernier_rejet_et_non_au_premier() {
    let b = banc().await;
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let motif = json!({"version": 1, "motif": "À revoir"}).to_string();
    let r = rejeter(&b, regle, b.valideur, &motif).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    pause().await;
    // Seconde proposition, fondée sur trois corrections postérieures au premier rejet.
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 4, 3).await;
    surveiller(&b.env, &b.c).await;
    let seconde = proposee_unique(&b.env, &b.c).await;
    assert_ne!(seconde, regle);
    // Entre la seconde proposition et le second rejet : trois corrections de même clé, observées et
    // validées APRÈS le premier rejet mais AVANT le second (elles n'en fondent pas : règle ouverte).
    pause().await;
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 7, 3).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 1);
    pause().await;
    let r = rejeter(&b, seconde, b.valideur, &motif).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    pause().await;
    // Comparées au premier rejet elles suffiraient à proposer une troisième règle ; comparées au
    // dernier, aucune : le dernier rejet prime.
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 0);
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 10, 3).await;
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 1);
    assert_eq!(
        liees_a(&b.env, proposee_unique(&b.env, &b.c).await).await,
        3
    );
}

#[tokio::test]
async fn un_rejet_ne_bloque_que_sa_cle_et_son_effet() {
    let b = banc().await;
    // Règle rejetée : tiers X, compte A (le sous-compte fixe).
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let y = second_tiers(&b.env, &b.c).await;
    let fy = Fixtures { tiers: y, ..b.f };
    // Avant le rejet, sans observation : (X, B) et (Y, A), trois corrections chacune.
    corrections(&b.env, &b.c, &b.f, 4, 3).await;
    corrections_vers_la_cible(&b.env, &b.c, &fy, 7, 3).await;
    pause().await;
    let r = rejeter(
        &b,
        regle,
        b.valideur,
        &json!({"version": 1, "motif": "Imputation de ce tiers à revoir"}).to_string(),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    pause().await;
    // Observées après le rejet, validées avant : une autre clé (autre compte, autre tiers) n'est pas
    // concernée par le rejet de (X, A) ; les deux groupes sont proposés.
    surveiller(&b.env, &b.c).await;
    assert_eq!(proposees(&b.env, &b.c).await, 2);
}

/// Rejette `regle` comme le fait la route : rôle applicatif, utilisateur authentifié, trace puis état.
async fn rejeter_en_sql(env: &Env, c: &CabinetTest, regle: Uuid) {
    let humain = c.administrateur.uuid();
    let mut tx = tx_utilisateur(env, c, humain).await;
    inserer_rejet(&mut tx, c, regle, "Rejet de test", humain)
        .await
        .unwrap();
    sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(humain)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn deux_rejets_simultanes_et_un_rejet_contre_une_activation_se_serialisent() {
    let b = banc().await;
    // Deux rejets de même motif : un seul écrit, le second rejoue.
    let regle = regle_proposee(&b.env, &b.c, &b.f).await;
    let corps = json!({"version": 1, "motif": "Doublon d'une règle saisie"}).to_string();
    let (x, y) = tokio::join!(
        rejeter(&b, regle, b.valideur, &corps),
        rejeter(&b, regle, b.c.administrateur, &corps)
    );
    assert_eq!((x.statut, y.statut), (StatusCode::OK, StatusCode::OK));
    let rejeux = [x.json(), y.json()]
        .iter()
        .filter(|v| v["deja_rejetee"] == true)
        .count();
    assert_eq!(rejeux, 1);
    assert_eq!(rejets(&b.env, regle).await, 1);
    assert_eq!(etat_de(&b.env, regle).await, "rejetee");

    // Rejet contre activation (le valideur, qui n'est l'auteur d'aucune correction) : la première
    // règle est rejetée, de nouvelles corrections en proposent une autre. Une seule transition
    // aboutit, l'autre reçoit 409 ; jamais une règle à la fois active et rejetée.
    corrections_vers_la_cible(&b.env, &b.c, &b.f, 4, 3).await;
    surveiller(&b.env, &b.c).await;
    let regle = sqlx::query_scalar(
        "SELECT id FROM regle_imputation WHERE dossier_id = $1 AND etat = 'proposee'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    let corps = json!({"version": 1, "motif": "Concurrent"}).to_string();
    let chemin = format!("/{regle}/activation");
    let vide = json!({});
    let (rejet, activation) = tokio::join!(
        rejeter(&b, regle, b.valideur, &corps),
        poster(&b, &chemin, &vide)
    );
    match etat_de(&b.env, regle).await.as_str() {
        "rejetee" => {
            assert_eq!(rejet.statut, StatusCode::OK, "{}", rejet.texte());
            assert_eq!(
                activation.statut,
                StatusCode::CONFLICT,
                "{}",
                activation.texte()
            );
            assert_eq!(rejets(&b.env, regle).await, 1);
        }
        "active" => {
            assert_eq!(activation.statut, StatusCode::OK, "{}", activation.texte());
            assert_eq!(rejet.statut, StatusCode::CONFLICT, "{}", rejet.texte());
            assert_eq!(rejets(&b.env, regle).await, 0);
        }
        autre => panic!("état inattendu : {autre}"),
    }
}

/// Transaction du rôle applicatif au contexte du cabinet, du dossier **et de l'utilisateur
/// authentifié** (ce que pose le pipeline).
async fn tx_utilisateur(
    env: &Env,
    c: &CabinetTest,
    utilisateur: Uuid,
) -> Transaction<'static, Postgres> {
    let mut tx = tx_tenant(env, c).await;
    sqlx::query("SELECT set_config('sigma.utilisateur', $1, true)")
        .bind(utilisateur.to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

async fn inserer_rejet(
    tx: &mut Transaction<'static, Postgres>,
    c: &CabinetTest,
    regle: Uuid,
    motif: &str,
    par: Uuid,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO regle_imputation_rejet (cabinet_id, dossier_id, regle_id, version, motif, \
         rejete_par, rejete_le) VALUES ($1, $2, $3, 1, $4, $5, '2026-01-01T00:00:00Z')",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(regle)
    .bind(motif)
    .bind(par)
    .execute(&mut **tx)
    .await
}

const PASSER_A_REJETEE: &str = "UPDATE regle_imputation SET etat = 'rejetee', modifie_par = $2, \
     modifie_le = '2026-01-01T00:00:00Z' WHERE id = $1";

#[tokio::test]
async fn la_base_reserve_l_etat_rejetee_au_role_applicatif_avec_sa_trace() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet garde du rejet").await;
    commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    let regle = commun::regles_imputation::proposee(&env.admin, c.cabinet, c.dossier).await;
    let humain = c.administrateur.uuid();

    // Règle absolue 6 : ni l'IA ni le superutilisateur (tout rôle autre que `sigma_application`)
    // ne passent une règle à `rejetee` ni n'écrivent un rejet : 42501, jamais absorbé.
    let ia = pool_sous_role(ROLE_IA).await;
    let e = sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(humain)
        .execute(&ia)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{e}");
    let e = sqlx::query(
        "INSERT INTO regle_imputation_rejet (cabinet_id, dossier_id, regle_id, version, motif, \
         rejete_par, rejete_le) VALUES ($1, $2, $3, 1, 'Rejet', $4, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(regle)
    .bind(humain)
    .execute(&ia)
    .await
    .unwrap_err();
    assert_eq!(
        code_sql(&e).as_deref(),
        Some(ACCES_REFUSE),
        "INSERT de sigma_ia : {e}"
    );
    let e = sqlx::query("SELECT count(*) FROM regle_imputation_rejet")
        .fetch_one(&ia)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{e}");
    let e = sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(humain)
        .execute(&env.admin)
        .await
        .unwrap_err();
    assert_eq!(
        code_sql(&e).as_deref(),
        Some(ACCES_REFUSE),
        "superutilisateur : {e}"
    );
    let e = sqlx::query(
        "INSERT INTO regle_imputation_rejet (cabinet_id, dossier_id, regle_id, version, motif, \
         rejete_par, rejete_le) VALUES ($1, $2, $3, 1, 'Rejet', $4, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(regle)
    .bind(humain)
    .execute(&env.admin)
    .await
    .unwrap_err();
    assert_eq!(
        code_sql(&e).as_deref(),
        Some(ACCES_REFUSE),
        "superutilisateur : {e}"
    );
    assert_eq!(etat_de(&env, regle).await, "proposee");

    // Rôle applicatif sans trace : refusé (23514).
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    let e = sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(humain)
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let _ = tx.rollback().await;
    // Trace d'un autre auteur que l'utilisateur authentifié, ou sans utilisateur : refusée.
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    let e = inserer_rejet(&mut tx, &c, regle, "Rejet", c.collaborateur.uuid())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let _ = tx.rollback().await;
    let mut tx = tx_tenant(&env, &c).await;
    let e = inserer_rejet(&mut tx, &c, regle, "Rejet", humain)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let _ = tx.rollback().await;
    // Motifs hors bornes : la contrainte du motif refuse (vide, blanc, contrôle, trop long).
    for motif in [
        String::new(),
        "  ".to_owned(),
        "a\nb".to_owned(),
        "a".repeat(1001),
    ] {
        let mut tx = tx_utilisateur(&env, &c, humain).await;
        let e = inserer_rejet(&mut tx, &c, regle, &motif, humain)
            .await
            .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{motif:?} : {e}");
        assert_eq!(
            e.as_database_error().and_then(|d| d.constraint()),
            Some("regle_imputation_rejet_motif_check")
        );
        let _ = tx.rollback().await;
    }
    // Trace sans passage à `rejetee` : la transaction ne se valide pas (déclencheur différé), pas de
    // trace orpheline qui interdirait le vrai rejet.
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    inserer_rejet(&mut tx, &c, regle, "Rejet", humain)
        .await
        .unwrap();
    let e = tx.commit().await.unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    assert_eq!(rejets(&env, regle).await, 0);
    // Trace puis état d'un autre auteur ou d'un autre instant : refusé.
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    inserer_rejet(&mut tx, &c, regle, "Rejet", humain)
        .await
        .unwrap();
    let e = sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(c.collaborateur.uuid())
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let _ = tx.rollback().await;

    // Le seul passage admis : rôle applicatif, trace puis état, même auteur et même instant.
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    inserer_rejet(&mut tx, &c, regle, "Rejet", humain)
        .await
        .unwrap();
    sqlx::query(PASSER_A_REJETEE)
        .bind(regle)
        .bind(humain)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(etat_de(&env, regle).await, "rejetee");
    // Définitif : plus aucune mise à jour de la règle, ni nouvelle trace ; ajout seul de la trace.
    for sql in [
        "UPDATE regle_imputation SET etat = 'active', modifie_par = $2, modifie_le = now() WHERE id = $1",
        "UPDATE regle_imputation SET etat = 'archivee', modifie_par = $2, modifie_le = now() WHERE id = $1",
        "UPDATE regle_imputation SET modifie_par = $2, modifie_le = now() WHERE id = $1",
    ] {
        let mut tx = tx_utilisateur(&env, &c, humain).await;
        let e = sqlx::query(sql)
            .bind(regle)
            .bind(c.collaborateur.uuid())
            .execute(&mut *tx)
            .await
            .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{sql} : {e}");
        let _ = tx.rollback().await;
    }
    for sql in [
        "UPDATE regle_imputation_rejet SET motif = 'autre'",
        "DELETE FROM regle_imputation_rejet",
    ] {
        let mut tx = tx_utilisateur(&env, &c, humain).await;
        let e = sqlx::query(sql).execute(&mut *tx).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(ACCES_REFUSE), "{sql} : {e}");
        let _ = tx.rollback().await;
    }
    // Une règle saisie ou active ne se rejette pas, même avec une trace : refusé (23514).
    let active = regle_active(&env, &c).await;
    let mut tx = tx_utilisateur(&env, &c, humain).await;
    let e = inserer_rejet(&mut tx, &c, active, "Rejet", humain)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let _ = tx.rollback().await;
    // RLS : le rejet d'un cabinet est invisible d'un autre.
    let autre = creer_cabinet(&env.admin, "Cabinet voisin du rejet").await;
    let mut tx = tx_utilisateur(&env, &autre, autre.administrateur.uuid()).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM regle_imputation_rejet")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let _ = tx.rollback().await;
}
