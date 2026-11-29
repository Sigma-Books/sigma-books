//! Lettrage automatique (L3-19, PR 9b de `docs/lots/L3.md` ; ADR 0032 point 7 ; spec §10.1).
//!
//! # Règles : celles de `compta-core`, en proposition
//! Les propositions sont calculées par le crate pur (`RegistreLettrage::proposer`), dans l'ordre
//! de la spec : (1) **référence**, (2) **montant exact** avec candidat unique **réciproque**,
//! (3) **combinaison bornée** (lignes et budget d'évaluations, F2.16). Ce module ne fait que
//! relire les lignes ouvertes, rebâtir le registre et présenter le résultat ; il ne décide rien.
//! Aucune règle n'évalue de code (Tryton `simple_eval` non repris).
//!
//! - **Référence d'une ligne** : le libellé de son écriture (choix Sigma : une écriture validée
//!   n'a pas d'autre texte libre ; OCA compare la référence du relevé à `payment_reference`, `ref`
//!   et `name` de l'écriture, `account_reconcile_oca/models/account_bank_statement_line.py:1040-
//!   1057`). Le crate pur la normalise et écarte les références de moins de trois caractères.
//! - **Montant exact** et **combinaison** : choix Sigma (spec §10.1) ; aucun moteur n'apparie
//!   par montant exact (le `COUNT(*) = 1` d'OCA, `:1059`, porte sur la référence).
//!
//! # Paramétrage du dossier (`regle_lettrage`, migration `0530`)
//! Versionné en **ajout seul** ; la dernière version fait foi ; sans version, valeurs par défaut
//! (combinaison active, 6 lignes, 100 000 évaluations, application automatique **désactivée** :
//! spec §10.1). Les bornes ne dépassent jamais les valeurs initiales de l'ADR 0032 point 7.
//!
//! # Application
//! - **Proposition validée** : la route de lettrage manuel (`"proposition": true`) refait le
//!   calcul du groupe (compte, tiers résolu) **sous les verrous** et n'accepte qu'une sélection
//!   égale à une proposition (409 `lettrage_proposition_perimee` sinon) ; origine
//!   `proposition_validee`.
//! - **Application automatique** (`…/application`, si le paramètre l'autorise : 409
//!   `lettrage_automatique_desactive` sinon) : chaque proposition de la page est inscrite par la
//!   même fonction que le lettrage manuel (`super::inscrire`), origine `automatique`, sans auteur
//!   (acteur `systeme`, ADR 0032 point 7) ; l'audit garde l'utilisateur qui l'a déclenchée (une
//!   entrée `lettrage_application` par appel, même sans lettrage, en plus de celle de chaque
//!   lettrage), comme
//!   l'option « automatique » de l'assistant de Tryton (`account/move.py:2412-2418`, `:2481-
//!   2491`), qui applique les suggestions sans les montrer.
//!
//! # Verrous (ADR 0032 point 8)
//! Compte puis tiers `FOR SHARE` (rang 3 : tiers bruts du groupe **et** tiers résolus, si bien
//! qu'aucune fusion ne change un groupe pendant le calcul), puis compteur du compte (rang 7).
//! La résolution est relue après les verrous : changée, la demande est refusée (409
//! `lettrage_proposition_perimee`).
//!
//! # Pagination (F2.16)
//! Par groupes (tiers résolus) : `apres=<tiers>|aucun` (le groupe sans tiers vient d'abord),
//! `limite` de 1 à 500 (100 par défaut), ou `tiers=<id>` pour un seul groupe ; au plus
//! [`BUDGET_PAGE`] évaluations par règle et par page (la page est raccourcie, le curseur
//! `suivant` reprend) et [`LIGNES_OUVERTES_MAX`] lignes ouvertes (409
//! `lettrage_trop_volumineux`).

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::{
    Bornes, DeviseTenue, IdLigne, NumeroCompte, Origine, Proposition, Propositions, Regle,
};
use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use super::{
    Charge, LigneLue, RefLigne, VueLien, VueRefLigne, VueReferenceCompte, conflit,
    controler_compteur, donnee, echeances_effectives, lire_charge, nom_origine, officiel,
    rebatir_avec_references, sans_parametres, texte_decimal, validation, vue_ref,
};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::lettrage::automatique::{self as base_auto, NouvellesRegles, ReglesLues};
use crate::base::lettrage::{self as base, tiers_rattaches, tiers_resolus};
use crate::base::validation::verrouiller_comptes_et_tiers;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, MotifValidation};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::{Requete, Resultat};

