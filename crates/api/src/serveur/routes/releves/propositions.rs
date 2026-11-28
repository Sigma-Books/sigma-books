//! Propositions de brouillon tirées des lignes d'un import (L3-22, PR 12b ; ADR 0034 point 8 ;
//! règle absolue 6 ; spec §9.6).
//!
//! `POST …/releves/imports/{import}/propositions`, corps facultatif `{"lignes":[…]}` (lignes de
//! cet import ; à défaut, ses lignes **sans proposition en cours**, dans l'ordre du fichier),
//! `propositions_max` lignes au plus par appel. **Action explicite** : chaque ligne retenue donne
//! un **brouillon** (jamais une écriture validée : la validation humaine de L2 reste le seul
//! chemin vers le journal), créé par la fonction partagée de la saisie
//! (`routes::brouillard::proposer`, **mêmes contrôles** que la saisie : compte, tiers, journal,
//! période, échelle de la devise de tenue), avec le relevé comme **pièce principale** (A'6 ;
//! AUDCIF art. 17). Le brouillon débite le compte de trésorerie d'une entrée d'argent (crédite
//! pour une sortie), dans son journal, à la date d'opération, pour le montant entier de la ligne.
//!
//! - **Contrepartie** : la première règle active qui correspond ([`super::regles`]) ; sinon le
//!   **compte d'attente désigné** (statut « à justifier », spec §9.6). Sans désignation, une ligne
//!   sans règle refuse l'appel entier (409 `releve_compte_attente_non_designe`, avant toute
//!   écriture) : Odoo refuse une ligne de relevé sans compte d'attente
//!   (`account/models/account_bank_statement_line.py:635-642`).
//! - **Une ligne, un brouillon en cours** : une ligne déjà proposée dont le brouillon existe
//!   encore ou est devenu une écriture validée est ignorée (`deja_proposee`), comme Tryton
//!   n'applique pas les règles à une origine qui a déjà des lignes
//!   (`account_statement_rule/account.py:48-49`). Un brouillon supprimé rend la ligne de nouveau
//!   proposable. Le reliquat n'est pas exigé nul (Tryton `statement.py:605`, non repris : ADR 0034
//!   point 5).
//! - **Compte de trésorerie archivé** : 409 `compte_tresorerie_archive`, comme Odoo refuse de
//!   comptabiliser dans un journal archivé (`account/models/account_move.py:5702-5706`) et comme
//!   l'arrêté de caisse (amendement du 2026-11-28 de l'ADR 0034). Pièce écartée : 409
//!   `piece_ecartee`.
//! - **Ligne ignorée sans refus** (`ignorees`, avec un code) : montant nul (une ligne d'écriture à
//!   zéro est refusée, ADR 0029 point 4), devise lue différente de celle du compte (L6),
//!   refus de la saisie (période clôturée, compte inactif, échelle…), comme l'arrêté de caisse
//!   garde son procès-verbal quand la saisie refuse l'écart. Aucune ligne proposée : 409
//!   `releve_aucune_proposition` avec la liste des lignes ignorées.
//!
//! Le libellé du brouillon est celui de la règle, sinon celui de la ligne, ramené à un texte court
//! (espaces réduits, caractères de contrôle et de format retirés, 200 caractères) ; les alertes de
//! `formats` de la ligne (formule, caractère bidirectionnel) accompagnent la proposition.
//!
//! Verrous : pièce du relevé `FOR SHARE` (rang 4), puis compteur de pointage du compte `FOR
//! UPDATE` (rang 8) : deux appels concurrents sur le même import se suivent et ne proposent pas
//! deux fois la même ligne.

use std::collections::BTreeSet;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use syscohada::RoleCompte;
use uuid::Uuid;

use super::import::{VueAlerte, alertes};
use super::regles::{LigneRegardee, montant, premiere, regles_actives, texte_montant};
use super::{donnee, instant};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{PieceALier, verrouiller_piece};
use crate::base::releves::import::{self as base, LigneLue, NouvelleProposition};
use crate::base::releves::lire_depot;
use crate::base::tresorerie::{self, CompteTresorerieLu};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CorpsUniforme, ErreurApi, MotifConflit};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::parametres;
use crate::serveur::routes::{Requete, Resultat};

/// Lignes d'un import relues pour le choix par défaut, au plus (limite d'un fichier).
const LIGNES_LUES_MAX: i64 = 20_000;
/// Libellé d'un brouillon dont la ligne n'a aucun texte utilisable.
const LIBELLE_PAR_DEFAUT: &str = "Ligne de relevé";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPropositions {
    lignes: Option<Vec<Uuid>>,
}

#[derive(Debug, Serialize)]
struct VueProposee {
    ligne_releve: String,
    ligne: i32,
    brouillon: String,
    nature: &'static str,
    regle: Option<String>,
    regle_version: Option<i32>,
    compte: String,
    alertes: Vec<VueAlerte>,
}

#[derive(Debug, Serialize)]
struct VueIgnoree {
    ligne_releve: String,
    ligne: i32,
    code: &'static str,
}

