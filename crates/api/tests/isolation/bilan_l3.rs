//! Bilan des tests d'isolation du lot L3 (L3-30, PR 19 de `docs/lots/L3.md`) : les tableaux de
//! `docs/lots/L3-bilan-isolation.md` sont **générés à partir du code** et comparés au document.
//!
//! - **Routes** : chaque route des modules de L3 (table `ROUTES`) avec son action Cedar, les rôles
//!   que Cedar autorise (décision réelle des politiques, appartenance active, dossier affecté,
//!   session fraîche), les rôles dont le refus (403) est éprouvé par son fichier de cas
//!   (`tests/isolation/<module>.rs`, lu par le harnais), les rôles refusés **sans** cas (écart à
//!   signaler), la présence d'une sous-ressource (éprouvée avec celle d'un autre dossier).
//! - **Tables** : chaque table créée par les migrations de L3 (`0500` à `0599`), lue dans le
//!   catalogue de la base migrée : RLS activée et forcée, politiques et `WITH CHECK`, clés
//!   étrangères vers une table d'un dossier (toutes composites, `dossier_id` compris), droits du
//!   rôle applicatif ; aucune fonction `SECURITY DEFINER`.
//!
//! En cas d'écart, le test échoue en affichant le tableau attendu, à recopier dans le document
//! entre ses marqueurs.

use std::collections::{BTreeMap, BTreeSet};

use api::serveur::routes::{ActionRoute, MODULES, Route};
use authz::{
    AccesDossier, Appartenance, Autorisation, Cabinet, Contexte, Decision, Dossier, Entites,
    IdAccesDossier, IdAppartenance, IdCabinet, IdDossier, IdUtilisateur, Ressource, Role, Session,
    TypeRessource,
};
use axum::http::StatusCode;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Attendu, Monde, Resultat, a_une_sous_ressource, attentes, commun, monde};

/// Modules de routes du lot L3.
const MODULES_L3: [&str; 8] = [
    "tiers",
    "echeancier",
    "lettrage",
    "editions_tiers",
    "tresorerie",
    "releves",
    "rapprochement",
    "prelevements",
];

/// Préfixe commun des chemins de L3.
const PREFIXE: &str = "/api/cabinets/{cabinet}/dossiers/{dossier}";

const ROLES: [(Role, &str); 4] = [
    (Role::Administrateur, "adm."),
    (Role::Valideur, "val."),
    (Role::Collaborateur, "coll."),
    (Role::Auditeur, "aud."),
];

