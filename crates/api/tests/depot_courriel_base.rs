//! Dépôt par courriel (L4 PR 14b-2a ; ADR 0044 amendements du 2026-12-23 et du 2026-12-24) :
//! garde-fous **de la base**, éprouvés sous les rôles réels (`sigma_courriel`, `sigma_application`,
//! `sigma_ia`, `sigma_portail`, jamais le super-utilisateur pour la décision) : la recherche de
//! l'adresse par son empreinte (politique porteur) sans jamais lire la colonne, l'isolation entre
//! dossiers d'un même cabinet et entre cabinets, l'ajout seul, les déclencheurs de garde (source,
//! nature, adresse vivante, registre, traitement, tâche), la file transitoire et ses compteurs.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod commun;

use std::fmt::Write as _;

use commun::{
    CabinetTest, ROLE_COURRIEL, ROLE_IA, ROLE_PORTAIL, code_sql, creer_cabinet, env, pool_sous_role,
};
use sqlx::postgres::PgQueryResult;
use sqlx::{Acquire, AssertSqlSafe, PgConnection, PgPool};
use uuid::Uuid;

const REFUSE: &str = "42501";

fn empreinte_neuve() -> Vec<u8> {
    let mut e = Uuid::new_v4().as_bytes().to_vec();
    e.extend_from_slice(Uuid::new_v4().as_bytes());
    e
}

async fn contexte(tx: &mut PgConnection, cabinet: Option<Uuid>, dossier: Option<Uuid>) {
    let texte = |u: Option<Uuid>| u.map_or_default(|u| u.to_string());
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true)",
    )
    .bind(texte(cabinet))
    .bind(texte(dossier))
    .execute(tx)
    .await
    .unwrap();
}

async fn presenter(tx: &mut PgConnection, empreinte_hex: &str) {
    sqlx::query("SELECT set_config('sigma.jeton_adresse', $1, true)")
        .bind(empreinte_hex)
        .execute(tx)
        .await
        .unwrap();
}

async fn travail(tx: &mut PgConnection) {
    sqlx::query("SELECT set_config('sigma.travail', 'courriel', true)")
        .execute(tx)
        .await
        .unwrap();
}

fn refus(r: Result<PgQueryResult, sqlx::Error>, quoi: &str, codes: &[&str]) {
    let e = r.expect_err(quoi);
    let code = code_sql(&e);
    assert!(
        code.as_deref().is_some_and(|c| codes.contains(&c)),
        "{quoi} : {e} ({code:?})"
    );
}

/// Adresse de dépôt d'un dossier (super-utilisateur : mise en place seulement). Rend son
/// identifiant et son empreinte en hexadécimal.
async fn adresse(admin: &PgPool, c: &CabinetTest, dossier: Uuid, vivante: bool) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let empreinte = empreinte_neuve();
    sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par, \
         revoquee_le, revoquee_par, motif_revocation) \
         VALUES ($1, $2, $3, $4, now(), $5, CASE WHEN $6 THEN NULL ELSE now() END, \
                 CASE WHEN $6 THEN NULL ELSE $5 END, CASE WHEN $6 THEN NULL ELSE 'revoquee' END)",
    )
    .bind(c.cabinet.uuid())
    .bind(dossier)
    .bind(id)
    .bind(&empreinte)
    .bind(c.administrateur.uuid())
    .bind(vivante)
    .execute(admin)
    .await
    .unwrap();
    let hex = empreinte.iter().fold(String::new(), |mut h, o| {
        write!(h, "{o:02x}").unwrap();
        h
    });
    (id, hex)
}

async fn technique(admin: &PgPool) -> Uuid {
    sqlx::query_scalar("SELECT id FROM utilisateur WHERE technique = 'depot_courriel'")
        .fetch_one(admin)
        .await
        .unwrap()
}

const INSERT_COURRIEL: &str = "INSERT INTO courriel_recu (cabinet_id, dossier_id, id, adresse_id, \
     recu_le, issue, empreinte, spf, dkim, dmarc, pieces_deposees) \
     VALUES ($1, $2, $3, $4, now(), $5, $6, 'pass', 'pass', 'pass', $7)";

async fn inserer_courriel(
    tx: &mut PgConnection,
    cabinet: Uuid,
    dossier: Uuid,
    adresse: Uuid,
    issue: &str,
    empreinte: Option<&[u8]>,
    pieces: i32,
) -> Result<(Uuid, PgQueryResult), sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query(INSERT_COURRIEL)
        .bind(cabinet)
        .bind(dossier)
        .bind(id)
        .bind(adresse)
        .bind(issue)
        .bind(empreinte)
        .bind(pieces)
        .execute(tx)
        .await
        .map(|r| (id, r))
}

const INSERT_PIECE: &str = "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, \
     taille, empreinte, cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le, \
     source) VALUES ($1, $2, $3, $4, 'application/pdf', 10, $5, $6, 'v', \
     now() + interval '11 years', $7, now(), $8)";

async fn inserer_piece(
    tx: &mut PgConnection,
    c: &CabinetTest,
    piece: Uuid,
    nature: &str,
    par: Uuid,
    source: Option<&str>,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(INSERT_PIECE)
        .bind(c.cabinet.uuid())
        .bind(c.dossier.uuid())
        .bind(piece)
        .bind(nature)
        .bind(empreinte_neuve())
        .bind(format!("{}/{}/{}", c.cabinet, c.dossier, Uuid::new_v4()))
        .bind(par)
        .bind(source)
        .execute(tx)
        .await
}

