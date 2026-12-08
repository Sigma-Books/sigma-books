//! Cas d'isolation des routes du module `prelevements` (PR 14 de `docs/lots/L3.md`, L3-24).
//!
//! Rôles (plan C6, `roles/tresorerie.cedar`) : lecture `ConsulterTresorerie` (administrateur,
//! valideur, collaborateur, auditeur) ; paramétrage des règles `ParametrerReleves` et désignation
//! des comptes `ParametrerTresorerie` (administrateur, valideur) ; proposition
//! `ProposerPrelevement` (administrateur, valideur, collaborateur). Le membre des deux cabinets est
//! administrateur de A et collaborateur de B.
//!
//! Chaque dossier du monde a une règle de suggestion et un import réels (`{regle}`, `{import}`,
//! PR 12b) : ceux d'un autre dossier, placés sous un dossier de A, sont absents (404 identique à
//! un identifiant inexistant). Le paramétrage publie une version à chaque appel (201, identifiant
//! de la règle) ; la désignation crée la version 1, puis 409 `aucun_changement` ; les lignes de
//! l'import fixe sont déjà proposées par le module des relevés (parcouru avant celui-ci) : la
//! proposition rend 409 `prelevement_aucune_proposition` à qui en a le droit.

use api::serveur::routes::prelevements::Cas;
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
    let ok = || Statut(StatusCode::OK);
    let conflit = || Statut(StatusCode::CONFLICT);
    let cree = || Statut(StatusCode::CREATED);
    let croise = || {
        attendu_croise(
            a.administrateur,
            a.cabinet,
            a.dossier,
            a.autre_dossier,
            absent(),
        )
    };
    let CasUsage::Prelevements(cas) = route.cas_usage else {
        return None;
    };
    Some(match cas {
        Cas::ListerParametrages
        | Cas::ListerCodes
        | Cas::LireComptes
        | Cas::ListerPropositions
        | Cas::Reconnaissance => {
            let mut v = vec![
                attendu(a.administrateur, a.cabinet, a.dossier, ok()),
                attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
                attendu(m.valideur, a.cabinet, a.dossier, ok()),
                attendu(m.auditeur, a.cabinet, a.dossier, ok()),
                attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
                attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
                attendu(m.valideur, a.cabinet, a.autre_dossier, absent()),
                attendu(m.multi, b.cabinet, b.dossier, ok()),
                attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            ];
            if cas == Cas::Reconnaissance {
                // Import du second dossier de A, sous le premier : absent.
                v.push(croise());
            }
            v
        }
        Cas::PublierParametrage => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, Cree),
            attendu(m.valideur, a.cabinet, a.dossier, Cree),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, Cree),
            // Collaborateur dans B : le paramétrage lui est refusé.
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Règle du second dossier de A, sous le premier : absente.
            croise(),
        ],
        Cas::DesignerCompte => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, cree()),
            // Même compte, déjà désigné : aucun changement.
            attendu(m.valideur, a.cabinet, a.dossier, conflit()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, cree()),
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Proposer => vec![
            // Lignes déjà proposées par le module des relevés : 409, rien n'est ajouté.
            attendu(a.administrateur, a.cabinet, a.dossier, conflit()),
            attendu(m.valideur, a.cabinet, a.dossier, conflit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, conflit()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, conflit()),
            // Collaborateur affecté dans B : la proposition lui est permise.
            attendu(m.multi, b.cabinet, b.dossier, conflit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Import du second dossier de A, sous le premier : absent.
            croise(),
        ],
    })
}
