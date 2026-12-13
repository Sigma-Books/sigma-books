//! Acteur IA côté base (L4, PR 5 ; ADR 0037 points 2, 4 et 5 ; règle absolue 6) : le rôle
//! `sigma_ia` écrit des propositions en ajout seul et n'a aucun droit sur le comptable ; les
//! utilisateurs techniques ne sont pas des comptes ; les colonnes du brouillon (`origine`,
//! `confiance`, `alertes`) tiennent leurs contraintes.
//!
//! `sigma_ia` est pris par `SET ROLE` depuis le super-utilisateur de test (seuls ses droits et la
//! RLS s'appliquent alors). Le test de connexion réelle exige `SIGMA_TEST_IA_URL`.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use api::base::ReglagesPool;
use api::base::acteur_ia::{
    FonctionTechnique, ouvrir_pool_ia, utilisateur_technique, verifier_role_ia,
};
use commun::{ROLE_IA, code_sql, creer_cabinet, env, pool_sous_role, variable};
use sqlx::postgres::PgPool;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

const ACCES_REFUSE: &str = "42501";
const CONTRAINTE: &str = "23514";

/// Transaction au contexte de tenant (cabinet et dossier), comme `ouvrir_transaction`.
async fn tx_tenant(pool: &PgPool, cabinet: Uuid, dossier: Uuid) -> Transaction<'static, Postgres> {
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

struct Monde {
    cabinet: Uuid,
    dossier: Uuid,
    journal: Uuid,
    compte: String,
    tiers: Uuid,
    humain: Uuid,
    ia: Uuid,
}

async fn monde(env: &commun::Env) -> Monde {
    let c = creer_cabinet(&env.admin, "Cabinet IA").await;
    let f =
        commun::referentiel::doter(&env.application, c.cabinet, c.dossier, c.administrateur).await;
    let ia = utilisateur_technique(&env.application, FonctionTechnique::Ia)
        .await
        .unwrap()
        .expect("utilisateur technique ia");
    let compte: String = sqlx::query_scalar(
        "SELECT numero FROM compte WHERE cabinet_id = $1 AND dossier_id = $2 ORDER BY numero LIMIT 1",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .fetch_one(&env.admin)
    .await
    .unwrap();
    Monde {
        cabinet: c.cabinet.uuid(),
        dossier: c.dossier.uuid(),
        journal: f.journal,
        compte,
        tiers: f.tiers,
        humain: c.administrateur.uuid(),
        ia: ia.uuid(),
    }
}

/// Insère un brouillon sous `pool`, avec l'origine et les créateurs donnés.
async fn inserer_brouillon(
    tx: &mut Transaction<'static, Postgres>,
    m: &Monde,
    id: Uuid,
    origine: &str,
    cree_par: Uuid,
    confiance: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, libelle, \
                                cree_par, cree_le, modifie_par, modifie_le, devise_tenue, \
                                decimales_tenue, origine, confiance, confiance_raisons, alertes) \
         VALUES ($1, $2, $3, $4, current_date, 'Facture proposée', $5, now(), $5, now(), 'XOF', 0, \
                 $6, $7, CASE WHEN $7::text IS NULL THEN '{}' ELSE ARRAY['tiers_connu'] END, \
                 CASE WHEN $6 = 'ia' THEN ARRAY['tiers_nouveau'] ELSE '{}' END)",
    )
    .bind(m.cabinet)
    .bind(m.dossier)
    .bind(id)
    .bind(m.journal)
    .bind(cree_par)
    .bind(origine)
    .bind(confiance)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

#[allow(clippy::unused_async)] // appelée en `.await` comme les autres assertions de base
async fn refus(
    resultat: Result<sqlx::postgres::PgQueryResult, sqlx::Error>,
    code: &str,
    quoi: &str,
) {
    let e = resultat.expect_err(quoi);
    assert_eq!(code_sql(&e).as_deref(), Some(code), "{quoi} : {e}");
}

