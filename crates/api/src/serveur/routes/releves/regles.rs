//! Règles de suggestion des lignes de relevé et compte d'attente désigné (L3-22, PR 12b ; ADR
//! 0034 point 8, décision B4).
//!
//! # Règles (paramétrage : administrateur, valideur)
//! Règles **ordonnées** du dossier, **la première qui correspond l'emporte** : Tryton applique
//! les règles dans l'ordre et s'arrête à la première (`account_statement_rule/account.py:46-57`,
//! `break`) ; OCA trie par `sequence` (`account_reconcile_oca/models/account_reconcile_model.py:185`,
//! `query.order`). Critères (tous facultatifs ; une règle sans critère correspond à tout) :
//! - **compte de trésorerie** (Tryton `journal`, `:120` ; OCA `match_journal_ids`) ;
//! - **sens** : `entree` (montant positif) ou `sortie` (négatif) (ADR 0034 point 8) ;
//! - **montant** min et max, **signés**, bornes comprises, min ≤ max (Tryton `amount_low` et
//!   `amount_high`, `:79-94`, `:122-125` ; OCA compare aussi le montant signé, `:116-122`) ;
//! - **libellé** : `contient` et `ne_contient_pas` sans tenir compte de la casse, sur le libellé
//!   **ou** la référence de la ligne (OCA : `ILIKE` sur `payment_ref`, `transaction_details` et
//!   la `narration` de l'écriture, `account_reconcile_oca/models/account_reconcile_model.py:134-
//!   147` ; Odoo : « case insensitive », `account/models/account_reconcile_model.py:138-146` ;
//!   Sigma n'a pas de narration : libellé et référence) ; `expression` : expression régulière
//!   **linéaire et bornée** (`formats::motif`, F11.4), refusée à la création si elle dépasse la
//!   borne ou ne compile pas (Odoo ne contrôle que la syntaxe, `re.compile`, `:153-157`).
//!   *Choix Sigma* : l'expression tient compte de la casse, comme Tryton, qui la cherche dans la
//!   seule `description` de l'origine (`re.search`, `account.py:134`) ; OCA l'ignore (`~*`, sur
//!   les trois textes, `:148-154`) ; Sigma la cherche dans le libellé ou la référence ; `(?i)` la
//!   rend insensible.
//!
//! Effet : une **proposition de brouillon** (compte de contrepartie, tiers facultatif, libellé
//! facultatif) ; le journal est celui du compte de trésorerie (Tryton : journal du relevé).
//! **Aucune formule** (le `simple_eval` de Tryton, `:320-382`, n'est pas repris) : la
//! contrepartie porte le montant entier de la ligne. Les critères « tiers connu » et « référence
//! de facture » du plan relèvent des suggestions de rapprochement (spec §9.4, PR 13a).
//!
//! **Versionnées en ajout seul** comme les profils : la création publie la version 1, `…/versions`
//! la suivante (désactiver : `"actif": false`) ; au plus `regles_max` règles et
//! `regle_versions_max` versions (409). Une règle invalide : 422 `releve_regle_invalide` ou
//! `releve_regle_motif` ; un compte de contrepartie inconnu, inactif ou de regroupement : 422
//! des codes de la trésorerie.
//!
//! # Compte d'attente (B4)
//! `POST …/releves/compte-attente` `{"compte":"<numéro>"}` (paramétrage de la trésorerie :
//! « comptes désignés du dossier ») : désignation **obligatoire** avant la première proposition
//! sans règle (Odoo `account_journal.py:508-518`, Tryton `statement.py:596-614`), versionnée en
//! ajout seul. Le compte est un compte de mouvement actif du plan du dossier, **ni collectif ni
//! admis en journal de trésorerie** (les lignes d'attente n'ont pas de tiers :
//! `crates/syscohada/data/roles-comptes.toml`). La suggestion 4711 / 4712 reste une donnée de
//! `syscohada` (`Referentiel::roles_de_comptes`), jamais appliquée d'office ni écrite ici.

