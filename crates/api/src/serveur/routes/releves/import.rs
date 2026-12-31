//! Import des lignes d'un relevé déposé (L3-22, PR 12b ; ADR 0034 points 5 et 7 ; spec §8.4,
//! §9.3).
//!
//! # Import
//! `POST …/releves/depots/{depot}/imports/{profil}[?version=]`, corps facultatif
//! `{"solde_debut","solde_fin","confirmer":[lignes physiques]}`. Le fichier est relu (empreinte
//! recalculée, F3.1) et analysé par `formats` **hors de la boucle asynchrone** ; les lignes sont
//! inscrites **brutes** (`ligne_releve`, ajout seul) : **aucune écriture** n'est créée (règle
//! absolue 6). Dépôt dont la pièce est écartée : 409 `piece_ecartee` (ADR 0034, précision du
//! 2026-11-27), relu sous le verrou de la pièce. Compte de trésorerie archivé : l'import est
//! **admis**, comme le dépôt et l'analyse (amendement du 2026-11-28 de l'ADR 0034) : il n'écrit
//! aucune écriture ; chez Tryton, le journal de relevé est désactivable (`DeactivableMixin`,
//! `account_statement/journal.py:19`) et le domaine du journal d'un relevé ne filtre que la
//! société (`statement.py:85-89`). La proposition de brouillon l'est aussi
//! ([`super::propositions`], amendement du 2026-12-08).
//!
//! # Doublons (ADR 0034 point 7)
//! - **Ligne** : empreinte `releve-ligne-v1` de `formats` et rang d'occurrence, par compte de
//!   trésorerie du dossier. Une ligne dont (empreinte, rang) existe déjà est **ignorée et
//!   signalée** (identifiant de la ligne déjà importée), les autres sont importées, comme OCA
//!   filtre les transactions déjà importées et le dit dans un message
//!   (`account_statement_import_file/wizard/account_statement_import.py:313-370`). OCA ne
//!   dédoublonne que si le format fournit un `unique_import_id` (unicité globale,
//!   `account_statement_import_base/models/account_bank_statement_line.py:16-19`) et **ajoute le
//!   montant des lignes ignorées au solde de début** (`:337-338`) ; Sigma garde les soldes du
//!   fichier entier (contrôlés sur toutes ses lignes) et n'ajuste pas ceux qu'il inscrit ; seule
//!   la comparaison au relevé précédent part des lignes nouvelles ([`debut_des_lignes_nouvelles`]).
//! - **Rien de nouveau** : 409 `releve_deja_importe`, comme l'erreur d'OCA quand aucune ligne
//!   n'est créée (`:36-40` : conséquence de « toutes les lignes en doublon », OCA n'ayant aucune
//!   empreinte de fichier). Le refus **en bloc** d'un fichier identique à l'octet déjà importé
//!   sur le compte, même lu avec une autre version du profil, vient de l'ADR 0034 point 7
//!   (couche 1) : *choix Sigma* (une autre lecture du même fichier compterait deux fois les mêmes
//!   mouvements, F11.5) ; réponse avec renvoi aux imports précédents.
//! - **Confirmation** (spec §9.3, plan C3) : `confirmer` cite des lignes physiques **en doublon**
//!   que l'utilisateur juge distinctes ; chacune est importée avec le rang suivant
//!   (`confirmee = true`) et une trace d'audit propre. C'est une possibilité en plus, jamais un
//!   contrôle : sans confirmation, rien n'est ajouté deux fois. Une confirmation lève aussi le
//!   refus en bloc du fichier identique.
//!
//! # Soldes (ADR 0034 point 7, A17 ; spec §8.2, §8.4)
//! Début + mouvements = fin est **bloquant** (422 `releve_soldes_incoherents`) **seulement quand
//! les soldes sont connus** : déclarés dans le corps (tous deux), ou lus dans la colonne de solde
//! du profil sur **toutes** les lignes (chaque solde suit le précédent, le fichier étant dans
//! l'ordre chronologique ou inverse). Choix suivant l'ADR 0034 et la spec §8.4 (« bloquant ») et
//! Tryton, qui refuse la validation d'un relevé aux soldes incohérents (`statement.py:405-420`) ;
//! Sigma n'ayant pas d'étape de validation du relevé, le contrôle s'exerce à l'import. Odoo et
//! OCA divergent : Odoo n'a qu'un indicateur calculé (`_compute_is_complete`,
//! `account_bank_statement.py:190-194`), OCA ajuste le solde de début. L'ADR ne prévoit aucune
//! confirmation qui forcerait l'import. La rupture avec le relevé précédent du compte est un
//! **avertissement** (`releve_rupture_solde`) : le solde de début des **lignes nouvelles** (début
//! du fichier plus les doublons ignorés en tête, comme OCA ajuste le solde de début, `:338`) diffère
//! du solde de fin du dernier import dont les opérations s'arrêtent au plus tard à la date de la
//! première ligne nouvelle (précision du 2026-12-07 de l'ADR 0034 : un extrait qui recouvre la fin
//! du précédent ne signale plus de rupture à tort) ; Odoo compare au relevé précédent par l'indice
//! de sa première ligne (`first_line_index`, `:228-240`), Sigma par la date de la dernière
//! opération.
//!
//! **Sens du fichier** (précision du 2026-11-29 de l'ADR 0034 ; règle exacte :
//! [`controler_soldes`]) : déduit des soldes lus quand un seul ordre les suit ; quand les deux les
//! suivent (montants alternés m, −m…) et donnent des soldes différents, les **dates** tranchent,
//! comme OCA, qui trie les lignes par date avant de lire le solde de début (première ligne : solde
//! − montant) et de fin (dernière ligne) (`account_statement_import_sheet_file/wizard/
//! account_statement_import_sheet_parser.py:93-107`), et Odoo, dont l'ordre des lignes est la date
//! puis le complément `MAXINT − séquence` (`internal_index`, `account_bank_statement_line.py:257-279`).
//! À dates égales ou
//! non monotones, OCA garde l'ordre du fichier (tri stable) : Sigma ne devine pas, n'en retient
//! aucun solde et rend l'avertissement `releve_soldes_ambigus` (*choix Sigma*, aucun solde faux
//! inscrit ; les soldes déclarés lèvent l'ambiguïté). Le profil d'import n'a pas de sens déclaré.
//!
//! # Concurrence et verrous (ADR 0032 point 8)
//! Compte de trésorerie `FOR SHARE` (rang 3), pièce `FOR SHARE` (rang 4), compteur de pointage
//! du compte `FOR UPDATE` (rang 8) avant la recherche des doublons : deux imports concurrents du
//! même fichier se suivent, le second n'ajoute rien (409). La clé `UNIQUE (compte, empreinte,
//! rang)` est la seconde barrière.
//!
//! # Audit
//! Identifiants, empreintes, nombres de lignes, source des soldes : jamais un libellé, un montant
//! ni un solde (ADR 0034 point 11, F2.11).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use formats::releve::{EmpreinteRangee, Mouvement, Releve};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    STATUT_PROBANT, decimal, donnee, empreinte_lue, entier, profil_stocke, refus, refus_fichier,
};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{PieceALier, verrouiller_piece};
use crate::base::releves::import::{
    self as base, ImportLu, LigneLue, NouvelImport, NouvellesLignes, SourceImport,
};
use crate::base::releves::lire_profil;
use crate::base::tresorerie::{self, CompteTresorerieLu};
use crate::pieces::base::lire_piece;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{
    CategorieErreur, CorpsUniforme, ErreurApi, MotifConflit, MotifReleve,
};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::{parametres, relire, valeur};
use crate::serveur::routes::{Requete, Resultat};

/// Lignes ignorées détaillées dans la réponse, au plus (leur nombre est toujours donné).
const IGNOREES_MAX: usize = 1000;
/// Page de la liste des imports, par défaut et au plus.
const IMPORTS_PAR_DEFAUT: i64 = 50;
const IMPORTS_MAX: u64 = 100;
/// Page des lignes d'un import, par défaut et au plus (F2.16 : pagination imposée).
const LIGNES_PAR_DEFAUT: i64 = 100;
const LIGNES_MAX: u64 = 500;

