//! Cas d'isolation des routes du module `demandes_client` (L4, PR 13b-1 ; ADR 0042 point 3).
//!
//! Une seule action Cedar, `CreerDemandeClient` (administrateur, valideur, collaborateur ; pas
//! l'auditeur). Le membre des deux cabinets est administrateur de A et collaborateur de B. Chaque
//! dossier du monde a un client affecté et une demande réelle (`{demande_client}`) : celle d'un autre
//! dossier, placée sous un dossier de A, est absente (404 identique à un identifiant inexistant) ;
//! la liste d'un dossier ne contient jamais la demande d'un autre dossier ni d'un autre cabinet.
//! La création du harnais est un corps **invalide** (aucune ligne) : 400 pour qui a le droit, rien
//! n'est écrit ; les créations réelles sont dans `tests/demandes_client.rs`. Chaque demande du
//! harnais a une réponse du client (`{reponse}`) : la matérialisation en pièce interne vient avant
//! l'annulation (PR 13b-2b-1 : une demande répondue ne s'annule qu'une fois chaque réponse
//! matérialisée) : le premier appel d'un dossier crée la pièce (201), les suivants la rejouent (200).
//! Puis la première annulation aboutit (200), les suivantes sur la même demande rendent 409, et la
//! clôture « traitée » d'une demande annulée rend 409 pour qui a le droit (la clôture d'une demande
//! répondue est dans `tests/demandes_client.rs`). La liste des réponses a une réponse (200) pour qui
//! a le droit, 404 sinon.

use api::serveur::routes::demandes_client::Cas;
use api::serveur::routes::{CasUsage, Route};
use axum::http::StatusCode;
use uuid::Uuid;

use super::{Attendu, CasModule, Monde, Resultat, SOUS_RESSOURCES, attendu, attendu_croise};

pub(super) const CAS: CasModule = CasModule {
    attentes,
    hors_cabinet: CasModule::AUCUN.hors_cabinet,
};

/// Demande réelle du dossier.
fn demande_de(dossier: api::base::IdDossier) -> Uuid {
    *SOUS_RESSOURCES
        .lock()
        .unwrap()
        .get(&(dossier.uuid(), "demande_client"))
        .expect("demande au client du dossier de test")
}

#[allow(clippy::too_many_lines)] // Table des attentes : une ligne par acteur et par route.
fn attentes(route: &Route, m: &Monde) -> Option<Vec<Attendu>> {
    use Resultat::{ListeContient, Ressource, Statut};
    let (a, b) = (&m.a, &m.b);
    let interdit = || Statut(StatusCode::FORBIDDEN);
    let absent = || Statut(StatusCode::NOT_FOUND);
    let invalide = || Statut(StatusCode::BAD_REQUEST);
    let ok = || Statut(StatusCode::OK);
    let cree = || Statut(StatusCode::CREATED);
    let deja = || Statut(StatusCode::CONFLICT);
    let croise =
        |r: Resultat| attendu_croise(a.administrateur, a.cabinet, a.dossier, a.autre_dossier, r);
    let CasUsage::DemandesClient(cas) = route.cas_usage else {
        return None;
    };
    let liste = |d| ListeContient {
        cle: "demandes",
        present: demande_de(d),
        absents: [a.dossier, a.autre_dossier, b.dossier, b.autre_dossier]
            .into_iter()
            .filter(|x| *x != d)
            .map(demande_de)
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
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.dossier, liste(b.dossier)),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        // Tableau des mouvements à justifier (PR 13b-4) : lecture seule des trois rôles qui gèrent les
        // demandes ; l'auditeur est refusé (403) ; un dossier non affecté ou d'un autre cabinet est
        // absent (404). Le contenu agrégé d'un dossier : `tests/mouvements_a_justifier.rs`.
        Cas::Mouvements => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(a.administrateur, a.cabinet, a.autre_dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Lire => vec![
            attendu(
                a.administrateur,
                a.cabinet,
                a.dossier,
                Ressource(demande_de(a.dossier)),
            ),
            attendu(
                m.valideur,
                a.cabinet,
                a.dossier,
                Ressource(demande_de(a.dossier)),
            ),
            attendu(
                a.collaborateur,
                a.cabinet,
                a.dossier,
                Ressource(demande_de(a.dossier)),
            ),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(
                m.multi,
                b.cabinet,
                b.dossier,
                Ressource(demande_de(b.dossier)),
            ),
            // Demande du second dossier de A, sous le premier : absente (aucune fuite).
            croise(absent()),
        ],
        Cas::Creer => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, invalide()),
            attendu(m.valideur, a.cabinet, a.dossier, invalide()),
            attendu(a.collaborateur, a.cabinet, a.dossier, invalide()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, invalide()),
            attendu(m.multi, b.cabinet, b.dossier, invalide()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
        ],
        Cas::Annuler => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            // Déjà annulée.
            attendu(m.valideur, a.cabinet, a.dossier, deja()),
            attendu(a.collaborateur, a.cabinet, a.dossier, deja()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, ok()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Demande du second dossier de A, sous le premier : absente.
            croise(absent()),
        ],
        Cas::Reponses => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, ok()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, b.cabinet, b.dossier, ok()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Demande du second dossier de A, sous le premier : absente (aucune fuite).
            croise(absent()),
        ],
        // La réponse du harnais (écrite par le client, sous le rôle du portail) se matérialise une
        // fois : 201 au premier appel d'un dossier, 200 (rejeu) ensuite.
        Cas::Materialiser => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, cree()),
            attendu(m.valideur, a.cabinet, a.dossier, ok()),
            attendu(a.collaborateur, a.cabinet, a.dossier, ok()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, cree()),
            attendu(m.multi, b.cabinet, b.dossier, cree()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            // Demande et réponse du second dossier de A, sous le premier : absentes.
            croise(absent()),
        ],
        // La demande est déjà annulée (route précédente) : 409 pour qui a le droit.
        Cas::Clore => vec![
            attendu(a.administrateur, a.cabinet, a.dossier, deja()),
            attendu(m.valideur, a.cabinet, a.dossier, deja()),
            attendu(a.collaborateur, a.cabinet, a.dossier, deja()),
            attendu(m.auditeur, a.cabinet, a.dossier, interdit()),
            attendu(a.collaborateur, a.cabinet, a.autre_dossier, absent()),
            attendu(m.multi, a.cabinet, a.autre_dossier, deja()),
            attendu(m.multi, b.cabinet, b.dossier, deja()),
            attendu(m.multi, b.cabinet, b.autre_dossier, absent()),
            croise(absent()),
        ],
    })
}
