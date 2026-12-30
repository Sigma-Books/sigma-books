//! Brouillons des dossiers de test (PR 13a) : un brouillon fixe par dossier doté, créé par le
//! code de production ([`api::base::brouillard::creer`]), et les corps d'exemple des routes.
//!
//! Les comptes de mouvement sont la caisse et la banque du référentiel (le compte de base de `doter` porte un sous-compte fixe, donc un regroupement). Aucun numéro de compte écrit en dur : les comptes viennent de [`super::referentiel::comptes`],
//! tirés du référentiel officiel selon leurs caractères.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use std::sync::OnceLock;

use api::base::brouillard::{ContenuStocke, LigneStockee, creer};
use api::base::referentiel::{Modele, charger};
use api::base::{ContexteTenant, IdCabinet, IdDossier, IdUtilisateur, ouvrir_transaction};
use api::serveur::routes::brouillard::Cas;
use sqlx::PgPool;
use uuid::Uuid;

use super::referentiel::comptes;

/// Date du jour (période ouverte du dossier doté), `AAAA-MM-JJ`.
pub fn aujourd_hui() -> time::Date {
    time::OffsetDateTime::now_utc().date()
}

/// Date du brouillon fixe de [`doter`] et des corps d'exemple de [`corps`] : le jour, sauf en janvier, où c'est le 1er février. Les
/// tests de clôture ferment la **première** période (janvier) du dossier doté, ce que refuse un
/// brouillon qui s'y trouve (`brouillard_non_valide`) : daté du jour, le brouillon fixe ferait
/// échouer ces tests tout le mois de janvier.
pub fn date_du_brouillon_fixe() -> time::Date {
    let jour = aujourd_hui();
    if jour.month() == time::Month::January {
        time::Date::from_calendar_date(jour.year(), time::Month::February, 1)
            .expect("1er février valide")
    } else {
        jour
    }
}

