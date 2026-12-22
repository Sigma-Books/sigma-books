//! Doublon logique (L4, PR 10 ; ADR 0040 point 5) : la recherche des candidats passe par l'index
//! `extraction_doublon` sur un dossier de 10 000 pièces et 50 000 extractions. Aucune durée n'est
//! comparée à une tolérance (tests déterministes sous charge, `crates/api/README.md`) : le test
//! vérifie le **plan** ; la durée mesurée est seulement affichée (`--nocapture`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use std::time::Instant;

use api::base::doublon::{candidats_du_dossier, sql_candidats};
use api::base::{ContexteTenant, ouvrir_transaction};
use commun::{ROLE_IA, creer_cabinet, env, pool_sous_role};
use rust_decimal::Decimal;
use uuid::Uuid;

const PIECES: i64 = 10_000;
const TENTATIVES: i32 = 5;

#[tokio::test]
async fn la_recherche_du_doublon_logique_passe_par_l_index_sur_un_gros_dossier() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet volumineux").await;
    // 10 000 pièces et 5 tentatives d'extraction chacune (50 000 lignes), totaux répartis sur un
    // million de valeurs : un total donné n'a que quelques voisins.
    sqlx::query(
        "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, empreinte, \
                            nom_origine, cle_objet, version_objet, retenue_jusqu_au, deposee_par, \
                            deposee_le) \
         SELECT $1, $2, gen_random_uuid(), 'externe', 'application/pdf', 10, \
                sha256(g::text::bytea), 'p.pdf', \
                $1::text || '/' || $2::text || '/' || gen_random_uuid()::text, 'v', \
                now() + interval '11 years', $3, now() \
         FROM generate_series(1, $4) g",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(c.administrateur.uuid())
    .bind(PIECES)
    .execute(&env.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, type_document, \
                                 donnees, total_ttc, devise, fournisseur, modele, prompt_nom, \
                                 prompt_version, schema_version, cree_le) \
         SELECT p.cabinet_id, p.dossier_id, p.id, t, 'extraction', 'facture_achat', '{}'::jsonb, \
                ((row_number() OVER (ORDER BY p.id, t)) * 7919) % 1000003, 'XOF', 'f', 'm', 'p', 1, 1, now() \
         FROM piece p, generate_series(1, $3::int) t \
         WHERE p.cabinet_id = $1 AND p.dossier_id = $2",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(TENTATIVES)
    .execute(&env.admin)
    .await
    .unwrap();
    sqlx::query("ANALYZE extraction")
        .execute(&env.admin)
        .await
        .unwrap();
    sqlx::query("ANALYZE piece")
        .execute(&env.admin)
        .await
        .unwrap();

    let pool = pool_sous_role(ROLE_IA).await;
    let contexte = ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur);
    let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
    // `EXPLAIN` de la requête **réelle** (la constante que la fonction exécute), mêmes paramètres.
    let plan: Vec<String> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("EXPLAIN {}", sql_candidats())))
            .bind(c.cabinet.uuid())
            .bind(c.dossier.uuid())
            .bind(Uuid::new_v4())
            .bind("facture_achat")
            .bind(39_595_i64)
            .bind("XOF")
            .bind("f001")
            .bind("39595")
            .bind(501_i64)
            .fetch_all(tx.connexion())
            .await
            .unwrap();
    let plan = plan.join("\n");
    // La borne sur `total_unite` doit être une **condition d'index** (pas un filtre après coup).
    assert!(
        plan.lines()
            .any(|l| l.contains("Index Cond") && l.contains("total_unite")),
        "la borne sur `total_unite` doit être une condition d'index :\n{plan}"
    );
    assert!(
        plan.contains("extraction_doublon"),
        "la recherche doit passer par l'index `extraction_doublon` :\n{plan}"
    );
    assert!(
        !plan.contains("Seq Scan on extraction"),
        "aucun parcours séquentiel d'extraction :\n{plan}"
    );
    let _ = tx.annuler().await;

    // La fonction réelle : durée affichée, jamais comparée.
    let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
    let debut = Instant::now();
    let v = candidats_du_dossier(
        &mut tx,
        Uuid::new_v4(),
        "facture_achat",
        "XOF",
        Decimal::from(39_595),
        "f001",
        500,
    )
    .await
    .unwrap();
    assert!(
        !v.liste.is_empty(),
        "la ligne 5 du jeu (dernière tentative de la première pièce) a un total de 39595"
    );
    eprintln!(
        "doublon logique : {} candidat(s) parmi {PIECES} pièces et {} extractions en {:?}",
        v.liste.len(),
        PIECES * i64::from(TENTATIVES),
        debut.elapsed()
    );
    let _ = tx.annuler().await;
}

