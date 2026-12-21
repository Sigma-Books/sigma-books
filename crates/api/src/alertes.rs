//! Alertes de dossier de L3 (L3-25, PR 15 de `docs/lots/L3.md` ; ADR 0022, 0025 et son
//! amendement du 2026-11-30, 0033, 0034 ; décisions B3 et D2).
//!
//! # Surveillance d'un dossier, par la file de tâches (ADR 0022)
//! Un [`Surveillant`] repasse périodiquement, comme le travailleur d'horodatage :
//! 1. **planification par les événements**, sans parcours des dossiers : chaque dossier qui a
//!    une tâche d'horodatage non terminée (une validation depuis le dernier jeton) reçoit une
//!    tâche `surveillance` ; la création d'un compte de trésorerie en planifie une aussi
//!    ([`crate::base::taches::planifier_surveillance`]) ; la lecture du dossier par un membre
//!    autorisé l'amorce si aucune n'a tourné depuis [`AMORCAGE_INTERVALLE`]
//!    ([`crate::base::taches::amorcer_surveillance`], ce seul dossier) ; seule la table `tache`
//!    est lue ;
//! 2. il prend les surveillances échues **une à la fois** (bail, jeton de prise, `SKIP LOCKED`)
//!    et, dans une **transaction de tenant ordinaire** au contexte du dossier, acteur « système »
//!    (`ContexteTenant::systeme`, `Acteur::Systeme` : le mécanisme de l'horodatage, aucune
//!    identité nouvelle), **constate** les huit situations ([`constater`]) ; pour chacune qui
//!    existe, il crée l'alerte (tâche `notification`) et l'inscrit à l'audit du dossier,
//!    identifiants et code du sujet seulement ;
//! 3. dans la transaction du travailleur, il **résout** les alertes encore en attente dont la
//!    cause a disparu (`resolue`), puis replanifie la surveillance après
//!    [`Reglages::frequence`] tant que le dossier a de quoi être surveillé ou qu'une tâche
//!    d'horodatage y attend, ou la termine. Un échec est reporté (délai doublé, requêtes bornées
//!    par `statement_timeout`) puis abandonné après [`Reglages::tentatives_max`] échecs.
//!
//! Le constat lit des données comptables **sans décision Cedar** (acteur système, même
//! dérogation que l'horodatage, ADR 0022 points 2 et 8) : lecture seule, contexte d'un seul
//! dossier sous RLS ; seules écritures, l'alerte et son audit (ADR 0025 amendé, point 9).
//!
//! # Tempête évitée, dédoublonnage
//! Une alerte par **dossier et par sujet** : un constat est un booléen, jamais une ligne ; une
//! seule alerte non terminée par dossier et par sujet (index unique de `0590`) ; et aucune
//! nouvelle avant [`Reglages::rappel`] après la précédente, quel que soit son état (ADR 0025
//! point 6, comme le retard d'horodatage). Le plafond d'envoi de l'expéditeur vaut, pour ces
//! alertes, **par dossier**.
//!
//! # Destinataires selon Cedar
//! À l'envoi ([`messages`]), sous le contexte du dossier : chaque membre **actif** du cabinet
//! pour qui Cedar **autorise** l'action qui traite la situation ([`action_du_sujet`]) sur ce
//! dossier, avec son affectation (un collaborateur non affecté ne reçoit rien ; un auditeur, qui
//! ne peut pas agir, non plus). Texte constant par sujet, identifiant du dossier seulement
//! (F12.2).
//!
//! # Moteurs de référence
//! Tryton `account_dunning` : une relance **par ligne** échue non lettrée des seules créances
//! (`dunning.py:225-237`, `account.type.receivable` `:227` ; unicité par ligne `:127-128`),
//! inactive dès que la ligne est lettrée (`:165-166`), niveaux à délai paramétrable (`:35-45`),
//! générées à la demande par un assistant (`:239`, `:355-374`). Odoo (communauté) classe une
//! échéance non lettrée « en retard » quand son échéance (à défaut la date) précède strictement
//! le jour (`account/models/account_move_line.py:3364`, `:3375-3376`, `:3398-3400`), pour les
//! factures client et fournisseur ; le suivi des relances est hors de la version communautaire
//! (`no_followup`, `account_move_line.py:475-481`). Les deux s'adressent **au tiers** ; aucun
//! n'a d'alerte interne : créances **et** dettes, regroupement par dossier, surveillance
//! périodique et résolution au constat sont des **choix Sigma**.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use authz::{Action, Autorisation, Contexte, Decision, Entites, Ressource, Role, Session};
use compta_core::rapprochement::{self, AvertissementSolde, TypeTresorerie};
use integrite::audit::{Acteur, Evenement, Ressource as RessourceAudit, Symbole, Texte};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::base::alertes as constats;
use crate::base::audit::{PorteeAudit, inscrire};
use crate::base::regles::{BornesObservation, observer_isole};
use crate::base::taches::{
    SujetNotification, SurveillancePrise, ouvrir_transaction_travailleur, signaler_alerte_dossier,
};
use crate::base::{
    ContexteTenant, ErreurBase, IdCabinet, IdDossier, TransactionTenant, ouvrir_transaction,
};
use crate::envoi::modele::{Destinataire, Message, alerte};
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Réglages d'instance des alertes de L3. Aucune valeur propre à un pays : des fréquences et des
/// délais d'exploitation, chacun lisible dans l'environnement ([`configurer`]).
///
/// | Variable | Défaut | Bornes | Rôle |
/// |---|---|---|---|
/// | `SIGMA_ALERTES_FREQUENCE_HEURES` | 24 | 1 à 168 | Intervalle entre deux surveillances d'un dossier |
/// | `SIGMA_ALERTES_RAPPEL_JOURS` | 7 | 1 à 30 | Délai minimal entre deux alertes d'un même sujet pour un dossier |
/// | `SIGMA_ALERTES_ECHEANCE_GRACE_JOURS` | 0 | 0 à 366 | Jours de retard tolérés avant l'alerte d'échéance |
/// | `SIGMA_ALERTES_FIN_DE_MOIS_DELAI_JOURS` | 0 | 0 à 366 | Jours après la fin d'un mois avant les alertes d'état absent et de lignes en attente |
/// | `SIGMA_ALERTES_TENTATIVES_MAX` | 8 | 1 à 50 | Échecs consécutifs d'une surveillance avant son abandon |
/// | `SIGMA_ALERTES_DELAI_REQUETE_SECONDES` | 30 | 1 à 600 | `statement_timeout` de la transaction du constat |
/// | `SIGMA_REGLES_PROPOSITIONS_PAR_PASSAGE` | 100 | 1 à 1000 | Propositions de l'IA examinées par passage (corrections, ADR 0041) |
/// | `SIGMA_REGLES_CORRECTIONS_PAR_PASSAGE` | 5000 | 1 à 50000 | Corrections libres lues par passage pour proposer des règles |
///
/// Défauts : la surveillance quotidienne suit le passage quotidien de l'horodatage (ADR 0022) ;
/// délais nuls, comme l'alerte de brouillard (`compta_core::alertes` : aucun délai de grâce
/// sans texte) et la décision B3 (« mois échu ») ; le rappel hebdomadaire est un choix Sigma
/// (une situation qui dure n'envoie pas un courriel par jour ; ADR 0025 amendé). Huit
/// tentatives et délai doublé de 1 min à 1 h : ceux de l'expéditeur (ADR 0025 point 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglages {
    /// Délai entre deux passages de la boucle.
    pub periode: Duration,
    /// Bail d'une surveillance prise.
    pub bail: time::Duration,
    /// Surveillances prises par passage.
    pub lot: i64,
    /// Intervalle entre deux surveillances d'un même dossier.
    pub frequence: time::Duration,
    /// Délai minimal entre deux alertes d'un même sujet pour un dossier.
    pub rappel: time::Duration,
    /// Jours de retard tolérés avant l'alerte d'échéance (0 : dès le lendemain de l'échéance).
    pub grace_echeances_jours: i32,
    /// Jours après la fin d'un mois avant qu'il compte comme échu pour le rapprochement et les
    /// lignes de relevé.
    pub delai_fin_de_mois_jours: i32,
    /// Échecs consécutifs d'une surveillance avant son abandon (issue `abandon`).
    pub tentatives_max: i32,
    /// Durée maximale de chaque requête du constat (`statement_timeout`, local à sa transaction).
    pub delai_requete: Duration,
    /// Attente avant de relancer la boucle après son arrêt inattendu (panique).
    pub relance: Duration,
    /// Bornes de l'observation des corrections d'imputation (L4, PR 11a, ADR 0041).
    pub observation: BornesObservation,
}

