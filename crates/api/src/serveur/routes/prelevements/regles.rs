//! Paramétrage de prélèvement des règles de suggestion et comptes désignés du dossier (L3-24 ;
//! ADR 0034 point 10, décision B5).
//!
//! # Paramétrage d'une règle (administrateur, valideur : `ParametrerReleves`)
//! `POST …/prelevements/regles/{regle}` publie la version suivante (la première : version 1) du
//! paramétrage de la règle de suggestion `{regle}` (`regle_releve`, PR 12b) :
//! `{"actif":true,"prelevements":[{"code":"…","role":"charge_prelevement","exoneration":null}],
//! "compte_frais":null}`.
//! - `code` : code **générique** du socle de `crates/fiscal` (`PRELEVEMENT_PAIEMENT_RECU`,
//!   `TAXE_TRANSFERT_ARGENT`) ; taux, plafond, assiette et exonérations viennent de la version
//!   des paramètres fiscaux de la date de chaque opération (ADR 0030), jamais du paramétrage ;
//! - `role` : rôle de compte du dossier qui porte la ligne du prélèvement dans le brouillon :
//!   `charge_prelevement` (le dossier supporte le prélèvement : marchand qui reçoit net, payeur
//!   de la taxe) ou `dette_collectee` (le dossier collecte et reverse : opérateur, banque) ; **le
//!   choix est celui du dossier**, aucune thèse n'est figée (B5) ;
//! - `exoneration` : code d'une exonération du paquet (`TAXE_TRANSFERT_ARGENT-3` : virements
//!   bancaires, CGI art. 397), déclarée pour les opérations que la règle reconnaît ; contrôlée
//!   contre les versions du pays du dossier ;
//! - `compte_frais` : compte du plan du dossier des frais de l'opérateur rattachés à une opération
//!   (la fiche 55 et le Guide p. 52 citent un compte de frais : il est **choisi** par le dossier,
//!   aucun numéro n'est écrit ici) ; ni collectif ni de trésorerie (ses lignes n'ont pas de tiers).
//!
//! Versionné en ajout seul, comme la règle : une version publiée ne change jamais ; désactiver
//! publie `"actif": false`. Au plus `regle_versions_max` versions (409).
//!
//! # Comptes désignés (administrateur, valideur : `ParametrerTresorerie`)
//! `GET …/prelevements/comptes` : désignations en vigueur des rôles `charge_prelevement` et
//! `dette_collectee`, sans suggestion (les données de `syscohada` n'en donnent **aucune** tant que
//! le fiscaliste n'a pas tranché : `roles-comptes.toml`). `POST …/prelevements/comptes`
//! `{"role":"…","compte":"<numéro>"}` publie la version suivante de la désignation
//! (`compte_role_dossier`, `0573`), sous le verrou du dossier. Le compte est un compte de
//! mouvement actif du plan du dossier, ni collectif ni admis en journal de trésorerie.

use std::collections::BTreeSet;

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use integrite::Empreinte;
use serde::{Deserialize, Serialize};
use syscohada::RoleCompte;
use uuid::Uuid;

use super::{donnee, empreinte_lue, entier, instant, refus};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::organisation::lire_contexte_du_dossier;
use crate::base::prelevements::{self as base, NouveauParametrage, ParametrageLu};
use crate::base::referentiel::{ReferentielDossier, charger};
use crate::base::releves::import as releves;
use crate::parametres_fiscaux::lire_propres;
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{ErreurApi, MotifConflit, MotifReleve};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::{parametres, valeur};
use crate::serveur::routes::releves::regles::compte_du_plan;
use crate::serveur::routes::{Requete, Resultat};

/// Prélèvements d'un paramétrage, au plus.
const PRELEVEMENTS_MAX: usize = 8;
/// Page de la liste des paramétrages, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 100;
const PAGE_MAX: u64 = 100;

/// Rôle de compte d'un prélèvement dans le brouillon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RolePrelevement {
    /// Le dossier supporte le prélèvement.
    ChargePrelevement,
    /// Le dossier collecte et reverse.
    DetteCollectee,
}