async fn inserer_registre(
    tx: &mut PgConnection,
    c: &CabinetTest,
    courriel: Uuid,
    rang: i32,
    piece: Uuid,
    par: Uuid,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO courriel_recu_piece (cabinet_id, dossier_id, courriel_id, rang, verdict, nom, \
         empreinte, type_contenu, taille, piece_id, source, deposee_par) \
         VALUES ($1, $2, $3, $4, 'deposee', 'facture.pdf', $5, 'application/pdf', 10, $6, \
                 'courriel', $7)",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(courriel)
    .bind(rang)
    .bind(empreinte_neuve())
    .bind(piece)
    .bind(par)
    .execute(tx)
    .await
}

async fn reception(tx: &mut PgConnection, c: &CabinetTest, piece: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
         cree_le) VALUES ($1, $2, $3, 1, 1, 'recue', now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(piece)
    .execute(tx)
    .await
    .map(|_| ())
}

async fn analyse(
    tx: &mut PgConnection,
    c: &CabinetTest,
    nature: &str,
    sujet: &str,
    objet: Uuid,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, cree_le, \
         prochaine_tentative) VALUES ($1, $2, $3, $4, $5, $6, 'en_attente', now(), now())",
    )
    .bind(Uuid::new_v4())
    .bind(nature)
    .bind(sujet)
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(objet)
    .execute(tx)
    .await
}

// --- Recherche de l'adresse : politique porteur ---------------------------------------------

#[tokio::test]
async fn l_adresse_se_trouve_par_son_empreinte_sans_jamais_etre_lue() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel A").await;
    let autre = creer_cabinet(&e.admin, "Cabinet courriel B").await;
    let (id_1, hex_1) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let (id_2, hex_2) = adresse(&e.admin, &c, c.autre_dossier.uuid(), true).await;
    let (_id_3, _) = adresse(&e.admin, &autre, autre.dossier.uuid(), true).await;
    let (id_fermee, hex_fermee) = adresse(&e.admin, &c, c.dossier.uuid(), false).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;

    // Sans réglage : aucune ligne, quel que soit le contexte absent.
    let mut tx = pool.begin().await.unwrap();
    let lignes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM adresse_depot")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(lignes, Vec::<Uuid>::new());
    tx.rollback().await.unwrap();

    // Avec l'empreinte du premier dossier : cette seule ligne, quatre colonnes, ni cabinet ni
    // dossier en contexte. Celles du second dossier (même cabinet), d'un autre cabinet et
    // l'adresse fermée du même dossier restent invisibles.
    let mut tx = pool.begin().await.unwrap();
    presenter(&mut tx, &hex_1).await;
    let lignes: Vec<(Uuid, Uuid, Uuid, Option<time::OffsetDateTime>)> =
        sqlx::query_as("SELECT cabinet_id, dossier_id, id, revoquee_le FROM adresse_depot")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(lignes.len(), 1);
    assert_eq!(
        (lignes[0].0, lignes[0].1, lignes[0].2),
        (c.cabinet.uuid(), c.dossier.uuid(), id_1)
    );
    assert!(lignes[0].3.is_none());
    // Jamais l'empreinte : ni `SELECT *`, ni la colonne, ni un filtre qui la sonde (42501 :
    // sinon, un rôle compromis la lirait bit à bit par des comparaisons).
    refus(
        sqlx::query("SELECT * FROM adresse_depot")
            .execute(&mut *tx)
            .await,
        "SELECT *",
        &[REFUSE],
    );
    tx.rollback().await.unwrap();
    for requete in [
        "SELECT jeton_hache FROM adresse_depot",
        "SELECT id FROM adresse_depot WHERE jeton_hache IS NOT NULL",
        "SELECT id FROM adresse_depot ORDER BY jeton_hache",
        "SELECT length(jeton_hache) FROM adresse_depot",
    ] {
        let mut tx = pool.begin().await.unwrap();
        presenter(&mut tx, &hex_1).await;
        refus(
            sqlx::query(requete).execute(&mut *tx).await,
            requete,
            &[REFUSE],
        );
        tx.rollback().await.unwrap();
    }

    // Une adresse fermée se trouve aussi (le webhook la consigne `adresse_revoquee`), avec sa date.
    let mut tx = pool.begin().await.unwrap();
    presenter(&mut tx, &hex_fermee).await;
    let (id, fermee): (Uuid, bool) =
        sqlx::query_as("SELECT id, revoquee_le IS NOT NULL FROM adresse_depot")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!((id, fermee), (id_fermee, true));
    tx.rollback().await.unwrap();

    // L'empreinte d'un autre dossier ne rend que celui-là ; une empreinte inconnue, rien.
    let mut tx = pool.begin().await.unwrap();
    presenter(&mut tx, &hex_2).await;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM adresse_depot")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(ids, [id_2]);
    presenter(&mut tx, &"00".repeat(32)).await;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM adresse_depot")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(ids, Vec::<Uuid>::new());
    tx.rollback().await.unwrap();

    // Le porteur ne modifie rien : ni mise à jour, ni insertion, ni suppression.
    for requete in [
        "UPDATE adresse_depot SET revoquee_le = now()",
        "DELETE FROM adresse_depot",
    ] {
        let mut tx = pool.begin().await.unwrap();
        presenter(&mut tx, &hex_1).await;
        refus(
            sqlx::query(requete).execute(&mut *tx).await,
            requete,
            &[REFUSE],
        );
        tx.rollback().await.unwrap();
    }
}

