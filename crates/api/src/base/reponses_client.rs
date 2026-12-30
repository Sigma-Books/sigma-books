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

use super::traitement::EtatTraitement;
use super::{ErreurBase, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("réponse hors du contexte d'un dossier"))?;
    Ok((tx.contexte().id_cabinet().uuid(), dossier.uuid()))
}

/// Empreinte de ce que le client a envoyé (demande, nature, textes assainis, dans l'ordre des
/// rangs, puis pièces citées par (rang, pièce) strictement croissants) : distingue le rejeu d'une
/// même réponse de la réutilisation d'une clé pour une autre. Chaque champ est précédé de sa
/// longueur (aucune ambiguïté de découpage). **Sans pièce citée**, l'empreinte est celle d'avant la
/// PR 13b-2b-2 (les clés déjà archivées se rejouent à l'identique).
#[must_use]
pub fn empreinte_entree(
    demande: Uuid,
    nature: &str,
    textes: &[(u16, &str)],
    pieces: &[(u16, Uuid)],
) -> [u8; 32] {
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
    if !pieces.is_empty() {
        champ(&mut h, b"pieces");
        h.update((pieces.len() as u64).to_be_bytes());
        for (rang, piece) in pieces {
            champ(&mut h, &rang.to_be_bytes());
            champ(&mut h, piece.as_bytes());
        }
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

/// Une pièce jointe à une réponse : (rang du mouvement, pièce, SHA-256 de son fichier).
pub type PieceJointe = (u16, Uuid, [u8; 32]);

/// Parmi `pieces`, celles qui sont des dépôts **du client du contexte** dans ce dossier (registre du
/// portail, `0662`) et que le cabinet n'a pas refusées : (pièce, empreinte). Une pièce inconnue,
/// d'un autre client, d'un autre dossier ou du cabinet n'y figure pas (l'appelant refuse la
/// réponse sans dire pourquoi).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn pieces_citables(
    tx: &mut TransactionTenant,
    pieces: &[Uuid],
) -> Result<Vec<(Uuid, Vec<u8>)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let client = tx.contexte().id_utilisateur().uuid();
    Ok(sqlx::query!(
        r#"SELECT d.piece_id, d.empreinte
             FROM depot_portail d
            WHERE d.cabinet_id = $1 AND d.dossier_id = $2 AND d.utilisateur_id = $3
              AND d.piece_id = ANY($4)
              AND NOT EXISTS (SELECT 1 FROM suivi_piece_portail s
                               WHERE s.cabinet_id = d.cabinet_id AND s.dossier_id = d.dossier_id
                                 AND s.piece_id = d.piece_id AND s.statut = 'refusee')"#,
        cabinet,
        dossier,
        client,
        pieces,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|r| (r.piece_id, r.empreinte))
    .collect())
}