/// Lecture bornée : les candidats sont rendus **par pertinence** (même numéro d'abord, puis total le
/// plus proche) et le dépassement de la borne est **signalé**, jamais silencieux.
#[tokio::test]
async fn les_candidats_sont_tries_par_pertinence_et_la_troncature_est_signalee() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet pertinence").await;
    // (numéro, total) : le numéro identique d'abord, même avec un total plus éloigné.
    let lignes = [
        ("G-9", "1000.00"),
        ("G-8", "1000.40"),
        ("F-1", "1000.90"),
        ("F 1", "1000.50"),
    ];
    let mut pieces = Vec::new();
    for (numero, total) in lignes {
        let id = Uuid::new_v4();
        pieces.push(id);
        sqlx::query(
            "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, \
                                empreinte, nom_origine, cle_objet, version_objet, \
                                retenue_jusqu_au, deposee_par, deposee_le) \
             VALUES ($1, $2, $3, 'externe', 'application/pdf', 10, sha256($3::text::bytea), 'p.pdf', \
                     $1::text || '/' || $2::text || '/' || gen_random_uuid()::text, 'v', \
                     now() + interval '11 years', $4, now())",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(id)
        .bind(c.administrateur.uuid())
        .execute(&env.admin)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
                                     type_document, donnees, total_ttc, devise, fournisseur, \
                                     modele, prompt_nom, prompt_version, schema_version, cree_le) \
             VALUES ($1, $2, $3, 1, 'extraction', 'facture_achat', \
                     jsonb_build_object('numero', $4::text), $5::text::numeric, 'XOF', 'f', 'm', \
                     'p', 1, 1, now())",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(id)
        .bind(numero)
        .bind(total)
        .execute(&env.admin)
        .await
        .unwrap();
    }
    let pool = pool_sous_role(ROLE_IA).await;
    let contexte = ContexteTenant::dossier(c.cabinet, c.dossier, c.administrateur);
    let lire = |limite: i64| {
        let pool = pool.clone();
        async move {
            let mut tx = ouvrir_transaction(&pool, contexte).await.unwrap();
            let v = candidats_du_dossier(
                &mut tx,
                Uuid::new_v4(),
                "facture_achat",
                "XOF",
                Decimal::from(1000),
                "f1",
                limite,
            )
            .await
            .unwrap();
            let _ = tx.annuler().await;
            v
        }
    };
    let tout = lire(10).await;
    assert!(!tout.tronque);
    let ordre: Vec<Uuid> = tout.liste.iter().map(|x| x.piece).collect();
    // Les deux « f1 » d'abord (total 1000.50 avant 1000.90), puis G-9 (1000.00) avant G-8 (1000.40).
    assert_eq!(ordre, vec![pieces[3], pieces[2], pieces[0], pieces[1]]);
    let borne = lire(2).await;
    assert!(borne.tronque, "la borne a écarté deux candidats : signalé");
    assert_eq!(
        borne.liste.iter().map(|x| x.piece).collect::<Vec<_>>(),
        vec![pieces[3], pieces[2]],
        "les plus pertinents sont gardés"
    );
    let exact = lire(4).await;
    assert!(!exact.tronque, "exactement la borne : pas de troncature");
}
