//! Application automatique du lettrage **par événements** (L3, suite de la PR 9b ; ADR 0034,
//! amendement du 2026-12-08 ; ADR 0022, 0025 point 9, 0032 point 7 ; spec §10.1).
//!
//! # Événements déclencheurs, sans parcours des dossiers (ADR 0022 point 3)
//! Deux événements planifient, **dans leur propre transaction**, une tâche `lettrage` du dossier
//! ([`crate::base::taches::planifier_lettrage_automatique`]) :
//! 1. la **fin d'un import de relevé** qui a inscrit des lignes nouvelles
//!    (`routes::releves::import`) ;
//! 2. la **validation d'une écriture** dont une ligne touche un compte lettrable
//!    (`base::validation::inserer` : validation unitaire, par lot et contre-passation).
//!
//! La tâche n'est créée que si le **paramètre du dossier** autorise l'application automatique
//! (`regle_lettrage.application_automatique`, désactivé par défaut, spec §10.1) et s'il n'y en a
//! pas déjà une **en attente** pour ce dossier. Elle ne porte que des identifiants.
//!
//! # Exécution : la file, en acteur « système », un dossier à la fois
//! Un [`Applicateur`] (boucle supervisée, comme le surveillant des alertes) prend les tâches échues
//! **une à la fois** (bail, jeton de prise, `SKIP LOCKED`) et, pour chacune, travaille dans des
//! **transactions de tenant ordinaires** au contexte de ce seul dossier (RLS forcée, rôle
//! applicatif), acteur « système » (`ContexteTenant::systeme`, `Acteur::Systeme` : le mécanisme de
//! l'horodatage et des alertes, aucune identité nouvelle). Ce n'est **jamais l'IA** : les règles
//! sont celles, déterministes, de `compta-core` (règle absolue 6 inchangée), et le code ne touche
//! ni brouillon ni écriture (règle absolue 5) : il n'ajoute que des lettrages (tables en ajout
//! seul), leur compteur et l'audit.
//!
//! Une **transaction par page** de groupes (par compte lettrable du dossier, dans l'ordre de leur
//! numéro) : le calcul se fait avant les verrous, qui ne sont gardés que le temps d'une page
//! (ADR 0032 point 8) ; le code de la page est celui de la route `…/application`
//! ([`super::automatique::appliquer_page`]) : mêmes verrous, mêmes gardes. **Exercices clos
//! exclus** : une proposition dont une ligne est dans un exercice clos n'est jamais appliquée.
//!
//! # Idempotence
//! Une ligne lettrée n'est plus ouverte : un second passage ne propose rien de ce qui est déjà
//! fait, et chaque groupe est revalidé sous les verrous. Un rejeu après échec, deux travailleurs
//! (bail et `SKIP LOCKED`) ou deux événements rapprochés ne lettrent donc jamais deux fois. Une
//! tâche en attente absorbe les événements qui la suivent ; un événement survenu pendant un
//! passage en crée une autre (index unique des seules tâches en attente, `0596`).
//!
//! # Autorisation et audit
//! Aucune décision de Cedar au passage (acteur système, même dérogation que l'obtention d'un jeton
//! et que le constat des alertes, ADR 0022 points 2 et 8, ADR 0025 amendé point 9) : l'autorité est
//! le **paramètre du dossier**, publié par un utilisateur autorisé (`ParametrerLettrage`, relu à
//! chaque page, sous le verrou du dossier). Chaque lettrage et chaque page sont inscrits à l'audit
//! chaîné du dossier, acteur « système », action `AppliquerLettrageParEvenement`, sans valeur
//! personnelle : identifiants (lettrage, compte), lettre, rang, origine `automatique`, règle,
//! nombres. Jamais un montant, un libellé ni un nom de tiers.
//!
//! # Échecs bornés
//! Chaque transaction a un `statement_timeout` (réglage d'instance) ; un échec est reporté avec un
//! délai doublé (1 min à 1 h) et journalisé avec l'identifiant du dossier et un code stable ; au
//! delà de [`ReglagesEvenements::tentatives_max`] échecs consécutifs, le passage est abandonné
//! (`abandon`) jusqu'au prochain événement. Un échec reporté alors qu'une tâche du même sujet attend
//! déjà (événement survenu pendant le passage) se **fusionne** avec elle (`fusionnee`).
//!
//! # Passage partiel et reprise par curseur
//! Un passage s'arrête après [`ReglagesEvenements::pages_max`] pages et se termine (`partielle`) en
//! planifiant, dans la même transaction, une **reprise** (sujet `reprise`) portant le curseur :
//! compte et groupe où reprendre (colonnes `curseur_compte`, `curseur_apres` de la tâche, des
//! identifiants). Une reprise avance de ses pages à chaque passage et se replanifie au curseur
//! suivant tant qu'elle n'a pas fini ; elle est **indépendante** des passages d'événement (qui
//! repartent du début du dossier, là où les lignes nouvelles se trouvent le plus souvent) : le
//! parcours d'un dossier volumineux n'est donc jamais affamé, ni par les événements ni par une
//! tâche qui repart de zéro. Une reprise déjà en attente est gardée.
//!
//! # Paramétrable
//! Par **dossier** : l'activation et les règles (`regle_lettrage` : combinaison, bornes), versionnés
//! en ajout seul (`POST …/lettrage/regles`). Par **instance** (`SIGMA_LETTRAGE_EVENEMENTS_*`,
//! [`configurer`]) : activité du travailleur, période, tentatives, délai des requêtes, pages par
//! passage ; et les réglages de calcul de [`super::ReglagesLettrage`]. Aucune valeur propre à un
//! pays : les comptes lettrables viennent de `syscohada`, le fuseau et la devise du dossier.
//!
//! # Moteurs de référence (relus le 2026-12-08)
//! Les moteurs divergent. **OCA** applique les règles à la **création** d'une ligne de relevé
//! (`account_reconcile_oca/models/account_bank_statement_line.py:939`) et recalcule les
//! propositions sans lettrer ailleurs (`:188`, `:559`, `:752`). **Odoo** donne à la règle un
//! déclencheur `auto_reconcile` (`account/models/account_reconcile_model.py:110`). **Tryton** offre
//! une tâche **planifiable** `reconcile_automatic` (`account/ir.py:14-17`). Sigma suit les
//! moteurs par événements (OCA, Odoo) ; la tâche périodique de Tryton est une suite.