use std::str::FromStr;
use std::sync::OnceLock;

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::NumeroCompte;
use formats::motif::{BornesMotif, ErreurMotif, Motif};
use integrite::Empreinte;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use syscohada::RoleCompte;
use uuid::Uuid;

use super::import::decimal_strict;
use super::{decimal, donnee, empreinte_lue, entier, instant, refus};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::referentiel::{ReferentielDossier, charger};
use crate::base::releves::import::{self as base, NouvelleRegle, RegleLue};
use crate::base::tresorerie;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, MotifReleve, MotifValidation};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::{parametres, valeur};
use crate::serveur::routes::{Requete, Resultat};

/// Longueur maximale d'un nom de règle et d'un texte de libellé, en caractères.
const TEXTE_MAX: usize = 200;
/// Page de la liste des règles, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 100;
const PAGE_MAX: u64 = 100;

// --- Définition d'une règle (donnée validée) --------------------------------------------------

/// Sens d'une ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sens {
    /// Montant positif (entrée d'argent).
    Entree,
    /// Montant négatif (sortie d'argent).
    Sortie,
}

/// Mode du critère de libellé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModeLibelle {
    /// Contient, sans tenir compte de la casse.
    Contient,
    /// Ne contient pas, sans tenir compte de la casse.
    NeContientPas,
    /// Expression régulière linéaire et bornée.
    Expression,
}

/// Critère de libellé.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CritereLibelle {
    pub(crate) mode: ModeLibelle,
    pub(crate) valeur: String,
}

/// Effet d'une règle : la contrepartie proposée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Effet {
    /// Numéro du compte de contrepartie (plan du dossier).
    pub(crate) compte: String,
    /// Tiers de la contrepartie.
    #[serde(default)]
    pub(crate) tiers: Option<Uuid>,
    /// Libellé du brouillon (à défaut, celui de la ligne).
    #[serde(default)]
    pub(crate) libelle: Option<String>,
}

/// Définition d'une règle : critères et effet. Forme JSON canonique stockée (ordre des champs
/// fixe, absents en `null`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    #[serde(default)]
    pub(crate) compte_tresorerie: Option<Uuid>,
    #[serde(default)]
    pub(crate) sens: Option<Sens>,
    #[serde(default)]
    pub(crate) montant_min: Option<String>,
    #[serde(default)]
    pub(crate) montant_max: Option<String>,
    #[serde(default)]
    pub(crate) libelle: Option<CritereLibelle>,
    pub(crate) effet: Effet,
}

/// Règle prête à l'emploi : définition contrôlée, montants lus, motif compilé.
#[derive(Debug, Clone)]
pub(crate) struct Regle {
    pub(crate) id: Uuid,
    pub(crate) version: i32,
    pub(crate) definition: Definition,
    min: Option<Decimal>,
    max: Option<Decimal>,
    motif: Option<Motif>,
}

/// Ce qu'une règle regarde d'une ligne.
pub(crate) struct LigneRegardee<'a> {
    pub(crate) compte_tresorerie: Uuid,
    pub(crate) montant: Decimal,
    pub(crate) libelle: &'a str,
    pub(crate) reference: Option<&'a str>,
}

/// Texte court sûr : 1 à 200 caractères après retrait des espaces de bord, sans caractère de
/// contrôle ni de format.
fn texte_court(t: &str) -> Option<String> {
    let t = t.trim();
    (!t.is_empty() && t.chars().count() <= TEXTE_MAX && crate::pieces::texte_sur(t))
        .then(|| t.to_owned())
}

fn invalide() -> ErreurApi {
    refus(MotifReleve::RegleInvalide, None)
}