#[derive(Debug, Serialize)]
struct VuePropositions {
    propositions: Vec<VueProposee>,
    ignorees: Vec<VueIgnoree>,
}

#[derive(Debug, Serialize)]
struct CorpsAucune {
    erreur: &'static str,
    ignorees: Vec<VueIgnoree>,
}

/// Libellé du brouillon tiré d'un texte du fichier : espaces réduits, caractères de contrôle et
/// de format retirés, 200 caractères au plus ; vide : libellé par défaut.
pub(super) fn libelle_court(texte: &str) -> String {
    let propre: String = texte
        .chars()
        .map(|c| {
            if crate::pieces::caractere_interdit(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let court: String = propre
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(compta_core::texte::LONGUEUR_MAX)
        .collect();
    let court = court.trim_end().to_owned();
    if court.is_empty() {
        LIBELLE_PAR_DEFAUT.to_owned()
    } else {
        court
    }
}

/// Corps de création du brouillon (celui de la saisie) : trésorerie au débit d'une entrée, au
/// crédit d'une sortie ; contrepartie en sens inverse, avec son tiers.
fn corps_brouillon(
    compte: &CompteTresorerieLu,
    l: &LigneLue,
    montant: Decimal,
    contrepartie: &str,
    tiers: Option<Uuid>,
    libelle: &str,
) -> Vec<u8> {
    let (tresorerie, autre) = if montant.is_sign_positive() {
        ("debit", "credit")
    } else {
        ("credit", "debit")
    };
    let m = texte_montant(montant.abs());
    let mut contre = serde_json::json!({"compte": contrepartie, "sens": autre, "montant": m});
    if let Some(t) = tiers {
        contre["tiers"] = serde_json::Value::String(t.to_string());
    }
    serde_json::json!({
        "journal": compte.journal,
        "date": interne::date(l.date),
        "libelle": libelle,
        "lignes": [
            {"compte": compte.compte, "sens": tresorerie, "montant": m},
            contre,
        ],
    })
    .to_string()
    .into_bytes()
}

fn aucune(ignorees: Vec<VueIgnoree>) -> Resultat {
    let mut reponse: Response = (
        StatusCode::CONFLICT,
        Json(CorpsAucune {
            erreur: MotifConflit::AucunePropositionReleve.code(),
            ignorees,
        }),
    )
        .into_response();
    reponse.extensions_mut().insert(CorpsUniforme);
    Resultat {
        reponse,
        traces: Vec::new(),
    }
}

/// Contrepartie choisie pour une ligne.
enum Contrepartie {
    Regle {
        id: Uuid,
        version: i32,
        compte: String,
        tiers: Option<Uuid>,
        libelle: Option<String>,
    },
    Attente,
}

#[allow(clippy::too_many_lines)]
pub(super) async fn proposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let corps = if requete.corps.iter().all(u8::is_ascii_whitespace) {
        CorpsPropositions::default()
    } else {
        Json::<CorpsPropositions>::from_bytes(requete.corps)
            .map_err(|_| ErreurApi::RequeteInvalide)?
            .0
    };
    let max = requete.releves.propositions_max;
    if let Some(l) = &corps.lignes {
        let distinctes: BTreeSet<&Uuid> = l.iter().collect();
        if l.is_empty() || l.len() > max || distinctes.len() != l.len() {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    let import = base::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let depot = lire_depot(tx, import.depot_id).await?.ok_or_else(donnee)?;
    // Pièce du relevé (rang 4) : écartée, elle ne justifie plus rien.
    match verrouiller_piece(tx, depot.piece_id).await? {
        PieceALier::Liable => {}
        PieceALier::Ecartee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceEcartee,
                nombre: None,
            });
        }
        PieceALier::Absente => return Err(donnee()),
    }
    let compte = tresorerie::lire(tx, import.compte_tresorerie_id, false)
        .await?
        .ok_or_else(donnee)?;
    if compte.archive {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::CompteTresorerieArchive,
            nombre: None,
        });
    }
    // Compteur du compte (rang 8) : les propositions concurrentes se suivent.
    base::verrouiller_compteur(tx, compte.id).await?;
    let lignes: Vec<LigneLue> = match &corps.lignes {
        Some(ids) => {
            let lues = base::lignes_par_id(tx, ids).await?;
            if lues.len() != ids.len() || lues.iter().any(|l| l.import_id != import.id) {
                return Err(ErreurApi::Introuvable);
            }
            lues
        }
        None => base::lignes_de_l_import(tx, import.id, 0, LIGNES_LUES_MAX)
            .await?
            .into_iter()
            .filter(|l| !en_cours(l))
            .take(max)
            .collect(),
    };
    let regles = regles_actives(tx, requete).await?;

    // Choix des contreparties, avant toute écriture.
    let mut choix = Vec::with_capacity(lignes.len());
    for l in &lignes {
        let m = montant(&l.montant)?;
        let regarde = LigneRegardee {
            compte_tresorerie: compte.id,
            montant: m,
            libelle: &l.libelle,
            reference: l.reference.as_deref(),
        };
        let c = match premiere(&regles, &regarde) {
            Some(r) => Contrepartie::Regle {
                id: r.id,
                version: r.version,
                compte: r.definition.effet.compte.clone(),
                tiers: r.definition.effet.tiers,
                libelle: r.definition.effet.libelle.clone(),
            },
            None => Contrepartie::Attente,
        };
        choix.push((m, c));
    }
    let attente = if choix
        .iter()
        .zip(&lignes)
        .any(|((_, c), l)| matches!(c, Contrepartie::Attente) && !en_cours(l))
    {
        Some(
            base::designation(tx, RoleCompte::AttenteReleve.code())
                .await?
                .ok_or(ErreurApi::Conflit {
                    motif: MotifConflit::CompteAttenteNonDesigne,
                    nombre: None,
                })?
                .numero,
        )
    } else {
        None
    };

    let registre = requete.registre_fiscal()?;
    let mut propositions = Vec::new();
    let mut ignorees = Vec::new();
    let mut traces = Vec::new();
    for (l, (m, c)) in lignes.iter().zip(choix) {
        let ignorer = |code| VueIgnoree {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            code,
        };
        if en_cours(l) {
            ignorees.push(ignorer("deja_proposee"));
            continue;
        }
        if m.is_zero() {
            ignorees.push(ignorer("montant_nul"));
            continue;
        }
        if l.devise
            .as_deref()
            .is_some_and(|d| !d.trim().eq_ignore_ascii_case(&compte.devise))
        {
            ignorees.push(ignorer("devise_differente"));
            continue;
        }
        let (nature, regle, contrepartie, tiers, libelle) = match c {
            Contrepartie::Regle {
                id,
                version,
                compte,
                tiers,
                libelle,
            } => (
                "regle",
                Some((id, version)),
                compte,
                tiers,
                libelle.unwrap_or_else(|| libelle_court(&l.libelle)),
            ),
            Contrepartie::Attente => (
                "attente",
                None,
                attente.clone().ok_or_else(donnee)?,
                None,
                libelle_court(&l.libelle),
            ),
        };
        let octets = corps_brouillon(&compte, l, m, &contrepartie, tiers, &libelle);
        let (brouillon, version) =
            match super::super::brouillard::proposer(tx, dossier, &octets, registre).await {
                Ok((id, version, t)) => {
                    traces.extend(t);
                    (id, version)
                }
                // Refus de la saisie, rendu avant toute écriture : la ligne reste à proposer.
                Err(
                    refus @ (ErreurApi::Saisie { .. }
                    | ErreurApi::Conflit { .. }
                    | ErreurApi::Validation { .. }
                    | ErreurApi::RequeteInvalide),
                ) => {
                    ignorees.push(ignorer(refus.code()));
                    continue;
                }
                Err(e) => return Err(e),
            };
        traces.push(
            super::super::brouillard::lier_principale(
                tx,
                dossier,
                brouillon,
                version,
                depot.piece_id,
            )
            .await?,
        );
        let id = Uuid::new_v4();
        base::inserer_proposition(
            tx,
            &NouvelleProposition {
                id,
                ligne: l.id,
                brouillon,
                nature,
                regle,
                cree_le: instant(requete),
            },
        )
        .await?;
        // Audit : identifiants et nature ; ni libellé ni montant.
        let mut t = Trace::new(PorteeAudit::Dossier(dossier.id()), "proposition_releve", id);
        t.donnees.push(("ligne_releve", l.id.to_string()));
        t.donnees.push(("import", import.id.to_string()));
        t.donnees.push(("brouillon", brouillon.to_string()));
        t.donnees.push(("nature", nature.to_owned()));
        if let Some((r, v)) = regle {
            t.donnees.push(("regle", r.to_string()));
            t.donnees.push(("regle_version", v.to_string()));
        }
        traces.push(t);
        propositions.push(VueProposee {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            brouillon: brouillon.to_string(),
            nature,
            regle: regle.map(|(r, _)| r.to_string()),
            regle_version: regle.map(|(_, v)| v),
            compte: contrepartie,
            alertes: alertes(&l.alertes),
        });
    }
    if propositions.is_empty() {
        return Ok(aucune(ignorees));
    }
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePropositions {
                propositions,
                ignorees,
            }),
        )
            .into_response(),
        traces,
    })
}

/// Vrai si la dernière proposition de la ligne est en cours (brouillon existant ou écriture
/// validée).
fn en_cours(l: &LigneLue) -> bool {
    matches!(l.etat.as_deref(), Some("brouillon" | "validee"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libelle_court_neutralise_les_textes_du_fichier() {
        assert_eq!(libelle_court("  Virement   reçu\t X "), "Virement reçu X");
        assert_eq!(libelle_court("A\u{202E}B"), "A B");
        assert_eq!(libelle_court(" \u{200B} "), LIBELLE_PAR_DEFAUT);
        assert_eq!(libelle_court(&"é".repeat(300)).chars().count(), 200);
        // Une formule reste un texte (neutralisation à l'export : L7, F7.6) ; l'alerte suit.
        assert_eq!(libelle_court("=FRAIS"), "=FRAIS");
    }
}
