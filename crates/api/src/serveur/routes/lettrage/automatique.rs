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
//!   1057`). Le crate pur la normalise et écarte les références trop courtes (réglage
//!   d'instance `reference_min`, 3 caractères par défaut).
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
//! L'application **calcule d'abord, sans verrou** (lecture seule : le budget de la page n'est
//! jamais dépensé sous un verrou), puis prend le dossier `FOR SHARE` (le paramétrage, publié sous
//! `FOR NO KEY UPDATE`, est relu et doit être inchangé), le compte puis les tiers `FOR SHARE`
//! (rang 3 : tiers bruts **et** résolus, si bien qu'aucune fusion ne change un groupe), puis le
//! compteur du compte (rang 7). Sous les verrous, chaque groupe est **revalidé** : résolution et
//! tiers rattachés relus, lignes ouvertes, résiduels et échéances identiques au calcul (sinon la
//! proposition est écartée, `perimees`). Une proposition dont une ligne est dans un exercice clos
//! n'est jamais appliquée (le lettrage serait définitif, ADR 0032 amendement du 2026-11-29) : elle
//! reste proposée avec l'avertissement `lettrage_non_rompable`.
//!
//! # Pagination (F2.16)
//! Par groupes (tiers résolus) : `apres=<tiers>|aucun` (le groupe sans tiers vient d'abord),
//! `limite` de 1 à 500 (100 par défaut), ou `tiers=<id>` pour un seul groupe ; au plus
//! `budget_page` évaluations par règle et par page (la page est raccourcie, le curseur `suivant`
//! reprend) et `lignes_ouvertes_max` lignes ouvertes (409 `lettrage_trop_volumineux`) : réglages
//! d'instance [`ReglagesLettrage`].

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use compta_core::{
    Bornes, DeviseTenue, IdLigne, NumeroCompte, Origine, Proposition, Propositions, Regle,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{
    Charge, LigneLue, RefLigne, VueLien, VueRefLigne, VueReferenceCompte, conflit,
    controler_compteur, donnee, echeances_effectives, lire_charge, nom_origine, officiel,
    rebatir_avec_references, sans_parametres, texte_decimal, validation, vue_ref,
};
use crate::base::audit::PorteeAudit;
use crate::base::lettrage::automatique::{self as base_auto, NouvellesRegles, ReglesLues};
use crate::base::lettrage::{self as base, tiers_rattaches, tiers_resolus};
use crate::base::validation::verrouiller_comptes_et_tiers;
use crate::base::{IdDossier, TransactionTenant};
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

/// Réglages d'instance du lettrage automatique (`Reglages::lettrage`), ajustables comme les
/// autres limites de l'instance ; les valeurs par défaut sont documentées sur [`Default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReglagesLettrage {
    /// Évaluations au plus par règle et par page (F2.16) : une page compte au plus
    /// `budget_page / budget` groupes, chaque groupe gardant tout son budget (le résultat d'un
    /// groupe ne dépend donc pas de la page).
    pub budget_page: u64,
    /// Lignes ouvertes au plus examinées par page (F2.16) ; au-delà, 409
    /// `lettrage_trop_volumineux`.
    pub lignes_ouvertes_max: usize,
    /// Longueur minimale d'une référence (libellé normalisé) pour la règle 1, en caractères
    /// (`compta_core::Bornes::avec_reference_min`).
    pub reference_min: usize,
}