#[tokio::test]
async fn l_ia_ecrit_une_proposition_en_ajout_seul_et_son_audit() {
    let env = env().await;
    let m = monde(&env).await;
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let id = Uuid::new_v4();
    let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
    let (utilisateur,): (String,) = sqlx::query_as("SELECT current_user::text")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(utilisateur, "sigma_ia");
    inserer_brouillon(&mut tx, &m, id, "ia", m.ia, Some("moyen"))
        .await
        .unwrap();
    for (position, sens) in [(1_i16, "debit"), (2, "credit")] {
        sqlx::query(
            "INSERT INTO brouillon_ligne (cabinet_id, dossier_id, brouillon_id, position, \
                                          compte_numero, sens, montant) \
             VALUES ($1, $2, $3, $4, $5, $6, 1000)",
        )
        .bind(m.cabinet)
        .bind(m.dossier)
        .bind(id)
        .bind(position)
        .bind(&m.compte)
        .bind(sens)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO brouillon_contributeur (cabinet_id, dossier_id, brouillon_id, utilisateur_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(m.cabinet)
    .bind(m.dossier)
    .bind(id)
    .bind(m.ia)
    .execute(&mut *tx)
    .await
    .unwrap();
    // L'IA relit ce qu'elle a écrit (idempotence, reprise).
    let (origine, confiance): (String, String) =
        sqlx::query_as("SELECT origine, confiance FROM brouillon WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!((origine.as_str(), confiance.as_str()), ("ia", "moyen"));
    // Audit de son action : tête de chaîne puis entrée, dans la même transaction.
    sqlx::query("INSERT INTO audit_tete_dossier (cabinet_id, dossier_id, rang, empreinte) VALUES ($1, $2, 0, decode(repeat('00', 32), 'hex'))")
        .bind(m.cabinet)
        .bind(m.dossier)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "SELECT rang FROM audit_tete_dossier WHERE cabinet_id = $1 AND dossier_id = $2 FOR UPDATE",
    )
    .bind(m.cabinet)
    .bind(m.dossier)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE audit_tete_dossier SET rang = 1, empreinte = decode(repeat('01', 32), 'hex') WHERE cabinet_id = $1 AND dossier_id = $2")
        .bind(m.cabinet)
        .bind(m.dossier)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO audit_dossier (cabinet_id, dossier_id, rang, contenu, empreinte) VALUES ($1, $2, 1, 'audit v2', decode(repeat('01', 32), 'hex'))")
        .bind(m.cabinet)
        .bind(m.dossier)
        .execute(&mut *tx)
        .await
        .unwrap();
    // Elle ne relit pas l'audit (INSERT seul sur les entrées).
    let relu = sqlx::query("SELECT contenu FROM audit_dossier WHERE cabinet_id = $1")
        .bind(m.cabinet)
        .fetch_all(&mut *tx)
        .await;
    assert_eq!(code_sql(&relu.unwrap_err()).as_deref(), Some(ACCES_REFUSE));
    tx.rollback().await.unwrap();
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // une liste d'essais, sans logique
async fn l_ia_n_a_aucun_droit_sur_le_comptable_ni_pour_corriger_ses_brouillons() {
    let env = env().await;
    let m = monde(&env).await;
    // Un brouillon existant (humain), que l'IA ne doit ni modifier ni supprimer.
    let id = Uuid::new_v4();
    {
        let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
        inserer_brouillon(&mut tx, &m, id, "manuelle", m.humain, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let essais: Vec<(&str, String)> = vec![
        (
            "UPDATE brouillon",
            format!("UPDATE brouillon SET libelle = 'x' WHERE id = '{id}'"),
        ),
        (
            "UPDATE brouillon (a_revoir)",
            format!("UPDATE brouillon SET a_revoir = false WHERE id = '{id}'"),
        ),
        (
            "DELETE brouillon",
            format!("DELETE FROM brouillon WHERE id = '{id}'"),
        ),
        (
            "DELETE brouillon_ligne",
            "DELETE FROM brouillon_ligne".to_owned(),
        ),
        (
            "UPDATE brouillon_ligne",
            "UPDATE brouillon_ligne SET montant = 1".to_owned(),
        ),
        (
            "INSERT ecriture_validee",
            "INSERT INTO ecriture_validee (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "UPDATE ecriture_validee",
            "UPDATE ecriture_validee SET libelle = 'x'".to_owned(),
        ),
        (
            "DELETE ecriture_validee",
            "DELETE FROM ecriture_validee".to_owned(),
        ),
        (
            "INSERT ecriture_validee_ligne",
            "INSERT INTO ecriture_validee_ligne (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT lettrage",
            "INSERT INTO lettrage (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT lettrage_lien",
            "INSERT INTO lettrage_lien (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT pointage",
            "INSERT INTO pointage (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT echeance_ligne",
            "INSERT INTO echeance_ligne (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT etat_rapprochement",
            "INSERT INTO etat_rapprochement (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT ligne_releve",
            "INSERT INTO ligne_releve (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT tiers",
            "INSERT INTO tiers (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT compte",
            "INSERT INTO compte (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT journal",
            "INSERT INTO journal (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT piece",
            "INSERT INTO piece (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT utilisateur",
            "INSERT INTO utilisateur (id, courriel, nom) VALUES (gen_random_uuid(), 'a@b.sn', 'a')"
                .to_owned(),
        ),
        (
            "INSERT appartenance",
            "INSERT INTO appartenance (cabinet_id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "INSERT tache",
            "INSERT INTO tache (id) VALUES (gen_random_uuid())".to_owned(),
        ),
        (
            "UPDATE audit_dossier",
            "UPDATE audit_dossier SET contenu = 'x'".to_owned(),
        ),
        (
            "DELETE audit_tete_dossier",
            "DELETE FROM audit_tete_dossier".to_owned(),
        ),
        ("TRUNCATE brouillon", "TRUNCATE brouillon".to_owned()),
    ];
    for (quoi, sql) in essais {
        let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
        refus(
            sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
                .execute(&mut *tx)
                .await,
            ACCES_REFUSE,
            quoi,
        )
        .await;
    }
    // La lecture, elle, est ouverte : plan des comptes, tiers, journaux.
    let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
    for table in [
        "compte",
        "tiers",
        "journal",
        "ecriture_validee",
        "lettrage",
        "pointage",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    }
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM tiers WHERE id = $1")
        .bind(m.tiers)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 1);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn la_rls_borne_l_ia_au_cabinet_et_au_dossier_du_contexte() {
    let env = env().await;
    let a = monde(&env).await;
    let b = monde(&env).await;
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let id = Uuid::new_v4();
    {
        let mut tx = tx_tenant(&pool_ia, a.cabinet, a.dossier).await;
        inserer_brouillon(&mut tx, &a, id, "ia", a.ia, Some("faible"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    // Autre cabinet, sans contexte, autre dossier du même cabinet : rien de visible.
    let mut tx = tx_tenant(&pool_ia, b.cabinet, b.dossier).await;
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM brouillon WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // Écrire dans le dossier du cabinet A depuis le contexte de B : refusé par la RLS.
    refus(
        sqlx::query(
            "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, \
                                    libelle, cree_par, cree_le, modifie_par, modifie_le, \
                                    devise_tenue, decimales_tenue, origine, confiance) \
             VALUES ($1, $2, $3, $4, current_date, 'x', $5, now(), $5, now(), 'XOF', 0, 'ia', 'faible')",
        )
        .bind(a.cabinet)
        .bind(a.dossier)
        .bind(Uuid::new_v4())
        .bind(a.journal)
        .bind(a.ia)
        .execute(&mut *tx)
        .await,
        ACCES_REFUSE,
        "écriture hors contexte",
    )
    .await;
    let mut sans_contexte = pool_ia.begin().await.unwrap();
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM brouillon")
        .fetch_one(&mut *sans_contexte)
        .await
        .unwrap();
    assert_eq!(n, 0, "sans contexte, aucune ligne");
}

#[tokio::test]
async fn seul_sigma_ia_ecrit_un_brouillon_d_origine_ia_et_il_n_en_ecrit_pas_d_autre() {
    let env = env().await;
    let m = monde(&env).await;
    let pool_ia = pool_sous_role(ROLE_IA).await;
    // Le rôle applicatif ne se fait pas passer pour l'IA.
    let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
    let e = inserer_brouillon(&mut tx, &m, Uuid::new_v4(), "ia", m.ia, Some("eleve"))
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    // L'IA n'écrit pas de brouillon « manuelle ».
    let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
    let e = inserer_brouillon(&mut tx, &m, Uuid::new_v4(), "manuelle", m.ia, None)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
}

#[tokio::test]
async fn confiance_alertes_et_origine_tiennent_leurs_contraintes() {
    let env = env().await;
    let m = monde(&env).await;
    let pool_ia = pool_sous_role(ROLE_IA).await;
    // Un brouillon humain ne porte pas de niveau de confiance ; celui de l'IA en porte un.
    let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
    let e = inserer_brouillon(
        &mut tx,
        &m,
        Uuid::new_v4(),
        "manuelle",
        m.humain,
        Some("eleve"),
    )
    .await
    .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
    let e = inserer_brouillon(&mut tx, &m, Uuid::new_v4(), "ia", m.ia, None)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{e}");
    // Niveau hors liste, code d'alerte qui n'est pas un code stable (texte libre), trop d'alertes.
    for (niveau, alertes) in [
        ("tres_eleve", "ARRAY['a']"),
        ("faible", "ARRAY['Texte libre du modèle']"),
        ("faible", "ARRAY['a b']"),
        ("faible", "ARRAY[NULL]::text[]"),
        (
            "faible",
            "(SELECT array_agg('a' || n) FROM generate_series(1, 21) n)",
        ),
    ] {
        let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
        let sql = format!(
            "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, \
                 libelle, cree_par, cree_le, modifie_par, modifie_le, devise_tenue, \
                 decimales_tenue, origine, confiance, alertes) \
             VALUES ($1, $2, gen_random_uuid(), $3, current_date, 'x', $4, now(), $4, now(), \
                     'XOF', 0, 'ia', '{niveau}', {alertes})"
        );
        let e = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(m.cabinet)
            .bind(m.dossier)
            .bind(m.journal)
            .bind(m.ia)
            .execute(&mut *tx)
            .await
            .unwrap_err();
        assert_eq!(
            code_sql(&e).as_deref(),
            Some(CONTRAINTE),
            "{niveau} {alertes} : {e}"
        );
    }
    // Les lignes existantes (et les brouillons humains) sont « manuelle », sans niveau ; le rôle
    // applicatif ne modifie jamais l'origine ni le niveau après la création.
    let id = Uuid::new_v4();
    let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
    inserer_brouillon(&mut tx, &m, id, "manuelle", m.humain, None)
        .await
        .unwrap();
    let (origine, confiance): (String, Option<String>) =
        sqlx::query_as("SELECT origine, confiance FROM brouillon WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!((origine.as_str(), confiance), ("manuelle", None));
    for colonne in ["origine = 'ia'", "confiance = 'faible'", "alertes = '{x}'"] {
        let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
        refus(
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE brouillon SET {colonne}"
            )))
            .execute(&mut *tx)
            .await,
            ACCES_REFUSE,
            colonne,
        )
        .await;
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // une liste d'essais, sans logique
async fn les_utilisateurs_techniques_existent_et_ne_sont_pas_des_comptes() {
    let env = env().await;
    // Visibles sans contexte de tenant, par le rôle applicatif, un seul par code.
    let lignes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT technique, courriel, nom FROM utilisateur WHERE technique IS NOT NULL ORDER BY 1",
    )
    .fetch_all(&env.application)
    .await
    .unwrap();
    assert_eq!(
        lignes,
        [
            (
                "depot_courriel".to_owned(),
                "depot_courriel@technique.invalid".to_owned(),
                "Dépôt par courriel".to_owned()
            ),
            (
                "ia".to_owned(),
                "ia@technique.invalid".to_owned(),
                "Assistant IA".to_owned()
            ),
        ]
    );
    for fonction in [FonctionTechnique::Ia, FonctionTechnique::DepotCourriel] {
        assert!(
            utilisateur_technique(&env.application, fonction)
                .await
                .unwrap()
                .is_some()
        );
    }
    let ia = utilisateur_technique(&env.application, FonctionTechnique::Ia)
        .await
        .unwrap()
        .unwrap()
        .uuid();
    let c = creer_cabinet(&env.admin, "Cabinet technique").await;

    // Pas de second utilisateur par code ; pas d'adresse réservée pour une personne ; le rôle
    // applicatif ne crée pas d'utilisateur technique (colonne hors de son INSERT).
    let mut admin = env.admin.begin().await.unwrap();
    for (courriel, nom, technique) in [
        ("autre@technique.invalid", "Assistant IA", Some("ia")),
        ("ia@technique.invalid", "Assistant IA", Some("ia")),
        ("ia@technique.invalid", "Personne", None),
        ("Quelqu-un@Technique.Invalid", "Personne", None),
        ("ia@exemple.sn", "Assistant IA", Some("ia")),
        ("ia@technique.invalid", "Pirate", Some("ia")),
    ] {
        sqlx::query("SAVEPOINT s")
            .execute(&mut *admin)
            .await
            .unwrap();
        let e = sqlx::query(
            "INSERT INTO utilisateur (id, courriel, nom, technique) VALUES ($1, $2, $3, $4)",
        )
        .bind(Uuid::new_v4())
        .bind(courriel)
        .bind(nom)
        .bind(technique)
        .execute(&mut *admin)
        .await
        .unwrap_err();
        assert!(
            matches!(code_sql(&e).as_deref(), Some("23514" | "23505")),
            "{courriel} {technique:?} : {e}"
        );
        sqlx::query("ROLLBACK TO SAVEPOINT s")
            .execute(&mut *admin)
            .await
            .unwrap();
    }
    admin.rollback().await.unwrap();
    let mut tx = tx_tenant(&env.application, c.cabinet.uuid(), c.dossier.uuid()).await;
    refus(
        sqlx::query("INSERT INTO utilisateur (id, courriel, nom, technique) VALUES (gen_random_uuid(), 'x@technique.invalid', 'Assistant IA', 'ia')")
            .execute(&mut *tx)
            .await,
        ACCES_REFUSE,
        "création d'un utilisateur technique par le rôle applicatif",
    )
    .await;

    // Ni appartenance, ni facteur, ni session, ni code de récupération, ni défi, ni invitation.
    let essais = [
        (
            "appartenance",
            format!(
                "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) VALUES ('{}', '{ia}', 'collaborateur', gen_random_uuid())",
                c.cabinet
            ),
        ),
        (
            "session",
            format!(
                "INSERT INTO session (id, utilisateur_id, jeton_hache, nature, methode, cree_le, derniere_activite, derniere_verification) VALUES (gen_random_uuid(), '{ia}', decode(repeat('ab', 32), 'hex'), 'complete', 'passkey', now(), now(), now())"
            ),
        ),
        (
            "facteur_secours",
            format!("INSERT INTO facteur_secours (utilisateur_id) VALUES ('{ia}')"),
        ),
        (
            "code_recuperation",
            format!("INSERT INTO code_recuperation (utilisateur_id) VALUES ('{ia}')"),
        ),
        (
            "facteur_passkey",
            format!(
                "INSERT INTO facteur_passkey (id, utilisateur_id) VALUES (gen_random_uuid(), '{ia}')"
            ),
        ),
        (
            "defi_webauthn",
            format!(
                "INSERT INTO defi_webauthn (id, utilisateur_id) VALUES (gen_random_uuid(), '{ia}')"
            ),
        ),
        (
            "invitation (adresse réservée)",
            format!(
                "INSERT INTO invitation (cabinet_id, id, courriel, nom, role, cree_le, etat) VALUES ('{}', gen_random_uuid(), 'ia@technique.invalid', 'IA', 'collaborateur', now(), 'en_attente')",
                c.cabinet
            ),
        ),
    ];
    for (quoi, sql) in essais {
        let mut tx = env.admin.begin().await.unwrap();
        let e = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .execute(&mut *tx)
            .await
            .unwrap_err();
        // Le déclencheur (BEFORE) refuse avant toute contrainte de colonne manquante.
        assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{quoi} : {e}");
    }
}

#[tokio::test]
async fn le_pool_de_l_ia_est_sigma_ia_et_refuse_tout_autre_role() {
    let env = env().await;
    // Pool réel : exige `SIGMA_TEST_IA_URL` (rôle `sigma_ia` avec mot de passe, CI et README).
    let pool = ouvrir_pool_ia(&variable("SIGMA_TEST_IA_URL"), ReglagesPool::default())
        .await
        .expect("pool sigma_ia");
    let (role,): (String,) = sqlx::query_as("SELECT current_user::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "sigma_ia");
    // Même contrôle sur une connexion `SET ROLE sigma_ia`.
    verifier_role_ia(&pool_sous_role(ROLE_IA).await)
        .await
        .unwrap();
    // Le rôle applicatif, le rôle de lecture d'audit et le super-utilisateur sont refusés.
    for refuse in [&env.application, &env.lecture_audit, &env.admin] {
        assert!(verifier_role_ia(refuse).await.is_err());
    }
    assert!(
        ouvrir_pool_ia(
            &variable("SIGMA_TEST_APPLICATION_URL"),
            ReglagesPool::default()
        )
        .await
        .is_err()
    );
}

/// Sous le rôle **applicatif** (RLS appliquée, pas le super-utilisateur), le déclencheur
/// `utilisateur_non_technique` voit la ligne de l'utilisateur technique et refuse : appartenance,
/// session, facteur de secours (ADR 0037 point 4, menaces F1.10, F1.30).
#[tokio::test]
async fn sous_le_role_applicatif_les_refus_des_utilisateurs_techniques_tiennent() {
    let env = env().await;
    let m = monde(&env).await;
    let essais = [
        (
            "appartenance",
            "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) \
             VALUES ($1, $2, 'collaborateur', gen_random_uuid())",
        ),
        (
            "session",
            "INSERT INTO session (id, utilisateur_id, jeton_hache, nature, methode, cree_le, \
                                  derniere_activite, derniere_verification) \
             VALUES (gen_random_uuid(), $2, decode(repeat('ab', 32), 'hex'), 'complete', \
                     'passkey', now(), now(), now())",
        ),
        (
            "facteur_secours",
            "INSERT INTO facteur_secours (utilisateur_id) SELECT $2 WHERE $1::uuid IS NOT NULL",
        ),
    ];
    for (quoi, sql) in essais {
        let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
        sqlx::query("SELECT set_config('sigma.utilisateur', $1, true)")
            .bind(m.ia.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        let e = sqlx::query(sql)
            .bind(m.cabinet)
            .bind(m.ia)
            .execute(&mut *tx)
            .await
            .unwrap_err();
        // `23514` : refus du déclencheur (qui a vu la ligne technique sous RLS) ; `42501` serait
        // un refus de droit ou de ligne, qui ne prouverait pas le déclencheur.
        assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{quoi} : {e}");
        assert!(
            e.to_string().contains("utilisateur technique"),
            "{quoi} : {e}"
        );
    }
}

/// `sigma_ia` n'ajoute des lignes, des pièces et des contributeurs qu'à un brouillon d'origine
/// `ia` : un brouillon humain existant reste intact (« le cabinet seul corrige », ADR 0037).
#[tokio::test]
async fn l_ia_n_ajoute_rien_a_un_brouillon_humain() {
    let env = env().await;
    let m = monde(&env).await;
    let humain = Uuid::new_v4();
    {
        let mut tx = tx_tenant(&env.application, m.cabinet, m.dossier).await;
        inserer_brouillon(&mut tx, &m, humain, "manuelle", m.humain, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let propre = Uuid::new_v4();
    let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
    inserer_brouillon(&mut tx, &m, propre, "ia", m.ia, Some("faible"))
        .await
        .unwrap();
    // Sur son propre brouillon : accepté.
    sqlx::query(
        "INSERT INTO brouillon_ligne (cabinet_id, dossier_id, brouillon_id, position, \
                                      compte_numero, sens, montant) \
         VALUES ($1, $2, $3, 1, $4, 'debit', 10)",
    )
    .bind(m.cabinet)
    .bind(m.dossier)
    .bind(propre)
    .bind(&m.compte)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // Sur le brouillon humain : refusé pour chacune des trois tables.
    let essais = [
        (
            "brouillon_ligne",
            "INSERT INTO brouillon_ligne (cabinet_id, dossier_id, brouillon_id, position, \
                                          compte_numero, sens, montant) \
             VALUES ($1, $2, $3, 9, $4, 'debit', 10)",
        ),
        (
            "brouillon_contributeur",
            "INSERT INTO brouillon_contributeur (cabinet_id, dossier_id, brouillon_id, \
                                                 utilisateur_id) \
             VALUES ($1, $2, $3, $4)",
        ),
        (
            "brouillon_piece",
            "INSERT INTO brouillon_piece (cabinet_id, dossier_id, brouillon_id, piece_id) \
             VALUES ($1, $2, $3, gen_random_uuid())",
        ),
    ];
    for (quoi, sql) in essais {
        let mut tx = tx_tenant(&pool_ia, m.cabinet, m.dossier).await;
        let requete = sqlx::query(sql)
            .bind(m.cabinet)
            .bind(m.dossier)
            .bind(humain);
        // 4e paramètre : le compte (ligne), l'utilisateur technique (contributeur), aucun (pièce).
        let requete = match quoi {
            "brouillon_ligne" => requete.bind(&m.compte),
            "brouillon_contributeur" => requete.bind(m.ia),
            _ => requete,
        };
        let e = requete.execute(&mut *tx).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some(CONTRAINTE), "{quoi} : {e}");
        assert!(
            e.to_string().contains("brouillon d'origine ia"),
            "{quoi} : {e}"
        );
    }
}