// --- Contrôle des soldes (pur) ----------------------------------------------------------------

/// Soldes connus d'un relevé : début, fin, source (`declares` ou `lus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Soldes {
    pub(super) debut: Decimal,
    pub(super) fin: Decimal,
    pub(super) source: &'static str,
    /// Le fichier est dans l'ordre chronologique inverse (première ligne : la plus récente).
    pub(super) inverse: bool,
}

/// Rang (dans l'ordre du fichier, à partir de 0) de la première ligne dont le solde ne suit pas
/// le précédent, l'ordre étant chronologique (`inverse = false`) ou inverse ; `None` si tous se
/// suivent. Un dépassement de capacité compte comme une rupture.
fn premiere_rupture(soldes: &[Decimal], montants: &[Decimal], inverse: bool) -> Option<usize> {
    (1..soldes.len()).find(|&i| {
        let attendu = if inverse {
            // Ligne i antérieure à la ligne i - 1 : solde(i) + montant(i - 1) = solde(i - 1).
            soldes[i]
                .checked_add(montants[i - 1])
                .map(|s| s == soldes[i - 1])
        } else {
            soldes[i - 1]
                .checked_add(montants[i])
                .map(|s| s == soldes[i])
        };
        attendu != Some(true)
    })
}

/// Sens des dates dans l'ordre du fichier : `Some(false)` si elles ne décroissent jamais et
/// croissent au moins une fois (ordre chronologique), `Some(true)` dans le cas symétrique (ordre
/// inverse), `None` si elles sont toutes égales ou vont dans les deux sens.
fn sens_des_dates(dates: &[time::Date]) -> Option<bool> {
    let paires = || dates.windows(2).map(|p| p[0].cmp(&p[1]));
    let croit = paires().any(std::cmp::Ordering::is_lt);
    let decroit = paires().any(std::cmp::Ordering::is_gt);
    match (croit, decroit) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    }
}

/// Soldes d'un contrôle : retenus (`None` si inconnus), et soldes lus écartés parce que le sens
/// du fichier est indéterminable (`ambigus`, avertissement `releve_soldes_ambigus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ControleSoldes {
    pub(super) soldes: Option<Soldes>,
    pub(super) ambigus: bool,
}

/// Contrôle des soldes connus (ADR 0034 point 7, précision du 2026-11-29) : déclarés (début +
/// Σ mouvements = fin), et lus sur toutes les lignes (chaque solde suit le précédent, dans l'ordre
/// du fichier ou l'ordre inverse). Rend les soldes retenus (déclarés d'abord), ou l'indice de la
/// ligne fautive (`Some(i)`) ou un refus global (`None`).
///
/// Sens du fichier, pour les soldes lus :
/// 1. un seul ordre suit les soldes : c'est le sens du fichier (déduit des soldes) ;
/// 2. aucun : refus, la ligne fautive étant celle où l'ordre qui va le plus loin rompt ;
/// 3. les deux (une seule ligne, ou montants alternés m, −m, m… : le second solde est alors le
///    premier plus le second montant, dans les deux lectures) : si les deux lectures donnent les
///    mêmes soldes de début et de fin (une ligne, nombre impair de lignes, montants nuls), ils sont
///    retenus ; sinon le sens des **dates** tranche (chronologique si elles croissent, inverse si
///    elles décroissent), comme OCA et Odoo qui ordonnent les lignes par date d'abord ; sinon
///    (dates égales ou non monotones) les soldes lus ne sont **pas retenus** (`ambigus`) : aucun
///    solde deviné ; des soldes déclarés lèvent l'ambiguïté.
pub(super) fn controler_soldes(
    mouvements: &[&Mouvement],
    declares: Option<(Decimal, Decimal)>,
) -> Result<ControleSoldes, Option<usize>> {
    let montants: Vec<Decimal> = mouvements.iter().map(|m| m.montant).collect();
    let lus: Option<Vec<Decimal>> = mouvements.iter().map(|m| m.solde).collect();
    let mut retenus = None;
    let mut ambigus = false;
    if let Some(soldes) = lus.filter(|s| !s.is_empty()) {
        let n = soldes.len();
        // Lecture chronologique : la première ligne est la plus ancienne ; inverse : la dernière.
        let chronologique = (soldes[0].checked_sub(montants[0]), soldes[n - 1], false);
        let inverse = (soldes[n - 1].checked_sub(montants[n - 1]), soldes[0], true);
        let lecture = match (
            premiere_rupture(&soldes, &montants, false),
            premiere_rupture(&soldes, &montants, true),
        ) {
            (None, Some(_)) => Some(chronologique),
            (Some(_), None) => Some(inverse),
            // L'ordre qui va le plus loin désigne la ligne fautive.
            (Some(a), Some(b)) => return Err(Some(a.max(b))),
            (None, None) if (chronologique.0, chronologique.1) == (inverse.0, inverse.1) => {
                // Mêmes soldes dans les deux lectures : le sens des dates, s'il existe, ordonne
                // les lignes (rien ne change aux soldes).
                let dates: Vec<time::Date> = mouvements.iter().map(|m| m.date).collect();
                Some(if sens_des_dates(&dates) == Some(true) {
                    inverse
                } else {
                    chronologique
                })
            }
            (None, None) => {
                let dates: Vec<time::Date> = mouvements.iter().map(|m| m.date).collect();
                sens_des_dates(&dates).map(|inv| if inv { inverse } else { chronologique })
            }
        };
        match lecture {
            Some((debut, fin, inverse)) => {
                retenus = Some(Soldes {
                    debut: debut.ok_or(None)?,
                    fin,
                    source: "lus",
                    inverse,
                });
            }
            None => ambigus = true,
        }
    }
    if let Some((debut, fin)) = declares {
        let somme = montants
            .iter()
            .try_fold(debut, |s, m| s.checked_add(*m))
            .ok_or(None)?;
        if somme != fin {
            return Err(None);
        }
        // Ordre des lignes : celui des dates s'il est monotone, sinon celui du fichier.
        let dates: Vec<time::Date> = mouvements.iter().map(|m| m.date).collect();
        retenus = Some(Soldes {
            debut,
            fin,
            source: "declares",
            inverse: sens_des_dates(&dates) == Some(true),
        });
        ambigus = false;
    }
    Ok(ControleSoldes {
        soldes: retenus,
        ambigus,
    })
}

/// Solde de début **des lignes nouvelles** d'un relevé qui recouvre des lignes déjà importées :
/// le solde de début du fichier plus les montants des lignes ignorées en doublon qui précèdent,
/// dans l'ordre chronologique, la première ligne importée (nouvelle ou confirmée distincte). Rend
/// ce solde et l'indice (dans l'ordre du fichier) de cette première ligne ; `None` si aucune ligne
/// n'est importée ou en cas de dépassement de capacité.
///
/// Sert à comparer le relevé au précédent (avertissement `releve_rupture_solde`) : un extrait qui
/// recouvre la fin du précédent commence avant elle ; seul ce qu'il **ajoute** se compare. OCA
/// ajoute de même le montant de chaque transaction déjà importée au solde de début du relevé créé
/// (`account_statement_import_file/wizard/account_statement_import.py:338`) ; Odoo valide un relevé
/// en comparant son solde de début au solde de fin du précédent
/// (`account/models/account_bank_statement.py:228-240`). *Choix Sigma* : seules les lignes ignorées
/// **en tête** comptent (OCA ajoute toutes les lignes ignorées, ce qui fausserait le début d'un
/// extrait dont la queue recouvre un relevé suivant) ; les soldes inscrits restent ceux du fichier
/// (ADR 0034 point 7).
pub(super) fn debut_des_lignes_nouvelles(
    soldes: &Soldes,
    montants: &[Decimal],
    ignorees: &[bool],
) -> Option<(Decimal, usize)> {
    let ordre: Vec<usize> = if soldes.inverse {
        (0..montants.len()).rev().collect()
    } else {
        (0..montants.len()).collect()
    };
    let mut debut = soldes.debut;
    for i in ordre {
        if !ignorees.get(i).copied().unwrap_or(false) {
            return Some((debut, i));
        }
        debut = debut.checked_add(*montants.get(i)?)?;
    }
    None
}