impl Regle {
    /// Contrôle de forme d'une définition (sans la base) : montants, bornes, libellé, motif.
    pub(crate) fn preparer(
        id: Uuid,
        version: i32,
        definition: Definition,
        bornes: &BornesMotif,
    ) -> Result<Self, ErreurApi> {
        let lire = |m: &Option<String>| {
            m.as_deref()
                .map(|t| decimal_strict(t).ok_or_else(invalide))
                .transpose()
        };
        let (min, max) = (
            lire(&definition.montant_min)?,
            lire(&definition.montant_max)?,
        );
        if let (Some(a), Some(b)) = (min, max)
            && a > b
        {
            return Err(invalide());
        }
        let motif = match &definition.libelle {
            None => None,
            Some(c) => {
                if c.valeur.is_empty()
                    || c.valeur.chars().count() > TEXTE_MAX
                    || !crate::pieces::texte_sur(&c.valeur)
                {
                    return Err(invalide());
                }
                match c.mode {
                    ModeLibelle::Expression => Some(
                        Motif::compiler(&c.valeur, bornes)
                            .map_err(|_: ErreurMotif| refus(MotifReleve::RegleMotif, None))?,
                    ),
                    ModeLibelle::Contient | ModeLibelle::NeContientPas => None,
                }
            }
        };
        if let Some(l) = &definition.effet.libelle
            && texte_court(l).as_deref() != Some(l.as_str())
        {
            return Err(invalide());
        }
        NumeroCompte::parse(&definition.effet.compte).map_err(|_| invalide())?;
        Ok(Self {
            id,
            version,
            definition,
            min,
            max,
            motif,
        })
    }

    /// Vrai si la règle correspond à la ligne (tous ses critères).
    pub(crate) fn correspond(&self, l: &LigneRegardee<'_>) -> bool {
        let d = &self.definition;
        if d.compte_tresorerie
            .is_some_and(|c| c != l.compte_tresorerie)
        {
            return false;
        }
        match d.sens {
            Some(Sens::Entree) if l.montant <= Decimal::ZERO => return false,
            Some(Sens::Sortie) if l.montant >= Decimal::ZERO => return false,
            _ => {}
        }
        if self.min.is_some_and(|m| l.montant < m) || self.max.is_some_and(|m| l.montant > m) {
            return false;
        }
        let Some(c) = &d.libelle else {
            return true;
        };
        let textes = [Some(l.libelle), l.reference];
        let contient = || {
            let aiguille = c.valeur.to_lowercase();
            textes
                .iter()
                .flatten()
                .any(|t| t.to_lowercase().contains(&aiguille))
        };
        match (c.mode, &self.motif) {
            (ModeLibelle::Contient, _) => contient(),
            (ModeLibelle::NeContientPas, _) => !contient(),
            (ModeLibelle::Expression, Some(m)) => textes.iter().flatten().any(|t| m.correspond(t)),
            (ModeLibelle::Expression, None) => false,
        }
    }
}

/// Première règle qui correspond (dans l'ordre donné, celui de l'application).
pub(crate) fn premiere<'a>(regles: &'a [Regle], ligne: &LigneRegardee<'_>) -> Option<&'a Regle> {
    regles.iter().find(|r| r.correspond(ligne))
}

/// Règle stockée, relue : empreinte vérifiée, définition revalidée (une ligne altérée : 500).
pub(crate) fn regle_stockee(lu: &RegleLue, bornes: &BornesMotif) -> Result<Regle, ErreurApi> {
    if Empreinte::calculer(lu.definition.as_bytes()) != empreinte_lue(&lu.empreinte)? {
        return Err(donnee());
    }
    let definition: Definition = serde_json::from_str(&lu.definition).map_err(|_| donnee())?;
    Regle::preparer(lu.id, lu.version, definition, bornes).map_err(|_| donnee())
}

