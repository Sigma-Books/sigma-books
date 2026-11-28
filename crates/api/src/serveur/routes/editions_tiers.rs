//! Éditions de tiers : balance âgée à une date, grand livre auxiliaire, balance auxiliaire,
//! relevé de compte d'un tiers (L3-20, PR 10 de `docs/lots/L3.md` ; ADR 0033, points 4 et 5 ;
//! spec §10.3, §17.1, §20). **Lectures seules** : aucune écriture en base, aucune trace d'audit,
//! comme les éditions de L2 (`super::editions` : `Resultat::lecture`).
//!
//! # Principe
//! Le calcul est celui du crate pur `compta_core::editions_tiers` (#254) : l'API relit, dans **un
//! seul instantané** (`REPEATABLE READ`, lecture seule), les écritures validées (et, en mode
//! `provisoire`, le brouillard équilibré) qui portent une ligne de tiers, leurs échéances
//! (initiale et révisions, ADR 0033 point 2), les registres de lettrage des comptes lettrables
//! (rebâtis par `super::lettrage::charger`, ADR 0032), résout chaque tiers par la fonction unique
//! de `base` (`base::lettrage::tiers_resolus` et `tiers_rattaches`, ADR 0031 point 4), puis
//! appelle `compta-core` hors de la boucle asynchrone (`spawn_blocking`). Elle ne calcule rien
//! elle-même.
//!
//! # Lignes retenues
//! Lignes **de tiers** des **comptes collectifs** du plan du dossier (marque de données, jamais un
//! numéro écrit dans le code : règle absolue 9) : Tryton n'âge que les comptes clients et
//! fournisseurs (`account.py:3044`, `get_kind` `:3072-3083`), OCA les comptes lettrables
//! (`wizard/aged_partner_balance_wizard.py:24-29`). Mode **définitif** (validées) ou
//! **provisoire** (avec le brouillard équilibré), exactement comme les éditions de L2 ; OCA a la
//! même option (`abstract_report.py:32-35`, `only_posted_moves`) ; Tryton l'ignore (`posted`,
//! `account.py:2900`, jamais appliqué).
//!
//! # Périmètre par exercice (ADR 0033, amendement du 2026-11-27, « contrat de l'appelant »)
//! - **Grand livre auxiliaire, balance auxiliaire, relevé d'activité** : la règle de L2 (un
//!   exercice ; écritures de son premier jour à `au` ; à-nouveaux et mouvements antérieurs à `du`
//!   en ouverture ; `compta_core::Filtre`).
//! - **Balance âgée et relevé des lignes ouvertes à une date `D`** : toutes les lignes datées au
//!   plus tard `D` depuis le premier jour de l'exercice qui porte les **derniers à-nouveaux
//!   validés** au plus tard `D` (spec §15.3 : ils reprennent, détaillés par tiers, les soldes des
//!   exercices antérieurs), à défaut depuis le premier exercice du dossier. Les lignes de N et
//!   les à-nouveaux de N+1 qui les reprennent ne sont donc jamais additionnés (double comptage
//!   documenté par `compta_core::balance_agee`). *Choix Sigma* : les moteurs n'ont pas
//!   d'à-nouveaux de comptes de tiers et lisent toutes les lignes (Tryton `account.py:3047`,
//!   `move.date <= date` seul).
//!
//! # Paramètres (tout autre paramètre, un paramètre répété ou une valeur invalide : 400)
//! - Balance âgée : `date` (`AAAA-MM-JJ` ; par défaut le jour du dossier dans son fuseau, comme
//!   Tryton `default_date`, `account.py:2911-2912`, et OCA `date_at`, wizard `:16`), `mode`,
//!   `bornes` (jours ; par défaut 30, 60, 90 : Tryton `account.py:2937-2938`), `comptes`,
//!   `tiers`. Bornes validées par `compta_core::Tranches::nouvelles` **avant toute lecture** :
//!   une à quatre, strictement croissantes et positives (Tryton `account.py:2885-2892`, OCA
//!   `account_age_report_configuration.py:35-41` ; ADR 0033, amendement du 2026-11-28) ; sinon
//!   422 `bornes_invalides` (liste vide `bornes=` comprise ; une valeur non entière : 400).
//! - Grand livre et balance auxiliaires : `exercice`, `du`, `au`, `mode`, `comptes`, `journaux`,
//!   `tiers` (comme L2, plus le filtre de tiers de la spec §17.1) ; balance : `format` (2, 4, 6
//!   par défaut, 8).
//! - Relevé : `contenu` (`activite`, par défaut : les paramètres du grand livre sans `tiers` ;
//!   `ouvertes` : `date`, `mode`, `comptes`). Précédence (choix Sigma) : la date sert aux lignes
//!   ouvertes, la période à l'activité ; le paramètre inutilisé est ignoré.
//! - Réponse : `lignes_collectives_sans_tiers` (lignes sans tiers des comptes collectifs,
//!   écartées comme chez Tryton, `account.py:3043` ; OCA les range sous un tiers 0,
//!   `aged_partner_balance.py:206`) et `avertissements` (`lettrage_hors_perimetre` : lien entre
//!   une ligne lue et une ligne antérieure au premier jour lu ; résolution en L6).
//! - Tranches : bornes par défaut de Tryton (`account.py:2937-2938`) ; sémantique d'OCA
//!   (`aged_partner_balance.py:55-74`, `today <= due_date + 30 jours`) avec une colonne « non
//!   échu » (retard ≤ 0), que Tryton n'a pas.
//! - Limitation de débit (F1.9) : le limiteur par utilisateur du pipeline
//!   (`serveur::pipeline`, `limiteur_utilisateur`) s'applique à ces routes comme aux éditions de
//!   L2 ; aucun limiteur propre aux éditions n'existe.
//! - Pagination imposée (F2.16) : `limite` (1 à [`BLOCS_MAX`], [`BLOCS_DEFAUT`] par défaut)
//!   blocs (compte collectif, tiers résolu) par page, `apres=<compte>_<tiers>` : clé du dernier
//!   bloc de la page précédente, rendue dans `suivant` (curseur **stable** : ordre de
//!   `compta-core`, compte puis tiers). Les totaux portent toujours sur **toute** l'édition.
//! - Plus de `editions_ecritures_max` écritures lues : 409 `edition_trop_volumineuse` (comme L2).
//!
//! # Défense en profondeur (ADR 0011)
//! Cedar `ConsulterEditionsTiers` (les quatre rôles du cabinet, client exclu : `roles/tiers.cedar`)
//! **et** rôle de l'appartenance active relu en base ; dossier relu **visible** ; toute lecture
//! filtre par le cabinet et le dossier du contexte, sous RLS. Un tiers d'un autre dossier est
//! absent (404).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use authz::Action;
use axum::Json;
use axum::response::IntoResponse;
use compta_core::echeance::StatutReglement;
use compta_core::editions_tiers::{BalanceAgee, ColonneAgee, LigneAuxiliaire, TotalAgee, Tranche};
use compta_core::{
    BalanceAuxiliaire, CodeExercice, CodeJournal, CompteTiers, DeviseTenue, ErreurEdition,
    ErreurEditionTiers, Exercice, Exercices, Filtre, FormatBalance, IdLigne, IdTiers, Lettrages,
    LigneTiers, Mode, NumeroCompte, Releve, Sens, SourceLigne, Tranches, balance_agee,
    balance_auxiliaire, grand_livre_auxiliaire, releve_tiers,
};
use rust_decimal::Decimal;
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use super::brouillard::date_lue;
use super::brouillard::validation::{
    ColonnesValidee, equilibree_du_brouillon, reconstituer_colonnes,
};
use super::lettrage::{
    ChargeLue, ROLES_LECTURE, dossier_visible, exiger_role, lire_charge, officiel, rebatir,
};
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::brouillard::LigneStockee;
use crate::base::brouillard::decimal_canonique;
use crate::base::echeancier::LigneTiersValidee;
use crate::base::editions_tiers::{
    BrouillonTiers, Echeances, ValideeTiers, brouillons_de_tiers, dernier_a_nouveaux, echeances,
    ids_des_comptes, lignes_collectives_sans_tiers, validees_de_tiers,
};
use crate::base::lettrage::{LigneLue, tiers_rattaches, tiers_resolus};
use crate::base::referentiel::charger as charger_referentiel;
use crate::base::{TransactionTenant, ouvrir_transaction_lecture};
use crate::contexte_dossier::ContexteDossier;
use crate::parametres_fiscaux::{ParametresDuDossier, lire_propres};
use crate::pieces::interne;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit, MotifValidation};
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Balance âgée à une date.
    BalanceAgee,
    /// Grand livre auxiliaire.
    GrandLivre,
    /// Balance auxiliaire.
    Balance,
    /// Relevé de compte d'un tiers.
    Releve,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "editions_tiers",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(chemin: &'static str, cas: Cas) -> Route {
    Route {
        methode: Methode::Get,
        chemin,
        // `roles/tiers.cedar` (PR 6) : les quatre rôles du cabinet, client exclu.
        action: ActionRoute::Cabinet(Action::ConsulterEditionsTiers),
        portee: Portee::Dossier,
        cas_usage: CasUsage::EditionsTiers(cas),
    }
}