impl Default for Reglages {
    fn default() -> Self {
        Self {
            periode: Duration::from_secs(60),
            bail: time::Duration::minutes(5),
            lot: 20,
            frequence: time::Duration::hours(24),
            rappel: time::Duration::days(7),
            grace_echeances_jours: 0,
            delai_fin_de_mois_jours: 0,
            tentatives_max: 8,
            delai_requete: Duration::from_secs(30),
            relance: Duration::from_secs(5),
            observation: BornesObservation::default(),
        }
    }
}

/// Lit les réglages d'instance des alertes (table de [`Reglages`]) ; une variable absente garde
/// son défaut.
///
/// # Errors
/// [`ErreurConfiguration::Invalide`] si une valeur est hors bornes ou illisible.
pub fn configurer(env: &Environnement<'_>) -> Result<Reglages, ErreurConfiguration> {
    fn entier(
        env: &Environnement<'_>,
        nom: &'static str,
        bornes: std::ops::RangeInclusive<i32>,
    ) -> Result<Option<i32>, ErreurConfiguration> {
        env.facultative(nom)
            .map(|v| {
                v.trim()
                    .parse::<i32>()
                    .ok()
                    .filter(|n| bornes.contains(n))
                    .ok_or(ErreurConfiguration::Invalide(nom))
            })
            .transpose()
    }
    let mut r = Reglages::default();
    if let Some(n) = entier(env, "SIGMA_ALERTES_FREQUENCE_HEURES", 1..=168)? {
        r.frequence = time::Duration::hours(i64::from(n));
    }
    if let Some(n) = entier(env, "SIGMA_ALERTES_RAPPEL_JOURS", 1..=30)? {
        r.rappel = time::Duration::days(i64::from(n));
    }
    if let Some(n) = entier(env, "SIGMA_ALERTES_ECHEANCE_GRACE_JOURS", 0..=366)? {
        r.grace_echeances_jours = n;
    }
    if let Some(n) = entier(env, "SIGMA_ALERTES_FIN_DE_MOIS_DELAI_JOURS", 0..=366)? {
        r.delai_fin_de_mois_jours = n;
    }
    if let Some(n) = entier(env, "SIGMA_ALERTES_TENTATIVES_MAX", 1..=50)? {
        r.tentatives_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_ALERTES_DELAI_REQUETE_SECONDES", 1..=600)? {
        r.delai_requete = Duration::from_secs(u64::from(n.unsigned_abs()));
    }
    // Observation des corrections d'imputation (ADR 0041) : bornes d'un passage.
    if let Some(n) = entier(env, "SIGMA_REGLES_PROPOSITIONS_PAR_PASSAGE", 1..=1000)? {
        r.observation.propositions = i64::from(n);
    }
    if let Some(n) = entier(env, "SIGMA_REGLES_CORRECTIONS_PAR_PASSAGE", 1..=50_000)? {
        r.observation.corrections = i64::from(n);
    }
    Ok(r)
}