impl RolePrelevement {
    /// Rôle de compte de `syscohada`.
    pub(crate) const fn role(self) -> RoleCompte {
        match self {
            Self::ChargePrelevement => RoleCompte::ChargePrelevement,
            Self::DetteCollectee => RoleCompte::DetteCollectee,
        }
    }
}

/// Un prélèvement d'un paramétrage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrelevementRegle {
    /// Code générique du socle.
    pub(crate) code: String,
    /// Rôle de compte du dossier.
    pub(crate) role: RolePrelevement,
    /// Exonération déclarée.
    #[serde(default)]
    pub(crate) exoneration: Option<String>,
}

/// Paramétrage de prélèvement d'une règle : forme JSON canonique stockée (ordre des champs fixe,
/// absents en `null`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parametrage {
    /// Prélèvements, dans l'ordre donné.
    pub(crate) prelevements: Vec<PrelevementRegle>,
    /// Compte des frais de l'opérateur (numéro du plan du dossier).
    #[serde(default)]
    pub(crate) compte_frais: Option<String>,
}

fn invalide() -> ErreurApi {
    refus(MotifReleve::ReglePrelevementInvalide)
}

impl Parametrage {
    /// Contrôle de forme : 1 à 8 prélèvements de codes distincts du socle, exonération préfixée
    /// du code de son prélèvement, numéro de compte des frais bien formé.
    pub(crate) fn controler_forme(&self, socle: &fiscal::Socle) -> Result<(), ErreurApi> {
        if self.prelevements.is_empty() || self.prelevements.len() > PRELEVEMENTS_MAX {
            return Err(invalide());
        }
        let mut codes = BTreeSet::new();
        for p in &self.prelevements {
            if socle.prelevement(&p.code).is_none() || !codes.insert(p.code.as_str()) {
                return Err(invalide());
            }
            if let Some(e) = &p.exoneration {
                let suffixe = e
                    .strip_prefix(p.code.as_str())
                    .and_then(|r| r.strip_prefix('-'));
                let bon = suffixe.is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 8
                        && s.bytes().all(|o| o.is_ascii_alphanumeric() || o == b'_')
                });
                if !bon {
                    return Err(invalide());
                }
            }
        }
        if let Some(c) = &self.compte_frais {
            compta_core::NumeroCompte::parse(c).map_err(|_| invalide())?;
        }
        Ok(())
    }
}

/// Paramétrage stocké, relu : empreinte vérifiée, forme revalidée (une ligne altérée : 500).
pub(crate) fn parametrage_stocke(
    lu: &ParametrageLu,
    socle: &fiscal::Socle,
) -> Result<Parametrage, ErreurApi> {
    if Empreinte::calculer(lu.definition.as_bytes()) != empreinte_lue(&lu.empreinte)? {
        return Err(donnee());
    }
    let p: Parametrage = serde_json::from_str(&lu.definition).map_err(|_| donnee())?;
    p.controler_forme(socle).map_err(|_| donnee())?;
    Ok(p)
}

/// Compte désigné ou choisi pour une ligne sans tiers : compte de mouvement actif du plan, ni
/// collectif ni admis en journal de trésorerie. Rend son identifiant et son numéro.
fn compte_sans_tiers(r: &ReferentielDossier, numero: &str) -> Result<(Uuid, String), ErreurApi> {
    let (id, numero) = compte_du_plan(r, numero)?;
    let compte = r
        .etat()
        .plan
        .compte_de_mouvement_actif(&numero)
        .map_err(|_| donnee())?;
    if compte.est_collectif() || compte.est_admis_en_journal_de_tresorerie() {
        return Err(refus(MotifReleve::ComptePrelevementInvalide));
    }
    Ok((id, numero.to_string()))
}

// --- Routes du paramétrage ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsParametrage {
    #[serde(default = "vrai")]
    actif: bool,
    prelevements: Vec<PrelevementRegle>,
    #[serde(default)]
    compte_frais: Option<String>,
}