/// Routes du module.
pub const ROUTES: &[Route] = &[
    route(
        "/api/cabinets/{cabinet}/dossiers/{dossier}/editions-tiers/balance-agee",
        Cas::BalanceAgee,
    ),
    route(
        "/api/cabinets/{cabinet}/dossiers/{dossier}/editions-tiers/grand-livre",
        Cas::GrandLivre,
    ),
    route(
        "/api/cabinets/{cabinet}/dossiers/{dossier}/editions-tiers/balance",
        Cas::Balance,
    ),
    route(
        "/api/cabinets/{cabinet}/dossiers/{dossier}/editions-tiers/releves/{tiers}",
        Cas::Releve,
    ),
];

/// Blocs (compte collectif, tiers) au plus par page (F2.16 : pagination imposée).
pub const BLOCS_MAX: usize = 500;
/// Blocs par page sans paramètre `limite`.
pub const BLOCS_DEFAUT: usize = 100;
/// Nombre maximal d'éléments d'une liste de filtre (comme L2).
const LISTE_MAX: usize = 50;

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_visible(tx, garde).await?;
    exiger_role(tx, ROLES_LECTURE).await?;
    let p = parametres_du_cas(cas, requete.parametres)?;
    let releve = match cas {
        Cas::Releve => Some(id_chemin(requete.chemin, "tiers")?),
        _ => None,
    };
    let d = lire_donnees(cas, tx, &dossier, requete, &p, releve).await?;
    match cas {
        Cas::BalanceAgee => vue_balance_agee(d, &p).await,
        Cas::GrandLivre => vue_grand_livre(d, &p).await,
        Cas::Balance => vue_balance(d, &p).await,
        Cas::Releve => vue_releve(d, &p).await,
    }
}

fn donnee() -> ErreurApi {
    ErreurApi::Interne(CategorieErreur::Donnee)
}

// --- Paramètres -------------------------------------------------------------------------------

/// Contenu d'un relevé de compte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Contenu {
    /// Toutes les lignes de la période, avec le solde d'ouverture.
    #[default]
    Activite,
    /// Lignes ouvertes à une date.
    Ouvertes,
}

/// Clé d'un bloc : compte collectif puis tiers résolu (ordre des sorties de `compta-core`).
type Cle = (NumeroCompte, IdTiers);

#[derive(Debug, Default)]
struct Parametres {
    exercice: Option<CodeExercice>,
    du: Option<Date>,
    au: Option<Date>,
    date: Option<Date>,
    provisoire: bool,
    format: Option<FormatBalance>,
    comptes: Vec<NumeroCompte>,
    journaux: Vec<CodeJournal>,
    tiers: Vec<Uuid>,
    bornes: Option<Vec<u32>>,
    contenu: Contenu,
    apres: Option<Cle>,
    limite: Option<usize>,
}