/// Action Cedar qui **traite** la situation d'une alerte de dossier de L3 : ses destinataires
/// sont les membres autorisés à la faire sur le dossier (spec §20).
#[must_use]
pub const fn action_du_sujet(sujet: SujetNotification) -> Option<Action> {
    use SujetNotification as S;
    match sujet {
        // Réviser l'échéance ou lettrer le règlement : « Créer, modifier, archiver un tiers ;
        // réviser une échéance ».
        S::EcheanceEnRetard => Some(Action::ReviserEcheance),
        // Figer l'état : administrateur et valideur.
        S::EtatRapprochementAbsent | S::PointageFigeRompu => Some(Action::FigerRapprochement),
        // Arrêter la caisse (comptage, écart proposé au brouillard).
        S::TresorerieSoldeCrediteur | S::CaissePlafondDepasse => Some(Action::ArreterCaisse),
        // 585 se solde par le lettrage (compte lettrable, spec §10.1).
        S::VirementInterneNonSolde => Some(Action::Lettrer),
        // Réimporter le relevé avec ses soldes déclarés.
        S::ReleveSoldesAmbigus => Some(Action::ImporterReleve),
        // Pointer les lignes.
        S::ReleveLignesEnAttente => Some(Action::PointerReleve),
        _ => None,
    }
}

/// Intervalle minimal entre deux amorçages de la surveillance d'un dossier à sa lecture
/// ([`crate::base::taches::amorcer_surveillance`]) : anti-rebond technique (une lecture du
/// dossier ne planifie pas une surveillance à chaque requête), égal à la fréquence par défaut.
pub const AMORCAGE_INTERVALLE: time::Duration = time::Duration::hours(24);