/// Relie la réponse `reponse` à ses pièces jointes (ajout seul), dans la transaction qui l'archive.
/// La base vérifie que l'archive cite chaque pièce, que c'est un dépôt admis du même client, et (à
/// la fin de la transaction) que toutes les pièces citées par l'archive sont liées.
///
/// Rend `false` quand la base refuse **une pièce citée** (écart du cabinet survenu depuis la lecture :
/// contrainte `reponse_client_jointe_depot_admis`) : l'appelant répond comme pour une pièce non
/// admise et annule la transaction. Tout autre refus (dont `42501`) reste une erreur.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL (dont le refus des autres déclencheurs).
pub async fn lier_pieces_jointes(
    tx: &mut TransactionTenant,
    reponse: Uuid,
    jointes: &[PieceJointe],
) -> Result<bool, ErreurBase> {
    if jointes.is_empty() {
        return Ok(true);
    }
    let (cabinet, dossier) = tenant(tx)?;
    let client = tx.contexte().id_utilisateur().uuid();
    let rangs: Vec<i32> = jointes.iter().map(|j| i32::from(j.0)).collect();
    let pieces: Vec<Uuid> = jointes.iter().map(|j| j.1).collect();
    let empreintes: Vec<Vec<u8>> = jointes.iter().map(|j| j.2.to_vec()).collect();
    let resultat = sqlx::query!(
        "INSERT INTO reponse_client_jointe (cabinet_id, dossier_id, reponse_id, utilisateur_id, \
                                            rang, piece_id, empreinte) \
         SELECT $1, $2, $3, $4, j.rang, j.piece, j.empreinte \
           FROM UNNEST($5::int4[], $6::uuid[], $7::bytea[]) AS j(rang, piece, empreinte)",
        cabinet,
        dossier,
        reponse,
        client,
        &rangs,
        &pieces,
        &empreintes,
    )
    .execute(tx.connexion())
    .await;
    match resultat {
        Ok(_) => Ok(true),
        Err(sqlx::Error::Database(e))
            if e.code().as_deref() == Some("23514")
                && e.constraint() == Some("reponse_client_jointe_depot_admis") =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

/// Ce que le cabinet lit d'une pièce citée par une réponse : écart, fin de rétention, verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceCiteeVue {
    /// Pièce.
    pub piece: Uuid,
    /// Le cabinet l'a écartée.
    pub ecartee: bool,
    /// Fin de rétention, calculée depuis le dépôt.
    pub retenue_jusqu_au: OffsetDateTime,
    /// État courant du traitement (`None` : jamais reçue par le traitement).
    pub etat: Option<&'static str>,
}

/// Écart, rétention et état courant de **toutes** les pièces `pieces` du dossier du contexte, en
/// **une seule requête** (jamais une par pièce : le nombre de pièces citées est borné par
/// l'instance, mais pas par la page).
///
/// # Errors
/// Contexte sans dossier, état stocké inconnu, erreur de PostgreSQL.
pub async fn pieces_citees_vues(
    tx: &mut TransactionTenant,
    pieces: &[Uuid],
) -> Result<Vec<PieceCiteeVue>, ErreurBase> {
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    let (cabinet, dossier) = tenant(tx)?;
    sqlx::query!(
        r#"SELECT p.id, (p.ecartee_le IS NOT NULL) AS "ecartee!", p.retenue_jusqu_au,
                  t.etat AS "etat?"
             FROM piece p
             LEFT JOIN LATERAL (SELECT etat FROM traitement_piece
                                 WHERE cabinet_id = p.cabinet_id AND dossier_id = p.dossier_id
                                   AND piece_id = p.id
                                 ORDER BY rang DESC LIMIT 1) t ON true
            WHERE p.cabinet_id = $1 AND p.dossier_id = $2 AND p.id = ANY($3)"#,
        cabinet,
        dossier,
        pieces,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| {
        let etat = l
            .etat
            .map(|e| {
                EtatTraitement::depuis_nom(&e)
                    .map(EtatTraitement::nom)
                    .ok_or(ErreurBase::Donnee("état de traitement inconnu"))
            })
            .transpose()?;
        Ok(PieceCiteeVue {
            piece: l.id,
            ecartee: l.ecartee,
            retenue_jusqu_au: l.retenue_jusqu_au,
            etat,
        })
    })
    .collect()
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
        let ab: &[(u16, &str)] = &[(1, "a"), (2, "b")];
        let base = empreinte_entree(d, "mouvements", ab, &[]);
        assert_eq!(base, empreinte_entree(d, "mouvements", ab, &[]));
        for autre in [
            empreinte_entree(Uuid::from_bytes([2; 16]), "mouvements", ab, &[]),
            empreinte_entree(d, "question", ab, &[]),
            empreinte_entree(d, "mouvements", &[(2, "b"), (1, "a")], &[]),
            empreinte_entree(d, "mouvements", &[(1, "a"), (2, "bb")], &[]),
            empreinte_entree(d, "mouvements", &[(1, "ab"), (2, "")], &[]),
            empreinte_entree(d, "mouvements", &[(1, "a")], &[]),
        ] {
            assert_ne!(base, autre);
        }
    }

    /// Sans pièce citée, l'empreinte est **celle d'avant les pièces jointes** (valeur calculée par
    /// un programme indépendant, `hashlib`) : les clés déjà archivées se rejouent à l'identique.
    /// Avec des pièces, chaque rang et chaque pièce compte.
    #[test]
    fn l_empreinte_d_entree_sans_piece_est_celle_d_avant_et_les_pieces_comptent() {
        let d = Uuid::from_bytes([1; 16]);
        let ab: &[(u16, &str)] = &[(1, "a"), (2, "b")];
        let sans = empreinte_entree(d, "mouvements", ab, &[]);
        let hex = sans.iter().fold(String::new(), |mut h, o| {
            use std::fmt::Write as _;
            let _ = write!(h, "{o:02x}");
            h
        });
        assert_eq!(
            hex,
            "9e492e7412c61b4e8ada091637b7176dd1f0487721e7bc73e140fa92ef2c73c5"
        );
        let (p1, p2) = (Uuid::from_bytes([7; 16]), Uuid::from_bytes([8; 16]));
        let avec = empreinte_entree(d, "mouvements", ab, &[(2, p1)]);
        assert_eq!(avec, empreinte_entree(d, "mouvements", ab, &[(2, p1)]));
        for autre in [
            sans,
            empreinte_entree(d, "mouvements", ab, &[(1, p1)]),
            empreinte_entree(d, "mouvements", ab, &[(2, p2)]),
            empreinte_entree(d, "mouvements", ab, &[(2, p1), (2, p2)]),
        ] {
            assert_ne!(avec, autre);
        }
    }
}
