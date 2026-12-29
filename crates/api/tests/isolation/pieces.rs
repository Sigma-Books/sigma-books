//! Cas d'isolation des routes du module `pieces` (PR 12 ; ADR 0015).
//!
//! Chaque dossier du monde a une pièce réelle, sous-ressource `{piece}` de ses routes : le
//! harnais vérifie en outre, pour chaque route d'une pièce, que la pièce d'un autre dossier
//! (de B, ou non affecté) placée sous un dossier de A donne le même 404 qu'une pièce
//! inexistante. Isolation détaillée, doublons et altérations : `tests/pieces.rs`.

use api::serveur::routes::{Methode, Route};
use axum::Router;
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu, attendu_croise, envoyer};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{Cree, Statut};
    if let Some(attentes) = attentes_doublons(route, m) {
        return Some(attentes);
    }
    let (a, b) = (&m.a, &m.b);
    let ok = || Statut(StatusCode::OK);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    Some(match route.chemin {
        // Le même fichier : créé dans le premier dossier de A, signalé en doublon au second
        // dépôt dans ce dossier (200), créé sans avertissement dans un autre dossier ou un autre
        // cabinet (F3.5).
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces" if route.methode == Methode::Post => {
            vec![
                attendu(a.administrateur, a.cabinet, a.dossier, Cree),
                attendu(m.valideur, a.cabinet, a.dossier, ok()),
                attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
                attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, Cree),
                attendu(m.multi, b.cabinet, b.dossier, Cree),
                attendu(b.administrateur, b.cabinet, b.dossier, ok()),
            ]
        }
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/internes" => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, Cree),
            attendu(a.collaborateur, a.cabinet, a.dossier, Cree),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, Cree),
        ],
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces" => vec![
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        // Contenu et historique des états : les rôles qui consultent ; pièce d'un autre dossier
        // absente.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/contenu"
        | "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/traitement"
        | "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/pages" => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            // Pièce du second dossier de A, sous le premier : absente même pour
            // l'administrateur.
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
        ],
        // Image d'une page (PR 16a-3) : les pièces du monde n'ont aucun dérivé, donc 404 pour tous
        // (la pièce d'un autre dossier aussi) ; images réelles : `tests/images_derivees.rs`.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/image" => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, absent()),
            attendu(m.auditeur, a.cabinet, a.dossier, absent()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, absent()),
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
        ],
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/ecart" => vec![
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu_croise(m.multi, b.cabinet, b.dossier, a.dossier, absent()),
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            // Déjà écartée : absente.
            attendu(m.valideur, a.cabinet, a.dossier, absent()),
        ],
        // Libération de la quarantaine (PR 4c) : administrateur seul ; les pièces du monde ne sont
        // pas en quarantaine, et celle du dossier est écartée par le cas `ecart` qui précède (404).
        // Libération réelle : `tests/superviseur.rs` et `tests/audit.rs`.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/liberation" => vec![
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(m.valideur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
            attendu(a.administrateur, a.cabinet, a.dossier, absent()),
        ],
        // Retraitement (PR 8) : les rôles qui déposent ; la pièce du monde n'est pas en traitement
        // manuel (ni analyse active en test) : 409 pour qui a le droit, jamais un effet.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/retraitement" => vec![
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu_croise(m.multi, b.cabinet, b.dossier, a.dossier, absent()),
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
        ],
        _ => return None,
    })
}

/// Routes des doublons proposés d'une pièce et de leur décision (PR 10b).
fn attentes_doublons(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::Statut;
    let (a, b) = (&m.a, &m.b);
    let ok = || Statut(StatusCode::OK);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    Some(match route.chemin {
        // Doublons proposés (PR 10b) : lecture pour les rôles qui consultent ; pièce d'un autre
        // dossier absente.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/doublons" => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu_croise(m.multi, b.cabinet, b.dossier, a.dossier, absent()),
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
        ],
        // Décision sur un doublon (PR 10b, `DecideDoublon`) : administrateur, valideur,
        // collaborateur ; ni l'auditeur ni le client. La paire du corps d'exemple n'existe pas :
        // 404 pour qui a le droit, jamais un effet. Décisions réelles : `tests/decision_doublon.rs`.
        "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/doublons/decision" => vec![
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.administrateur, a.cabinet, a.dossier, absent()),
            attendu(m.valideur, a.cabinet, a.dossier, absent()),
            attendu(a.collaborateur, a.cabinet, a.dossier, absent()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu_croise(m.multi, b.cabinet, b.dossier, a.dossier, absent()),
            attendu_croise(
                a.administrateur,
                a.cabinet,
                a.dossier,
                a.autre_dossier,
                absent(),
            ),
        ],
        _ => return None,
    })
}