/// Numéros de la liste officielle marqués `virement_interne` (585), racines des comptes de
/// virements internes d'un dossier : lus dans les données de `syscohada` (règle absolue 9),
/// chargés une fois.
fn racines_virement_interne() -> Result<&'static [String], ErreurBase> {
    static RACINES: OnceLock<Option<Vec<String>>> = OnceLock::new();
    RACINES
        .get_or_init(|| {
            syscohada::Referentiel::officiel().ok().map(|r| {
                r.comptes()
                    .filter(|c| c.marque_virement_interne().is_some())
                    .map(|c| c.numero().to_string())
                    .collect()
            })
        })
        .as_deref()
        .ok_or(ErreurBase::Donnee("référentiel officiel illisible"))
}

/// Politiques Cedar embarquées, chargées une fois (les mêmes que celles du serveur).
fn autorisation() -> Result<&'static Autorisation, ErreurBase> {
    static AUTORISATION: OnceLock<Option<Autorisation>> = OnceLock::new();
    AUTORISATION
        .get_or_init(|| Autorisation::charger().ok())
        .as_ref()
        .ok_or(ErreurBase::Donnee("politiques Cedar illisibles"))
}

/// Identifiant de `authz` (qui refuse l'UUID nul) d'un identifiant lu en base.
fn id<T>(e: Result<T, authz::ErreurIdentifiant>) -> Result<T, ErreurBase> {
    e.map_err(|_| ErreurBase::Donnee("identifiant d'autorisation"))
}

/// Ce qu'une surveillance a constaté pour un dossier.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Constat {
    /// Sujets dont la situation existe.
    pub presents: Vec<SujetNotification>,
    /// Sujets dont la situation n'existe pas (leurs alertes en attente sont résolues).
    pub absents: Vec<SujetNotification>,
    /// Alertes créées par ce constat (les autres présents sont dédoublonnés).
    pub creees: Vec<Uuid>,
    /// Faux : le dossier n'a plus rien à surveiller, la surveillance se termine.
    pub a_surveiller: bool,
}

/// Situations de la surveillance, dans l'ordre de [`SujetNotification::DOSSIER_L3`].
async fn situations(
    tx: &mut TransactionTenant,
    reglages: &Reglages,
    jour: time::Date,
    decalage: i32,
) -> Result<Vec<(SujetNotification, bool)>, ErreurBase> {
    use SujetNotification as S;
    let limite = jour
        .checked_sub(time::Duration::days(i64::from(
            reglages.grace_echeances_jours,
        )))
        .ok_or(ErreurBase::Donnee("délai de grâce des échéances"))?;
    let delai = reglages.delai_fin_de_mois_jours;
    let echeance = constats::echeance_en_retard(tx, jour, limite).await?;
    let etat = constats::etat_rapprochement_absent(tx, jour, delai, decalage).await?;
    // D2 : avertissements de solde de `compta-core`, sur les écritures validées au jour.
    let (mut crediteur, mut plafond) = (false, false);
    for s in constats::soldes_de_tresorerie(tx, jour).await? {
        let type_tresorerie = match s.type_tresorerie.as_str() {
            "caisse" => TypeTresorerie::Caisse,
            "portefeuille" => TypeTresorerie::Portefeuille,
            _ => TypeTresorerie::Banque,
        };
        for a in rapprochement::avertissements_solde(type_tresorerie, s.solde, s.plafond) {
            match a {
                AvertissementSolde::CaisseSoldeCrediteur { .. }
                | AvertissementSolde::PortefeuilleSoldeCrediteur { .. } => crediteur = true,
                AvertissementSolde::CaissePlafondDepasse { .. } => plafond = true,
            }
        }
    }
    // Spec §9.3 : comptes marqués `virement_interne` (585 et ses sous-comptes) au solde non nul,
    // par un agrégat SQL (sans charger le plan du dossier).
    let virement =
        constats::virement_interne_non_solde(tx, jour, racines_virement_interne()?).await?;
    let ambigus = constats::releve_soldes_ambigus(tx).await?;
    let lignes = constats::releve_lignes_en_attente(tx, jour, delai).await?;
    let rompu = constats::pointage_fige_rompu(tx).await?;
    Ok(vec![
        (S::EcheanceEnRetard, echeance),
        (S::EtatRapprochementAbsent, etat),
        (S::TresorerieSoldeCrediteur, crediteur),
        (S::CaissePlafondDepasse, plafond),
        (S::VirementInterneNonSolde, virement),
        (S::ReleveSoldesAmbigus, ambigus),
        (S::ReleveLignesEnAttente, lignes),
        (S::PointageFigeRompu, rompu),
    ])
}

