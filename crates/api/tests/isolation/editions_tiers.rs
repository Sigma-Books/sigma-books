//! Cas d'isolation des routes du module `editions_tiers` (PR 10 de `docs/lots/L3.md`, L3-20 ;
//! ADR 0033) : balance âgée, grand livre et balance auxiliaires, relevé de compte, toutes en
//! lecture, ouvertes aux quatre rôles du cabinet (`ConsulterEditionsTiers`, `roles/tiers.cedar`)
//! sur les dossiers qu'ils voient. Les cas génériques du harnais ajoutent l'autre cabinet, le
//! dossier non affecté et l'absence de session ; le relevé ajoute le tiers d'un autre dossier
//! placé dans le chemin (404 identique). Résultats chiffrés : `tests/editions_tiers.rs`.

use api::base::IdDossier;
use api::serveur::routes::editions_tiers::Cas;
use api::serveur::routes::{CasUsage, Route};
use axum::http::StatusCode;

use super::{Attendu, CasModule, Monde, Resultat, attendu, attendu_croise};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{Ressource, Statut};
    let (a, b) = (&m.a, &m.b);
    let ok = || Statut(StatusCode::OK);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let CasUsage::EditionsTiers(cas) = route.cas_usage else {
        return None;
    };
    Some(match cas {
        Cas::BalanceAgee | Cas::GrandLivre | Cas::Balance => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            // L'auditeur consulte les éditions de tiers.
            attendu(m.auditeur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Releve => {
            let tiers = |d: IdDossier| Ressource(m.fixtures[&d].tiers);
            vec![
                attendu(a.administrateur, a.cabinet, a.dossier, tiers(a.dossier)),
                attendu(
                    a.administrateur,
                    a.cabinet,
                    a.autre_dossier,
                    tiers(a.autre_dossier),
                ),
                attendu(m.valideur, a.cabinet, a.dossier, tiers(a.dossier)),
                attendu(m.auditeur, a.cabinet, a.dossier, tiers(a.dossier)),
                attendu(a.collaborateur, a.cabinet, a.dossier, tiers(a.dossier)),
                attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
                attendu(m.multi, b.cabinet, b.dossier, tiers(b.dossier)),
                attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
                // Le tiers d'un autre dossier (du même cabinet ou d'un autre) : 404.
                attendu_croise(
                    a.administrateur,
                    a.cabinet,
                    a.dossier,
                    a.autre_dossier,
                    absent(),
                ),
                attendu_croise(a.administrateur, a.cabinet, a.dossier, b.dossier, absent()),
            ]
        }
    })
}
