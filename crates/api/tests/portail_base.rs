//! Portail client (L4 PR 13a ; ADR 0042) : garde-fous **de la base**, éprouvés sous les rôles réels
//! (`sigma_application` et `sigma_portail`, jamais le super-utilisateur pour la décision) : le
//! suivi dit l'état réel de la pièce, l'appartenance refuse un compte invisible, le registre de
//! dépôt est lié à un client et à sa pièce, le retrait d'une affectation est définitif, la RLS de
//! chaque table du portail isole cabinets et dossiers, les déclencheurs du rôle du portail
//! bornent ce qu'il écrit dans les tables partagées.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod commun;

use std::collections::BTreeSet;

use api::base::IdUtilisateur;
use commun::{
    CabinetTest, ROLE_PORTAIL, ajouter_membre, code_sql, creer_cabinet, creer_utilisateur, env,
    pool_sous_role,
};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Contexte de tenant d'une transaction (`''` : absent).
async fn contexte(
    tx: &mut PgConnection,
    cabinet: Option<Uuid>,
    dossier: Option<Uuid>,
    utilisateur: Option<Uuid>,
) {
    let texte = |u: Option<Uuid>| u.map_or_default(|u| u.to_string());
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true), \
                set_config('sigma.utilisateur', $3, true)",
    )
    .bind(texte(cabinet))
    .bind(texte(dossier))
    .bind(texte(utilisateur))
    .execute(tx)
    .await
    .unwrap();
}

fn cle_objet(c: &CabinetTest) -> String {
    format!("{}/{}/{}", c.cabinet, c.dossier, Uuid::new_v4())
}

fn empreinte_neuve() -> Vec<u8> {
    let mut e = Uuid::new_v4().as_bytes().to_vec();
    e.extend_from_slice(Uuid::new_v4().as_bytes());
    e
}

