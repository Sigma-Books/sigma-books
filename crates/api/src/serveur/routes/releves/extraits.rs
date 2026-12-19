//! Relevés PDF ou image lus par l'IA : **revue humaine** et **import** (L4-25, PR 12a-2 ; ADR 0034
//! points 5 et 7, ADR 0037, ADR 0039 ; règle absolue 6 : l'IA propose, l'humain valide).
//!
//! # Parcours
//! 1. L'IA lit le relevé (PR 12a-1) : `releve_extrait` et ses lignes, en ajout seul pour elle. Le
//!    solde est **bloquant à la lecture** (spec §8.4 ; `docs/lots/L4.md:57`, `:229` : Odoo ne fait
//!    que signaler, Tryton ne bloque que si `journal.validation == 'balance'`,
//!    `account_statement/statement.py:64`, `:209`, `:462` ; les moteurs divergent, la spec tranche) :
//!    un relevé au solde incohérent n'arrive jamais en revue (traitement manuel). Seuls les relevés
//!    dont le solde concorde, ou n'est pas contrôlable, sont proposés.
//! 2. L'humain relit et **corrige** (`POST …/extraits/{extrait}/corrections`) : valeurs lues, soldes,
//!    dates, montants, textes. Chaque correction recalcule les alertes, le contrôle du solde et son
//!    écart (`Decimal`, jamais `f64`), incrémente la **version** et marque la revue (auteur,
//!    instant). Une correction peut rompre l'égalité : le relevé affiche alors `solde_incoherent` et
//!    l'écart, et l'import est refusé. Un corps vide marque la relecture sans rien changer.
//!    L'extraction d'origine (`extraction.donnees`) n'est jamais modifiée.
//! 3. L'humain **importe** (`POST …/releves/comptes/{compte_tresorerie}/extraits/{extrait}/import`)
//!    sur un compte de trésorerie, en citant la **version** qu'il a relue (409
//!    `releve_extrait_modifie` si une autre correction est passée depuis). Refusé aussi tant que la
//!    revue n'est pas faite (409), qu'une ligne n'a pas de date ou de montant (422), que le solde
//!    ne concorde pas (422 `releve_soldes_incoherents`, recalculé sur l'état courant, comme un
//!    fichier CSV), ou que le solde n'est pas contrôlable (un solde ou la devise non lus : 422
//!    `solde_non_controle` sans `sans_controle_solde: true`, *choix Sigma*, tracé à l'audit).
//!
//! # Même voie que le CSV (règle 6)
//! L'import ne code aucune seconde voie : les lignes revues deviennent un
//! [`formats::releve::Releve`] (`Releve::depuis_lignes`) que le **cœur d'import de L3** inscrit
//! (`import::inscrire` : soldes, empreintes de ligne et rang d'occurrence, doublons, confirmation,
//! rupture, `releve_import`, `ligne_releve`, lettrage automatique, audit). L'empreinte de fichier
//! est le SHA-256 de la pièce PDF ou image (couche 1 des doublons). L'IA n'écrit jamais
//! `ligne_releve` ni le journal ; les propositions de brouillon restent celles de L3
//! (`…/imports/{import}/propositions`).
//!
//! # Verrous (ADR 0032 point 8)
//! Compte de trésorerie (rang 3), pièce (rang 4), puis l'en-tête du relevé (`FOR UPDATE` : une
//! correction et un import se suivent), puis le compteur du compte (rang 8). Après l'import, le
//! relevé est **figé** (déclencheur `releve_extrait_gele`, `0654`) : 409 `releve_extrait_fige`.
//!
//! # Données non fiables
//! Chaque texte lu (établissement, numéro de compte, libellé) est rendu avec ses alertes
//! (formule de tableur, caractère bidirectionnel : `formats::releve::alertes_du_texte`). Le journal
//! d'audit ne reçoit que des identifiants, des noms de champs, des codes et des nombres.

// Les champs d'une correction ont trois états (absent : inchangé ; `null` : effacé ; valeur) :
// `Option<Option<T>>` les dit sans type de plus.
#![allow(clippy::option_option)]

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use formats::releve::{Empreinte, Mouvement, Releve, alertes_du_texte};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use time::Date;
use uuid::Uuid;