use std::sync::Arc;
use std::time::Duration;

use compta_core::NumeroCompte;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::ReglagesLettrage;
use super::automatique::{Circonstances, Page, appliquer_page};
use crate::alertes::{AbandonAuDrop, code_erreur, delai_de_rejeu};
use crate::base::lettrage::automatique::{comptes_du_dossier, tiers_ouverts};
use crate::base::lettrage::compte_lettrable;
use crate::base::taches::{LettragePris, ouvrir_transaction_travailleur};
use crate::base::{
    ContexteTenant, ErreurBase, IdCabinet, IdDossier, TransactionTenant, ouvrir_transaction,
};
use crate::serveur::audit::inscrire_traces_systeme;
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::erreur::{ErreurApi, MotifConflit};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Action inscrite à l'audit pour un lettrage appliqué par événement (acteur « système »).
pub const ACTION_AUDIT: &str = "AppliquerLettrageParEvenement";

/// Réglages d'instance de l'application automatique du lettrage par événements. Aucune valeur
/// propre à un pays : des paramètres d'exploitation, chacun lisible dans l'environnement
/// ([`configurer`]).
///
/// | Variable | Défaut | Bornes | Rôle |
/// |---|---|---|---|
/// | `SIGMA_LETTRAGE_EVENEMENTS_ACTIF` | `true` | `true` ou `false` | Le travailleur tourne-t-il ? Faux : les tâches attendent, rien n'est appliqué |
/// | `SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES` | 30 | 1 à 3600 | Délai entre deux passages de la boucle |
/// | `SIGMA_LETTRAGE_EVENEMENTS_TENTATIVES_MAX` | 8 | 1 à 50 | Échecs consécutifs avant l'abandon |
/// | `SIGMA_LETTRAGE_EVENEMENTS_DELAI_REQUETE_SECONDES` | 60 | 1 à 600 | `statement_timeout` de chaque transaction |
/// | `SIGMA_LETTRAGE_EVENEMENTS_PAGES_MAX` | 20 | 1 à 10 000 | Pages de groupes au plus par passage ; au-delà, une reprise par curseur |
/// | `SIGMA_LETTRAGE_EVENEMENTS_GROUPES_PAR_PAGE` | 100 | 1 à 500 | Groupes (tiers résolus) par page |
///
/// Défauts : la période suit celle du surveillant des alertes (ADR 0025 amendé) en plus réactive
/// (l'événement est une écriture que l'utilisateur vient de faire) ; huit tentatives et délai
/// doublé de 1 min à 1 h, comme l'expéditeur (ADR 0025 point 6) ; 20 pages de 100 groupes au plus
/// (valeur initiale, à ajuster par la mesure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReglagesEvenements {
    /// Le travailleur tourne.
    pub actif: bool,
    /// Délai entre deux passages de la boucle.
    pub periode: Duration,
    /// Bail d'une tâche prise.
    pub bail: time::Duration,
    /// Tâches prises par passage de la boucle.
    pub lot: i64,
    /// Échecs consécutifs d'un passage avant son abandon (issue `abandon`).
    pub tentatives_max: i32,
    /// Durée maximale de chaque transaction (`statement_timeout`, local à la transaction).
    pub delai_requete: Duration,
    /// Pages de groupes au plus par passage et par dossier (issue `partielle` au-delà : la suite
    /// est une **reprise** par curseur).
    pub pages_max: u32,
    /// Groupes (tiers résolus) par page.
    pub groupes_par_page: usize,
    /// Attente avant de relancer la boucle après son arrêt inattendu (panique).
    pub relance: Duration,
    /// Réglages de calcul des propositions (instance).
    pub calcul: ReglagesLettrage,
}