#[tokio::test]
async fn le_contexte_de_dossier_ne_montre_que_les_adresses_de_ce_dossier() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel contexte").await;
    let (id_1, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let (_id_2, _) = adresse(&e.admin, &c, c.autre_dossier.uuid(), true).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(c.cabinet.uuid()), Some(c.dossier.uuid())).await;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM adresse_depot")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(ids, [id_1]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn un_reglage_mal_forme_est_une_erreur_et_non_une_ligne() {
    let e = env().await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    // Le code ne pose que l'hexadécimal d'une empreinte qu'il a calculée ; un réglage qui n'est pas
    // de l'hexadécimal fait échouer la requête (jamais une ligne ni un « tout voir »).
    for valeur in ["zz", "abc", "0g"] {
        let mut tx = pool.begin().await.unwrap();
        presenter(&mut tx, valeur).await;
        let r = sqlx::query("SELECT id FROM adresse_depot")
            .fetch_all(&mut *tx)
            .await;
        assert!(r.is_err(), "{valeur}");
    }
    drop(e);
}

#[tokio::test]
async fn les_autres_roles_ne_lisent_pas_l_empreinte_meme_en_la_presentant() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel autres rôles").await;
    let (_, hex) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let ia = pool_sous_role(ROLE_IA).await;
    let portail = pool_sous_role(ROLE_PORTAIL).await;
    for pool in [&e.application, &ia, &portail] {
        let mut tx = pool.begin().await.unwrap();
        presenter(&mut tx, &hex).await;
        refus(
            sqlx::query("SELECT jeton_hache FROM adresse_depot")
                .execute(&mut *tx)
                .await,
            "lecture de l'empreinte",
            &[REFUSE],
        );
        tx.rollback().await.unwrap();
    }
    // `sigma_ia` et `sigma_portail` n'ont aucun droit sur la table, même en la présentant.
    for pool in [&ia, &portail] {
        let mut tx = pool.begin().await.unwrap();
        presenter(&mut tx, &hex).await;
        refus(
            sqlx::query("SELECT id FROM adresse_depot")
                .execute(&mut *tx)
                .await,
            "lecture de l'adresse",
            &[REFUSE],
        );
        tx.rollback().await.unwrap();
    }
}

// --- Courriels reçus ------------------------------------------------------------------------

#[tokio::test]
async fn un_courriel_recu_s_ecrit_dans_le_dossier_du_contexte_et_ne_se_modifie_pas() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel reçu").await;
    let (adresse_id, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
    let empreinte = empreinte_neuve();

    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    let (id, _) = inserer_courriel(
        &mut tx,
        cab,
        dos,
        adresse_id,
        "sans_piece",
        Some(&empreinte),
        0,
    )
    .await
    .unwrap();
    // Rejeu : même empreinte sur la même adresse.
    let mut sp = tx.begin().await.unwrap();
    refus(
        inserer_courriel(
            &mut sp,
            cab,
            dos,
            adresse_id,
            "sans_piece",
            Some(&empreinte),
            0,
        )
        .await
        .map(|(_, r)| r),
        "rejeu",
        &["23505"],
    );
    sp.rollback().await.unwrap();
    tx.commit().await.unwrap();

    // Ajout seul : ni UPDATE ni DELETE, pour ce rôle comme pour l'application.
    for requete in [
        "UPDATE courriel_recu SET marque = true",
        "DELETE FROM courriel_recu",
        "UPDATE courriel_recu_piece SET nom = 'x'",
        "DELETE FROM courriel_recu_piece",
    ] {
        for pool in [&pool, &e.application] {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos)).await;
            refus(
                sqlx::query(requete).execute(&mut *tx).await,
                requete,
                &[REFUSE],
            );
            tx.rollback().await.unwrap();
        }
    }

    // La RLS borne la lecture au dossier du contexte ; un autre dossier (même cabinet) ne voit rien.
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(c.autre_dossier.uuid())).await;
    let lignes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM courriel_recu")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(lignes, Vec::<Uuid>::new());
    // … ni n'y écrit (la politique vérifie cabinet ET dossier).
    refus(
        inserer_courriel(
            &mut tx,
            cab,
            dos,
            adresse_id,
            "sans_piece",
            Some(&empreinte_neuve()),
            0,
        )
        .await
        .map(|(_, r)| r),
        "écriture hors du dossier du contexte",
        &[REFUSE, "23514"],
    );
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    let lignes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM courriel_recu")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(lignes, [id]);
    tx.rollback().await.unwrap();

    // Aucun droit pour le rôle applicatif, l'IA et le portail.
    let ia = pool_sous_role(ROLE_IA).await;
    let portail = pool_sous_role(ROLE_PORTAIL).await;
    for pool in [&e.application, &ia, &portail] {
        let mut tx = pool.begin().await.unwrap();
        contexte(&mut tx, Some(cab), Some(dos)).await;
        for table in [
            "courriel_recu",
            "courriel_recu_piece",
            "courriel_attente",
            "courriel_compteur",
        ] {
            refus(
                sqlx::query(AssertSqlSafe(format!("SELECT 1 FROM {table}")))
                    .execute(&mut *tx)
                    .await,
                table,
                &[REFUSE],
            );
            // Une erreur annule la transaction : on en rouvre une.
            tx.rollback().await.unwrap();
            tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos)).await;
        }
        tx.rollback().await.unwrap();
    }
}

