//! Doublons proposés d'une pièce et décision humaine (L4, PR 10b ; ADR 0040 point 3 ; spec §9.3,
//! §20 ; plan L4 `:58`, C3, C14).
//!
//! La proposition est écrite par l'IA (`doublon_piece`, jamais une suppression, règle absolue 6) ;
//! la **décision** est un acte humain autorisé (`DecideDoublon` : administrateur, valideur,
//! collaborateur ; ni l'auditeur ni le client), une ligne de plus en ajout seul
//! (`decision_doublon`), **une seule par proposition** : la seconde de deux décisions simultanées
//! reçoit `409 doublon_deja_decide`, sans effet ; le **rejeu** de la même décision (même paire, même
//! choix, même pièce conservée) rend la réponse initiale (200). Une décision est définitive (choix
//! Sigma, comme le lettrage : la spec §9.3 et §20 n'en disent rien ; un chemin de correction en ajout
//! seul, sur le modèle de la rupture d'une fusion de tiers, §20, est à rouvrir sur demande du
//! mainteneur).
//!
//! - `fusion` : même document sous deux formes (spec §9.3 : « une écriture, deux pièces »). L'humain
//!   désigne la pièce **conservée** ; l'autre devient pièce **complémentaire** de chaque brouillon
//!   dont la pièce conservée est la pièce principale (ADR 0040 point 3, spec §6.5), comme la route
//!   de lien du brouillon (version + 1, contributeur). Si la pièce conservée n'est que dans une
//!   **écriture validée**, le lien est verrouillé (ADR 0015, C3) : la relation se **lit** par la
//!   proposition et sa décision, sans rien modifier. Aucune pièce n'est supprimée ni écartée ; le
//!   brouillon créé pour l'autre pièce reste au cabinet, qui le rejette (ADR 0040). Une fusion qui
//!   n'a **rien à joindre** (la pièce conservée n'est ni dans un brouillon ni dans une écriture
//!   validée) est refusée (`409 doublon_fusion_sans_effet`, rien n'est écrit) : la décision, définitive,
//!   laisserait croire à une fusion qui n'a rien fait. Une pièce déjà **absorbée** par une fusion ne
//!   se conserve plus (`409 piece_deja_absorbee`) ; la fusion n'est pas transitive (A absorbée par
//!   B, B absorbée par C : A et C ne sont jamais reliées).
//! - `lien` : deux documents d'un même mouvement ; la relation se lit, aucune écriture n'est
//!   modifiée (le rapprochement L3 relie ensuite la ligne de relevé à l'écriture, sans nouvelle
//!   écriture).
//! - `distinct` : pas un doublon ; la paire n'est plus proposée (l'insertion d'une proposition est
//!   idempotente sur la paire et la couche).
//!
//! # Cloisonnement (F3.5)
//! Toute requête porte le cabinet et le dossier du contexte, sous RLS : l'autre pièce d'une
//! paire inconnue, d'un autre dossier ou d'un autre cabinet donne le **même 404** que celle d'une
//! pièce inexistante ; les 400 portent sur la forme du corps seule. Aucun écho de l'identifiant.
//!
//! # Audit
//! Une entrée par décision (identifiants, couche, décision, pièce conservée, effet : jamais le motif,
//! texte libre qui reste dans la table), et une par brouillon modifié (`lien_piece`).

use axum::Json;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{exiger_deposant, maintenant, motif, parametres, piece_du_chemin};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{self, PIECES_MAX, PieceALier, RolePiece};
use crate::base::decision_doublon::{
    self, Decision, DecisionPrise, PropositionDoublon, paire_canonique,
};
use crate::pieces::base::verrouiller_dossier;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit};
use crate::serveur::pipeline::DossierAutorise;
use crate::serveur::routes::{Requete, Resultat};

/// Propositions rendues au plus pour une pièce (une pièce en a quelques-unes).
const LISTE_MAX: i64 = 100;

fn conflit(motif: MotifConflit) -> ErreurApi {
    ErreurApi::Conflit {
        motif,
        nombre: None,
    }
}

fn rfc3339(instant: OffsetDateTime) -> Result<String, ErreurApi> {
    instant
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| ErreurApi::Interne(CategorieErreur::Stockage))
}

#[derive(Debug, Serialize)]
struct VueDecision {
    decision: String,
    piece_conservee: Option<String>,
    decide_par: String,
    decide_le: String,
}

#[derive(Debug, Serialize)]
struct VueDoublon {
    /// L'autre pièce de la paire (jamais la pièce demandée).
    autre: String,
    couche: i16,
    motif: String,
    proposition: String,
    cree_le: String,
    decision: Option<VueDecision>,
}

fn vue_decision(d: &DecisionPrise) -> Result<VueDecision, ErreurApi> {
    Ok(VueDecision {
        decision: d.decision.clone(),
        piece_conservee: d.piece_conservee.map(|p| p.to_string()),
        decide_par: d.decide_par.to_string(),
        decide_le: rfc3339(d.decide_le)?,
    })
}

