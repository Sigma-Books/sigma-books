//! Cas d'isolation des routes du module `rapprochement` (PR 13a de `docs/lots/L3.md`, L3-23 ;
//! ADR 0034 point 9).
//!
//! Rôles (plan C6, `roles/tresorerie.cedar`) : pointer et rompre (`PointerReleve`,
//! `RomprePointage`) : administrateur, valideur, collaborateur ; lecture (`ConsulterTresorerie`) :
//! les quatre rôles du cabinet. Le membre des deux cabinets est administrateur de A et
//! collaborateur de B. Les cas génériques du harnais ajoutent, pour chaque route, l'autre
//! cabinet, le dossier non affecté, la sous-ressource (compte de trésorerie, pointage) d'un autre
//! dossier placée dans le chemin (404 identique) et l'absence de session.
//!
//! - Le pointage d'exemple cite des lignes inexistantes : 422 `pointage_ligne_inconnue` pour qui a
//!   le droit (le rôle, le dossier et le compte de trésorerie sont contrôlés **avant** les
//!   lignes), rien n'est écrit.
//! - Le pointage des propositions validées n'en trouve aucune (aucune proposition du monde n'est
//!   validée) : 409 `pointage_aucune_proposition`.
//! - La rupture porte sur le pointage fixe de chaque dossier : elle réussit **une fois par
//!   dossier** ; le second appel sur le même dossier est refusé (409 `pointage_deja_rompu`), ce
//!   qui prouve que le premier a bien écrit.
//! - Le figement (PR 13b, `FigerRapprochement` : administrateur et valideur) vise une date passée
//!   fixe : il réussit à chaque appel permis (ajout seul) ; le collaborateur et l'auditeur sont
//!   refusés par Cedar (403), sans rien écrire.

use api::serveur::routes::rapprochement::Cas;
use api::serveur::routes::{CasUsage, Route};
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu, attendu_croise};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{Cree, Statut};
    let (a, b) = (&m.a, &m.b);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let refuse = || Statut(StatusCode::UNPROCESSABLE_ENTITY);
    let conflit = || Statut(StatusCode::CONFLICT);
    let ok = || Statut(StatusCode::OK);
    let CasUsage::Rapprochement(cas) = route.cas_usage else {
        return None;
    };
    Some(match cas {
        Cas::Pointer | Cas::PointerPropositions => {
            let refus = || {
                if cas == Cas::Pointer {
                    refuse()
                } else {
                    conflit()
                }
            };
            vec![
                attendu(a.administrateur, a.cabinet, a.dossier, refus()),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, refus()),
                attendu(m.valideur, a.cabinet, a.dossier, refus()),
                attendu(a.collaborateur, a.cabinet, a.dossier, refus()),
                attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
                attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
                attendu(m.valideur, a.cabinet, a.autre_dossier, absent()),
                attendu(m.multi, b.cabinet, b.dossier, refus()),
                attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
                attendu_croise(a.administrateur, a.cabinet, a.dossier, b.dossier, absent()),
                attendu_croise(m.valideur, a.cabinet, a.dossier, a.autre_dossier, absent()),
            ]
        }
        Cas::Rompre => vec![
            // L'auditeur, refusé par Cedar, ne consomme pas la rupture.
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu_croise(a.administrateur, a.cabinet, a.dossier, b.dossier, absent()),
            attendu(a.administrateur, a.cabinet, a.dossier, Cree),
            attendu(m.valideur, a.cabinet, a.dossier, conflit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, conflit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, Cree),
            // Collaborateur affecté dans B : la rupture lui est permise.
            attendu(m.multi, b.cabinet, b.dossier, Cree),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Figer => vec![
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.administrateur, a.cabinet, a.dossier, Cree),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, Cree),
            attendu(m.valideur, a.cabinet, a.dossier, Cree),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.valideur, a.cabinet, a.autre_dossier, absent()),
            // Collaborateur dans B : Cedar refuse avant tout effet.
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            attendu_croise(a.administrateur, a.cabinet, a.dossier, b.dossier, absent()),
            attendu_croise(m.valideur, a.cabinet, a.dossier, a.autre_dossier, absent()),
        ],
        Cas::ListerPointages
        | Cas::Suggestions
        | Cas::LignesEcriture
        | Cas::Etat
        | Cas::ListerEtats => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            attendu_croise(a.administrateur, a.cabinet, a.dossier, b.dossier, absent()),
            attendu_croise(m.valideur, a.cabinet, a.dossier, a.autre_dossier, absent()),
        ],
    })
}
