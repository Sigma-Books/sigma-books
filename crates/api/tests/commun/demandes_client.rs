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
        Cas::Lister
        | Cas::Lire
        | Cas::Annuler
        | Cas::Reponses
        | Cas::Materialiser
        | Cas::Clore
        | Cas::Mouvements => "",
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
    /// Contrepartie sur le compte d'attente, écriture validée (à citer : [`ecriture_attente_de`]) :
    /// « à justifier » tant que l'attente n'est pas soldée par le lettrage (PR 13b-5).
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

/// Désigne, au besoin, le compte d'attente du dossier (rôle `attente_releve`, version 1 : le
/// sous-compte fixe du référentiel de test, [`super::releves::compte_contrepartie`]) puis insère,
/// par le super-utilisateur, une **écriture validée** du jour dont la ligne 1 est sur ce compte
/// (`sens` : `debit` pour une sortie de banque, `credit` pour une entrée) et la ligne 2 sur la
/// caisse, au sens opposé : l'écriture que produit la validation d'une proposition d'attente. Rend
/// son identifiant (à citer par [`Proposition::AttenteValidee`]).
pub async fn ecriture_sur_attente(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    montant: &str,
    sens: &str,
) -> Uuid {
    let attente = super::releves::compte_contrepartie();
    sqlx::query(
        "INSERT INTO compte_role_dossier (cabinet_id, dossier_id, role, version, compte_id, \
                                          cree_par, cree_le) \
         SELECT $1, $2, 'attente_releve', 1, c.id, $4, now() FROM compte c \
          WHERE c.cabinet_id = $1 AND c.dossier_id = $2 AND c.numero = $3 \
            AND NOT EXISTS (SELECT 1 FROM compte_role_dossier r WHERE r.cabinet_id = $1 \
                              AND r.dossier_id = $2 AND r.role = 'attente_releve')",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(&attente)
    .bind(auteur.uuid())
    .execute(admin)
    .await
    .expect("désignation du compte d'attente de test");
    let oppose = if sens == "debit" { "credit" } else { "debit" };
    super::lettrage::ecriture_validee_de(
        admin,
        cabinet,
        dossier,
        auteur,
        super::brouillard::aujourd_hui(),
        &[
            (attente, sens, montant, None),
            (
                super::referentiel::comptes().caisse.to_string(),
                oppose,
                montant,
                None,
            ),
        ],
    )
    .await
}

/// [`ecriture_sur_attente`] pour la ligne de relevé `ligne` : le montant entier de la ligne est
/// sur le compte d'attente (débit pour une sortie, crédit pour une entrée).
pub async fn ecriture_attente_de(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    ligne: Uuid,
) -> Uuid {
    let montant: String =
        sqlx::query_scalar("SELECT abs(montant)::text FROM ligne_releve WHERE id = $1")
            .bind(ligne)
            .fetch_one(admin)
            .await
            .unwrap();
    let sortie: bool = sqlx::query_scalar("SELECT montant < 0 FROM ligne_releve WHERE id = $1")
        .bind(ligne)
        .fetch_one(admin)
        .await
        .unwrap();
    ecriture_sur_attente(
        admin,
        cabinet,
        dossier,
        auteur,
        &montant,
        if sortie { "debit" } else { "credit" },
    )
    .await
}

/// Inscrit, par le super-utilisateur, une réponse du client à la demande `demande` : la pièce
/// interne `reponse-client-v1` construite d'après la demande lue en base (le test n'exerce pas la
/// route) **sous le rôle du portail** (seul à pouvoir écrire une réponse). `texte` répond à chaque mouvement (ou à la question). Rend l'identifiant de la réponse.
#[allow(clippy::too_many_lines)] // Un jeu d'essai linéaire : lecture de la demande, texte canonique, insertion.
pub async fn repondre(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    texte: &str,
) -> Uuid {
    repondre_le(admin, cabinet, dossier, demande, texte, None).await
}

/// Comme [`repondre`], à un instant donné (au lieu de l'instant du système) : pour les tests de
/// fuseau.
#[allow(clippy::too_many_lines)] // Un jeu d'essai linéaire : lecture de la demande, texte canonique, insertion.
pub async fn repondre_le(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    texte: &str,
    a: Option<time::OffsetDateTime>,
) -> Uuid {
    repondre_avec_pieces(admin, cabinet, dossier, demande, texte, a, &[], true).await
}

/// Comme [`repondre_le`], l'archive citant les pièces `jointes` (rang, pièce, empreinte) par la
/// ligne `piece=` du format. `lier` : les liens `reponse_client_jointe` sont écrits dans la même
/// transaction (sinon la contrainte différée de complétude refuse le `COMMIT`).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // Jeu d'essai linéaire.
pub async fn repondre_avec_pieces(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    texte: &str,
    a: Option<time::OffsetDateTime>,
    jointes: &[(u16, Uuid, [u8; 32])],
    lier: bool,
) -> Uuid {
    essayer_repondre_avec_pieces(admin, cabinet, dossier, demande, texte, a, jointes, lier)
        .await
        .expect("réponse de test")
}

/// Comme [`repondre_avec_pieces`], mais rend l'erreur de PostgreSQL (insertion ou `COMMIT`) au lieu
/// de paniquer : pour prouver un refus de la base.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // Jeu d'essai linéaire.
pub async fn essayer_repondre_avec_pieces(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    texte: &str,
    a: Option<time::OffsetDateTime>,
    jointes: &[(u16, Uuid, [u8; 32])],
    lier: bool,
) -> Result<Uuid, sqlx::Error> {
    let (id, client, reponse) =
        archive_de_test(admin, cabinet, dossier, demande, texte, a, jointes).await;
    let texte = reponse.serialiser();
    let mut tx = admin.begin().await.unwrap();
    sqlx::query("SET LOCAL ROLE sigma_portail")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "SELECT set_config('sigma.cabinet', $1, true), set_config('sigma.dossier', $2, true), \
                set_config('sigma.utilisateur', $3, true)",
    )
    .bind(cabinet.uuid().to_string())
    .bind(dossier.uuid().to_string())
    .bind(client.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reponse_client (cabinet_id, dossier_id, id, demande_id, utilisateur_id, \
                                     cree_le, cle, empreinte_entree, contenu, empreinte) \
         VALUES ($1, $2, $3, $4, $5, $6, gen_random_uuid(), sha256($7::bytea), $8, $9)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(demande)
    .bind(client)
    .bind(reponse.instant())
    .bind(id.as_bytes().as_slice())
    .bind(&texte)
    .bind(reponse.empreinte().octets().as_slice())
    .execute(&mut *tx)
    .await?;
    if lier {
        for (rang, piece, h) in jointes {
            sqlx::query(
                "INSERT INTO reponse_client_jointe (cabinet_id, dossier_id, reponse_id, \
                     utilisateur_id, rang, piece_id, empreinte) VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(cabinet.uuid())
            .bind(dossier.uuid())
            .bind(id)
            .bind(client)
            .bind(i32::from(*rang))
            .bind(piece)
            .bind(h.as_slice())
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(id)
}

/// Archive `reponse-client-v1` d'une réponse de test (identifiant, client, archive), citant `jointes`.
#[allow(clippy::too_many_lines)] // Jeu d'essai linéaire.
async fn archive_de_test(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    texte: &str,
    a: Option<time::OffsetDateTime>,
    jointes: &[(u16, Uuid, [u8; 32])],
) -> (Uuid, Uuid, api::pieces::reponse_client::ReponseClient) {
    use api::pieces::reponse_client::{Contenu, Mouvement, ReponseClient};
    use rust_decimal::Decimal;
    use sqlx::Row;
    let d = sqlx::query(
        "SELECT utilisateur_id, nature, message, cree_le FROM demande_client \
          WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(demande)
    .fetch_one(admin)
    .await
    .unwrap();
    let client: Uuid = d.get("utilisateur_id");
    let nature: String = d.get("nature");
    let demande_le: time::OffsetDateTime = d.get("cree_le");
    let contenu = if nature == "question" {
        Contenu::Question {
            texte: texte.to_owned(),
        }
    } else {
        let lignes = sqlx::query(
            "SELECT rang, date, montant::text AS montant, devise, libelle FROM demande_client_ligne \
              WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3 ORDER BY rang",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(demande)
        .fetch_all(admin)
        .await
        .unwrap();
        let mouvements: Vec<Mouvement> = lignes
            .iter()
            .map(|l| Mouvement {
                rang: u16::try_from(l.get::<i16, _>("rang")).unwrap(),
                date: l.get("date"),
                montant: l.get::<String, _>("montant").parse::<Decimal>().unwrap(),
                devise: l.get("devise"),
                libelle: l.get("libelle"),
            })
            .collect();
        Contenu::Mouvements {
            justifications: vec![texte.to_owned(); mouvements.len()],
            mouvements,
            pieces: jointes
                .iter()
                .map(|(rang, piece, h)| api::pieces::reponse_client::PieceCitee {
                    rang: *rang,
                    piece: *piece,
                    empreinte: integrite::Empreinte::parse(&hex(h)).unwrap(),
                })
                .collect(),
        }
    };
    let id = Uuid::new_v4();
    let maintenant = a.unwrap_or_else(time::OffsetDateTime::now_utc);
    let instant = maintenant
        .replace_nanosecond(maintenant.nanosecond() / 1000 * 1000)
        .unwrap();
    let reponse = ReponseClient::new(
        cabinet.uuid(),
        dossier.uuid(),
        demande,
        id,
        client,
        instant,
        demande_le,
        d.get("message"),
        contenu,
    )
    .expect("réponse de test");
    (id, client, reponse)
}

fn hex(octets: &[u8]) -> String {
    use std::fmt::Write as _;
    octets.iter().fold(String::new(), |mut s, o| {
        let _ = write!(s, "{o:02x}");
        s
    })
}

/// Réponse de test écrite **par `api`** : l'archive est insérée dans une transaction du pool du
/// portail, puis `ecarte` s'exécute (le cabinet écarte une pièce, validé) **avant** que
/// `lier_pieces_jointes` relie la réponse à ses pièces : la course entre la lecture et l'insertion.
/// Rend le résultat de `lier_pieces_jointes` ; la transaction est annulée.
#[allow(clippy::too_many_arguments)] // Jeu d'essai.
pub async fn lier_apres<F: std::future::Future<Output = ()>>(
    admin: &PgPool,
    portail: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    demande: Uuid,
    jointes: &[(u16, Uuid, [u8; 32])],
    ecarte: F,
) -> Result<bool, api::base::ErreurBase> {
    use api::base::{ContexteTenant, IdUtilisateur, ouvrir_transaction};
    let (id, client, reponse) =
        archive_de_test(admin, cabinet, dossier, demande, "x", None, jointes).await;
    let texte = reponse.serialiser();
    let mut tx = ouvrir_transaction(
        portail,
        ContexteTenant::dossier(cabinet, dossier, IdUtilisateur::depuis_uuid(client)),
    )
    .await?;
    sqlx::query(
        "INSERT INTO reponse_client (cabinet_id, dossier_id, id, demande_id, utilisateur_id, \
                                     cree_le, cle, empreinte_entree, contenu, empreinte) \
         VALUES ($1, $2, $3, $4, $5, $6, gen_random_uuid(), sha256($7::bytea), $8, $9)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(demande)
    .bind(client)
    .bind(reponse.instant())
    .bind(id.as_bytes().as_slice())
    .bind(&texte)
    .bind(reponse.empreinte().octets().as_slice())
    .execute(tx.connexion())
    .await?;
    ecarte.await;
    api::base::reponses_client::lier_pieces_jointes(&mut tx, id, jointes).await
}