/// Décimal strict d'un solde déclaré : `-?chiffres(.chiffres)?`, 20 chiffres entiers et 10
/// décimales au plus.
pub(super) fn decimal_strict(texte: &str) -> Option<Decimal> {
    let corps = texte.strip_prefix('-').unwrap_or(texte);
    let (entiers, decimales) = corps.split_once('.').unwrap_or((corps, ""));
    let chiffres = |s: &str| s.bytes().all(|o| o.is_ascii_digit());
    let forme = (1..=20).contains(&entiers.len())
        && chiffres(entiers)
        && (!corps.contains('.') || (1..=10).contains(&decimales.len()))
        && chiffres(decimales);
    forme.then(|| Decimal::from_str(texte).ok()).flatten()
}

// --- Partage des lignes (pur) -----------------------------------------------------------------

/// Sort d'une ligne du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    /// Ligne nouvelle, importée avec ce rang.
    Nouvelle(i32),
    /// Doublon de la ligne déjà importée `id`, ignoré.
    Ignoree(Uuid),
    /// Doublon de `id` confirmé distinct, importé avec ce rang.
    Confirmee(Uuid, i32),
}

/// Partage des lignes d'un fichier (empreintes et rangs dans l'ordre du fichier) : une ligne est
/// un doublon si (empreinte, rang) existe déjà ; un doublon cité par `confirmer` (indices dans le
/// fichier) prend le rang suivant le plus grand rang de son empreinte, lignes de ce fichier
/// comprises. Rend le sort de chaque ligne, ou l'indice d'une confirmation qui ne vise pas un
/// doublon.
pub(super) fn partager(
    empreintes: &[EmpreinteRangee],
    existantes: &HashMap<(Vec<u8>, i32), Uuid>,
    confirmer: &BTreeSet<usize>,
) -> Result<Vec<Sort>, usize> {
    let mut sorts = Vec::with_capacity(empreintes.len());
    let mut plus_grand: HashMap<Vec<u8>, i32> = HashMap::new();
    for (e, r) in existantes.keys() {
        let m = plus_grand.entry(e.clone()).or_insert(0);
        *m = (*m).max(*r);
    }
    for e in empreintes {
        let cle = e.empreinte.octets().to_vec();
        let rang = i32::try_from(e.rang).unwrap_or(i32::MAX);
        if let Some(id) = existantes.get(&(cle.clone(), rang)) {
            sorts.push(Sort::Ignoree(*id));
        } else {
            let m = plus_grand.entry(cle).or_insert(0);
            *m = (*m).max(rang);
            sorts.push(Sort::Nouvelle(rang));
        }
    }
    for &i in confirmer {
        let Some(Sort::Ignoree(id)) = sorts.get(i).copied() else {
            return Err(i);
        };
        let m = plus_grand
            .entry(empreintes[i].empreinte.octets().to_vec())
            .or_insert(0);
        *m = m.saturating_add(1);
        sorts[i] = Sort::Confirmee(id, *m);
    }
    Ok(sorts)
}

// --- Vues -------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(super) struct VueImport {
    id: String,
    compte_tresorerie: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    depot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profil: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profil_version: Option<i32>,
    /// Pièce du relevé PDF ou image relu par un humain (L4 PR 12a), à la place du dépôt et du profil.
    #[serde(skip_serializing_if = "Option::is_none")]
    extrait: Option<String>,
    empreinte: String,
    rang: i64,
    solde_debut: Option<String>,
    solde_fin: Option<String>,
    source_soldes: Option<String>,
    premiere_date: Option<String>,
    derniere_date: Option<String>,
    lignes_lues: i32,
    lignes_importees: i32,
    lignes_ignorees: i32,
    lignes_confirmees: i32,
    statut_probant: &'static str,
    importe_par: String,
    importe_le: String,
}

fn texte_decimal(t: &str) -> String {
    Decimal::from_str(t).map_or_else(|_| t.to_owned(), decimal)
}

pub(super) fn vue_import(i: &ImportLu) -> Result<VueImport, ErreurApi> {
    Ok(VueImport {
        id: i.id.to_string(),
        compte_tresorerie: i.compte_tresorerie_id.to_string(),
        depot: i.depot_id.map(|d| d.to_string()),
        profil: i.profil_id.map(|p| p.to_string()),
        profil_version: i.profil_version,
        extrait: i.extrait_piece_id.map(|p| p.to_string()),
        empreinte: empreinte_lue(&i.empreinte_fichier)?.to_string(),
        rang: i.rang,
        solde_debut: i.solde_debut.as_deref().map(texte_decimal),
        solde_fin: i.solde_fin.as_deref().map(texte_decimal),
        source_soldes: i.source_soldes.clone(),
        premiere_date: i.premiere_date.map(interne::date),
        derniere_date: i.derniere_date.map(interne::date),
        lignes_lues: i.lignes_lues,
        lignes_importees: i.lignes_importees,
        lignes_ignorees: i.lignes_ignorees,
        lignes_confirmees: i.lignes_confirmees,
        statut_probant: STATUT_PROBANT,
        importe_par: i.importe_par.to_string(),
        importe_le: interne::instant(i.importe_le),
    })
}

#[derive(Debug, Serialize)]
pub(super) struct VueAlerte {
    pub(super) champ: String,
    pub(super) code: String,
}

/// Alertes stockées (`champ:code,…`).
pub(super) fn alertes(texte: &str) -> Vec<VueAlerte> {
    texte
        .split(',')
        .filter_map(|a| a.split_once(':'))
        .map(|(champ, code)| VueAlerte {
            champ: champ.to_owned(),
            code: code.to_owned(),
        })
        .collect()
}

#[derive(Debug, Serialize)]
struct VueProposition {
    brouillon: String,
    nature: String,
    etat: String,
}

/// Ligne de relevé. Chaque texte tiré du fichier est accompagné de ses alertes (`alertes`) : il
/// n'est jamais rendu sans elles (F7.6, F11.8).
#[derive(Debug, Serialize)]
struct VueLigne {
    id: String,
    import: String,
    ligne: i32,
    date: String,
    date_valeur: Option<String>,
    libelle: String,
    reference: Option<String>,
    montant: String,
    solde: Option<String>,
    devise: Option<String>,
    identifiant_transaction: Option<String>,
    alertes: Vec<VueAlerte>,
    empreinte: String,
    rang: i32,
    confirmee: bool,
    /// `a_proposer`, `proposee`, `comptabilisee` ou `a_justifier` (proposition sur le compte
    /// d'attente non soldé par le lettrage, spec §9.6).
    statut: &'static str,
    /// Seulement pour `a_justifier` : montant restant à justifier (le montant de la ligne, ou le
    /// résiduel d'attente d'une écriture partiellement reclassée).
    montant_a_justifier: Option<String>,
    proposition: Option<VueProposition>,
}

/// Statut d'une ligne d'après sa dernière proposition. « À justifier » vient du **prédicat SQL
/// partagé** (`base::sql_a_justifier`, résiduel de lettrage de l'attente : PR 13b-5), non d'une
/// seconde écriture de la règle ici.
pub(super) fn statut(l: &LigneLue) -> &'static str {
    if l.a_justifier {
        return "a_justifier";
    }
    match l.etat.as_deref() {
        Some("brouillon") => "proposee",
        Some("validee") => "comptabilisee",
        _ => "a_proposer",
    }
}

fn vue_ligne(l: &LigneLue) -> Result<VueLigne, ErreurApi> {
    Ok(VueLigne {
        id: l.id.to_string(),
        import: l.import_id.to_string(),
        ligne: l.ligne,
        date: interne::date(l.date),
        date_valeur: l.date_valeur.map(interne::date),
        libelle: l.libelle.clone(),
        reference: l.reference.clone(),
        montant: texte_decimal(&l.montant),
        solde: l.solde.as_deref().map(texte_decimal),
        devise: l.devise.clone(),
        identifiant_transaction: l.identifiant_transaction.clone(),
        alertes: alertes(&l.alertes),
        empreinte: empreinte_lue(&l.empreinte)?.to_string(),
        rang: l.rang,
        confirmee: l.confirmee,
        statut: statut(l),
        montant_a_justifier: l.montant_a_justifier.as_deref().map(texte_decimal),
        proposition: l.brouillon.zip(l.nature.clone()).zip(l.etat.clone()).map(
            |((b, nature), etat)| VueProposition {
                brouillon: b.to_string(),
                nature,
                etat,
            },
        ),
    })
}