fn liste<T>(valeur: &str, lire: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, ErreurApi> {
    let elements: Vec<T> = valeur
        .split(',')
        .map(lire)
        .collect::<Option<_>>()
        .ok_or(ErreurApi::RequeteInvalide)?;
    if elements.is_empty() || elements.len() > LISTE_MAX {
        return Err(ErreurApi::RequeteInvalide);
    }
    Ok(elements)
}

fn curseur(valeur: &str) -> Option<Cle> {
    let (compte, tiers) = valeur.split_once('_')?;
    let tiers = Uuid::try_parse(tiers).ok()?;
    Some((
        NumeroCompte::parse(compte).ok()?,
        IdTiers::parse(&tiers.to_string()).ok()?,
    ))
}

fn texte_curseur((compte, tiers): &Cle) -> String {
    format!("{}_{}", compte.as_str(), tiers.as_str())
}

/// Lit les paramètres, en n'admettant que `admis` ; une clé répétée ou inconnue est refusée.
fn lire_parametres(texte: Option<&str>, admis: &[&str]) -> Result<Parametres, ErreurApi> {
    let invalide = ErreurApi::RequeteInvalide;
    let mut p = Parametres::default();
    let mut vues: Vec<&str> = Vec::new();
    for paire in texte.unwrap_or("").split('&').filter(|x| !x.is_empty()) {
        let (cle, valeur) = paire.split_once('=').ok_or(invalide)?;
        if !admis.contains(&cle) || vues.contains(&cle) {
            return Err(invalide);
        }
        vues.push(cle);
        match cle {
            "exercice" => {
                p.exercice = Some(CodeExercice::parse(valeur).map_err(|_| invalide)?);
            }
            "du" => p.du = Some(date_lue(valeur).ok_or(invalide)?),
            "au" => p.au = Some(date_lue(valeur).ok_or(invalide)?),
            "date" => p.date = Some(date_lue(valeur).ok_or(invalide)?),
            "mode" => {
                p.provisoire = match valeur {
                    "definitif" => false,
                    "provisoire" => true,
                    _ => return Err(invalide),
                };
            }
            "format" => {
                p.format = Some(match valeur {
                    "2" => FormatBalance::Deux,
                    "4" => FormatBalance::Quatre,
                    "6" => FormatBalance::Six,
                    "8" => FormatBalance::Huit,
                    _ => return Err(invalide),
                });
            }
            "comptes" => p.comptes = liste(valeur, |c| NumeroCompte::parse(c).ok())?,
            "journaux" => p.journaux = liste(valeur, |j| CodeJournal::parse(j).ok())?,
            "tiers" => {
                p.tiers = liste(valeur, |t| {
                    Uuid::try_parse(t)
                        .ok()
                        .filter(|u| !u.is_nil() && !u.is_max())
                })?;
            }
            "bornes" => {
                p.bornes = Some(if valeur.is_empty() {
                    Vec::new()
                } else {
                    liste(valeur, |b| b.parse::<u32>().ok())?
                });
            }
            "contenu" => {
                p.contenu = match valeur {
                    "activite" => Contenu::Activite,
                    "ouvertes" => Contenu::Ouvertes,
                    _ => return Err(invalide),
                };
            }
            "apres" => p.apres = Some(curseur(valeur).ok_or(invalide)?),
            "limite" => {
                let n: usize = valeur.parse().map_err(|_| invalide)?;
                if !(1..=BLOCS_MAX).contains(&n) {
                    return Err(invalide);
                }
                p.limite = Some(n);
            }
            _ => return Err(invalide),
        }
    }
    Ok(p)
}

fn parametres_du_cas(cas: Cas, texte: Option<&str>) -> Result<Parametres, ErreurApi> {
    const PAGE: [&str; 2] = ["apres", "limite"];
    const PERIODE: [&str; 6] = ["exercice", "du", "au", "mode", "comptes", "journaux"];
    match cas {
        Cas::BalanceAgee => {
            let p = lire_parametres(
                texte,
                &[&PAGE[..], &["date", "mode", "bornes", "comptes", "tiers"]].concat(),
            )?;
            // Bornes refusées avant toute lecture en base (422 `bornes_invalides`).
            if let Some(bornes) = &p.bornes {
                Tranches::nouvelles(bornes).map_err(|e| erreur_tiers(&e))?;
            }
            Ok(p)
        }
        Cas::GrandLivre => lire_parametres(texte, &[&PAGE[..], &PERIODE, &["tiers"]].concat()),
        Cas::Balance => {
            lire_parametres(texte, &[&PAGE[..], &PERIODE, &["tiers", "format"]].concat())
        }
        // Précédence (choix Sigma, aucun moteur n'a ces deux contenus dans un même appel) : la
        // date sert aux lignes ouvertes, la période à l'activité ; l'autre est ignorée.
        Cas::Releve => {
            lire_parametres(texte, &[&PAGE[..], &PERIODE, &["contenu", "date"]].concat())
        }
    }
}

// --- Lecture des données ------------------------------------------------------------------------

/// Brouillons que le mode provisoire n'a pas pu prendre en compte (comme L2).
#[derive(Debug, Default, Clone, Copy, Serialize)]
struct Exclus {
    desequilibres: usize,
    illisibles: usize,
}

/// Données d'une édition : lignes de tiers résolues, lettrages des comptes lettrables, plage.
struct Donnees {
    /// Exercice du filtre (éditions sur une période).
    exercice: Option<CodeExercice>,
    du: Date,
    au: Date,
    mode: Mode,
    filtre: Option<Filtre>,
    lignes: Vec<LigneTiers>,
    lettrages: Lettrages,
    exclus: Exclus,
    /// Identifiant de chaque écriture validée lue, par rang de chaîne.
    ecritures: HashMap<u64, Uuid>,
    /// Tiers résolu du relevé.
    tiers_releve: Option<IdTiers>,
    /// Liens de lettrage non rompus entre une ligne lue et une ligne antérieure au premier jour
    /// lu (avertissement `lettrage_hors_perimetre`).
    liens_hors_perimetre: usize,
    /// Lignes sans tiers des comptes collectifs de la plage, écartées (information).
    lignes_collectives_sans_tiers: i64,
}

fn trop_volumineuse(borne: i64) -> ErreurApi {
    ErreurApi::Conflit {
        motif: MotifConflit::EditionTropVolumineuse,
        nombre: u32::try_from(borne).ok(),
    }
}

fn erreur_edition(e: &ErreurEdition) -> ErreurApi {
    match e {
        ErreurEdition::BornesInversees { .. } | ErreurEdition::HorsExercice(_) => {
            ErreurApi::RequeteInvalide
        }
        ErreurEdition::Depassement => donnee(),
    }
}

fn erreur_tiers(e: &ErreurEditionTiers) -> ErreurApi {
    match e {
        ErreurEditionTiers::BornesInvalides => ErreurApi::Validation {
            motif: MotifValidation::BornesInvalides,
            ligne: None,
        },
        _ => donnee(),
    }
}

/// Exercice demandé, ou celui de `au`/`du`, ou le dernier (règle de L2).
fn choisir_exercice<'a>(
    exercices: &'a Exercices,
    p: &Parametres,
) -> Result<&'a Exercice, ErreurApi> {
    if let Some(code) = &p.exercice {
        return exercices.exercice(code).ok_or(ErreurApi::RequeteInvalide);
    }
    if let Some(date) = p.au.or(p.du) {
        return exercices
            .exercice_contenant(date)
            .ok_or(ErreurApi::RequeteInvalide);
    }
    exercices
        .exercices()
        .last()
        .ok_or(ErreurApi::RequeteInvalide)
}

/// Vrai si l'édition est « à une date » (balance âgée, relevé des lignes ouvertes).
fn a_une_date(cas: Cas, p: &Parametres) -> bool {
    match cas {
        Cas::BalanceAgee => true,
        Cas::Releve => p.contenu == Contenu::Ouvertes,
        Cas::GrandLivre | Cas::Balance => false,
    }
}

async fn lire_donnees(
    cas: Cas,
    tx: &TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    p: &Parametres,
    releve: Option<Uuid>,
) -> Result<Donnees, ErreurApi> {
    let registre = requete.registre_fiscal()?;
    let aujourdhui = dossier.contexte().date_du_jour(requete.maintenant)?;
    let mut instantane = ouvrir_transaction_lecture(requete.pool, *tx.contexte()).await?;
    let lu = lire_dans_instantane(
        cas,
        &mut instantane,
        p,
        registre,
        requete.editions_max,
        aujourdhui,
        releve,
    )
    .await;
    instantane.annuler().await?;
    let (lu, a_calculer) = lu?;
    // Reconstitution des écritures et des registres de lettrage : calcul pur, hors de la boucle
    // asynchrone (F2.16).
    let (lignes, lettrages, exclus, ecritures) = calculer(move || a_calculer.construire()).await?;
    Ok(Donnees {
        lignes,
        lettrages,
        exclus,
        ecritures,
        ..lu
    })
}

/// Tiers demandés (filtre ou relevé), **résolus** (ADR 0031 point 4), et tous les tiers de lignes
/// qui s'y rattachent. Un tiers absent du dossier : 404.
async fn tiers_demandes(
    tx: &mut TransactionTenant,
    demandes: &[Uuid],
) -> Result<(Vec<Uuid>, Vec<Uuid>), ErreurApi> {
    for id in demandes {
        crate::base::tiers::lire_entete(tx, *id)
            .await?
            .ok_or(ErreurApi::Introuvable)?;
    }
    let resolus = tiers_resolus(tx, demandes).await?;
    let cibles: BTreeSet<Uuid> = demandes
        .iter()
        .map(|t| resolus.get(t).copied().ok_or_else(donnee))
        .collect::<Result<_, _>>()?;
    let mut rattaches = BTreeSet::new();
    for cible in &cibles {
        rattaches.extend(tiers_rattaches(tx, *cible).await?);
    }
    Ok((
        cibles.into_iter().collect(),
        rattaches.into_iter().collect(),
    ))
}

