//! Pipeline d'extraction : étapes `classification`, `extraction` et `proposition` du traitement
//! d'une pièce analysée (L4, PR 8 ; ADR 0039, ADR 0038, ADR 0037 ; règle absolue 6).
//!
//! # Ce que fait une tâche d'étape
//! Une tâche de la file (ADR 0022 ; natures de `0620`, planifiées **dans la transaction** de la
//! transition qui les précède) est prise avec bail, jeton de prise et `SKIP LOCKED`, une à la fois.
//! Elle ne porte que des identifiants. Pour une pièce **à l'état attendu** :
//! 1. **lecture** sous le rôle `sigma_ia`, au contexte de tenant du dossier, après une décision
//!    Cedar de l'acteur `AgentIA` (`LireContexteImputation`) : état, pièce, pages rasterisées,
//!    dossier ;
//! 2. lecture des pages dans le compartiment des dérivés (hors transaction), **empreinte
//!    recalculée** ;
//! 3. appel au modèle par [`ServiceIa`] (interrupteurs, localisation, plafonds obligatoires,
//!    réservation puis résultat) : **aucun octet ne part** si un verrou refuse ;
//! 4. la sortie est **non fiable** : validée par `ia::validation` (schéma, bornes, aucun champ de
//!    confiance) ; refusée en entier si elle ne l'est pas (code `schema`, aucune nouvelle tentative
//!    ne la réinjecte) ;
//! 5. **une** transaction `sigma_ia` : décision Cedar `ProposerAuBrouillard`, verrou de la pièce,
//!    contrôle que l'état est encore celui attendu, lignes de `extraction`, transition(s) d'état en
//!    ajout seul, entrées d'audit `audit v2` (codes seulement) ; puis, côté rôle applicatif,
//!    planification de l'étape suivante et fin de la tâche.
//!
//! **Reprise idempotente** : l'état est relu à chaque prise. Une étape déjà inscrite (arrêt entre
//! la transition et la planification de la suite) ne s'écrit pas deux fois : la suite est planifiée
//! (idempotent) et la tâche terminée ; une étape dont la pièce a changé d'état est « sans objet ».
//!
//! # Règle absolue 6
//! Aucune validation, aucun brouillon, aucun accès au journal validé : le rôle `sigma_ia` n'en a pas
//! le droit (vérifié au démarrage par [`crate::base::acteur_ia::ouvrir_pool_ia`] et par le
//! catalogue). Cette PR n'écrit **aucun brouillon** : la construction de l'écriture et
//! l'imputation sont celles de la PR 9 ; l'étape `proposition` s'arrête aujourd'hui au repli
//! manuel `imputation_absente`, après le contrôle d'idempotence (ADR 0039 point 2). Le compte
//! d'écart de change du constructeur de `compta-core` est un paramètre qu'aucune donnée du dépôt ne
//! fournit encore : il sera fourni par la PR 9 (voir l'amendement de l'ADR 0039).
//!
//! # Repli manuel
//! Tout échec mène à `manuelle` avec un code stable ([`CODES_MANUELS_PIPELINE`]), sans brouillon.
//! Une panne **d'infrastructure** (base, compartiment des dérivés) rejoue la tâche (délai doublé),
//! puis range la pièce à la dernière tentative.
//!
//! Journaux : identifiants de pièce et de tâche, étape, état, code ; ni champ extrait, ni libellé,
//! ni nom de tiers, ni texte du modèle (F2.11, ADR 0039 point 7).

mod avis_virement;
pub mod config;
pub mod controles;
mod proposition;
mod recu_facture;
pub mod releve;

use std::sync::Arc;
use std::time::Duration;

use authz::{ActionIa, Autorisation, Decision, IdAgentIa, Verdict};
use compta_core::controles_piece::Tolerance;
use compta_core::{Devise, DeviseTenue, SeuilsQualiteImage};
use fiscal::Registre;
use formats::motif::BornesMotif;
use ia::schema::{Etape, Extraction, TypeDocument, VERSION_SCHEMA};
use ia::{
    ContexteSortie, Delimiteur, DeviseConnue, FournisseurModele, Frontiere, ImagePng,
    LimitesSortie, MotifRefus, NomLogique, RequeteModele, valider_classification,
    valider_extraction,
};
use integrite::Empreinte;
use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

use self::controles::{ParametresDossier, bloquant_en_echec, controler, encoder, total_et_devise};
use crate::alertes::delai_de_rejeu;
use crate::base::appel_ia::contexte_ia;
use crate::base::avis::{NouvelAvis, inserer_avis};
use crate::base::doublon::inserer_doublon;
use crate::base::engagement::{
    NouvelleProposition as PropositionRapprochement,
    inserer_proposition as inserer_proposition_rapprochement,
};
use crate::base::extraction::{
    NouvelleClassification, NouvelleExtraction, PageADeposer, Provenance, exercices_ouverts,
    inserer_classification, inserer_extraction, lire_classification, lire_dossier,
    pages_de_la_tentative,
};
use crate::base::imputation::{
    NouveauBrouillonIa, NouvelleProposition, inserer_brouillon_ia, inserer_proposition,
};
use crate::base::releve_extrait::{NouveauReleveExtrait, inserer_releve_extrait};
use crate::base::taches::{
    AnalysePrise, NatureEtape, ouvrir_transaction_travailleur, planifier_etape,
};
use crate::base::traitement::{
    CODES_MANUELS_PIPELINE, EtatCourant, EtatTraitement, ajouter_etat, etat_courant,
    verrouiller_piece_ia,
};
use crate::base::{
    ContexteTenant, ErreurBase, IdCabinet, IdDossier, IdUtilisateur, TransactionTenant,
    ouvrir_transaction,
};
use crate::doublon::{DoublonPropose, Doublons};
use crate::ia::config::ConfigurationIa;
use crate::ia::service::{DemandeAppel, RefusIa, ServiceIa};
use crate::imputation::Donnees;
use crate::parametres_fiscaux::{ParametresDuDossier, lire_propres};
use crate::pieces::base::lire_piece;
use crate::pieces::{CleDerive, StockageDerives};
use crate::serveur::audit::{Trace, inscrire_traces_ia};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Réglages de la boucle (réglages d'instance : [`config`]). Aucune valeur propre à un pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglages {
    /// Délai entre deux passages.
    pub periode: Duration,
    /// Tâches prises par passage et par étape.
    pub lot: i64,
    /// Prises d'une même étape avant de la ranger (infrastructure) ou de l'abandonner.
    pub tentatives_max: i32,
    /// Bail d'une étape (plus long que tout ce qu'elle peut consommer).
    pub bail: time::Duration,
    /// Attente avant de relancer la boucle après une panique.
    pub relance: Duration,
    /// Délai de lecture d'une page dans le compartiment des dérivés.
    pub delai_page: Duration,
}