fn vue(piece: Uuid, p: &PropositionDoublon) -> Result<VueDoublon, ErreurApi> {
    Ok(VueDoublon {
        autre: if p.piece_a == piece {
            p.piece_b
        } else {
            p.piece_a
        }
        .to_string(),
        couche: p.couche,
        motif: p.motif.clone(),
        proposition: p.proposition.clone(),
        cree_le: rfc3339(p.cree_le)?,
        decision: p.decision.as_ref().map(vue_decision).transpose()?,
    })
}

/// Propositions de doublon d'une pièce du dossier, avec leur décision (lecture des quatre rôles
/// qui consultent les éditions).
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let piece = piece_du_chemin(tx, requete).await?;
    let propositions = decision_doublon::propositions_de_la_piece(tx, piece.id, LISTE_MAX).await?;
    let vues = propositions
        .iter()
        .map(|p| vue(piece.id, p))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Resultat {
        reponse: Json(vues).into_response(),
        traces: Vec::new(),
    })
}

/// Corps de la décision.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsDecision {
    /// L'autre pièce de la paire.
    autre: String,
    /// Couche de la proposition (une paire peut être proposée par plusieurs couches).
    couche: i16,
    decision: String,
    /// Pièce conservée : obligatoire pour une fusion (l'une des deux pièces), interdite sinon.
    #[serde(default)]
    conservee: Option<String>,
    motif: String,
}

/// Résultat de la décision.
#[derive(Debug, Serialize)]
struct VueResultat {
    piece_a: String,
    piece_b: String,
    couche: i16,
    decision: String,
    piece_conservee: Option<String>,
    /// `brouillon_lie` (l'autre pièce est jointe au brouillon), `ecriture_validee` (lien verrouillé,
    /// relation lue) ou `aucun` (`lien` et `distinct` seulement : une fusion sans effet est refusée).
    effet: String,
    brouillons: Vec<String>,
}

fn vue_resultat(p: &PropositionDoublon, d: &DecisionPrise) -> VueResultat {
    VueResultat {
        piece_a: p.piece_a.to_string(),
        piece_b: p.piece_b.to_string(),
        couche: p.couche,
        decision: d.decision.clone(),
        piece_conservee: d.piece_conservee.map(|c| c.to_string()),
        effet: d.effet.clone(),
        brouillons: d.brouillons.iter().map(ToString::to_string).collect(),
    }
}

/// Décision humaine sur une proposition de doublon de la pièce du chemin.
///
/// Les décisions d'un dossier sont **sérialisées** par le verrou du dossier (celui des dépôts : ordre
/// des verrous de l'ADR 0014, puis le brouillon, puis la pièce) : une décision simultanée attend,
/// puis relit la proposition. Une décision déjà prise est **rejouée** (même décision et même pièce
/// conservée : la réponse initiale, 200, sans rien écrire) ou refusée (409, une autre décision).
pub(super) async fn decider(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    exiger_deposant(tx).await?;
    parametres(requete.parametres, &[])?;
    let Json(corps) =
        Json::<CorpsDecision>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    // Forme du corps d'abord : un 400 ne dit rien d'un autre dossier.
    let motif = motif(&corps.motif)?;
    let decision = Decision::depuis_nom(&corps.decision).ok_or(ErreurApi::RequeteInvalide)?;
    let autre = Uuid::try_parse(&corps.autre).map_err(|_| ErreurApi::RequeteInvalide)?;
    if !(1..=4).contains(&corps.couche) {
        return Err(ErreurApi::RequeteInvalide);
    }
    let conservee = match (decision, corps.conservee.as_deref()) {
        (Decision::Fusion, Some(c)) => {
            Some(Uuid::try_parse(c).map_err(|_| ErreurApi::RequeteInvalide)?)
        }
        (Decision::Fusion, None) | (_, Some(_)) => return Err(ErreurApi::RequeteInvalide),
        (_, None) => None,
    };
    let piece = piece_du_chemin(tx, requete).await?;
    let (a, b) = paire_canonique(piece.id, autre);
    if conservee.is_some_and(|c| c != a && c != b) {
        return Err(ErreurApi::RequeteInvalide);
    }
    if !verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    // Proposition absente, d'un autre dossier ou d'un autre cabinet : le même 404.
    let proposition = decision_doublon::lire_proposition(tx, a, b, corps.couche)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece.id);
    trace.donnees.push(("autre", autre.to_string()));
    trace.donnees.push(("couche", corps.couche.to_string()));
    if let Some(prise) = &proposition.decision {
        // Rejeu de la même décision : la réponse initiale ; toute autre décision : 409.
        if prise.decision != decision.nom() || prise.piece_conservee != conservee {
            return Err(conflit(MotifConflit::DoublonDejaDecide));
        }
        trace.donnees.push(("rejeu", "oui".to_owned()));
        return Ok(Resultat {
            reponse: Json(vue_resultat(&proposition, prise)).into_response(),
            traces: vec![trace],
        });
    }
    // Une fusion n'a d'effet que sur une paire proposée en fusion : confirmer plus que la
    // proposition est refusé (confirmer moins, `lien` ou `distinct`, est toujours admis).
    if decision == Decision::Fusion && proposition.proposition != "fusion" {
        return Err(ErreurApi::RequeteInvalide);
    }
    let instant = maintenant();
    let mut traces = Vec::new();
    let (effet, brouillons) = match conservee {
        Some(c) => appliquer_fusion(tx, dossier, c, (a, b), instant, &mut traces).await?,
        None => ("aucun", Vec::new()),
    };
    // Ajout après l'effet : l'échec de l'un annule l'autre (même transaction).
    if !decision_doublon::decider(
        tx,
        a,
        b,
        corps.couche,
        decision,
        conservee,
        effet,
        &brouillons,
        &motif,
        instant,
    )
    .await?
    {
        return Err(conflit(MotifConflit::DoublonDejaDecide));
    }
    trace
        .champs
        .push(("decision", None, Some(decision.nom().to_owned())));
    if let Some(c) = conservee {
        trace.donnees.push(("conservee", c.to_string()));
        trace.donnees.push(("effet", effet.to_owned()));
    }
    traces.insert(0, trace);
    let prise = DecisionPrise {
        decision: decision.nom().to_owned(),
        piece_conservee: conservee,
        effet: effet.to_owned(),
        brouillons,
        decide_par: tx.contexte().id_utilisateur().uuid(),
        decide_le: instant,
    };
    Ok(Resultat {
        reponse: Json(vue_resultat(&proposition, &prise)).into_response(),
        traces,
    })
}