/// Règles actives du dossier, dans l'ordre d'application.
pub(crate) async fn regles_actives(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Vec<Regle>, ErreurApi> {
    base::lister_regles(tx, true, None, requete.releves.regles_max)
        .await?
        .iter()
        .map(|r| regle_stockee(r, &requete.releves.bornes_motif))
        .collect()
}

// --- Contrôles de la base ----------------------------------------------------------------------

/// Compte de mouvement actif du plan du dossier : identifiant et numéro ; sinon 422 des codes de
/// la trésorerie.
pub(crate) fn compte_du_plan(
    r: &ReferentielDossier,
    numero: &str,
) -> Result<(Uuid, NumeroCompte), ErreurApi> {
    let numero = NumeroCompte::parse(numero).map_err(|_| invalide())?;
    let validation = |motif| ErreurApi::Validation { motif, ligne: None };
    r.etat()
        .plan
        .compte_de_mouvement_actif(&numero)
        .map_err(|e| {
            validation(match e {
                compta_core::ErreurPlan::Inactif(_) => MotifValidation::CompteInactif,
                compta_core::ErreurPlan::Regroupement(_) => MotifValidation::CompteDeRegroupement,
                _ => MotifValidation::CompteInconnu,
            })
        })?;
    let id = r.id_compte(&numero).ok_or_else(donnee)?;
    Ok((id, numero))
}

// --- Routes des règles ------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRegle {
    nom: String,
    rang: u32,
    #[serde(default = "vrai")]
    actif: bool,
    regle: Definition,
}

const fn vrai() -> bool {
    true
}

#[derive(Debug, Serialize)]
struct VueRegle {
    id: String,
    version: i32,
    rang: i32,
    actif: bool,
    nom: String,
    regle: Definition,
    empreinte: String,
    cree_par: String,
    cree_le: String,
}

fn vue_regle(lu: &RegleLue) -> Result<VueRegle, ErreurApi> {
    Ok(VueRegle {
        id: lu.id.to_string(),
        version: lu.version,
        rang: lu.rang,
        actif: lu.actif,
        nom: lu.nom.clone(),
        regle: serde_json::from_str(&lu.definition).map_err(|_| donnee())?,
        empreinte: empreinte_lue(&lu.empreinte)?.to_string(),
        cree_par: lu.cree_par.to_string(),
        cree_le: interne::instant(lu.cree_le),
    })
}

#[derive(Debug, Serialize)]
struct VuePageRegles {
    regles: Vec<VueRegle>,
    suivant: Option<String>,
}