/// Tolérance d'arithmétique du paquet des paramètres de l'IA (`tolerance_arithmetique`, plan L4
/// C9). Une valeur absente donne l'égalité exacte : jamais une valeur inventée.
#[must_use]
pub fn tolerance_du_pack(parametres: &syscohada::ParametresIa) -> Tolerance {
    parametres
        .valeur("tolerance_arithmetique")
        .and_then(|v| Tolerance::nouvelle(Decimal::from(v)).ok())
        .unwrap_or(Tolerance::NULLE)
}

/// Bilan d'un passage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Tâches prises.
    pub prises: u32,
    /// Étapes écrites avec succès (état suivant).
    pub avancees: u32,
    /// Pièces rangées en traitement manuel.
    pub manuelles: u32,
    /// Tâches déjà écrites ou sans objet.
    pub sans_objet: u32,
    /// Tâches rejouées plus tard.
    pub reportees: u32,
    /// Erreurs de base : la tâche reste prise, reprise au bail.
    pub erreurs: u32,
    /// Tâches abandonnées après [`Reglages::tentatives_max`] prises en erreur.
    pub abandonnees: u32,
}

/// Ce qu'une étape décide, sans rien avoir écrit.
enum Sortie {
    /// À écrire : état attendu, lignes, transitions, suite.
    Ecrire(Ecriture),
    /// L'état est déjà celui d'après : planifier la suite et terminer (reprise).
    DejaFait(Option<NatureEtape>),
    /// Rien à faire (pièce absente, écartée, état dépassé).
    SansObjet,
    /// Panne d'infrastructure : à rejouer (code de l'issue de la tâche).
    Rejouer(&'static str),
}

enum Ligne {
    Classification(NouvelleClassification),
    Extraction(Box<NouvelleExtraction>),
    /// Brouillon d'origine `ia` et la proposition qui le relie à l'extraction (PR 9).
    Brouillon(Box<(NouveauBrouillonIa, NouvelleProposition)>),
    /// Relevé PDF ou image lu, en attente de revue (PR 12a) : en-tête et lignes.
    ReleveExtrait(Box<NouveauReleveExtrait>),
    /// Avis de virement (PR 12b-1) : l'avis et, s'il n'y a pas de ligne de relevé, le brouillon du
    /// mouvement provisoire (d'origine `ia`).
    Avis(Box<(NouvelAvis, Option<NouveauBrouillonIa>)>),
    /// Doublon proposé entre deux pièces du dossier (PR 10) : une proposition, jamais une action.
    Doublon(DoublonPropose),
    /// Proposition de rapprochement avec un engagement (PR 12b-2) : jamais un lettrage ni un pointage.
    Rapprochement(Box<PropositionRapprochement>),
}

struct Ecriture {
    attendu: EtatTraitement,
    tentative: i32,
    etape: &'static str,
    lignes: Vec<Ligne>,
    /// Transitions successives (état, code).
    vers: Vec<(EtatTraitement, Option<&'static str>)>,
    suite: Option<NatureEtape>,
    manuelle: bool,
    /// Données supplémentaires de la trace d'audit de l'écriture (codes seulement, F2.11).
    audit: Vec<(&'static str, String)>,
}

impl Ecriture {
    fn manuelle(
        attendu: EtatTraitement,
        tentative: i32,
        etape: &'static str,
        code: &'static str,
    ) -> Self {
        debug_assert!(CODES_MANUELS_PIPELINE.contains(&code));
        Self {
            attendu,
            tentative,
            etape,
            lignes: Vec::new(),
            vers: vec![(EtatTraitement::Manuelle, Some(code))],
            suite: None,
            manuelle: true,
            audit: Vec::new(),
        }
    }

    /// Ajoute les doublons proposés de la pièce, quelle que soit l'issue de l'étape (même une pièce
    /// rangée en traitement manuel peut être le doublon d'une autre), leur nombre à l'audit et le
    /// signal d'une lecture bornée des candidats (codes seulement, F2.11).
    fn avec_doublons(mut self, doublons: &Doublons) -> Self {
        if !doublons.propositions.is_empty() {
            self.lignes
                .extend(doublons.propositions.iter().cloned().map(Ligne::Doublon));
            self.audit
                .push(("doublons", doublons.propositions.len().to_string()));
        }
        if doublons.tronque {
            self.audit
                .push(("doublons_candidats_tronques", "1".to_owned()));
        }
        self
    }
}

struct Interne<F> {
    pool: PgPool,
    pool_ia: PgPool,
    autorisation: Arc<Autorisation>,
    agent: IdUtilisateur,
    service: ServiceIa<F>,
    config_ia: Arc<ConfigurationIa>,
    derives: Arc<dyn StockageDerives>,
    registre: Arc<Registre>,
    donnees: Arc<Donnees>,
    tolerance: Tolerance,
    limites: LimitesSortie,
    horloge: Arc<dyn Horloge>,
    reglages: Reglages,
    seuils_qualite: SeuilsQualiteImage,
    bornes_motif: BornesMotif,
}

/// Pipeline d'extraction : prend les tâches d'étape et les traite.
pub struct Pipeline<F>(Arc<Interne<F>>);

impl<F> Clone for Pipeline<F> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<F> std::fmt::Debug for Pipeline<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline")
            .field("reglages", &self.0.reglages)
            .finish_non_exhaustive()
    }
}

/// Dépendances du pipeline (regroupées : le binaire et les tests les assemblent).
pub struct Composants<F> {
    /// Pool du rôle applicatif (réclamation, planification, fin des tâches).
    pub pool: PgPool,
    /// Pool du rôle `sigma_ia` ([`crate::base::acteur_ia::ouvrir_pool_ia`]).
    pub pool_ia: PgPool,
    /// Politiques Cedar.
    pub autorisation: Arc<Autorisation>,
    /// Utilisateur technique de l'IA ([`crate::base::acteur_ia::utilisateur_technique`]).
    pub agent: IdUtilisateur,
    /// Appel gardé au modèle.
    pub service: ServiceIa<F>,
    /// Configuration de l'IA (politique de localisation, bornes).
    pub config_ia: Arc<ConfigurationIa>,
    /// Compartiment des dérivés.
    pub derives: Arc<dyn StockageDerives>,
    /// Paquets de pays et socle fiscal.
    pub registre: Arc<Registre>,
    /// Écritures types et comptes de TVA de l'imputation ([`Donnees::officielles`]).
    pub donnees: Arc<Donnees>,
    /// Tolérance d'arithmétique ([`tolerance_du_pack`]).
    pub tolerance: Tolerance,
    /// Bornes de validation de la sortie du modèle.
    pub limites: LimitesSortie,
    /// Horloge.
    pub horloge: Arc<dyn Horloge>,
    /// Réglages de la boucle.
    pub reglages: Reglages,
    /// Seuils de qualité d'image (réglages d'instance validés, ADR 0039 amendement de la PR 4d-2).
    pub seuils_qualite: SeuilsQualiteImage,
    /// Bornes d'une expression de règle d'imputation (celles des règles de relevé, ADR 0034
    /// point 8 : temps linéaire, programme borné).
    pub bornes_motif: BornesMotif,
}

fn refus_cedar() -> ErreurBase {
    ErreurBase::Donnee("action refusée à l'acteur IA par la politique")
}

fn frontiere() -> Result<Frontiere, ErreurBase> {
    Frontiere::new(&Uuid::new_v4().simple().to_string())
        .map_err(|_| ErreurBase::Donnee("frontière"))
}

/// Triplets (fournisseur, région) autorisés pour le pays et l'étape, dans l'ordre du fichier de
/// l'exploitant.
fn voies(config: &ConfigurationIa, pays: &str, etape: Etape) -> Vec<(NomLogique, NomLogique)> {
    config
        .politique
        .autorisations
        .iter()
        .filter(|a| a.pays_dossier.as_str() == pays && a.etapes.contains(&etape))
        .map(|a| (a.fournisseur.clone(), a.region.clone()))
        .collect()
}

/// Ce qu'une lecture du dossier et de la pièce rend à une étape qui appelle le modèle.
struct Lecture {
    courant: EtatCourant,
    pays: String,
    jour: time::Date,
    pages: Vec<PageADeposer>,
    type_document: Option<String>,
    devise_tenue: String,
    decimales_tenue: i16,
    exercices: Vec<(time::Date, time::Date)>,
    propres: Vec<fiscal::ParametresFiscaux>,
}

impl<F: FournisseurModele + 'static> Pipeline<F> {
    /// Pipeline sur ses composants.
    #[must_use]
    pub fn new(c: Composants<F>) -> Self {
        Self(Arc::new(Interne {
            pool: c.pool,
            pool_ia: c.pool_ia,
            autorisation: c.autorisation,
            agent: c.agent,
            service: c.service,
            config_ia: c.config_ia,
            derives: c.derives,
            registre: c.registre,
            donnees: c.donnees,
            tolerance: c.tolerance,
            limites: c.limites,
            horloge: c.horloge,
            reglages: c.reglages,
            seuils_qualite: c.seuils_qualite,
            bornes_motif: c.bornes_motif,
        }))
    }