/// Versions au plus du paramétrage (contrainte de `0530`).
pub const VERSIONS_MAX: i32 = 100;
/// Groupes (tiers résolus) par page sans paramètre `limite`.
pub const GROUPES_DEFAUT: usize = 100;
/// Groupes au plus par page.
pub const GROUPES_MAX: usize = 500;
/// Lignes ouvertes au plus examinées par page (F2.16).
pub const LIGNES_OUVERTES_MAX: usize = 20_000;
/// Évaluations au plus par règle et par page (F2.16) : une page compte au plus
/// `BUDGET_PAGE / budget` groupes, chaque groupe gardant tout son budget (le résultat d'un groupe
/// ne dépend donc pas de la page). Mesure : 100 000 évaluations épuisées en 0,16 s (build de
/// débogage) ; avec le budget par défaut, 100 groupes par page au plus.
pub const BUDGET_PAGE: u64 = 10_000_000;

// --- Paramétrage ------------------------------------------------------------------------------

/// Paramétrage effectif du dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Regles {
    /// Version (0 : aucune publiée, valeurs par défaut).
    version: i32,
    combinaison: bool,
    bornes: Bornes,
    application_automatique: bool,
}

impl Regles {
    /// Valeurs par défaut (ADR 0032 point 7 ; spec §10.1 : application désactivée).
    const PAR_DEFAUT: Self = Self {
        version: 0,
        combinaison: true,
        bornes: Bornes::PAR_DEFAUT,
        application_automatique: false,
    };

    /// Groupes au plus par page pour ce budget ([`BUDGET_PAGE`]), au moins un.
    fn groupes_par_page(&self, demandes: usize) -> usize {
        let plafond = usize::try_from(BUDGET_PAGE / self.bornes.budget()).unwrap_or(usize::MAX);
        demandes.min(plafond).max(1)
    }

    /// Bornes admises : au plus les valeurs initiales de l'ADR (le dossier peut les abaisser).
    fn bornes(lignes_max: i64, budget: i64) -> Option<Bornes> {
        let plafond = Bornes::PAR_DEFAUT;
        let lignes = usize::try_from(lignes_max)
            .ok()
            .filter(|n| *n <= plafond.lignes_max())?;
        let budget = u64::try_from(budget)
            .ok()
            .filter(|b| *b <= plafond.budget())?;
        Bornes::nouvelles(lignes, budget).ok()
    }

    fn depuis(lu: Option<&ReglesLues>) -> Result<Self, ErreurApi> {
        let Some(l) = lu else {
            return Ok(Self::PAR_DEFAUT);
        };
        Ok(Self {
            version: l.version,
            combinaison: l.combinaison,
            bornes: Self::bornes(i64::from(l.lignes_max), i64::from(l.budget))
                .ok_or_else(donnee)?,
            application_automatique: l.application_automatique,
        })
    }

    /// Propositions retenues par ce paramétrage : la combinaison, dernière règle, est écartée si
    /// elle est désactivée (les règles 1 et 2 ne dépendent pas d'elle).
    fn retenues<'p>(&self, p: &'p Propositions) -> impl Iterator<Item = &'p Proposition> {
        let combinaison = self.combinaison;
        p.propositions()
            .iter()
            .filter(move |x| combinaison || x.regle() != Regle::Combinaison)
    }
}

async fn regles_du_dossier(tx: &mut TransactionTenant) -> Result<Regles, ErreurApi> {
    Regles::depuis(base_auto::regles(tx).await?.as_ref())
}

#[derive(Debug, Serialize)]
struct VueRegles {
    /// Dossier.
    id: String,
    version: i32,
    combinaison: bool,
    lignes_max: usize,
    budget: u64,
    application_automatique: bool,
    cree_par: Option<String>,
    cree_le: Option<String>,
}