use super::import::{Entree, VueAlerte, decimal_strict, inscrire};
use super::{decimal, donnee, entier, instant, refus, sans_parametres};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{PieceALier, verrouiller_piece};
use crate::base::releve_extrait::{
    self as base, EnteteCorrige, EnteteLu, LigneCorrigee, LigneExtraiteLue, NouvelleLigneReleve,
};
use crate::base::releves::import::SourceImport;
use crate::base::tresorerie;
use crate::extraction::releve::controler_solde;
use crate::pieces::base::lire_piece;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, MotifReleve};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::{parametres, valeur};
use crate::serveur::routes::{Requete, Resultat};

/// Relevés de la liste, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 50;
const PAGE_MAX: u64 = 100;
/// Lignes d'une page, par défaut et au plus (pagination imposée).
const LIGNES_PAR_DEFAUT: i64 = 100;
const LIGNES_MAX: u64 = 500;
/// Longueur maximale d'un texte corrigé, en caractères (colonnes `text` de `0650` et `0651`).
const TEXTE_MAX: usize = 10_000;

// --- Vues -------------------------------------------------------------------------------------

/// Texte lu sur le document, avec les alertes qui lui reviennent.
#[derive(Debug, Serialize)]
struct VueTexte {
    valeur: String,
    alertes: Vec<&'static str>,
}

fn texte(t: &str) -> VueTexte {
    VueTexte {
        valeur: t.to_owned(),
        alertes: alertes_du_texte(t)
            .into_iter()
            .map(formats::releve::NatureAlerte::code)
            .collect(),
    }
}

#[derive(Debug, Serialize)]
struct VueExtrait {
    /// Identifiant du relevé : celui de sa pièce PDF ou image.
    id: String,
    /// Version, à citer à l'import (incrémentée à chaque correction).
    version: i32,
    tentative: i32,
    type_document: String,
    etablissement: Option<VueTexte>,
    numero_compte: Option<VueTexte>,
    periode_debut: Option<String>,
    periode_fin: Option<String>,
    solde_initial: Option<String>,
    solde_final: Option<String>,
    devise: Option<String>,
    /// `reussi`, `echec` ou `non_applicable`.
    controle_solde: String,
    /// Écart du solde (final lu moins initial lu moins mouvements lus), décimal exact.
    #[serde(skip_serializing_if = "Option::is_none")]
    ecart_solde: Option<String>,
    /// Indicateur de la revue : le solde lu ne concorde pas. L'import est refusé tant qu'il dure.
    solde_incoherent: bool,
    nombre_lignes: i32,
    lu_le: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revu_par: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revu_le: Option<String>,
    /// Import qui a lu ce relevé : il est alors figé.
    #[serde(skip_serializing_if = "Option::is_none")]
    import: Option<String>,
}

fn vue_extrait(e: &EnteteLu) -> VueExtrait {
    let exact = |t: &String| Decimal::from_str(t).map_or_else(|_| t.clone(), decimal);
    VueExtrait {
        id: e.piece.to_string(),
        version: e.version,
        tentative: e.tentative,
        type_document: e.type_document.clone(),
        etablissement: e.etablissement.as_deref().map(texte),
        numero_compte: e.numero_compte.as_deref().map(texte),
        periode_debut: e.periode_debut.map(interne::date),
        periode_fin: e.periode_fin.map(interne::date),
        solde_initial: e.solde_initial.as_ref().map(exact),
        solde_final: e.solde_final.as_ref().map(exact),
        devise: e.devise.clone(),
        controle_solde: e.controle_solde.clone(),
        ecart_solde: e.ecart_solde.as_ref().map(exact),
        solde_incoherent: e.controle_solde == "echec",
        nombre_lignes: e.nombre_lignes,
        lu_le: interne::instant(e.cree_le),
        revu_par: e.revu_par.map(|u| u.to_string()),
        revu_le: e.revu_le.map(interne::instant),
        import: e.import_id.map(|i| i.to_string()),
    }
}

#[derive(Debug, Serialize)]
struct VueLigneExtraite {
    rang: i32,
    date: Option<String>,
    date_valeur: Option<String>,
    libelle: Option<VueTexte>,
    montant: Option<String>,
    solde: Option<String>,
    alertes: Vec<VueAlerte>,
}