/// Compte de portail, appartenance `client` et affectation au dossier (super-utilisateur : mise en
/// place seulement).
async fn client_de(admin: &PgPool, c: &CabinetTest) -> IdUtilisateur {
    let client = IdUtilisateur::nouveau();
    let mut tx = admin.begin().await.unwrap();
    creer_utilisateur(&mut tx, client, "Client").await;
    sqlx::query("UPDATE utilisateur SET portail = true WHERE id = $1")
        .bind(client.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    ajouter_membre(&mut tx, c.cabinet, client, "client").await;
    sqlx::query(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(client.uuid())
    .bind(c.administrateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    client
}

const INSERT_PIECE: &str = "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, \
     taille, empreinte, cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le, \
     source) VALUES ($1, $2, $3, 'externe', 'application/pdf', 10, $4, $5, 'v', \
     now() + interval '11 years', $6, now(), 'portail')";

const INSERT_DEPOT: &str = "INSERT INTO depot_portail (cabinet_id, dossier_id, utilisateur_id, cle, \
     piece_id, empreinte, type_contenu, taille, deposee_le, expire_le) \
     VALUES ($1, $2, $3, $4, $5, $6, 'application/pdf', 10, now(), now() + interval '1 day')";

/// Dépôt complet (pièce du portail et registre) sous le rôle du portail. Rend la pièce.
async fn depot_sous_portail(c: &CabinetTest, client: IdUtilisateur) -> Uuid {
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    let piece = Uuid::new_v4();
    let empreinte = empreinte_neuve();
    let mut tx = pool.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        Some(client.uuid()),
    )
    .await;
    sqlx::query(INSERT_PIECE)
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(piece)
        .bind(&empreinte)
        .bind(cle_objet(c))
        .bind(client.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(INSERT_DEPOT)
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(client.uuid())
        .bind(Uuid::new_v4())
        .bind(piece)
        .bind(&empreinte)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    piece
}

fn refus(r: Result<sqlx::postgres::PgQueryResult, sqlx::Error>, quoi: &str, codes: &[&str]) {
    let e = r.expect_err(quoi);
    let code = code_sql(&e);
    assert!(
        code.as_deref().is_some_and(|c| codes.contains(&c)),
        "{quoi} : {e} ({code:?})"
    );
}

const CHECK: &[&str] = &["23514", "P0001"];

#[tokio::test]
async fn le_suivi_dit_l_etat_reel_de_la_piece_meme_pour_le_role_applicatif() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let client = client_de(&e.admin, &c).await;
    let piece = depot_sous_portail(&c, client).await;
    let suivi = |statut: &'static str| {
        let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
        let pool = e.application.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos), None).await;
            let r = sqlx::query(
                "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, \
                 motif_code, cree_le) VALUES ($1, $2, $3, $4, $5, now())",
            )
            .bind(cab)
            .bind(dos)
            .bind(piece)
            .bind(statut)
            .bind((statut == "refusee").then_some("illisible"))
            .execute(&mut *tx)
            .await;
            (r, tx)
        }
    };
    // Ni écartée ni liée : ni « acceptée » ni « refusée ».
    let (r, _) = suivi("acceptee").await;
    refus(r, "acceptee sans écriture validée", CHECK);
    let (r, _) = suivi("refusee").await;
    refus(r, "refusee sur une pièce non écartée", CHECK);
    // Liée à une écriture validée (et non écartée) : le lien écrit lui-même « acceptée » (déclencheur
    // de `0662`) ; « refusée » est alors refusée sur cette pièce, comme tout second suivi.
    let liee = depot_sous_portail(&c, client).await;
    commun::referentiel::doter(&e.admin, c.cabinet, c.dossier, c.administrateur).await;
    let ecriture =
        commun::brouillard::doter_validee(&e.admin, c.cabinet, c.dossier, c.administrateur).await;
    sqlx::query(
        "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
         position, role) VALUES ($1, $2, $3, $4, 2, 'complementaire')",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(ecriture)
    .bind(liee)
    .execute(&e.admin)
    .await
    .unwrap();
    let statut: String =
        sqlx::query_scalar("SELECT statut FROM suivi_piece_portail WHERE piece_id = $1")
            .bind(liee)
            .fetch_one(&e.admin)
            .await
            .unwrap();
    assert_eq!(statut, "acceptee");
    // « Refusée » sur une pièce liée (et par construction jamais écartée : `piece_liee_non_ecartee`),
    // même sans suivi encore écrit : refusée.
    sqlx::query("DELETE FROM suivi_piece_portail WHERE piece_id = $1")
        .bind(liee)
        .execute(&e.admin)
        .await
        .unwrap();
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        None,
    )
    .await;
    let r = sqlx::query(
        "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, motif_code, \
         cree_le) VALUES ($1, $2, $3, 'refusee', 'illisible', now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(liee)
    .execute(&mut *tx)
    .await;
    refus(
        r,
        "refusee sur une pièce liée à une écriture validée",
        CHECK,
    );
    // Écartée : « refusée » seulement.
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        None,
    )
    .await;
    sqlx::query(
        "UPDATE piece SET ecartee_le = now(), ecartee_par = $3, motif_ecart = 'Illisible' \
         WHERE cabinet_id = $1 AND id = $2",
    )
    .bind(c.cabinet.uuid())
    .bind(piece)
    .bind(c.administrateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (r, _) = suivi("acceptee").await;
    refus(r, "acceptee sur une pièce écartée", CHECK);
    let (r, tx) = suivi("refusee").await;
    r.unwrap();
    tx.commit().await.unwrap();
    // Une pièce du cabinet n'a pas de suivi de portail (clé étrangère vers le registre).
    let doit = commun::pieces::doter(&e.admin, c.cabinet, c.dossier, c.administrateur).await;
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        None,
    )
    .await;
    let r = sqlx::query(
        "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, cree_le) \
         VALUES ($1, $2, $3, 'acceptee', now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(doit)
    .execute(&mut *tx)
    .await;
    refus(
        r,
        "suivi d'une pièce du cabinet",
        &["23503", "23514", "P0001"],
    );
}