#[tokio::test]
async fn l_issue_du_courriel_suit_l_etat_reel_de_l_adresse() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel état").await;
    let (vivante, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let (fermee, _) = adresse(&e.admin, &c, c.dossier.uuid(), false).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
    let essai = |adresse_id: Uuid, issue: &'static str, empreinte: Option<Vec<u8>>, pieces: i32| {
        let pool = pool.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos)).await;
            inserer_courriel(
                &mut tx,
                cab,
                dos,
                adresse_id,
                issue,
                empreinte.as_deref(),
                pieces,
            )
            .await
            .map(|(_, r)| r)
        }
    };
    // Une adresse fermée ne reçoit aucun dépôt, quelle que soit l'issue annoncée.
    for issue in ["depose", "sans_piece", "quota", "verdict_rejete"] {
        refus(
            essai(
                fermee,
                issue,
                Some(empreinte_neuve()),
                i32::from(issue == "depose"),
            )
            .await,
            issue,
            &["23514", "P0001"],
        );
    }
    // Une adresse vivante n'est pas consignée « révoquée ».
    refus(
        essai(vivante, "adresse_revoquee", None, 0).await,
        "vivante révoquée",
        &["23514", "P0001"],
    );
    // Les deux cas conformes passent ; la trace d'une adresse fermée ne porte rien du message.
    essai(vivante, "sans_piece", Some(empreinte_neuve()), 0)
        .await
        .unwrap();
    essai(fermee, "adresse_revoquee", None, 0).await.unwrap();
    refus(
        essai(fermee, "adresse_revoquee", Some(empreinte_neuve()), 0).await,
        "adresse fermée avec empreinte de message",
        &["23514"],
    );
    // Une adresse introuvable dans le contexte est refusée (23503 : clé étrangère ; la ligne
    // d'une autre adresse n'est pas celle du dossier).
    refus(
        essai(Uuid::new_v4(), "sans_piece", Some(empreinte_neuve()), 0).await,
        "adresse inconnue",
        &["23503", "23514", "P0001"],
    );
}

// --- Pièces : gardes du rôle ----------------------------------------------------------------

