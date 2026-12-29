//! Réponses du client aux demandes du cabinet (L4, PR 13b-2 ; migrations `0672` et `0673` ; spec
//! §9.6 et §19 ; ADR 0042 point 3) : archive en ajout seul du texte canonique `reponse-client-v1`
//! (`docs/integrite/reponse-client-v1.md`), clôture « traitée » par le cabinet.
//!
//! Deux populations d'appelants, comme [`super::demandes_client`] :
//! - le **client** (rôle `sigma_portail`) inscrit sa réponse et relit **les siennes** (rejeu
//!   idempotent) : jamais celles d'un autre client ;
//! - le **cabinet** (rôle applicatif) lit les réponses du dossier et clôt la demande.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par cabinet **et** dossier
//! du contexte, en plus de la RLS ; celles du client filtrent en outre par son utilisateur.

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("réponse hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

/// Empreinte de ce que le client a envoyé (demande, nature, textes assainis, dans l'ordre des
/// rangs) : distingue le rejeu d'une même réponse de la réutilisation d'une clé pour une autre.
/// Chaque champ est précédé de sa longueur (aucune ambiguïté de découpage).
#[must_use]
pub fn empreinte_entree(demande: Uuid, nature: &str, textes: &[(u16, &str)]) -> [u8; 32] {
    fn champ(h: &mut Sha256, octets: &[u8]) {
        h.update((octets.len() as u64).to_be_bytes());
        h.update(octets);
    }
    let mut h = Sha256::new();
    champ(&mut h, b"sigma-reponse-client-v1");
    champ(&mut h, demande.as_bytes());
    champ(&mut h, nature.as_bytes());
    h.update((textes.len() as u64).to_be_bytes());
    for (rang, texte) in textes {
        champ(&mut h, &rang.to_be_bytes());
        champ(&mut h, texte.as_bytes());
    }
    h.finalize().into()
}

/// Réponse archivée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReponseArchivee {
    /// Identifiant de la réponse.
    pub id: Uuid,
    /// Demande à laquelle elle répond.
    pub demande: Uuid,
    /// Client qui a répondu.
    pub client: Uuid,
    /// Instant de réception.
    pub cree_le: OffsetDateTime,
    /// Empreinte de l'entrée (rejeu).
    pub empreinte_entree: Vec<u8>,
    /// Texte canonique `reponse-client-v1`, tel que haché.
    pub contenu: String,
    /// SHA-256 du contenu, telle que stockée (à recalculer à la lecture).
    pub empreinte: Vec<u8>,
}

/// Nouvelle réponse à archiver.
#[derive(Debug, Clone, Copy)]
pub struct NouvelleReponse<'a> {
    /// Identifiant.
    pub id: Uuid,
    /// Demande.
    pub demande: Uuid,
    /// Client (l'utilisateur du contexte).
    pub client: Uuid,
    /// Instant de réception.
    pub instant: OffsetDateTime,
    /// Clé d'idempotence du client.
    pub cle: Uuid,
    /// Empreinte de l'entrée ([`empreinte_entree`]).
    pub empreinte_entree: [u8; 32],
    /// Texte canonique.
    pub contenu: &'a str,
    /// SHA-256 du contenu.
    pub empreinte: [u8; 32],
}

/// Réponse du client `client` portant la clé `cle` dans le dossier du contexte (rejeu).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn reponse_par_cle(
    tx: &mut TransactionTenant,
    client: Uuid,
    cle: Uuid,
) -> Result<Option<ReponseArchivee>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT id, demande_id, utilisateur_id, cree_le, empreinte_entree, contenu, empreinte
             FROM reponse_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND utilisateur_id = $3 AND cle = $4"#,
        cabinet,
        dossier,
        client,
        cle,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|r| ReponseArchivee {
        id: r.id,
        demande: r.demande_id,
        client: r.utilisateur_id,
        cree_le: r.cree_le,
        empreinte_entree: r.empreinte_entree,
        contenu: r.contenu,
        empreinte: r.empreinte,
    }))
}