impl Default for ReglagesEvenements {
    fn default() -> Self {
        Self {
            actif: true,
            periode: Duration::from_secs(30),
            bail: time::Duration::minutes(5),
            lot: 20,
            tentatives_max: 8,
            delai_requete: Duration::from_secs(60),
            pages_max: 20,
            groupes_par_page: super::automatique::GROUPES_DEFAUT,
            relance: Duration::from_secs(5),
            calcul: ReglagesLettrage::default(),
        }
    }
}

/// Lit les réglages d'instance de l'application par événements (table de
/// [`ReglagesEvenements`]) ; une variable absente garde son défaut.
///
/// # Errors
/// [`ErreurConfiguration::Invalide`] si une valeur est hors bornes ou illisible.
pub fn configurer(env: &Environnement<'_>) -> Result<ReglagesEvenements, ErreurConfiguration> {
    fn entier(
        env: &Environnement<'_>,
        nom: &'static str,
        bornes: std::ops::RangeInclusive<u32>,
    ) -> Result<Option<u32>, ErreurConfiguration> {
        env.facultative(nom)
            .map(|v| {
                v.trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| bornes.contains(n))
                    .ok_or(ErreurConfiguration::Invalide(nom))
            })
            .transpose()
    }
    let mut r = ReglagesEvenements::default();
    if let Some(v) = env.facultative("SIGMA_LETTRAGE_EVENEMENTS_ACTIF") {
        r.actif = match v.trim() {
            "true" => true,
            "false" => false,
            _ => {
                return Err(ErreurConfiguration::Invalide(
                    "SIGMA_LETTRAGE_EVENEMENTS_ACTIF",
                ));
            }
        };
    }
    if let Some(n) = entier(env, "SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES", 1..=3600)? {
        r.periode = Duration::from_secs(u64::from(n));
    }
    if let Some(n) = entier(env, "SIGMA_LETTRAGE_EVENEMENTS_TENTATIVES_MAX", 1..=50)? {
        r.tentatives_max = i32::try_from(n).unwrap_or(i32::MAX);
    }
    if let Some(n) = entier(
        env,
        "SIGMA_LETTRAGE_EVENEMENTS_DELAI_REQUETE_SECONDES",
        1..=600,
    )? {
        r.delai_requete = Duration::from_secs(u64::from(n));
    }
    if let Some(n) = entier(env, "SIGMA_LETTRAGE_EVENEMENTS_PAGES_MAX", 1..=10_000)? {
        r.pages_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_LETTRAGE_EVENEMENTS_GROUPES_PAR_PAGE", 1..=500)? {
        r.groupes_par_page = usize::try_from(n).unwrap_or(super::automatique::GROUPES_DEFAUT);
    }
    Ok(r)
}