#[tokio::test]
async fn le_depot_d_une_piece_du_courriel_suit_la_chaine_complete() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel dépôt").await;
    let (adresse_id, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let technique = technique(&e.admin).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());

    // Source inadmise, nature interne, ou source posée par un autre rôle : refusées.
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    for source in [None, Some("cabinet"), Some("portail")] {
        let mut sp = tx.begin().await.unwrap();
        refus(
            inserer_piece(&mut sp, &c, Uuid::new_v4(), "externe", technique, source).await,
            "source étrangère",
            &["23514", "P0001"],
        );
        sp.rollback().await.unwrap();
    }
    let mut sp = tx.begin().await.unwrap();
    refus(
        inserer_piece(
            &mut sp,
            &c,
            Uuid::new_v4(),
            "interne",
            technique,
            Some("courriel"),
        )
        .await,
        "pièce interne",
        &["23514", "P0001"],
    );
    sp.rollback().await.unwrap();
    tx.rollback().await.unwrap();
    for role in [
        &e.application,
        &pool_sous_role(ROLE_PORTAIL).await,
        &pool_sous_role(ROLE_IA).await,
    ] {
        let mut tx = role.begin().await.unwrap();
        contexte(&mut tx, Some(cab), Some(dos)).await;
        let r = inserer_piece(
            &mut tx,
            &c,
            Uuid::new_v4(),
            "externe",
            technique,
            Some("courriel"),
        )
        .await;
        let e = r.expect_err("source courriel posée par un autre rôle");
        assert!(
            matches!(code_sql(&e).as_deref(), Some("23514" | "P0001" | "42501")),
            "{e}"
        );
    }

    // Chaîne complète : courriel reçu, pièce, registre, première ligne de traitement, tâche d'analyse.
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    let (courriel, _) = inserer_courriel(
        &mut tx,
        cab,
        dos,
        adresse_id,
        "depose",
        Some(&empreinte_neuve()),
        1,
    )
    .await
    .unwrap();
    let piece = Uuid::new_v4();
    inserer_piece(&mut tx, &c, piece, "externe", technique, Some("courriel"))
        .await
        .unwrap();
    inserer_registre(&mut tx, &c, courriel, 2, piece, technique)
        .await
        .unwrap();
    reception(&mut tx, &c, piece).await.unwrap();
    analyse(&mut tx, &c, "analyse", "piece", piece)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Aucune lecture de `piece` ni de la file : ni les siennes, ni celles des autres.
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    for table in [
        "piece",
        "tache",
        "utilisateur",
        "appartenance",
        "ecriture_validee",
    ] {
        let mut sp = tx.begin().await.unwrap();
        refus(
            sqlx::query(AssertSqlSafe(format!("SELECT 1 FROM {table}")))
                .execute(&mut *sp)
                .await,
            table,
            &[REFUSE],
        );
        sp.rollback().await.unwrap();
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn une_piece_du_courriel_sans_registre_n_est_pas_validee() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel sans registre").await;
    let (adresse_id, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let technique = technique(&e.admin).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    inserer_courriel(
        &mut tx,
        cab,
        dos,
        adresse_id,
        "depose",
        Some(&empreinte_neuve()),
        1,
    )
    .await
    .unwrap();
    inserer_piece(
        &mut tx,
        &c,
        Uuid::new_v4(),
        "externe",
        technique,
        Some("courriel"),
    )
    .await
    .unwrap();
    let e = tx
        .commit()
        .await
        .expect_err("pièce sans registre de réception");
    assert!(
        matches!(code_sql(&e).as_deref(), Some("23514" | "P0001")),
        "{e}"
    );
}

#[tokio::test]
async fn le_traitement_et_la_tache_du_courriel_sont_bornes_a_ses_pieces() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel bornes").await;
    let (adresse_id, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let technique = technique(&e.admin).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());

    // Une pièce du cabinet (posée par le super-utilisateur) : le rôle du courriel n'en reçoit ni
    // n'en planifie aucune.
    let autre = Uuid::new_v4();
    sqlx::query(INSERT_PIECE)
        .bind(cab)
        .bind(dos)
        .bind(autre)
        .bind("externe")
        .bind(empreinte_neuve())
        .bind(format!("{cab}/{dos}/{}", Uuid::new_v4()))
        .bind(c.administrateur.uuid())
        .bind("cabinet")
        .execute(&e.admin)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    let mut sp = tx.begin().await.unwrap();
    assert!(
        reception(&mut sp, &c, autre).await.is_err(),
        "traitement d'une pièce étrangère"
    );
    sp.rollback().await.unwrap();
    for (nature, sujet) in [
        ("analyse", "piece"),
        ("notification", "temoin"),
        ("analyse", "autre"),
    ] {
        let mut sp = tx.begin().await.unwrap();
        assert!(
            analyse(&mut sp, &c, nature, sujet, autre).await.is_err(),
            "{nature} {sujet}"
        );
        sp.rollback().await.unwrap();
    }
    // Sur sa propre pièce : seule la première ligne `recue` est admise.
    let (courriel, _) = inserer_courriel(
        &mut tx,
        cab,
        dos,
        adresse_id,
        "depose",
        Some(&empreinte_neuve()),
        1,
    )
    .await
    .unwrap();
    let piece = Uuid::new_v4();
    inserer_piece(&mut tx, &c, piece, "externe", technique, Some("courriel"))
        .await
        .unwrap();
    inserer_registre(&mut tx, &c, courriel, 1, piece, technique)
        .await
        .unwrap();
    let mut sp = tx.begin().await.unwrap();
    refus(
        sqlx::query(
            "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
             cree_le) VALUES ($1, $2, $3, 1, 1, 'analysee', now())",
        )
        .bind(cab)
        .bind(dos)
        .bind(piece)
        .execute(&mut *sp)
        .await,
        "première ligne autre que recue",
        &["23514", "P0001"],
    );
    sp.rollback().await.unwrap();
    reception(&mut tx, &c, piece).await.unwrap();
    tx.commit().await.unwrap();
}

// --- File transitoire et compteurs ----------------------------------------------------------

const INSERT_ATTENTE: &str = "INSERT INTO courriel_attente (id, recu_le, jeton_hache, spf, dkim, \
     dmarc, empreinte, taille, corps, prochaine_tentative, expire_le) \
     VALUES ($1, now(), $2, 'pass', 'pass', 'pass', $3, 5, 'hello'::bytea, now(), \
             now() + interval '1 day')";

async fn inserer_attente(
    tx: &mut PgConnection,
    id: Uuid,
    jeton: &[u8],
    empreinte: &[u8],
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(INSERT_ATTENTE)
        .bind(id)
        .bind(jeton)
        .bind(empreinte)
        .execute(tx)
        .await
}