fn id_tiers(id: Uuid) -> Result<IdTiers, ErreurApi> {
    IdTiers::parse(&id.to_string()).map_err(|_| donnee())
}

/// Premier jour lu par une édition à la date `date` : celui de l'exercice qui porte les derniers
/// à-nouveaux **détaillés par tiers** (date `an`), sinon celui du premier exercice. *Choix
/// Sigma* (les moteurs n'ont pas d'à-nouveaux de tiers) : remonter au premier exercice quand
/// aucun à-nouveau détaillé n'existe ne compte jamais deux fois un solde ; seule la durée en
/// pâtit.
fn debut_du_perimetre(exercices: &Exercices, an: Option<Date>, date: Date) -> Date {
    let debut = match an {
        Some(an) => exercices.exercice_contenant(an).map_or(an, Exercice::debut),
        None => exercices.exercices().first().map_or(date, Exercice::debut),
    };
    debut.min(date)
}

/// Données relues, à reconstituer hors de la boucle asynchrone.
struct ACalculer {
    registre: fiscal::Registre,
    pays: String,
    propres: Vec<fiscal::ParametresFiscaux>,
    tenue: DeviseTenue,
    validees: Vec<ValideeTiers>,
    /// Pour chaque écriture validée : les indices des lignes retenues et leur tiers résolu.
    retenues_validees: Vec<Vec<(usize, Uuid)>>,
    initiales: HashMap<(Uuid, i16), Date>,
    revisions: HashMap<Uuid, Vec<crate::base::echeancier::RevisionLue>>,
    brouillons: Vec<BrouillonTiers>,
    /// Pour chaque brouillon : les indices des lignes retenues et leur tiers résolu.
    retenues_brouillons: Vec<Vec<(usize, Uuid)>>,
    /// Registres des comptes lettrables, relus.
    charges: Vec<(NumeroCompte, ChargeLue)>,
}

type Construites = (Vec<LigneTiers>, Lettrages, Exclus, HashMap<u64, Uuid>);

impl ACalculer {
    /// Reconstitue les écritures (contenu canonique identique à celui qui a été haché), construit
    /// les lignes de tiers de `compta-core` et rebâtit les registres de lettrage.
    fn construire(self) -> Result<Construites, ErreurApi> {
        let fiscal = ParametresDuDossier::nouveau(&self.registre, &self.pays, &self.propres);
        let tenue = self.tenue;
        let mut lignes = Vec::new();
        let mut ecritures = HashMap::new();
        let sans_revision = Vec::new();
        for (v, retenues) in self.validees.iter().zip(&self.retenues_validees) {
            let e = &v.ecriture;
            let ecriture = reconstituer_colonnes(
                &ColonnesValidee {
                    numero: &e.numero,
                    journal: &e.journal,
                    date: e.date,
                    date_valeur_comptable: e.date_valeur_comptable,
                    libelle: &e.libelle,
                    version_parametres: e.version_parametres.as_deref(),
                    date_validation: e.date_validation,
                    origine_numero: e.origine_numero.as_deref(),
                    lignes: &e.lignes,
                },
                &e.empreintes,
                &fiscal,
                &tenue,
            )
            .map_err(|_| donnee())?;
            let rang = u64::try_from(v.rang).map_err(|_| donnee())?;
            ecritures.insert(rang, v.id);
            let revisions = self.revisions.get(&v.id).unwrap_or(&sans_revision);
            for (indice, resolu) in retenues {
                let l = e.lignes.get(*indice).ok_or_else(donnee)?;
                let tiers = l.tiers.ok_or_else(donnee)?;
                let position = u16::try_from(indice + 1).map_err(|_| donnee())?;
                let stockee = i16::try_from(position).map_err(|_| donnee())?;
                let echeance = super::echeancier::echeance_de(
                    e.date,
                    &LigneTiersValidee {
                        position: stockee,
                        compte: l.compte.clone(),
                        sens: l.sens.to_owned(),
                        montant: Decimal::from_str_exact(&l.montant).map_err(|_| donnee())?,
                        tiers,
                        initiale: self.initiales.get(&(v.id, stockee)).copied(),
                    },
                    revisions,
                )?;
                let id = IdLigne::nouveau(rang, position).map_err(|_| donnee())?;
                lignes.push(
                    LigneTiers::validee(&ecriture, id, id_tiers(*resolu)?, echeance)
                        .map_err(|e| erreur_tiers(&e))?,
                );
            }
        }
        let mut registres = Vec::with_capacity(self.charges.len());
        for (numero, lue) in self.charges {
            registres.push(rebatir(lue, tenue, &numero, &BTreeMap::new())?.registre);
        }
        let lettrages =
            Lettrages::depuis_registres(registres.iter()).map_err(|e| erreur_tiers(&e))?;
        let mut exclus = Exclus::default();
        for (b, retenues) in self.brouillons.iter().zip(&self.retenues_brouillons) {
            // Comme L2 : un brouillon déséquilibré ou illisible est compté et signalé, jamais
            // cause d'échec.
            match equilibree_du_brouillon(&b.contenu, &fiscal, &tenue) {
                Ok(Some(e)) => {
                    for (indice, resolu) in retenues {
                        let position = u16::try_from(indice + 1).map_err(|_| donnee())?;
                        let echeance = b.echeances.get(*indice).copied().flatten();
                        lignes.push(
                            LigneTiers::provisoire(&e, position, id_tiers(*resolu)?, echeance)
                                .map_err(|e| erreur_tiers(&e))?,
                        );
                    }
                }
                Ok(None) => exclus.desequilibres += 1,
                Err(_) => exclus.illisibles += 1,
            }
        }
        Ok((lignes, lettrages, exclus, ecritures))
    }
}