/// Inscrit la création d'une alerte à l'audit du dossier : acteur « système », identifiant de
/// l'alerte et code du sujet, aucune valeur du dossier.
async fn auditer(
    tx: &mut TransactionTenant,
    dossier: IdDossier,
    alerte: Uuid,
    sujet: SujetNotification,
    instant: OffsetDateTime,
) -> Result<(), ErreurBase> {
    let invalide = || ErreurBase::Audit("événement d'alerte invalide");
    let evenement = Evenement::new(
        Acteur::Systeme,
        Symbole::parse("SignalerAlerte").map_err(|_| invalide())?,
        RessourceAudit {
            genre: Symbole::parse("alerte").map_err(|_| invalide())?,
            id: integrite::audit::Uuid::depuis_octets(*alerte.as_bytes()),
        },
    )
    .avec_donnee(
        Symbole::parse("sujet").map_err(|_| invalide())?,
        Texte::parse(sujet.nom()).map_err(|_| invalide())?,
    )
    .map_err(|_| invalide())?;
    inscrire(tx, PorteeAudit::Dossier(dossier), instant, evenement).await?;
    Ok(())
}

/// **Constate** les situations du dossier et crée les alertes nouvelles (audit compris), dans
/// une transaction de tenant au contexte du dossier, acteur « système ». `None` : dossier absent.
/// N'écrit ni écriture, ni brouillon, ni pièce. Elle **observe** aussi les corrections humaines des
/// propositions de l'IA et propose des règles d'imputation inactives (`base::regles::observer`,
/// ADR 0041, règle absolue 6) : seules écritures de données d'imputation, sans effet.
///
/// # Errors
/// Erreur de PostgreSQL, donnée stockée illisible.
pub async fn constater(
    pool: &PgPool,
    reglages: &Reglages,
    cabinet: Uuid,
    dossier: Uuid,
    maintenant: OffsetDateTime,
) -> Result<Option<Constat>, ErreurBase> {
    let id_dossier = IdDossier::depuis_uuid(dossier);
    let contexte = ContexteTenant::systeme(IdCabinet::depuis_uuid(cabinet), id_dossier);
    let mut tx = ouvrir_transaction(pool, contexte).await?;
    // Chaque requête du constat est bornée (réglage d'instance), localement à la transaction.
    let delai = format!("{}ms", reglages.delai_requete.as_millis().max(1));
    sqlx::query_scalar!(
        r#"SELECT set_config('statement_timeout', $1, true) AS "delai!""#,
        delai,
    )
    .fetch_one(tx.connexion())
    .await?;
    let Some(lu) = crate::base::organisation::lire_dossier(&mut tx, id_dossier).await? else {
        tx.annuler().await?;
        return Ok(None);
    };
    let jour = lu.contexte.date_du_jour(maintenant)?;
    let decalage = lu.contexte.decalage()?.whole_seconds();
    let mut constat = Constat::default();
    for (sujet, present) in situations(&mut tx, reglages, jour, decalage).await? {
        if !present {
            constat.absents.push(sujet);
            continue;
        }
        constat.presents.push(sujet);
        if let Some(id) =
            signaler_alerte_dossier(&mut tx, sujet, maintenant, reglages.rappel).await?
        {
            auditer(&mut tx, id_dossier, id, sujet, maintenant).await?;
            constat.creees.push(id);
        }
    }
    // Corrections d'imputation (ADR 0041) : lecture des écritures validées après coup, au passage
    // de la surveillance ; aucun effet comptable (une règle proposée n'est lue par personne).
    let observation = observer_isole(&mut tx, reglages.observation, maintenant).await?;
    let reste_a_observer =
        i64::try_from(observation.examinees).is_ok_and(|n| n >= reglages.observation.propositions);
    constat.a_surveiller =
        reste_a_observer || !constat.presents.is_empty() || constats::a_surveiller(&mut tx).await?;
    tx.confirmer().await?;
    Ok(Some(constat))
}