fn vue_regles(dossier: &DossierAutorise, r: &Regles, lu: Option<&ReglesLues>) -> VueRegles {
    VueRegles {
        id: dossier.id().uuid().to_string(),
        version: r.version,
        combinaison: r.combinaison,
        lignes_max: r.bornes.lignes_max(),
        budget: r.bornes.budget(),
        application_automatique: r.application_automatique,
        cree_par: lu.map(|l| l.cree_par.to_string()),
        cree_le: lu.map(|l| interne::instant(l.cree_le)),
    }
}

/// `GET …/lettrage/regles` : dernière version du paramétrage (ou les valeurs par défaut).
pub(super) async fn lire_regles(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let lu = base_auto::regles(tx).await?;
    let r = Regles::depuis(lu.as_ref())?;
    Ok(Resultat::lecture(
        Json(vue_regles(dossier, &r, lu.as_ref())).into_response(),
    ))
}

/// Corps du paramétrage : la version complète à publier.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsRegles {
    combinaison: bool,
    lignes_max: i64,
    budget: i64,
    application_automatique: bool,
}

/// `POST …/lettrage/regles` : publie la version suivante, sous le verrou du dossier (numéro relu
/// sous ce verrou, comme les règles de relevé).
pub(super) async fn parametrer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let c: CorpsRegles = super::corps(requete.corps)?;
    let bornes = Regles::bornes(c.lignes_max, c.budget)
        .ok_or_else(|| validation(MotifValidation::LettrageReglesInvalides))?;
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let avant = base_auto::regles(tx).await?;
    let precedentes = Regles::depuis(avant.as_ref())?;
    if precedentes.version >= VERSIONS_MAX {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::LettrageReglesVersionsMax,
            nombre: u32::try_from(VERSIONS_MAX).ok(),
        });
    }
    let version = precedentes.version + 1;
    base_auto::inserer_regles(
        tx,
        &NouvellesRegles {
            version,
            combinaison: c.combinaison,
            lignes_max: i16::try_from(bornes.lignes_max()).map_err(|_| donnee())?,
            budget: i32::try_from(bornes.budget()).map_err(|_| donnee())?,
            application_automatique: c.application_automatique,
            cree_le: requete.horloge.maintenant(),
        },
    )
    .await?;
    let lu = base_auto::regles(tx).await?.ok_or_else(donnee)?;
    let r = Regles::depuis(Some(&lu))?;
    // Audit : le paramétrage, sans aucune valeur personnelle.
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "regle_lettrage",
        dossier.id().uuid(),
    );
    let a = avant.is_some().then_some(precedentes);
    let champ = |f: fn(&Regles) -> String| (a.as_ref().map(f), Some(f(&r)));
    for (nom, (x, y)) in [
        ("version", champ(|r| r.version.to_string())),
        ("combinaison", champ(|r| r.combinaison.to_string())),
        ("lignes_max", champ(|r| r.bornes.lignes_max().to_string())),
        ("budget", champ(|r| r.bornes.budget().to_string())),
        (
            "application_automatique",
            champ(|r| r.application_automatique.to_string()),
        ),
    ] {
        trace.champs.push((nom, x, y));
    }
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(vue_regles(dossier, &r, Some(&lu))),
        )
            .into_response(),
        traces: vec![trace],
    })
}

// --- Groupe d'une proposition validée -----------------------------------------------------------

/// Groupe (compte, tiers résolu) d'une sélection à valider comme proposition.
pub(super) struct Groupe {
    resolu: Option<Uuid>,
    /// Tiers dont le tiers résolu est `resolu` (triés), relus avant les verrous.
    bruts: Vec<Uuid>,
    regles: Regles,
}

impl Groupe {
    /// Tiers à verrouiller `FOR SHARE` (rang 3) : les tiers du groupe et le tiers résolu.
    pub(super) fn a_verrouiller(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.bruts.iter().copied().chain(self.resolu)
    }
}