#[tokio::test]
async fn un_compte_invisible_ne_recoit_pas_l_appartenance_de_l_autre_nature() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    // Comptes sans appartenance : invisibles du rôle applicatif (RLS de `utilisateur`).
    let mut comptes = Vec::new();
    let mut tx = e.admin.begin().await.unwrap();
    for portail in [true, false] {
        let u = IdUtilisateur::nouveau();
        creer_utilisateur(&mut tx, u, "Invisible").await;
        sqlx::query("UPDATE utilisateur SET portail = $2 WHERE id = $1")
            .bind(u.uuid())
            .bind(portail)
            .execute(&mut *tx)
            .await
            .unwrap();
        comptes.push((u, portail));
    }
    tx.commit().await.unwrap();
    for (compte, portail) in comptes {
        // Un compte de portail n'est jamais membre ; un autre compte n'est jamais client.
        let role = if portail { "collaborateur" } else { "client" };
        let mut tx = e.application.begin().await.unwrap();
        // Contexte du cabinet seul, sans `sigma.utilisateur` : le compte est invisible jusqu'à
        // son appartenance, que la base relit après l'insertion.
        contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
        let r = sqlx::query(
            "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(c.cabinet.uuid())
        .bind(compte.uuid())
        .bind(role)
        .bind(Uuid::new_v4())
        .execute(&mut *tx)
        .await;
        refus(
            r,
            &format!("compte invisible (portail {portail}) -> {role}"),
            CHECK,
        );
    }
    // Branche « compte introuvable ou invisible » de `0665` (`de_portail IS NULL`) : sous les rôles
    // qui écrivent des appartenances, elle est inatteignable par construction (la ligne qu'on
    // insère rend le compte visible : `utilisateur_lecture` cite l'appartenance, relue après
    // l'insertion) ; elle ne reste qu'une barrière de plus. Ce que la RLS garantit, et que ce test
    // fixe : l'appartenance **de la bonne nature** s'écrit pour un compte encore invisible.
    for (portail, role) in [(true, "client"), (false, "collaborateur")] {
        let u = IdUtilisateur::nouveau();
        let mut tx = e.admin.begin().await.unwrap();
        creer_utilisateur(&mut tx, u, "Invisible").await;
        sqlx::query("UPDATE utilisateur SET portail = $2 WHERE id = $1")
            .bind(u.uuid())
            .bind(portail)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut tx = e.application.begin().await.unwrap();
        contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
        sqlx::query(
            "INSERT INTO appartenance (cabinet_id, utilisateur_id, role, id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(c.cabinet.uuid())
        .bind(u.uuid())
        .bind(role)
        .bind(Uuid::new_v4())
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|e| panic!("{role} d'un compte invisible : {e}"));
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn le_registre_de_depot_est_lie_a_un_client_et_a_sa_propre_piece() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let c1 = client_de(&e.admin, &c).await;
    let c2 = client_de(&e.admin, &c).await;
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    // Le client 1 dépose une pièce, puis tente d'inscrire au registre le nom du client 2. Deux
    // barrières, éprouvées séparément : (a) sous le contexte du client 1, la **politique** de `0670`
    // refuse une ligne au nom d'un autre (`utilisateur_id` ≠ utilisateur du contexte, 42501) avant
    // toute clé étrangère ; (b) sous le contexte du client 2 (la politique passe), la **clé
    // étrangère** de `0667` refuse une pièce déposée par le client 1 (23503).
    for (utilisateur_du_contexte, code) in [(c1, "42501"), (c2, "23503")] {
        let mut tx = pool.begin().await.unwrap();
        contexte(
            &mut tx,
            Some(c.cabinet.uuid()),
            Some(c.dossier.uuid()),
            Some(c1.uuid()),
        )
        .await;
        let piece = Uuid::new_v4();
        let empreinte = empreinte_neuve();
        sqlx::query(INSERT_PIECE)
            .bind(c.cabinet.uuid())
            .bind(c.dossier.uuid())
            .bind(piece)
            .bind(&empreinte)
            .bind(cle_objet(&c))
            .bind(c1.uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        contexte(
            &mut tx,
            Some(c.cabinet.uuid()),
            Some(c.dossier.uuid()),
            Some(utilisateur_du_contexte.uuid()),
        )
        .await;
        let r = sqlx::query(INSERT_DEPOT)
            .bind(c.cabinet.uuid())
            .bind(c.dossier.uuid())
            .bind(c2.uuid())
            .bind(Uuid::new_v4())
            .bind(piece)
            .bind(&empreinte)
            .execute(&mut *tx)
            .await;
        refus(r, "dépôt au nom d'un autre client", &[code]);
    }
    // Une pièce du cabinet (source autre que `portail`) ne s'inscrit pas au registre.
    let du_cabinet = commun::pieces::doter(&e.admin, c.cabinet, c.dossier, c.administrateur).await;
    let mut tx = pool.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        Some(c1.uuid()),
    )
    .await;
    let r = sqlx::query(INSERT_DEPOT)
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(c1.uuid())
        .bind(Uuid::new_v4())
        .bind(du_cabinet)
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await;
    refus(r, "pièce du cabinet au registre du portail", &["23503"]);
    drop(tx);
    // Un membre du cabinet (autre rôle que `client`) n'est pas déposant : l'appartenance doit
    // être de rôle `client` (clé étrangère composite).
    let mut tx = pool.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        Some(c.collaborateur.uuid()),
    )
    .await;
    let r = sqlx::query(INSERT_DEPOT)
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(c.collaborateur.uuid())
        .bind(Uuid::new_v4())
        .bind(du_cabinet)
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await;
    refus(r, "dépôt au nom d'un membre", &["23503"]);
}