    /// Un passage : pour chaque étape (la plus avancée d'abord, pour vider les files dans le
    /// sens du flux), prend les tâches échues et les traite.
    ///
    /// # Errors
    /// Erreur de base lors de la prise ; l'erreur d'une tâche n'interrompt pas les autres.
    pub async fn passer(&self) -> Result<Bilan, ErreurBase> {
        let i = &self.0;
        let mut bilan = Bilan::default();
        for nature in [
            NatureEtape::Proposition,
            NatureEtape::Extraction,
            NatureEtape::Classification,
        ] {
            for _ in 0..i.reglages.lot {
                let mut tx = ouvrir_transaction_travailleur(&i.pool).await?;
                let prises = tx
                    .prendre_etapes(nature, i.horloge.maintenant(), i.reglages.bail, 1)
                    .await?;
                tx.confirmer().await?;
                if prises.is_empty() {
                    break;
                }
                for tache in prises {
                    bilan.prises += 1;
                    // Une tâche reprise après `tentatives_max` prises sans jamais se terminer
                    // (arrêts répétés avant ou pendant l'étape) est abandonnée sans être
                    // rejouée : la reprise sur bail expiré est ainsi bornée, sans nouveau coût.
                    if tache.tentatives >= i.reglages.tentatives_max {
                        if self.abandonner(&tache, nature).await {
                            bilan.abandonnees += 1;
                        }
                        continue;
                    }
                    match self.traiter(nature, &tache).await {
                        Ok(Fin::Avancee) => bilan.avancees += 1,
                        Ok(Fin::Manuelle) => bilan.manuelles += 1,
                        Ok(Fin::SansObjet) => bilan.sans_objet += 1,
                        Ok(Fin::Reportee) => bilan.reportees += 1,
                        Err(erreur) => {
                            bilan.erreurs += 1;
                            if self.abandonner_si_epuisee(&tache, nature, &erreur).await {
                                bilan.abandonnees += 1;
                            }
                        }
                    }
                }
            }
        }
        Ok(bilan)
    }

    /// Boucle **supervisée** : une panique est journalisée (sans détail) et la boucle relancée.
    pub async fn superviser(&self) {
        loop {
            let boucle = self.clone();
            let mut issue = AbandonAuDrop(tokio::spawn(async move {
                boucle.boucler(std::future::pending()).await;
            }));
            let _ = (&mut issue.0).await;
            tracing::error!(
                target: CIBLE,
                erreur = "extraction",
                "boucle d'extraction des pièces arrêtée, relance"
            );
            tokio::time::sleep(self.0.reglages.relance).await;
        }
    }

    /// Boucle jusqu'à ce que `arret` se termine.
    pub async fn boucler(&self, arret: impl std::future::Future<Output = ()>) {
        tokio::pin!(arret);
        loop {
            match self.passer().await {
                Ok(b) if b.prises > 0 => tracing::info!(
                    target: CIBLE,
                    prises = b.prises,
                    erreurs = b.erreurs,
                    "passage de l'extraction des pièces"
                ),
                Ok(_) => {}
                Err(_) => tracing::error!(
                    target: CIBLE,
                    erreur = "base",
                    "passage de l'extraction des pièces interrompu"
                ),
            }
            tokio::select! {
                () = &mut arret => return,
                () = tokio::time::sleep(self.0.reglages.periode) => {}
            }
        }
    }

    async fn abandonner_si_epuisee(
        &self,
        tache: &AnalysePrise,
        nature: NatureEtape,
        erreur: &ErreurBase,
    ) -> bool {
        let i = &self.0;
        let epuisee = tache.tentatives + 1 >= i.reglages.tentatives_max;
        tracing::error!(
            target: CIBLE,
            piece = %tache.piece,
            tache = %tache.id,
            etape = nature.nom(),
            erreur = categorie(erreur),
            epuisee,
            "étape d'une pièce en erreur"
        );
        epuisee && self.abandonner(tache, nature).await
    }