/// `GET …/releves/regles[?apres=&limite=]` : dernière version de chaque règle, actives ou non,
/// dans l'ordre d'application.
pub(crate) async fn lister(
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
    let regles = base::lister_regles(tx, false, apres, limite).await?;
    let suivant = (regles.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| regles.last().map(|r| r.id.to_string()))
        .flatten();
    let vue = VuePageRegles {
        regles: regles.iter().map(vue_regle).collect::<Result<_, _>>()?,
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

/// Création (version 1) ou version suivante d'une règle, sous le verrou du dossier (nombre de
/// règles et numéro de version relus sous ce verrou).
pub(crate) async fn publier_regle(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    nouvelle_version: bool,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(c) =
        Json::<CorpsRegle>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let nom = texte_court(&c.nom).ok_or_else(invalide)?;
    let rang = i32::try_from(c.rang)
        .ok()
        .filter(|r| (1..=100_000).contains(r))
        .ok_or_else(invalide)?;
    let reglages = requete.releves;
    // Contrôle de forme, puis de la base : compte de trésorerie du dossier, contrepartie et tiers
    // du référentiel.
    Regle::preparer(Uuid::nil(), 1, c.regle.clone(), &reglages.bornes_motif)?;
    if let Some(t) = c.regle.compte_tresorerie {
        tresorerie::lire(tx, t, false).await?.ok_or_else(invalide)?;
    }
    let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
    compte_du_plan(&r, &c.regle.effet.compte)?;
    if let Some(t) = c.regle.effet.tiers
        && !r.etat().tiers.contains_key(&t)
    {
        return Err(invalide());
    }
    let definition = serde_json::to_string(&c.regle).map_err(|_| donnee())?;
    let empreinte = Empreinte::calculer(definition.as_bytes());
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let (id, precedente) = if nouvelle_version {
        let id = id_chemin(requete.chemin, "regle")?;
        let derniere = base::lire_regle(tx, id, None)
            .await?
            .ok_or(ErreurApi::Introuvable)?;
        if derniere.version >= reglages.regle_versions_max {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::RegleReleveVersionsMax,
                nombre: u32::try_from(reglages.regle_versions_max).ok(),
            });
        }
        (id, Some(derniere))
    } else {
        if base::nombre_de_regles(tx).await? >= reglages.regles_max {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::RegleReleveMax,
                nombre: u32::try_from(reglages.regles_max).ok(),
            });
        }
        (Uuid::new_v4(), None)
    };
    let version = precedente
        .as_ref()
        .map_or(Ok(1), |p| p.version.checked_add(1).ok_or_else(donnee))?;
    base::inserer_regle(
        tx,
        &NouvelleRegle {
            id,
            version,
            rang,
            actif: c.actif,
            nom: &nom,
            definition: &definition,
            empreinte: empreinte.octets(),
            cree_le: instant(requete),
        },
    )
    .await?;
    let lu = base::lire_regle(tx, id, Some(version))
        .await?
        .ok_or_else(donnee)?;
    // Audit : identifiant, version, rang, état et empreinte ; ni le nom ni les critères.
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "regle_releve", id);
    let avant = precedente.as_ref();
    trace.champs.push((
        "version",
        avant.map(|p| p.version.to_string()),
        Some(version.to_string()),
    ));
    trace.champs.push((
        "rang",
        avant.map(|p| p.rang.to_string()),
        Some(rang.to_string()),
    ));
    trace.champs.push((
        "actif",
        avant.map(|p| p.actif.to_string()),
        Some(c.actif.to_string()),
    ));
    trace.champs.push((
        "empreinte",
        avant
            .map(|p| empreinte_lue(&p.empreinte).map(|e| e.to_string()))
            .transpose()?,
        Some(empreinte.to_string()),
    ));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue_regle(&lu)?)).into_response(),
        traces: vec![trace],
    })
}

// --- Compte d'attente -------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueCompteAttente {
    role: &'static str,
    designe: Option<VueDesignation>,
    /// Comptes suggérés par les données de `syscohada` (à confirmer par l'expert-comptable),
    /// jamais appliqués d'office.
    suggestions: Vec<VueSuggestion>,
    a_confirmer_par: &'static str,
}

#[derive(Debug, Serialize)]
struct VueDesignation {
    version: i32,
    compte: String,
    cree_par: String,
    cree_le: String,
}

#[derive(Debug, Serialize)]
struct VueSuggestion {
    numero: String,
    intitule: String,
    source: String,
}

/// Rôles de comptes des données de `syscohada`, chargés une fois.
pub(crate) fn roles() -> Result<&'static syscohada::RolesComptes, ErreurApi> {
    static ROLES: OnceLock<Option<syscohada::RolesComptes>> = OnceLock::new();
    ROLES
        .get_or_init(|| {
            syscohada::Referentiel::officiel()
                .and_then(|r| r.roles_de_comptes())
                .ok()
        })
        .as_ref()
        .ok_or_else(donnee)
}

fn vue_compte_attente(d: Option<&base::DesignationLue>) -> Result<VueCompteAttente, ErreurApi> {
    let def = roles()?
        .definition(RoleCompte::AttenteReleve)
        .ok_or_else(donnee)?;
    Ok(VueCompteAttente {
        role: RoleCompte::AttenteReleve.code(),
        designe: d.map(|d| VueDesignation {
            version: d.version,
            compte: d.numero.clone(),
            cree_par: d.cree_par.to_string(),
            cree_le: interne::instant(d.cree_le),
        }),
        suggestions: def
            .suggestions()
            .iter()
            .map(|s| VueSuggestion {
                numero: s.numero().to_string(),
                intitule: s.intitule().to_owned(),
                source: s.source().to_owned(),
            })
            .collect(),
        a_confirmer_par: match def.a_confirmer_par() {
            syscohada::Confirmation::ExpertComptable => "expert_comptable",
            syscohada::Confirmation::Fiscaliste => "fiscaliste",
        },
    })
}