// --- Lectures ---------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VuePageImports {
    imports: Vec<VueImport>,
    suivant: Option<String>,
}

fn uuid_parametre(v: &str) -> Result<Uuid, ErreurApi> {
    Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide)
}

/// `GET …/releves/imports[?compte=&depot=&apres=&limite=]` : plus récents d'abord.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["compte", "depot", "apres", "limite"])?;
    let compte = valeur(&lus, "compte").map(uuid_parametre).transpose()?;
    let depot = valeur(&lus, "depot").map(uuid_parametre).transpose()?;
    let apres = valeur(&lus, "apres").map(uuid_parametre).transpose()?;
    let limite = valeur(&lus, "limite")
        .map(|v| entier::<i64>(v, 1..=IMPORTS_MAX))
        .transpose()?
        .unwrap_or(IMPORTS_PAR_DEFAUT);
    let imports = base::lister_imports(tx, compte, depot, apres, limite).await?;
    let suivant = (imports.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| imports.last().map(|i| i.id.to_string()))
        .flatten();
    let vue = VuePageImports {
        imports: imports.iter().map(vue_import).collect::<Result<_, _>>()?,
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

/// `GET …/releves/imports/{import}`.
pub(super) async fn lire(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let import = base::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    Ok(Resultat::lecture(
        Json(vue_import(&import)?).into_response(),
    ))
}

#[derive(Debug, Serialize)]
struct VuePageLignes {
    lignes: Vec<VueLigne>,
    /// Curseur de la page suivante (`apres=`, ligne physique), absent à la dernière page.
    suivant: Option<i32>,
}

/// `GET …/releves/imports/{import}/lignes[?apres=<ligne>&limite=<1…500>]` : dans l'ordre du
/// fichier, 100 par défaut (pagination imposée, F2.16).
pub(super) async fn lignes(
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
    let import = base::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let lignes = base::lignes_de_l_import(tx, import.id, apres, limite).await?;
    let suivant = (lignes.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| lignes.last().map(|l| l.ligne))
        .flatten();
    let vue = VuePageLignes {
        lignes: lignes.iter().map(vue_ligne).collect::<Result<_, _>>()?,
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

// --- Import -----------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsImport {
    solde_debut: Option<String>,
    solde_fin: Option<String>,
    #[serde(default)]
    confirmer: Vec<u32>,
}

/// Résultat de l'analyse (hors de la boucle asynchrone) : relevé, empreintes de ligne, soldes.
struct Analyse {
    releve: Releve,
    empreintes: Vec<EmpreinteRangee>,
    soldes: ControleSoldes,
}

#[derive(Debug, Serialize)]
struct VueIgnoree {
    ligne: usize,
    ligne_releve: String,
}

#[derive(Debug, Serialize)]
struct VueIgnorees {
    nombre: usize,
    lignes: Vec<VueIgnoree>,
}

#[derive(Debug, Serialize)]
struct VueConfirmee {
    ligne: usize,
    ligne_releve: String,
    doublon_de: String,
    rang: i32,
}

#[derive(Debug, Serialize)]
struct VueAvertissement {
    code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    nombre: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    import: Option<String>,
}

/// Ligne importée qu'un mouvement provisoire décrit déjà : un brouillon (L4, PR 12b-3) ou
/// l'écriture validée qui en est issue (PR 12b-4).
#[derive(Debug, Serialize)]
struct VueMouvementProvisoire {
    ligne_releve: String,
    /// Identifiant du brouillon ou, si `validee`, de l'écriture validée (même identifiant).
    brouillon: String,
    /// Le brouillon a été validé : la ligne se **pointe** avec cette écriture au lieu de recevoir
    /// une seconde écriture de trésorerie. Absent tant que le mouvement est un brouillon.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    validee: bool,
    /// Appariement ambigu (plusieurs candidats pour la ligne, ou un brouillon pour plusieurs
    /// lignes) : l'humain tranche.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    ambigu: bool,
}

#[derive(Debug, Serialize)]
struct VueResultatImport {
    import: VueImport,
    ignorees: VueIgnorees,
    confirmees: Vec<VueConfirmee>,
    avertissements: Vec<VueAvertissement>,
    /// Absent sans avis de virement correspondant (réponse inchangée).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mouvements_provisoires: Vec<VueMouvementProvisoire>,
    nombre_alertes: usize,
}

#[derive(Debug, Serialize)]
struct CorpsDejaImporte {
    erreur: &'static str,
    /// Imports précédents du même fichier dans le dossier (renvoi, ADR 0034 point 7).
    imports: Vec<String>,
    /// Lignes déjà importées (toutes celles du fichier).
    lignes_deja_importees: usize,
}

/// 409 `releve_deja_importe` avec renvoi aux imports précédents (rien n'est écrit : le pipeline
/// annule la transaction de toute réponse d'erreur).
fn deja_importe(imports: &[Uuid], lignes: usize) -> Resultat {
    let mut reponse: Response = (
        StatusCode::CONFLICT,
        Json(CorpsDejaImporte {
            erreur: MotifConflit::ReleveDejaImporte.code(),
            imports: imports.iter().map(Uuid::to_string).collect(),
            lignes_deja_importees: lignes,
        }),
    )
        .into_response();
    reponse.extensions_mut().insert(CorpsUniforme);
    Resultat {
        reponse,
        traces: Vec::new(),
    }
}

fn corps_import(octets: &[u8]) -> Result<CorpsImport, ErreurApi> {
    if octets.iter().all(u8::is_ascii_whitespace) {
        return Ok(CorpsImport::default());
    }
    let Json(c) =
        Json::<CorpsImport>::from_bytes(octets).map_err(|_| ErreurApi::RequeteInvalide)?;
    Ok(c)
}

/// Alertes de `formats` d'une ligne physique, sous la forme stockée `champ:code,…`.
fn alertes_de(releve: &Releve) -> BTreeMap<usize, String> {
    let mut par_ligne: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for a in releve.alertes() {
        par_ligne.entry(a.ligne).or_default().push(format!(
            "{}:{}",
            a.champ.nom(),
            a.nature.code()
        ));
    }
    par_ligne
        .into_iter()
        .map(|(l, v)| (l, v.join(",")))
        .collect()
}

#[allow(clippy::too_many_lines)]
pub(super) async fn importer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["version"])?;
    let version = valeur(&lus, "version")
        .map(|v| entier::<i32>(v, 1..=u64::from(i32::MAX.unsigned_abs())))
        .transpose()?;
    let corps = corps_import(requete.corps)?;
    let declares = match (&corps.solde_debut, &corps.solde_fin) {
        (None, None) => None,
        (Some(d), Some(f)) => Some((
            decimal_strict(d).ok_or(ErreurApi::RequeteInvalide)?,
            decimal_strict(f).ok_or(ErreurApi::RequeteInvalide)?,
        )),
        _ => return Err(ErreurApi::RequeteInvalide),
    };
    let depot = crate::base::releves::lire_depot(tx, id_chemin(requete.chemin, "depot")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    // Verrous dans l'ordre de l'ADR 0032 point 8 : compte de trésorerie (rang 3, `FOR SHARE`),
    // pièce (rang 4, `FOR SHARE` : un écart concurrent attend, ou est vu), puis le compteur
    // (rang 8) plus bas. Un compte archivé s'importe (amendement du 2026-11-28).
    base::verrouiller_compte_tresorerie(tx, depot.compte_tresorerie_id)
        .await?
        .ok_or_else(donnee)?;
    // Pièce écartée (dépôt erroné, ADR 0015) : elle ne justifie plus rien, elle ne s'importe pas.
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
    let compte = tresorerie::lire(tx, depot.compte_tresorerie_id, false)
        .await?
        .ok_or_else(donnee)?;
    let profil_lu = lire_profil(tx, id_chemin(requete.chemin, "profil")?, version)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let profil = profil_stocke(&profil_lu)?;
    let piece = lire_piece(tx, depot.piece_id).await?.ok_or_else(donnee)?;
    let octets = match relire(dossier, requete, &piece).await? {
        Ok(octets) => octets,
        Err(alerte) => return Ok(alerte),
    };

    // Analyse du fichier : calcul borné, hors de la boucle asynchrone.
    let limites = requete.releves.limites;
    let releve = tokio::task::spawn_blocking(move || {
        formats::releve::analyser(&octets, &profil, &limites).map_err(|e| refus_fichier(&e))
    })
    .await
    .map_err(|_| ErreurApi::Interne(CategorieErreur::Panique))??;
    inscrire(
        tx,
        dossier,
        requete,
        Entree {
            compte,
            source: SourceImport::Depot {
                depot: depot.id,
                profil: profil_lu.id,
                version: profil_lu.version,
            },
            releve,
            declares,
            confirmer: corps.confirmer,
            sans_controle_solde: false,
        },
    )
    .await
}

/// Ce que le cœur commun de l'import reçoit : le compte, la source, le relevé **déjà lu** (fichier
/// analysé, ou lignes d'un relevé PDF ou image relues par un humain), les soldes déclarés et les
/// lignes que l'utilisateur confirme distinctes.
pub(super) struct Entree {
    pub(super) compte: CompteTresorerieLu,
    pub(super) source: SourceImport,
    pub(super) releve: Releve,
    pub(super) declares: Option<(Decimal, Decimal)>,
    pub(super) confirmer: Vec<u32>,
    /// Import confirmé sans contrôle du solde (relevé PDF ou image sans les deux soldes ou sans
    /// devise lue) : tracé à l'audit, sans valeur.
    pub(super) sans_controle_solde: bool,
}

/// Cœur de l'import de L3, **commun** au CSV et au relevé PDF ou image relu (L4, PR 12a-2) : soldes,
/// doublons (empreinte du fichier, empreinte de ligne et rang), confirmations, rupture, inscription
/// de `releve_import` et `ligne_releve`, audit. Seul chemin vers `ligne_releve` (règle absolue 6).
/// L'appelant a déjà verrouillé le compte de trésorerie (rang 3) et la pièce (rang 4).
#[allow(clippy::too_many_lines)]
pub(super) async fn inscrire(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    entree: Entree,
) -> Result<Resultat, ErreurApi> {
    let Entree {
        compte,
        source,
        releve,
        declares,
        confirmer,
        sans_controle_solde,
    } = entree;
    // Soldes et empreintes de ligne : calcul borné, hors de la boucle asynchrone.
    let cle_compte = compte.id.to_string();
    let analyse = tokio::task::spawn_blocking(move || {
        let mouvements: Vec<&Mouvement> = releve.mouvements().collect();
        let soldes = controler_soldes(&mouvements, declares).map_err(|i| {
            refus(
                MotifReleve::SoldesIncoherents,
                i.and_then(|i| releve.lignes().get(i))
                    .map(formats::releve::LigneReleve::ligne),
            )
        })?;
        let empreintes = releve.empreintes_rangees(&cle_compte);
        Ok::<_, ErreurApi>(Analyse {
            releve,
            empreintes,
            soldes,
        })
    })
    .await
    .map_err(|_| ErreurApi::Interne(CategorieErreur::Panique))??;
    let Analyse {
        releve,
        empreintes,
        soldes: ControleSoldes {
            soldes,
            ambigus: soldes_ambigus,
        },
    } = analyse;
    let lignes = releve.lignes();

    // Confirmations : lignes physiques du fichier, chacune une fois.
    let mut a_confirmer = BTreeSet::new();
    for physique in &confirmer {
        let i = lignes
            .iter()
            .position(|l| u32::try_from(l.ligne()).ok() == Some(*physique))
            .ok_or_else(|| refus(MotifReleve::ConfirmationInvalide, Some(*physique as usize)))?;
        if !a_confirmer.insert(i) {
            return Err(ErreurApi::RequeteInvalide);
        }
    }

    // Verrou du compte (rang 8), puis doublons relus sous ce verrou.
    let imports = base::verrouiller_compteur(tx, compte.id).await?;
    let precedents = base::imports_du_fichier(tx, compte.id, releve.empreinte().octets()).await?;
    let cles: Vec<Vec<u8>> = empreintes
        .iter()
        .map(|e| e.empreinte.octets().to_vec())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let existantes: HashMap<(Vec<u8>, i32), Uuid> = base::lignes_existantes(tx, compte.id, &cles)
        .await?
        .into_iter()
        .map(|e| ((e.empreinte, e.rang), e.id))
        .collect();
    let sorts = partager(&empreintes, &existantes, &a_confirmer).map_err(|i| {
        refus(
            MotifReleve::ConfirmationInvalide,
            lignes.get(i).map(formats::releve::LigneReleve::ligne),
        )
    })?;
    let nouvelles = sorts
        .iter()
        .filter(|s| matches!(s, Sort::Nouvelle(_)))
        .count();
    let confirmees = a_confirmer.len();
    let ignorees = sorts.len() - nouvelles;
    // Couche 1 : fichier identique déjà importé dans le dossier, sans confirmation ; ou rien de
    // nouveau (OCA `:36-40`).
    if (!precedents.is_empty() && confirmees == 0) || nouvelles + confirmees == 0 {
        return Ok(deja_importe(&precedents, ignorees));
    }

    let premiere_date = releve.mouvements().map(|m| m.date).min();
    let derniere_date = releve.mouvements().map(|m| m.date).max();
    // Rupture avec le relevé précédent du compte (avant l'inscription de celui-ci) : solde de début
    // des lignes nouvelles, net des doublons de tête, comparé au relevé précédent leur première
    // date ([`debut_des_lignes_nouvelles`]).
    let mouvements: Vec<&Mouvement> = releve.mouvements().collect();
    let montants: Vec<Decimal> = mouvements.iter().map(|m| m.montant).collect();
    let ignorees_en_doublon: Vec<bool> = sorts
        .iter()
        .map(|s| matches!(s, Sort::Ignoree(_)))
        .collect();
    let mut rupture = None;
    if let Some(s) = soldes
        && let Some((debut, i)) = debut_des_lignes_nouvelles(&s, &montants, &ignorees_en_doublon)
        && let Some(premiere) = mouvements.get(i)
        && let Some((precedent, fin)) = base::solde_precedent(tx, compte.id, premiere.date).await?
        && Decimal::from_str(&fin).map_err(|_| donnee())? != debut
    {
        rupture = Some(VueAvertissement {
            code: "releve_rupture_solde",
            nombre: None,
            import: Some(precedent.to_string()),
        });
    }

    // Inscriptions : l'import, puis ses lignes (nouvelles et confirmées), en ajout seul.
    let id = Uuid::new_v4();
    let rang = imports.checked_add(1).ok_or_else(donnee)?;
    let nombre = |n: usize| i32::try_from(n).map_err(|_| donnee());
    base::inserer_import(
        tx,
        &NouvelImport {
            id,
            compte_tresorerie_id: compte.id,
            source,
            empreinte_fichier: releve.empreinte().octets(),
            rang,
            soldes: soldes.map(|s| (s.debut.to_string(), s.fin.to_string(), s.source)),
            premiere_date,
            derniere_date,
            lignes: (
                nombre(lignes.len())?,
                nombre(nouvelles)?,
                nombre(ignorees)?,
                nombre(confirmees)?,
            ),
            soldes_ambigus,
            importe_le: super::instant(requete),
        },
    )
    .await?;
    let alertes = alertes_de(&releve);
    let mut nouvelles_lignes = NouvellesLignes::default();
    let mut vues_ignorees = Vec::new();
    let mut vues_confirmees = Vec::new();
    let mut traces = Vec::new();
    for ((l, e), sort) in lignes.iter().zip(&empreintes).zip(&sorts) {
        let (rang, confirmee) = match *sort {
            Sort::Nouvelle(r) => (r, false),
            Sort::Confirmee(_, r) => (r, true),
            Sort::Ignoree(existante) => {
                if vues_ignorees.len() < IGNOREES_MAX {
                    vues_ignorees.push(VueIgnoree {
                        ligne: l.ligne(),
                        ligne_releve: existante.to_string(),
                    });
                }
                continue;
            }
        };
        let ligne_id = Uuid::new_v4();
        let m = l.mouvement();
        let n = &mut nouvelles_lignes;
        n.id.push(ligne_id);
        n.ligne.push(nombre(l.ligne())?);
        n.date.push(m.date);
        n.date_valeur.push(m.date_valeur);
        n.libelle.push(m.libelle.clone());
        n.reference.push(m.reference.clone());
        n.montant.push(m.montant.to_string());
        n.solde.push(m.solde.map(|s| s.to_string()));
        n.devise.push(m.devise.clone());
        n.identifiant_transaction
            .push(m.identifiant_transaction.clone());
        n.brut.push(l.brut().to_owned());
        n.alertes
            .push(alertes.get(&l.ligne()).cloned().unwrap_or_default());
        n.empreinte.push(e.empreinte.octets().to_vec());
        n.rang.push(rang);
        n.confirmee.push(confirmee);
        if let Sort::Confirmee(doublon_de, r) = *sort {
            // Confirmation journalisée (spec §9.3) : identifiants, empreinte et rang seulement.
            let mut t = Trace::new(PorteeAudit::Dossier(dossier.id()), "ligne_releve", ligne_id);
            t.donnees.push(("issue", "confirmation_doublon".to_owned()));
            t.donnees.push(("import", id.to_string()));
            t.donnees.push(("doublon_de", doublon_de.to_string()));
            t.donnees.push(("empreinte", e.empreinte.to_string()));
            t.donnees.push(("rang", r.to_string()));
            traces.push(t);
            vues_confirmees.push(VueConfirmee {
                ligne: l.ligne(),
                ligne_releve: ligne_id.to_string(),
                doublon_de: doublon_de.to_string(),
                rang: r,
            });
        }
    }
    base::inserer_lignes(tx, id, compte.id, &nouvelles_lignes).await?;
    base::avancer_compteur(tx, compte.id, rang).await?;
    // Spec §9.3 : un avis de virement reçu avant ce relevé a laissé un mouvement provisoire au
    // brouillard ; la ligne qui le décrit se pointe (après validation de ce brouillon) au lieu de
    // recevoir une seconde écriture de trésorerie (L4, PR 12b-3). Un avertissement, jamais une action.
    let fenetre = base::fenetre_mouvement_provisoire(tx).await?;
    let provisoires = base::mouvements_provisoires_candidats(
        tx,
        &nouvelles_lignes.id,
        fenetre,
        base::PROVISOIRES_MAX,
    )
    .await?;

    // Avertissements, jamais des refus.
    let mut avertissements = Vec::new();
    if ignorees > confirmees {
        avertissements.push(VueAvertissement {
            code: "lignes_deja_importees",
            nombre: Some(ignorees - confirmees),
            import: None,
        });
    }
    avertissements.extend(rupture);
    let lignes_provisoires: BTreeSet<Uuid> = provisoires.iter().map(|p| p.ligne).collect();
    let ambigues = base::lignes_ambigues(&provisoires);
    if !lignes_provisoires.is_empty() {
        avertissements.push(VueAvertissement {
            code: "mouvement_provisoire_candidat",
            nombre: Some(lignes_provisoires.len()),
            import: None,
        });
    }
    // Soldes lus dont le sens du fichier est indéterminable : non retenus, signalés (précision
    // du 2026-11-29 de l'ADR 0034).
    if soldes_ambigus {
        avertissements.push(VueAvertissement {
            code: "releve_soldes_ambigus",
            nombre: None,
            import: None,
        });
    }

    // Événement « fin d'un import de relevé » (ADR 0034, amendement du 2026-12-08) : des lignes
    // nouvelles ont été inscrites ; le passage de l'application automatique du lettrage est
    // planifié dans cette transaction (si le paramètre du dossier l'autorise).
    if nouvelles > 0 {
        crate::base::taches::planifier_lettrage_automatique(tx).await?;
    }

    let import = base::lire_import(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "releve_import", id);
    let mut champ = |nom: &'static str, v: String| trace.champs.push((nom, None, Some(v)));
    champ("compte_tresorerie", compte.id.to_string());
    match source {
        SourceImport::Depot {
            depot,
            profil,
            version,
        } => {
            champ("depot", depot.to_string());
            champ("profil", profil.to_string());
            champ("profil_version", version.to_string());
        }
        SourceImport::Extrait { piece, tentative } => {
            champ("extrait", piece.to_string());
            champ("extrait_tentative", tentative.to_string());
        }
    }
    champ("empreinte", releve.empreinte().to_string());
    champ("lignes_lues", lignes.len().to_string());
    champ("lignes_importees", nouvelles.to_string());
    champ("lignes_ignorees", ignorees.to_string());
    champ("lignes_confirmees", confirmees.to_string());
    if let Some(s) = soldes {
        champ("source_soldes", s.source.to_owned());
    }
    if sans_controle_solde {
        champ("sans_controle_solde", "true".to_owned());
    }
    // Ambiguïté du sens tracée : un booléen, aucune valeur du relevé.
    if soldes_ambigus {
        champ("soldes_ambigus", "true".to_owned());
    }
    traces.insert(0, trace);
    let vue = VueResultatImport {
        import: vue_import(&import)?,
        ignorees: VueIgnorees {
            nombre: ignorees - confirmees,
            lignes: vues_ignorees,
        },
        confirmees: vues_confirmees,
        avertissements,
        mouvements_provisoires: provisoires
            .iter()
            .map(|p| VueMouvementProvisoire {
                ligne_releve: p.ligne.to_string(),
                brouillon: p.brouillon.to_string(),
                validee: p.validee,
                ambigu: ambigues.contains(&p.ligne),
            })
            .collect(),
        nombre_alertes: releve.alertes().len(),
    };
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue)).into_response(),
        traces,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use formats::releve::empreintes_rangees;
    use proptest::prelude::*;
    use time::macros::date;

    fn mouvement(montant: i64, solde: Option<i64>) -> Mouvement {
        mouvement_le(montant, solde, 0)
    }

    /// Mouvement daté du 2 janvier 2026 plus `jours`.
    fn mouvement_le(montant: i64, solde: Option<i64>, jours: i64) -> Mouvement {
        Mouvement {
            date: date!(2026 - 01 - 02) + time::Duration::days(jours),
            date_valeur: None,
            libelle: format!("op {montant}"),
            reference: None,
            montant: Decimal::from(montant),
            solde: solde.map(Decimal::from),
            devise: None,
            identifiant_transaction: None,
        }
    }

    fn soldes_lus(debut: i64, inverse: bool) -> Soldes {
        Soldes {
            debut: Decimal::from(debut),
            fin: Decimal::ZERO,
            source: "lus",
            inverse,
        }
    }

    /// Solde de début des lignes nouvelles (avertissement de rupture d'un extrait qui recouvre le
    /// précédent) : aucun recouvrement, recouvrement partiel en tête, total, fichier inverse,
    /// doublon au milieu (ne compte pas), dépassement de capacité.
    #[test]
    fn debut_net_des_doublons_de_tete() {
        let montants: Vec<Decimal> = [100, -30, 50, 20].map(Decimal::from).to_vec();
        let d = |s: &Soldes, ignorees: &[bool]| debut_des_lignes_nouvelles(s, &montants, ignorees);
        // Aucun recouvrement : le début du fichier, première ligne.
        assert_eq!(
            d(&soldes_lus(1000, false), &[false; 4]),
            Some((Decimal::from(1000), 0))
        );
        // Deux lignes de tête déjà importées : 1000 + 100 − 30, troisième ligne.
        assert_eq!(
            d(&soldes_lus(1000, false), &[true, true, false, false]),
            Some((Decimal::from(1070), 2))
        );
        // Un doublon au milieu ne déplace pas le début.
        assert_eq!(
            d(&soldes_lus(1000, false), &[false, true, false, false]),
            Some((Decimal::from(1000), 0))
        );
        // Recouvrement total : aucune ligne nouvelle.
        assert_eq!(d(&soldes_lus(1000, false), &[true; 4]), None);
        // Fichier inverse : la tête chronologique est la fin du fichier (20 puis 50).
        assert_eq!(
            d(&soldes_lus(1000, true), &[false, false, true, true]),
            Some((Decimal::from(1070), 1))
        );
        // Dépassement de capacité : aucun solde.
        let grand = [Decimal::MAX, Decimal::ONE];
        assert_eq!(
            debut_des_lignes_nouvelles(&soldes_lus(1, false), &grand, &[true, false]),
            None
        );
    }

    /// Le sens retenu des soldes lus est rendu avec eux (ordre chronologique ou inverse).
    #[test]
    fn le_sens_du_fichier_accompagne_les_soldes() {
        let chrono = [mouvement_le(10, Some(10), 0), mouvement_le(5, Some(15), 1)];
        assert!(!controle(&chrono, None).unwrap().soldes.unwrap().inverse);
        let inverse = [mouvement_le(5, Some(15), 1), mouvement_le(10, Some(10), 0)];
        assert!(controle(&inverse, None).unwrap().soldes.unwrap().inverse);
    }

    fn controle(
        m: &[Mouvement],
        declares: Option<(i64, i64)>,
    ) -> Result<ControleSoldes, Option<usize>> {
        let refs: Vec<&Mouvement> = m.iter().collect();
        controler_soldes(
            &refs,
            declares.map(|(d, f)| (Decimal::from(d), Decimal::from(f))),
        )
    }

    fn soldes(
        m: &[Mouvement],
        declares: Option<(i64, i64)>,
    ) -> Result<Option<Soldes>, Option<usize>> {
        controle(m, declares).map(|c| c.soldes)
    }

    fn debut_fin(c: ControleSoldes) -> Option<(Decimal, Decimal)> {
        c.soldes.map(|s| (s.debut, s.fin))
    }

    /// Cas minimal trouvé par `proptest` : début 0, montants −155 puis 155, fichier inversé. Les
    /// deux ordres suivent les soldes lus (0 puis −155) et donnent des soldes différents (0 et 0
    /// en ordre inverse, −155 et −155 en ordre du fichier) : seules les dates tranchent.
    #[test]
    fn soldes_lus_ambigus_tranches_par_les_dates_jamais_devines() {
        let d = |x: i64| Decimal::from(x);
        // Dates égales : aucun solde retenu, avertissement.
        let memes = [mouvement(155, Some(0)), mouvement(-155, Some(-155))];
        assert_eq!(
            controle(&memes, None),
            Ok(ControleSoldes {
                soldes: None,
                ambigus: true
            })
        );
        // Dates décroissantes : fichier inverse (début 0, −155 puis 155, fin 0).
        let inverse = [
            mouvement_le(155, Some(0), 1),
            mouvement_le(-155, Some(-155), 0),
        ];
        let c = controle(&inverse, None).unwrap();
        assert_eq!((debut_fin(c), c.ambigus), (Some((d(0), d(0))), false));
        // Dates croissantes : fichier chronologique (début −155, 155 puis −155, fin −155).
        let chrono = [
            mouvement_le(155, Some(0), 0),
            mouvement_le(-155, Some(-155), 1),
        ];
        let c = controle(&chrono, None).unwrap();
        assert_eq!((debut_fin(c), c.ambigus), (Some((d(-155), d(-155))), false));
        // Dates non monotones : ambigu.
        let zigzag = [
            mouvement_le(155, Some(0), 1),
            mouvement_le(-155, Some(-155), 0),
            mouvement_le(155, Some(0), 2),
            mouvement_le(-155, Some(-155), 1),
        ];
        assert!(controle(&zigzag, None).unwrap().ambigus);
        // Soldes déclarés : retenus, plus d'ambiguïté.
        let c = controle(&memes, Some((0, 0))).unwrap();
        assert_eq!(
            (debut_fin(c), c.soldes.map(|s| s.source), c.ambigus),
            (Some((d(0), d(0))), Some("declares"), false)
        );
        assert_eq!(controle(&memes, Some((0, 1))), Err(None));
        // Les deux ordres suivent mais concordent : une ligne, nombre impair, montants nuls.
        let une = [mouvement(7, Some(7))];
        assert_eq!(debut_fin(controle(&une, None).unwrap()), Some((d(0), d(7))));
        let impair = [
            mouvement(5, Some(5)),
            mouvement(-5, Some(0)),
            mouvement(5, Some(5)),
        ];
        assert_eq!(
            debut_fin(controle(&impair, None).unwrap()),
            Some((d(0), d(5)))
        );
        let nuls = [mouvement(0, Some(3)), mouvement(0, Some(3))];
        assert_eq!(
            debut_fin(controle(&nuls, None).unwrap()),
            Some((d(3), d(3)))
        );
    }

    #[test]
    fn sens_des_dates_strict() {
        let j = |n: i64| date!(2026 - 01 - 02) + time::Duration::days(n);
        assert_eq!(sens_des_dates(&[j(0), j(0), j(1)]), Some(false));
        assert_eq!(sens_des_dates(&[j(2), j(1), j(1)]), Some(true));
        assert_eq!(sens_des_dates(&[j(0), j(0)]), None);
        assert_eq!(sens_des_dates(&[j(0)]), None);
        assert_eq!(sens_des_dates(&[]), None);
        assert_eq!(sens_des_dates(&[j(0), j(1), j(0)]), None);
    }

    #[test]
    fn soldes_lus_dans_les_deux_ordres() {
        let croissant = [
            mouvement(100, Some(100)),
            mouvement(-30, Some(70)),
            mouvement(5, Some(75)),
        ];
        let s = soldes(&croissant, None).unwrap().unwrap();
        assert_eq!(
            (s.debut, s.fin, s.source),
            (Decimal::ZERO, Decimal::from(75), "lus")
        );
        let inverse = [
            mouvement(5, Some(75)),
            mouvement(-30, Some(70)),
            mouvement(100, Some(100)),
        ];
        let s = soldes(&inverse, None).unwrap().unwrap();
        assert_eq!((s.debut, s.fin), (Decimal::ZERO, Decimal::from(75)));
        // Solde lu qui ne suit pas : ligne fautive (indice 2 dans les deux ordres).
        let faux = [
            mouvement(100, Some(100)),
            mouvement(-30, Some(70)),
            mouvement(5, Some(76)),
        ];
        assert_eq!(soldes(&faux, None), Err(Some(2)));
    }

    #[test]
    fn soldes_declares_bloquants_et_soldes_inconnus_sans_controle() {
        let m = [mouvement(100, None), mouvement(-30, None)];
        assert_eq!(soldes(&m, None), Ok(None));
        let s = soldes(&m, Some((10, 80))).unwrap().unwrap();
        assert_eq!(
            (s.debut, s.fin, s.source),
            (Decimal::from(10), Decimal::from(80), "declares")
        );
        assert_eq!(soldes(&m, Some((10, 81))), Err(None));
        // Solde partiel : aucun contrôle sur les soldes lus.
        let partiel = [mouvement(100, Some(100)), mouvement(-30, None)];
        assert_eq!(soldes(&partiel, None), Ok(None));
        // Échelles différentes, même valeur.
        let r: Vec<&Mouvement> = m.iter().collect();
        assert!(
            controler_soldes(&r, Some((Decimal::new(1000, 2), Decimal::new(800_000, 4)))).is_ok()
        );
    }

    #[test]
    fn decimal_strict_refuse_les_formes_libres() {
        assert_eq!(decimal_strict("-12.50"), Some(Decimal::new(-1250, 2)));
        assert_eq!(decimal_strict("0"), Some(Decimal::ZERO));
        for refuse in [
            "",
            "-",
            "1.",
            ".5",
            "1e3",
            "+1",
            "1,5",
            " 1",
            "123456789012345678901",
        ] {
            assert_eq!(decimal_strict(refuse), None, "{refuse}");
        }
    }

    fn existantes(e: &[EmpreinteRangee], rangs: &[usize]) -> HashMap<(Vec<u8>, i32), Uuid> {
        rangs
            .iter()
            .map(|&i| {
                (
                    (
                        e[i].empreinte.octets().to_vec(),
                        i32::try_from(e[i].rang).unwrap(),
                    ),
                    Uuid::new_v4(),
                )
            })
            .collect()
    }

    #[test]
    fn doublons_ignores_et_confirmation_au_rang_suivant() {
        // Deux paiements identiques le même jour, puis une autre opération.
        let m = [
            mouvement(10, None),
            mouvement(10, None),
            mouvement(-3, None),
        ];
        let e = empreintes_rangees("compte", &m);
        assert_eq!(
            (e[0].empreinte, e[0].rang, e[1].rang),
            (e[1].empreinte, 1, 2)
        );
        // Déjà importée : la première occurrence seulement.
        let deja = existantes(&e, &[0]);
        let id = deja.values().next().copied().unwrap();
        let sorts = partager(&e, &deja, &BTreeSet::new()).unwrap();
        assert_eq!(
            sorts,
            [Sort::Ignoree(id), Sort::Nouvelle(2), Sort::Nouvelle(1)]
        );
        // Confirmée distincte : rang suivant le plus grand du fichier (2), donc 3.
        let sorts = partager(&e, &deja, &BTreeSet::from([0])).unwrap();
        assert_eq!(sorts[0], Sort::Confirmee(id, 3));
        // Confirmer une ligne qui n'est pas un doublon : refusé.
        assert_eq!(partager(&e, &deja, &BTreeSet::from([2])), Err(2));
    }

    proptest! {
        /// Importer deux fois n'ajoute rien (plan C3, F11.5) : après un import, toutes les lignes
        /// du même fichier sont des doublons ; avec confirmations, chaque rang reste unique.
        #[test]
        fn importer_deux_fois_n_ajoute_rien(
            montants in proptest::collection::vec(-5i64..5, 1..40),
            confirmes in proptest::collection::btree_set(0usize..40, 0..5),
        ) {
            let m: Vec<Mouvement> = montants.iter().map(|&x| mouvement(x, None)).collect();
            let e = empreintes_rangees("compte", &m);
            let premier = partager(&e, &HashMap::new(), &BTreeSet::new()).unwrap();
            let mut base: HashMap<(Vec<u8>, i32), Uuid> = HashMap::new();
            for (x, s) in e.iter().zip(&premier) {
                let Sort::Nouvelle(r) = s else { panic!("première fois : tout est nouveau") };
                base.insert((x.empreinte.octets().to_vec(), *r), Uuid::new_v4());
            }
            let second = partager(&e, &base, &BTreeSet::new()).unwrap();
            prop_assert!(second.iter().all(|s| matches!(s, Sort::Ignoree(_))));
            let confirmes: BTreeSet<usize> = confirmes.into_iter().filter(|&i| i < e.len()).collect();
            let troisieme = partager(&e, &base, &confirmes).unwrap();
            for (x, s) in e.iter().zip(&troisieme) {
                if let Sort::Confirmee(_, r) = s {
                    prop_assert!(base.insert((x.empreinte.octets().to_vec(), *r), Uuid::new_v4()).is_none());
                }
            }
        }

        /// Soldes lus cohérents, fichier dans l'ordre chronologique puis inverse : les soldes
        /// retenus sont toujours les vrais (début, Σ, fin), jamais devinés ; ils ne manquent
        /// (`ambigus`) que si les dates sont égales ou en zigzag et les montants alternés m, −m…
        /// en nombre pair. Montants nuls, retours au même solde, une ligne, dates égales ou en
        /// zigzag, soldes absents sur certaines lignes compris.
        #[test]
        fn soldes_lus_coherents(
            debut in -1000i64..1000,
            lignes in proptest::collection::vec((0u8..4, -500i64..500, 0i64..2), 1..30),
            alternes in proptest::option::of((1usize..8, -500i64..500)),
            dates in 0u8..3,
            absents in proptest::collection::btree_set(0usize..30, 0..3),
        ) {
            // Montant : nouveau, nul, ou opposé du précédent (retour au même solde).
            let mut montants: Vec<i64> = Vec::new();
            for &(genre, x, _) in &lignes {
                let precedent = montants.last().copied().unwrap_or(x);
                montants.push(match genre { 0 => 0, 1 => -precedent, _ => x });
            }
            // Ou une suite alternée m, −m… (le cas ambigu quand sa longueur est paire).
            if let Some((k, x)) = alternes {
                montants = (0..k).map(|i| if i.is_multiple_of(2) { x } else { -x }).collect();
            }
            // Dates : croissantes (pas de 0 ou 1 jour), toutes égales, ou en zigzag.
            let mut jour = 0;
            let mut solde = debut;
            let mut m = Vec::new();
            for (i, x) in montants.iter().enumerate() {
                let le = match dates {
                    0 => { jour += lignes.get(i).map_or(1, |l| l.2); jour }
                    1 => 0,
                    _ => i64::from(i % 2 == 1) * 2 - i64::from(i % 4 == 3) * 3,
                };
                solde += x;
                m.push(mouvement_le(*x, Some(solde), le));
            }
            let attendu = Some((Decimal::from(debut), Decimal::from(solde)));
            let alterne = montants.len().is_multiple_of(2)
                && montants.windows(2).all(|p| p[1] == -p[0])
                && montants[0] != 0;
            let jours: Vec<time::Date> = m.iter().map(|x| x.date).collect();
            let sens_indetermine = sens_des_dates(&jours).is_none();
            // Un solde absent sur une ligne : soldes inconnus, ni contrôle ni avertissement.
            let mut partiel = m.clone();
            for &i in &absents {
                if let Some(x) = partiel.get_mut(i) {
                    x.solde = None;
                }
            }
            if absents.iter().any(|&i| i < partiel.len()) {
                prop_assert_eq!(controle(&partiel, None), Ok(ControleSoldes { soldes: None, ambigus: false }));
            }
            for ordre in ["chronologique", "inverse"] {
                if ordre == "inverse" {
                    m.reverse();
                }
                let c = controle(&m, None).unwrap();
                prop_assert_eq!(c.ambigus, alterne && sens_indetermine, "{}", ordre);
                if c.ambigus {
                    prop_assert_eq!(c.soldes, None);
                } else {
                    prop_assert_eq!(debut_fin(c), attendu, "{}", ordre);
                    prop_assert_eq!(c.soldes.map(|s| s.source), Some("lus"));
                }
            }
        }
    }

    #[test]
    fn statut_d_une_ligne() {
        let mut l = LigneLue {
            id: Uuid::nil(),
            import_id: Uuid::nil(),
            compte_tresorerie_id: Uuid::nil(),
            ligne: 2,
            date: date!(2026 - 01 - 02),
            date_valeur: None,
            libelle: String::new(),
            reference: None,
            montant: "1".into(),
            solde: None,
            devise: None,
            identifiant_transaction: None,
            alertes: String::new(),
            empreinte: vec![0; 32],
            rang: 1,
            confirmee: false,
            brouillon: None,
            nature: None,
            etat: None,
            a_justifier: false,
            montant_a_justifier: None,
        };
        assert_eq!(statut(&l), "a_proposer");
        l.brouillon = Some(Uuid::nil());
        l.nature = Some("regle".into());
        l.etat = Some("brouillon".into());
        assert_eq!(statut(&l), "proposee");
        l.etat = Some("validee".into());
        assert_eq!(statut(&l), "comptabilisee");
        // Une attente validée dont le résiduel de lettrage est nul est comptabilisée ; « à
        // justifier » vient du prédicat SQL.
        l.nature = Some("attente".into());
        assert_eq!(statut(&l), "comptabilisee");
        l.a_justifier = true;
        assert_eq!(statut(&l), "a_justifier");
        l.a_justifier = false;
        l.etat = Some("abandonnee".into());
        assert_eq!(statut(&l), "a_proposer");
        assert_eq!(
            alertes("libelle:libelle_formule,reference:caractere_bidirectionnel").len(),
            2
        );
        assert!(alertes("").is_empty());
    }
}