/// Liens non rompus qui relient une ligne lue à une ligne antérieure au premier jour lu `du` :
/// par exemple un règlement de N+1 lettré avec une facture de N reprise par les à-nouveaux de
/// N+1. La ligne lue y est soldée alors que la reprise reste ouverte : écart possible entre les
/// tranches et le solde auxiliaire, signalé (`lettrage_hors_perimetre`) ; la résolution relève
/// des à-nouveaux détaillés par tiers (L6).
fn liens_hors_perimetre(charges: &[(NumeroCompte, ChargeLue)], du: Date) -> usize {
    charges
        .iter()
        .flat_map(|(_, c)| {
            c.lettrages
                .iter()
                .filter(|l| l.rupture.is_none())
                .flat_map(|l| &l.liens)
                .filter(|k| {
                    [k.debit, k.credit]
                        .iter()
                        .any(|r| c.lignes.get(r).is_some_and(|l| l.date < du))
                })
        })
        .count()
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
async fn lire_dans_instantane(
    cas: Cas,
    instantane: &mut TransactionTenant,
    p: &Parametres,
    registre: &fiscal::Registre,
    borne: i64,
    aujourdhui: Date,
    releve: Option<Uuid>,
) -> Result<(Donnees, ACalculer), ErreurApi> {
    let referentiel = charger_referentiel(instantane)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let contexte: ContexteDossier =
        crate::base::organisation::lire_contexte_du_dossier(instantane).await?;
    let tenue = contexte.tenue()?;
    let propres = lire_propres(instantane, registre).await?;

    // Tiers du relevé ou du filtre : résolus, puis tous les tiers qui s'y rattachent.
    let demandes: Vec<Uuid> = releve.map_or_else(|| p.tiers.clone(), |t| vec![t]);
    let (cibles, rattaches) = if demandes.is_empty() {
        (Vec::new(), None)
    } else {
        let (cibles, rattaches) = tiers_demandes(instantane, &demandes).await?;
        (cibles, Some(rattaches))
    };
    let tiers_releve = match (releve, cibles.first()) {
        (Some(_), Some(cible)) => Some(id_tiers(*cible)?),
        (Some(_), None) => return Err(donnee()),
        (None, _) => None,
    };

    // Comptes collectifs du plan (marque de données), restreints aux comptes demandés.
    let plan = &referentiel.etat().plan;
    let demande = |numero: &NumeroCompte| {
        p.comptes.is_empty() || p.comptes.iter().any(|c| c.est_ascendant_ou_egal(numero))
    };
    let collectifs: Vec<String> = plan
        .comptes()
        .filter(|c| c.est_collectif() && demande(c.numero()))
        .map(|c| c.numero().as_str().to_owned())
        .collect();

    // Plage lue.
    let exercices = referentiel.exercices();
    let (exercice, du, au, filtre) = if a_une_date(cas, p) {
        let date = p.date.unwrap_or(aujourdhui);
        let an = dernier_a_nouveaux(instantane, date, &collectifs).await?;
        (None, debut_du_perimetre(exercices, an, date), date, None)
    } else {
        let exercice = choisir_exercice(exercices, p)?;
        let du = p.du.unwrap_or_else(|| exercice.debut());
        let au = p.au.unwrap_or_else(|| exercice.fin());
        let mut filtre = Filtre::nouveau(exercice, &referentiel.etat().journaux, du, au)
            .map_err(|e| erreur_edition(&e))?;
        if !p.comptes.is_empty() {
            filtre = filtre.comptes(p.comptes.clone());
        }
        if !p.journaux.is_empty() {
            filtre = filtre.journaux(p.journaux.clone());
        }
        // L'exercice jusqu'à `au` : les écritures antérieures à la période alimentent l'ouverture.
        (
            Some(exercice.code().clone()),
            exercice.debut(),
            au,
            Some(filtre),
        )
    };
    let mode = if p.provisoire {
        Mode::Provisoire
    } else {
        Mode::Definitif
    };

    // Écritures et brouillons portant une ligne de tiers.
    let validees = validees_de_tiers(instantane, du, au, rattaches.as_deref(), borne).await?;
    if validees.depasse {
        return Err(trop_volumineuse(borne));
    }
    let validees = validees.elements;
    let brouillons = if p.provisoire {
        let lus = brouillons_de_tiers(instantane, du, au, rattaches.as_deref(), borne).await?;
        if lus.depasse {
            return Err(trop_volumineuse(borne));
        }
        lus.elements
    } else {
        Vec::new()
    };
    let ids: Vec<Uuid> = validees.iter().map(|v| v.id).collect();
    let Echeances {
        initiales,
        revisions,
    } = echeances(instantane, &ids).await?;
    let sans_tiers =
        lignes_collectives_sans_tiers(instantane, du, au, &collectifs, p.provisoire).await?;

    // Ligne retenue : de tiers (rattaché au filtre s'il y en a un), sur un compte collectif
    // demandé. Rend son numéro de compte.
    let retenue = |l: &LigneStockee| -> Result<Option<(NumeroCompte, Uuid)>, ErreurApi> {
        let Some(t) = l.tiers else { return Ok(None) };
        if rattaches.as_ref().is_some_and(|r| !r.contains(&t)) {
            return Ok(None);
        }
        let numero = NumeroCompte::parse(&l.compte).map_err(|_| donnee())?;
        let collectif = plan
            .compte(&numero)
            .is_some_and(compta_core::Compte::est_collectif);
        Ok((collectif && demande(&numero)).then_some((numero, t)))
    };
    let mut retenues_validees = Vec::with_capacity(validees.len());
    let mut bruts = BTreeSet::new();
    // Lignes validées des comptes lettrables, par compte : registres à relire. Elles sont
    // construites des écritures déjà lues (aucune relecture ligne à ligne).
    let mut lettrables: BTreeMap<NumeroCompte, Vec<LigneLue>> = BTreeMap::new();
    for v in &validees {
        let mut retenues = Vec::new();
        for (indice, l) in v.ecriture.lignes.iter().enumerate() {
            if let Some((numero, t)) = retenue(l)? {
                bruts.insert(t);
                retenues.push((indice, t));
                if officiel()?.est_lettrable(&numero) {
                    let position = i16::try_from(indice + 1).map_err(|_| donnee())?;
                    lettrables.entry(numero).or_default().push(LigneLue {
                        ecriture_id: v.id,
                        position,
                        rang: v.rang,
                        numero: v.ecriture.numero.clone(),
                        date: v.ecriture.date,
                        // Complété ci-dessous par l'identifiant du compte.
                        compte_id: Uuid::nil(),
                        compte: l.compte.clone(),
                        sens: l.sens.to_owned(),
                        montant: l.montant.clone(),
                        devise: l.devise.clone(),
                        tiers: l.tiers,
                    });
                }
            }
        }
        retenues_validees.push(retenues);
    }
    let mut retenues_brouillons = Vec::with_capacity(brouillons.len());
    for b in &brouillons {
        let mut retenues = Vec::new();
        for (indice, l) in b.contenu.lignes.iter().enumerate() {
            if let Some((_, t)) = retenue(l)? {
                bruts.insert(t);
                retenues.push((indice, t));
            }
        }
        retenues_brouillons.push(retenues);
    }
    // Tiers résolus de toutes les lignes retenues, en un appel (ADR 0031 point 4).
    let bruts: Vec<Uuid> = bruts.into_iter().collect();
    let resolus = tiers_resolus(instantane, &bruts).await?;
    let resoudre = |retenues: Vec<Vec<(usize, Uuid)>>| -> Result<_, ErreurApi> {
        retenues
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|(i, t)| Ok((i, *resolus.get(&t).ok_or_else(donnee)?)))
                    .collect::<Result<Vec<_>, ErreurApi>>()
            })
            .collect::<Result<Vec<_>, ErreurApi>>()
    };
    let retenues_validees = resoudre(retenues_validees)?;
    let retenues_brouillons = resoudre(retenues_brouillons)?;

    // Registres des comptes lettrables : lignes, lettrages (rompus compris), lignes liées.
    let numeros: Vec<String> = lettrables.keys().map(|n| n.as_str().to_owned()).collect();
    let ids_comptes = ids_des_comptes(instantane, &numeros).await?;
    let mut charges = Vec::with_capacity(lettrables.len());
    for (numero, mut lues) in lettrables {
        let compte_id = *ids_comptes.get(numero.as_str()).ok_or_else(donnee)?;
        for l in &mut lues {
            l.compte_id = compte_id;
        }
        charges.push((numero, lire_charge(instantane, compte_id, lues).await?));
    }
    let liens_hors_perimetre = liens_hors_perimetre(&charges, du);

    let donnees = Donnees {
        exercice,
        du,
        au,
        mode,
        filtre,
        lignes: Vec::new(),
        lettrages: Lettrages::aucun(),
        exclus: Exclus::default(),
        ecritures: HashMap::new(),
        tiers_releve,
        liens_hors_perimetre,
        lignes_collectives_sans_tiers: sans_tiers,
    };
    Ok((
        donnees,
        ACalculer {
            registre: registre.clone(),
            pays: contexte.pays.clone(),
            propres,
            tenue,
            validees,
            retenues_validees,
            initiales,
            revisions,
            brouillons,
            retenues_brouillons,
            charges,
        },
    ))
}

