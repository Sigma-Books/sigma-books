//! Cas d'isolation des routes du module `regles_imputation` (L4, PR 11a ; ADR 0041).
//!
//! Rôles (`roles/ia.cedar`) : lecture `ConsulterReglesImputation` (administrateur, valideur,
//! collaborateur ; **pas l'auditeur**) ; saisie `CreerRegleImputation` et désactivation
//! `DesactiverRegleImputation` (administrateur, valideur). Le membre des deux cabinets est
//! administrateur de A et collaborateur de B.
//!
//! Chaque dossier du monde a une règle réelle (`{regle_imputation}`) : celle d'un autre dossier,
//! placée sous un dossier de A, est absente (404 identique à un identifiant inexistant) ; la liste
//! d'un dossier ne contient jamais la règle d'un autre dossier ni d'un autre cabinet. La
//! désactivation est la dernière route du module : la première la fait aboutir (200), les suivantes
//! rendent 409 (déjà archivée). L'activation et le rejet la précèdent : la règle est déjà active, donc 409.

use api::serveur::routes::regles_imputation::Cas;
use api::serveur::routes::{CasUsage, Route};
use axum::http::StatusCode;
use uuid::Uuid;

use super::{Attendu, CasModule, Monde, Resultat, SOUS_RESSOURCES, attendu, attendu_croise};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

/// Règle réelle du dossier.
fn regle_de(dossier: api::base::IdDossier) -> Uuid {
    *SOUS_RESSOURCES
        .lock()
        .unwrap()
        .get(&(dossier.uuid(), "regle_imputation"))
        .expect("règle d'imputation du dossier de test")
}

#[allow(clippy::too_many_lines)] // Une branche par cas de route.
fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{Cree, ListeContient, Ressource, Statut};
    let (a, b) = (&m.a, &m.b);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let croise =
        |r: Resultat| attendu_croise(a.administrateur, a.cabinet, a.dossier, a.autre_dossier, r);
    let CasUsage::ReglesImputation(cas) = route.cas_usage else {
        return None;
    };
    let liste = |d| ListeContient {
        cle: "regles",
        present: regle_de(d),
        absents: [a.dossier, a.autre_dossier, b.dossier, b.autre_dossier]
            .into_iter()
            .filter(|x| *x != d)
            .map(regle_de)
            .collect(),
    };
    Some(match cas {
        Cas::Lister => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, liste(a.dossier)),
            attendu(
                a.administrateur,
                a.cabinet,
                a.autre_dossier,
                liste(a.autre_dossier),
            ),
            attendu(m.valideur, a.cabinet, a.dossier, liste(a.dossier)),
            attendu(a.collaborateur, a.cabinet, a.dossier, liste(a.dossier)),
            // Collaborateur non affecté au second dossier : absent ; l'auditeur n'a pas l'action.
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.dossier, liste(b.dossier)),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Lire => vec![
            attendu(
                a.administrateur,
                a.cabinet,
                a.dossier,
                Ressource(regle_de(a.dossier)),
            ),
            attendu(
                m.valideur,
                a.cabinet,
                a.dossier,
                Ressource(regle_de(a.dossier)),
            ),
            attendu(
                a.collaborateur,
                a.cabinet,
                a.dossier,
                Ressource(regle_de(a.dossier)),
            ),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(
                m.multi,
                b.cabinet,
                b.dossier,
                Ressource(regle_de(b.dossier)),
            ),
            // Règle du second dossier de A, sous le premier : absente (aucune fuite).
            croise(absent()),
        ],
        Cas::Creer => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, Cree),
            attendu(m.valideur, a.cabinet, a.dossier, Cree),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, Cree),
            // Collaborateur dans B : la saisie lui est refusée.
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        // Les règles du monde sont des règles saisies déjà actives (ces routes précèdent la
        // désactivation) : l'activation et le rejet (d'une règle apprise proposée, qu'aucune règle du
        // monde n'est) rendent 409 (état) à un administrateur ou un valideur autorisé, jamais 200.
        Cas::Activer | Cas::Rejeter => vec![
            attendu(
                a.administrateur,
                a.cabinet,
                a.dossier,
                Statut(StatusCode::CONFLICT),
            ),
            attendu(
                m.valideur,
                a.cabinet,
                a.dossier,
                Statut(StatusCode::CONFLICT),
            ),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(
                m.multi,
                a.cabinet,
                a.autre_dossier,
                Statut(StatusCode::CONFLICT),
            ),
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Règle du second dossier de A, sous le premier : absente.
            croise(absent()),
        ],
        Cas::Desactiver => vec![
            attendu(
                a.administrateur,
                a.cabinet,
                a.dossier,
                Statut(StatusCode::OK),
            ),
            // Déjà archivée.
            attendu(
                m.valideur,
                a.cabinet,
                a.dossier,
                Statut(StatusCode::CONFLICT),
            ),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, Statut(StatusCode::OK)),
            attendu(m.multi, b.cabinet, b.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Règle du second dossier de A, sous le premier : absente.
            croise(absent()),
        ],
    })
}
