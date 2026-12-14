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

pub mod config;
pub mod controles;

use std::sync::Arc;
use std::time::Duration;

use authz::{ActionIa, Autorisation, Decision, IdAgentIa, Verdict};
use compta_core::controles_piece::Tolerance;
use compta_core::{Devise, DeviseTenue};
use fiscal::Registre;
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
use crate::base::extraction::{
    NouvelleClassification, NouvelleExtraction, PageADeposer, Provenance, brouillon_ia_existe,
    exercices_ouverts, inserer_classification, inserer_extraction, lire_classification,
    lire_dossier, pages_de_la_tentative,
};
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
use crate::ia::config::ConfigurationIa;
use crate::ia::service::{DemandeAppel, RefusIa, ServiceIa};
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
        }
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
    tolerance: Tolerance,
    limites: LimitesSortie,
    horloge: Arc<dyn Horloge>,
    reglages: Reglages,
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
    /// Tolérance d'arithmétique ([`tolerance_du_pack`]).
    pub tolerance: Tolerance,
    /// Bornes de validation de la sortie du modèle.
    pub limites: LimitesSortie,
    /// Horloge.
    pub horloge: Arc<dyn Horloge>,
    /// Réglages de la boucle.
    pub reglages: Reglages,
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
            tolerance: c.tolerance,
            limites: c.limites,
            horloge: c.horloge,
            reglages: c.reglages,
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
            erreur = match erreur {
                ErreurBase::Sqlx(_) => "base",
                ErreurBase::Audit(_) => "audit",
                _ => "donnee",
            },
            epuisee,
            "étape d'une pièce en erreur"
        );
        if !epuisee {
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
        let terminee = abandon.await.unwrap_or(false);
        if terminee {
            // Au mieux : la pièce n'attend pas indéfiniment une étape abandonnée, elle passe en
            // traitement manuel (retraitement possible). Un échec laisse la pièce à son état.
            let _ = self.ranger_apres_abandon(tache, nature).await;
        }
        terminee
    }

    /// Range en `manuelle` (`indisponible`) la pièce d'une étape abandonnée, si elle en est encore
    /// à l'état qui précède cette étape.
    async fn ranger_apres_abandon(
        &self,
        tache: &AnalysePrise,
        nature: NatureEtape,
    ) -> Result<(), ErreurBase> {
        let i = &self.0;
        let attendu = match nature {
            NatureEtape::Classification => EtatTraitement::Analysee,
            NatureEtape::Extraction => EtatTraitement::Classee,
            NatureEtape::Proposition => EtatTraitement::Extraite,
        };
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let courant = etat_courant(&mut tx, tache.piece).await;
        tx.annuler().await?;
        let Some(courant) = courant?.filter(|c| c.etat == attendu) else {
            return Ok(());
        };
        let ecriture = Ecriture::manuelle(attendu, courant.tentative, nature.nom(), "indisponible");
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
            NatureEtape::Proposition => self.proposer(tache).await?,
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
        let Some((extraction, alertes, texte)) = self.valider_sortie(octets, type_document, &l)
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
                type_document: type_document.code(),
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
        }))
    }

    /// La sortie du modèle est **non fiable** : validée par schéma et bornes (`ia`). Rend la valeur
    /// validée, ses alertes et le texte JSON à inscrire ; `None` : refusée en entier (code `schema`).
    ///
    /// Contexte de validation : la devise de tenue du dossier est la seule connue (aucune table de
    /// devises dans les données du dépôt) ; une autre devise est lue « illisible ».
    fn valider_sortie(
        &self,
        octets: Vec<u8>,
        type_document: TypeDocument,
        l: &Lecture,
    ) -> Option<(Extraction, Vec<ia::AlerteCode>, String)> {
        let code = ia::valeurs::CodeDevise::new(&l.devise_tenue)?;
        let decimales = u8::try_from(l.decimales_tenue).ok()?;
        let contexte =
            ContexteSortie::new(code.clone(), vec![DeviseConnue { code, decimales }]).ok()?;
        let sortie = valider_extraction(&octets, type_document, &self.0.limites, &contexte).ok()?;
        // jsonb refuse U+0000 : une sortie qui en porte (même dans un champ vidé) est refusée.
        let texte = String::from_utf8(octets).ok()?;
        if texte.contains("\\u0000") {
            return None;
        }
        let (extraction, alertes) = sortie.into_parts();
        Some((extraction, alertes, texte))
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

    /// Étape `proposition` : contrôle d'idempotence (aucun brouillon d'origine `ia` lié à la
    /// pièce, ADR 0039 point 2), puis repli `imputation_absente` (l'imputation et la construction
    /// de l'écriture sont celles de la PR 9). **Aucun brouillon n'est écrit ici.**
    async fn proposer(&self, tache: &AnalysePrise) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let _ = self.verdict(ActionIa::LireContexteImputation, tache)?;
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let lu = async {
            let courant = etat_courant(&mut tx, tache.piece).await?;
            let Some(c) = courant else {
                return Ok::<_, ErreurBase>(Err(Sortie::SansObjet));
            };
            match c.etat {
                EtatTraitement::Extraite => {}
                EtatTraitement::Proposee => return Ok(Err(Sortie::DejaFait(None))),
                _ => return Ok(Err(Sortie::SansObjet)),
            }
            let existe = brouillon_ia_existe(&mut tx, tache.piece).await?;
            Ok(Ok((c.tentative, existe)))
        }
        .await;
        tx.annuler().await?;
        let (tentative, existe) = match lu? {
            Ok(v) => v,
            Err(s) => return Ok(s),
        };
        let code = if existe {
            "proposition_existante"
        } else {
            "imputation_absente"
        };
        Ok(Sortie::Ecrire(Ecriture::manuelle(
            EtatTraitement::Extraite,
            tentative,
            "proposition",
            code,
        )))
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