/// Messages d'une alerte de dossier de L3, établis **à l'envoi** sous le contexte du dossier
/// (transaction `tx`) : un par membre actif autorisé par Cedar à faire [`action_du_sujet`] sur ce
/// dossier, avec son affectation. Aucun pour un sujet qui n'en est pas une.
///
/// # Errors
/// Erreur de PostgreSQL, identifiant stocké invalide.
pub async fn messages(
    tx: &mut TransactionTenant,
    sujet: SujetNotification,
    maintenant: OffsetDateTime,
) -> Result<Vec<Message>, ErreurBase> {
    let Some(action) = action_du_sujet(sujet) else {
        return Ok(Vec::new());
    };
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("alerte de dossier hors d'un dossier"))?
        .uuid();
    let cabinet = tx.contexte().id_cabinet().uuid();
    let decideur = autorisation()?;
    let (separation, membres) = constats::membres_destinataires(tx).await?;
    let id_cabinet = id(authz::IdCabinet::new(cabinet))?;
    let id_dossier = id(authz::IdDossier::new(dossier))?;
    let mut messages = Vec::new();
    for m in membres {
        let Some(role) = Role::TOUS.into_iter().find(|r| r.nom() == m.role) else {
            continue;
        };
        let principal = authz::Appartenance {
            id: id(authz::IdAppartenance::new(m.appartenance))?,
            utilisateur: id(authz::IdUtilisateur::new(m.utilisateur))?,
            cabinet: id_cabinet,
            role,
            actif: true,
        };
        let mut entites = Entites::new()
            .avec(authz::Cabinet {
                id: id_cabinet,
                separation_des_taches: separation,
            })
            .avec(authz::Dossier {
                id: id_dossier,
                cabinet: id_cabinet,
            });
        // Aucune session : l'alerte n'est pas une requête. Une session « fraîche » ne lève
        // aucune interdiction ici (aucune de ces actions n'exige de ré-authentification).
        let mut contexte = Contexte::new(Session::depuis(maintenant, maintenant));
        if let Some((acces, deleguee)) = m.acces {
            let acces = id(authz::IdAccesDossier::new(acces))?;
            entites.ajouter(authz::AccesDossier {
                id: acces,
                appartenance: principal.id,
                dossier: id_dossier,
                delegation_validation: deleguee,
            });
            contexte = contexte.avec_acces(acces);
        }
        let decision = decideur.decider(
            &principal,
            action,
            Ressource::Dossier(id_dossier),
            &entites,
            &contexte,
        );
        if decision != Decision::Autorise {
            continue;
        }
        if let Some(message) = alerte(
            sujet,
            &m.courriel,
            &m.nom,
            Destinataire::Membre,
            Some(dossier),
            None,
        ) {
            messages.push(message);
        }
    }
    Ok(messages)
}

/// Bilan d'un passage du surveillant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Surveillances planifiées par les validations.
    pub planifiees: u64,
    /// Surveillances prises.
    pub prises: u32,
    /// Alertes créées.
    pub alertes: u32,
    /// Alertes en attente résolues.
    pub resolues: u64,
    /// Surveillances en échec (reportées avec un délai doublé, ou abandonnées).
    pub erreurs: u32,
}

/// Surveillant des dossiers (alertes de L3).
#[derive(Debug, Clone)]
pub struct Surveillant {
    pool: PgPool,
    horloge: Arc<dyn Horloge>,
    reglages: Reglages,
}

impl Surveillant {
    /// Surveillant sur le pool du rôle applicatif.
    #[must_use]
    pub fn new(pool: PgPool, horloge: Arc<dyn Horloge>, reglages: Reglages) -> Self {
        Self {
            pool,
            horloge,
            reglages,
        }
    }

    /// Un passage : planification par les validations, puis surveillances échues, une à la fois.
    ///
    /// # Errors
    /// Erreur de base lors de la planification ou de la prise. L'erreur d'une surveillance
    /// n'interrompt pas les autres : elle est comptée dans [`Bilan::erreurs`].
    pub async fn passer(&self) -> Result<Bilan, ErreurBase> {
        let mut bilan = Bilan::default();
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        bilan.planifiees = tx
            .planifier_surveillances(self.horloge.maintenant())
            .await?;
        tx.confirmer().await?;
        for _ in 0..self.reglages.lot {
            let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
            let prises = tx
                .prendre_surveillances(self.horloge.maintenant(), self.reglages.bail, 1)
                .await?;
            tx.confirmer().await?;
            if prises.is_empty() {
                break;
            }
            for prise in prises {
                bilan.prises += 1;
                match self.traiter(prise).await {
                    Ok((creees, resolues)) => {
                        bilan.alertes += creees;
                        bilan.resolues += resolues;
                    }
                    Err(_) => bilan.erreurs += 1,
                }
            }
        }
        Ok(bilan)
    }