/// Groupe de la sélection `lues` : tiers résolu de sa première ligne (des tiers différents sont
/// refusés ensuite par les contrôles du lettrage manuel), ses tiers rattachés, le paramétrage.
pub(super) async fn groupe_de_selection(
    tx: &mut TransactionTenant,
    lues: &[LigneLue],
) -> Result<Groupe, ErreurApi> {
    let premier = lues.first().and_then(|l| l.tiers);
    let resolu = match premier {
        None => None,
        Some(t) => Some(*tiers_resolus(tx, &[t]).await?.get(&t).ok_or_else(donnee)?),
    };
    let bruts = match resolu {
        None => Vec::new(),
        Some(r) => tiers_rattaches(tx, r).await?,
    };
    Ok(Groupe {
        resolu,
        bruts,
        regles: regles_du_dossier(tx).await?,
    })
}

fn perimee() -> ErreurApi {
    conflit(MotifConflit::LettragePropositionPerimee)
}

fn trop_volumineux() -> ErreurApi {
    conflit(MotifConflit::LettrageTropVolumineux)
}

/// Lignes ouvertes d'un compte pour les tiers `tiers` (et sans tiers si `sans_tiers`), bornées,
/// et leurs références (libellé de l'écriture).
async fn ouvertes(
    tx: &mut TransactionTenant,
    compte_id: Uuid,
    tiers: &[Uuid],
    sans_tiers: bool,
) -> Result<(Vec<LigneLue>, BTreeMap<RefLigne, String>), ErreurApi> {
    let borne = i64::try_from(LIGNES_OUVERTES_MAX + 1).map_err(|_| donnee())?;
    let lues = base_auto::lignes_ouvertes(tx, compte_id, tiers, sans_tiers, borne).await?;
    if lues.len() > LIGNES_OUVERTES_MAX {
        return Err(trop_volumineux());
    }
    let references = lues
        .iter()
        .map(|o| (o.ligne.reference(), o.libelle.clone()))
        .collect();
    Ok((lues.into_iter().map(|o| o.ligne).collect(), references))
}

/// Après les verrous : contrôle que le groupe n'a pas changé, puis ses lignes ouvertes, jointes à
/// la sélection `lues`, et leurs références.
pub(super) async fn lignes_du_groupe(
    tx: &mut TransactionTenant,
    g: &Groupe,
    compte_id: Uuid,
    lues: Vec<LigneLue>,
) -> Result<(Vec<LigneLue>, BTreeMap<RefLigne, String>), ErreurApi> {
    if let Some(r) = g.resolu
        && tiers_rattaches(tx, r).await? != g.bruts
    {
        return Err(perimee());
    }
    let (groupe, references) = ouvertes(tx, compte_id, &g.bruts, g.resolu.is_none()).await?;
    let mut lignes: BTreeMap<RefLigne, LigneLue> =
        lues.into_iter().map(|l| (l.reference(), l)).collect();
    for l in groupe {
        lignes.entry(l.reference()).or_insert(l);
    }
    Ok((lignes.into_values().collect(), references))
}

/// Calcul des propositions hors de la boucle asynchrone (F2.16).
async fn calculer(charge: Charge, bornes: Bornes) -> Result<(Charge, Propositions), ErreurApi> {
    tokio::task::spawn_blocking(move || {
        let p = charge.registre.proposer(&bornes);
        (charge, p)
    })
    .await
    .map_err(|_| donnee())
}

/// La sélection (triée) est-elle une proposition des règles du dossier, recalculée sous les
/// verrous ? Rend le registre pour l'inscription.
pub(super) async fn verifier_proposition(
    charge: Charge,
    g: &Groupe,
    selection: &[IdLigne],
) -> Result<Charge, ErreurApi> {
    let (charge, propositions) = calculer(charge, g.regles.bornes).await?;
    let mut voulue = selection.to_vec();
    voulue.sort_unstable();
    if g.regles
        .retenues(&propositions)
        .any(|p| p.lignes() == voulue.as_slice())
    {
        Ok(charge)
    } else {
        Err(perimee())
    }
}

// --- Pages de propositions ------------------------------------------------------------------------

/// Début d'une page de groupes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Apres {
    /// Premier groupe.
    Debut,
    /// Après le groupe de ce tiers résolu (`None` : le groupe sans tiers).
    Groupe(Option<Uuid>),
}

