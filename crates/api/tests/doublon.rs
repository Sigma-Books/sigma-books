//! Doublon logique (L4, PR 10 ; ADR 0040 point 5) : la recherche des candidats passe par l'index
//! `extraction_doublon` sur un dossier de 10 000 pièces et 50 000 extractions. Aucune durée n'est
//! comparée à une tolérance (tests déterministes sous charge, `crates/api/README.md`) : le test
//! vérifie le **plan** ; la durée mesurée est seulement affichée (`--nocapture`).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use std::time::Instant;

use api::base::{ContexteTenant, ouvrir_transaction};
use commun::{ROLE_IA, creer_cabinet, env, pool_sous_role};
use rust_decimal::Decimal;
use uuid::Uuid;

const PIECES: i64 = 10_000;
const TENTATIVES: i32 = 5;

/// Copie de la requête de `api::base::doublon::candidats_du_dossier` : si elle diverge, ce test
/// d'index ne mesure plus la requête réelle (la lecture de cette fonction suit le même texte).
const EXPLIQUER_CANDIDATS: &str = "EXPLAIN SELECT e.piece_id, e.type_document, e.donnees::text, p.tiers_id \
    FROM extraction e \
    JOIN piece pc ON pc.cabinet_id = e.cabinet_id AND pc.dossier_id = e.dossier_id \
        AND pc.id = e.piece_id \
    LEFT JOIN proposition_ia p ON p.cabinet_id = e.cabinet_id AND p.dossier_id = e.dossier_id \
        AND p.piece_id = e.piece_id AND p.tentative = e.tentative \
    WHERE e.cabinet_id = $1 AND e.dossier_id = $2 AND e.etape = 'extraction' \
      AND e.piece_id <> $3 AND e.type_document = $4 \
      AND e.total_unite BETWEEN ($5::bigint - 1) AND ($5::bigint + 1) \
      AND (e.devise IS NULL OR e.devise = $6) AND pc.ecartee_le IS NULL \
      AND e.tentative = (SELECT max(x.tentative) FROM extraction x \
          WHERE x.cabinet_id = e.cabinet_id AND x.dossier_id = e.dossier_id \
            AND x.piece_id = e.piece_id AND x.etape = 'extraction') \
    ORDER BY e.piece_id LIMIT $7";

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
    let plan: Vec<String> = {
        sqlx::query_scalar(EXPLIQUER_CANDIDATS)
            .bind(c.cabinet.uuid())
            .bind(c.dossier.uuid())
            .bind(Uuid::new_v4())
            .bind("facture_achat")
            .bind(123_456_i64)
            .bind("XOF")
            .bind(500_i64)
            .fetch_all(tx.connexion())
            .await
            .unwrap()
    };
    let plan = plan.join("\n");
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
    let v = api::base::doublon::candidats_du_dossier(
        &mut tx,
        Uuid::new_v4(),
        "facture_achat",
        "XOF",
        Decimal::from(39_595),
        500,
    )
    .await
    .unwrap();
    assert!(
        !v.is_empty(),
        "la ligne 5 du jeu (dernière tentative de la première pièce) a un total de 39595"
    );
    eprintln!(
        "doublon logique : {} candidat(s) parmi {PIECES} pièces et {} extractions en {:?}",
        v.len(),
        PIECES * i64::from(TENTATIVES),
        debut.elapsed()
    );
    let _ = tx.annuler().await;
}