/// Calcul pur hors de la boucle asynchrone (F2.16 : un calcul long ne bloque pas le serveur).
async fn calculer<T: Send + 'static>(
    calcul: impl FnOnce() -> Result<T, ErreurApi> + Send + 'static,
) -> Result<T, ErreurApi> {
    tokio::task::spawn_blocking(calcul)
        .await
        .map_err(|_| donnee())?
}

// --- Vues -----------------------------------------------------------------------------------------

fn dec(d: Decimal) -> String {
    decimal_canonique(&d.normalize().to_string())
}

fn jour(d: Date) -> String {
    interne::date(d)
}

const fn nom_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Definitif => "definitif",
        Mode::Provisoire => "provisoire",
    }
}

const fn nom_sens(sens: Sens) -> &'static str {
    match sens {
        Sens::Debit => "debit",
        Sens::Credit => "credit",
    }
}

#[derive(Debug, Serialize)]
struct Entete {
    /// Exercice du filtre (éditions sur une période) ; absent pour une édition à une date.
    exercice: Option<String>,
    /// Premier jour lu : début de la période, ou du périmètre d'une édition à une date.
    du: String,
    /// Date de l'édition (fin de la période).
    au: String,
    mode: &'static str,
    /// Brouillons que le mode provisoire n'a pas pu prendre en compte (zéros en définitif).
    brouillons_exclus: Exclus,
    /// Lignes sans tiers des comptes collectifs de la plage, écartées comme chez Tryton
    /// (`account.py:3043`, `line.party != Null` ; OCA les range sous un tiers 0,
    /// `aged_partner_balance.py:206`). Information.
    lignes_collectives_sans_tiers: i64,
    /// Avertissements typés (jamais bloquants).
    avertissements: Vec<VueAvertissement>,
}

/// Avertissement d'une édition.
#[derive(Debug, Serialize)]
struct VueAvertissement {
    /// `lettrage_hors_perimetre` : liens de lettrage entre une ligne lue et une ligne antérieure
    /// au premier jour lu (écart possible entre tranches et solde auxiliaire ; L6).
    code: &'static str,
    nombre: usize,
}

fn entete(d: &Donnees) -> Entete {
    let mut avertissements = Vec::new();
    if d.liens_hors_perimetre > 0 {
        avertissements.push(VueAvertissement {
            code: "lettrage_hors_perimetre",
            nombre: d.liens_hors_perimetre,
        });
    }
    Entete {
        exercice: d.exercice.as_ref().map(|e| e.as_str().to_owned()),
        du: jour(d.du),
        au: jour(d.au),
        mode: nom_mode(d.mode),
        brouillons_exclus: d.exclus,
        lignes_collectives_sans_tiers: d.lignes_collectives_sans_tiers,
        avertissements,
    }
}

#[allow(clippy::unnecessary_wraps)] // Même forme de retour que les autres cas d'usage.
fn reponse<T: Serialize>(vue: T) -> Result<Resultat, ErreurApi> {
    Ok(Resultat::lecture(Json(vue).into_response()))
}

/// Provenance d'une ligne : écriture validée (identifiant, numéro, position) ou brouillard.
#[derive(Debug, Serialize)]
struct VueSource {
    ecriture: Option<String>,
    numero: Option<String>,
    position: u16,
    provisoire: bool,
}

fn vue_source(source: &SourceLigne, ecritures: &HashMap<u64, Uuid>) -> VueSource {
    match source {
        SourceLigne::Validee { id, numero } => VueSource {
            ecriture: ecritures.get(&id.rang()).map(ToString::to_string),
            numero: Some(numero.to_string()),
            position: id.position(),
            provisoire: false,
        },
        SourceLigne::Brouillard { position } => VueSource {
            ecriture: None,
            numero: None,
            position: *position,
            provisoire: true,
        },
    }
}

/// Coupe une suite ordonnée de blocs : ceux après le curseur, `limite` au plus, et le curseur de la
/// page suivante s'il en reste.
fn paginer<T>(
    blocs: impl Iterator<Item = (Cle, T)>,
    p: &Parametres,
) -> (Vec<(Cle, T)>, Option<String>) {
    let limite = p.limite.unwrap_or(BLOCS_DEFAUT);
    let mut page: Vec<(Cle, T)> = blocs
        .filter(|(cle, _)| p.apres.as_ref().is_none_or(|apres| cle > apres))
        .take(limite + 1)
        .collect();
    if page.len() <= limite {
        return (page, None);
    }
    page.truncate(limite);
    let suivant = page.last().map(|(cle, _)| texte_curseur(cle));
    (page, suivant)
}

// --- Balance âgée -----------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueTranche {
    /// `non_echu` ou `retard`.
    nature: &'static str,
    /// Premier jour de retard (tranche de retard).
    de: Option<u32>,
    /// Dernier jour de retard ; absent pour la dernière tranche.
    a: Option<u32>,
}

#[derive(Debug, Serialize)]
struct VueColonne {
    debit: String,
    credit: String,
}

fn vue_colonnes(colonnes: &[ColonneAgee]) -> Vec<VueColonne> {
    colonnes
        .iter()
        .map(|c| VueColonne {
            debit: dec(c.debit()),
            credit: dec(c.credit()),
        })
        .collect()
}

#[derive(Debug, Serialize)]
struct VueTotalAgee {
    colonnes: Vec<VueColonne>,
    soldes_debiteurs: String,
    soldes_crediteurs: String,
}

fn vue_total(t: &TotalAgee) -> VueTotalAgee {
    VueTotalAgee {
        colonnes: vue_colonnes(t.colonnes()),
        soldes_debiteurs: dec(t.soldes_debiteurs()),
        soldes_crediteurs: dec(t.soldes_crediteurs()),
    }
}

#[derive(Debug, Serialize)]
struct VueCompteAgee {
    compte: String,
    totaux: VueTotalAgee,
}

#[derive(Debug, Serialize)]
struct VueLigneAgee {
    #[serde(flatten)]
    source: VueSource,
    date: String,
    echeance: String,
    retard_jours: i64,
    /// Indice de la colonne (`colonnes`).
    tranche: usize,
    sens: &'static str,
    montant: String,
    residuel: String,
}

#[derive(Debug, Serialize)]
struct VueTiersAgee {
    compte: String,
    tiers: String,
    colonnes: Vec<VueColonne>,
    solde: String,
    lignes: Vec<VueLigneAgee>,
}

#[derive(Debug, Serialize)]
struct VueBalanceAgee {
    #[serde(flatten)]
    entete: Entete,
    bornes: Vec<u32>,
    colonnes: Vec<VueTranche>,
    /// Totaux de **toute** la balance (débits et crédits jamais compensés).
    totaux: VueTotalAgee,
    /// Totaux de chaque compte collectif (toute la balance).
    comptes: Vec<VueCompteAgee>,
    /// Page de tiers (compte collectif, tiers résolu).
    tiers: Vec<VueTiersAgee>,
    suivant: Option<String>,
}