#[tokio::test]
async fn le_retrait_d_une_affectation_est_definitif_et_unique() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let client = client_de(&e.admin, &c).await;
    let mut tx = e.application.begin().await.unwrap();
    contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
    // Retrait : une fois.
    sqlx::query(
        "UPDATE acces_client SET retire_le = now(), retire_par = $2 WHERE utilisateur_id = $1",
    )
    .bind(client.uuid())
    .bind(c.administrateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    for (quoi, sql) in [
        (
            "rouvrir",
            "UPDATE acces_client SET retire_le = NULL, retire_par = NULL WHERE utilisateur_id = $1",
        ),
        (
            "réécrire la date",
            "UPDATE acces_client SET retire_le = now() + interval '1 day' WHERE utilisateur_id = $1",
        ),
        (
            "réécrire l'auteur",
            "UPDATE acces_client SET retire_par = cree_par WHERE utilisateur_id = $1",
        ),
    ] {
        let mut tx = e.application.begin().await.unwrap();
        contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
        let r = sqlx::query(sql).bind(client.uuid()).execute(&mut *tx).await;
        refus(r, quoi, CHECK);
    }
    // Aucune suppression pour le rôle applicatif.
    let mut tx = e.application.begin().await.unwrap();
    contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
    let r = sqlx::query("DELETE FROM acces_client WHERE utilisateur_id = $1")
        .bind(client.uuid())
        .execute(&mut *tx)
        .await;
    refus(r, "supprimer l'historique", &["42501"]);
}