/// Effet d'une fusion : refuse une pièce déjà absorbée, joint l'autre pièce aux brouillons de la
/// pièce conservée, ou constate que son écriture est validée ; sinon la fusion n'a rien à joindre.
async fn appliquer_fusion(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    conservee: Uuid,
    (a, b): (Uuid, Uuid),
    instant: OffsetDateTime,
    traces: &mut Vec<Trace>,
) -> Result<(&'static str, Vec<Uuid>), ErreurApi> {
    // Une pièce déjà fondue dans une autre ne se conserve plus (la fusion n'est pas transitive).
    if decision_doublon::deja_absorbee(tx, conservee).await? {
        return Err(conflit(MotifConflit::PieceDejaAbsorbee));
    }
    let autre_piece = if conservee == a { b } else { a };
    let brouillons =
        joindre_au_brouillon(tx, dossier, conservee, autre_piece, instant, traces).await?;
    if !brouillons.is_empty() {
        Ok(("brouillon_lie", brouillons))
    } else if decision_doublon::liee_a_une_ecriture_validee(tx, conservee).await? {
        Ok(("ecriture_validee", brouillons))
    } else {
        // Ni brouillon ni écriture où joindre l'autre pièce : la décision, définitive, laisserait
        // croire à une fusion qui n'a rien joint. Refusée, rien n'est écrit (`lien` et `distinct`
        // restent possibles).
        Err(conflit(MotifConflit::DoublonFusionSansEffet))
    }
}

/// Joint `autre` comme pièce **complémentaire** de chaque brouillon dont `conservee` est la pièce
/// principale (ordre des verrous de la route de lien : le brouillon, puis la pièce) ; rend les
/// brouillons où le lien est **en place** (jointe ici, ou déjà jointe). Un brouillon disparu
/// entre-temps (validé ou supprimé) est ignoré : le lien d'une écriture validée est verrouillé. Un
/// brouillon plein ou une pièce écartée refuse toute la décision (409, rien n'est écrit : la
/// transaction est annulée).
async fn joindre_au_brouillon(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    conservee: Uuid,
    autre: Uuid,
    instant: OffsetDateTime,
    traces: &mut Vec<Trace>,
) -> Result<Vec<Uuid>, ErreurApi> {
    let mut joints = Vec::new();
    for id in decision_doublon::brouillons_principaux(tx, conservee).await? {
        let Some(avant) = brouillard::verrouiller(tx, id).await? else {
            continue;
        };
        let existants = brouillard::liens_du_brouillon(tx, id).await?;
        let toujours_principale = existants
            .iter()
            .any(|l| l.piece == conservee && l.role == RolePiece::Principale);
        if !toujours_principale {
            continue;
        }
        if existants.iter().any(|l| l.piece == autre) {
            // Déjà jointe (à la main, avant la décision) : la relation est en place.
            joints.push(id);
            continue;
        }
        if existants.len() >= PIECES_MAX {
            return Err(conflit(MotifConflit::TropDePieces));
        }
        match brouillard::verrouiller_piece(tx, autre).await? {
            PieceALier::Absente => return Err(ErreurApi::Introuvable),
            PieceALier::Ecartee => return Err(conflit(MotifConflit::PieceEcartee)),
            PieceALier::Liable => {}
        }
        let apres =
            brouillard::lier_piece(tx, id, autre, RolePiece::Complementaire, instant).await?;
        let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "brouillon", id);
        trace.donnees.push(("operation", "lien_piece".to_owned()));
        trace.donnees.push(("piece", autre.to_string()));
        trace
            .donnees
            .push(("role", RolePiece::Complementaire.nom().to_owned()));
        trace
            .champs
            .push(("version", Some(avant.to_string()), Some(apres.to_string())));
        traces.push(trace);
        joints.push(id);
    }
    Ok(joints)
}