fn vue_ligne(l: &LigneExtraiteLue) -> VueLigneExtraite {
    let exact = |t: &String| Decimal::from_str(t).map_or_else(|_| t.clone(), decimal);
    let mut alertes: Vec<VueAlerte> = Vec::new();
    for code in &l.alertes {
        // `date_manquante` et `montant_manquant` : le champ est le préfixe du code.
        let champ = code
            .strip_suffix("_manquante")
            .or_else(|| code.strip_suffix("_manquant"));
        alertes.push(VueAlerte {
            champ: champ.unwrap_or("ligne").to_owned(),
            code: code.clone(),
        });
    }
    if let Some(libelle) = &l.libelle {
        for nature in alertes_du_texte(libelle) {
            alertes.push(VueAlerte {
                champ: "libelle".to_owned(),
                code: nature.code().to_owned(),
            });
        }
    }
    VueLigneExtraite {
        rang: l.rang,
        date: l.date.map(interne::date),
        date_valeur: l.date_valeur.map(interne::date),
        libelle: l.libelle.as_deref().map(texte),
        montant: l.montant.as_ref().map(exact),
        solde: l.solde.as_ref().map(exact),
        alertes,
    }
}

#[derive(Debug, Serialize)]
struct VuePageExtraits {
    extraits: Vec<VueExtrait>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suivant: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueDetailExtrait {
    #[serde(flatten)]
    extrait: VueExtrait,
    lignes: Vec<VueLigneExtraite>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suivant: Option<i32>,
}

// --- Lectures ---------------------------------------------------------------------------------

/// `GET …/releves/extraits[?apres=&limite=]` : relevés lus du dossier, les plus récents d'abord.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    let limite = valeur(&lus, "limite")
        .map(|v| entier::<i64>(v, 1..=PAGE_MAX))
        .transpose()?
        .unwrap_or(PAGE_PAR_DEFAUT);
    let extraits = base::lister_extraits(tx, apres, limite).await?;
    let suivant = (extraits.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| extraits.last().map(|e| e.piece.to_string()))
        .flatten();
    let vue = VuePageExtraits {
        extraits: extraits.iter().map(vue_extrait).collect(),
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

/// `GET …/releves/extraits/{extrait}[?apres=&limite=]` : un relevé lu, avec une page de lignes.
pub(super) async fn lire(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| entier::<i32>(v, 0..=u64::from(i32::MAX.unsigned_abs())))
        .transpose()?
        .unwrap_or(0);
    let limite = valeur(&lus, "limite")
        .map(|v| entier::<i64>(v, 1..=LIGNES_MAX))
        .transpose()?
        .unwrap_or(LIGNES_PAR_DEFAUT);
    let entete = base::lire_extrait(tx, id_chemin(requete.chemin, "extrait")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let lignes = base::lignes_extraites(tx, entete.piece, entete.tentative, apres, limite).await?;
    let suivant = (lignes.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| lignes.last().map(|l| l.rang))
        .flatten();
    let vue = VueDetailExtrait {
        extrait: vue_extrait(&entete),
        lignes: lignes.iter().map(vue_ligne).collect(),
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

// --- Correction (revue) -----------------------------------------------------------------------

/// Champ présent (valeur ou `null` pour l'effacer) ou absent (inchangé).
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorrectionEntete {
    #[serde(default, deserialize_with = "present")]
    etablissement: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    numero_compte: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    periode_debut: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    periode_fin: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    solde_initial: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    solde_final: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    devise: Option<Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorrectionLigne {
    rang: i32,
    #[serde(default, deserialize_with = "present")]
    date: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    date_valeur: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    libelle: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    montant: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    solde: Option<Option<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsCorrection {
    #[serde(default)]
    entete: CorrectionEntete,
    #[serde(default)]
    lignes: Vec<CorrectionLigne>,
}

fn correction_invalide() -> ErreurApi {
    refus(MotifReleve::ExtraitCorrectionInvalide, None)
}

fn corps_correction(octets: &[u8]) -> Result<CorpsCorrection, ErreurApi> {
    if octets.iter().all(u8::is_ascii_whitespace) {
        return Ok(CorpsCorrection::default());
    }
    let Json(c) =
        Json::<CorpsCorrection>::from_bytes(octets).map_err(|_| ErreurApi::RequeteInvalide)?;
    Ok(c)
}

/// Texte corrigé : borné, sans caractère de contrôle (jamais de NUL en base).
fn texte_corrige(valeur: Option<String>) -> Result<Option<String>, ErreurApi> {
    match valeur {
        None => Ok(None),
        Some(t) if t.chars().count() <= TEXTE_MAX && !t.chars().any(char::is_control) => {
            Ok(Some(t))
        }
        Some(_) => Err(correction_invalide()),
    }
}

fn date_corrigee(valeur: Option<String>) -> Result<Option<Date>, ErreurApi> {
    valeur
        .map(|t| interne::lire_date(&t).map_err(|_| correction_invalide()))
        .transpose()
}

fn decimal_corrige(valeur: Option<String>) -> Result<Option<Decimal>, ErreurApi> {
    valeur
        .map(|t| decimal_strict(&t).ok_or_else(correction_invalide))
        .transpose()
}

fn devise_corrigee(valeur: Option<String>) -> Result<Option<String>, ErreurApi> {
    valeur
        .map(|t| {
            ia::valeurs::CodeDevise::new(&t)
                .map(|d| d.as_str().to_owned())
                .ok_or_else(correction_invalide)
        })
        .transpose()
}

fn lu_decimal(t: Option<&String>) -> Result<Option<Decimal>, ErreurApi> {
    t.map(|t| Decimal::from_str(t).map_err(|_| donnee()))
        .transpose()
}

/// Ligne lue, ses valeurs étant des types exacts.
fn ligne_lue(l: &LigneExtraiteLue) -> Result<NouvelleLigneReleve, ErreurApi> {
    Ok(NouvelleLigneReleve {
        date: l.date,
        date_valeur: l.date_valeur,
        libelle: l.libelle.clone(),
        montant: lu_decimal(l.montant.as_ref())?,
        solde: lu_decimal(l.solde.as_ref())?,
        alertes: Vec::new(),
    })
}

/// Alertes stockées d'une ligne : `date_manquante`, `montant_manquant` (colonnes `0651`).
fn alertes_de_ligne(l: &NouvelleLigneReleve) -> Vec<&'static str> {
    let mut a = Vec::new();
    if l.date.is_none() {
        a.push("date_manquante");
    }
    if l.montant.is_none() {
        a.push("montant_manquant");
    }
    a
}

/// Verrous de la revue et de l'import : pièce (rang 4, `FOR SHARE`), puis l'en-tête (`FOR UPDATE`).
/// Pièce écartée : 409 ; relevé absent : 404.
async fn verrouiller(tx: &mut TransactionTenant, piece: Uuid) -> Result<EnteteLu, ErreurApi> {
    match verrouiller_piece(tx, piece).await? {
        PieceALier::Liable => {}
        PieceALier::Ecartee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceEcartee,
                nombre: None,
            });
        }
        PieceALier::Absente => return Err(ErreurApi::Introuvable),
    }
    base::verrouiller_extrait(tx, piece)
        .await?
        .ok_or(ErreurApi::Introuvable)
}

fn fige() -> ErreurApi {
    ErreurApi::Conflit {
        motif: MotifConflit::ReleveExtraitFige,
        nombre: None,
    }
}

/// `POST …/releves/extraits/{extrait}/corrections` : correction de la revue. Absent = inchangé,
/// `null` = effacé. Rend le relevé après correction (200).
#[allow(clippy::too_many_lines)]
pub(super) async fn corriger(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let corps = corps_correction(requete.corps)?;
    let piece = id_chemin(requete.chemin, "extrait")?;
    let courant = verrouiller(tx, piece).await?;
    if courant.import_id.is_some() {
        return Err(fige());
    }
    let tentative = courant.tentative;
    let mut lignes = base::toutes_les_lignes(tx, piece, tentative).await?;

    // En-tête : valeurs lues, remplacées par celles de la correction quand elles sont présentes.
    let e = corps.entete;
    let mut champs_entete: Vec<&'static str> = Vec::new();
    let mut noter = |nom: &'static str, present: bool| {
        if present {
            champs_entete.push(nom);
        }
    };
    noter("etablissement", e.etablissement.is_some());
    noter("numero_compte", e.numero_compte.is_some());
    noter("periode_debut", e.periode_debut.is_some());
    noter("periode_fin", e.periode_fin.is_some());
    noter("solde_initial", e.solde_initial.is_some());
    noter("solde_final", e.solde_final.is_some());
    noter("devise", e.devise.is_some());
    let etablissement = match e.etablissement {
        Some(v) => texte_corrige(v)?,
        None => courant.etablissement.clone(),
    };
    let numero_compte = match e.numero_compte {
        Some(v) => texte_corrige(v)?,
        None => courant.numero_compte.clone(),
    };
    let periode_debut = match e.periode_debut {
        Some(v) => date_corrigee(v)?,
        None => courant.periode_debut,
    };
    let periode_fin = match e.periode_fin {
        Some(v) => date_corrigee(v)?,
        None => courant.periode_fin,
    };
    let solde_initial = match e.solde_initial {
        Some(v) => decimal_corrige(v)?,
        None => lu_decimal(courant.solde_initial.as_ref())?,
    };
    let solde_final = match e.solde_final {
        Some(v) => decimal_corrige(v)?,
        None => lu_decimal(courant.solde_final.as_ref())?,
    };
    let devise = match e.devise {
        Some(v) => devise_corrigee(v)?,
        None => courant.devise.clone(),
    };

    // Lignes : chaque rang une fois, parmi celles du relevé.
    let mut vus = BTreeSet::new();
    let mut valeurs: BTreeMap<i32, NouvelleLigneReleve> = BTreeMap::new();
    for l in &lignes {
        valeurs.insert(l.rang, ligne_lue(l)?);
    }
    let mut corrigees: Vec<i32> = Vec::new();
    for c in corps.lignes {
        if !vus.insert(c.rang) {
            return Err(correction_invalide());
        }
        let ligne = valeurs.get_mut(&c.rang).ok_or_else(correction_invalide)?;
        if let Some(v) = c.date {
            ligne.date = date_corrigee(v)?;
        }
        if let Some(v) = c.date_valeur {
            ligne.date_valeur = date_corrigee(v)?;
        }
        if let Some(v) = c.libelle {
            ligne.libelle = texte_corrige(v)?;
        }
        if let Some(v) = c.montant {
            ligne.montant = decimal_corrige(v)?;
        }
        if let Some(v) = c.solde {
            ligne.solde = decimal_corrige(v)?;
        }
        corrigees.push(c.rang);
    }
    for ligne in valeurs.values_mut() {
        ligne.alertes = alertes_de_ligne(ligne);
    }

    // Contrôle du solde recalculé par le code, sur **toutes** les lignes corrigées.
    let montants: Vec<Option<Decimal>> = valeurs.values().map(|l| l.montant).collect();
    let (controle_solde, ecart_solde) = controler_solde(solde_initial, solde_final, &montants);

    let maintenant = instant(requete);
    base::ecrire_entete(
        tx,
        &EnteteCorrige {
            piece,
            tentative,
            etablissement,
            numero_compte,
            periode_debut,
            periode_fin,
            solde_initial,
            solde_final,
            devise,
            controle_solde,
            ecart_solde,
            revu_par: tx.contexte().id_utilisateur().uuid(),
            revu_le: maintenant,
        },
    )
    .await?;
    if !corrigees.is_empty() {
        let a_ecrire: Vec<LigneCorrigee> = corrigees
            .iter()
            .filter_map(|rang| {
                valeurs.get(rang).map(|l| LigneCorrigee {
                    rang: *rang,
                    ligne: l.clone(),
                })
            })
            .collect();
        base::ecrire_lignes(tx, piece, tentative, &a_ecrire).await?;
    }
    lignes.clear();

    let apres = base::lire_extrait(tx, piece).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "releve_extrait", piece);
    trace.donnees.push(("tentative", tentative.to_string()));
    trace
        .donnees
        .push(("lignes_corrigees", corrigees.len().to_string()));
    if !champs_entete.is_empty() {
        trace
            .donnees
            .push(("champs_entete", champs_entete.join(",")));
    }
    trace
        .donnees
        .push(("controle_solde", controle_solde.to_owned()));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue_extrait(&apres))).into_response(),
        traces: vec![trace],
    })
}

