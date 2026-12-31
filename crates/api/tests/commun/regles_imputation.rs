//! Aides de test des règles d'imputation (L4, PR 11a) : une règle saisie réelle par dossier de test
//! (sous-ressource `{regle_imputation}`), et le corps de création d'une règle.
//!
//! Aucun numéro de compte écrit en dur : le compte d'imputation est le sous-compte fixe du dossier
//! de test (ni collectif ni de trésorerie), tiré du référentiel officiel.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use api::base::{IdCabinet, IdDossier, IdUtilisateur};
use sqlx::PgPool;
use uuid::Uuid;

/// Numéro du compte d'imputation des tests (sous-compte fixe de chaque dossier de test).
pub fn compte_imputation() -> String {
    super::referentiel::sous_compte_fixe().to_string()
}

/// Corps de création d'une règle sur le `tiers` donné, vers [`compte_imputation`].
pub fn corps_regle(tiers: Uuid) -> String {
    format!(
        r#"{{"tiers":"{tiers}","effet":{{"compte":"{}"}}}}"#,
        compte_imputation()
    )
}

/// Inscrit une règle saisie active pour `tiers` dans le dossier (super-utilisateur : le test
/// n'exerce pas la route). Rend son identifiant.
pub async fn doter(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    tiers: Uuid,
) -> Uuid {
    let id = Uuid::new_v4();
    let maintenant = time::OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_par, \
         cree_le, modifie_par, modifie_le) \
         VALUES ($1, $2, $3, 'saisie', 'active', 1, $4, $5, $4, $5)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("règle d'imputation de test");
    sqlx::query(
        "INSERT INTO regle_imputation_version (cabinet_id, dossier_id, regle_id, version, tiers_id, \
         compte_numero, cree_par, cree_le) VALUES ($1, $2, $3, 1, $4, $5, $6, $7)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(tiers)
    .bind(compte_imputation())
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("version de la règle d'imputation de test");
    id
}

/// Corps d'exemple des mutations du module (`commun::serveur::corps_de`) : une règle de mot-clé
/// vers [`compte_imputation`] (la création ajoute une règle à chaque appel) ; la désactivation et
/// l'activation n'ont pas de corps ; le rejet cite la version 1 et un motif.
pub fn corps(cas: api::serveur::routes::regles_imputation::Cas) -> &'static str {
    use api::serveur::routes::regles_imputation::Cas;
    use std::sync::OnceLock;
    static CREATION: OnceLock<String> = OnceLock::new();
    match cas {
        Cas::Creer => CREATION.get_or_init(|| {
            format!(
                r#"{{"mot_cle":{{"mode":"contient","valeur":"loyer"}},"effet":{{"compte":"{}"}}}}"#,
                compte_imputation()
            )
        }),
        Cas::Rejeter => r#"{"version":1,"motif":"Critère trop large pour ce dossier"}"#,
        Cas::Lister | Cas::Lire | Cas::Desactiver | Cas::Activer => "",
    }
}

/// Inscrit, par le super-utilisateur, une règle **apprise proposée** (version 1, mot-clé « loyer »
/// vers [`compte_imputation`], sans corrections d'origine : elle se rejette, ne s'active pas).
/// Rend son identifiant.
pub async fn proposee(admin: &PgPool, cabinet: IdCabinet, dossier: IdDossier) -> Uuid {
    let id = Uuid::new_v4();
    let maintenant = time::OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO regle_imputation (cabinet_id, dossier_id, id, origine, etat, rang, cree_le, \
         modifie_le) VALUES ($1, $2, $3, 'apprise', 'proposee', 1, $4, $4)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("règle apprise de test");
    sqlx::query(
        "INSERT INTO regle_imputation_version (cabinet_id, dossier_id, regle_id, version, mot_cle, \
         mode_mot_cle, compte_numero, cree_le) VALUES ($1, $2, $3, 1, 'loyer', 'contient', $4, $5)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(id)
    .bind(compte_imputation())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("version de la règle apprise de test");
    id
}