/// Page demandée : groupes après `apres`, au plus `limite` ; ou le seul groupe du tiers `tiers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Page {
    apres: Apres,
    limite: usize,
    tiers: Option<Uuid>,
}

fn curseur(v: &str) -> Result<Option<Uuid>, ErreurApi> {
    if v == "aucun" {
        Ok(None)
    } else {
        Uuid::try_parse(v)
            .map(Some)
            .map_err(|_| ErreurApi::RequeteInvalide)
    }
}

fn limite(n: usize) -> Result<usize, ErreurApi> {
    if (1..=GROUPES_MAX).contains(&n) {
        Ok(n)
    } else {
        Err(ErreurApi::RequeteInvalide)
    }
}

/// `apres=<tiers>|aucun`, `limite=<1…500>`, `tiers=<id>` (sans `apres`), chacun au plus une
/// fois ; tout autre paramètre : 400.
fn page(parametres: Option<&str>) -> Result<Page, ErreurApi> {
    let mut p = Page {
        apres: Apres::Debut,
        limite: GROUPES_DEFAUT,
        tiers: None,
    };
    let mut vus = BTreeSet::new();
    for paire in parametres
        .unwrap_or("")
        .split('&')
        .filter(|x| !x.is_empty())
    {
        let (cle, v) = paire.split_once('=').ok_or(ErreurApi::RequeteInvalide)?;
        if !vus.insert(cle) {
            return Err(ErreurApi::RequeteInvalide);
        }
        match cle {
            "apres" => p.apres = Apres::Groupe(curseur(v)?),
            "limite" => p.limite = limite(v.parse().map_err(|_| ErreurApi::RequeteInvalide)?)?,
            "tiers" => {
                p.tiers = Some(Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide)?);
            }
            _ => return Err(ErreurApi::RequeteInvalide),
        }
    }
    if p.tiers.is_some() && p.apres != Apres::Debut {
        return Err(ErreurApi::RequeteInvalide);
    }
    Ok(p)
}

/// Groupes d'une page : tiers résolu → tiers bruts à lignes ouvertes ; curseur suivant.
struct Selection {
    groupes: BTreeMap<Option<Uuid>, Vec<Uuid>>,
    suivant: Option<String>,
}

impl Selection {
    fn bruts(&self) -> Vec<Uuid> {
        self.groupes.values().flatten().copied().collect()
    }

    /// Tiers bruts et résolus, à verrouiller.
    fn a_verrouiller(&self) -> Vec<Uuid> {
        self.groupes
            .keys()
            .flatten()
            .copied()
            .chain(self.bruts())
            .collect()
    }
}

async fn selection(
    tx: &mut TransactionTenant,
    compte_id: Uuid,
    p: Page,
) -> Result<Selection, ErreurApi> {
    if let Some(t) = p.tiers {
        crate::base::tiers::lire_entete(tx, t)
            .await?
            .ok_or(ErreurApi::Introuvable)?;
        let resolu = *tiers_resolus(tx, &[t]).await?.get(&t).ok_or_else(donnee)?;
        let bruts = tiers_rattaches(tx, resolu).await?;
        return Ok(Selection {
            groupes: BTreeMap::from([(Some(resolu), bruts)]),
            suivant: None,
        });
    }
    let ouverts = base_auto::tiers_ouverts(tx, compte_id).await?;
    let bruts: Vec<Uuid> = ouverts.iter().flatten().copied().collect();
    let resolus = tiers_resolus(tx, &bruts).await?;
    let mut tous: BTreeMap<Option<Uuid>, Vec<Uuid>> = BTreeMap::new();
    for o in ouverts {
        match o {
            None => {
                tous.entry(None).or_default();
            }
            Some(t) => tous
                .entry(Some(*resolus.get(&t).ok_or_else(donnee)?))
                .or_default()
                .push(t),
        }
    }
    let mut restants = tous
        .into_iter()
        .filter(|(k, _)| match p.apres {
            Apres::Debut => true,
            Apres::Groupe(a) => *k > a,
        })
        .map(|(k, mut v)| {
            v.sort_unstable();
            (k, v)
        });
    let groupes: BTreeMap<_, _> = restants.by_ref().take(p.limite).collect();
    let suivant = restants.next().and_then(|_| {
        groupes.keys().next_back().map(|k| match k {
            None => "aucun".to_owned(),
            Some(t) => t.to_string(),
        })
    });
    Ok(Selection { groupes, suivant })
}