/// Nombre de réponses de la demande `demande` dans le dossier du contexte (pour le client : les
/// siennes, la politique de ligne le borne ; la demande lui est adressée).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn nombre_reponses(tx: &mut TransactionTenant, demande: Uuid) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM reponse_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3"#,
        cabinet,
        dossier,
        demande,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Prend, sans attente, le verrou du débit des réponses de `client` dans le dossier du contexte
/// (levé à la fin de la transaction) : le comptage des réponses des dernières 24 h, puis
/// l'insertion, ne sont exacts que si les réponses d'un même client à **plusieurs demandes**
/// se suivent. Clé par cabinet, dossier et client, distincte de celle de la demande. Faux : une
/// autre réponse du client est en cours, l'appelant répond 429.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn essayer_verrou_debit_client(
    tx: &mut TransactionTenant,
    client: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock(hashtextextended(
                      'reponse_client_debit:' || $1::text || ':' || $2::text || ':' || $3::text, 0))
                  AS "pris!""#,
        cabinet.to_string(),
        dossier.to_string(),
        client.to_string(),
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Réponses que `client` a écrites dans le dossier du contexte depuis `depuis` (débit par client,
/// menace F3.4).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn reponses_du_client_depuis(
    tx: &mut TransactionTenant,
    client: Uuid,
    depuis: OffsetDateTime,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM reponse_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND utilisateur_id = $3 AND cree_le >= $4"#,
        cabinet,
        dossier,
        client,
        depuis,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Prend, sans attente, le verrou des réponses de la demande `demande` (levé à la fin de la
/// transaction) : deux réponses concurrentes d'une même demande se suivent, un rejeu simultané ne
/// rencontre pas la contrainte d'unicité. Même clé (cabinet et demande) que les
/// déclencheurs de `0672` et `0673`, qui attendent le verrou (réentrant dans la transaction). Faux : une autre réponse est en cours, l'appelant réessaie.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn essayer_verrou_reponses(
    tx: &mut TransactionTenant,
    demande: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, _) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock(
                      hashtextextended('reponse_client:' || $1::text || ':' || $2::text, 0)) AS "pris!""#,
        cabinet.to_string(),
        demande.to_string(),
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Archive la réponse (ajout seul). La base vérifie que le contenu décrit la ligne, que la demande
/// est adressée au client et n'est pas close.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (dont le refus des déclencheurs).
pub async fn inserer_reponse(
    tx: &mut TransactionTenant,
    r: &NouvelleReponse<'_>,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        "INSERT INTO reponse_client (cabinet_id, dossier_id, id, demande_id, utilisateur_id, \
                                     cree_le, cle, empreinte_entree, contenu, empreinte) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        cabinet,
        dossier,
        r.id,
        r.demande,
        r.client,
        r.instant,
        r.cle,
        r.empreinte_entree.as_slice(),
        r.contenu,
        r.empreinte.as_slice(),
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Réponses de la demande `demande` du dossier du contexte, plus anciennes d'abord (le nombre est
/// borné par le plafond d'instance, pas de page).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn lister_reponses(
    tx: &mut TransactionTenant,
    demande: Uuid,
) -> Result<Vec<ReponseArchivee>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT id, demande_id, utilisateur_id, cree_le, empreinte_entree, contenu, empreinte
             FROM reponse_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3
            ORDER BY cree_le, id"#,
        cabinet,
        dossier,
        demande,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|r| ReponseArchivee {
        id: r.id,
        demande: r.demande_id,
        client: r.utilisateur_id,
        cree_le: r.cree_le,
        empreinte_entree: r.empreinte_entree,
        contenu: r.contenu,
        empreinte: r.empreinte,
    })
    .collect())
}