#[tokio::test]
async fn la_file_ne_s_ouvre_qu_au_reglage_de_travail_et_sans_cabinet() {
    let e = env().await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;

    // Sans réglage, ou avec un cabinet en contexte : refusé par la RLS.
    let mut tx = pool.begin().await.unwrap();
    refus(
        inserer_attente(
            &mut tx,
            Uuid::new_v4(),
            &empreinte_neuve(),
            &empreinte_neuve(),
        )
        .await,
        "sans réglage de travail",
        &[REFUSE],
    );
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    contexte(&mut tx, Some(Uuid::new_v4()), None).await;
    refus(
        inserer_attente(
            &mut tx,
            Uuid::new_v4(),
            &empreinte_neuve(),
            &empreinte_neuve(),
        )
        .await,
        "avec un cabinet en contexte",
        &[REFUSE],
    );
    tx.rollback().await.unwrap();

    // Avec le réglage : ajout, prise (colonnes de prise seulement), suppression.
    let id = Uuid::new_v4();
    let jeton = empreinte_neuve();
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    sqlx::query(INSERT_ATTENTE)
        .bind(id)
        .bind(&jeton)
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await
        .unwrap();
    // Un message rejoué (même jeton, même empreinte) n'entre pas deux fois.
    let mut sp = tx.begin().await.unwrap();
    let empreinte = empreinte_neuve();
    sqlx::query(INSERT_ATTENTE)
        .bind(Uuid::new_v4())
        .bind(&jeton)
        .bind(&empreinte)
        .execute(&mut *sp)
        .await
        .unwrap();
    refus(
        sqlx::query(INSERT_ATTENTE)
            .bind(Uuid::new_v4())
            .bind(&jeton)
            .bind(&empreinte)
            .execute(&mut *sp)
            .await,
        "rejeu dans la file",
        &["23505"],
    );
    sp.rollback().await.unwrap();
    let mut sp = tx.begin().await.unwrap();
    refus(
        sqlx::query("UPDATE courriel_attente SET corps = 'autre'::bytea, taille = 5 WHERE id = $1")
            .bind(id)
            .execute(&mut *sp)
            .await,
        "modification du corps",
        &[REFUSE],
    );
    sp.rollback().await.unwrap();
    sqlx::query(
        "UPDATE courriel_attente SET etat = 'en_cours', prise = $2, reserve_jusqua = now() + interval '5 minutes', tentatives = 1 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await
    .unwrap();
    let supprimees = sqlx::query("DELETE FROM courriel_attente WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(supprimees, 1);
    tx.commit().await.unwrap();

    // Compteur : incrémenté, jamais supprimé ; code hors liste refusé.
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    for _ in 0..2 {
        sqlx::query(
            "INSERT INTO courriel_compteur (heure, code, nombre) \
             VALUES (date_trunc('hour', now(), 'UTC'), 'rejeu', 1) \
             ON CONFLICT (heure, code) DO UPDATE SET nombre = courriel_compteur.nombre + 1",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    let n: i64 = sqlx::query_scalar(
        "SELECT nombre FROM courriel_compteur \
         WHERE heure = date_trunc('hour', now(), 'UTC') AND code = 'rejeu'",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(n >= 2);
    let mut sp = tx.begin().await.unwrap();
    refus(
        sqlx::query("DELETE FROM courriel_compteur")
            .execute(&mut *sp)
            .await,
        "suppression d'un compteur",
        &[REFUSE],
    );
    sp.rollback().await.unwrap();
    let mut sp = tx.begin().await.unwrap();
    refus(
        sqlx::query(
            "INSERT INTO courriel_compteur (heure, code, nombre) \
             VALUES (date_trunc('hour', now(), 'UTC'), 'adresse_xyz', 1)",
        )
        .execute(&mut *sp)
        .await,
        "code hors liste",
        &["23514"],
    );
    sp.rollback().await.unwrap();
    tx.rollback().await.unwrap();
    drop(e);
}

/// Insère un message de `taille` octets (corps rempli), avec la fin de vie `expire` (expression SQL).
async fn inserer_attente_de(
    tx: &mut PgConnection,
    jeton: &[u8],
    taille: i32,
    expire: &'static str,
) -> Result<PgQueryResult, sqlx::Error> {
    // Texte fixe : seules des constantes du test y entrent (jamais une valeur d'un message).
    let sql = format!(
        "INSERT INTO courriel_attente (id, recu_le, jeton_hache, spf, dkim, dmarc, empreinte, \
         taille, corps, prochaine_tentative, expire_le) \
         VALUES ($1, now(), $2, 'pass', 'pass', 'pass', $3, $4, \
                 convert_to(repeat('a', $4), 'UTF8'), now(), {expire})"
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(Uuid::new_v4())
        .bind(jeton)
        .bind(empreinte_neuve())
        .bind(taille)
        .execute(tx)
        .await
}

#[tokio::test]
async fn la_file_est_bornee_en_taille_en_duree_et_en_volume_par_la_base() {
    let e = env().await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;

    // Taille : au plus 64 Mio par colonne (64 Mio + 1 octet est refusé, quelle que soit la
    // vérification qui échoue la première : taille ou cohérence avec le corps).
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    let jeton = empreinte_neuve();
    refus(
        sqlx::query(
            "INSERT INTO courriel_attente (id, recu_le, jeton_hache, spf, dkim, dmarc, empreinte, \
             taille, corps, prochaine_tentative, expire_le) \
             VALUES ($1, now(), $2, 'pass', 'pass', 'pass', $3, 67108865, 'x'::bytea, now(), \
                     now() + interval '1 day')",
        )
        .bind(Uuid::new_v4())
        .bind(&jeton)
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await,
        "taille au-delà de 64 Mio",
        &["23514"],
    );
    tx.rollback().await.unwrap();

    // Durée de vie : obligatoire, après la réception, au plus sept jours.
    for (expire, quoi) in [
        ("now() - interval '1 minute'", "déjà expiré"),
        ("now() + interval '8 days'", "plus de sept jours"),
    ] {
        let mut tx = pool.begin().await.unwrap();
        travail(&mut tx).await;
        refus(
            inserer_attente_de(&mut tx, &empreinte_neuve(), 5, expire).await,
            quoi,
            &["23514"],
        );
        tx.rollback().await.unwrap();
    }
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    refus(
        sqlx::query(
            "INSERT INTO courriel_attente (id, recu_le, jeton_hache, spf, dkim, dmarc, empreinte, \
             taille, corps, prochaine_tentative) \
             VALUES ($1, now(), $2, 'pass', 'pass', 'pass', $3, 5, 'hello'::bytea, now())",
        )
        .bind(Uuid::new_v4())
        .bind(empreinte_neuve())
        .bind(empreinte_neuve())
        .execute(&mut *tx)
        .await,
        "sans fin de vie",
        &["23502"],
    );
    tx.rollback().await.unwrap();

    // Plafond par jeton : 20 lignes ; la 21e est refusée (SB012), un autre jeton reste servi.
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    let jeton = empreinte_neuve();
    for _ in 0..20 {
        inserer_attente_de(&mut tx, &jeton, 5, "now() + interval '1 day'")
            .await
            .unwrap();
    }
    let mut sp = tx.begin().await.unwrap();
    refus(
        inserer_attente_de(&mut sp, &jeton, 5, "now() + interval '1 day'").await,
        "21e ligne du même jeton",
        &["SB012"],
    );
    sp.rollback().await.unwrap();
    inserer_attente_de(&mut tx, &empreinte_neuve(), 5, "now() + interval '1 day'")
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    // Plafond d'octets par jeton : 128 Mio ; deux messages de 64 Mio, puis plus un octet.
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    let jeton = empreinte_neuve();
    for _ in 0..2 {
        inserer_attente_de(&mut tx, &jeton, 67_108_864, "now() + interval '1 day'")
            .await
            .unwrap();
    }
    let mut sp = tx.begin().await.unwrap();
    refus(
        inserer_attente_de(&mut sp, &jeton, 1, "now() + interval '1 day'").await,
        "octets au-delà de 128 Mio pour un jeton",
        &["SB012"],
    );
    sp.rollback().await.unwrap();
    tx.rollback().await.unwrap();

    // Plafond global d'octets (2 Gio) : NON testé, par choix. Il faudrait écrire 2 Gio de corps
    // dans une base de test (mémoire, WAL, minutes) pour exercer une comparaison que la lecture du
    // déclencheur (`0682`, `octets + NEW.taille > 2147483648`) montre au même titre que celle des
    // 128 Mio par jeton, elle testée ci-dessus avec la même forme. La borne de lignes, elle, l'est.
    //
    // Plafond global : 2 000 lignes (100 jetons de 20), la suivante est refusée (SB011) même pour
    // un jeton neuf. Tout reste dans une transaction annulée : aucune trace pour les autres tests.
    let mut tx = pool.begin().await.unwrap();
    travail(&mut tx).await;
    sqlx::query(
        "INSERT INTO courriel_attente (id, recu_le, jeton_hache, spf, dkim, dmarc, empreinte, \
         taille, corps, prochaine_tentative, expire_le) \
         SELECT gen_random_uuid(), now(), sha256(convert_to('j' || (n / 20), 'UTF8')), 'pass', \
                'pass', 'pass', sha256(convert_to('e' || n, 'UTF8')), 5, 'hello'::bytea, now(), \
                now() + interval '1 day' \
         FROM generate_series(0, 1999) AS n",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let mut sp = tx.begin().await.unwrap();
    refus(
        inserer_attente_de(&mut sp, &empreinte_neuve(), 5, "now() + interval '1 day'").await,
        "plafond global de lignes",
        &["SB011"],
    );
    sp.rollback().await.unwrap();
    tx.rollback().await.unwrap();
    drop(e);
}

/// Le rôle du dépôt par courriel est sans connexion tant qu'aucun mot de passe n'est fourni à
/// l'approvisionnement (`SIGMA_MDP_COURRIEL` absent) : la fonction reste inactive par défaut. Il
/// n'a aucun attribut dangereux et n'est membre d'aucun autre rôle.
#[tokio::test]
async fn le_role_du_courriel_est_sans_connexion_par_defaut() {
    let e = env().await;
    let (connexion, super_, contourne, creer_role, creer_base, replication): (
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
    ) = sqlx::query_as(
        "SELECT rolcanlogin, rolsuper, rolbypassrls, rolcreaterole, rolcreatedb, rolreplication \
         FROM pg_roles WHERE rolname = 'sigma_courriel'",
    )
    .fetch_one(&e.admin)
    .await
    .unwrap();
    // Le test lit la même variable que l'approvisionnement : présente seulement pour une base
    // volontairement dotée d'une connexion.
    assert_eq!(
        connexion,
        std::env::var_os("SIGMA_MDP_COURRIEL").is_some(),
        "sigma_courriel ne doit pouvoir se connecter que si SIGMA_MDP_COURRIEL est fourni"
    );
    assert!(!(super_ || contourne || creer_role || creer_base || replication));
    let appartenances: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.member \
         WHERE r.rolname = 'sigma_courriel'",
    )
    .fetch_one(&e.admin)
    .await
    .unwrap();
    assert_eq!(appartenances, 0, "membre d'un autre rôle");
}

#[tokio::test]
async fn un_message_abandonne_se_consigne_sans_donnee_personnelle_et_ne_bloque_pas_la_relivraison()
{
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel abandon").await;
    let (vivante, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let (fermee, _) = adresse(&e.admin, &c, c.dossier.uuid(), false).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, dos) = (c.cabinet.uuid(), c.dossier.uuid());
    // Rien n'est validé : seule l'acceptation ou le refus de la ligne compte ici.
    let essai = |adresse_id: Uuid,
                 issue: &'static str,
                 motif: Option<&'static str>,
                 empreinte: Option<Vec<u8>>,
                 expediteur: Option<&'static str>,
                 pieces: i32| {
        let pool = pool.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            contexte(&mut tx, Some(cab), Some(dos)).await;
            sqlx::query(
                "INSERT INTO courriel_recu (cabinet_id, dossier_id, id, adresse_id, recu_le, \
                 issue, motif_abandon, empreinte, expediteur, spf, dkim, dmarc, pieces_deposees) \
                 VALUES ($1, $2, $3, $4, now(), $5, $6, $7, $8, 'pass', 'pass', 'pass', $9)",
            )
            .bind(cab)
            .bind(dos)
            .bind(Uuid::new_v4())
            .bind(adresse_id)
            .bind(issue)
            .bind(motif)
            .bind(empreinte)
            .bind(expediteur)
            .bind(pieces)
            .execute(&mut *tx)
            .await
        }
    };
    let empreinte = empreinte_neuve();
    // Les quatre motifs sont admis, sur une adresse vivante comme sur une adresse fermée depuis.
    for motif in ["plafond", "expire", "illisible", "tentatives"] {
        for adresse_id in [vivante, fermee] {
            essai(
                adresse_id,
                "abandonne",
                Some(motif),
                Some(empreinte_neuve()),
                None,
                0,
            )
            .await
            .unwrap();
        }
    }
    // Le motif et l'issue vont ensemble ; un message abandonné n'a rien lu ni déposé.
    refus(
        essai(vivante, "abandonne", None, Some(empreinte_neuve()), None, 0).await,
        "abandonné sans motif",
        &["23514"],
    );
    refus(
        essai(
            vivante,
            "sans_piece",
            Some("expire"),
            Some(empreinte_neuve()),
            None,
            0,
        )
        .await,
        "motif sur une autre issue",
        &["23514"],
    );
    refus(
        essai(vivante, "abandonne", Some("expire"), None, None, 0).await,
        "abandonné sans empreinte",
        &["23514"],
    );
    refus(
        essai(
            vivante,
            "abandonne",
            Some("expire"),
            Some(empreinte_neuve()),
            Some("a@b.c"),
            0,
        )
        .await,
        "abandonné avec expéditeur",
        &["23514"],
    );
    refus(
        essai(
            vivante,
            "abandonne",
            Some("expire"),
            Some(empreinte_neuve()),
            None,
            1,
        )
        .await,
        "abandonné avec une pièce déposée",
        &["23514"],
    );
    refus(
        essai(
            vivante,
            "abandonne",
            Some("n_importe_quoi"),
            Some(empreinte_neuve()),
            None,
            0,
        )
        .await,
        "motif hors liste",
        &["23514"],
    );
    // Un abandon n'entre pas dans l'unicité du rejeu : le même message peut être abandonné puis
    // livré de nouveau et traité ; deux abandons de la même empreinte se consignent aussi.
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(dos)).await;
    for (issue, motif) in [
        ("abandonne", Some("expire")),
        ("abandonne", Some("expire")),
        ("sans_piece", None),
    ] {
        sqlx::query(
            "INSERT INTO courriel_recu (cabinet_id, dossier_id, id, adresse_id, recu_le, issue, \
             motif_abandon, empreinte, spf, dkim, dmarc) \
             VALUES ($1, $2, $3, $4, now(), $5, $6, $7, 'pass', 'pass', 'pass')",
        )
        .bind(cab)
        .bind(dos)
        .bind(Uuid::new_v4())
        .bind(vivante)
        .bind(issue)
        .bind(motif)
        .bind(&empreinte)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn le_rejeu_et_le_cloisonnement_valent_aussi_pour_deux_dossiers_d_un_meme_cabinet() {
    let e = env().await;
    let c = creer_cabinet(&e.admin, "Cabinet courriel deux dossiers").await;
    let (a1, _) = adresse(&e.admin, &c, c.dossier.uuid(), true).await;
    let (a2, _) = adresse(&e.admin, &c, c.autre_dossier.uuid(), true).await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let (cab, d1, d2) = (c.cabinet.uuid(), c.dossier.uuid(), c.autre_dossier.uuid());
    let empreinte = empreinte_neuve();
    // Le même message, reçu sur deux adresses de deux dossiers : deux courriels distincts, chacun
    // dans son dossier (le rejeu est par adresse, jamais entre dossiers).
    for (dossier, adresse_id) in [(d1, a1), (d2, a2)] {
        let mut tx = pool.begin().await.unwrap();
        contexte(&mut tx, Some(cab), Some(dossier)).await;
        inserer_courriel(
            &mut tx,
            cab,
            dossier,
            adresse_id,
            "sans_piece",
            Some(&empreinte),
            0,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    // Une adresse d'un dossier ne reçoit pas de ligne inscrite dans l'autre dossier (clé composite).
    let mut tx = pool.begin().await.unwrap();
    contexte(&mut tx, Some(cab), Some(d1)).await;
    refus(
        inserer_courriel(
            &mut tx,
            cab,
            d1,
            a2,
            "sans_piece",
            Some(&empreinte_neuve()),
            0,
        )
        .await
        .map(|(_, r)| r),
        "adresse d'un autre dossier",
        &["23503", "23514"],
    );
    tx.rollback().await.unwrap();
}