async fn vue_balance_agee(d: Donnees, p: &Parametres) -> Result<Resultat, ErreurApi> {
    let tranches = match &p.bornes {
        Some(bornes) => Tranches::nouvelles(bornes).map_err(|e| erreur_tiers(&e))?,
        None => Tranches::default(),
    };
    let entete = entete(&d);
    let (lignes, lettrages, mode, date) = (d.lignes, d.lettrages, d.mode, d.au);
    let balance: BalanceAgee = calculer(move || {
        balance_agee(&lignes, &lettrages, mode, date, &tranches).map_err(|e| erreur_tiers(&e))
    })
    .await?;
    let blocs = balance.comptes().iter().flat_map(|c| {
        c.tiers()
            .iter()
            .map(move |t| ((c.compte().clone(), t.tiers().clone()), t))
    });
    let (page, suivant) = paginer(blocs, p);
    let tiers = page
        .into_iter()
        .map(|((compte, tiers), t)| VueTiersAgee {
            compte: compte.as_str().to_owned(),
            tiers: tiers.as_str().to_owned(),
            colonnes: vue_colonnes(t.colonnes()),
            solde: dec(t.solde()),
            lignes: t
                .lignes()
                .iter()
                .map(|l| VueLigneAgee {
                    source: vue_source(l.source(), &d.ecritures),
                    date: jour(l.date()),
                    echeance: jour(l.echeance()),
                    retard_jours: l.retard_jours(),
                    tranche: l.tranche(),
                    sens: nom_sens(l.sens()),
                    montant: dec(l.montant()),
                    residuel: dec(l.residuel()),
                })
                .collect(),
        })
        .collect();
    reponse(VueBalanceAgee {
        entete,
        bornes: balance.tranches().bornes().to_vec(),
        colonnes: balance
            .tranches()
            .colonnes()
            .into_iter()
            .map(|t| match t {
                Tranche::NonEchu => VueTranche {
                    nature: "non_echu",
                    de: None,
                    a: None,
                },
                Tranche::Retard { de, a } => VueTranche {
                    nature: "retard",
                    de: Some(de),
                    a,
                },
            })
            .collect(),
        totaux: vue_total(balance.total()),
        comptes: balance
            .comptes()
            .iter()
            .map(|c| VueCompteAgee {
                compte: c.compte().as_str().to_owned(),
                totaux: vue_total(c.total()),
            })
            .collect(),
        tiers,
        suivant,
    })
}

// --- Grand livre auxiliaire et relevé ---------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueLettre {
    lettre: String,
    /// Lettrage dont une ligne est postérieure à la date de l'édition : il ne solde pas la ligne
    /// à cette date (ADR 0033 point 5).
    posterieure: bool,
}

#[derive(Debug, Serialize)]
struct VueLigneAuxiliaire {
    #[serde(flatten)]
    source: VueSource,
    date: String,
    journal: String,
    date_valeur_comptable: Option<String>,
    libelle: String,
    debit: String,
    credit: String,
    solde: String,
    echeance: String,
    residuel: String,
    /// `ouverte`, `partiellement_reglee` ou `soldee` (calculé du résiduel, ADR 0033 point 2).
    statut: &'static str,
    lettres: Vec<VueLettre>,
}