/// `GET …/releves/compte-attente` : désignation en vigueur et suggestions des données.
pub(crate) async fn lire_compte_attente(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let d = base::designation(tx, RoleCompte::AttenteReleve.code()).await?;
    Ok(Resultat::lecture(
        Json(vue_compte_attente(d.as_ref())?).into_response(),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsDesignation {
    compte: String,
}

/// `POST …/releves/compte-attente` `{"compte":"<numéro>"}` : version suivante de la désignation,
/// sous le verrou du dossier.
pub(crate) async fn designer_compte_attente(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(c) = Json::<CorpsDesignation>::from_bytes(requete.corps)
        .map_err(|_| ErreurApi::RequeteInvalide)?;
    let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
    let (compte_id, numero) = compte_du_plan(&r, &c.compte)?;
    let compte = r
        .etat()
        .plan
        .compte_de_mouvement_actif(&numero)
        .map_err(|_| donnee())?;
    if compte.est_collectif() || compte.est_admis_en_journal_de_tresorerie() {
        return Err(refus(MotifReleve::CompteAttenteInvalide, None));
    }
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let role = RoleCompte::AttenteReleve.code();
    let avant = base::designation(tx, role).await?;
    if avant.as_ref().is_some_and(|a| a.compte_id == compte_id) {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::AucunChangement,
            nombre: None,
        });
    }
    let version = avant
        .as_ref()
        .map_or(Ok(1), |a| a.version.checked_add(1).ok_or_else(donnee))?;
    base::inserer_designation(tx, role, version, compte_id, instant(requete)).await?;
    let lu = base::designation(tx, role).await?.ok_or_else(donnee)?;
    // Audit : le rôle, la version et le numéro du compte (donnée du plan, non personnelle).
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "compte_role_dossier",
        dossier.id().uuid(),
    );
    trace.donnees.push(("role", role.to_owned()));
    trace.champs.push((
        "version",
        avant.as_ref().map(|a| a.version.to_string()),
        Some(version.to_string()),
    ));
    trace.champs.push((
        "compte",
        avant.as_ref().map(|a| a.numero.clone()),
        Some(numero.to_string()),
    ));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue_compte_attente(Some(&lu))?)).into_response(),
        traces: vec![trace],
    })
}

/// Montant d'une ligne lu en base (texte décimal exact).
pub(crate) fn montant(texte: &str) -> Result<Decimal, ErreurApi> {
    Decimal::from_str(texte).map_err(|_| donnee())
}