#[tokio::test]
async fn la_rls_isole_les_cabinets_et_les_dossiers_sur_chaque_table_du_portail() {
    let e = env().await;
    let a = creer_cabinet(&e.admin, "Cabinet A").await;
    let b = creer_cabinet(&e.admin, "Cabinet B").await;
    let ca = client_de(&e.admin, &a).await;
    let cb = client_de(&e.admin, &b).await;
    let piece_a = depot_sous_portail(&a, ca).await;
    let _piece_b = depot_sous_portail(&b, cb).await;
    // Un suivi dans A (acceptée par lien à une écriture serait lourd : refus par écart).
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(a.cabinet.uuid()),
        Some(a.dossier.uuid()),
        None,
    )
    .await;
    sqlx::query(
        "UPDATE piece SET ecartee_le = now(), ecartee_par = $3, motif_ecart = 'x' \
         WHERE cabinet_id = $1 AND id = $2",
    )
    .bind(a.cabinet.uuid())
    .bind(piece_a)
    .bind(a.administrateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, motif_code, \
         cree_le) VALUES ($1, $2, $3, 'refusee', 'autre', now())",
    )
    .bind(a.cabinet.uuid())
    .bind(a.dossier.uuid())
    .bind(piece_a)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let portail = pool_sous_role(ROLE_PORTAIL).await;
    // Lecture permise à chaque rôle (catalogue) : `depot_portail` n'est lu que par le portail, qui
    // ne lit l'affectation (borne de `0669`) que sous le contexte de **son** utilisateur.
    let lectures: [(&str, &PgPool, &[&str], Option<Uuid>); 2] = [
        (
            "application",
            &e.application,
            &["acces_client", "suivi_piece_portail"],
            None,
        ),
        (
            "portail",
            &portail,
            &["acces_client", "depot_portail", "suivi_piece_portail"],
            Some(ca.uuid()),
        ),
    ];
    // Lignes de A visibles sous un contexte donné (le filtre explicite vise toujours A : seule la
    // RLS peut les cacher).
    let visibles =
        |pool: &PgPool, table: &str, cab: Uuid, dos: Option<Uuid>, user: Option<Uuid>| {
            let pool = pool.clone();
            let sql = format!(
                "SELECT count(*) FROM {table} WHERE cabinet_id = '{}' AND dossier_id = '{}'",
                a.cabinet.uuid(),
                a.dossier.uuid()
            );
            async move {
                let mut tx = pool.begin().await.unwrap();
                contexte(&mut tx, Some(cab), dos, user).await;
                sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap()
            }
        };
    for (nom, pool, tables, user) in lectures {
        for table in tables {
            // Chez soi (cabinet et dossier de A) : la ligne se voit, le contrôle n'est pas vacu.
            let chez_soi =
                visibles(pool, table, a.cabinet.uuid(), Some(a.dossier.uuid()), user).await;
            assert!(chez_soi >= 1, "{nom}/{table} : rien chez soi");
            // Sans dossier en contexte (action du cabinet) : seule l'affectation s'ouvre (même
            // forme que `acces_dossier`), les autres tables exigent le dossier.
            let hors_dossier = visibles(pool, table, a.cabinet.uuid(), None, user).await;
            assert_eq!(
                hors_dossier >= 1,
                table.starts_with("acces_client"),
                "{nom}/{table} sans dossier en contexte : {hors_dossier}"
            );
            // Un autre cabinet, un autre dossier du même cabinet : rien.
            let b_voit =
                visibles(pool, table, b.cabinet.uuid(), Some(b.dossier.uuid()), user).await;
            assert_eq!(b_voit, 0, "{nom}/{table} : le cabinet B voit A");
            let autre = visibles(
                pool,
                table,
                a.cabinet.uuid(),
                Some(a.autre_dossier.uuid()),
                user,
            )
            .await;
            assert_eq!(autre, 0, "{nom}/{table} : un autre dossier voit celui-ci");
        }
    }
    // Écriture sous le contexte d'un autre cabinet : refusée par la RLS (`WITH CHECK`).
    let mut tx = portail.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(b.cabinet.uuid()),
        Some(b.dossier.uuid()),
        Some(cb.uuid()),
    )
    .await;
    let r = sqlx::query(INSERT_DEPOT)
        .bind(a.cabinet.uuid())
        .bind(a.dossier.uuid())
        .bind(ca.uuid())
        .bind(Uuid::new_v4())
        .bind(piece_a)
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await;
    refus(r, "dépôt de A sous le contexte de B", &["42501"]);
    drop(tx);
    let mut tx = e.application.begin().await.unwrap();
    contexte(&mut tx, Some(b.cabinet.uuid()), None, None).await;
    let r = sqlx::query(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(a.cabinet.uuid())
    .bind(a.dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(ca.uuid())
    .bind(a.administrateur.uuid())
    .execute(&mut *tx)
    .await;
    refus(r, "affectation de A sous le contexte de B", &["42501"]);
}

#[tokio::test]
async fn le_role_du_portail_ne_planifie_et_ne_traite_que_ses_propres_pieces() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let client = client_de(&e.admin, &c).await;
    let piece = depot_sous_portail(&c, client).await;
    let du_cabinet = commun::pieces::doter(&e.admin, c.cabinet, c.dossier, c.administrateur).await;
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    let tache = |nature: &'static str, sujet: &'static str, dossier: Option<Uuid>, objet: Uuid| {
        let pool = pool.clone();
        let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos), Some(client.uuid())).await;
            sqlx::query(
                "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, \
                 cree_le, prochaine_tentative) \
                 VALUES ($1, $2, $3, $4, $5, $6, 'en_attente', now(), now())",
            )
            .bind(Uuid::new_v4())
            .bind(nature)
            .bind(sujet)
            .bind(cab)
            .bind(dossier)
            .bind(objet)
            .execute(&mut *tx)
            .await
        }
    };
    let dos = Some(c.dossier.uuid());
    refus(
        tache("extraction", "piece", dos, piece).await,
        "autre nature de tâche",
        CHECK,
    );
    refus(
        tache("analyse", "piece", dos, du_cabinet).await,
        "analyse d'une pièce du cabinet",
        CHECK,
    );
    refus(
        tache("analyse", "piece", None, piece).await,
        "tâche sans dossier",
        &["23514", "P0001", "42501"],
    );
    tache("analyse", "piece", dos, piece).await.unwrap();
    // État de traitement : première ligne `recue` seulement, de ses propres pièces.
    let ligne = |piece: Uuid, etat: &'static str, rang: i32| {
        let pool = pool.clone();
        let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos), Some(client.uuid())).await;
            sqlx::query(
                "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
                 etat, cree_le) VALUES ($1, $2, $3, $4, 1, $5, now())",
            )
            .bind(cab)
            .bind(dos)
            .bind(piece)
            .bind(rang)
            .bind(etat)
            .execute(&mut *tx)
            .await
        }
    };
    refus(
        ligne(piece, "analysee", 1).await,
        "état autre que recue",
        CHECK,
    );
    refus(ligne(piece, "recue", 2).await, "rang autre que 1", CHECK);
    refus(
        ligne(du_cabinet, "recue", 1).await,
        "réception d'une pièce du cabinet",
        &["23514", "P0001", "42501"],
    );
    ligne(piece, "recue", 1).await.unwrap();
}

