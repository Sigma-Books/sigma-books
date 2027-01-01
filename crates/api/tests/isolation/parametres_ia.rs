//! Cas d'isolation des routes du module `parametres_ia` (L4, PR 17-2 ; ADR 0036, amendement).
//!
//! Lecture `ConsulterParametresIa` : administrateur, valideur, collaborateur, auditeur (jamais le
//! client). Écriture `ParametrerIaDossier` : **administrateur seul**. Le membre des deux cabinets est
//! administrateur de A et collaborateur de B (affecté au premier dossier de B). L'écriture du monde
//! allume l'interrupteur d'un dossier sans réglage (version 0, 200) ; rejouée sur le même dossier par
//! un autre administrateur, elle ne change rien (200, `inchange`). Le réglage d'un dossier n'est jamais
//! vu ni écrit depuis un autre dossier ou un autre cabinet.

use api::serveur::routes::parametres_ia::Cas;
use api::serveur::routes::{CasUsage, Route};
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::Statut;
    let (a, b) = (&m.a, &m.b);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let ok = || Statut(StatusCode::OK);
    let CasUsage::ParametresIa(cas) = route.cas_usage else {
        return None;
    };
    Some(match cas {
        Cas::Lire => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            // Collaborateur non affecté au second dossier : absent.
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            // Le membre des deux cabinets est collaborateur de B : il lit, sur son dossier seulement.
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Ecrire => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, interdit()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            // Administrateur de A sur le second dossier : déjà réglé ci-dessus, rien ne change.
            attendu(m.multi, a.cabinet, a.autre_dossier, ok()),
            // Collaborateur de B : refusé ; second dossier de B : absent.
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            attendu(b.administrateur, b.cabinet, b.dossier, ok()),
        ],
    })
}