    /// Une surveillance : constat (tenant), puis résolution et replanification (travailleur).
    /// Un échec est **reporté** avec un délai doublé (1 min à 1 h) et journalisé (identifiant du
    /// dossier, code d'erreur, aucune valeur) ; au-delà de [`Reglages::tentatives_max`] échecs
    /// consécutifs, la surveillance est abandonnée (`abandon`) jusqu'au prochain événement.
    async fn traiter(&self, prise: SurveillancePrise) -> Result<(u32, u64), ErreurBase> {
        let maintenant = self.horloge.maintenant();
        match constater(
            &self.pool,
            &self.reglages,
            prise.cabinet,
            prise.dossier,
            maintenant,
        )
        .await
        {
            Ok(constat) => self.conclure(prise, constat.unwrap_or_default()).await,
            Err(e) => {
                self.echouer(prise, code_erreur(&e)).await?;
                Err(e)
            }
        }
    }

    async fn conclure(
        &self,
        prise: SurveillancePrise,
        constat: Constat,
    ) -> Result<(u32, u64), ErreurBase> {
        let maintenant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        let resolues = tx
            .resoudre_alertes(prise.cabinet, prise.dossier, &constat.absents, maintenant)
            .await?;
        // Une tâche d'horodatage encore en attente ne replanifierait plus la surveillance après
        // une nouvelle validation (elle n'en crée pas d'autre) : la surveillance continue tant
        // qu'elle existe.
        let continuer =
            constat.a_surveiller || tx.horodatage_en_cours(prise.cabinet, prise.dossier).await?;
        if continuer {
            tx.replanifier(
                prise.id,
                prise.prise,
                "surveillee",
                maintenant + self.reglages.frequence,
            )
            .await?;
        } else {
            tx.terminer(prise.id, prise.prise, "sans_objet", maintenant)
                .await?;
        }
        tx.confirmer().await?;
        Ok((
            u32::try_from(constat.creees.len()).unwrap_or(u32::MAX),
            resolues,
        ))
    }

    async fn echouer(
        &self,
        prise: SurveillancePrise,
        code: &'static str,
    ) -> Result<(), ErreurBase> {
        let maintenant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        let abandon = prise.tentatives + 1 >= self.reglages.tentatives_max;
        if abandon {
            tx.terminer(prise.id, prise.prise, "abandon", maintenant)
                .await?;
        } else {
            tx.reporter(
                prise.id,
                prise.prise,
                code,
                maintenant + delai_de_rejeu(prise.tentatives),
                maintenant,
            )
            .await?;
        }
        tx.confirmer().await?;
        tracing::warn!(
            target: CIBLE,
            dossier = %prise.dossier,
            issue = code,
            tentatives = prise.tentatives + 1,
            abandon,
            "surveillance d'un dossier en échec"
        );
        Ok(())
    }

    /// Boucle **supervisée** : une panique est journalisée (sans détail) et la boucle relancée.
    /// Ne rend jamais la main : à lancer dans une tâche abandonnée à l'arrêt du serveur.
    pub async fn superviser(&self) {
        loop {
            let boucle = self.clone();
            let mut issue = AbandonAuDrop(tokio::spawn(async move {
                boucle.boucler(std::future::pending()).await;
            }));
            let _ = (&mut issue.0).await;
            tracing::error!(
                target: CIBLE,
                erreur = "surveillance",
                "boucle de surveillance arrêtée, relance"
            );
            tokio::time::sleep(self.reglages.relance).await;
        }
    }

    /// Boucle jusqu'à ce que `arret` se termine. Une erreur de passage est journalisée (code
    /// seul) et la boucle continue.
    pub async fn boucler(&self, arret: impl std::future::Future<Output = ()>) {
        tokio::pin!(arret);
        loop {
            match self.passer().await {
                Ok(bilan) if bilan.prises > 0 || bilan.planifiees > 0 => {
                    tracing::info!(
                        target: CIBLE,
                        prises = bilan.prises,
                        alertes = bilan.alertes,
                        resolues = bilan.resolues,
                        erreurs = bilan.erreurs,
                        "passage de la surveillance des dossiers"
                    );
                }
                Ok(_) => {}
                Err(_) => {
                    tracing::error!(
                        target: CIBLE,
                        erreur = "base",
                        "passage de la surveillance des dossiers interrompu"
                    );
                }
            }
            tokio::select! {
                () = &mut arret => return,
                () = tokio::time::sleep(self.reglages.periode) => {}
            }
        }
    }
}

/// Délai avant le rejeu après `tentatives` échecs : une minute, doublée à chaque échec, une
/// heure au plus (comme l'expéditeur).
pub(crate) fn delai_de_rejeu(tentatives: i32) -> time::Duration {
    let doublements = u32::try_from(tentatives).unwrap_or(0).min(6);
    time::Duration::minutes(1 << doublements).min(time::Duration::hours(1))
}