    /// Abandonne une étape épuisée : range la pièce puis termine la tâche (`abandon`).
    async fn abandonner(&self, tache: &AnalysePrise, nature: NatureEtape) -> bool {
        let i = &self.0;
        // Ordre : la pièce d'abord, la tâche ensuite. Les deux écritures passent par deux pools
        // (rôle `sigma_ia` / rôle d'application) et ne peuvent partager une transaction ; dans cet
        // ordre, aucune panne intermédiaire ne laisse une pièce sans tâche : si le rangement échoue,
        // la tâche reste prise et revient à l'expiration du bail (nouvel essai) ; si c'est la
        // clôture qui échoue, la tâche revient, trouve la pièce déjà en `manuelle` et se clôt « sans
        // objet ».
        if let Err(e) = self.ranger_apres_abandon(tache, nature).await {
            tracing::error!(
                target: CIBLE,
                piece = %tache.piece,
                tache = %tache.id,
                etape = nature.nom(),
                erreur = categorie(&e),
                "rangement manuel d'une étape épuisée impossible, la tâche reste ouverte"
            );
            return false;
        }
        let maintenant = i.horloge.maintenant();
        let abandon = async {
            let mut tx = ouvrir_transaction_travailleur(&i.pool).await?;
            let t = tx
                .terminer(tache.id, tache.prise, "abandon", maintenant)
                .await?;
            tx.confirmer().await?;
            Ok::<bool, ErreurBase>(t)
        };
        abandon.await.unwrap_or(false)
    }

    /// Range en `manuelle` (`indisponible`) la pièce d'une étape abandonnée, si elle en est encore
    /// à l'état qui précède cette étape **ou** à celui qu'elle vient d'écrire.
    ///
    /// Second cas : l'étape a écrit son état, mais la planification de la suivante (autre
    /// transaction) a échoué jusqu'au plafond. On retente alors la planification ; si elle échoue
    /// encore, la pièce est rangée en `manuelle` depuis l'état « déjà fait » : sans cela elle
    /// resterait en `classee` ou `extraite` sans tâche (le retraitement exige `manuelle`).
    async fn ranger_apres_abandon(
        &self,
        tache: &AnalysePrise,
        nature: NatureEtape,
    ) -> Result<(), ErreurBase> {
        let i = &self.0;
        let (avant, apres, suite) = match nature {
            NatureEtape::Classification => (
                EtatTraitement::Analysee,
                Some(EtatTraitement::Classee),
                Some(NatureEtape::Extraction),
            ),
            NatureEtape::Extraction => (
                EtatTraitement::Classee,
                Some(EtatTraitement::Extraite),
                Some(NatureEtape::Proposition),
            ),
            NatureEtape::Proposition => (EtatTraitement::Extraite, None, None),
        };
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let courant = etat_courant(&mut tx, tache.piece).await;
        tx.annuler().await?;
        let Some(courant) = courant? else {
            return Ok(());
        };
        if Some(courant.etat) == apres {
            if let Some(suite) = suite {
                let ctx = ContexteTenant::systeme(
                    IdCabinet::depuis_uuid(tache.cabinet),
                    IdDossier::depuis_uuid(tache.dossier),
                );
                let planifiee = async {
                    let mut tx = ouvrir_transaction(&i.pool, ctx).await?;
                    planifier_etape(&mut tx, suite, tache.piece).await?;
                    tx.confirmer().await
                }
                .await;
                if planifiee.is_ok() {
                    return Ok(());
                }
            }
        } else if courant.etat != avant {
            return Ok(());
        }
        let ecriture = Ecriture::manuelle(
            courant.etat,
            courant.tentative,
            nature.nom(),
            "indisponible",
        );
        self.enregistrer(tache, &ecriture).await.map(|_| ())
    }

    fn contexte(tache: &AnalysePrise, agent: IdUtilisateur) -> ContexteTenant {
        ContexteTenant::dossier(
            IdCabinet::depuis_uuid(tache.cabinet),
            IdDossier::depuis_uuid(tache.dossier),
            agent,
        )
    }

    /// Décision Cedar de l'acteur IA ; un refus abandonne la transaction (échec fermé).
    fn verdict(&self, action: ActionIa, tache: &AnalysePrise) -> Result<Verdict, ErreurBase> {
        let id = |e| ErreurBase::Donnee(e);
        let agent = IdAgentIa::new(self.0.agent.uuid()).map_err(|_| id("agent IA"))?;
        let dossier = authz::IdDossier::new(tache.dossier).map_err(|_| id("dossier"))?;
        let cabinet = authz::IdCabinet::new(tache.cabinet).map_err(|_| id("cabinet"))?;
        let v = self
            .0
            .autorisation
            .verdict_agent_ia(agent, action, dossier, cabinet, cabinet);
        if v.decision == Decision::Autorise {
            Ok(v)
        } else {
            Err(refus_cedar())
        }
    }

    async fn traiter(&self, nature: NatureEtape, tache: &AnalysePrise) -> Result<Fin, ErreurBase> {
        let i = &self.0;
        let derniere = tache.tentatives + 1 >= i.reglages.tentatives_max;
        let sortie = match nature {
            NatureEtape::Classification => self.classifier(tache, derniere).await?,
            NatureEtape::Extraction => self.extraire(tache, derniere).await?,
            NatureEtape::Proposition => self.proposer(tache, derniere).await?,
        };
        let maintenant = i.horloge.maintenant();
        let (fin, issue, suite) = match sortie {
            Sortie::Rejouer(issue) => {
                let mut tx = ouvrir_transaction_travailleur(&i.pool).await?;
                tx.reporter(
                    tache.id,
                    tache.prise,
                    issue,
                    maintenant + delai_de_rejeu(tache.tentatives),
                    maintenant,
                )
                .await?;
                tx.confirmer().await?;
                return Ok(Fin::Reportee);
            }
            Sortie::SansObjet => (Fin::SansObjet, "sans_objet", None),
            Sortie::DejaFait(suite) => (Fin::SansObjet, "deja_fait", suite),
            Sortie::Ecrire(e) => match self.enregistrer(tache, &e).await? {
                true if e.manuelle => (Fin::Manuelle, "manuelle", None),
                true => (Fin::Avancee, "avancee", e.suite),
                false => (Fin::SansObjet, "sans_objet", None),
            },
        };
        if let Some(suite) = suite {
            let ctx = ContexteTenant::systeme(
                IdCabinet::depuis_uuid(tache.cabinet),
                IdDossier::depuis_uuid(tache.dossier),
            );
            let mut tx = ouvrir_transaction(&i.pool, ctx).await?;
            planifier_etape(&mut tx, suite, tache.piece).await?;
            tx.confirmer().await?;
        }
        let mut tx = ouvrir_transaction_travailleur(&i.pool).await?;
        tx.terminer(tache.id, tache.prise, issue, i.horloge.maintenant())
            .await?;
        tx.confirmer().await?;
        Ok(fin)
    }