#[tokio::test]
async fn le_role_du_portail_ne_lit_que_ses_propres_affectations_et_appartenances() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let c1 = client_de(&e.admin, &c).await;
    let c2 = client_de(&e.admin, &c).await;
    // Le client 1 est aussi affecté à l'autre dossier du cabinet.
    sqlx::query(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(c.cabinet.uuid())
    .bind(c.autre_dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(c1.uuid())
    .bind(c.administrateur.uuid())
    .execute(&e.admin)
    .await
    .unwrap();
    let pool = pool_sous_role(ROLE_PORTAIL).await;
    // Ce que lit le rôle, sous le contexte du client 1, avec ou sans dossier : jamais le client 2.
    for (dossier, attendu) in [(None, 2), (Some(c.dossier.uuid()), 1)] {
        let mut tx = pool.begin().await.unwrap();
        contexte(&mut tx, Some(c.cabinet.uuid()), dossier, Some(c1.uuid())).await;
        let lues: Vec<(Uuid,)> = sqlx::query_as("SELECT utilisateur_id FROM acces_client")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(lues.len(), attendu, "dossier {dossier:?}");
        assert!(lues.iter().all(|(u,)| *u == c1.uuid()), "{lues:?}");
        let membres: Vec<(Uuid,)> = sqlx::query_as("SELECT utilisateur_id FROM appartenance")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(membres, vec![(c1.uuid(),)], "dossier {dossier:?}");
    }
    // Sans utilisateur en contexte : rien (jamais « tout le cabinet »).
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(c.cabinet.uuid()), None, None).await;
    for table in ["acces_client", "appartenance"] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(n, 0, "{table} sans utilisateur en contexte");
    }
    drop(tx);
    // Contraste : le rôle applicatif, sans dossier en contexte (actions du cabinet), voit les
    // affectations de tous les clients du cabinet, dont celle du client 2.
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        None,
        Some(c.administrateur.uuid()),
    )
    .await;
    let vus: Vec<(Uuid,)> = sqlx::query_as("SELECT utilisateur_id FROM acces_client")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert!(vus.iter().any(|(u,)| *u == c2.uuid()), "{vus:?}");
    assert_eq!(vus.len(), 3);
}