const fn vrai() -> bool {
    true
}

#[derive(Debug, Serialize)]
struct VueParametrage {
    /// Identifiant de la règle de suggestion.
    id: String,
    version: i32,
    actif: bool,
    parametrage: Parametrage,
    empreinte: String,
    cree_par: String,
    cree_le: String,
}

fn vue(lu: &ParametrageLu, socle: &fiscal::Socle) -> Result<VueParametrage, ErreurApi> {
    Ok(VueParametrage {
        id: lu.regle_id.to_string(),
        version: lu.version,
        actif: lu.actif,
        parametrage: parametrage_stocke(lu, socle)?,
        empreinte: empreinte_lue(&lu.empreinte)?.to_string(),
        cree_par: lu.cree_par.to_string(),
        cree_le: interne::instant(lu.cree_le),
    })
}

#[derive(Debug, Serialize)]
struct VuePage {
    parametrages: Vec<VueParametrage>,
    suivant: Option<String>,
}

/// `GET …/prelevements/regles[?apres=&limite=]` : dernière version du paramétrage de chaque
/// règle, actif ou non, par identifiant de règle.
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
    let socle = requete.registre_fiscal()?.socle();
    let liste = base::lister_parametrages(tx, false, apres, limite).await?;
    let suivant = (liste.len() == usize::try_from(limite).unwrap_or(usize::MAX))
        .then(|| liste.last().map(|p| p.regle_id.to_string()))
        .flatten();
    let page = VuePage {
        parametrages: liste
            .iter()
            .map(|p| vue(p, socle))
            .collect::<Result<_, _>>()?,
        suivant,
    };
    Ok(Resultat::lecture(Json(page).into_response()))
}

/// Exonération déclarée connue d'au moins une version du pays du dossier (paquet ou version
/// propre) pour ce prélèvement : une faute de frappe est refusée à la publication.
fn exoneration_connue(
    versions: &[&fiscal::ParametresFiscaux],
    code: &str,
    exoneration: &str,
) -> bool {
    versions.iter().any(|v| {
        v.prelevement(code)
            .is_some_and(|p| p.exonerations().iter().any(|x| x.code() == exoneration))
    })
}

/// `POST …/prelevements/regles/{regle}` : version suivante du paramétrage de la règle, sous le
/// verrou du dossier.
pub(super) async fn publier(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let regle = id_chemin(requete.chemin, "regle")?;
    let Json(c) = Json::<CorpsParametrage>::from_bytes(requete.corps)
        .map_err(|_| ErreurApi::RequeteInvalide)?;
    // La règle de suggestion existe dans le dossier (sinon 404, comme un identifiant inexistant).
    releves::lire_regle(tx, regle, None)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let registre = requete.registre_fiscal()?;
    let parametrage = Parametrage {
        prelevements: c.prelevements,
        compte_frais: c.compte_frais,
    };
    parametrage.controler_forme(registre.socle())?;
    // Exonérations : connues d'une version du pays du dossier.
    let contexte = lire_contexte_du_dossier(tx).await?;
    let propres = lire_propres(tx, registre).await?;
    let versions: Vec<&fiscal::ParametresFiscaux> = registre
        .versions_du_pays(&contexte.pays)
        .iter()
        .chain(propres.iter())
        .collect();
    for p in &parametrage.prelevements {
        if let Some(e) = &p.exoneration
            && !exoneration_connue(&versions, &p.code, e)
        {
            return Err(invalide());
        }
    }
    if let Some(numero) = &parametrage.compte_frais {
        let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
        compte_sans_tiers(&r, numero)?;
    }
    let definition = serde_json::to_string(&parametrage).map_err(|_| donnee())?;
    let empreinte = Empreinte::calculer(definition.as_bytes());
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let precedente = base::lire_parametrage(tx, regle, None).await?;
    let max = requete.releves.regle_versions_max;
    if precedente.as_ref().is_some_and(|p| p.version >= max) {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ReglePrelevementVersionsMax,
            nombre: u32::try_from(max).ok(),
        });
    }
    let version = precedente
        .as_ref()
        .map_or(Ok(1), |p| p.version.checked_add(1).ok_or_else(donnee))?;
    base::inserer_parametrage(
        tx,
        &NouveauParametrage {
            regle_id: regle,
            version,
            actif: c.actif,
            definition: &definition,
            empreinte: empreinte.octets(),
            cree_le: instant(requete),
        },
    )
    .await?;
    let lu = base::lire_parametrage(tx, regle, Some(version))
        .await?
        .ok_or_else(donnee)?;
    // Audit : règle, version, état et empreinte ; ni codes de prélèvement ni compte.
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "regle_prelevement",
        regle,
    );
    let avant = precedente.as_ref();
    trace.champs.push((
        "version",
        avant.map(|p| p.version.to_string()),
        Some(version.to_string()),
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
        reponse: (StatusCode::CREATED, Json(vue(&lu, registre.socle())?)).into_response(),
        traces: vec![trace],
    })
}