/// Libération de la quarantaine et ré-authentification (PR 4d), avec la décision Cedar réelle
/// **et** forcée à « autorisé » : l'ordre est autorisation (rôle), fraîcheur de la session, puis
/// validation du corps. La pièce de A mise en quarantaine n'est jamais touchée par un refus, et
/// aucune entrée d'audit n'est écrite.
pub(super) async fn liberation_exige_la_reauthentification(
    admin: &sqlx::PgPool,
    routeur: &Router,
    m: &Monde,
    cedar_force: bool,
) {
    let a = &m.a;
    let piece = super::SOUS_RESSOURCES
        .lock()
        .unwrap()
        .get(&(a.dossier.uuid(), "piece"))
        .copied()
        .unwrap();
    for (rang, etat) in [(1, "recue"), (2, "quarantaine")] {
        sqlx::query(
            "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
             etat, cree_le) VALUES ($1, $2, $3, $4, 1, $5, now())",
        )
        .bind(a.cabinet.uuid())
        .bind(a.dossier.uuid())
        .bind(piece)
        .bind(rang)
        .bind(etat)
        .execute(admin)
        .await
        .unwrap();
    }
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{piece}/liberation",
        a.cabinet, a.dossier
    );
    let valide = r#"{"motif":"Faux positif"}"#;
    let long = format!(r#"{{"motif":"{}"}}"#, "x".repeat(1001));
    let etats = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT etat FROM traitement_piece WHERE cabinet_id = $1 AND dossier_id = $2 \
             AND piece_id = $3 ORDER BY rang",
        )
        .bind(a.cabinet.uuid())
        .bind(a.dossier.uuid())
        .bind(piece)
        .fetch_all(admin)
        .await
        .unwrap()
    };
    let audits = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2",
        )
        .bind(a.cabinet.uuid())
        .bind(a.dossier.uuid())
        .fetch_one(admin)
        .await
        .unwrap()
    };
    let avant = audits().await;
    let (ancienne, hors_delai) = (Some(3600), Some(301));
    // (a) L'administrateur à session périmée, corps valide ou non : 403, jamais 400 ni 409.
    for anciennete in [ancienne, hors_delai, Some(-60)] {
        for corps in [valide, r#"{"motif":""}"#, "{}", long.as_str()] {
            let r = envoyer(routeur, &chemin, Some(a.administrateur), corps, anciennete).await;
            assert_eq!(
                r.statut,
                StatusCode::FORBIDDEN,
                "admin périmé {anciennete:?} {cedar_force} : {}",
                r.texte()
            );
        }
    }
    // (b) Un non-administrateur à session périmée : même refus 403 que sans ré-authentification
    // (le rôle d'abord ; aucune fuite sur l'état de la pièce).
    for u in [m.valideur, a.collaborateur, m.auditeur] {
        let sans = envoyer(routeur, &chemin, Some(u), valide, None).await;
        let perime = envoyer(routeur, &chemin, Some(u), valide, ancienne).await;
        assert_eq!(sans.statut, StatusCode::FORBIDDEN, "{}", sans.texte());
        assert_eq!(perime.statut, sans.statut);
        assert_eq!(perime.texte(), sans.texte());
    }
    // (c) L'ordre : session fraîche et corps invalide donne 400 (la validation vient après la
    // fraîcheur), et rien n'a bougé.
    for corps in [r#"{"motif":""}"#, "{}", long.as_str()] {
        let r = envoyer(routeur, &chemin, Some(a.administrateur), corps, None).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{}", r.texte());
    }
    assert_eq!(etats().await, ["recue", "quarantaine"]);
    assert_eq!(audits().await, avant);
    // Un autre cabinet reste aveugle : la pièce de A sous B est absente (404 indiscernable).
    let r = envoyer(
        routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{piece}/liberation",
            m.b.cabinet, m.b.dossier
        ),
        Some(m.b.administrateur),
        valide,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    // Enfin, session fraîche : la libération a lieu (et une seule entrée d'audit).
    let r = envoyer(routeur, &chemin, Some(a.administrateur), valide, Some(299)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(etats().await, ["recue", "quarantaine", "manuelle"]);
    assert_eq!(audits().await, avant + 1);
}