/// Pièces lues (`SELECT piece_id FROM <table>`) dans le dossier de `c`, sous `pool`, pour
/// l'utilisateur `user`.
async fn pieces_lues(pool: &PgPool, table: &str, c: &CabinetTest, user: Uuid) -> BTreeSet<Uuid> {
    let mut tx = pool.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        Some(user),
    )
    .await;
    sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!("SELECT piece_id FROM {table}")))
        .fetch_all(&mut *tx)
        .await
        .unwrap()
        .into_iter()
        .collect()
}

#[tokio::test]
async fn deux_clients_d_un_meme_dossier_ne_lisent_ni_depots_ni_suivi_ni_traitement_l_un_de_l_autre()
{
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let c1 = client_de(&e.admin, &c).await;
    let c2 = client_de(&e.admin, &c).await;
    let p1 = depot_sous_portail(&c, c1).await;
    let p2 = depot_sous_portail(&c, c2).await;
    let portail = pool_sous_role(ROLE_PORTAIL).await;
    // Première ligne de traitement de chaque pièce, par son client ; jamais pour la pièce de l'autre.
    let recue = |user: Uuid, piece: Uuid| {
        let pool = portail.clone();
        let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos), Some(user)).await;
            let r = sqlx::query(
                "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
                 etat, cree_le) VALUES ($1, $2, $3, 1, 1, 'recue', now())",
            )
            .bind(cab)
            .bind(dos)
            .bind(piece)
            .execute(&mut *tx)
            .await;
            if r.is_ok() {
                tx.commit().await.unwrap();
            }
            r
        }
    };
    refus(
        recue(c1.uuid(), p2).await,
        "traitement de la pièce d'un autre client",
        &["23514", "P0001", "42501"],
    );
    recue(c1.uuid(), p1).await.unwrap();
    recue(c2.uuid(), p2).await.unwrap();
    // Un suivi par pièce (refusées par le cabinet), écrit par le rôle applicatif.
    for piece in [p1, p2] {
        let mut tx = e.application.begin().await.unwrap();
        contexte(
            &mut tx,
            Some(c.cabinet.uuid()),
            Some(c.dossier.uuid()),
            None,
        )
        .await;
        sqlx::query(
            "UPDATE piece SET ecartee_le = now(), ecartee_par = $3, motif_ecart = 'x' \
             WHERE cabinet_id = $1 AND id = $2",
        )
        .bind(c.cabinet.uuid())
        .bind(piece)
        .bind(c.administrateur.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, \
             motif_code, cree_le) VALUES ($1, $2, $3, 'refusee', 'autre', now())",
        )
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(piece)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    for table in ["depot_portail", "suivi_piece_portail", "traitement_piece"] {
        assert_eq!(
            pieces_lues(&portail, table, &c, c1.uuid()).await,
            BTreeSet::from([p1]),
            "{table} : le client 1 ne lit que ses pièces"
        );
        assert_eq!(
            pieces_lues(&portail, table, &c, c2.uuid()).await,
            BTreeSet::from([p2]),
            "{table} : le client 2 ne lit que ses pièces"
        );
        // Sans utilisateur en contexte : rien.
        let mut tx = portail.begin().await.unwrap();
        contexte(
            &mut tx,
            Some(c.cabinet.uuid()),
            Some(c.dossier.uuid()),
            None,
        )
        .await;
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(n, 0, "{table} sans utilisateur en contexte");
    }
    // Le cabinet voit tout (suivi, traitement) et, du registre, les seuls identifiants.
    for table in ["depot_portail", "suivi_piece_portail", "traitement_piece"] {
        assert_eq!(
            pieces_lues(&e.application, table, &c, c.administrateur.uuid()).await,
            BTreeSet::from([p1, p2]),
            "{table} : le cabinet voit les deux"
        );
    }
    let mut tx = e.application.begin().await.unwrap();
    contexte(
        &mut tx,
        Some(c.cabinet.uuid()),
        Some(c.dossier.uuid()),
        None,
    )
    .await;
    let r = sqlx::query("SELECT cle, empreinte FROM depot_portail")
        .execute(&mut *tx)
        .await;
    refus(r, "clé d'idempotence lue par le cabinet", &["42501"]);
}

