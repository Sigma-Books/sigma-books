//! Tiers : fiche, identifiants, contacts, adresses, coordonnées bancaires, archivage (L3-15, PR 7a
//! de `docs/lots/L3.md`) ; fusion par lien, rupture de fusion, anonymisation sous délai (L3-16,
//! PR 7b) ; ADR 0031.
//!
//! Persistance : [`crate::base::tiers`]. Les routes de tiers de L2 (`referentiel` : liste,
//! création, modification) sont reprises ici, aux mêmes chemins, sous les actions Cedar de L3.
//!
//! # Fiche
//! - **En-tête** : nom ; type et compte collectif **modifiables, même après le premier
//!   mouvement** (ADR 0031 point 1, amendements du 2026-11-27 et du 2026-11-28 : Tryton et Odoo
//!   laissent changer le compte du tiers, qui ne vaut que pour les écritures futures ; chaque
//!   ligne porte son compte et aucune n'est touchée ; contrôle croisé du référentiel comme à la
//!   création) ;
//!   code auxiliaire unique dans le dossier et immuable (tiré d'office s'il n'est pas fourni),
//!   devise par défaut, indicateurs `assujetti_tva` et `soumis_retenue` sans effet comptable,
//!   condition de règlement par défaut (`condition_reglement`, PR 8 ; ADR 0033) : une condition
//!   du dossier, sinon 404.
//! - **Identifiants légaux** : types du pack du pays **du dossier** (ADR 0027 ; aucune règle de
//!   pays dans le code), au plus un par type, valeur libre bornée : aucun format n'est sourcé, donc
//!   aucun avertissement de forme (ADR 0031 point 2).
//! - **Adresses, contacts** : facultatifs, textes bornés sans caractère de contrôle ni de format
//!   (F11.8). Forme du courriel : **avertissement** (Tryton refuse, non repris).
//! - **Coordonnées bancaires** : type du pack (RIB, IBAN, portefeuille, autre), aucune règle de
//!   forme ; lues par une route à part, refusée à l'auditeur (`ConsulterCoordonneesBancairesTiers`,
//!   VP17) ; toute modification alerte les administrateurs (F1.26).
//! - **Doublons** d'identifiant (même type, même valeur) ou de numéro bancaire chez un autre tiers
//!   du dossier : **signalés** (`avertissements`), jamais refusés (Tryton
//!   `party/party.py:1061-1078`, Odoo `res_partner_bank.py:68-92`). Nom en double : toléré.
//! - **Archivage** libre, motif **facultatif** (ADR 0031 point 5, amendement du 2026-11-28 :
//!   aucun moteur n'en demande ; l'archivage est journalisé) ; désarchivage possible (contrôle
//!   croisé du référentiel : le compte collectif doit rester utilisable). Aucune suppression. Un
//!   tiers archivé reste saisissable au brouillard, avec un avertissement (`tiers_archive`).
//!
//! # Liste
//! Triée par (nom, identifiant), paginée par curseur ; filtres facultatifs de recherche (`q` :
//! sous-chaîne sans casse du **code ou du nom** seulement, requête paramétrée, longueur bornée),
//! d'état (`actif`) et de type (`type`). La fiche dit la fusion non rompue dont le tiers est la
//! source, les sources des fusions vers lui et les étapes d'anonymisation faites.
//!
//! # Fusion par lien (ADR 0031 point 6, plan D1)
//! `POST …/tiers/{source}/fusion` `{cible, motif}` : la fusion est un **lien en ajout seul**
//! (`tiers_fusion`) ; la source est archivée ; **aucune ligne d'écriture n'est réécrite** (le
//! tiers est dans le contenu haché, règle absolue 5 ; Tryton réécrit `account.move.line.party`,
//! Odoo contourne l'audit, Dolibarr supprime la source : écart nécessaire). Conditions : tiers
//! distincts, profondeur 1 (409 `fusion_chainee` : la cible est source, ou la source est déjà
//! source ou cible d'une fusion non rompue). **Aucune** condition de type ni de compte collectif
//! (ADR 0031 point 6, amendement du 2026-11-28 : Tryton `party/party.py:1191-1274` n'en pose
//! aucune ; un client et un fournisseur en double se fusionnent) : comme Tryton
//! (`check_similarity`, `party/party.py:1191-1216`), seulement des **avertissements** non
//! bloquants si les noms ou les identifiants légaux diffèrent, que `GET …/fusion/apercu?cible=`
//! rend **avant** l'action, sans effet (comme Tryton, qui les présente avant de remplacer).
//! `…/fusion/rupture` `{motif}` défait la fusion non rompue de la
//! source par une ligne de rupture (aucune : 409 `aucun_changement` ; un lettrage non rompu lie
//! des lignes de la source à des lignes de la cible : 409 `fusion_non_rompable`). Les lettrages,
//! l'échéancier et les éditions lisent le tiers **résolu** ([`crate::base::tiers::resoudre`],
//! `base::lettrage::tiers_resolus` et `tiers_rattaches`, vue `tiers_resolu`).
//!
//! # Anonymisation en deux étapes (ADR 0031 point 7, amendement du 2026-11-28)
//! `POST …/tiers/{tiers}/anonymisation` `{etape}` porte sur le tiers et les sources de ses
//! fusions non rompues (Tryton `party/party.py:1326-1334`). Conditions des deux étapes (Tryton
//! `Erase`) : tous **archivés** (409 `tiers_non_archive` ; `:1380-1383`), solde nul sur chaque
//! compte (409 `tiers_solde_non_nul` ; `account/party.py:364-370`), aucune échéance saisie encore
//! ouverte (409 `tiers_echeance_ouverte` ; `account_invoice/party.py:80-97`,
//! `account_payment/party.py:208-222`), aucun brouillon qui les cite (409
//! `tiers_brouillon_en_cours` ; factures en brouillon de Tryton, écritures brouillon d'Odoo
//! `account/models/partner.py:796-806`).
//! - `contact` (« effacement des données de contact »), disponible tout de suite : adresses,
//!   moyens de contact, coordonnées bancaires supprimés, motif d'archivage remplacé (VP17) ; le
//!   nom et les identifiants légaux restent (ils figurent sur les pièces justificatives conservées
//!   dix ans, AUDCIF art. 24).
//! - `complete` (« anonymisation complète ») : en plus, nom remplacé par une mention fixe,
//!   identifiants légaux supprimés et motifs des fusions et ruptures qui le citent mis à `NULL`
//!   (VP17, choix Sigma), seulement si la dernière écriture validée précède la date du
//!   jour du dossier d'au moins la rétention du pack de son pays à cette date, relevée par le
//!   réglage d'instance (409 `anonymisation_delai_non_ecoule` ; ADR 0030 §5).
//!
//! La ligne du tiers, son code, son type et son compte collectif restent toujours ; aucune
//! écriture n'est touchée. Chaque étape est irréversible et inscrite une fois
//! (`tiers_anonymisation`) ; déjà faite : 409 `aucun_changement`.
//!
//! Fusion, rupture et anonymisation : **administrateur** et session **fraîche** (Cedar
//! `l3-c6-fusion-anonymisation-tiers` et `invariant-reauthentification`) ; le rôle est relu en
//! base.
//!
//! Une liste fournie (`identifiants`, `adresses`, `contacts`, `comptes`) **remplace** la liste
//! entière : une ligne citée par son `id` est conservée (modifiée si elle change), une ligne sans
//! `id` est ajoutée, une ligne existante absente est retirée. Une liste absente est conservée.
//!
//! # Audit sans valeur personnelle (ADR 0031 point 8)
//! Chaque changement est une trace au dossier : identifiant du tiers ou de la ligne, opération,
//! **noms** des champs modifiés, type d'identifiant, type et compte collectif du tiers ; jamais
//! un nom, une adresse, un numéro, ni le motif d'archivage (texte libre).
//!
//! # Défense en profondeur (ADR 0011)
//! Même si Cedar se trompait : le dossier du chemin est relu **visible** par l'utilisateur, le
//! rôle de l'appartenance active est relu en base, et le tiers est cherché dans le seul dossier du
//! contexte (celui d'un autre dossier est absent : 404).

use std::collections::{BTreeMap, BTreeSet};

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::{NumeroCompte, TexteCourt};
use serde::{Deserialize, Deserializer, Serialize};
use syscohada::PackPays;
use uuid::Uuid;

use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::base::referentiel::TypeTiers;
use crate::base::taches::{SujetNotification, notifier};
use crate::base::tiers::{
    self, Adresse, CompteBancaire, Contact, EnteteTiers, ErreurTiers, EtapeAnonymisation,
    FicheTiers, NouveauTiers, Operation,
};
use crate::contexte_dossier::{
    IDENTIFIANTS_MAX, VALEUR_IDENTIFIANT_MAX, a_un_caractere_interdit, texte_borne,
};
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit, MotifValidation};
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Tiers du dossier, paginés.
    Lister,
    /// Créer un tiers.
    Creer,
    /// Fiche d'un tiers, sans ses coordonnées bancaires.
    Lire,
    /// Modifier la fiche d'un tiers (en-tête, identifiants, adresses, contacts).
    Modifier,
    /// Archiver un tiers, avec un motif facultatif.
    Archiver,
    /// Désarchiver un tiers.
    Desarchiver,
    /// Coordonnées bancaires d'un tiers (auditeur exclu).
    LireComptesBancaires,
    /// Remplacer les coordonnées bancaires d'un tiers (alerte aux administrateurs).
    ModifierComptesBancaires,
    /// Fusionner un tiers (source, dans le chemin) dans un autre (cible), par lien.
    Fusionner,
    /// Rompre la fusion non rompue dont le tiers du chemin est la source.
    RompreFusion,
    /// Anonymiser un tiers (et les sources de ses fusions) sous délai de rétention.
    Anonymiser,
    /// Aperçu d'une fusion, sans effet : les avertissements qu'elle rendrait.
    ApercevoirFusion,
}

/// Tranche du module.
pub const MODULE: Module = Module {
    nom: "tiers",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, action: Action, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(action),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Tiers(cas),
    }
}

/// Routes du module (actions de `crates/authz/politiques/roles/tiers.cedar`).
pub const ROUTES: &[Route] = &[
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers",
        Action::ConsulterTiers,
        Cas::Lister,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers",
        Action::CreerTiers,
        Cas::Creer,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}",
        Action::ConsulterTiers,
        Cas::Lire,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/modification",
        Action::ModifierTiers,
        Cas::Modifier,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/archivage",
        Action::ArchiverTiers,
        Cas::Archiver,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/desarchivage",
        Action::ArchiverTiers,
        Cas::Desarchiver,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/comptes-bancaires",
        Action::ConsulterCoordonneesBancairesTiers,
        Cas::LireComptesBancaires,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/comptes-bancaires",
        Action::ModifierTiers,
        Cas::ModifierComptesBancaires,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/fusion",
        Action::FusionnerTiers,
        Cas::Fusionner,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/fusion/rupture",
        Action::RompreFusionTiers,
        Cas::RompreFusion,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/anonymisation",
        Action::AnonymiserTiers,
        Cas::Anonymiser,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/tiers/{tiers}/fusion/apercu",
        Action::ApercevoirFusionTiers,
        Cas::ApercevoirFusion,
    ),
];

// --- Bornes ----------------------------------------------------------------------------------