// --- Comptes désignés ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueRole {
    role: &'static str,
    designe: Option<VueDesignation>,
    /// Aucune suggestion tant que le fiscaliste n'a pas tranché (données de `syscohada`).
    suggestions: Vec<String>,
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
struct VueComptes {
    roles: Vec<VueRole>,
}

const ROLES: [RolePrelevement; 2] = [
    RolePrelevement::ChargePrelevement,
    RolePrelevement::DetteCollectee,
];

async fn vue_comptes(tx: &mut TransactionTenant) -> Result<VueComptes, ErreurApi> {
    let donnees = crate::serveur::routes::releves::regles::roles()?;
    let mut roles = Vec::with_capacity(ROLES.len());
    for r in ROLES {
        let def = donnees.definition(r.role()).ok_or_else(donnee)?;
        let d = releves::designation(tx, r.role().code()).await?;
        roles.push(VueRole {
            role: r.role().code(),
            designe: d.map(|d| VueDesignation {
                version: d.version,
                compte: d.numero,
                cree_par: d.cree_par.to_string(),
                cree_le: interne::instant(d.cree_le),
            }),
            suggestions: def
                .suggestions()
                .iter()
                .map(|s| s.numero().to_string())
                .collect(),
            a_confirmer_par: match def.a_confirmer_par() {
                syscohada::Confirmation::ExpertComptable => "expert_comptable",
                syscohada::Confirmation::Fiscaliste => "fiscaliste",
            },
        });
    }
    Ok(VueComptes { roles })
}

/// `GET …/prelevements/comptes` : désignations en vigueur des deux rôles.
pub(super) async fn lire_comptes(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    Ok(Resultat::lecture(
        Json(vue_comptes(tx).await?).into_response(),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsDesignation {
    role: RolePrelevement,
    compte: String,
}

/// `POST …/prelevements/comptes` `{"role":"…","compte":"<numéro>"}` : version suivante de la
/// désignation du rôle, sous le verrou du dossier.
pub(super) async fn designer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(c) = Json::<CorpsDesignation>::from_bytes(requete.corps)
        .map_err(|_| ErreurApi::RequeteInvalide)?;
    let r = charger(tx).await?.ok_or(ErreurApi::Introuvable)?;
    let (compte_id, numero) = compte_sans_tiers(&r, &c.compte)?;
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let role = c.role.role().code();
    let avant = releves::designation(tx, role).await?;
    if avant.as_ref().is_some_and(|a| a.compte_id == compte_id) {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::AucunChangement,
            nombre: None,
        });
    }
    let version = avant
        .as_ref()
        .map_or(Ok(1), |a| a.version.checked_add(1).ok_or_else(donnee))?;
    releves::inserer_designation(tx, role, version, compte_id, instant(requete)).await?;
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
        Some(numero),
    ));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue_comptes(tx).await?)).into_response(),
        traces: vec![trace],
    })
}