    /// Lecture de l'état, de la pièce, des pages et du dossier, sous `sigma_ia`.
    async fn lire(
        &self,
        tache: &AnalysePrise,
        attendu: EtatTraitement,
        deja: EtatTraitement,
        avec_classification: bool,
    ) -> Result<Result<Lecture, Sortie>, ErreurBase> {
        let i = &self.0;
        let _ = self.verdict(ActionIa::LireContexteImputation, tache)?;
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let r = self
            .lire_dans(&mut tx, tache, attendu, deja, avec_classification)
            .await;
        tx.annuler().await?;
        r
    }

    async fn lire_dans(
        &self,
        tx: &mut TransactionTenant,
        tache: &AnalysePrise,
        attendu: EtatTraitement,
        deja: EtatTraitement,
        avec_classification: bool,
    ) -> Result<Result<Lecture, Sortie>, ErreurBase> {
        let i = &self.0;
        let piece = lire_piece(tx, tache.piece).await?;
        let courant = etat_courant(tx, tache.piece).await?;
        let (Some(piece), Some(courant)) = (piece, courant) else {
            return Ok(Err(Sortie::SansObjet));
        };
        if piece.ecart.is_some() {
            return Ok(Err(Sortie::SansObjet));
        }
        if courant.etat == deja {
            return Ok(Err(Sortie::DejaFait(None)));
        }
        if courant.etat != attendu {
            return Ok(Err(Sortie::SansObjet));
        }
        let Some(ctx) = contexte_ia(tx, i.horloge.maintenant(), &i.config_ia.fuseau).await? else {
            return Ok(Err(Sortie::SansObjet));
        };
        let Some(dossier) = lire_dossier(tx).await? else {
            return Ok(Err(Sortie::SansObjet));
        };
        let pages = pages_de_la_tentative(tx, tache.piece, courant.tentative).await?;
        let type_document = if avec_classification {
            lire_classification(tx, tache.piece, courant.tentative)
                .await?
                .map(|c| c.type_document)
        } else {
            None
        };
        let (exercices, propres) = if avec_classification {
            (
                exercices_ouverts(tx).await?,
                lire_propres(tx, &i.registre).await?,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        Ok(Ok(Lecture {
            courant,
            pays: ctx.pays,
            jour: ctx.jour,
            pages,
            type_document,
            devise_tenue: dossier.devise_tenue,
            decimales_tenue: dossier.decimales_tenue,
            exercices,
            propres,
        }))
    }

    /// Lit les pages dans le compartiment des dérivés, empreinte recalculée.
    async fn images(
        &self,
        tache: &AnalysePrise,
        pages: &[PageADeposer],
        derniere: bool,
    ) -> Result<Vec<ImagePng>, Sortie2> {
        let cabinet = IdCabinet::depuis_uuid(tache.cabinet);
        let dossier = IdDossier::depuis_uuid(tache.dossier);
        let mut images = Vec::with_capacity(pages.len());
        for p in pages {
            // Une clé qui ne porte pas le cabinet et le dossier de la tâche n'est jamais lue.
            let Some(cle) = CleDerive::relue(&p.cle, cabinet, dossier) else {
                return Err(Sortie2::Manuelle("stockage"));
            };
            let taille = usize::try_from(p.taille).map_err(|_| Sortie2::Manuelle("stockage"))?;
            let lu = tokio::time::timeout(
                self.0.reglages.delai_page,
                self.0.derives.lire(&cle, taille),
            )
            .await;
            let octets = match lu {
                Ok(Ok(o)) => o,
                Ok(Err(crate::pieces::ErreurStockage::Absent)) => {
                    return Err(Sortie2::Manuelle("stockage"));
                }
                _ if derniere => return Err(Sortie2::Manuelle("stockage")),
                _ => return Err(Sortie2::Rejouer("derives")),
            };
            if Empreinte::calculer(&octets).octets().as_slice() != p.empreinte.as_slice() {
                return Err(Sortie2::Manuelle("empreinte"));
            }
            images.push(ImagePng::new(octets).map_err(|_| Sortie2::Manuelle("empreinte"))?);
        }
        Ok(images)
    }

    /// Appelle le modèle sur les voies autorisées pour le pays ; rend la sortie brute, le
    /// fournisseur et le modèle employés, ou le repli.
    async fn appeler(
        &self,
        tache: &AnalysePrise,
        lecture_pays: &str,
        piece: Uuid,
        tentative: i32,
        requete: &RequeteModele,
        derniere: bool,
    ) -> Result<(Vec<u8>, String, String), Sortie2> {
        let i = &self.0;
        let candidates = voies(&i.config_ia, lecture_pays, requete.etape());
        let mut dernier = RefusIa::Politique(MotifRefus::LocalisationRefusee);
        for (fournisseur, region) in candidates {
            let demande = DemandeAppel {
                contexte: Self::contexte(tache, i.agent),
                piece,
                tentative,
                fournisseur: &fournisseur,
                region: &region,
                requete,
            };
            match i.service.appeler(&demande).await {
                Ok(r) => {
                    let modele = i
                        .config_ia
                        .fournisseurs
                        .get(&fournisseur)
                        .map_or_else(String::new, |f| f.technique.modele.as_str().to_owned());
                    return Ok((r.octets().to_vec(), fournisseur.as_str().to_owned(), modele));
                }
                Err(RefusIa::Politique(MotifRefus::LocalisationRefusee)) => {
                    dernier = RefusIa::Politique(MotifRefus::LocalisationRefusee);
                }
                Err(autre) => {
                    dernier = autre;
                    break;
                }
            }
        }
        Err(match dernier {
            RefusIa::Base | RefusIa::Interne(_) if !derniere => Sortie2::Rejouer("appel"),
            autre => Sortie2::Manuelle(autre.code_manuel()),
        })
    }

    fn bornes(&self) -> ia::BornesRequete {
        self.0.config_ia.bornes()
    }

    async fn classifier(&self, tache: &AnalysePrise, derniere: bool) -> Result<Sortie, ErreurBase> {
        let l = match self
            .lire(
                tache,
                EtatTraitement::Analysee,
                EtatTraitement::Classee,
                false,
            )
            .await?
        {
            Ok(l) => l,
            Err(Sortie::DejaFait(_)) => {
                return Ok(Sortie::DejaFait(Some(NatureEtape::Extraction)));
            }
            Err(s) => return Ok(s),
        };
        let t = l.courant.tentative;
        let manuel = |code| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Analysee,
                t,
                "classification",
                code,
            )))
        };
        if l.pages.is_empty() {
            return manuel("stockage");
        }
        let images = match self.images(tache, &l.pages, derniere).await {
            Ok(i) => i,
            Err(s) => return Ok(s.en(EtatTraitement::Analysee, t, "classification")),
        };
        let delimiteur = Delimiteur::new(frontiere()?);
        let Ok(requete) = RequeteModele::classification(images, &delimiteur, self.bornes()) else {
            return manuel("plafond");
        };
        let (octets, fournisseur, modele) = match self
            .appeler(tache, &l.pays, tache.piece, t, &requete, derniere)
            .await
        {
            Ok(r) => r,
            Err(s) => return Ok(s.en(EtatTraitement::Analysee, t, "classification")),
        };
        let Ok(sortie) = valider_classification(&octets, &self.0.limites) else {
            return manuel("schema");
        };
        let (c, _) = sortie.into_parts();
        if !c.type_document.extractible() {
            return manuel("type_non_pris_en_charge");
        }
        let qualite = match c.qualite {
            ia::schema::Qualite::Lisible => "lisible",
            ia::schema::Qualite::Illisible => "illisible",
            ia::schema::Qualite::Incomplet => "incomplet",
        };
        Ok(Sortie::Ecrire(Ecriture {
            attendu: EtatTraitement::Analysee,
            tentative: t,
            etape: "classification",
            lignes: vec![Ligne::Classification(NouvelleClassification {
                piece: tache.piece,
                tentative: t,
                type_document: c.type_document.code(),
                qualite,
                provenance: provenance(&requete, fournisseur, modele),
                instant: self.0.horloge.maintenant(),
            })],
            vers: vec![(EtatTraitement::Classee, None)],
            suite: Some(NatureEtape::Extraction),
            manuelle: false,
            audit: Vec::new(),
        }))
    }

    async fn extraire(&self, tache: &AnalysePrise, derniere: bool) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let l = match self
            .lire(
                tache,
                EtatTraitement::Classee,
                EtatTraitement::Extraite,
                true,
            )
            .await?
        {
            Ok(l) => l,
            Err(Sortie::DejaFait(_)) => {
                return Ok(Sortie::DejaFait(Some(NatureEtape::Proposition)));
            }
            Err(s) => return Ok(s),
        };
        let t = l.courant.tentative;
        let manuel = |code| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Classee,
                t,
                "extraction",
                code,
            )))
        };
        let Some(type_document) = l.type_document.as_deref().and_then(type_depuis_code) else {
            return manuel("schema");
        };
        if l.pages.is_empty() {
            return manuel("stockage");
        }
        let images = match self.images(tache, &l.pages, derniere).await {
            Ok(i) => i,
            Err(s) => return Ok(s.en(EtatTraitement::Classee, t, "extraction")),
        };
        let delimiteur = Delimiteur::new(frontiere()?);
        let Ok(requete) =
            RequeteModele::extraction(type_document, images, &delimiteur, self.bornes())
        else {
            return manuel("plafond");
        };
        let (octets, fournisseur, modele) = match self
            .appeler(tache, &l.pays, tache.piece, t, &requete, derniere)
            .await
        {
            Ok(r) => r,
            Err(s) => return Ok(s.en(EtatTraitement::Classee, t, "extraction")),
        };
        let Some((extraction, alertes, texte)) = self.valider_sortie(&octets, type_document, &l)
        else {
            return manuel("schema");
        };
        let controles = self.controler(&extraction, &l)?;
        let bloquant = bloquant_en_echec(&controles);
        let (total_ttc, devise) = total_et_devise(&extraction);
        let mut vers = vec![(EtatTraitement::Extraite, None)];
        if bloquant {
            vers.push((EtatTraitement::Manuelle, Some("controle_bloquant")));
        }
        Ok(Sortie::Ecrire(Ecriture {
            attendu: EtatTraitement::Classee,
            tentative: t,
            etape: "extraction",
            lignes: vec![Ligne::Extraction(Box::new(NouvelleExtraction {
                piece: tache.piece,
                tentative: t,
                // Le type de la sortie **validée** : une « facture » à total négatif est lue comme
                // un avoir (alerte `total_negatif`), jamais convertie sans trace.
                type_document: extraction.type_document().code(),
                donnees: texte,
                total_ttc,
                devise,
                alertes: alertes
                    .iter()
                    .map(|a| format!("{}:{}", a.code(), a.chemin()))
                    .collect(),
                controles: controles.iter().map(encoder).collect(),
                provenance: provenance(&requete, fournisseur, modele),
                instant: i.horloge.maintenant(),
            }))],
            suite: (!bloquant).then_some(NatureEtape::Proposition),
            manuelle: bloquant,
            vers,
            audit: Vec::new(),
        }))
    }

    fn valider_sortie(
        &self,
        octets: &[u8],
        type_document: TypeDocument,
        l: &Lecture,
    ) -> Option<(Extraction, Vec<ia::AlerteCode>, String)> {
        valider_sortie(
            octets,
            type_document,
            &l.devise_tenue,
            l.decimales_tenue,
            &self.0.limites,
        )
    }

    fn controler(
        &self,
        extraction: &Extraction,
        l: &Lecture,
    ) -> Result<Vec<compta_core::controles_piece::ResultatControle>, ErreurBase> {
        let i = &self.0;
        let donnee = ErreurBase::Donnee("devise de tenue du dossier");
        let devise = Devise::parse(&l.devise_tenue).map_err(|_| donnee)?;
        let decimales = u8::try_from(l.decimales_tenue)
            .map_err(|_| ErreurBase::Donnee("décimales de la devise de tenue"))?;
        let tenue = DeviseTenue::nouvelle(devise, decimales)
            .map_err(|_| ErreurBase::Donnee("devise de tenue du dossier"))?;
        let parametres = ParametresDuDossier::nouveau(&i.registre, &l.pays, &l.propres);
        let admis = |jour: time::Date| {
            parametres
                .applicable(jour)
                .map(|v| v.taux().iter().map(|t| t.valeur).collect::<Vec<_>>())
        };
        Ok(controler(
            extraction,
            &ParametresDossier {
                tolerance: i.tolerance,
                taux_admis: &admis,
                tenue: &tenue,
                exercices_ouverts: &l.exercices,
                aujourdhui: l.jour,
            },
        ))
    }

    /// Écrit lignes, transitions et audit dans **une** transaction `sigma_ia`, sous le verrou de
    /// la pièce. `false` : l'état n'est plus celui attendu, rien n'est écrit.
    async fn enregistrer(&self, tache: &AnalysePrise, e: &Ecriture) -> Result<bool, ErreurBase> {
        let i = &self.0;
        let lire = self.verdict(ActionIa::LireContexteImputation, tache)?;
        let proposer = self.verdict(ActionIa::ProposerAuBrouillard, tache)?;
        let instant = i.horloge.maintenant();
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        verrouiller_piece_ia(&mut tx, tache.piece).await?;
        let courant = etat_courant(&mut tx, tache.piece).await?;
        if courant
            .as_ref()
            .is_none_or(|c| c.etat != e.attendu || c.tentative != e.tentative)
        {
            tx.annuler().await?;
            return Ok(false);
        }
        for ligne in &e.lignes {
            match ligne {
                Ligne::Classification(c) => inserer_classification(&mut tx, c).await?,
                Ligne::Extraction(x) => inserer_extraction(&mut tx, x).await?,
                Ligne::Brouillon(b) => {
                    inserer_brouillon_ia(&mut tx, &b.0, instant).await?;
                    inserer_proposition(&mut tx, &b.1).await?;
                    true
                }
                Ligne::ReleveExtrait(r) => {
                    inserer_releve_extrait(&mut tx, r).await?;
                    true
                }
                Ligne::Avis(a) => {
                    if let Some(b) = &a.1 {
                        inserer_brouillon_ia(&mut tx, b, instant).await?;
                    }
                    inserer_avis(&mut tx, &a.0).await?;
                    true
                }
                Ligne::Doublon(d) => inserer_doublon(&mut tx, d, instant).await?,
                Ligne::Rapprochement(r) => {
                    inserer_proposition_rapprochement(&mut tx, r).await?;
                    true
                }
            };
        }
        let mut dernier = e.attendu;
        let mut code_final = None;
        for (etat, code) in &e.vers {
            ajouter_etat(&mut tx, tache.piece, *etat, *code, instant).await?;
            dernier = *etat;
            code_final = *code;
        }
        let dossier = IdDossier::depuis_uuid(tache.dossier);
        let portee = crate::base::audit::PorteeAudit::Dossier(dossier);
        let tentative = e.tentative.to_string();
        let mut lecture = Trace::new(portee, "piece", tache.piece);
        lecture.donnees.push(("etape", e.etape.to_owned()));
        let mut ecriture = Trace::new(portee, "piece", tache.piece);
        ecriture.donnees.push(("etape", e.etape.to_owned()));
        ecriture.donnees.push(("tentative", tentative));
        ecriture.donnees.push(("etat", dernier.nom().to_owned()));
        if let Some(c) = code_final {
            ecriture.donnees.push(("code", c.to_owned()));
        }
        ecriture.donnees.extend(e.audit.iter().cloned());
        let audit = |_| ErreurBase::Audit("trace d'audit de l'acteur IA");
        inscrire_traces_ia(
            &mut tx,
            i.agent,
            tache.id,
            ActionIa::LireContexteImputation,
            &lire,
            instant,
            vec![lecture],
        )
        .await
        .map_err(audit)?;
        inscrire_traces_ia(
            &mut tx,
            i.agent,
            tache.id,
            ActionIa::ProposerAuBrouillard,
            &proposer,
            instant,
            vec![ecriture],
        )
        .await
        .map_err(audit)?;
        tx.confirmer().await?;
        tracing::info!(
            target: CIBLE,
            piece = %tache.piece,
            etape = e.etape,
            etat = dernier.nom(),
            code = code_final.unwrap_or("aucun"),
            "étape d'une pièce écrite"
        );
        Ok(true)
    }
}