impl Default for ReglagesLettrage {
    /// 10 000 000 évaluations par page (100 groupes au budget par défaut ; mesure : 100 000
    /// évaluations épuisées en 0,05 à 0,16 s en build de débogage), 20 000 lignes ouvertes par
    /// page, références de 3 caractères au moins (`compta_core::lettrage::REFERENCE_LONGUEUR_MIN`).
    fn default() -> Self {
        Self {
            budget_page: 10_000_000,
            lignes_ouvertes_max: 20_000,
            reference_min: compta_core::lettrage::REFERENCE_LONGUEUR_MIN,
        }
    }
}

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

    /// Groupes au plus par page pour ce budget (réglage `budget_page`), au moins un.
    fn groupes_par_page(&self, demandes: usize, reglages: &ReglagesLettrage) -> usize {
        let plafond =
            usize::try_from(reglages.budget_page / self.bornes.budget()).unwrap_or(usize::MAX);
        demandes.min(plafond).max(1)
    }

    /// Bornes du calcul : celles du dossier, et la longueur minimale de référence de l'instance.
    fn bornes_du_calcul(&self, reglages: &ReglagesLettrage) -> Result<Bornes, ErreurApi> {
        self.bornes
            .avec_reference_min(reglages.reference_min)
            .map_err(|_| donnee())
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
    max: usize,
) -> Result<(Vec<LigneLue>, BTreeMap<RefLigne, String>), ErreurApi> {
    let borne = i64::try_from(max.saturating_add(1)).map_err(|_| donnee())?;
    let lues = base_auto::lignes_ouvertes(tx, compte_id, tiers, sans_tiers, borne).await?;
    if lues.len() > max {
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
    reglages: &ReglagesLettrage,
) -> Result<(Vec<LigneLue>, BTreeMap<RefLigne, String>), ErreurApi> {
    if let Some(r) = g.resolu
        && tiers_rattaches(tx, r).await? != g.bruts
    {
        return Err(perimee());
    }
    let (groupe, references) = ouvertes(
        tx,
        compte_id,
        &g.bruts,
        g.resolu.is_none(),
        reglages.lignes_ouvertes_max,
    )
    .await?;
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
/// verrous ? Rend le registre pour l'inscription. Un seul groupe : au plus trois fois le budget
/// du dossier (0,05 à 0,16 s mesurées en build de débogage pour un budget épuisé).
pub(super) async fn verifier_proposition(
    charge: Charge,
    g: &Groupe,
    selection: &[IdLigne],
    reglages: &ReglagesLettrage,
) -> Result<Charge, ErreurApi> {
    let (charge, propositions) = calculer(charge, g.regles.bornes_du_calcul(reglages)?).await?;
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
pub(super) enum Apres {
    /// Premier groupe.
    Debut,
    /// Après le groupe de ce tiers résolu (`None` : le groupe sans tiers).
    Groupe(Option<Uuid>),
}

/// Page demandée : groupes après `apres`, au plus `limite` ; ou le seul groupe du tiers `tiers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Page {
    apres: Apres,
    limite: usize,
    tiers: Option<Uuid>,
}

impl Page {
    /// Première page, au plus `limite` groupes.
    pub(super) const fn premiere(limite: usize) -> Self {
        Self {
            apres: Apres::Debut,
            limite,
            tiers: None,
        }
    }

    /// Page qui suit le curseur `suivant` rendu par la page précédente.
    pub(super) fn apres(suivant: &str, limite: usize) -> Result<Self, ErreurApi> {
        Ok(Self {
            apres: Apres::Groupe(curseur(suivant)?),
            limite,
            tiers: None,
        })
    }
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

/// Registre rebâti des lignes ouvertes des tiers `bruts` (et sans tiers si `sans_tiers`), avec
/// échéances effectives au jour `date` et références ; rend aussi les échéances (empreinte).
#[allow(clippy::too_many_arguments)]
async fn charger_lignes(
    tx: &mut TransactionTenant,
    tenue: DeviseTenue,
    numero: &NumeroCompte,
    compte_id: Uuid,
    bruts: &[Uuid],
    sans_tiers: bool,
    date: Date,
    reglages: &ReglagesLettrage,
) -> Result<(Charge, BTreeMap<RefLigne, Date>), ErreurApi> {
    let (lignes, references) = ouvertes(
        tx,
        compte_id,
        bruts,
        sans_tiers,
        reglages.lignes_ouvertes_max,
    )
    .await?;
    let echeances = echeances_effectives(tx, &lignes, date).await?;
    let lue = lire_charge(tx, compte_id, lignes).await?;
    let charge = rebatir_avec_references(lue, tenue, numero, &echeances, &references)?;
    Ok((charge, echeances))
}

/// Empreinte des groupes d'un registre : pour chaque tiers résolu, ses lignes ouvertes avec leur
/// résiduel et leur échéance effective. Deux registres de même empreinte pour un groupe donnent
/// les mêmes propositions pour ce groupe (calcul déterministe, références immuables).
type Empreinte = BTreeMap<Option<String>, Vec<(RefLigne, Decimal, Option<Date>)>>;

fn empreinte(
    charge: &Charge,
    echeances: &BTreeMap<RefLigne, Date>,
) -> Result<Empreinte, ErreurApi> {
    let mut e = Empreinte::new();
    for l in charge.registre.lignes() {
        let residuel = charge.registre.residuel(l.id()).ok_or_else(donnee)?;
        if residuel > Decimal::ZERO {
            let r = charge.reference(l.id())?;
            e.entry(l.tiers().map(ToString::to_string))
                .or_default()
                .push((r, residuel, echeances.get(&r).copied()));
        }
    }
    Ok(e)
}

/// Exercices clos du dossier : une proposition qui touche une de leurs lignes donnerait un
/// lettrage qu'on ne peut plus rompre (ADR 0032, amendement du 2026-11-29 du point 5).
fn non_rompable(
    charge: &Charge,
    p: &Proposition,
    clos: &[(Date, Date)],
) -> Result<bool, ErreurApi> {
    for id in p.lignes() {
        let r = charge.reference(*id)?;
        let date = charge.lignes.get(&r).map(|l| l.date).ok_or_else(donnee)?;
        if clos
            .iter()
            .any(|(debut, fin)| *debut <= date && date <= *fin)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Calcul d'une page, **sans verrou** (lecture seule) : sélection des groupes, registre, échéances
/// et propositions.
struct Calcul {
    sel: Selection,
    charge: Charge,
    echeances: BTreeMap<RefLigne, Date>,
    propositions: Propositions,
}

#[allow(clippy::too_many_arguments)]
async fn calculer_page(
    tx: &mut TransactionTenant,
    tenue: DeviseTenue,
    numero: &NumeroCompte,
    compte_id: Uuid,
    p: Page,
    regles: &Regles,
    date: Date,
    reglages: &ReglagesLettrage,
) -> Result<Calcul, ErreurApi> {
    let sel = selection(tx, compte_id, p).await?;
    let (charge, echeances) = charger_lignes(
        tx,
        tenue,
        numero,
        compte_id,
        &sel.bruts(),
        sel.groupes.contains_key(&None),
        date,
        reglages,
    )
    .await?;
    let (charge, propositions) = calculer(charge, regles.bornes_du_calcul(reglages)?).await?;
    Ok(Calcul {
        sel,
        charge,
        echeances,
        propositions,
    })
}

/// Compte du chemin lettrable **automatiquement** : 404 s'il est absent du dossier, 422 s'il n'est
/// pas lettrable ou s'il est désigné comme compte d'attente des lignes de relevé.
async fn compte_du_chemin(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<(Uuid, NumeroCompte), ErreurApi> {
    let id = id_chemin(requete.chemin, "compte")?;
    let numero = base::numero_du_compte(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let numero = NumeroCompte::parse(&numero).map_err(|_| donnee())?;
    // Le compte d'attente désigné est lettrable à la main, jamais automatiquement : sans tiers, un
    // appariement par montant solderait à tort des attentes sans rapport (choix Sigma, ADR 0042).
    if !officiel()?.est_lettrable(&numero) || base::compte_designe_attente(tx, id).await? {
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
    /// `lettrage_non_rompable` si une ligne est dans un exercice clos : jamais appliquée
    /// automatiquement, seulement validée à la main.
    avertissements: Vec<&'static str>,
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

fn vue_proposition(
    charge: &Charge,
    p: &Proposition,
    clos: &[(Date, Date)],
) -> Result<VueProposition, ErreurApi> {
    Ok(VueProposition {
        avertissements: if non_rompable(charge, p, clos)? {
            vec!["lettrage_non_rompable"]
        } else {
            Vec::new()
        },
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
    let reglages = requete.lettrage;
    p.limite = regles.groupes_par_page(p.limite, reglages);
    let date = super::jour_du_dossier(dossier, requete)?;
    let Calcul {
        sel,
        charge,
        propositions,
        ..
    } = calculer_page(tx, tenue, &numero, compte_id, p, &regles, date, reglages).await?;
    let clos = base_auto::exercices_clos(tx).await?;
    let vue = VuePropositions {
        compte: VueReferenceCompte {
            id: compte_id.to_string(),
            numero: numero.to_string(),
        },
        version_regles: regles.version,
        propositions: regles
            .retenues(&propositions)
            .map(|x| vue_proposition(&charge, x, &clos))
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
    /// Propositions écartées : une ligne dans un exercice clos (lettrage non rompable, à
    /// valider à la main).
    non_rompables: usize,
    /// Propositions écartées : leur groupe a changé entre le calcul et les verrous.
    perimees: usize,
    suivant: Option<String>,
}

/// Ce que l'application d'une page a inscrit.
pub(super) struct Appliquee {
    pub(super) version_regles: i32,
    /// Lettrages inscrits.
    lettrages: Vec<VueLettrageAutomatique>,
    /// Groupes de la page.
    pub(super) groupes: usize,
    /// Propositions écartées : une ligne dans un exercice clos.
    pub(super) non_rompables: usize,
    /// Propositions écartées : leur groupe a changé entre le calcul et les verrous.
    pub(super) perimees: usize,
    /// Curseur de la page suivante.
    pub(super) suivant: Option<String>,
    /// Traces d'audit : chaque lettrage, puis le résumé de la page.
    pub(super) traces: Vec<Trace>,
}

impl Appliquee {
    /// Nombre de lettrages inscrits.
    pub(super) fn nombre(&self) -> usize {
        self.lettrages.len()
    }
}

/// Circonstances d'une application : celles de la requête (route `…/application`) ou celles du
/// travailleur (événements, acteur « système », [`super::evenements`]).
pub(super) struct Circonstances<'a> {
    pub(super) dossier: IdDossier,
    pub(super) tenue: DeviseTenue,
    /// Jour du dossier (date des lettrages).
    pub(super) date: Date,
    /// Instant de l'opération.
    pub(super) instant: OffsetDateTime,
    pub(super) reglages: &'a ReglagesLettrage,
}

/// Applique **une page** de propositions du compte, origine `automatique`, si le paramètre du
/// dossier l'autorise (409 `lettrage_automatique_desactive` sinon). Commun à la route et aux
/// événements : mêmes règles, mêmes verrous (ADR 0032 point 8), mêmes gardes (exercices clos
/// exclus, groupe revalidé sous les verrous). L'audit n'est pas inscrit ici : l'appelant inscrit
/// les [`Appliquee::traces`] avec son acteur.
#[allow(clippy::too_many_lines)]
pub(super) async fn appliquer_page(
    tx: &mut TransactionTenant,
    c: &Circonstances<'_>,
    compte_id: Uuid,
    numero: &NumeroCompte,
    p: Page,
) -> Result<Appliquee, ErreurApi> {
    let Circonstances {
        dossier,
        tenue,
        date,
        instant,
        reglages,
    } = *c;
    let mut p = p;
    let regles = regles_du_dossier(tx).await?;
    if !regles.application_automatique {
        return Err(conflit(MotifConflit::LettrageAutomatiqueDesactive));
    }
    p.limite = regles.groupes_par_page(p.limite, reglages);

    // 1. Calcul **avant** les verrous (lecture seule) : le budget de la page n'est jamais
    // dépensé sous un verrou.
    let calcul = calculer_page(tx, tenue, numero, compte_id, p, &regles, date, reglages).await?;
    let avant = empreinte(&calcul.charge, &calcul.echeances)?;
    let clos = base_auto::exercices_clos(tx).await?;

    // 2. Verrous : dossier `FOR SHARE` (le paramétrage, publié sous `FOR NO KEY UPDATE`, ne
    // change plus), compte puis tiers bruts et résolus `FOR SHARE` (rang 3), compteur (rang 7).
    if !base_auto::partager_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let sous_verrou = regles_du_dossier(tx).await?;
    if !sous_verrou.application_automatique {
        return Err(conflit(MotifConflit::LettrageAutomatiqueDesactive));
    }
    if sous_verrou != regles {
        return Err(perimee());
    }
    let sel = &calcul.sel;
    verrouiller_comptes_et_tiers(tx, &[numero.to_string()], &sel.a_verrouiller()).await?;
    let mut compteur = base::verrouiller_compteur(tx, compte_id).await?;

    // 3. Relecture sous les verrous, comme la proposition validée (`lignes_du_groupe`) :
    // résolution des tiers, tiers rattachés, lignes ouvertes, résiduels et échéances.
    let relus = tiers_resolus(tx, &sel.bruts()).await?;
    for (resolu, bruts) in &sel.groupes {
        if bruts.iter().any(|b| relus.get(b) != resolu.as_ref()) {
            return Err(perimee());
        }
    }
    let mut bruts: BTreeSet<Uuid> = sel.bruts().into_iter().collect();
    for r in sel.groupes.keys().flatten() {
        bruts.extend(tiers_rattaches(tx, *r).await?);
    }
    let bruts: Vec<Uuid> = bruts.into_iter().collect();
    let (mut charge, echeances) = charger_lignes(
        tx,
        tenue,
        numero,
        compte_id,
        &bruts,
        sel.groupes.contains_key(&None),
        date,
        reglages,
    )
    .await?;
    controler_compteur(&compteur, &charge)?;
    let apres = empreinte(&charge, &echeances)?;

    // 4. Chaque proposition dont le groupe est inchangé (mêmes lignes ouvertes, résiduels et
    // échéances : même calcul) est inscrite par la fonction du lettrage manuel ; celles qui
    // touchent un exercice clos restent à valider à la main.
    let (mut lettrages, mut traces) = (Vec::new(), Vec::new());
    let (mut non_rompables, mut perimees) = (0, 0);
    for x in regles.retenues(&calcul.propositions) {
        let groupe = x.tiers().map(ToString::to_string);
        if avant.get(&groupe) != apres.get(&groupe) {
            perimees += 1;
            continue;
        }
        if non_rompable(&calcul.charge, x, &clos)? {
            non_rompables += 1;
            continue;
        }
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
        PorteeAudit::Dossier(dossier),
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
    resume
        .donnees
        .push(("non_rompables", non_rompables.to_string()));
    resume.donnees.push(("perimees", perimees.to_string()));
    traces.push(resume);
    Ok(Appliquee {
        version_regles: regles.version,
        lettrages,
        groupes: sel.groupes.len(),
        non_rompables,
        perimees,
        suivant: calcul.sel.suivant.clone(),
        traces,
    })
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
    let p = page_du_corps(&c)?;
    let (compte_id, numero) = compte_du_chemin(tx, requete).await?;
    let circonstances = Circonstances {
        dossier: dossier.id(),
        tenue: dossier.contexte().tenue()?,
        date: super::jour_du_dossier(dossier, requete)?,
        instant: requete.horloge.maintenant(),
        reglages: requete.lettrage,
    };
    let a = appliquer_page(tx, &circonstances, compte_id, &numero, p).await?;
    let vue = VueApplication {
        compte: VueReferenceCompte {
            id: compte_id.to_string(),
            numero: numero.to_string(),
        },
        version_regles: a.version_regles,
        date: interne::date(circonstances.date),
        origine: nom_origine(Origine::Automatique),
        lettrages: a.lettrages,
        non_rompables: a.non_rompables,
        perimees: a.perimees,
        suivant: a.suivant,
    };
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue)).into_response(),
        traces: a.traces,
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
        let r = ReglagesLettrage::default();
        assert_eq!(Regles::PAR_DEFAUT.groupes_par_page(500, &r), 100);
        assert_eq!(Regles::PAR_DEFAUT.groupes_par_page(7, &r), 7);
        let econome = Regles {
            bornes: Bornes::nouvelles(6, 1_000).unwrap(),
            ..Regles::PAR_DEFAUT
        };
        assert_eq!(econome.groupes_par_page(500, &r), 500);
        assert_eq!(Regles::depuis(None), Ok(Regles::PAR_DEFAUT));
    }
}