/// Code stable d'une erreur de surveillance (issue de la tâche et journal technique) : jamais
/// le message de PostgreSQL ni une valeur.
pub(crate) fn code_erreur(e: &ErreurBase) -> &'static str {
    match e {
        ErreurBase::Sqlx(sqlx::Error::Database(d)) if d.code().as_deref() == Some("57014") => {
            "delai_requete"
        }
        ErreurBase::Sqlx(_) => "base",
        ErreurBase::Donnee(_) => "donnee",
        ErreurBase::Audit(_) => "audit",
        _ => "interne",
    }
}

/// Abandonne la boucle si la supervision est abandonnée : elle ne lui survit pas.
pub(crate) struct AbandonAuDrop(pub(crate) tokio::task::JoinHandle<()>);

impl Drop for AbandonAuDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_rejeu_double_puis_plafonne() {
        assert_eq!(delai_de_rejeu(0), time::Duration::minutes(1));
        assert_eq!(delai_de_rejeu(1), time::Duration::minutes(2));
        assert_eq!(delai_de_rejeu(5), time::Duration::minutes(32));
        assert_eq!(delai_de_rejeu(6), time::Duration::hours(1));
        assert_eq!(delai_de_rejeu(40), time::Duration::hours(1));
        assert_eq!(delai_de_rejeu(-1), time::Duration::minutes(1));
    }

    #[test]
    fn chaque_alerte_de_dossier_a_une_action_qui_la_traite() {
        for s in SujetNotification::DOSSIER_L3 {
            assert!(action_du_sujet(s).is_some(), "{}", s.nom());
            assert!(s.est_alerte_de_dossier_l3());
        }
        for s in SujetNotification::TOUS {
            assert_eq!(action_du_sujet(s).is_some(), s.est_alerte_de_dossier_l3());
        }
    }

    fn lire(paires: Vec<(&'static str, &'static str)>) -> impl Fn(&str) -> Option<String> {
        move |nom| {
            paires
                .iter()
                .find(|(n, _)| *n == nom)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn les_reglages_se_lisent_dans_leurs_bornes() {
        let f = lire(vec![]);
        assert_eq!(
            configurer(&Environnement::new(&f)).unwrap(),
            Reglages::default()
        );
        let f = lire(vec![
            ("SIGMA_ALERTES_FREQUENCE_HEURES", "6"),
            ("SIGMA_ALERTES_RAPPEL_JOURS", " 3 "),
            ("SIGMA_ALERTES_ECHEANCE_GRACE_JOURS", "15"),
            ("SIGMA_ALERTES_FIN_DE_MOIS_DELAI_JOURS", "10"),
            ("SIGMA_ALERTES_TENTATIVES_MAX", "3"),
            ("SIGMA_ALERTES_DELAI_REQUETE_SECONDES", "5"),
            ("SIGMA_REGLES_PROPOSITIONS_PAR_PASSAGE", "7"),
            ("SIGMA_REGLES_CORRECTIONS_PAR_PASSAGE", "9"),
        ]);
        let r = configurer(&Environnement::new(&f)).unwrap();
        assert_eq!(r.frequence, time::Duration::hours(6));
        assert_eq!(r.rappel, time::Duration::days(3));
        assert_eq!(r.grace_echeances_jours, 15);
        assert_eq!(r.delai_fin_de_mois_jours, 10);
        assert_eq!(r.tentatives_max, 3);
        assert_eq!(r.delai_requete, Duration::from_secs(5));
        assert_eq!(r.observation.propositions, 7);
        assert_eq!(r.observation.corrections, 9);
        for (nom, valeur) in [
            ("SIGMA_ALERTES_FREQUENCE_HEURES", "0"),
            ("SIGMA_ALERTES_RAPPEL_JOURS", "31"),
            ("SIGMA_ALERTES_ECHEANCE_GRACE_JOURS", "-1"),
            ("SIGMA_ALERTES_FIN_DE_MOIS_DELAI_JOURS", "dix"),
            ("SIGMA_ALERTES_TENTATIVES_MAX", "0"),
            ("SIGMA_ALERTES_DELAI_REQUETE_SECONDES", "601"),
            ("SIGMA_REGLES_PROPOSITIONS_PAR_PASSAGE", "0"),
            ("SIGMA_REGLES_CORRECTIONS_PAR_PASSAGE", "50001"),
        ] {
            let f = lire(vec![(nom, valeur)]);
            assert!(
                configurer(&Environnement::new(&f)).is_err(),
                "{nom}={valeur}"
            );
        }
    }
}