/// Taille d'une page de tiers par défaut.
const PAGE_PAR_DEFAUT: usize = 50;
/// Taille maximale d'une page de tiers.
const PAGE_MAX: usize = 200;
/// Longueur maximale du code auxiliaire (ADR 0031 point 1).
const CODE_MAX: usize = 20;
/// Bornes de taille de la fiche (limites de sécurité contre un corps démesuré, F2.16) : au plus
/// tant d'adresses, de contacts et de coordonnées bancaires par tiers. Les identifiants légaux
/// suivent la borne du dossier ([`IDENTIFIANTS_MAX`], un par type).
const ADRESSES_MAX: usize = 20;
const CONTACTS_MAX: usize = 50;
const COMPTES_MAX: usize = 20;
/// Longueurs maximales des champs (celles des contraintes des migrations `0500` à `0504`).
const NOM_MAX: usize = 200;
const MOTIF_MAX: usize = 200;
const LIBELLE_MAX: usize = 100;
const RUE_MAX: usize = 200;
const CODE_POSTAL_MAX: usize = 20;
const VILLE_MAX: usize = 100;
const VALEUR_CONTACT_MAX: usize = 200;
const NUMERO_MAX: usize = 64;
const ETABLISSEMENT_MAX: usize = 200;
/// Types de moyens de contact (Tryton `party/contact_mechanism.py`, `_TYPES`).
const TYPES_CONTACT: [&str; 6] = [
    "telephone",
    "mobile",
    "fax",
    "courriel",
    "site_web",
    "autre",
];

/// Rôles qui lisent la fiche (Cedar `l3-c6-consulter-tiers`).
const ROLES_LECTURE: &[Role] = &[
    Role::Administrateur,
    Role::Valideur,
    Role::Collaborateur,
    Role::Auditeur,
];
/// Rôles qui créent un tiers, tiennent la fiche, coordonnées bancaires comprises, et les lisent
/// (Cedar `l3-c6-tenir-fiche-tiers-et-echeances`, `l3-c6-consulter-coordonnees-bancaires-tiers`).
const ROLES_SAISIE: &[Role] = &[Role::Administrateur, Role::Valideur, Role::Collaborateur];
/// Rôle qui fusionne, rompt une fusion et anonymise (Cedar `l3-c6-fusion-anonymisation-tiers`).
const ROLES_ADMINISTRATION: &[Role] = &[Role::Administrateur];
/// Essais de verrouillage de l'ensemble « tiers et sources » de l'anonymisation : une fusion
/// concurrente qui change l'ensemble entre la lecture et les verrous fait recommencer.
const ESSAIS_VERROU: usize = 3;

// --- Vues ------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueEntete {
    id: String,
    code: String,
    nom: String,
    #[serde(rename = "type")]
    genre: &'static str,
    compte_collectif: String,
    actif: bool,
    devise: Option<String>,
    assujetti_tva: bool,
    soumis_retenue: bool,
    /// Condition de règlement par défaut de saisie (ADR 0033).
    condition_reglement: Option<String>,
}

#[derive(Debug, Serialize)]
struct ListeTiers {
    tiers: Vec<VueEntete>,
    /// Identifiant du dernier tiers de la page, à passer en `apres` ; absent en fin de liste.
    suite: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueIdentifiant {
    id: String,
    #[serde(rename = "type")]
    genre: String,
    valeur: String,
}

#[derive(Debug, Serialize)]
struct VueAdresse {
    id: String,
    libelle: Option<String>,
    rue: Option<String>,
    code_postal: Option<String>,
    ville: Option<String>,
    region: Option<String>,
    pays: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueContact {
    id: String,
    #[serde(rename = "type")]
    genre: String,
    valeur: String,
    nom: Option<String>,
}

#[derive(Debug, Serialize)]
struct VueCompteBancaire {
    id: String,
    #[serde(rename = "type")]
    genre: String,
    numero: String,
    etablissement: Option<String>,
    devise: Option<String>,
}

/// Avertissement non bloquant : doublon (identifiant, numéro bancaire) ou forme d'un courriel.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct Avertissement {
    code: &'static str,
    /// Type d'identifiant en double.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
    /// Ligne concernée (contact, coordonnée bancaire).
    #[serde(skip_serializing_if = "Option::is_none")]
    ligne: Option<String>,
    /// Autres tiers du dossier qui portent la même valeur.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tiers: Vec<String>,
}

/// Fusion non rompue dont le tiers est la source.
#[derive(Debug, Serialize)]
struct VueFusionActive {
    /// Identifiant de la fusion.
    id: String,
    /// Tiers cible (tiers résolu des lignes de la source).
    cible: String,
}

#[derive(Debug, Serialize)]
struct VueFiche {
    #[serde(flatten)]
    entete: VueEntete,
    motif_archivage: Option<String>,
    archive_le: Option<String>,
    identifiants: Vec<VueIdentifiant>,
    adresses: Vec<VueAdresse>,
    contacts: Vec<VueContact>,
    avertissements: Vec<Avertissement>,
    /// Fusion non rompue dont ce tiers est la **source** (Tryton `replaced_by`,
    /// `party/party.py:76-78`, montré sur la fiche `party/view/party_form.xml:15-16`) ; `null`
    /// sinon. Seule une telle fusion se rompt (`…/fusion/rupture`).
    fusion: Option<VueFusionActive>,
    /// Sources des fusions non rompues dont ce tiers est la **cible**, triées.
    sources_fusion: Vec<String>,
    /// Étapes d'anonymisation déjà faites (`contact`, `complete`), dans cet ordre (ADR 0031
    /// point 7) : chacune est irréversible et ne se refait pas.
    anonymisation: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct VueComptesBancaires {
    /// Identifiant du tiers.
    id: String,
    comptes: Vec<VueCompteBancaire>,
    avertissements: Vec<Avertissement>,
}

fn vue_entete(e: &EnteteTiers) -> VueEntete {
    VueEntete {
        id: e.id.to_string(),
        code: e.code.clone(),
        nom: e.nom.clone(),
        genre: e.genre.nom(),
        compte_collectif: e.compte_collectif.clone(),
        actif: e.actif,
        devise: e.devise.clone(),
        assujetti_tva: e.assujetti_tva,
        soumis_retenue: e.soumis_retenue,
        condition_reglement: e.condition_reglement.map(|c| c.to_string()),
    }
}

/// Forme d'un courriel, pour un **avertissement** seulement : une seule `@`, une partie locale,
/// un domaine qui contient un point et ne commence ni ne finit par lui, aucun blanc.
fn courriel_bien_forme(valeur: &str) -> bool {
    let mut parties = valeur.split('@');
    let (Some(local), Some(domaine), None) = (parties.next(), parties.next(), parties.next())
    else {
        return false;
    };
    !local.is_empty()
        && domaine.contains('.')
        && !domaine.starts_with('.')
        && !domaine.ends_with('.')
        && !valeur.chars().any(char::is_whitespace)
}

/// État de la fiche hors de ses lignes : fusions non rompues et étapes d'anonymisation faites.
#[derive(Debug, Default)]
struct EtatFiche {
    fusions: Vec<tiers::FusionActive>,
    etapes: Vec<EtapeAnonymisation>,
}

fn vue_fiche(fiche: &FicheTiers, doublons: Vec<(String, Vec<Uuid>)>, etat: &EtatFiche) -> VueFiche {
    let id = fiche.entete.id;
    let fusion = etat
        .fusions
        .iter()
        .find(|f| f.source == id)
        .map(|f| VueFusionActive {
            id: f.id.to_string(),
            cible: f.cible.to_string(),
        });
    let mut sources_fusion: Vec<Uuid> = etat
        .fusions
        .iter()
        .filter(|f| f.cible == id)
        .map(|f| f.source)
        .collect();
    sources_fusion.sort_unstable();
    let mut etapes = etat.etapes.clone();
    etapes.sort_unstable();
    etapes.dedup();
    let mut avertissements: Vec<Avertissement> = doublons
        .into_iter()
        .map(|(genre, autres)| Avertissement {
            code: "identifiant_doublon",
            genre: Some(genre),
            ligne: None,
            tiers: autres.iter().map(Uuid::to_string).collect(),
        })
        .collect();
    avertissements.extend(
        fiche
            .contacts
            .iter()
            .filter(|(_, c)| c.type_contact == "courriel" && !courriel_bien_forme(&c.valeur))
            .map(|(id, _)| Avertissement {
                code: "courriel_forme",
                genre: None,
                ligne: Some(id.to_string()),
                tiers: Vec::new(),
            }),
    );
    VueFiche {
        entete: vue_entete(&fiche.entete),
        motif_archivage: fiche.entete.motif_archivage.clone(),
        archive_le: fiche.entete.archive_le.map(crate::pieces::interne::instant),
        identifiants: fiche
            .identifiants
            .iter()
            .map(|i| VueIdentifiant {
                id: i.id.to_string(),
                genre: i.type_identifiant.clone(),
                valeur: i.valeur.clone(),
            })
            .collect(),
        adresses: fiche
            .adresses
            .iter()
            .map(|(id, a)| VueAdresse {
                id: id.to_string(),
                libelle: a.libelle.clone(),
                rue: a.rue.clone(),
                code_postal: a.code_postal.clone(),
                ville: a.ville.clone(),
                region: a.region.clone(),
                pays: a.pays.clone(),
            })
            .collect(),
        contacts: fiche
            .contacts
            .iter()
            .map(|(id, c)| VueContact {
                id: id.to_string(),
                genre: c.type_contact.clone(),
                valeur: c.valeur.clone(),
                nom: c.nom.clone(),
            })
            .collect(),
        avertissements,
        fusion,
        sources_fusion: sources_fusion.iter().map(Uuid::to_string).collect(),
        anonymisation: etapes.into_iter().map(EtapeAnonymisation::nom).collect(),
    }
}

// --- Corps -----------------------------------------------------------------------------------

/// Champ texte d'une modification : absent (conservé), `null` (effacé) ou une valeur.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum ChampTexte {
    #[default]
    Absent,
    Efface,
    Valeur(String),
}

impl<'de> Deserialize<'de> for ChampTexte {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<String>::deserialize(d)? {
            None => Self::Efface,
            Some(v) => Self::Valeur(v),
        })
    }
}

