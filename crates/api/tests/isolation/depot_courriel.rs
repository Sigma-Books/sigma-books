//! Cas d'isolation des routes du module `depot_courriel` (L4, PR 14b-1 ; ADR 0042 point 6, ADR 0044).
//!
//! Action `GererAdresseDepot` : **administrateur seul** (`roles/ia.cedar`). Le membre des deux
//! cabinets est administrateur de A et collaborateur de B (affecté au premier dossier de B). Les
//! routes se suivent dans l'ordre de la table : lecture, émission, révocation. L'émission réussit
//! pour chaque administrateur sur son dossier ; la révocation ferme celle que l'émission a créée
//! (204, y compris quand plus aucune adresse n'est vivante : idempotent). Une adresse d'un dossier n'est
//! jamais fermée ni vue depuis un autre dossier ou un autre cabinet.

use api::serveur::routes::Route;
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{Cree, Statut};
    let (a, b) = (&m.a, &m.b);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let ok = || Statut(StatusCode::OK);
    let sans_contenu = || Statut(StatusCode::NO_CONTENT);
    let refus = |autres: Vec<Attendu>| {
        // Refus communs : tout rôle autre qu'administrateur, ou non affecté.
        let mut v = vec![
            attendu(m.valideur, a.cabinet, a.dossier, interdit()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            // Collaborateur de B : refusé ; second dossier de B, non affecté : absent.
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ];
        v.extend(autres);
        v
    };
    match (route.methode.nom(), route.chemin) {
        ("GET", "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel") => Some(refus(vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(b.administrateur, b.cabinet, b.dossier, ok()),
        ])),
        ("POST", "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel/adresse") => {
            Some(refus(vec![
                attendu(a.administrateur, a.cabinet, a.dossier, Cree),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, Cree),
                attendu(m.multi, a.cabinet, a.autre_dossier, Cree),
                attendu(b.administrateur, b.cabinet, b.dossier, Cree),
            ]))
        }
        ("DELETE", "/api/cabinets/{cabinet}/dossiers/{dossier}/depot-courriel/adresse") => {
            Some(refus(vec![
                // Idempotent : la première révocation ferme l'adresse ouverte par l'émission
                // précédente, la suivante ne trouve plus rien et répond 204 de même.
                attendu(a.administrateur, a.cabinet, a.dossier, sans_contenu()),
                attendu(a.administrateur, a.cabinet, a.dossier, sans_contenu()),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, sans_contenu()),
                attendu(b.administrateur, b.cabinet, b.dossier, sans_contenu()),
            ]))
        }
        _ => None,
    }
}