/// Issue d'une tâche, pour le bilan.
enum Fin {
    Avancee,
    Manuelle,
    SansObjet,
    Reportee,
}

/// Échec d'une sous-étape, avant d'être traduit en [`Sortie`].
enum Sortie2 {
    Manuelle(&'static str),
    Rejouer(&'static str),
}

impl Sortie2 {
    fn en(self, attendu: EtatTraitement, tentative: i32, etape: &'static str) -> Sortie {
        match self {
            Self::Manuelle(code) => {
                Sortie::Ecrire(Ecriture::manuelle(attendu, tentative, etape, code))
            }
            Self::Rejouer(issue) => Sortie::Rejouer(issue),
        }
    }
}

/// Devise **déclarée** par le modèle au niveau du document (`devise`), si c'est un code bien
/// formé. Lecture bornée par la taille déjà vérifiée par l'appelant ; la valeur ne sert qu'à
/// **ne pas effacer** une devise étrangère à la validation (voir [`valider_sortie`]).
fn devise_declaree(octets: &[u8]) -> Option<ia::valeurs::CodeDevise> {
    let v: serde_json::Value = serde_json::from_slice(octets).ok()?;
    ia::valeurs::CodeDevise::new(v.get("devise")?.as_str()?)
}

/// La sortie du modèle est **non fiable** : validée par schéma et bornes (`ia`). Rend la valeur
/// validée, ses alertes et le **JSON de la sortie validée réécrite** (qui se relit par le même
/// validateur : la revalidation de la PR 9 repart de ce texte, jamais des octets du modèle).
/// `None` : refusée en entier (code `schema`).
///
/// Contexte : la devise de tenue du dossier est la seule dont l'échelle soit connue (aucune table de
/// devises dans les données du dépôt). Une devise **déclarée différente** est ajoutée au contexte
/// avec l'échelle maximale admise, uniquement pour qu'elle soit **conservée telle quelle** dans
/// l'extraction (jamais effacée en silence : `ia` vide toute devise inconnue) ; le contrôle de
/// devise la refuse ensuite (cours requis, spec §8.4), d'où le repli manuel `controle_bloquant`.
#[must_use]
pub fn valider_sortie(
    octets: &[u8],
    type_document: TypeDocument,
    devise_tenue: &str,
    decimales_tenue: i16,
    limites: &LimitesSortie,
) -> Option<(Extraction, Vec<ia::AlerteCode>, String)> {
    if octets.len() > limites.taille_max_octets {
        return None;
    }
    let code = ia::valeurs::CodeDevise::new(devise_tenue)?;
    let decimales = u8::try_from(decimales_tenue).ok()?;
    let mut connues = vec![DeviseConnue {
        code: code.clone(),
        decimales,
    }];
    if let Some(autre) = devise_declaree(octets).filter(|d| *d != code) {
        connues.push(DeviseConnue {
            code: autre,
            decimales: ia::contexte::DECIMALES_PLAFOND,
        });
    }
    let contexte = ContexteSortie::new(code, connues).ok()?;
    let sortie = valider_extraction(octets, type_document, limites, &contexte).ok()?;
    let (extraction, alertes) = sortie.into_parts();
    // Ce qui est stocké est la sortie **validée** réécrite (champs illisibles vidés), jamais les
    // octets du modèle. jsonb refuse U+0000 : une sortie qui en porte est refusée.
    let texte = serde_json::to_string(&extraction).ok()?;
    if texte.contains("\\u0000") {
        return None;
    }
    Some((extraction, alertes, texte))
}

/// Catégorie d'une erreur pour le journal (jamais son détail).
const fn categorie(erreur: &ErreurBase) -> &'static str {
    match erreur {
        ErreurBase::Sqlx(_) => "base",
        ErreurBase::Audit(_) => "audit",
        _ => "donnee",
    }
}

fn provenance(requete: &RequeteModele, fournisseur: String, modele: String) -> Provenance {
    Provenance {
        fournisseur,
        modele,
        prompt_nom: requete.prompt().nom.to_owned(),
        prompt_version: requete.prompt().version,
        schema_version: VERSION_SCHEMA,
    }
}

fn type_depuis_code(code: &str) -> Option<TypeDocument> {
    [
        TypeDocument::FactureAchat,
        TypeDocument::FactureVente,
        TypeDocument::AvoirAchat,
        TypeDocument::AvoirVente,
        TypeDocument::Recu,
        TypeDocument::ReleveBancaire,
        TypeDocument::ReleveMobileMoney,
        TypeDocument::AvisVirement,
    ]
    .into_iter()
    .find(|t| t.code() == code)
}

/// Abandonne la tâche si la supervision est abandonnée : la boucle ne lui survit pas.
struct AbandonAuDrop(tokio::task::JoinHandle<()>);

impl Drop for AbandonAuDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::assert_is_empty)]
    use super::*;

    #[test]
    fn les_doublons_et_la_troncature_s_ajoutent_a_l_ecriture_sans_valeur() {
        use crate::doublon::DoublonPropose;
        let d = DoublonPropose::paire(
            uuid::Uuid::from_u128(1),
            uuid::Uuid::from_u128(2),
            2,
            "logique_probable",
            "fusion",
        );
        let base =
            || Ecriture::manuelle(EtatTraitement::Extraite, 1, "proposition", "tiers_inconnu");
        let e = base().avec_doublons(&Doublons::default());
        assert!(e.lignes.is_empty() && e.audit.is_empty());
        let e = base().avec_doublons(&Doublons {
            propositions: vec![d],
            tronque: true,
        });
        assert_eq!(e.lignes.len(), 1);
        assert_eq!(
            e.audit,
            vec![
                ("doublons", "1".to_owned()),
                ("doublons_candidats_tronques", "1".to_owned())
            ]
        );
    }

    fn limites() -> LimitesSortie {
        LimitesSortie {
            taille_max_octets: 64 * 1024,
            profondeur_max: 8,
            lignes_max: 20,
            mouvements_max: 50,
            lignes_tva_max: 5,
            retenues_max: 5,
            coordonnees_max: 3,
            alertes_max: 7,
            texte_max: 80,
            justification_max: 200,
        }
    }

    fn facture(devise: &str) -> Vec<u8> {
        format!(
            r#"{{"version":1,"type_document":"facture_achat","numero":"F-1","date":"2026-03-10",
            "lignes":[{{"designation":"A","quantite":"1","prix_unitaire":"100.00",
                        "montant_ht":"100.00","taux_tva":"10"}}],
            "total_ht":"100.00","tva":[{{"taux":"10","montant":"10.00"}}],
            "total_ttc":"110.00","devise":"{devise}"}}"#
        )
        .into_bytes()
    }

    #[test]
    fn une_devise_etrangere_est_conservee_jamais_effacee() {
        // Pays fictif ZZ : devise de tenue « ZZD », autre devise « ZZE ».
        let (e, alertes, texte) = valider_sortie(
            &facture("ZZE"),
            TypeDocument::FactureAchat,
            "ZZD",
            2,
            &limites(),
        )
        .unwrap();
        let Extraction::Facture(f) = e else {
            panic!("facture attendue")
        };
        assert_eq!(
            f.devise.valeur().map(ia::valeurs::CodeDevise::as_str),
            Some("ZZE")
        );
        assert!(alertes.is_empty(), "{alertes:?}");
        assert!(texte.contains("ZZE"));
    }

    #[test]
    fn la_devise_de_tenue_et_une_devise_mal_formee_se_valident_comme_avant() {
        let (e, _, _) = valider_sortie(
            &facture("ZZD"),
            TypeDocument::FactureAchat,
            "ZZD",
            2,
            &limites(),
        )
        .unwrap();
        let Extraction::Facture(f) = e else {
            panic!("facture attendue")
        };
        assert_eq!(
            f.devise.valeur().map(ia::valeurs::CodeDevise::as_str),
            Some("ZZD")
        );
        // Forme invalide : illisible (alerte), jamais prise pour une devise.
        let (e, alertes, _) = valider_sortie(
            &facture("zzd"),
            TypeDocument::FactureAchat,
            "ZZD",
            2,
            &limites(),
        )
        .unwrap();
        let Extraction::Facture(f) = e else {
            panic!("facture attendue")
        };
        assert!(f.devise.est_illisible());
        assert!(!alertes.is_empty());
    }

    #[test]
    fn le_texte_stocke_est_la_sortie_validee_et_se_relit() {
        let (e, _, texte) = valider_sortie(
            &facture("ZZE"),
            TypeDocument::FactureAchat,
            "ZZD",
            2,
            &limites(),
        )
        .unwrap();
        let (relue, _, _) = valider_sortie(
            texte.as_bytes(),
            TypeDocument::FactureAchat,
            "ZZD",
            2,
            &limites(),
        )
        .unwrap();
        assert_eq!(relue, e);
    }
}
