//! Acteur IA côté base (L4, PR 5 ; ADR 0037 points 2 et 4) : pool de connexions **distinct** sous
//! le rôle `sigma_ia`, contrôle de ce rôle au démarrage, et retrouvé des utilisateurs techniques.
//!
//! Aucun pipeline n'utilise encore ce pool (PR 7 et suivantes) : il est livré avec ses garde-fous
//! pour que la règle absolue 6 tienne dès que l'IA écrit. La **réclamation** des tâches reste au
//! rôle applicatif ; la transaction de travail d'une tâche IA s'ouvre sur ce pool, au contexte
//! de tenant (cabinet, dossier) de la tâche. Variable d'environnement prévue pour son URL :
//! `SIGMA_URL_BASE_IA`, lue par la PR qui démarre le pipeline ; sans elle, l'IA est inactive.

use sqlx::postgres::{PgPool, PgPoolOptions};

use super::{ErreurBase, IdUtilisateur, ReglagesPool, verifier_role_application};

/// Fonction d'un utilisateur technique de l'instance (colonne `utilisateur.technique`, ADR 0037
/// point 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FonctionTechnique {
    /// L'acteur IA (principal Cedar `AgentIA`).
    Ia,
    /// Le dépôt par courriel (ADR 0042) : porte `piece.deposee_par` des pièces reçues.
    DepotCourriel,
}

impl FonctionTechnique {
    /// Code stocké en base.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ia => "ia",
            Self::DepotCourriel => "depot_courriel",
        }
    }
}

/// Identifiant de l'utilisateur technique d'une fonction, ou `None` s'il n'existe pas (instance
/// non migrée). Lisible sans contexte de tenant : la politique `utilisateur_technique_lecture`
/// (migration `0600`) ne montre que ces lignes constantes.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn utilisateur_technique(
    pool: &PgPool,
    fonction: FonctionTechnique,
) -> Result<Option<IdUtilisateur>, ErreurBase> {
    let ligne = sqlx::query_scalar!(
        "SELECT id FROM utilisateur WHERE technique = $1",
        fonction.code()
    )
    .fetch_optional(pool)
    .await?;
    Ok(ligne.map(IdUtilisateur::depuis_uuid))
}

/// Ouvre le pool de connexions du rôle **`sigma_ia`** (ADR 0037 point 2), distinct de celui du
/// rôle applicatif.
///
/// Refuse une connexion qui ne serait pas `sigma_ia`, un rôle qui contournerait la RLS ou
/// posséderait un objet, ou qui aurait un droit d'écriture sur le journal comptable, le lettrage,
/// le pointage, les échéances ou le référentiel, ou un `DELETE`/`TRUNCATE` : ces droits n'existent
/// pas (le catalogue de la CI le vérifie), ce contrôle le revérifie sur la base réelle avant de
/// servir.
///
/// # Errors
/// Connexion impossible, ou rôle inattendu ou trop privilégié
/// ([`ErreurBase::RoleTropPrivilegie`]).
pub async fn ouvrir_pool_ia(url: &str, reglages: ReglagesPool) -> Result<PgPool, ErreurBase> {
    let pool = PgPoolOptions::new()
        .max_connections(reglages.connexions_max)
        .acquire_timeout(reglages.attente_max)
        .connect(url)
        .await?;
    verifier_role_ia(&pool).await?;
    Ok(pool)
}

/// Tables (modèles `LIKE`) où `sigma_ia` n'a **aucun** droit d'écriture : le journal comptable et
/// tout ce qui s'y rattache, le lettrage, le pointage, les échéances, le rapprochement, les
/// relevés, le référentiel (règle absolue 6 ; ADR 0037 point 2).
const TABLES_SANS_ECRITURE_IA: &[&str] = &[
    "ecriture\\_validee%",
    "chaine\\_tete",
    "compteur\\_ecriture",
    "lettrage%",
    "compteur\\_lettrage",
    "pointage%",
    "compteur\\_pointage",
    "echeance%",
    "etat\\_rapprochement",
    "ligne\\_releve",
    "releve\\_import",
    "tiers%",
    "compte",
    "compte\\_%",
    "journal",
    "periode",
    "exercice",
    "dossier",
    "dossier\\_%",
    "piece",
    "utilisateur",
    "appartenance",
    "session",
    "cabinet",
];

/// Vérifie que le rôle courant des connexions du pool est bien `sigma_ia`, au plus privilégié que
/// prévu : les contrôles de [`verifier_role_application`], pas membre de `sigma_application`, pas
/// de `DELETE` ni `TRUNCATE` sur aucune table du schéma `public`, aucune écriture sur
/// [`TABLES_SANS_ECRITURE_IA`].
///
/// # Errors
/// [`ErreurBase::RoleTropPrivilegie`], ou erreur de PostgreSQL.
pub async fn verifier_role_ia(pool: &PgPool) -> Result<(), ErreurBase> {
    verifier_role_application(pool).await?;
    let modeles: Vec<String> = TABLES_SANS_ECRITURE_IA
        .iter()
        .map(|m| (*m).to_owned())
        .collect();
    let role = sqlx::query!(
        r#"
        SELECT
            (current_user::text = 'sigma_ia') AS "est_ia!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_roles m
                WHERE m.rolname = 'sigma_application' AND pg_has_role(current_user, m.oid, 'MEMBER')
            ) AS "membre_application!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                CROSS JOIN (VALUES ('DELETE'), ('TRUNCATE')) AS d (droit)
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
                  AND has_table_privilege(current_user, c.oid, d.droit)
            ) AS "supprime!",
            EXISTS (
                SELECT 1
                FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                CROSS JOIN (VALUES ('INSERT'), ('UPDATE')) AS d (droit)
                WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
                  AND c.relname LIKE ANY ($1::text[])
                  AND (has_table_privilege(current_user, c.oid, d.droit)
                       OR has_any_column_privilege(current_user, c.oid, d.droit))
            ) AS "ecrit_le_comptable!"
        "#,
        &modeles
    )
    .fetch_one(pool)
    .await?;
    if !role.est_ia {
        return Err(ErreurBase::RoleTropPrivilegie("pas le rôle sigma_ia"));
    }
    if role.membre_application {
        return Err(ErreurBase::RoleTropPrivilegie(
            "membre de sigma_application",
        ));
    }
    if role.supprime {
        return Err(ErreurBase::RoleTropPrivilegie(
            "DELETE ou TRUNCATE sur une table",
        ));
    }
    if role.ecrit_le_comptable {
        return Err(ErreurBase::RoleTropPrivilegie(
            "droit d'écriture sur le comptable, le lettrage, le pointage ou le référentiel",
        ));
    }
    Ok(())
}