/// Registre des lignes ouvertes des groupes de la page, rebâti avec échéances et références.
async fn charger_page(
    tx: &mut TransactionTenant,
    tenue: DeviseTenue,
    numero: &NumeroCompte,
    compte_id: Uuid,
    sel: &Selection,
    date: Date,
) -> Result<Charge, ErreurApi> {
    let (lignes, references) =
        ouvertes(tx, compte_id, &sel.bruts(), sel.groupes.contains_key(&None)).await?;
    let echeances = echeances_effectives(tx, &lignes, date).await?;
    let lue = lire_charge(tx, compte_id, lignes).await?;
    rebatir_avec_references(lue, tenue, numero, &echeances, &references)
}

/// Compte lettrable du chemin : 404 s'il est absent du dossier, 422 s'il n'est pas lettrable.
async fn compte_du_chemin(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<(Uuid, NumeroCompte), ErreurApi> {
    let id = id_chemin(requete.chemin, "compte")?;
    let numero = base::numero_du_compte(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let numero = NumeroCompte::parse(&numero).map_err(|_| donnee())?;
    if !officiel()?.est_lettrable(&numero) {
        return Err(validation(MotifValidation::LettrageCompteNonLettrable));
    }
    Ok((id, numero))
}

const fn nom_regle(r: Regle) -> &'static str {
    match r {
        Regle::Reference => "reference",
        Regle::MontantExact => "montant_exact",
        Regle::Combinaison => "combinaison",
    }
}

#[derive(Debug, Serialize)]
struct VueProposition {
    regle: &'static str,
    tiers: Option<String>,
    lignes: Vec<VueRefLigne>,
    liens: Vec<VueLien>,
}

#[derive(Debug, Serialize)]
struct VueAmbiguite {
    regle: &'static str,
    ligne: VueRefLigne,
    candidats: Vec<VueRefLigne>,
}

#[derive(Debug, Serialize)]
struct VueEvaluations {
    reference: u64,
    montant_exact: u64,
    combinaison: u64,
}

#[derive(Debug, Serialize)]
struct VueGroupe {
    tiers: Option<String>,
    evaluations: VueEvaluations,
    /// Budget épuisé : la recherche du groupe est incomplète.
    epuise: bool,
}

#[derive(Debug, Serialize)]
struct VuePropositions {
    compte: VueReferenceCompte,
    /// Version du paramétrage appliquée (0 : valeurs par défaut).
    version_regles: i32,
    propositions: Vec<VueProposition>,
    ambiguites: Vec<VueAmbiguite>,
    groupes: Vec<VueGroupe>,
    suivant: Option<String>,
}

fn refs(charge: &Charge, ids: &[IdLigne]) -> Result<Vec<VueRefLigne>, ErreurApi> {
    ids.iter()
        .map(|id| charge.reference(*id).map(vue_ref))
        .collect()
}

fn vue_proposition(charge: &Charge, p: &Proposition) -> Result<VueProposition, ErreurApi> {
    Ok(VueProposition {
        regle: nom_regle(p.regle()),
        tiers: p.tiers().map(ToString::to_string),
        lignes: refs(charge, p.lignes())?,
        liens: p
            .liens()
            .iter()
            .map(|k| {
                Ok(VueLien {
                    debit: vue_ref(charge.reference(k.debit())?),
                    credit: vue_ref(charge.reference(k.credit())?),
                    montant: texte_decimal(k.montant()),
                })
            })
            .collect::<Result<_, ErreurApi>>()?,
    })
}

/// `GET …/lettrage/comptes/{compte}/propositions` : propositions d'une page de groupes, sans
/// rien inscrire (lecture, aucune trace).
pub(super) async fn proposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let mut p = page(requete.parametres)?;
    let (compte_id, numero) = compte_du_chemin(tx, requete).await?;
    let tenue = dossier.contexte().tenue()?;
    let regles = regles_du_dossier(tx).await?;
    p.limite = regles.groupes_par_page(p.limite);
    let sel = selection(tx, compte_id, p).await?;
    let date = super::jour_du_dossier(dossier, requete)?;
    let charge = charger_page(tx, tenue, &numero, compte_id, &sel, date).await?;
    let (charge, propositions) = calculer(charge, regles.bornes).await?;
    let vue = VuePropositions {
        compte: VueReferenceCompte {
            id: compte_id.to_string(),
            numero: numero.to_string(),
        },
        version_regles: regles.version,
        propositions: regles
            .retenues(&propositions)
            .map(|x| vue_proposition(&charge, x))
            .collect::<Result<_, _>>()?,
        ambiguites: propositions
            .ambiguites()
            .iter()
            .map(|a| {
                Ok(VueAmbiguite {
                    regle: nom_regle(a.regle()),
                    ligne: vue_ref(charge.reference(a.ligne())?),
                    candidats: refs(&charge, a.candidats())?,
                })
            })
            .collect::<Result<_, ErreurApi>>()?,
        groupes: propositions
            .groupes()
            .iter()
            .map(|g| VueGroupe {
                tiers: g.tiers().map(ToString::to_string),
                evaluations: VueEvaluations {
                    reference: g.evaluations(Regle::Reference),
                    montant_exact: g.evaluations(Regle::MontantExact),
                    combinaison: g.evaluations(Regle::Combinaison),
                },
                epuise: g.epuise(),
            })
            .collect(),
        suivant: sel.suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

/// Corps de l'application automatique : la page (mêmes règles que les paramètres de lecture).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsApplication {
    apres: Option<String>,
    limite: Option<usize>,
    tiers: Option<String>,
}

fn page_du_corps(c: &CorpsApplication) -> Result<Page, ErreurApi> {
    let p = Page {
        apres: match c.apres.as_deref() {
            None => Apres::Debut,
            Some(v) => Apres::Groupe(curseur(v)?),
        },
        limite: c.limite.map_or(Ok(GROUPES_DEFAUT), limite)?,
        tiers: c
            .tiers
            .as_deref()
            .map(|t| Uuid::try_parse(t).map_err(|_| ErreurApi::RequeteInvalide))
            .transpose()?,
    };
    if p.tiers.is_some() && p.apres != Apres::Debut {
        return Err(ErreurApi::RequeteInvalide);
    }
    Ok(p)
}

#[derive(Debug, Serialize)]
struct VueLettrageAutomatique {
    id: String,
    lettre: String,
    regle: &'static str,
    liens: Vec<VueLien>,
}

#[derive(Debug, Serialize)]
struct VueApplication {
    compte: VueReferenceCompte,
    version_regles: i32,
    date: String,
    origine: &'static str,
    lettrages: Vec<VueLettrageAutomatique>,
    suivant: Option<String>,
}

/// `POST …/lettrage/comptes/{compte}/application` : inscrit chaque proposition de la page,
/// origine `automatique`, si le paramètre du dossier l'autorise.
pub(super) async fn appliquer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    sans_parametres(requete)?;
    let c: CorpsApplication = if requete.corps.is_empty() {
        CorpsApplication::default()
    } else {
        super::corps(requete.corps)?
    };
    let mut p = page_du_corps(&c)?;
    let (compte_id, numero) = compte_du_chemin(tx, requete).await?;
    let tenue = dossier.contexte().tenue()?;
    let regles = regles_du_dossier(tx).await?;
    if !regles.application_automatique {
        return Err(conflit(MotifConflit::LettrageAutomatiqueDesactive));
    }
    p.limite = regles.groupes_par_page(p.limite);
    let sel = selection(tx, compte_id, p).await?;

    // Verrous : compte puis tiers `FOR SHARE` (rang 3), compteur (rang 7) ; puis la résolution
    // des tiers de la page est relue : changée entre-temps, la page est périmée.
    verrouiller_comptes_et_tiers(tx, &[numero.to_string()], &sel.a_verrouiller()).await?;
    let mut compteur = base::verrouiller_compteur(tx, compte_id).await?;
    let relus = tiers_resolus(tx, &sel.bruts()).await?;
    for (resolu, bruts) in &sel.groupes {
        if bruts.iter().any(|b| relus.get(b) != resolu.as_ref()) {
            return Err(perimee());
        }
    }
    let date = super::jour_du_dossier(dossier, requete)?;
    let charge = charger_page(tx, tenue, &numero, compte_id, &sel, date).await?;
    controler_compteur(&compteur, &charge)?;
    let (mut charge, propositions) = calculer(charge, regles.bornes).await?;

    let instant = requete.horloge.maintenant();
    let mut lettrages = Vec::new();
    let mut traces = Vec::new();
    for x in regles.retenues(&propositions) {
        let mut inscrit = super::inscrire(
            tx,
            dossier,
            &mut charge,
            &mut compteur,
            compte_id,
            x.lignes(),
            Origine::Automatique,
            date,
            instant,
        )
        .await?;
        inscrit
            .trace
            .donnees
            .push(("regle", nom_regle(x.regle()).to_owned()));
        inscrit
            .trace
            .donnees
            .push(("version_regles", regles.version.to_string()));
        lettrages.push(VueLettrageAutomatique {
            id: inscrit.id.to_string(),
            lettre: inscrit.lettre.to_string(),
            regle: nom_regle(x.regle()),
            liens: super::vues_liens(&inscrit.liens),
        });
        traces.push(inscrit.trace);
    }
    // Trace de l'application elle-même (même vide) : déclencheur, page et nombre de lettrages.
    let mut resume = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "lettrage_application",
        compte_id,
    );
    resume
        .donnees
        .push(("version_regles", regles.version.to_string()));
    resume
        .donnees
        .push(("groupes", sel.groupes.len().to_string()));
    resume
        .donnees
        .push(("lettrages", lettrages.len().to_string()));
    traces.push(resume);
    let vue = VueApplication {
        compte: VueReferenceCompte {
            id: compte_id.to_string(),
            numero: numero.to_string(),
        },
        version_regles: regles.version,
        date: interne::date(date),
        origine: nom_origine(Origine::Automatique),
        lettrages,
        suivant: sel.suivant,
    };
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue)).into_response(),
        traces,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_stricte() {
        let t = Uuid::new_v4();
        assert_eq!(
            page(None),
            Ok(Page {
                apres: Apres::Debut,
                limite: GROUPES_DEFAUT,
                tiers: None
            })
        );
        assert_eq!(
            page(Some(&format!("apres={t}&limite=5"))),
            Ok(Page {
                apres: Apres::Groupe(Some(t)),
                limite: 5,
                tiers: None
            })
        );
        assert_eq!(
            page(Some("apres=aucun")).unwrap().apres,
            Apres::Groupe(None)
        );
        for invalide in [
            "limite=0".to_owned(),
            "limite=501".to_owned(),
            "apres=x".to_owned(),
            "limite=1&limite=2".to_owned(),
            format!("tiers={t}&apres=aucun"),
            "autre=1".to_owned(),
            "limite".to_owned(),
        ] {
            assert_eq!(
                page(Some(&invalide)),
                Err(ErreurApi::RequeteInvalide),
                "{invalide}"
            );
        }
    }

    #[test]
    fn bornes_plafonnees_par_l_adr() {
        assert!(Regles::bornes(6, 100_000).is_some());
        assert!(Regles::bornes(2, 1).is_some());
        for (l, b) in [(7, 1), (1, 1), (6, 100_001), (6, 0), (-1, 5)] {
            assert!(Regles::bornes(l, b).is_none(), "{l} {b}");
        }
        const { assert!(!Regles::PAR_DEFAUT.application_automatique) };
        assert_eq!(Regles::PAR_DEFAUT.groupes_par_page(500), 100);
        assert_eq!(Regles::PAR_DEFAUT.groupes_par_page(7), 7);
        let econome = Regles {
            bornes: Bornes::nouvelles(6, 1_000).unwrap(),
            ..Regles::PAR_DEFAUT
        };
        assert_eq!(econome.groupes_par_page(500), 500);
        assert_eq!(Regles::depuis(None), Ok(Regles::PAR_DEFAUT));
    }
}