/// Corps de la création : `nom`, `type`, `compte_collectif` obligatoires (comme en L2) ; `code`,
/// `devise`, `assujetti_tva`, `soumis_retenue` facultatifs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsCreation {
    nom: String,
    #[serde(rename = "type")]
    genre: String,
    compte_collectif: String,
    code: Option<String>,
    devise: Option<String>,
    #[serde(default)]
    assujetti_tva: bool,
    #[serde(default)]
    soumis_retenue: bool,
    condition_reglement: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsIdentifiant {
    #[serde(rename = "type")]
    genre: String,
    valeur: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsAdresse {
    id: Option<String>,
    libelle: Option<String>,
    rue: Option<String>,
    code_postal: Option<String>,
    ville: Option<String>,
    region: Option<String>,
    pays: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsContact {
    id: Option<String>,
    #[serde(rename = "type")]
    genre: String,
    valeur: String,
    nom: Option<String>,
}

/// Corps de la modification : chaque champ absent est conservé ; `"devise": null` l'efface ;
/// une liste présente remplace la liste entière.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsModification {
    nom: Option<String>,
    /// Type et compte collectif : modifiables tant qu'aucune ligne ne cite le tiers (ADR 0031
    /// point 1, amendement du 2026-11-27).
    #[serde(rename = "type")]
    genre: Option<String>,
    compte_collectif: Option<String>,
    #[serde(default)]
    devise: ChampTexte,
    assujetti_tva: Option<bool>,
    soumis_retenue: Option<bool>,
    /// Condition de règlement par défaut : `null` l'efface.
    #[serde(default)]
    condition_reglement: ChampTexte,
    identifiants: Option<Vec<CorpsIdentifiant>>,
    adresses: Option<Vec<CorpsAdresse>>,
    contacts: Option<Vec<CorpsContact>>,
}

impl CorpsModification {
    fn est_vide(&self) -> bool {
        self.nom.is_none()
            && self.genre.is_none()
            && self.compte_collectif.is_none()
            && self.devise == ChampTexte::Absent
            && self.assujetti_tva.is_none()
            && self.soumis_retenue.is_none()
            && self.condition_reglement == ChampTexte::Absent
            && self.identifiants.is_none()
            && self.adresses.is_none()
            && self.contacts.is_none()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsArchivage {
    /// Facultatif (ADR 0031 point 5, amendement du 2026-11-28).
    motif: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsVide {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsFusion {
    cible: String,
    motif: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRupture {
    motif: String,
}

/// Corps de l'anonymisation : l'étape, `contact` ou `complete` (ADR 0031 point 7, amendement du
/// 2026-11-28) ; aucun passage en force.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsAnonymisation {
    etape: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsCompteBancaire {
    id: Option<String>,
    #[serde(rename = "type")]
    genre: String,
    numero: String,
    etablissement: Option<String>,
    devise: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsComptesBancaires {
    comptes: Vec<CorpsCompteBancaire>,
}

fn corps<T: serde::de::DeserializeOwned>(octets: &[u8]) -> Result<T, ErreurApi> {
    Json::<T>::from_bytes(octets)
        .map(|Json(t)| t)
        .map_err(|_| ErreurApi::RequeteInvalide)
}

// --- Contrôles de forme (purs) ---------------------------------------------------------------

fn invalide() -> ErreurApi {
    ErreurApi::Validation {
        motif: MotifValidation::TiersValeurInvalide,
        ligne: None,
    }
}

fn limite(motif: MotifValidation) -> ErreurApi {
    ErreurApi::Validation { motif, ligne: None }
}

/// Texte borné, non vide, sans caractère de contrôle ni de format Unicode (catégorie `Cf` : F11.8 ;
/// 422 `tiers_caractere_invalide`, qui ne cite jamais le caractère).
fn texte(valeur: &str, max: usize) -> Result<String, ErreurApi> {
    if a_un_caractere_interdit(valeur) {
        return Err(limite(MotifValidation::TiersCaractereInvalide));
    }
    if texte_borne(valeur, max) {
        Ok(valeur.to_owned())
    } else {
        Err(invalide())
    }
}

fn texte_facultatif(valeur: Option<&str>, max: usize) -> Result<Option<String>, ErreurApi> {
    valeur.map(|v| texte(v, max)).transpose()
}

/// Nom d'un tiers : la grammaire de `TexteCourt` (L2), plus le refus des caractères de format
/// bidirectionnels (F11.8).
fn nom(valeur: &str) -> Result<TexteCourt, ErreurApi> {
    texte(valeur, NOM_MAX)?;
    TexteCourt::parse(valeur).map_err(|_| invalide())
}

/// Code auxiliaire : alphabet `A-Z 0-9 . _ -`, 1 à 20 caractères (ADR 0031 point 1).
fn code(valeur: &str) -> Result<String, ErreurApi> {
    let forme = (1..=CODE_MAX).contains(&valeur.len())
        && valeur
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"._-".contains(&b));
    if forme {
        Ok(valeur.to_owned())
    } else {
        Err(invalide())
    }
}

/// Devise : forme ISO 4217 (trois lettres majuscules). Un tiers étranger peut avoir une devise
/// hors du pack des devises de tenue.
fn devise(valeur: &str) -> Result<String, ErreurApi> {
    if valeur.len() == 3 && valeur.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(valeur.to_owned())
    } else {
        Err(invalide())
    }
}

/// Pays d'une adresse : forme ISO 3166-1 alpha-2 (un tiers peut être hors de l'OHADA).
fn pays(valeur: &str) -> Result<String, ErreurApi> {
    if valeur.len() == 2 && valeur.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(valeur.to_owned())
    } else {
        Err(invalide())
    }
}

/// Condition de règlement citée : un UUID (sinon 400) d'une condition **du dossier du contexte**
/// (sinon 404 : celle d'un autre dossier est absente).
async fn condition_citee(tx: &mut TransactionTenant, valeur: &str) -> Result<Uuid, ErreurApi> {
    let id = Uuid::try_parse(valeur).map_err(|_| ErreurApi::RequeteInvalide)?;
    if crate::base::echeancier::condition_existe(tx, id).await? {
        Ok(id)
    } else {
        Err(ErreurApi::Introuvable)
    }
}

/// Identifiant d'une ligne citée dans une liste : UUID, sinon 400.
fn id_ligne(valeur: Option<&str>) -> Result<Option<Uuid>, ErreurApi> {
    valeur
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()
}

/// Identifiants légaux demandés : types du pack du pays du dossier (ADR 0027), un par type, au
/// plus [`IDENTIFIANTS_MAX`], valeur de 1 à [`VALEUR_IDENTIFIANT_MAX`] caractères.
fn identifiants(
    pack: &PackPays,
    pays_du_dossier: &str,
    demandes: &[CorpsIdentifiant],
) -> Result<BTreeMap<String, String>, ErreurApi> {
    let inconnu = ErreurApi::Validation {
        motif: MotifValidation::TiersIdentifiantTypeInconnu,
        ligne: None,
    };
    let pays = pack
        .pays_par_code(pays_du_dossier)
        .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
    if demandes.len() > IDENTIFIANTS_MAX {
        return Err(limite(MotifValidation::TiersTropDIdentifiants));
    }
    let mut lus = BTreeMap::new();
    for d in demandes {
        if pays.type_identifiant(&d.genre).is_none() {
            return Err(inconnu);
        }
        let valeur = texte(&d.valeur, VALEUR_IDENTIFIANT_MAX)?;
        if lus.insert(d.genre.clone(), valeur).is_some() {
            return Err(inconnu);
        }
    }
    Ok(lus)
}

fn adresse(c: &CorpsAdresse) -> Result<(Option<Uuid>, Adresse), ErreurApi> {
    Ok((
        id_ligne(c.id.as_deref())?,
        Adresse {
            libelle: texte_facultatif(c.libelle.as_deref(), LIBELLE_MAX)?,
            rue: texte_facultatif(c.rue.as_deref(), RUE_MAX)?,
            code_postal: texte_facultatif(c.code_postal.as_deref(), CODE_POSTAL_MAX)?,
            ville: texte_facultatif(c.ville.as_deref(), VILLE_MAX)?,
            region: texte_facultatif(c.region.as_deref(), VILLE_MAX)?,
            pays: c.pays.as_deref().map(pays).transpose()?,
        },
    ))
}

fn contact(c: &CorpsContact) -> Result<(Option<Uuid>, Contact), ErreurApi> {
    if !TYPES_CONTACT.contains(&c.genre.as_str()) {
        return Err(invalide());
    }
    Ok((
        id_ligne(c.id.as_deref())?,
        Contact {
            type_contact: c.genre.clone(),
            valeur: texte(&c.valeur, VALEUR_CONTACT_MAX)?,
            nom: texte_facultatif(c.nom.as_deref(), NOM_MAX)?,
        },
    ))
}

fn compte_bancaire(
    pack: &PackPays,
    c: &CorpsCompteBancaire,
) -> Result<(Option<Uuid>, CompteBancaire), ErreurApi> {
    if pack.type_identifiant_bancaire(&c.genre).is_none() {
        return Err(ErreurApi::Validation {
            motif: MotifValidation::TiersCompteBancaireTypeInconnu,
            ligne: None,
        });
    }
    Ok((
        id_ligne(c.id.as_deref())?,
        CompteBancaire {
            type_identifiant: c.genre.clone(),
            numero: texte(&c.numero, NUMERO_MAX)?,
            etablissement: texte_facultatif(c.etablissement.as_deref(), ETABLISSEMENT_MAX)?,
            devise: c.devise.as_deref().map(devise).transpose()?,
        },
    ))
}

// --- Différences (pures) ---------------------------------------------------------------------

/// Différence d'une liste de lignes identifiées : la liste demandée remplace l'existante. Une
/// ligne demandée avec un `id` absent de l'existant est **absente** (404 : elle peut être celle
/// d'un autre tiers ou d'un autre dossier) ; un `id` cité deux fois : 400.
fn differences<T: Clone + PartialEq>(
    existant: &[(Uuid, T)],
    demande: Vec<(Option<Uuid>, T)>,
    nouvel_id: &mut impl FnMut() -> Uuid,
) -> Result<Vec<Operation<T>>, ErreurApi> {
    let avant: BTreeMap<Uuid, &T> = existant.iter().map(|(id, t)| (*id, t)).collect();
    let mut cites = BTreeSet::new();
    let mut operations = Vec::new();
    for (id, valeur) in demande {
        match id {
            None => operations.push(Operation::Ajout(nouvel_id(), valeur)),
            Some(id) => {
                let ancien = avant.get(&id).ok_or(ErreurApi::Introuvable)?;
                if !cites.insert(id) {
                    return Err(ErreurApi::RequeteInvalide);
                }
                if **ancien != valeur {
                    operations.push(Operation::Modification(id, valeur));
                }
            }
        }
    }
    operations.extend(
        existant
            .iter()
            .filter(|(id, _)| !cites.contains(id))
            .map(|(id, _)| Operation::Retrait(*id)),
    );
    Ok(operations)
}

/// Différence des identifiants légaux, repérés par leur type (un par type).
fn differences_identifiants(
    existant: &[tiers::Identifiant],
    demande: &BTreeMap<String, String>,
    nouvel_id: &mut impl FnMut() -> Uuid,
) -> Vec<(String, Operation<String>)> {
    let mut operations = Vec::new();
    for (genre, valeur) in demande {
        match existant.iter().find(|i| &i.type_identifiant == genre) {
            None => operations.push((genre.clone(), Operation::Ajout(nouvel_id(), valeur.clone()))),
            Some(i) if &i.valeur != valeur => {
                operations.push((genre.clone(), Operation::Modification(i.id, valeur.clone())));
            }
            Some(_) => {}
        }
    }
    operations.extend(
        existant
            .iter()
            .filter(|i| !demande.contains_key(&i.type_identifiant))
            .map(|i| (i.type_identifiant.clone(), Operation::Retrait(i.id))),
    );
    operations
}

/// Noms des champs d'une adresse qui diffèrent.
fn champs_adresse(a: &Adresse, b: &Adresse) -> Vec<&'static str> {
    [
        ("libelle", a.libelle != b.libelle),
        ("rue", a.rue != b.rue),
        ("code_postal", a.code_postal != b.code_postal),
        ("ville", a.ville != b.ville),
        ("region", a.region != b.region),
        ("pays", a.pays != b.pays),
    ]
    .into_iter()
    .filter_map(|(nom, change)| change.then_some(nom))
    .collect()
}

fn champs_contact(a: &Contact, b: &Contact) -> Vec<&'static str> {
    [
        ("type", a.type_contact != b.type_contact),
        ("valeur", a.valeur != b.valeur),
        ("nom", a.nom != b.nom),
    ]
    .into_iter()
    .filter_map(|(nom, change)| change.then_some(nom))
    .collect()
}

fn champs_compte(a: &CompteBancaire, b: &CompteBancaire) -> Vec<&'static str> {
    [
        ("type", a.type_identifiant != b.type_identifiant),
        ("numero", a.numero != b.numero),
        ("etablissement", a.etablissement != b.etablissement),
        ("devise", a.devise != b.devise),
    ]
    .into_iter()
    .filter_map(|(nom, change)| change.then_some(nom))
    .collect()
}

/// Champs renseignés d'une ligne ajoutée (noms seulement).
fn champs_renseignes(champs: &[(&'static str, bool)]) -> Vec<&'static str> {
    champs
        .iter()
        .filter_map(|(nom, present)| present.then_some(*nom))
        .collect()
}

// --- Traces (sans valeur personnelle) --------------------------------------------------------

fn trace(dossier: crate::base::IdDossier, genre: &'static str, id: Uuid) -> Trace {
    Trace::new(PorteeAudit::Dossier(dossier), genre, id)
}

/// Trace d'une ligne de fiche : tiers, opération, champs (noms), et données non personnelles.
fn trace_ligne(
    dossier: crate::base::IdDossier,
    genre: &'static str,
    tiers: Uuid,
    operation: &'static str,
    ligne: Uuid,
    champs: &[&'static str],
    donnees: Vec<(&'static str, String)>,
) -> Trace {
    let mut t = trace(dossier, genre, ligne);
    t.donnees.push(("tiers", tiers.to_string()));
    t.donnees.push(("operation", operation.to_owned()));
    t.donnees.extend(donnees);
    if !champs.is_empty() {
        t.donnees.push(("champs", champs.join(",")));
    }
    t
}

// --- Exécution -------------------------------------------------------------------------------

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_visible(tx, garde).await?;
    match cas {
        Cas::Lister => {
            exiger_role(tx, ROLES_LECTURE).await?;
            lister(tx, requete).await
        }
        Cas::Lire => {
            exiger_role(tx, ROLES_LECTURE).await?;
            let id = id_chemin(requete.chemin, "tiers")?;
            Ok(Resultat::lecture(
                Json(fiche(tx, id).await?).into_response(),
            ))
        }
        Cas::LireComptesBancaires => {
            exiger_role(tx, ROLES_SAISIE).await?;
            let id = id_chemin(requete.chemin, "tiers")?;
            tiers::lire_entete(tx, id)
                .await?
                .ok_or(ErreurApi::Introuvable)?;
            Ok(Resultat::lecture(
                Json(comptes_bancaires(tx, id).await?).into_response(),
            ))
        }
        Cas::Creer => {
            exiger_role(tx, ROLES_SAISIE).await?;
            creer(tx, &dossier, requete).await
        }
        Cas::Modifier => {
            exiger_role(tx, ROLES_SAISIE).await?;
            modifier(tx, &dossier, requete).await
        }
        Cas::Archiver | Cas::Desarchiver => {
            exiger_role(tx, ROLES_SAISIE).await?;
            archiver(cas, tx, garde, &dossier, requete).await
        }
        Cas::ModifierComptesBancaires => {
            exiger_role(tx, ROLES_SAISIE).await?;
            modifier_comptes_bancaires(tx, garde, &dossier, requete).await
        }
        Cas::Fusionner => {
            exiger_role(tx, ROLES_ADMINISTRATION).await?;
            fusionner(tx, garde, &dossier, requete).await
        }
        Cas::RompreFusion => {
            exiger_role(tx, ROLES_ADMINISTRATION).await?;
            rompre_fusion(tx, garde, &dossier, requete).await
        }
        Cas::Anonymiser => {
            exiger_role(tx, ROLES_ADMINISTRATION).await?;
            anonymiser(tx, garde, &dossier, requete).await
        }
        Cas::ApercevoirFusion => {
            exiger_role(tx, ROLES_ADMINISTRATION).await?;
            apercevoir_fusion(tx, requete).await
        }
    }
}

/// Le dossier du chemin, **visible** par l'utilisateur (relu en base : affecté, sauf
/// administrateur) et décidé par le pipeline. Sinon : ressource d'autrui (404).
async fn dossier_visible(
    tx: &mut TransactionTenant,
    garde: &Garde,
) -> Result<DossierAutorise, ErreurApi> {
    let id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    let dossier = lire_dossier_visible(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    garde.dossier_du_chemin(dossier)
}

/// Défense en profondeur : appartenance **active** lue en base, d'un des rôles admis (ceux des
/// politiques Cedar de l'action). Absente ou suspendue : 404 ; autre rôle : 403.
async fn exiger_role(tx: &mut TransactionTenant, admis: &[Role]) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if admis.iter().any(|r| r.nom() == appartenance.role) {
        Ok(())
    } else {
        Err(ErreurApi::Interdit)
    }
}

/// Paramètres de la liste : pagination et filtres.
#[derive(Debug, Default, PartialEq, Eq)]
struct ParametresListe {
    apres: Option<Uuid>,
    limite: usize,
    filtre: tiers::FiltreTiers,
}

/// Paramètres de la liste : `apres` (UUID du dernier tiers reçu), `limite` (1 à [`PAGE_MAX`]),
/// et les filtres facultatifs `q` (texte cherché dans le code ou le nom, encodé en URL, 1 à
/// [`NOM_MAX`] caractères sans caractère de contrôle ni de format), `actif` (`true` : actifs,
/// `false` : archivés) et `type` (un type de tiers). Tout autre paramètre, doublon ou valeur
/// invalide : 400. La recherche ne porte que sur le code et le nom (minimisation, VP17 : ni
/// identifiant légal, ni moyen de contact, que Tryton cherche aussi, `party/party.py:338-353`).
fn parametres_liste(parametres: Option<&str>) -> Result<ParametresListe, ErreurApi> {
    let (mut apres, mut limite) = (None, None);
    let mut filtre = tiers::FiltreTiers::default();
    for paire in parametres
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let (cle, valeur) = paire.split_once('=').ok_or(ErreurApi::RequeteInvalide)?;
        let deja = match cle {
            "apres" => apres
                .replace(Uuid::try_parse(valeur).map_err(|_| ErreurApi::RequeteInvalide)?)
                .is_some(),
            "limite" => {
                let n = (!valeur.is_empty() && valeur.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| valeur.parse::<usize>().ok())
                    .flatten()
                    .filter(|n| (1..=PAGE_MAX).contains(n))
                    .ok_or(ErreurApi::RequeteInvalide)?;
                limite.replace(n).is_some()
            }
            "q" => {
                let texte = super::pieces::decoder(valeur)
                    .filter(|t| texte_borne(t, NOM_MAX))
                    .ok_or(ErreurApi::RequeteInvalide)?;
                filtre.texte.replace(texte).is_some()
            }
            "actif" => filtre
                .actif
                .replace(super::lettrage::booleen(valeur)?)
                .is_some(),
            "type" => filtre
                .genre
                .replace(TypeTiers::parse(valeur).ok_or(ErreurApi::RequeteInvalide)?)
                .is_some(),
            _ => true,
        };
        if deja {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    Ok(ParametresListe {
        apres,
        limite: limite.unwrap_or(PAGE_PAR_DEFAUT),
        filtre,
    })
}

async fn lister(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    let p = parametres_liste(requete.parametres)?;
    // Un de plus que la page : dit s'il reste une suite.
    let lus = i64::try_from(p.limite + 1).map_err(|_| ErreurApi::RequeteInvalide)?;
    let mut tous = tiers::lister(tx, &p.filtre, p.apres, lus)
        .await?
        .ok_or(ErreurApi::RequeteInvalide)?;
    let reste = tous.len() > p.limite;
    tous.truncate(p.limite);
    let page: Vec<VueEntete> = tous.iter().map(vue_entete).collect();
    let suite = reste.then(|| page.last().map(|t| t.id.clone())).flatten();
    Ok(Resultat::lecture(
        Json(ListeTiers { tiers: page, suite }).into_response(),
    ))
}

/// Vue de la fiche du tiers `id`, avec ses avertissements (doublons, forme des courriels).
async fn fiche(tx: &mut TransactionTenant, id: Uuid) -> Result<VueFiche, ErreurApi> {
    let fiche = tiers::lire_fiche(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let doublons = tiers::doublons_identifiants(tx, id).await?;
    let etat = EtatFiche {
        fusions: tiers::fusions_actives(tx, id).await?,
        etapes: tiers::etapes_faites(tx, &[id])
            .await?
            .into_iter()
            .map(|(_, e)| e)
            .collect(),
    };
    Ok(vue_fiche(&fiche, doublons, &etat))
}

/// Vue des coordonnées bancaires du tiers `id`, avec les doublons de numéro.
async fn comptes_bancaires(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<VueComptesBancaires, ErreurApi> {
    let comptes = tiers::lire_comptes_bancaires(tx, id).await?;
    let avertissements = tiers::doublons_comptes_bancaires(tx, id)
        .await?
        .into_iter()
        .map(|(ligne, autres)| Avertissement {
            code: "compte_bancaire_doublon",
            genre: None,
            ligne: Some(ligne.to_string()),
            tiers: autres.iter().map(Uuid::to_string).collect(),
        })
        .collect();
    Ok(VueComptesBancaires {
        id: id.to_string(),
        comptes: comptes
            .into_iter()
            .map(|(id, c)| VueCompteBancaire {
                id: id.to_string(),
                genre: c.type_identifiant,
                numero: c.numero,
                etablissement: c.etablissement,
                devise: c.devise,
            })
            .collect(),
        avertissements,
    })
}

fn erreur_tiers(e: ErreurTiers) -> ErreurApi {
    match e {
        ErreurTiers::Absent => ErreurApi::Introuvable,
        // Contrôle croisé du référentiel (compte collectif, type) : comme en L2, 400.
        ErreurTiers::Refus(_) => ErreurApi::RequeteInvalide,
        ErreurTiers::CodeDejaUtilise => ErreurApi::Conflit {
            motif: MotifConflit::TiersCodeDejaUtilise,
            nombre: None,
        },
        ErreurTiers::TirageImpossible => ErreurApi::Conflit {
            motif: MotifConflit::TiersCodeTirageImpossible,
            nombre: None,
        },
        ErreurTiers::Base(e) => ErreurApi::from(e),
    }
}

fn aucun_changement() -> ErreurApi {
    ErreurApi::Conflit {
        motif: MotifConflit::AucunChangement,
        nombre: None,
    }
}

async fn creer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let c: CorpsCreation = corps(requete.corps)?;
    let genre = TypeTiers::parse(&c.genre).ok_or(ErreurApi::RequeteInvalide)?;
    let compte_collectif =
        NumeroCompte::parse(&c.compte_collectif).map_err(|_| ErreurApi::RequeteInvalide)?;
    let nouveau = NouveauTiers {
        id: Uuid::new_v4(),
        code: c.code.as_deref().map(code).transpose()?,
        nom: nom(&c.nom)?,
        genre,
        compte_collectif,
        devise: c.devise.as_deref().map(devise).transpose()?,
        assujetti_tva: c.assujetti_tva,
        soumis_retenue: c.soumis_retenue,
    };
    let condition = match c.condition_reglement.as_deref() {
        Some(v) => Some(condition_citee(tx, v).await?),
        None => None,
    };
    tiers::creer(tx, &nouveau).await.map_err(erreur_tiers)?;
    if condition.is_some() {
        tiers::changer_condition_reglement(tx, nouveau.id, condition).await?;
    }
    let mut t = trace(dossier.id(), "tiers", nouveau.id);
    t.donnees.push(("operation", "creation".to_owned()));
    t.donnees.push(("type", genre.nom().to_owned()));
    t.donnees
        .push(("compte_collectif", nouveau.compte_collectif.to_string()));
    let renseignes = champs_renseignes(&[
        ("code", c.code.is_some()),
        ("nom", true),
        ("devise", c.devise.is_some()),
        ("assujetti_tva", c.assujetti_tva),
        ("soumis_retenue", c.soumis_retenue),
        ("condition_reglement", condition.is_some()),
    ]);
    t.donnees.push(("champs", renseignes.join(",")));
    let vue = fiche(tx, nouveau.id).await?;
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue)).into_response(),
        traces: vec![t],
    })
}

/// Verrouille le tiers du chemin et relit sa fiche. Absent du dossier : 404.
async fn fiche_verrouillee(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<FicheTiers, ErreurApi> {
    let id = id_chemin(requete.chemin, "tiers")?;
    if !tiers::verrouiller(tx, id).await? {
        return Err(ErreurApi::Introuvable);
    }
    tiers::lire_fiche(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)
}

#[allow(clippy::too_many_lines)] // En-tête puis trois listes, dans l'ordre : une suite, pas une logique.
async fn modifier(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let c: CorpsModification = corps(requete.corps)?;
    if c.est_vide() {
        return Err(ErreurApi::RequeteInvalide);
    }
    let pack = PackPays::officiel().map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
    // Contrôles de forme avant tout verrou.
    let nom_demande = c.nom.as_deref().map(nom).transpose()?;
    let devise_demandee = match &c.devise {
        ChampTexte::Absent => None,
        ChampTexte::Efface => Some(None),
        ChampTexte::Valeur(v) => Some(Some(devise(v)?)),
    };
    let condition_demandee = match &c.condition_reglement {
        ChampTexte::Absent => None,
        ChampTexte::Efface => Some(None),
        ChampTexte::Valeur(v) => Some(Some(condition_citee(tx, v).await?)),
    };
    let identifiants_demandes = c
        .identifiants
        .as_deref()
        .map(|l| identifiants(pack, &dossier.contexte().pays, l))
        .transpose()?;
    let adresses_demandees = c
        .adresses
        .as_deref()
        .map(|l| {
            if l.len() > ADRESSES_MAX {
                return Err(limite(MotifValidation::TiersTropDAdresses));
            }
            l.iter().map(adresse).collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;
    let contacts_demandes = c
        .contacts
        .as_deref()
        .map(|l| {
            if l.len() > CONTACTS_MAX {
                return Err(limite(MotifValidation::TiersTropDeContacts));
            }
            l.iter().map(contact).collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;

    let genre_demande = c
        .genre
        .as_deref()
        .map(|g| TypeTiers::parse(g).ok_or(ErreurApi::RequeteInvalide))
        .transpose()?;
    let compte_demande = c
        .compte_collectif
        .as_deref()
        .map(|n| NumeroCompte::parse(n).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    // Ordre des verrous : référentiel, puis tiers (celui de `changer_classement`).
    if (genre_demande.is_some() || compte_demande.is_some())
        && !crate::base::referentiel::verrouiller(tx).await?
    {
        return Err(ErreurApi::Introuvable);
    }
    let avant = fiche_verrouillee(tx, requete).await?;
    let id = avant.entete.id;
    let mut traces = Vec::new();

    // Type et compte collectif : modifiables même après le premier mouvement (écritures futures).
    let genre = genre_demande.unwrap_or(avant.entete.genre);
    let compte =
        compte_demande.map_or_else(|| avant.entete.compte_collectif.clone(), |n| n.to_string());
    let classement: Vec<&'static str> = [
        ("type", genre != avant.entete.genre),
        ("compte_collectif", compte != avant.entete.compte_collectif),
    ]
    .into_iter()
    .filter_map(|(n, change)| change.then_some(n))
    .collect();
    if !classement.is_empty() {
        let numero = NumeroCompte::parse(&compte)
            .map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
        tiers::changer_classement(tx, &avant.entete, genre, &numero)
            .await
            .map_err(erreur_tiers)?;
        let mut t = trace(dossier.id(), "tiers", id);
        t.donnees.push(("operation", "classement".to_owned()));
        t.donnees.push(("champs", classement.join(",")));
        traces.push(t);
    }

    // En-tête.
    let mut entete = avant.entete.clone();
    if let Some(n) = nom_demande {
        n.as_str().clone_into(&mut entete.nom);
    }
    if let Some(d) = devise_demandee {
        entete.devise = d;
    }
    if let Some(a) = c.assujetti_tva {
        entete.assujetti_tva = a;
    }
    if let Some(s) = c.soumis_retenue {
        entete.soumis_retenue = s;
    }
    if let Some(condition) = condition_demandee {
        entete.condition_reglement = condition;
    }
    let mut champs: Vec<&'static str> = [
        ("nom", entete.nom != avant.entete.nom),
        ("devise", entete.devise != avant.entete.devise),
        (
            "assujetti_tva",
            entete.assujetti_tva != avant.entete.assujetti_tva,
        ),
        (
            "soumis_retenue",
            entete.soumis_retenue != avant.entete.soumis_retenue,
        ),
    ]
    .into_iter()
    .filter_map(|(n, change)| change.then_some(n))
    .collect();
    if entete.condition_reglement != avant.entete.condition_reglement {
        tiers::changer_condition_reglement(tx, id, entete.condition_reglement).await?;
        champs.push("condition_reglement");
    }
    if !champs.is_empty() {
        tiers::modifier_entete(tx, &entete).await?;
        let mut t = trace(dossier.id(), "tiers", id);
        t.donnees.push(("operation", "modification".to_owned()));
        t.donnees.push(("champs", champs.join(",")));
        traces.push(t);
    }

    let mut nouvel_id = Uuid::new_v4;
    // Identifiants légaux : le changement d'un identifiant est journalisé (ADR 0031 point 2),
    // par son type, jamais par sa valeur.
    if let Some(demandes) = &identifiants_demandes {
        for (genre, operation) in
            differences_identifiants(&avant.identifiants, demandes, &mut nouvel_id)
        {
            let ligne = operation.ligne();
            let champs: &[&str] = match &operation {
                Operation::Ajout(..) | Operation::Modification(..) => &["valeur"],
                Operation::Retrait(_) => &[],
            };
            let nom_op = operation.nom();
            let operation = match &operation {
                Operation::Ajout(l, v) => Operation::Ajout(*l, (genre.as_str(), v.as_str())),
                Operation::Modification(l, v) => {
                    Operation::Modification(*l, (genre.as_str(), v.as_str()))
                }
                Operation::Retrait(l) => Operation::Retrait(*l),
            };
            tiers::ecrire_identifiant(tx, id, operation).await?;
            traces.push(trace_ligne(
                dossier.id(),
                "tiers_identifiant",
                id,
                nom_op,
                ligne,
                champs,
                vec![("type", genre.clone())],
            ));
        }
    }
    if let Some(demandes) = adresses_demandees {
        for operation in differences(&avant.adresses, demandes, &mut nouvel_id)? {
            let (ligne, champs) = match &operation {
                Operation::Ajout(l, a) => (*l, champs_adresse(&Adresse::default(), a)),
                Operation::Modification(l, a) => {
                    let ancien = avant
                        .adresses
                        .iter()
                        .find(|(i, _)| i == l)
                        .map(|(_, x)| x)
                        .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
                    (*l, champs_adresse(ancien, a))
                }
                Operation::Retrait(l) => (*l, Vec::new()),
            };
            let nom_op = operation.nom();
            tiers::ecrire_adresse(tx, id, operation.as_ref()).await?;
            traces.push(trace_ligne(
                dossier.id(),
                "tiers_adresse",
                id,
                nom_op,
                ligne,
                &champs,
                Vec::new(),
            ));
        }
    }
    if let Some(demandes) = contacts_demandes {
        for operation in differences(&avant.contacts, demandes, &mut nouvel_id)? {
            let (ligne, champs, genre) = match &operation {
                Operation::Ajout(l, c) => (
                    *l,
                    champs_renseignes(&[
                        ("type", true),
                        ("valeur", true),
                        ("nom", c.nom.is_some()),
                    ]),
                    Some(c.type_contact.clone()),
                ),
                Operation::Modification(l, c) => {
                    let ancien = avant
                        .contacts
                        .iter()
                        .find(|(i, _)| i == l)
                        .map(|(_, x)| x)
                        .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
                    (*l, champs_contact(ancien, c), Some(c.type_contact.clone()))
                }
                Operation::Retrait(l) => (*l, Vec::new(), None),
            };
            let nom_op = operation.nom();
            tiers::ecrire_contact(tx, id, operation.as_ref()).await?;
            traces.push(trace_ligne(
                dossier.id(),
                "tiers_contact",
                id,
                nom_op,
                ligne,
                &champs,
                genre.map(|g| ("type", g)).into_iter().collect(),
            ));
        }
    }
    if traces.is_empty() {
        return Err(aucun_changement());
    }
    let vue = fiche(tx, id).await?;
    Ok(Resultat {
        reponse: Json(vue).into_response(),
        traces,
    })
}

async fn archiver(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    // Archivage : `Some(motif)`, le motif étant lui-même facultatif ; désarchivage : `None`.
    let archivage = if cas == Cas::Archiver {
        Some(texte_facultatif(
            corps::<CorpsArchivage>(requete.corps)?.motif.as_deref(),
            MOTIF_MAX,
        )?)
    } else {
        corps::<CorpsVide>(requete.corps)?;
        None
    };
    let id = id_chemin(requete.chemin, "tiers")?;
    let operation = if let Some(motif) = archivage {
        let avant = fiche_verrouillee(tx, requete).await?;
        if !avant.entete.actif {
            return Err(aucun_changement());
        }
        tiers::archiver(tx, id, motif.as_deref(), garde.utilisateur().uuid()).await?;
        "archivage"
    } else {
        // Le verrou du référentiel (contrôle croisé du désarchivage) précède celui du tiers.
        if !crate::base::referentiel::verrouiller(tx).await? {
            return Err(ErreurApi::Introuvable);
        }
        let avant = fiche_verrouillee(tx, requete).await?;
        if avant.entete.actif {
            return Err(aucun_changement());
        }
        tiers::desarchiver(tx, &avant.entete)
            .await
            .map_err(erreur_tiers)?;
        "desarchivage"
    };
    // Le motif est un texte libre : stocké sur le tiers, jamais dans l'audit.
    let mut t = trace(dossier.id(), "tiers", id);
    t.donnees.push(("operation", operation.to_owned()));
    let vue = fiche(tx, id).await?;
    Ok(Resultat {
        reponse: Json(vue).into_response(),
        traces: vec![t],
    })
}

async fn modifier_comptes_bancaires(
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let c: CorpsComptesBancaires = corps(requete.corps)?;
    if c.comptes.len() > COMPTES_MAX {
        return Err(limite(MotifValidation::TiersTropDeComptesBancaires));
    }
    let pack = PackPays::officiel().map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
    let demandes = c
        .comptes
        .iter()
        .map(|c| compte_bancaire(pack, c))
        .collect::<Result<Vec<_>, _>>()?;
    let avant = fiche_verrouillee(tx, requete).await?;
    let id = avant.entete.id;
    let existants = tiers::lire_comptes_bancaires(tx, id).await?;
    let mut traces = Vec::new();
    for operation in differences(&existants, demandes, &mut Uuid::new_v4)? {
        let (ligne, champs, genre) = match &operation {
            Operation::Ajout(l, c) => (
                *l,
                champs_renseignes(&[
                    ("type", true),
                    ("numero", true),
                    ("etablissement", c.etablissement.is_some()),
                    ("devise", c.devise.is_some()),
                ]),
                Some(c.type_identifiant.clone()),
            ),
            Operation::Modification(l, c) => {
                let ancien = existants
                    .iter()
                    .find(|(i, _)| i == l)
                    .map(|(_, x)| x)
                    .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
                (
                    *l,
                    champs_compte(ancien, c),
                    Some(c.type_identifiant.clone()),
                )
            }
            Operation::Retrait(l) => (*l, Vec::new(), None),
        };
        let nom_op = operation.nom();
        tiers::ecrire_compte_bancaire(tx, id, operation.as_ref()).await?;
        traces.push(trace_ligne(
            dossier.id(),
            "tiers_compte_bancaire",
            id,
            nom_op,
            ligne,
            &champs,
            genre.map(|g| ("type", g)).into_iter().collect(),
        ));
    }
    if traces.is_empty() {
        return Err(aucun_changement());
    }
    // Alerte aux administrateurs du cabinet (ADR 0031 point 3, F1.26), dans la transaction de
    // la modification : aucune donnée du tiers, seul le dossier.
    notifier(
        tx,
        SujetNotification::CoordonneesBancairesTiers,
        Some(garde.utilisateur().uuid()),
    )
    .await?;
    let vue = comptes_bancaires(tx, id).await?;
    Ok(Resultat {
        reponse: Json(vue).into_response(),
        traces,
    })
}

// --- Fusion, rupture, anonymisation (PR 7b) ---------------------------------------------------

fn conflit(motif: MotifConflit) -> ErreurApi {
    ErreurApi::Conflit {
        motif,
        nombre: None,
    }
}

/// Réponse d'une fusion ou d'une rupture.
#[derive(Debug, Serialize)]
struct VueFusion {
    /// Tiers source.
    id: String,
    cible: String,
    fusion: String,
    /// La fusion est-elle rompue (réponse d'une rupture) ?
    rompue: bool,
    /// La source a-t-elle été archivée par la fusion (elle l'était peut-être déjà) ?
    source_archivee: bool,
    avertissements: Vec<Avertissement>,
}

/// Réponse d'une anonymisation : le tiers et tous ceux anonymisés avec lui (sources de ses
/// fusions non rompues).
#[derive(Debug, Serialize)]
struct VueAnonymisation {
    id: String,
    etape: &'static str,
    anonymises: Vec<String>,
}

/// Forme de comparaison d'un identifiant légal : majuscules, sans blanc.
fn identifiant_compare(valeur: &str) -> String {
    valeur
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Avertissements d'une fusion, comme Tryton (`party/party.py:1191-1216`) : noms différents ;
/// identifiants légaux différents, par type (présent chez un seul des deux, ou de valeur
/// différente, majuscules et blancs ignorés). Tryton ne compare que `tax_identifier` ; Sigma
/// compare chaque type du pack (choix Sigma). Jamais bloquants.
fn avertissements_fusion(source: &FicheTiers, cible: &FicheTiers) -> Vec<Avertissement> {
    let mut avertissements = Vec::new();
    if source.entete.nom != cible.entete.nom {
        avertissements.push(Avertissement {
            code: "noms_differents",
            genre: None,
            ligne: None,
            tiers: Vec::new(),
        });
    }
    let valeurs = |f: &FicheTiers| -> BTreeMap<String, String> {
        f.identifiants
            .iter()
            .map(|i| (i.type_identifiant.clone(), identifiant_compare(&i.valeur)))
            .collect()
    };
    let (s, c) = (valeurs(source), valeurs(cible));
    let types: BTreeSet<&String> = s.keys().chain(c.keys()).collect();
    for genre in types {
        if s.get(genre) != c.get(genre) {
            avertissements.push(Avertissement {
                code: "identifiants_differents",
                genre: Some(genre.clone()),
                ligne: None,
                tiers: Vec::new(),
            });
        }
    }
    avertissements
}

/// Le délai de rétention est-il écoulé ? La date comptable de la dernière écriture plus `annees`
/// années civiles (un 29 février sans équivalent devient le 1er mars, comme la rétention des
/// pièces) ne dépasse pas la date du jour du dossier (ADR 0031 point 7).
fn delai_ecoule(derniere: time::Date, annees: u16, aujourd_hui: time::Date) -> bool {
    let fin = crate::pieces::ajouter_annees(derniere.midnight().assume_utc(), annees).date();
    fin <= aujourd_hui
}

async fn fusionner(
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let c: CorpsFusion = corps(requete.corps)?;
    let cible = Uuid::try_parse(&c.cible).map_err(|_| ErreurApi::RequeteInvalide)?;
    let motif = texte(&c.motif, MOTIF_MAX)?;
    let source = id_chemin(requete.chemin, "tiers")?;
    if source == cible {
        return Err(ErreurApi::RequeteInvalide);
    }
    // Verrous des deux tiers, par identifiant croissant (ADR 0031 point 6) ; l'un absent du
    // dossier : 404 (il peut être celui d'un autre dossier).
    if tiers::verrouiller_ensemble(tx, &[source, cible])
        .await?
        .len()
        != 2
    {
        return Err(ErreurApi::Introuvable);
    }
    let fiche_source = tiers::lire_fiche(tx, source)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let fiche_cible = tiers::lire_fiche(tx, cible)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    // Aucune condition de type ni de compte collectif (ADR 0031 point 6, amendement du
    // 2026-11-28) : Tryton `Replace` n'en pose aucune (`party/party.py:1191-1274`, avertissement
    // seul), Dolibarr réunit les types (`societe.class.php:6232-6233`). Chaque ligne garde son
    // compte ; les lettrages restent par compte et les éditions par (compte, tiers résolu).
    // Profondeur 1 : la source n'est ni source ni cible d'une fusion non rompue ; la cible n'en
    // est pas source (elle peut déjà être la cible d'autres sources).
    let source_engagee = !tiers::fusions_actives(tx, source).await?.is_empty();
    let cible_source = tiers::fusions_actives(tx, cible)
        .await?
        .iter()
        .any(|f| f.source == cible);
    if source_engagee || cible_source {
        return Err(conflit(MotifConflit::FusionChainee));
    }
    let id = Uuid::new_v4();
    let source_archivee = tiers::fusionner(
        tx,
        &tiers::NouvelleFusion {
            id,
            source,
            cible,
            motif: &motif,
            auteur: garde.utilisateur().uuid(),
        },
    )
    .await?;
    // Audit : identifiants seulement ; le motif (texte libre) reste dans `tiers_fusion`.
    let mut t = trace(dossier.id(), "tiers_fusion", id);
    t.donnees.push(("operation", "fusion".to_owned()));
    t.donnees.push(("source", source.to_string()));
    t.donnees.push(("cible", cible.to_string()));
    t.donnees
        .push(("source_archivee", source_archivee.to_string()));
    Ok(Resultat {
        reponse: Json(VueFusion {
            id: source.to_string(),
            cible: cible.to_string(),
            fusion: id.to_string(),
            rompue: false,
            source_archivee,
            avertissements: avertissements_fusion(&fiche_source, &fiche_cible),
        })
        .into_response(),
        traces: vec![t],
    })
}

/// Réponse de l'aperçu d'une fusion.
#[derive(Debug, Serialize)]
struct VueApercuFusion {
    /// Tiers source.
    id: String,
    cible: String,
    avertissements: Vec<Avertissement>,
}

/// Aperçu d'une fusion (`GET …/tiers/{source}/fusion/apercu?cible=<uuid>`), **sans effet** :
/// les avertissements que la fusion rendrait (noms, identifiants légaux différents), **avant**
/// l'action, comme Tryton, qui présente son avertissement avant de remplacer
/// (`party/party.py:1191-1216`, `check_similarity`, appelé en tête de `transition_replace`,
/// `:1218-1225` ; Tryton ne compare que le nom et `tax_identifier`, Sigma tous les types
/// d'identifiants légaux : ADR 0031 point 6, amendement du 2026-11-29). Mêmes refus que
/// la fusion, sauf le motif qu'elle seule demande : tiers égaux (400), l'un absent du dossier
/// (404), fusion chaînée (409 `fusion_chainee`). Aucun verrou, aucune écriture, aucune trace
/// (lecture) ; l'état peut changer avant la fusion, qui recalcule tout sous ses verrous.
async fn apercevoir_fusion(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    // La source d'abord : celle d'un autre dossier est absente (404) quels que soient les
    // paramètres.
    let source = id_chemin(requete.chemin, "tiers")?;
    let fiche_source = tiers::lire_fiche(tx, source)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let cible = match requete.parametres.map(|p| p.split_once('=')) {
        Some(Some(("cible", v))) => Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide)?,
        _ => return Err(ErreurApi::RequeteInvalide),
    };
    if source == cible {
        return Err(ErreurApi::RequeteInvalide);
    }
    let fiche_cible = tiers::lire_fiche(tx, cible)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    // Même condition de profondeur que la fusion ([`fusionner`]).
    let source_engagee = !tiers::fusions_actives(tx, source).await?.is_empty();
    let cible_source = tiers::fusions_actives(tx, cible)
        .await?
        .iter()
        .any(|f| f.source == cible);
    if source_engagee || cible_source {
        return Err(conflit(MotifConflit::FusionChainee));
    }
    Ok(Resultat::lecture(
        Json(VueApercuFusion {
            id: source.to_string(),
            cible: cible.to_string(),
            avertissements: avertissements_fusion(&fiche_source, &fiche_cible),
        })
        .into_response(),
    ))
}

async fn rompre_fusion(
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let motif = texte(&corps::<CorpsRupture>(requete.corps)?.motif, MOTIF_MAX)?;
    let source = id_chemin(requete.chemin, "tiers")?;
    if tiers::lire_entete(tx, source).await?.is_none() {
        return Err(ErreurApi::Introuvable);
    }
    let fusion_de =
        |fusions: Vec<tiers::FusionActive>| fusions.into_iter().find(|f| f.source == source);
    let Some(lue) = fusion_de(tiers::fusions_actives(tx, source).await?) else {
        return Err(aucun_changement());
    };
    // Verrous de la source et de la cible, par identifiant croissant, puis relecture : la source
    // verrouillée, sa fusion ne change plus.
    tiers::verrouiller_ensemble(tx, &[source, lue.cible]).await?;
    let Some(fusion) = fusion_de(tiers::fusions_actives(tx, source).await?) else {
        return Err(aucun_changement());
    };
    // Un lettrage non rompu qui associe des lignes de la source à celles d'un autre tiers (la
    // cible, ou une autre source de la même cible) n'a pu se faire que par la fusion : elle ne se
    // rompt pas (ADR 0031 point 6 ; garde de l'invariant « même tiers » du lettrage).
    if tiers::fusion_lettree(tx, source).await? {
        return Err(conflit(MotifConflit::FusionNonRompable));
    }
    let id = Uuid::new_v4();
    tiers::rompre(tx, id, fusion.id, &motif, garde.utilisateur().uuid()).await?;
    let mut t = trace(dossier.id(), "tiers_fusion_rupture", id);
    t.donnees.push(("operation", "rupture".to_owned()));
    t.donnees.push(("fusion", fusion.id.to_string()));
    t.donnees.push(("source", source.to_string()));
    t.donnees.push(("cible", fusion.cible.to_string()));
    Ok(Resultat {
        reponse: Json(VueFusion {
            id: source.to_string(),
            cible: fusion.cible.to_string(),
            fusion: fusion.id.to_string(),
            rompue: true,
            source_archivee: false,
            avertissements: Vec::new(),
        })
        .into_response(),
        traces: vec![t],
    })
}

/// Le tiers `id` et les sources de ses fusions non rompues, triés.
async fn groupe_anonymisation(
    tx: &mut TransactionTenant,
    id: Uuid,
) -> Result<Vec<Uuid>, ErreurApi> {
    let mut groupe: Vec<Uuid> = tiers::fusions_actives(tx, id)
        .await?
        .into_iter()
        .filter(|f| f.cible == id)
        .map(|f| f.source)
        .collect();
    groupe.push(id);
    groupe.sort_unstable();
    Ok(groupe)
}

/// Conditions de l'anonymisation (ADR 0031 point 7, amendement du 2026-11-28), sur le tiers et
/// les sources de ses fusions non rompues (`groupe`, déjà verrouillé).
async fn controler_anonymisation(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    groupe: &[Uuid],
    etape: EtapeAnonymisation,
) -> Result<(), ErreurApi> {
    // Conditions des deux étapes, sur le tiers et ses sources (Tryton `Erase`) : archivés, ...
    for t in groupe {
        let entete = tiers::lire_entete(tx, *t)
            .await?
            .ok_or(ErreurApi::Introuvable)?;
        if entete.actif {
            return Err(conflit(MotifConflit::TiersNonArchive));
        }
    }
    // ... solde nul sur chaque compte, ...
    if !tiers::comptes_non_soldes(tx, groupe).await?.is_empty() {
        return Err(conflit(MotifConflit::TiersSoldeNonNul));
    }
    // ... aucune échéance saisie encore ouverte, aucun brouillon qui les cite ; ...
    if tiers::echeances_ouvertes(tx, groupe).await? > 0 {
        return Err(conflit(MotifConflit::TiersEcheanceOuverte));
    }
    if tiers::brouillons_en_cours(tx, groupe).await? > 0 {
        return Err(conflit(MotifConflit::TiersBrouillonEnCours));
    }
    // ... et, pour l'anonymisation complète seulement, la rétention écoulée depuis la dernière
    // écriture (aucune écriture : rien à conserver).
    if etape == EtapeAnonymisation::Complete
        && let Some(derniere) = tiers::derniere_ecriture(tx, groupe).await?
    {
        let registre = requete
            .fiscal
            .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
        let propres = crate::parametres_fiscaux::lire_propres(tx, registre).await?;
        let fiscal = crate::parametres_fiscaux::ParametresDuDossier::nouveau(
            registre,
            &dossier.contexte().pays,
            &propres,
        );
        let du_pays = fiscal.retention_des_pieces(derniere);
        // Le réglage d'instance ne peut que relever la rétention du pays (ADR 0030 §5).
        let annees = requete
            .pieces
            .map_or(du_pays, |p| p.annees_de_retention(du_pays));
        let aujourd_hui = dossier.contexte().date_du_jour(requete.maintenant)?;
        if !delai_ecoule(derniere, annees, aujourd_hui) {
            return Err(conflit(MotifConflit::AnonymisationDelaiNonEcoule));
        }
    }
    Ok(())
}

async fn anonymiser(
    tx: &mut TransactionTenant,
    garde: &Garde,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let c: CorpsAnonymisation = corps(requete.corps)?;
    let etape = EtapeAnonymisation::parse(&c.etape).ok_or(ErreurApi::RequeteInvalide)?;
    let id = id_chemin(requete.chemin, "tiers")?;
    // Ensemble verrouillé (par identifiant croissant) puis relu : une fusion concurrente qui le
    // change fait recommencer.
    let mut groupe = None;
    for _ in 0..ESSAIS_VERROU {
        let lu = groupe_anonymisation(tx, id).await?;
        let verrouilles = tiers::verrouiller_ensemble(tx, &lu).await?;
        if !verrouilles.contains(&id) {
            return Err(ErreurApi::Introuvable);
        }
        if groupe_anonymisation(tx, id).await? == lu {
            groupe = Some(lu);
            break;
        }
    }
    let groupe = groupe.ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;
    // Chaque étape est irréversible et faite une fois : l'étape demandée déjà faite pour tout
    // l'ensemble ne change rien.
    let faites = tiers::etapes_faites(tx, &groupe).await?;
    let fait = |t: Uuid, e: EtapeAnonymisation| faites.contains(&(t, e));
    let a_traiter: Vec<Uuid> = groupe
        .iter()
        .copied()
        .filter(|t| !fait(*t, etape))
        .collect();
    if a_traiter.is_empty() {
        return Err(aucun_changement());
    }
    controler_anonymisation(tx, dossier, requete, &groupe, etape).await?;
    // Effet : une trace par tiers, sans valeur (étape, noms des tables touchées). L'étape
    // complète comprend l'effacement des contacts (refait : une donnée ressaisie depuis la
    // première étape est effacée aussi) et inscrit l'étape `contact` si elle manquait.
    let auteur = garde.utilisateur().uuid();
    let mut traces = Vec::new();
    for t in &a_traiter {
        let mut tables = tiers::effacer_contacts(tx, *t).await?;
        if !fait(*t, EtapeAnonymisation::Contact) {
            tiers::inscrire_etape(tx, *t, EtapeAnonymisation::Contact, auteur).await?;
        }
        if etape == EtapeAnonymisation::Complete {
            let identite = tiers::effacer_identite(tx, *t).await?;
            let motifs = tiers::effacer_motifs_fusion(tx, *t).await?;
            for table in identite.into_iter().chain(motifs) {
                if !tables.contains(&table) {
                    tables.push(table);
                }
            }
            tiers::inscrire_etape(tx, *t, EtapeAnonymisation::Complete, auteur).await?;
        }
        let mut trace_t = trace(dossier.id(), "tiers", *t);
        trace_t
            .donnees
            .push(("operation", "anonymisation".to_owned()));
        trace_t.donnees.push(("etape", etape.nom().to_owned()));
        trace_t.donnees.push(("tables", tables.join(",")));
        if *t != id {
            trace_t.donnees.push(("cible", id.to_string()));
        }
        traces.push(trace_t);
    }
    Ok(Resultat {
        reponse: Json(VueAnonymisation {
            id: id.to_string(),
            etape: etape.nom(),
            anonymises: a_traiter.iter().map(Uuid::to_string).collect(),
        })
        .into_response(),
        traces,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack() -> &'static PackPays {
        PackPays::officiel().unwrap()
    }

    fn identifiant(genre: &str, valeur: &str) -> CorpsIdentifiant {
        CorpsIdentifiant {
            genre: genre.to_owned(),
            valeur: valeur.to_owned(),
        }
    }

    fn validation(motif: MotifValidation) -> ErreurApi {
        ErreurApi::Validation { motif, ligne: None }
    }

    #[test]
    fn identifiants_types_par_le_pays_du_dossier() {
        // Sénégal : RCCM et AUTRE (communs), NINEA (propre).
        let lus = identifiants(
            pack(),
            "SN",
            &[
                identifiant("NINEA", "0012345 2G3"),
                identifiant("RCCM", "SN-DKR-1"),
            ],
        )
        .unwrap();
        assert_eq!(lus.len(), 2);
        // Cameroun : NINEA n'est pas un type du pack de ce pays.
        assert_eq!(
            identifiants(pack(), "CM", &[identifiant("NINEA", "1")]),
            Err(validation(MotifValidation::TiersIdentifiantTypeInconnu))
        );
        // Un tiers étranger : AUTRE admis partout.
        assert!(identifiants(pack(), "CM", &[identifiant("AUTRE", "FR123")]).is_ok());
        // Un seul identifiant par type.
        assert_eq!(
            identifiants(
                pack(),
                "SN",
                &[identifiant("RCCM", "1"), identifiant("RCCM", "2")]
            ),
            Err(validation(MotifValidation::TiersIdentifiantTypeInconnu))
        );
        // Valeur vide ou trop longue : refusée.
        for valeur in ["", " ", &"1".repeat(65)] {
            assert_eq!(
                identifiants(pack(), "SN", &[identifiant("NINEA", valeur)]),
                Err(invalide()),
                "{valeur:?}"
            );
        }
        // Caractère de contrôle (C0, C1) ou de format Unicode (`Cf`) : code propre (F11.8).
        for c in [
            '\n',
            '\u{7}',
            '\u{85}',
            '\u{202E}',
            '\u{200B}',
            '\u{200D}',
            '\u{2060}',
            '\u{FEFF}',
            '\u{AD}',
            '\u{61C}',
            '\u{E0041}',
        ] {
            let valeur = format!("12{c}3");
            assert_eq!(
                identifiants(pack(), "SN", &[identifiant("NINEA", &valeur)]),
                Err(validation(MotifValidation::TiersCaractereInvalide)),
                "{valeur:?}"
            );
        }
        // L'espace insécable n'est pas un caractère de format : admis.
        assert!(identifiants(pack(), "SN", &[identifiant("NINEA", "12\u{A0}3")]).is_ok());
        // Aucun format imposé : une valeur quelconque, bornée, est admise (aucun n'est sourcé).
        assert!(identifiants(pack(), "SN", &[identifiant("NINEA", "n'importe quoi")]).is_ok());
        let trop: Vec<CorpsIdentifiant> = (0..=IDENTIFIANTS_MAX)
            .map(|i| identifiant("AUTRE", &i.to_string()))
            .collect();
        assert_eq!(
            identifiants(pack(), "SN", &trop),
            Err(validation(MotifValidation::TiersTropDIdentifiants))
        );
    }

    #[test]
    fn formes_du_code_de_la_devise_et_du_pays() {
        for valide in ["T000001", "C-01", "A.B_C", "0", &"Z".repeat(20)] {
            assert!(code(valide).is_ok(), "{valide}");
        }
        for invalide_ in ["", "t1", "A B", "É1", &"Z".repeat(21), "A/B"] {
            assert!(code(invalide_).is_err(), "{invalide_}");
        }
        assert!(devise("EUR").is_ok() && devise("GBP").is_ok());
        assert!(devise("eur").is_err() && devise("EURO").is_err());
        assert!(pays("FR").is_ok() && pays("SN").is_ok());
        assert!(pays("fra").is_err() && pays("F").is_err());
        // Nom : grammaire de `TexteCourt` et aucun caractère de format (F11.8).
        assert!(nom("Société Diop & fils").is_ok());
        assert!(nom("abc\u{202E}def").is_err() && nom("a\tb").is_err() && nom(" ").is_err());
    }

    #[test]
    fn types_de_coordonnees_bancaires_du_pack() {
        let corps = |genre: &str| CorpsCompteBancaire {
            id: None,
            genre: genre.to_owned(),
            numero: "SN012 01001 012345678901 23".to_owned(),
            etablissement: None,
            devise: Some("XOF".to_owned()),
        };
        for genre in ["RIB", "IBAN", "PORTEFEUILLE", "AUTRE"] {
            assert!(compte_bancaire(pack(), &corps(genre)).is_ok(), "{genre}");
        }
        assert_eq!(
            compte_bancaire(pack(), &corps("SWIFT")).map(|_| ()),
            Err(validation(MotifValidation::TiersCompteBancaireTypeInconnu))
        );
        // Aucune règle de forme : un IBAN « invalide » est admis (aucune n'est sourcée).
        let mut iban = corps("IBAN");
        iban.numero = "XX00".to_owned();
        assert!(compte_bancaire(pack(), &iban).is_ok());
    }

    #[test]
    fn courriel_mal_forme_signale_seulement() {
        for bien in ["a@b.sn", "prenom.nom@exemple.co.sn"] {
            assert!(courriel_bien_forme(bien), "{bien}");
        }
        for mal in [
            "a", "a@b", "@b.sn", "a@@b.sn", "a@b.sn.", "a b@c.sn", "a@.sn",
        ] {
            assert!(!courriel_bien_forme(mal), "{mal}");
        }
        // La saisie reste admise : la forme n'est qu'un avertissement de la vue.
        let c = CorpsContact {
            id: None,
            genre: "courriel".to_owned(),
            valeur: "pas un courriel".to_owned(),
            nom: None,
        };
        assert!(contact(&c).is_ok());
        let mut autre = c;
        autre.genre = "pigeon".to_owned();
        assert_eq!(contact(&autre).map(|_| ()), Err(invalide()));
    }

    #[test]
    fn une_liste_remplace_la_liste_entiere() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let existant = vec![(a, 1), (b, 2)];
        let mut n = 0;
        let mut nouvel_id = || {
            n += 1;
            c
        };
        // `a` inchangé, `b` modifié, une ligne ajoutée ; rien d'autre.
        let ops = differences(
            &existant,
            vec![(Some(a), 1), (Some(b), 3), (None, 4)],
            &mut nouvel_id,
        )
        .unwrap();
        assert_eq!(
            ops,
            vec![Operation::Modification(b, 3), Operation::Ajout(c, 4)]
        );
        // Liste vide : tout est retiré.
        let ops = differences(&existant, Vec::new(), &mut nouvel_id).unwrap();
        assert_eq!(ops, vec![Operation::Retrait(a), Operation::Retrait(b)]);
        // Ligne inconnue (d'un autre tiers ou d'un autre dossier) : absente.
        assert_eq!(
            differences(&existant, vec![(Some(Uuid::new_v4()), 1)], &mut nouvel_id),
            Err(ErreurApi::Introuvable)
        );
        // Ligne citée deux fois : 400.
        assert_eq!(
            differences(&existant, vec![(Some(a), 1), (Some(a), 1)], &mut nouvel_id),
            Err(ErreurApi::RequeteInvalide)
        );
        // Même liste : aucune opération.
        assert_eq!(
            differences(&existant, vec![(Some(a), 1), (Some(b), 2)], &mut nouvel_id),
            Ok(Vec::new())
        );
    }

    #[test]
    fn identifiants_reperes_par_leur_type() {
        let (r, n) = (Uuid::new_v4(), Uuid::new_v4());
        let existant = vec![
            tiers::Identifiant {
                id: r,
                type_identifiant: "RCCM".to_owned(),
                valeur: "1".to_owned(),
            },
            tiers::Identifiant {
                id: n,
                type_identifiant: "NINEA".to_owned(),
                valeur: "2".to_owned(),
            },
        ];
        let nouveau = Uuid::new_v4();
        let demande: BTreeMap<String, String> = [
            ("RCCM".to_owned(), "1".to_owned()),
            ("AUTRE".to_owned(), "3".to_owned()),
        ]
        .into_iter()
        .collect();
        let ops = differences_identifiants(&existant, &demande, &mut || nouveau);
        assert_eq!(
            ops,
            vec![
                (
                    "AUTRE".to_owned(),
                    Operation::Ajout(nouveau, "3".to_owned())
                ),
                ("NINEA".to_owned(), Operation::Retrait(n)),
            ]
        );
    }

    #[test]
    fn champs_modifies_par_leur_nom() {
        let a = Adresse {
            ville: Some("Dakar".to_owned()),
            pays: Some("SN".to_owned()),
            ..Adresse::default()
        };
        let b = Adresse {
            ville: Some("Thiès".to_owned()),
            pays: Some("SN".to_owned()),
            rue: Some("Rue 1".to_owned()),
            ..Adresse::default()
        };
        assert_eq!(champs_adresse(&a, &b), ["rue", "ville"]);
        // Le changement du pays d'une adresse est journalisé (ADR 0031 point 2).
        let c = Adresse {
            pays: Some("ML".to_owned()),
            ..a.clone()
        };
        assert_eq!(champs_adresse(&a, &c), ["pays"]);
    }

    #[test]
    fn corps_de_la_modification() {
        let c: CorpsModification = corps(br#"{"devise":null}"#).unwrap();
        assert_eq!(c.devise, ChampTexte::Efface);
        assert!(!c.est_vide());
        let c: CorpsModification = corps(b"{}").unwrap();
        assert!(c.est_vide());
        // L'archivage passe par sa route : `actif` n'est plus un champ de la modification.
        assert!(corps::<CorpsModification>(br#"{"actif":false}"#).is_err());
        // Code immuable : refusé (champ inconnu). Type et compte collectif : admis par le corps,
        // contrôlés ensuite (contrôle croisé du référentiel).
        assert!(corps::<CorpsModification>(br#"{"code":"X"}"#).is_err());
        let c: CorpsModification =
            corps(br#"{"type":"fournisseur","compte_collectif":"401"}"#).unwrap();
        assert!(!c.est_vide());
    }

    fn fiche_de(nom: &str, identifiants: &[(&str, &str)]) -> FicheTiers {
        FicheTiers {
            entete: EnteteTiers {
                id: Uuid::new_v4(),
                code: "T000001".to_owned(),
                nom: nom.to_owned(),
                genre: TypeTiers::Client,
                compte_collectif: "411".to_owned(),
                actif: true,
                devise: None,
                assujetti_tva: false,
                soumis_retenue: false,
                motif_archivage: None,
                archive_le: None,
                condition_reglement: None,
            },
            identifiants: identifiants
                .iter()
                .map(|(t, v)| tiers::Identifiant {
                    id: Uuid::new_v4(),
                    type_identifiant: (*t).to_owned(),
                    valeur: (*v).to_owned(),
                })
                .collect(),
            adresses: Vec::new(),
            contacts: Vec::new(),
        }
    }

    #[test]
    fn avertissements_de_fusion_comme_tryton() {
        let codes = |a: &[Avertissement]| -> Vec<(&str, Option<String>)> {
            a.iter().map(|a| (a.code, a.genre.clone())).collect()
        };
        // Même nom, même NINEA (blancs et casse ignorés) : aucun avertissement.
        let a = fiche_de("Diop SARL", &[("NINEA", "0012345 2g3")]);
        let b = fiche_de("Diop SARL", &[("NINEA", "00123452G3")]);
        assert_eq!(avertissements_fusion(&a, &b), Vec::<Avertissement>::new());
        // Noms différents ; NINEA différent ; RCCM chez un seul des deux.
        let c = fiche_de("Diop", &[("NINEA", "999"), ("RCCM", "SN-1")]);
        assert_eq!(
            codes(&avertissements_fusion(&a, &c)),
            [
                ("noms_differents", None),
                ("identifiants_differents", Some("NINEA".to_owned())),
                ("identifiants_differents", Some("RCCM".to_owned())),
            ]
        );
    }

    #[test]
    fn delai_de_retention_apres_la_derniere_ecriture() {
        use time::macros::date;
        // Dix ans révolus : écoulé le jour anniversaire, pas la veille.
        assert!(delai_ecoule(
            date!(2016 - 03 - 15),
            10,
            date!(2026 - 03 - 15)
        ));
        assert!(!delai_ecoule(
            date!(2016 - 03 - 15),
            10,
            date!(2026 - 03 - 14)
        ));
        // 29 février sans équivalent : le 1er mars (convention de la rétention des pièces).
        assert!(!delai_ecoule(
            date!(2016 - 02 - 29),
            10,
            date!(2026 - 02 - 28)
        ));
        assert!(delai_ecoule(
            date!(2016 - 02 - 29),
            10,
            date!(2026 - 03 - 01)
        ));
        // Une rétention relevée (réglage d'instance) allonge le délai.
        assert!(!delai_ecoule(
            date!(2016 - 03 - 15),
            12,
            date!(2026 - 03 - 15)
        ));
    }

    #[test]
    fn corps_de_fusion_et_de_rupture() {
        assert!(corps::<CorpsFusion>(br#"{"cible":"x","motif":"Doublon"}"#).is_ok());
        assert!(corps::<CorpsFusion>(br#"{"motif":"Doublon"}"#).is_err());
        assert!(corps::<CorpsFusion>(br#"{"cible":"x","motif":"m","force":true}"#).is_err());
        assert!(corps::<CorpsRupture>(br#"{"motif":"Erreur"}"#).is_ok());
        // Anonymisation : une étape nommée, aucun passage en force (ADR 0031 point 7).
        assert!(corps::<CorpsAnonymisation>(br#"{"etape":"contact"}"#).is_ok());
        assert!(corps::<CorpsAnonymisation>(b"{}").is_err());
        assert!(corps::<CorpsAnonymisation>(br#"{"etape":"complete","force":true}"#).is_err());
        assert_eq!(
            EtapeAnonymisation::parse("complete"),
            Some(EtapeAnonymisation::Complete)
        );
        assert_eq!(EtapeAnonymisation::parse("tout"), None);
    }

    #[test]
    fn pagination_et_filtres_des_tiers() {
        let id = Uuid::new_v4();
        let page = |apres, limite, filtre| ParametresListe {
            apres,
            limite,
            filtre,
        };
        assert_eq!(
            parametres_liste(None),
            Ok(page(None, PAGE_PAR_DEFAUT, tiers::FiltreTiers::default()))
        );
        assert_eq!(
            parametres_liste(Some(&format!("apres={id}&limite=3"))),
            Ok(page(Some(id), 3, tiers::FiltreTiers::default()))
        );
        // Texte encodé en URL (`+` et `%XX`), actifs, type.
        assert_eq!(
            parametres_liste(Some("q=S%C3%A9n%C3%A9+Bois&actif=false&type=fournisseur")),
            Ok(page(
                None,
                PAGE_PAR_DEFAUT,
                tiers::FiltreTiers {
                    texte: Some("Séné Bois".to_owned()),
                    actif: Some(false),
                    genre: Some(TypeTiers::Fournisseur),
                }
            ))
        );
        let trop_long = format!("q={}", "a".repeat(NOM_MAX + 1));
        for invalide_ in [
            "limite=0",
            "limite=201",
            "apres=x",
            "limite=1&limite=2",
            "autre=1",
            "limite",
            "q=",
            "q=%20%20",
            "q=%0A",
            "q=%E2%80%AE",
            "q=%FF",
            "q=%2",
            "q=a&q=b",
            "actif=1",
            "actif=true&actif=false",
            "type=inconnu",
            "type=client&type=client",
            trop_long.as_str(),
        ] {
            assert_eq!(
                parametres_liste(Some(invalide_)),
                Err(ErreurApi::RequeteInvalide),
                "{invalide_}"
            );
        }
        // Aussi long qu'un nom : admis.
        assert!(parametres_liste(Some(&format!("q={}", "a".repeat(NOM_MAX)))).is_ok());
    }
}