/// Texte `AAAA-MM-JJ` d'une date.
pub fn texte_date(d: time::Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// Code du premier journal du référentiel officiel qui accepte la saisie.
pub fn journal_de_saisie() -> String {
    Modele::officiel()
        .unwrap()
        .etat()
        .journaux
        .journaux()
        .find(|j| j.genre().accepte_la_saisie())
        .unwrap()
        .code()
        .as_str()
        .to_owned()
}

/// Ligne JSON d'un montant XOF sur un compte.
pub fn ligne(compte: &str, sens: &str, montant: &str) -> String {
    format!(r#"{{"compte":"{compte}","sens":"{sens}","montant":"{montant}"}}"#)
}

/// Corps d'une saisie équilibrée de 1 000 XOF, libellé donné, à la date du jour.
pub fn saisie(libelle: &str, version: Option<i32>) -> String {
    saisie_au(aujourd_hui(), libelle, version)
}

/// Comme [`saisie`], à la date donnée.
pub fn saisie_au(date: time::Date, libelle: &str, version: Option<i32>) -> String {
    let c = comptes();
    let v = version.map_or(String::new(), |v| format!(r#""version":{v},"#));
    format!(
        r#"{{{v}"journal":"{}","date":"{}","libelle":"{libelle}","lignes":[{},{}]}}"#,
        journal_de_saisie(),
        texte_date(date),
        ligne(c.caisse.as_str(), "debit", "1000"),
        ligne(c.banque.as_str(), "credit", "1000"),
    )
}

/// Crée le brouillon fixe d'un dossier (déjà doté du référentiel) ; rend son identifiant.
pub async fn doter(
    pool: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    utilisateur: IdUtilisateur,
) -> Uuid {
    let mut tx = ouvrir_transaction(pool, ContexteTenant::dossier(cabinet, dossier, utilisateur))
        .await
        .unwrap();
    let relu = charger(&mut tx).await.unwrap().unwrap();
    let code = journal_de_saisie();
    let journal_id = relu
        .id_journal(&compta_core::CodeJournal::parse(&code).unwrap())
        .unwrap();
    let c = comptes();
    let l = |compte: &str, sens: &'static str| LigneStockee {
        compte: compte.to_owned(),
        sens,
        montant: "1000".to_owned(),
        devise: None,
        tiers: None,
        etiquette: None,
        date_echeance: None,
    };
    let contenu = ContenuStocke {
        journal_id,
        journal: code,
        date: date_du_brouillon_fixe(),
        date_valeur_comptable: None,
        libelle: "Brouillon fixe".to_owned(),
        lignes: vec![
            l(c.caisse.as_str(), "debit"),
            l(c.banque.as_str(), "credit"),
        ],
        devise_tenue: "XOF".to_owned(),
        decimales_tenue: 0,
        version_parametres: None,
    };
    let id = Uuid::new_v4();
    creer(&mut tx, id, &contenu, time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    tx.confirmer().await.unwrap();
    id
}

/// Corps d'exemple des mutations du module `brouillard` (`commun::serveur::corps_de`).
pub fn corps(cas: Cas) -> &'static str {
    static CREATION: OnceLock<String> = OnceLock::new();
    static MODIFICATION: OnceLock<String> = OnceLock::new();
    match cas {
        Cas::Creer => {
            CREATION.get_or_init(|| saisie_au(date_du_brouillon_fixe(), "Saisie du test", None))
        }
        Cas::Modifier => MODIFICATION
            .get_or_init(|| saisie_au(date_du_brouillon_fixe(), "Libellé modifié", Some(1))),
        Cas::PoserARevoir | Cas::LeverARevoir => "{}",
        Cas::LierPiece => {
            r#"{"piece":"00000000-0000-4000-8000-0000000000aa","role":"principale","version":0}"#
        }
        Cas::Supprimer | Cas::RetirerPiece | Cas::Valider => r#"{"version":0}"#,
        // Corps d'exemple refusés dès la lecture (400) : le harnais d'isolation atteint le cas
        // d'usage sans valider ni contre-passer (les cas réels : `tests/lot.rs`).
        Cas::ValiderParLot => r#"{"ecritures":[]}"#,
        Cas::ValiderLotEleves => r#"{"brouillons":[]}"#,
        // Motif avec un caractère de contrôle : refusé dès la lecture du corps (400). Un motif vide
        // est accepté depuis que le motif est facultatif.
        Cas::ContrePasser => r#"{"date":"2026-11-19","libelle":"Contre-passation","motif":"a\nb"}"#,
        Cas::Lister
        | Cas::Lire
        | Cas::ListerEcritures
        | Cas::LireEcriture
        | Cas::FileValidation => "",
    }
}

/// Insère, par le super-utilisateur, une écriture validée minimale dans un dossier doté (lecture
/// seule : contenu canonique et empreintes fictifs, rang 1). Rend son identifiant, sous-ressource
/// `{ecriture}` des routes du dossier. Les chaînes réelles se testent dans `tests/validation.rs`.
pub async fn doter_validee(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    utilisateur: IdUtilisateur,
) -> Uuid {
    let id = Uuid::new_v4();
    let c = comptes();
    let code = journal_de_saisie();
    let journal: Uuid =
        sqlx::query_scalar("SELECT id FROM journal WHERE dossier_id = $1 AND code = $2")
            .bind(dossier.uuid())
            .bind(&code)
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
    let numero = format!("{code}-{annee}-000001");
    sqlx::query(
        "INSERT INTO ecriture_validee (cabinet_id, dossier_id, id, journal_id, exercice_id, \
         sequence, numero, date_comptable, libelle, format, contenu_canonique, empreinte, \
         empreinte_precedente, rang, valide_par, date_validation, valide_le) \
         VALUES ($1, $2, $3, $4, $5, 1, $6, $7, 'Écriture validée fixe', 1, 'fictif', $8, $9, 1, \
                 $10, $7, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(journal)
    .bind(exercice)
    .bind(numero)
    .bind(aujourd_hui())
    .bind(vec![1u8; 32])
    .bind(vec![0u8; 32])
    .bind(utilisateur.uuid())
    .execute(admin)
    .await
    .unwrap();
    for (position, compte, sens) in [
        (1i16, c.caisse.as_str(), "debit"),
        (2, c.banque.as_str(), "credit"),
    ] {
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant) VALUES ($1, $2, $3, $4, $5, $6, 1000)",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(id)
        .bind(position)
        .bind(compte)
        .bind(sens)
        .execute(admin)
        .await
        .unwrap();
    }
    // Une écriture validée porte toujours une justification (AUDCIF art. 17 et 22) : une pièce
    // propre à l'écriture, liée en principale (compta-core refuse de relire une écriture
    // validée sans justification).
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