/// Texte décimal normalisé (sans zéro final).
pub(crate) fn texte_montant(d: Decimal) -> String {
    decimal(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BORNES: BornesMotif = BornesMotif {
        longueur_source: 256,
        taille_programme: 1 << 16,
    };

    fn regle(json: &str) -> Result<Regle, ErreurApi> {
        let d: Definition = serde_json::from_str(json).unwrap();
        Regle::preparer(Uuid::new_v4(), 1, d, &BORNES)
    }

    fn ligne(montant: i64, libelle: &'static str) -> LigneRegardee<'static> {
        LigneRegardee {
            compte_tresorerie: Uuid::nil(),
            montant: Decimal::from(montant),
            libelle,
            reference: Some("REF-42"),
        }
    }

    /// Effet sur un compte de mouvement du référentiel officiel (aucun numéro écrit ici).
    fn effet() -> String {
        let modele = crate::base::referentiel::Modele::officiel().unwrap();
        let numero = modele
            .etat()
            .plan
            .comptes()
            .find(|c| {
                modele
                    .etat()
                    .plan
                    .compte_de_mouvement_actif(c.numero())
                    .is_ok()
            })
            .unwrap()
            .numero()
            .to_string();
        format!(r#""effet":{{"compte":"{numero}"}}"#)
    }

    #[test]
    fn criteres_de_tryton_et_d_oca() {
        let e = effet();
        let r = regle(&format!(
            r#"{{"sens":"sortie","montant_min":"-5000","montant_max":"-1",
                "libelle":{{"mode":"contient","valeur":"frais"}},{e}}}"#
        ))
        .unwrap();
        assert!(r.correspond(&ligne(-2500, "=FRAIS TENUE")));
        assert!(!r.correspond(&ligne(-6000, "FRAIS")), "sous le minimum");
        assert!(!r.correspond(&ligne(2500, "FRAIS")), "sens");
        assert!(!r.correspond(&ligne(-2500, "Virement")), "libellé");
        // La référence compte aussi (OCA : payment_ref ou transaction_details).
        let r = regle(&format!(
            r#"{{"libelle":{{"mode":"contient","valeur":"ref-4"}},{e}}}"#
        ))
        .unwrap();
        assert!(r.correspond(&ligne(1, "Virement")));
        let r = regle(&format!(
            r#"{{"libelle":{{"mode":"ne_contient_pas","valeur":"ref-4"}},{e}}}"#
        ))
        .unwrap();
        assert!(!r.correspond(&ligne(1, "Virement")));
        // Expression : casse respectée, sauf `(?i)` (choix Sigma, comme Tryton).
        let r = regle(&format!(
            r#"{{"libelle":{{"mode":"expression","valeur":"^VIR\\s"}},{e}}}"#
        ))
        .unwrap();
        assert!(r.correspond(&ligne(1, "VIR SEPA")));
        assert!(!r.correspond(&ligne(1, "vir sepa")));
        // Sans critère : correspond à tout.
        assert!(
            regle(&format!("{{{e}}}"))
                .unwrap()
                .correspond(&ligne(0, ""))
        );
    }

    #[test]
    fn premiere_regle_qui_correspond() {
        let e = effet();
        let a = regle(&format!(r#"{{"sens":"entree",{e}}}"#)).unwrap();
        let b = regle(&format!("{{{e}}}")).unwrap();
        let regles = [a.clone(), b.clone()];
        assert_eq!(premiere(&regles, &ligne(5, "x")).unwrap().id, a.id);
        assert_eq!(premiere(&regles, &ligne(-5, "x")).unwrap().id, b.id);
        assert!(premiere(&regles[..1], &ligne(-5, "x")).is_none());
    }

    #[test]
    fn regles_invalides_refusees() {
        let e = effet();
        let code = |r: Result<Regle, ErreurApi>| r.unwrap_err().code();
        assert_eq!(
            code(regle(&format!(
                r#"{{"montant_min":"10","montant_max":"1",{e}}}"#
            ))),
            "releve_regle_invalide"
        );
        assert_eq!(
            code(regle(&format!(r#"{{"montant_min":"1e3",{e}}}"#))),
            "releve_regle_invalide"
        );
        assert_eq!(
            code(regle(&format!(
                r#"{{"libelle":{{"mode":"expression","valeur":"(a"}},{e}}}"#
            ))),
            "releve_regle_motif"
        );
        assert_eq!(
            code(regle(&format!(
                r#"{{"libelle":{{"mode":"expression","valeur":"\\w{{1000}}\\w{{1000}}"}},{e}}}"#
            ))),
            "releve_regle_motif"
        );
        assert_eq!(
            code(regle(&format!(
                r#"{{"libelle":{{"mode":"contient","valeur":"a{bidi}b"}},{e}}}"#,
                bidi = '\u{202E}'
            ))),
            "releve_regle_invalide"
        );
        assert_eq!(
            code(regle(r#"{"effet":{"compte":"abc"}}"#)),
            "releve_regle_invalide"
        );
        assert!(serde_json::from_str::<Definition>(r#"{"formule":"x",""#).is_err());
        assert!(serde_json::from_str::<Definition>(&format!(r#"{{{e},"formule":"1"}}"#)).is_err());
    }
}