#[tokio::test]
async fn le_decompte_des_depots_du_dossier_est_anonyme_pour_les_autres_clients() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet A").await;
    let c1 = client_de(&e.admin, &c).await;
    let c2 = client_de(&e.admin, &c).await;
    let p1 = depot_sous_portail(&c, c1).await;
    let portail = pool_sous_role(ROLE_PORTAIL).await;
    let sous = |user: Uuid| {
        let pool = portail.clone();
        let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos), Some(user)).await;
            tx
        }
    };
    // Le client 1 inscrit son dépôt au décompte (comme le fait la route), l'heure arrondie.
    let mut tx = sous(c1.uuid()).await;
    sqlx::query(
        "INSERT INTO depot_portail_decompte (cabinet_id, dossier_id, heure) \
         VALUES ($1, $2, date_trunc('hour', now(), 'UTC'))",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // Une heure non arrondie est refusée : le décompte ne donne pas l'instant d'un dépôt.
    let mut tx = sous(c1.uuid()).await;
    let r = sqlx::query(
        "INSERT INTO depot_portail_decompte (cabinet_id, dossier_id, heure) VALUES ($1, $2, now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .execute(&mut *tx)
    .await;
    refus(r, "décompte à l'instant exact", CHECK);
    drop(tx);
    // Le client 2 lit tout le décompte du dossier (c'est son usage : le plafond) : une ligne, sans
    // pièce ni déposant, et rien qui permette de retrouver la pièce du client 1.
    let colonnes: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns \
         WHERE table_name = 'depot_portail_decompte' ORDER BY ordinal_position",
    )
    .fetch_all(&e.admin)
    .await
    .unwrap();
    assert_eq!(colonnes, ["cabinet_id", "dossier_id", "id", "heure"]);
    let mut tx = sous(c2.uuid()).await;
    let lignes: Vec<(Uuid, time::OffsetDateTime)> =
        sqlx::query_as("SELECT id, heure FROM depot_portail_decompte")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(lignes.len(), 1);
    assert_ne!(lignes[0].0, p1, "la clé de substitution n'est pas la pièce");
    assert_eq!(
        (
            lignes[0].1.minute(),
            lignes[0].1.second(),
            lignes[0].1.nanosecond()
        ),
        (0, 0, 0)
    );
    // Les dépôts eux-mêmes restent invisibles du client 2.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM depot_portail")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // Aucun droit d'écriture autre que l'ajout : ni modification ni suppression.
    let r = sqlx::query("DELETE FROM depot_portail_decompte")
        .execute(&mut *tx)
        .await;
    refus(r, "suppression du décompte", &["42501"]);
}