// --- Import -----------------------------------------------------------------------------------

/// Corps de l'import : la **version** relue (obligatoire : l'import ne vaut que pour ce qui a été
/// revu), les lignes jugées distinctes, et la confirmation explicite d'un import sans contrôle du
/// solde (*choix Sigma* : la spec §8.4 ne dit rien du cas « soldes non lus »).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsImportExtrait {
    version: i32,
    #[serde(default)]
    confirmer: Vec<u32>,
    #[serde(default)]
    sans_controle_solde: bool,
}

fn corps_import(octets: &[u8]) -> Result<CorpsImportExtrait, ErreurApi> {
    let Json(c) =
        Json::<CorpsImportExtrait>::from_bytes(octets).map_err(|_| ErreurApi::RequeteInvalide)?;
    Ok(c)
}

/// Forme canonique conservée comme texte brut de la ligne importée (jamais interprétée).
fn brut(m: &Mouvement) -> String {
    format!(
        "{};{};{};{};{}",
        interne::date(m.date),
        m.date_valeur.map_or_default(interne::date),
        m.libelle,
        m.montant,
        m.solde.map_or_default(|s| s.to_string()),
    )
}

/// `POST …/releves/comptes/{compte_tresorerie}/extraits/{extrait}/import` : importe les lignes revues par **la voie de L3**.
/// 201 comme un import de fichier.
pub(super) async fn importer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let corps = corps_import(requete.corps)?;
    let compte_id = id_chemin(requete.chemin, "compte_tresorerie")?;
    let piece_id = id_chemin(requete.chemin, "extrait")?;
    // Verrous dans l'ordre de l'ADR 0032 point 8 : compte de trésorerie (rang 3), pièce (rang 4),
    // en-tête du relevé, puis le compteur du compte (rang 8) dans le cœur d'import. Un compte
    // archivé s'importe (amendement du 2026-11-28 de l'ADR 0034).
    crate::base::releves::import::verrouiller_compte_tresorerie(tx, compte_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let entete = verrouiller(tx, piece_id).await?;
    if entete.import_id.is_some() {
        return Err(fige());
    }
    // Revue humaine obligatoire (règle 6) : au moins une relecture enregistrée.
    if entete.revu_par.is_none() {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ReleveExtraitNonRevu,
            nombre: None,
        });
    }
    // Ce qui s'importe est ce qui a été relu : une autre correction est passée entre-temps.
    if entete.version != corps.version {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ReleveExtraitModifie,
            nombre: None,
        });
    }
    let compte = tresorerie::lire(tx, compte_id, false)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    // Devise du relevé : celle du compte de trésorerie (aucune conversion à l'import).
    if let Some(d) = &entete.devise
        && *d != compte.devise
    {
        return Err(refus(MotifReleve::ExtraitDeviseDifferente, None));
    }
    let lues = base::toutes_les_lignes(tx, entete.piece, entete.tentative).await?;
    // Intégrité : toutes les lignes lues par l'IA sont là, ni plus ni moins (une ligne ajoutée après
    // la lecture est refusée par la base ; ce contrôle ferme le reste).
    if i64::try_from(lues.len()).ok() != Some(i64::from(entete.nombre_lignes)) {
        return Err(donnee());
    }
    let limites = requete.releves.limites;
    if lues.len() > limites.lignes {
        return Err(refus(MotifReleve::TropDeLignes, None));
    }
    let mut mouvements: Vec<(usize, String, Mouvement)> = Vec::with_capacity(lues.len());
    for l in &lues {
        let rang = usize::try_from(l.rang).map_err(|_| donnee())?;
        let (Some(date), Some(montant)) = (l.date, lu_decimal(l.montant.as_ref())?) else {
            return Err(refus(MotifReleve::ExtraitIncomplet, Some(rang)));
        };
        let libelle = l.libelle.clone().unwrap_or_default();
        if libelle.chars().count() > limites.longueur_cellule {
            return Err(refus(MotifReleve::CelluleTropLongue, Some(rang)));
        }
        let m = Mouvement {
            date,
            date_valeur: l.date_valeur,
            libelle,
            reference: None,
            montant,
            solde: lu_decimal(l.solde.as_ref())?,
            devise: None,
            identifiant_transaction: None,
        };
        mouvements.push((rang, brut(&m), m));
    }
    // Empreinte du fichier : celle de la pièce PDF ou image (couche 1 des doublons).
    let piece = lire_piece(tx, entete.piece).await?.ok_or_else(donnee)?;
    let releve = Releve::depuis_lignes(
        Empreinte::depuis_octets(*piece.empreinte.octets()),
        mouvements,
    );
    // Soldes déclarés : ceux de l'en-tête revu, quand les deux sont connus (même refus 422
    // `releve_soldes_incoherents` qu'un fichier CSV : le solde doit concorder pour importer).
    let declares = match (
        lu_decimal(entete.solde_initial.as_ref())?,
        lu_decimal(entete.solde_final.as_ref())?,
    ) {
        (Some(d), Some(f)) => Some((d, f)),
        _ => None,
    };
    // Soldes ou devise non lus : aucun contrôle possible, donc jamais en silence (choix Sigma) :
    // confirmation explicite, tracée à l'audit.
    if (declares.is_none() || entete.devise.is_none()) && !corps.sans_controle_solde {
        return Err(refus(MotifReleve::SoldeNonControle, None));
    }
    inscrire(
        tx,
        dossier,
        requete,
        Entree {
            compte,
            source: SourceImport::Extrait {
                piece: entete.piece,
                tentative: entete.tentative,
            },
            releve,
            declares,
            confirmer: corps.confirmer,
            sans_controle_solde: corps.sans_controle_solde,
        },
    )
    .await
}