/// Bilan d'un passage de la boucle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Tâches prises.
    pub prises: u32,
    /// Lettrages inscrits.
    pub lettrages: u64,
    /// Passages en échec (reportés ou abandonnés).
    pub erreurs: u32,
}

/// Fin d'un passage sur un dossier.
enum Fin {
    /// Terminé, avec le code de l'issue.
    Issue(&'static str),
    /// Échec à reporter, avec le code stable de l'échec.
    Echec(&'static str),
}

/// Ce qu'un passage a fait.
struct Passage {
    issue: &'static str,
    lettrages: u64,
    /// Pour `partielle` : compte et groupe (absent : début du compte) où reprendre.
    curseur: Option<(Uuid, Option<String>)>,
}

impl Passage {
    const fn sans_curseur(issue: &'static str, lettrages: u64) -> Self {
        Self {
            issue,
            lettrages,
            curseur: None,
        }
    }
}

/// Fin d'une erreur de l'application d'une page.
fn fin_de(e: &ErreurApi) -> Fin {
    match e {
        ErreurApi::Conflit {
            motif: MotifConflit::LettrageAutomatiqueDesactive,
            ..
        } => Fin::Issue("desactive"),
        ErreurApi::Conflit {
            motif: MotifConflit::LettrageTropVolumineux,
            ..
        } => Fin::Issue("trop_volumineux"),
        ErreurApi::Conflit {
            motif: MotifConflit::LettragePropositionPerimee,
            ..
        } => Fin::Echec("perimee"),
        ErreurApi::Introuvable => Fin::Issue("sans_objet"),
        ErreurApi::DelaiDepasse => Fin::Echec("delai_requete"),
        _ => Fin::Echec("interne"),
    }
}

/// Erreur d'un passage, avant son interprétation.
enum Erreur {
    Base(ErreurBase),
    Api(ErreurApi),
}

impl From<ErreurBase> for Erreur {
    fn from(e: ErreurBase) -> Self {
        Self::Base(e)
    }
}

impl From<ErreurApi> for Erreur {
    fn from(e: ErreurApi) -> Self {
        Self::Api(e)
    }
}

impl Erreur {
    fn fin(&self) -> Fin {
        match self {
            Self::Base(e) => Fin::Echec(code_erreur(e)),
            Self::Api(e) => fin_de(e),
        }
    }
}

/// Applicateur du lettrage automatique par événements.
#[derive(Debug, Clone)]
pub struct Applicateur {
    pool: PgPool,
    horloge: Arc<dyn Horloge>,
    reglages: ReglagesEvenements,
}

impl Applicateur {
    /// Applicateur sur le pool du rôle applicatif.
    #[must_use]
    pub fn new(pool: PgPool, horloge: Arc<dyn Horloge>, reglages: ReglagesEvenements) -> Self {
        Self {
            pool,
            horloge,
            reglages,
        }
    }

    /// Un passage de la boucle : les tâches échues, une à la fois.
    ///
    /// # Errors
    /// Erreur de base lors de la prise. L'échec d'un dossier n'interrompt pas les autres : il est
    /// compté dans [`Bilan::erreurs`].
    pub async fn passer(&self) -> Result<Bilan, ErreurBase> {
        let mut bilan = Bilan::default();
        for _ in 0..self.reglages.lot {
            let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
            let prises = tx
                .prendre_lettrages(self.horloge.maintenant(), self.reglages.bail, 1)
                .await?;
            tx.confirmer().await?;
            if prises.is_empty() {
                break;
            }
            for prise in prises {
                bilan.prises += 1;
                match self.traiter(prise).await {
                    Ok(n) => bilan.lettrages += n,
                    Err(_) => bilan.erreurs += 1,
                }
            }
        }
        Ok(bilan)
    }

    /// Un dossier : le passage (transactions de tenant), puis la fin de la tâche (travailleur).
    async fn traiter(&self, prise: LettragePris) -> Result<u64, ErreurBase> {
        match self.passage(&prise).await {
            Ok(p) => {
                match p.curseur {
                    // Arrêté faute de pages : la suite est planifiée, à partir du curseur.
                    Some((compte, apres)) if p.issue == "partielle" => {
                        self.reprendre(&prise, compte, apres.as_deref()).await?;
                    }
                    _ => self.terminer(&prise, p.issue).await?,
                }
                Ok(p.lettrages)
            }
            Err(e) => match e.fin() {
                Fin::Issue(code) => {
                    self.terminer(&prise, code).await?;
                    if code == "trop_volumineux" {
                        tracing::warn!(
                            target: CIBLE,
                            dossier = %prise.dossier,
                            issue = code,
                            "application automatique du lettrage : dossier trop volumineux"
                        );
                    }
                    Ok(0)
                }
                Fin::Echec(code) => {
                    self.echouer(&prise, code).await?;
                    Err(ErreurBase::Donnee(
                        "application automatique du lettrage en échec",
                    ))
                }
            },
        }
    }

    /// Suite d'un passage arrêté faute de pages : un passage d'événement se termine et planifie
    /// une reprise ; une reprise se replanifie au curseur suivant (ou se fusionne avec une autre).
    async fn reprendre(
        &self,
        prise: &LettragePris,
        compte: Uuid,
        apres: Option<&str>,
    ) -> Result<(), ErreurBase> {
        let maintenant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        if prise.reprise {
            tx.replanifier_reprise(prise, (compte, apres), maintenant)
                .await?;
        } else {
            tx.terminer_et_reprendre(prise, (compte, apres), maintenant)
                .await?;
        }
        tx.confirmer().await
    }

    async fn terminer(&self, prise: &LettragePris, issue: &str) -> Result<(), ErreurBase> {
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        tx.terminer(prise.id, prise.prise, issue, self.horloge.maintenant())
            .await?;
        tx.confirmer().await
    }

    async fn echouer(&self, prise: &LettragePris, code: &'static str) -> Result<(), ErreurBase> {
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
            "application automatique du lettrage en échec"
        );
        Ok(())
    }

    /// Transaction de tenant au contexte du seul dossier de la tâche, acteur « système », avec le
    /// délai de requête de l'instance.
    async fn ouvrir(&self, prise: &LettragePris) -> Result<TransactionTenant, ErreurBase> {
        let contexte = ContexteTenant::systeme(
            IdCabinet::depuis_uuid(prise.cabinet),
            IdDossier::depuis_uuid(prise.dossier),
        );
        let mut tx = ouvrir_transaction(&self.pool, contexte).await?;
        let delai = format!("{}ms", self.reglages.delai_requete.as_millis().max(1));
        sqlx::query_scalar!(
            r#"SELECT set_config('statement_timeout', $1, true) AS "delai!""#,
            delai,
        )
        .fetch_one(tx.connexion())
        .await?;
        Ok(tx)
    }

    /// Le passage : pour chaque compte lettrable du dossier qui a des lignes ouvertes, les pages
    /// de groupes, une transaction par page.
    async fn passage(&self, prise: &LettragePris) -> Result<Passage, Erreur> {
        let dossier = IdDossier::depuis_uuid(prise.dossier);
        // Lecture : le dossier (devise, fuseau) et ses comptes lettrables.
        let mut tx = self.ouvrir(prise).await?;
        let Some(lu) = crate::base::organisation::lire_dossier(&mut tx, dossier).await? else {
            tx.annuler().await?;
            return Ok(Passage::sans_curseur("sans_objet", 0));
        };
        let tenue = lu.contexte.tenue()?;
        let mut comptes = Vec::new();
        // Le compte d'attente désigné n'est jamais lettré automatiquement (ADR 0042).
        let attentes = crate::base::lettrage::comptes_designes_attente(&mut tx).await?;
        for (id, numero) in comptes_du_dossier(&mut tx).await? {
            if !attentes.contains(&id)
                && compte_lettrable(&numero)?
                && let Ok(n) = NumeroCompte::parse(&numero)
            {
                comptes.push((id, n));
            }
        }
        tx.annuler().await?;

        // Départ : le début du dossier, ou le curseur d'une reprise (compte et groupe ; un compte
        // disparu du plan fait repartir du début).
        let (premier, mut apres) = match &prise.curseur {
            Some((c, a)) => comptes
                .iter()
                .position(|(id, _)| id == c)
                .map_or((0, None), |i| (i, a.clone())),
            None => (0, None),
        };
        let (mut pages, mut lettrages) = (0_u32, 0_u64);
        let groupes = self.reglages.groupes_par_page;
        for (compte_id, numero) in comptes.iter().skip(premier) {
            loop {
                if pages >= self.reglages.pages_max {
                    // Arrêt faute de pages : la reprise part d'ici (page de ce compte, ou début
                    // du compte courant).
                    return Ok(Passage {
                        issue: "partielle",
                        lettrages,
                        curseur: Some((*compte_id, apres)),
                    });
                }
                let page = match apres.as_deref() {
                    None => Page::premiere(groupes),
                    Some(s) => Page::apres(s, groupes)?,
                };
                let instant = self.horloge.maintenant();
                let Some(applique) = self
                    .page(
                        prise,
                        &lu.contexte,
                        tenue,
                        instant,
                        *compte_id,
                        numero,
                        page,
                    )
                    .await?
                else {
                    return Ok(Passage::sans_curseur("desactive", lettrages));
                };
                pages += u32::from(applique.groupes > 0);
                lettrages += applique.lettrages;
                apres = applique.suivant;
                if apres.is_none() {
                    break;
                }
            }
        }
        Ok(Passage::sans_curseur("appliquee", lettrages))
    }

    /// Une page d'un compte, dans sa transaction : `None` si le paramètre du dossier ne l'autorise
    /// plus. Un compte sans ligne ouverte n'ouvre aucun verrou (lecture seule, aucune trace).
    #[allow(clippy::too_many_arguments)]
    async fn page(
        &self,
        prise: &LettragePris,
        contexte: &crate::contexte_dossier::ContexteDossier,
        tenue: compta_core::DeviseTenue,
        instant: OffsetDateTime,
        compte_id: Uuid,
        numero: &NumeroCompte,
        page: Page,
    ) -> Result<Option<PageFaite>, Erreur> {
        let dossier = IdDossier::depuis_uuid(prise.dossier);
        let mut tx = self.ouvrir(prise).await?;
        if tiers_ouverts(&mut tx, compte_id).await?.is_empty() {
            tx.annuler().await?;
            return Ok(Some(PageFaite::vide()));
        }
        let circonstances = Circonstances {
            dossier,
            tenue,
            date: contexte.date_du_jour(instant)?,
            instant,
            reglages: &self.reglages.calcul,
        };
        let applique = match appliquer_page(&mut tx, &circonstances, compte_id, numero, page).await
        {
            Ok(a) => a,
            Err(ErreurApi::Conflit {
                motif: MotifConflit::LettrageAutomatiqueDesactive,
                ..
            }) => {
                tx.annuler().await?;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let fait = PageFaite {
            groupes: applique.groupes,
            lettrages: u64::try_from(applique.nombre()).unwrap_or(u64::MAX),
            suivant: applique.suivant.clone(),
        };
        let mut traces = applique.traces;
        // Le déclencheur est tracé sur le résumé de la page (dernière trace).
        if let Some(resume) = traces.last_mut() {
            resume.donnees.push(("declencheur", "evenement".to_owned()));
        }
        inscrire_traces_systeme(&mut tx, ACTION_AUDIT, instant, traces).await?;
        tx.confirmer().await?;
        Ok(Some(fait))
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
                erreur = "lettrage_evenements",
                "boucle de lettrage automatique arrêtée, relance"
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
                Ok(bilan) if bilan.prises > 0 => {
                    tracing::info!(
                        target: CIBLE,
                        prises = bilan.prises,
                        lettrages = bilan.lettrages,
                        erreurs = bilan.erreurs,
                        "passage du lettrage automatique par événements"
                    );
                }
                Ok(_) => {}
                Err(_) => {
                    tracing::error!(
                        target: CIBLE,
                        erreur = "base",
                        "passage du lettrage automatique par événements interrompu"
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

/// Résultat d'une page.
struct PageFaite {
    groupes: usize,
    lettrages: u64,
    suivant: Option<String>,
}

impl PageFaite {
    const fn vide() -> Self {
        Self {
            groupes: 0,
            lettrages: 0,
            suivant: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let defaut = |v: Vec<(&'static str, &'static str)>| {
            let f = lire(v);
            configurer(&Environnement::new(&f))
        };
        assert_eq!(defaut(vec![]), Ok(ReglagesEvenements::default()));
        let r = defaut(vec![
            ("SIGMA_LETTRAGE_EVENEMENTS_ACTIF", "false"),
            ("SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES", "5"),
            ("SIGMA_LETTRAGE_EVENEMENTS_TENTATIVES_MAX", "3"),
            ("SIGMA_LETTRAGE_EVENEMENTS_DELAI_REQUETE_SECONDES", "10"),
            ("SIGMA_LETTRAGE_EVENEMENTS_PAGES_MAX", "7"),
            ("SIGMA_LETTRAGE_EVENEMENTS_GROUPES_PAR_PAGE", "3"),
        ])
        .unwrap();
        assert!(!r.actif);
        assert_eq!(r.periode, Duration::from_secs(5));
        assert_eq!(r.tentatives_max, 3);
        assert_eq!(r.delai_requete, Duration::from_secs(10));
        assert_eq!(r.pages_max, 7);
        assert_eq!(r.groupes_par_page, 3);
        for (nom, v) in [
            ("SIGMA_LETTRAGE_EVENEMENTS_ACTIF", "oui"),
            ("SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES", "0"),
            ("SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES", "3601"),
            ("SIGMA_LETTRAGE_EVENEMENTS_TENTATIVES_MAX", "51"),
            ("SIGMA_LETTRAGE_EVENEMENTS_DELAI_REQUETE_SECONDES", "-1"),
            ("SIGMA_LETTRAGE_EVENEMENTS_PAGES_MAX", "10001"),
            ("SIGMA_LETTRAGE_EVENEMENTS_GROUPES_PAR_PAGE", "501"),
        ] {
            assert_eq!(
                defaut(vec![(nom, v)]),
                Err(ErreurConfiguration::Invalide(nom)),
                "{nom}={v}"
            );
        }
    }

    #[test]
    fn chaque_erreur_a_une_fin() {
        let conflit = |motif| ErreurApi::Conflit {
            motif,
            nombre: None,
        };
        assert!(matches!(
            fin_de(&conflit(MotifConflit::LettrageAutomatiqueDesactive)),
            Fin::Issue("desactive")
        ));
        assert!(matches!(
            fin_de(&conflit(MotifConflit::LettrageTropVolumineux)),
            Fin::Issue("trop_volumineux")
        ));
        assert!(matches!(
            fin_de(&conflit(MotifConflit::LettragePropositionPerimee)),
            Fin::Echec("perimee")
        ));
        assert!(matches!(
            fin_de(&ErreurApi::Introuvable),
            Fin::Issue("sans_objet")
        ));
        assert!(matches!(
            fin_de(&ErreurApi::DelaiDepasse),
            Fin::Echec("delai_requete")
        ));
    }
}