fn document() -> String {
    std::fs::read_to_string(format!(
        "{}/../../docs/lots/L3-bilan-isolation.md",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("docs/lots/L3-bilan-isolation.md")
}

/// Bloc du document entre `<!-- {nom}:debut -->` et `<!-- {nom}:fin -->`.
fn bloc(texte: &str, nom: &str) -> String {
    let debut = format!("<!-- {nom}:debut -->\n");
    let fin = format!("<!-- {nom}:fin -->");
    let i = texte.find(&debut).expect("marqueur de début") + debut.len();
    let j = texte[i..].find(&fin).expect("marqueur de fin") + i;
    texte[i..j].to_owned()
}

/// Décision réelle de Cedar pour `role` sur le premier dossier d'un cabinet : appartenance active,
/// dossier affecté, session fraîche, séparation des tâches active.
fn autorise(cedar: &Autorisation, role: Role, action: authz::Action) -> bool {
    let id = |n: u128| Uuid::from_u128(0x4000_8000_0000_0000_0000_0000_0000 + n);
    let cabinet = IdCabinet::new(id(1)).unwrap();
    let dossier = IdDossier::new(id(2)).unwrap();
    let appartenance = Appartenance {
        id: IdAppartenance::new(id(3)).unwrap(),
        utilisateur: IdUtilisateur::new(id(4)).unwrap(),
        cabinet,
        role,
        actif: true,
    };
    let acces = IdAccesDossier::new(id(5)).unwrap();
    let entites = Entites::new()
        .avec(Cabinet {
            id: cabinet,
            separation_des_taches: true,
        })
        .avec(Dossier {
            id: dossier,
            cabinet,
        })
        .avec(AccesDossier {
            id: acces,
            appartenance: appartenance.id,
            dossier,
            delegation_validation: false,
        });
    let instant = time::OffsetDateTime::UNIX_EPOCH;
    let contexte = Contexte::new(Session::depuis(instant, instant)).avec_acces(acces);
    let ressource = match action.type_ressource() {
        TypeRessource::Dossier => Ressource::Dossier(dossier),
        TypeRessource::Cabinet => Ressource::Cabinet(cabinet),
        autre => panic!("action de L3 sur {autre:?}"),
    };
    cedar.decider(&appartenance, action, ressource, &entites, &contexte) == Decision::Autorise
}

fn liste(roles: &BTreeSet<usize>) -> String {
    if roles.is_empty() {
        "—".to_owned()
    } else {
        roles
            .iter()
            .map(|i| ROLES[*i].1)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Rôle (indice dans [`ROLES`]) de l'utilisateur d'une attente, dans le cabinet de l'attente.
fn role_de(m: &Monde, a: &Attendu) -> Option<usize> {
    let u = a.utilisateur;
    let role = if u == m.multi {
        if a.cabinet == m.a.cabinet {
            Role::Administrateur
        } else {
            Role::Collaborateur
        }
    } else if u == m.a.administrateur || u == m.b.administrateur {
        Role::Administrateur
    } else if u == m.valideur {
        Role::Valideur
    } else if u == m.auditeur {
        Role::Auditeur
    } else if u == m.a.collaborateur || u == m.b.collaborateur {
        Role::Collaborateur
    } else {
        return None;
    };
    ROLES.iter().position(|(r, _)| *r == role)
}

/// Tableau des routes de L3, généré à partir de `ROUTES`, de Cedar et des fichiers de cas.
fn tableau_des_routes(m: &Monde) -> String {
    let cedar = Autorisation::charger().unwrap();
    let mut lignes = vec![
        "| Module | Méthode | Chemin (après `/api/cabinets/{cabinet}/dossiers/{dossier}`) | Action Cedar | Rôles autorisés (Cedar) | Refus 403 éprouvés | Refusés sans cas | Sous-ressource d'autrui |".to_owned(),
        "|---|---|---|---|---|---|---|---|".to_owned(),
    ];
    let mut ecarts = Vec::new();
    for module in MODULES.iter().filter(|m| MODULES_L3.contains(&m.nom)) {
        for route in module.routes {
            let ActionRoute::Cabinet(action) = route.action else {
                panic!("{} : route de L3 sans action de cabinet", route.chemin);
            };
            let autorises: BTreeSet<usize> = (0..ROLES.len())
                .filter(|i| autorise(&cedar, ROLES[*i].0, action))
                .collect();
            let cas = attentes(route, m).unwrap_or_else(|| {
                panic!("{} : route sans cas d'isolation", route.chemin);
            });
            let refuses: BTreeSet<usize> = cas
                .iter()
                .filter(|a| matches!(a.resultat, Resultat::Statut(StatusCode::FORBIDDEN)))
                .filter_map(|a| role_de(m, a))
                .collect();
            let non_autorises: BTreeSet<usize> = (0..ROLES.len())
                .filter(|i| !autorises.contains(i))
                .collect();
            let sans_cas: BTreeSet<usize> = non_autorises.difference(&refuses).copied().collect();
            // Un refus éprouvé pour un rôle que Cedar autorise viendrait du cas d'usage (rôle
            // relu en base) : il serait signalé de même.
            if !sans_cas.is_empty() || !refuses.is_subset(&non_autorises) {
                ecarts.push(route.chemin);
            }
            lignes.push(format!(
                "| `{}` | `{}` | `{}` | `{action:?}` | {} | {} | {} | {} |",
                module.nom,
                route.methode.nom(),
                ligne_chemin(route),
                liste(&autorises),
                liste(&refuses),
                liste(&sans_cas),
                if a_une_sous_ressource(route) {
                    "oui"
                } else {
                    "—"
                },
            ));
        }
    }
    let routes = lignes.len() - 2;
    lignes.push(String::new());
    lignes.push(format!(
        "Routes de L3 : **{routes}** ; routes dont un rôle refusé par Cedar n'a pas de cas 403 : **{}**{}.",
        ecarts.len(),
        if ecarts.is_empty() {
            String::new()
        } else {
            format!(" ({})", ecarts.join(", "))
        }
    ));
    lignes.join("\n") + "\n"
}

fn ligne_chemin(route: &Route) -> String {
    route
        .chemin
        .strip_prefix(PREFIXE)
        .unwrap_or_else(|| panic!("{} : hors d'un dossier", route.chemin))
        .to_owned()
}

/// Tables créées par les migrations de L3 (`0500` à `0599`).
fn tables_l3() -> Vec<String> {
    let repertoire = format!("{}/migrations", env!("CARGO_MANIFEST_DIR"));
    let mut tables = BTreeSet::new();
    for entree in std::fs::read_dir(repertoire).unwrap() {
        let chemin = entree.unwrap().path();
        let nom = chemin.file_name().unwrap().to_str().unwrap().to_owned();
        if !(nom.starts_with("05") && chemin.extension().is_some_and(|e| e == "sql")) {
            continue;
        }
        let texte = std::fs::read_to_string(&chemin).unwrap().to_lowercase();
        for (i, _) in texte.match_indices("create table ") {
            let reste = texte[i + "create table ".len()..].trim_start();
            let reste = reste.strip_prefix("if not exists ").unwrap_or(reste);
            let table: String = reste
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            tables.insert(table);
        }
    }
    tables.into_iter().collect()
}

/// Tableau des tables de L3, lu dans le catalogue de la base migrée.
#[allow(clippy::too_many_lines)]
async fn tableau_des_tables(admin: &PgPool) -> String {
    let mut lignes = vec![
        "| Table | RLS activée et forcée | Politiques | `USING` et `WITH CHECK` | Clés étrangères vers un dossier (composites / total) | Droits du rôle applicatif |".to_owned(),
        "|---|---|---|---|---|---|".to_owned(),
    ];
    let tables = tables_l3();
    for table in &tables {
        let (activee, forcee): (bool, bool) = sqlx::query_as(
            "SELECT relrowsecurity, relforcerowsecurity FROM pg_class \
             WHERE oid = ('public.' || $1)::regclass",
        )
        .bind(table)
        .fetch_one(admin)
        .await
        .unwrap();
        let politiques: Vec<(String, bool, bool)> = sqlx::query_as(
            "SELECT cmd::text, qual IS NOT NULL, with_check IS NOT NULL FROM pg_policies \
             WHERE schemaname = 'public' AND tablename = $1 ORDER BY policyname",
        )
        .bind(table)
        .fetch_all(admin)
        .await
        .unwrap();
        let commandes: BTreeMap<String, usize> =
            politiques.iter().fold(BTreeMap::new(), |mut acc, (c, ..)| {
                *acc.entry(c.clone()).or_default() += 1;
                acc
            });
        let completes = politiques
            .iter()
            .all(|(cmd, using, check)| match cmd.as_str() {
                "ALL" | "UPDATE" => *using && *check,
                "INSERT" => *check,
                _ => *using,
            });
        let cles: Vec<(String, Vec<String>)> = sqlx::query_as(
            "SELECT r.relname::text, array_agg(a.attname::text ORDER BY a.attname) \
             FROM pg_constraint k \
             JOIN pg_class t ON t.oid = k.conrelid \
             JOIN pg_class r ON r.oid = k.confrelid \
             JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = ANY(k.conkey) \
             WHERE k.contype = 'f' AND t.relname = $1 AND r.relname NOT IN ('dossier', 'cabinet') \
               AND EXISTS (SELECT 1 FROM information_schema.columns c \
                           WHERE c.table_schema = 'public' AND c.table_name = r.relname \
                             AND c.column_name = 'dossier_id') \
             GROUP BY k.oid, r.relname",
        )
        .bind(table)
        .fetch_all(admin)
        .await
        .unwrap();
        let composites = cles
            .iter()
            .filter(|(_, colonnes)| colonnes.iter().any(|c| c == "dossier_id"))
            .count();
        let mut droits = Vec::new();
        for droit in ["SELECT", "INSERT", "UPDATE", "DELETE"] {
            let a: bool = sqlx::query_scalar(
                "SELECT has_table_privilege('sigma_application', ('public.' || $1)::regclass, $2)",
            )
            .bind(table)
            .bind(droit)
            .fetch_one(admin)
            .await
            .unwrap();
            if a {
                droits.push(droit.to_owned());
            }
        }
        if !droits.iter().any(|d| d == "UPDATE") {
            let colonnes: Vec<String> = sqlx::query_scalar(
                "SELECT column_name::text FROM information_schema.column_privileges \
                 WHERE table_schema = 'public' AND table_name = $1 \
                   AND grantee = 'sigma_application' AND privilege_type = 'UPDATE' \
                 ORDER BY column_name",
            )
            .bind(table)
            .fetch_all(admin)
            .await
            .unwrap();
            if !colonnes.is_empty() {
                droits.push(format!("UPDATE ({})", colonnes.join(", ")));
            }
        }
        lignes.push(format!(
            "| `{table}` | {} | {} | {} | {} | {} |",
            if activee && forcee { "oui" } else { "**non**" },
            commandes
                .iter()
                .map(|(c, n)| format!("{c} ×{n}"))
                .collect::<Vec<_>>()
                .join(", "),
            if completes { "oui" } else { "**non**" },
            if composites == cles.len() {
                format!("{composites} / {}", cles.len())
            } else {
                format!("**non** : {composites} / {}", cles.len())
            },
            droits.join(", "),
        ));
    }
    let definer: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = 'public' AND p.prosecdef",
    )
    .fetch_one(admin)
    .await
    .unwrap();
    lignes.push(String::new());
    lignes.push(format!(
        "Tables de L3 : **{}** ; fonctions `SECURITY DEFINER` du schéma : **{definer}**.",
        tables.len()
    ));
    lignes.join("\n") + "\n"
}

/// Les tableaux de `docs/lots/L3-bilan-isolation.md` sont ceux du code et de la base migrée.
#[tokio::test]
async fn le_bilan_d_isolation_de_l3_est_celui_du_code() {
    let env = commun::env().await;
    let m = monde(&env.admin).await;
    let texte = document();
    let routes = tableau_des_routes(&m);
    let tables = tableau_des_tables(&env.admin).await;
    let mut ecarts = Vec::new();
    if bloc(&texte, "routes-l3") != routes {
        ecarts.push(format!("routes-l3 attendu :\n{routes}"));
    }
    if bloc(&texte, "tables-l3") != tables {
        ecarts.push(format!("tables-l3 attendu :\n{tables}"));
    }
    assert!(
        ecarts.is_empty(),
        "docs/lots/L3-bilan-isolation.md n'est plus celui du code ; blocs à recopier :\n\n{}",
        ecarts.join("\n\n")
    );
    // Aucune table de L3 sans RLS forcée ni politique complète, aucune clé non composite, aucune
    // fonction `SECURITY DEFINER` (le document le dit ; le test le garantit).
    assert!(!tables.contains("**non**"), "{tables}");
    assert!(tables.contains("fonctions `SECURITY DEFINER` du schéma : **0**"));
}
