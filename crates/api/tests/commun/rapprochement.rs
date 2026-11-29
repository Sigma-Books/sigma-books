//! Aides de test du module de routes `rapprochement` (lot L3, PR 13a) : corps d'exemple des
//! mutations, écriture validée de caisse et pointage fixe d'un dossier de test (sous-ressource
//! `{pointage}`).
//!
//! Aucun numéro de compte écrit en dur : la caisse est le compte du journal de caisse par défaut,
//! la contrepartie le sous-compte fixe du référentiel de test ([`super::referentiel::comptes`],
//! tirés des données de `syscohada`).

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use api::base::{IdCabinet, IdDossier, IdUtilisateur};
use sqlx::PgPool;
use uuid::Uuid;

/// Corps d'exemple des mutations du module `rapprochement` (`commun::serveur::corps_de`). Le
/// pointage cite des lignes **inexistantes** : refusé (422 `pointage_ligne_inconnue`) pour qui a
/// le droit, sans rien écrire ; les tests qui pointent vraiment passent leurs lignes. Le pointage
/// des propositions validées n'en trouve aucune dans un dossier sans validation (409). La rupture
/// donne un motif. Le figement (PR 13b) vise une date passée fixe : il réussit (ajout seul, un
/// nouveau figement s'ajoute à chaque appel).
pub fn corps(cas: api::serveur::routes::rapprochement::Cas) -> &'static str {
    use api::serveur::routes::rapprochement::Cas;
    match cas {
        Cas::Pointer => {
            r#"{"releve":[{"ligne":"7a1d0000-0000-4000-8000-0000000000aa"}],"ecritures":[{"ecriture":"7a1d0000-0000-4000-8000-0000000000bb","position":1}]}"#
        }
        Cas::Rompre => r#"{"motif":"Pointage erroné"}"#,
        Cas::Figer => r#"{"date":"2020-01-31"}"#,
        Cas::PointerPropositions
        | Cas::ListerPointages
        | Cas::Suggestions
        | Cas::LignesEcriture
        | Cas::Etat
        | Cas::ListerEtats => "",
    }
}

/// Corps d'un pointage : lignes de relevé et lignes d'écriture `(écriture, position)`, chacune
/// avec un montant facultatif (positif ; absent : tout le résiduel).
pub fn corps_pointer(
    releve: &[(Uuid, Option<&str>)],
    ecritures: &[(Uuid, i16, Option<&str>)],
) -> String {
    let r: Vec<serde_json::Value> = releve
        .iter()
        .map(|(l, m)| match m {
            Some(m) => serde_json::json!({"ligne": l.to_string(), "montant": m}),
            None => serde_json::json!({"ligne": l.to_string()}),
        })
        .collect();
    let e: Vec<serde_json::Value> = ecritures
        .iter()
        .map(|(e, p, m)| match m {
            Some(m) => serde_json::json!({"ecriture": e.to_string(), "position": p, "montant": m}),
            None => serde_json::json!({"ecriture": e.to_string(), "position": p}),
        })
        .collect();
    serde_json::json!({"releve": r, "ecritures": e}).to_string()
}

/// Insère, par le super-utilisateur, une écriture validée du jour `date` (contenu canonique et
/// empreintes fictifs, rang et séquence suivants) : ligne 1 au sous-compte fixe, ligne 2 à la
/// caisse, pour `montant` (positif : la caisse est débitée, entrée d'argent ; négatif : créditée),
/// avec une pièce principale. Rend son identifiant ; la ligne de caisse est en position 2.
pub async fn ecriture_de_caisse(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    utilisateur: IdUtilisateur,
    montant: i64,
    date: time::Date,
    libelle: &str,
) -> Uuid {
    let code = super::brouillard::journal_de_saisie();
    ecriture_de_caisse_au_journal(
        admin,
        (cabinet, dossier, utilisateur),
        &code,
        montant,
        date,
        libelle,
    )
    .await
}

