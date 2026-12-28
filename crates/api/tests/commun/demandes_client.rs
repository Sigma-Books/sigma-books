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
            r#"{"client":"00000000-0000-4000-8000-000000000001","nature":"mouvements","lignes":[],"cle":"00000000-0000-4000-8000-000000000002"}"#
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
    tx.commit().await.unwrap();
    affecter(admin, cabinet, dossier, client, cree_par).await;
    client
}

/// Affecte `client` (déjà membre du cabinet) au dossier `dossier`.
pub async fn affecter(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    client: IdUtilisateur,
    cree_par: IdUtilisateur,
) {
    sqlx::query(
        "INSERT INTO acces_client (cabinet_id, dossier_id, id, utilisateur_id, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(Uuid::new_v4())
    .bind(client.uuid())
    .bind(cree_par.uuid())
    .execute(admin)
    .await
    .unwrap();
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
    // Une seule transaction : les lignes d'une demande ne s'ajoutent qu'à sa création (`0671`).
    let mut tx = admin.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO demande_client (cabinet_id, dossier_id, id, utilisateur_id, nature, cree_le, \
                                     cree_par, cle, empreinte) \
         VALUES ($1, $2, $3, $4, 'mouvements', now(), $5, gen_random_uuid(), \
                 sha256(decode(md5(random()::text), 'hex')))",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(client.uuid())
    .bind(auteur.uuid())
    .execute(&mut *tx)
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
    .execute(&mut *tx)
    .await
    .expect("ligne de demande de test");
    tx.commit().await.unwrap();
    id
}

/// État de la dernière proposition d'une ligne de relevé, pour les tests (insérée par le
/// super-utilisateur, sans passer par la route des propositions).
pub enum Proposition {
    /// Contrepartie sur le compte d'attente, brouillon encore au brouillard : « à justifier ».
    AttenteBrouillon,
    /// Contrepartie sur le compte d'attente, écriture validée : encore « à justifier » (L3).
    AttenteValidee(Uuid),
    /// Contrepartie sur le compte d'attente, brouillon disparu : abandonnée, plus à justifier.
    AttenteAbandonnee,
    /// Proposition d'une règle du dossier (`regle`) : la ligne a une vraie contrepartie.
    Regle(Uuid),
}

/// Inscrit la proposition `p` pour `ligne` ; rend l'identifiant du brouillon cité.
pub async fn proposer(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    ligne: Uuid,
    p: &Proposition,
) -> Uuid {
    let brouillon = match p {
        Proposition::AttenteValidee(ecriture) => *ecriture,
        _ => Uuid::new_v4(),
    };
    if matches!(p, Proposition::AttenteBrouillon | Proposition::Regle(_)) {
        let journal: Uuid =
            sqlx::query_scalar("SELECT id FROM journal WHERE dossier_id = $1 AND code = $2")
                .bind(dossier.uuid())
                .bind(super::brouillard::journal_de_saisie())
                .fetch_one(admin)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO brouillon (cabinet_id, dossier_id, id, journal_id, date_comptable, \
                                    libelle, cree_par, cree_le, modifie_par, modifie_le, \
                                    devise_tenue, decimales_tenue) \
             VALUES ($1, $2, $3, $4, current_date, 'Proposition de test', $5, now(), $5, now(), \
                     'XOF', 0)",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(brouillon)
        .bind(journal)
        .bind(auteur.uuid())
        .execute(admin)
        .await
        .expect("brouillon de test");
    }
    let (nature, regle) = match p {
        Proposition::Regle(r) => ("regle", Some(*r)),
        _ => ("attente", None),
    };
    sqlx::query(
        "INSERT INTO proposition_releve (cabinet_id, dossier_id, id, ligne_releve_id, \
                                         brouillon_id, nature, regle_id, regle_version, cree_par, \
                                         cree_le) \
         VALUES ($1, $2, gen_random_uuid(), $3, $4, $5, $6, CASE WHEN $6::uuid IS NULL THEN NULL \
                 ELSE 1 END, $7, clock_timestamp())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(ligne)
    .bind(brouillon)
    .bind(nature)
    .bind(regle)
    .bind(auteur.uuid())
    .execute(admin)
    .await
    .expect("proposition de test");
    brouillon
}