/// Réponse `id` de la demande `demande` dans le dossier du contexte (cabinet) ; absente si elle est
/// d'une autre demande, d'un autre dossier ou d'un autre cabinet.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn reponse_de_la_demande(
    tx: &mut TransactionTenant,
    demande: Uuid,
    id: Uuid,
) -> Result<Option<ReponseArchivee>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT id, demande_id, utilisateur_id, cree_le, empreinte_entree, contenu, empreinte
             FROM reponse_client
            WHERE cabinet_id = $1 AND dossier_id = $2 AND demande_id = $3 AND id = $4"#,
        cabinet,
        dossier,
        demande,
        id,
    )
    .fetch_optional(tx.connexion())
    .await?
    .map(|r| ReponseArchivee {
        id: r.id,
        demande: r.demande_id,
        client: r.utilisateur_id,
        cree_le: r.cree_le,
        empreinte_entree: r.empreinte_entree,
        contenu: r.contenu,
        empreinte: r.empreinte,
    }))
}

/// Pièces internes déjà créées pour les réponses de la demande `demande` : (réponse, pièce).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pieces_des_reponses(
    tx: &mut TransactionTenant,
    demande: Uuid,
) -> Result<Vec<(Uuid, Uuid)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        r#"SELECT p.reponse_id, p.piece_id
             FROM reponse_client_piece p
             JOIN reponse_client r ON r.cabinet_id = p.cabinet_id AND r.dossier_id = p.dossier_id
                                  AND r.id = p.reponse_id
            WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND r.demande_id = $3"#,
        cabinet,
        dossier,
        demande,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|r| (r.reponse_id, r.piece_id))
    .collect())
}

/// Nombre de réponses de la demande sans pièce interne.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn reponses_sans_piece(
    tx: &mut TransactionTenant,
    demande: Uuid,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM reponse_client r
            WHERE r.cabinet_id = $1 AND r.dossier_id = $2 AND r.demande_id = $3
              AND NOT EXISTS (SELECT 1 FROM reponse_client_piece p
                               WHERE p.cabinet_id = r.cabinet_id AND p.dossier_id = r.dossier_id
                                 AND p.reponse_id = r.id)"#,
        cabinet,
        dossier,
        demande,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Nombre de réponses du client liées à la pièce `piece` (une pièce liée ne s'écarte pas).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn reponses_liees_a_la_piece(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<i64, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM reponse_client_piece
            WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3"#,
        cabinet,
        dossier,
        piece,
    )
    .fetch_one(tx.connexion())
    .await?)
}

/// Relie la réponse `reponse` à sa pièce interne `piece` (ajout seul). La base vérifie que la pièce
/// est interne, non écartée, de l'empreinte et de la taille de l'archive.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (dont le refus du déclencheur).
pub async fn lier_piece(
    tx: &mut TransactionTenant,
    reponse: Uuid,
    piece: Uuid,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let par = tx.contexte().id_utilisateur().uuid();
    sqlx::query!(
        "INSERT INTO reponse_client_piece (cabinet_id, dossier_id, reponse_id, piece_id, cree_le, \
                                           cree_par) \
         VALUES ($1, $2, $3, $4, $5, $6)",
        cabinet,
        dossier,
        reponse,
        piece,
        instant,
        par,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_empreinte_d_entree_distingue_chaque_champ_et_l_ordre() {
        let d = Uuid::from_bytes([1; 16]);
        let base = empreinte_entree(d, "mouvements", &[(1, "a"), (2, "b")]);
        assert_eq!(
            base,
            empreinte_entree(d, "mouvements", &[(1, "a"), (2, "b")])
        );
        for autre in [
            empreinte_entree(
                Uuid::from_bytes([2; 16]),
                "mouvements",
                &[(1, "a"), (2, "b")],
            ),
            empreinte_entree(d, "question", &[(1, "a"), (2, "b")]),
            empreinte_entree(d, "mouvements", &[(2, "b"), (1, "a")]),
            empreinte_entree(d, "mouvements", &[(1, "a"), (2, "bb")]),
            empreinte_entree(d, "mouvements", &[(1, "ab"), (2, "")]),
            empreinte_entree(d, "mouvements", &[(1, "a")]),
        ] {
            assert_ne!(base, autre);
        }
    }
}