/// Comme [`ecriture_de_caisse`], dans le journal de code `code` du dossier (par exemple le
/// journal d'à-nouveaux du référentiel, PR 13b).
pub async fn ecriture_de_caisse_au_journal(
    admin: &PgPool,
    (cabinet, dossier, utilisateur): (IdCabinet, IdDossier, IdUtilisateur),
    code: &str,
    montant: i64,
    date: time::Date,
    libelle: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    let journal: Uuid =
        sqlx::query_scalar("SELECT id FROM journal WHERE dossier_id = $1 AND code = $2")
            .bind(dossier.uuid())
            .bind(code)
            .fetch_one(admin)
            .await
            .unwrap();
    let (exercice, annee): (Uuid, String) = sqlx::query_as(
        "SELECT id, code FROM exercice WHERE dossier_id = $1 ORDER BY debut LIMIT 1",
    )
    .bind(dossier.uuid())
    .fetch_one(admin)
    .await
    .unwrap();
    let (rang, sequence): (i64, i32) = sqlx::query_as(
        "SELECT COALESCE(max(rang), 0) + 1, COALESCE(max(sequence), 0) + 1 \
         FROM ecriture_validee WHERE dossier_id = $1",
    )
    .bind(dossier.uuid())
    .fetch_one(admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
         sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
         empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 1, 'fictif', $10, $11, $12, $13, $8, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(journal)
    .bind(exercice)
    .bind(sequence)
    .bind(format!("{code}-{annee}-{sequence:06}"))
    .bind(date)
    .bind(libelle)
    .bind(vec![3u8; 32])
    .bind(vec![0u8; 32])
    .bind(rang)
    .bind(utilisateur.uuid())
    .execute(admin)
    .await
    .unwrap();
    let c = super::referentiel::comptes();
    let (caisse, autre) = if montant >= 0 {
        ("debit", "credit")
    } else {
        ("credit", "debit")
    };
    for (position, compte, sens) in [
        (
            1i16,
            super::referentiel::sous_compte_fixe().to_string(),
            autre,
        ),
        (2, c.caisse.to_string(), caisse),
    ] {
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant) VALUES ($1, $2, $3, $4, $5, $6, $7::numeric)",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(id)
        .bind(position)
        .bind(compte)
        .bind(sens)
        .bind(montant.abs().to_string())
        .execute(admin)
        .await
        .unwrap();
    }
    let piece = super::pieces::doter(admin, cabinet, dossier, utilisateur).await;
    sqlx::query(
        "INSERT INTO ecriture_validee_piece (cabinet_id, dossier_id, ecriture_id, piece_id, \
         position, role) VALUES ($1, $2, $3, $4, 1, 'principale')",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(piece)
    .execute(admin)
    .await
    .unwrap();
    id
}

/// Première ligne de relevé (ordre du fichier) du compte de trésorerie dont le montant est
/// `montant` (texte décimal).
pub async fn ligne_de_montant(admin: &PgPool, compte_tresorerie: Uuid, montant: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM ligne_releve WHERE compte_tresorerie_id = $1 AND montant = $2::numeric \
         ORDER BY import_id, ligne LIMIT 1",
    )
    .bind(compte_tresorerie)
    .bind(montant)
    .fetch_one(admin)
    .await
    .unwrap()
}

/// Dote un dossier de test (référentiel, caisse et import fixes déjà créés) d'un pointage fixe,
/// **partiel** : 1 000 de la ligne de relevé de 150 000 contre la ligne de caisse d'une
/// [`ecriture_de_caisse`] de 1 000 (super-utilisateur, sans l'API, en une transaction : l'équilibre
/// est contrôlé à la validation). Rend son identifiant, sous-ressource `{pointage}`.
pub async fn doter(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    utilisateur: IdUtilisateur,
    compte_tresorerie: Uuid,
) -> Uuid {
    let ecriture = ecriture_de_caisse(
        admin,
        cabinet,
        dossier,
        utilisateur,
        1000,
        super::brouillard::aujourd_hui(),
        "Versement fixe",
    )
    .await;
    let ligne = ligne_de_montant(admin, compte_tresorerie, "150000").await;
    let id = Uuid::new_v4();
    let mut tx = admin.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id, \
         dernier_rang) VALUES ($1, $2, $3, 1) \
         ON CONFLICT (cabinet_id, dossier_id, compte_tresorerie_id) \
         DO UPDATE SET dernier_rang = 1",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(compte_tresorerie)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage (cabinet_id, dossier_id, id, compte_tresorerie_id, rang, \
         date_operation, origine, auteur, cree_le) \
         VALUES ($1, $2, $3, $4, 1, $5, 'manuelle', $6, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(compte_tresorerie)
    .bind(super::brouillard::aujourd_hui())
    .bind(utilisateur.uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage_releve (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id, \
         ligne_releve_id, montant) VALUES ($1, $2, $3, $4, $5, 1000)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(compte_tresorerie)
    .bind(ligne)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pointage_ecriture (cabinet_id, dossier_id, pointage_id, \
         compte_tresorerie_id, ecriture_id, position, montant) \
         VALUES ($1, $2, $3, $4, $5, 2, 1000)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(compte_tresorerie)
    .bind(ecriture)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}
