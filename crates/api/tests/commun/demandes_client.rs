//! Aides de test des demandes au client (L4, PR 13b-1) : un client affecté et une demande réelle
//! par dossier de test (sous-ressource `{demande_client}`), et le corps des mutations du module.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use api::base::{IdCabinet, IdDossier, IdUtilisateur};
use sqlx::PgPool;
use uuid::Uuid;

/// Corps d'exemple des mutations du module (`commun::serveur::corps_de`) : une demande **invalide**
/// (aucune ligne), refusée (400) pour qui a le droit, sans rien écrire ; l'annulation n'a pas de
/// corps. Les créations réelles sont dans `tests/demandes_client.rs`.
pub fn corps(cas: api::serveur::routes::demandes_client::Cas) -> &'static str {
    use api::serveur::routes::demandes_client::Cas;
    match cas {
        Cas::Creer => {
            r#"{"client":"00000000-0000-4000-8000-000000000001","nature":"mouvements","lignes":[]}"#
        }
        Cas::Lister | Cas::Lire | Cas::Annuler => "",
    }
}

/// Client du cabinet (compte de portail), affecté au dossier.
pub async fn client(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    cree_par: IdUtilisateur,
) -> IdUtilisateur {
    let client = IdUtilisateur::nouveau();
    let mut tx = admin.begin().await.unwrap();
    super::creer_utilisateur(&mut tx, client, "Dirigeant client").await;
    sqlx::query("UPDATE utilisateur SET portail = true WHERE id = $1")
        .bind(client.uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    super::ajouter_membre(&mut tx, cabinet, client, "client").await;
    sqlx::query(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(client.uuid())
    .bind(cree_par.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    client
}

/// Inscrit une demande ouverte de la ligne `ligne` à `client` (super-utilisateur : le test
/// n'exerce pas la route). Rend son identifiant.
pub async fn doter(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    client: IdUtilisateur,
    ligne: Uuid,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO demande_client (cabinet_id, dossier_id, id, utilisateur_id, nature, cree_le, \
                                     cree_par) VALUES ($1, $2, $3, $4, 'mouvements', now(), $5)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(client.uuid())
    .bind(auteur.uuid())
    .execute(admin)
    .await
    .expect("demande de test");
    sqlx::query(
        "INSERT INTO demande_client_ligne (cabinet_id, dossier_id, demande_id, utilisateur_id, rang, \
                                           ligne_releve_id, date, montant, libelle) \
         SELECT $1, $2, $3, $4, 1, l.id, l.date, l.montant, 'Mouvement de test' \
           FROM ligne_releve l WHERE l.cabinet_id = $1 AND l.dossier_id = $2 AND l.id = $5",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(client.uuid())
    .bind(ligne)
    .execute(admin)
    .await
    .expect("ligne de demande de test");
    id
}