fn vue_ligne_auxiliaire(l: &LigneAuxiliaire, ecritures: &HashMap<u64, Uuid>) -> VueLigneAuxiliaire {
    VueLigneAuxiliaire {
        source: vue_source(l.source(), ecritures),
        date: jour(l.date()),
        journal: l.journal().as_str().to_owned(),
        date_valeur_comptable: l.date_valeur_comptable().map(jour),
        libelle: l.libelle().as_str().to_owned(),
        debit: dec(l.debit()),
        credit: dec(l.credit()),
        solde: dec(l.solde()),
        echeance: jour(l.echeance()),
        residuel: dec(l.residuel().residuel()),
        statut: match l.residuel().statut() {
            StatutReglement::Ouverte => "ouverte",
            StatutReglement::PartiellementReglee => "partiellement_reglee",
            StatutReglement::Soldee => "soldee",
        },
        lettres: l
            .lettres()
            .iter()
            .map(|x| VueLettre {
                lettre: x.lettre().to_string(),
                posterieure: x.est_posterieure(),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
struct VueBloc {
    compte: String,
    tiers: String,
    solde_ouverture: String,
    lignes: Vec<VueLigneAuxiliaire>,
    total_debit: String,
    total_credit: String,
    solde_final: String,
}

fn vue_blocs(
    blocs: Vec<CompteTiers>,
    p: &Parametres,
    ecritures: &HashMap<u64, Uuid>,
) -> (Vec<VueBloc>, Option<String>) {
    let (page, suivant) = paginer(
        blocs
            .into_iter()
            .map(|b| ((b.compte().clone(), b.tiers().clone()), b)),
        p,
    );
    let vues = page
        .into_iter()
        .map(|(_, b)| VueBloc {
            compte: b.compte().as_str().to_owned(),
            tiers: b.tiers().as_str().to_owned(),
            solde_ouverture: dec(b.solde_ouverture()),
            lignes: b
                .lignes()
                .iter()
                .map(|l| vue_ligne_auxiliaire(l, ecritures))
                .collect(),
            total_debit: dec(b.total_debit()),
            total_credit: dec(b.total_credit()),
            solde_final: dec(b.solde_final()),
        })
        .collect();
    (vues, suivant)
}

#[derive(Debug, Serialize)]
struct VueGrandLivre {
    #[serde(flatten)]
    entete: Entete,
    /// Page de blocs (compte collectif, tiers résolu).
    blocs: Vec<VueBloc>,
    suivant: Option<String>,
}

async fn vue_grand_livre(d: Donnees, p: &Parametres) -> Result<Resultat, ErreurApi> {
    let entete = entete(&d);
    let filtre = d.filtre.ok_or_else(donnee)?;
    let (lignes, lettrages, mode) = (d.lignes, d.lettrages, d.mode);
    let blocs = calculer(move || {
        grand_livre_auxiliaire(&lignes, &lettrages, mode, &filtre).map_err(|e| erreur_tiers(&e))
    })
    .await?;
    let (blocs, suivant) = vue_blocs(blocs, p, &d.ecritures);
    reponse(VueGrandLivre {
        entete,
        blocs,
        suivant,
    })
}

#[derive(Debug, Serialize)]
struct VueReleve {
    #[serde(flatten)]
    entete: Entete,
    /// Tiers résolu du relevé.
    id: String,
    /// `activite` ou `ouvertes`.
    contenu: &'static str,
    /// Un bloc par compte collectif du tiers (paginés).
    blocs: Vec<VueBloc>,
    suivant: Option<String>,
}

async fn vue_releve(d: Donnees, p: &Parametres) -> Result<Resultat, ErreurApi> {
    let entete = entete(&d);
    let tiers = d.tiers_releve.ok_or_else(donnee)?;
    let (lignes, lettrages, mode, au, filtre) = (d.lignes, d.lettrages, d.mode, d.au, d.filtre);
    let contenu = p.contenu;
    let cible = tiers.clone();
    let blocs = calculer(move || {
        let releve = match (&contenu, &filtre) {
            (Contenu::Activite, Some(f)) => Releve::Toutes(f),
            (Contenu::Ouvertes, _) => Releve::Ouvertes(au),
            (Contenu::Activite, None) => return Err(donnee()),
        };
        releve_tiers(&lignes, &lettrages, mode, &cible, releve).map_err(|e| erreur_tiers(&e))
    })
    .await?;
    let (blocs, suivant) = vue_blocs(blocs, p, &d.ecritures);
    reponse(VueReleve {
        entete,
        id: tiers.as_str().to_owned(),
        contenu: match p.contenu {
            Contenu::Activite => "activite",
            Contenu::Ouvertes => "ouvertes",
        },
        blocs,
        suivant,
    })
}

// --- Balance auxiliaire -----------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueLigneBalance {
    compte: String,
    tiers: String,
    valeurs: Vec<String>,
}

#[derive(Debug, Serialize)]
struct VueTotauxCompte {
    compte: String,
    totaux: Vec<String>,
}

#[derive(Debug, Serialize)]
struct VueBalance {
    #[serde(flatten)]
    entete: Entete,
    format: u8,
    colonnes: &'static [&'static str],
    /// Page de lignes (compte collectif, tiers résolu).
    lignes: Vec<VueLigneBalance>,
    /// Totaux de **toute** la balance (soldes des tiers jamais compensés entre eux).
    totaux: Vec<String>,
    /// Totaux de chaque compte collectif (toute la balance).
    totaux_comptes: Vec<VueTotauxCompte>,
    suivant: Option<String>,
}

fn textes(valeurs: Vec<Decimal>) -> Vec<String> {
    valeurs.into_iter().map(dec).collect()
}

async fn vue_balance(d: Donnees, p: &Parametres) -> Result<Resultat, ErreurApi> {
    let entete = entete(&d);
    let format = p.format.unwrap_or(FormatBalance::Six);
    let filtre = d.filtre.ok_or_else(donnee)?;
    let (lignes, mode) = (d.lignes, d.mode);
    let balance: BalanceAuxiliaire =
        calculer(move || balance_auxiliaire(&lignes, mode, &filtre).map_err(|e| erreur_tiers(&e)))
            .await?;
    let totaux = balance.totaux(format).map_err(|e| erreur_edition(&e))?;
    let comptes: BTreeSet<NumeroCompte> = balance
        .lignes()
        .iter()
        .map(|l| l.compte().clone())
        .collect();
    let mut totaux_comptes = Vec::with_capacity(comptes.len());
    for compte in comptes {
        let t = balance
            .totaux_compte(&compte, format)
            .map_err(|e| erreur_edition(&e))?;
        totaux_comptes.push(VueTotauxCompte {
            compte: compte.as_str().to_owned(),
            totaux: textes(t),
        });
    }
    let (page, suivant) = paginer(
        balance
            .lignes()
            .iter()
            .map(|l| ((l.compte().clone(), l.tiers().clone()), l)),
        p,
    );
    let mut vues = Vec::with_capacity(page.len());
    for ((compte, tiers), l) in page {
        vues.push(VueLigneBalance {
            compte: compte.as_str().to_owned(),
            tiers: tiers.as_str().to_owned(),
            valeurs: textes(
                l.balance()
                    .colonnes(format)
                    .map_err(|e| erreur_edition(&e))?,
            ),
        });
    }
    reponse(VueBalance {
        entete,
        format: match format {
            FormatBalance::Deux => 2,
            FormatBalance::Quatre => 4,
            FormatBalance::Six => 6,
            FormatBalance::Huit => 8,
        },
        colonnes: super::editions::noms_colonnes(format),
        lignes: vues,
        totaux: textes(totaux),
        totaux_comptes,
        suivant,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn parametres_stricts_par_cas() {
        let p = parametres_du_cas(Cas::BalanceAgee, Some("date=2026-03-31&bornes=15,30")).unwrap();
        assert_eq!(
            p.date,
            time::Date::from_calendar_date(2026, time::Month::March, 31).ok()
        );
        assert_eq!(p.bornes, Some(vec![15, 30]));
        // Bornes vides, nulles, égales, décroissantes ou trop nombreuses : 422 `bornes_invalides`
        // (ADR 0033, amendement du 2026-11-28).
        for refusees in [
            "bornes=",
            "bornes=0,30",
            "bornes=30,30",
            "bornes=60,30",
            "bornes=1,2,3,4,5",
        ] {
            assert_eq!(
                parametres_du_cas(Cas::BalanceAgee, Some(refusees)).err(),
                Some(ErreurApi::Validation {
                    motif: MotifValidation::BornesInvalides,
                    ligne: None,
                }),
                "{refusees}"
            );
        }
        assert!(
            parametres_du_cas(Cas::BalanceAgee, None)
                .unwrap()
                .bornes
                .is_none()
        );
        for invalide in [
            "date=2026-3-31",
            "bornes=-1",
            "bornes=30,x",
            "exercice=2026",
            "journaux=VT",
            "mode=brouillon",
            "limite=0",
            "limite=501",
            "apres=411",
            "apres=411_pas-un-uuid",
            "tiers=00000000-0000-0000-0000-000000000000",
            "date=2026-03-31&date=2026-03-31",
            "inconnu=1",
        ] {
            assert_eq!(
                parametres_du_cas(Cas::BalanceAgee, Some(invalide)).err(),
                Some(ErreurApi::RequeteInvalide),
                "{invalide}"
            );
        }
        assert!(parametres_du_cas(Cas::GrandLivre, Some("format=6")).is_err());
        assert!(
            parametres_du_cas(
                Cas::Balance,
                Some("format=6&tiers=7a1d0000-0000-4000-8000-000000000001")
            )
            .is_ok()
        );
        assert!(parametres_du_cas(Cas::Balance, Some("bornes=30")).is_err());
        // Relevé : la date sert aux lignes ouvertes, la période à l'activité ; l'autre est ignorée.
        assert!(parametres_du_cas(Cas::Releve, Some("contenu=ouvertes&date=2026-03-31")).is_ok());
        assert!(parametres_du_cas(Cas::Releve, Some("date=2026-03-31")).is_ok());
        assert!(parametres_du_cas(Cas::Releve, Some("contenu=ouvertes&au=2026-03-31")).is_ok());
        assert!(
            parametres_du_cas(
                Cas::Releve,
                Some("tiers=7a1d0000-0000-4000-8000-000000000001")
            )
            .is_err()
        );
    }

    #[test]
    fn curseur_aller_retour_et_pagination_stable() {
        let t = "7a1d0000-0000-4000-8000-000000000001";
        let cle = curseur(&format!("411_{t}")).unwrap();
        assert_eq!(texte_curseur(&cle), format!("411_{t}"));
        let blocs: Vec<(Cle, u8)> = ["401", "411", "4111"]
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    (NumeroCompte::parse(c).unwrap(), IdTiers::parse(t).unwrap()),
                    u8::try_from(i).unwrap(),
                )
            })
            .collect();
        let mut p = Parametres {
            limite: Some(2),
            ..Parametres::default()
        };
        let (page, suivant) = paginer(blocs.clone().into_iter(), &p);
        assert_eq!(page.iter().map(|(_, v)| *v).collect::<Vec<_>>(), [0, 1]);
        p.apres = curseur(&suivant.unwrap());
        let (page, suivant) = paginer(blocs.into_iter(), &p);
        assert_eq!(page.iter().map(|(_, v)| *v).collect::<Vec<_>>(), [2]);
        assert!(suivant.is_none());
    }
}
