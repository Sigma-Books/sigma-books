//! Cas d'isolation des routes du module `portail` (L4 PR 13a ; ADR 0042) : dépôt et liste des
//! pièces du client.
//!
//! Le monde du harnais ne contient que des membres du cabinet, et le portail n'est pas branché :
//! **toute** requête d'un membre du cabinet, administrateur compris, donne le 404 uniforme
//! (octet pour octet celui d'une ressource inexistante), même sur son propre dossier. Les
//! scénarios d'un client réel (affectation, dossier d'autrui, affectation retirée, compte
//! suspendu, session expirée) sont dans `tests/portail.rs`.

use api::serveur::routes::Route;
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    let (a, b) = (&m.a, &m.b);
    let absent = || Resultat::Statut(StatusCode::NOT_FOUND);
    match route.chemin {
        "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/pieces"
        | "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/demandes"
        | "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/demandes/{demande_client}/reponses" => {
            Some(vec![
                attendu(a.administrateur, a.cabinet, a.dossier, absent()),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, absent()),
                attendu(a.collaborateur, a.cabinet, a.dossier, absent()),
                attendu(m.valideur, a.cabinet, a.dossier, absent()),
                attendu(m.auditeur, a.cabinet, a.dossier, absent()),
                attendu(m.multi, b.cabinet, b.dossier, absent()),
                attendu(b.administrateur, b.cabinet, b.dossier, absent()),
            ])
        }
        _ => None,
    }
}
