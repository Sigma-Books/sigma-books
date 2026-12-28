//! Superviseur du bac à sable : étape `analyse` du traitement d'une pièce (L4, PR 4 ; ADR 0035,
//! ADR 0039 points 1 à 3 ; menaces F4.1 à F4.8, F2.17, R33).
//!
//! # Ce que fait une tâche `analyse`
//! La tâche de la file (ADR 0022, nature `analyse`, créée **dans la transaction du dépôt** par
//! [`crate::base::traitement::recevoir_piece`]) est prise par un [`Superviseur`], avec bail, jeton de
//! prise et `SKIP LOCKED`, une à la fois. Pour une pièce à l'état `recue` :
//! 1. lecture de la ligne de la pièce, **sous le contexte de son seul dossier** (RLS forcée,
//!    rôle applicatif) ;
//! 2. lecture de l'objet dans le stockage (hors de toute transaction), **empreinte recalculée**
//!    (F3.1) ;
//! 3. le **bac à sable** ([`bac_a_sable`]) : un processus confiné par pièce, sans réseau, base,
//!    secret ni fichier ; son message est validé sans décoder un pixel ;
//! 4. l'**antivirus** ([`antivirus`]) sur les octets de la pièce, **seulement** si le bac à sable
//!    a admis le fichier (un fichier hors bornes n'est pas envoyé à l'antivirus, ADR 0035 point 5) ;
//! 5. dans **une** transaction de tenant : verrou de la pièce, `analyse_piece`, transition
//!    d'état (`analysee`, `quarantaine` ou `manuelle`) et entrée d'audit, puis fin de la tâche.
//!
//! Tout échec **mène à `manuelle`** avec un code stable, sans écriture ni brouillon : la pièce
//! reste déposée et le cabinet la saisit comme en L2 (ADR 0039 point 3 ; Odoo
//! `account_document_import_mixin.py:330-368` : retour arrière et message, jamais d'écriture ;
//! Tryton `document_incoming/document.py:228-256` : traitement en file, fichier conservé).
//! Une panne **d'infrastructure** (stockage injoignable, bac à sable qui ne se confine plus,
//! antivirus injoignable) rejoue la tâche (délai doublé, [`Reglages::tentatives_max`]) avant de
//! ranger la pièce : stockage et bac à sable en `manuelle`, antivirus en `quarantaine` (verdict
//! `indetermine`).
//!
//! # Dérogation du système (ADR 0022 point 8, ADR 0025 point 9, ADR 0039 point 1, R33)
//! L'acteur est le **système** : aucune décision Cedar (aucune personne n'agit). Garde-fous
//! consignés par l'ADR 0039 point 1 et la menace R33 : une transaction de tenant ordinaire au
//! contexte d'**un seul** dossier (RLS forcée, rôle applicatif, jamais un rôle qui la contourne) ;
//! **aucune donnée comptable lue** (la ligne de la pièce et son objet, rien d'autre) ; seules
//! écritures : `analyse_piece`, `traitement_piece`, l'audit du dossier (acteur `systeme`, code de
//! l'état seulement) et la tâche elle-même ; **aucun brouillon**, aucune écriture, aucune
//! modification de la pièce. Le pipeline d'IA (étapes suivantes, acteur `AgentIA`, rôle
//! `sigma_ia`) n'existe pas encore : cette PR n'appelle aucun modèle.
//!
//! # Refus de démarrer sans bac à sable (échec fermé, ADR 0035 point 3)
//! [`demarrer`] exécute l'**auto-test** (le vrai worker sur un PNG de contrôle : il n'accepte de lire
//! un fichier qu'après avoir posé tous ses verrous, sinon il sort sans rien lire) et interroge
//! l'antivirus. En cas d'échec, ou **sans antivirus configuré**, le pipeline **ne démarre pas** :
//! aucune tâche n'est réclamée, aucun dépôt n'en crée, les pièces restent en traitement manuel.
//! L'instance démarre (Fondations §5.2).
//!
//! Journaux : identifiants de pièce et de tâche, état, code, durée ; ni nom de fichier, ni contenu,
//! ni nom de tiers (F2.11, ADR 0039 point 7).

pub mod antivirus;
pub mod bac_a_sable;
pub mod clamav;
pub mod config;

use std::sync::Arc;
use std::time::Duration;

use compta_core::MesureImage;
use integrite::Empreinte;
use integrite::audit::{Acteur, Evenement, Ressource, Symbole, Texte, Uuid as UuidAudit};
use sqlx::PgPool;
use uuid::Uuid;
use worker_documents::{CodeErreur, TypeReel};

use self::antivirus::{Antivirus, Verdict};
use self::bac_a_sable::{BacASable, ErreurBac, Issue};
use crate::alertes::delai_de_rejeu;
use crate::base::audit::{PorteeAudit, inscrire};
use crate::base::taches::{
    AnalysePrise, NatureEtape, SujetNotification, alerter, ouvrir_transaction_travailleur,
    planifier_etape,
};
use crate::base::traitement::{
    CodeManuel, EtatTraitement, IssueBacASable, NouveauDerive, NouvelleAnalyse, ajouter_etat,
    etat_courant, inserer_analyse, inserer_derive, lister_derives, marquer_derive_purge,
    planifier_purge, verrouiller_piece,
};
use crate::base::{
    ContexteTenant, ErreurBase, IdCabinet, IdDossier, ouvrir_transaction,
    ouvrir_transaction_lecture,
};
use crate::pieces::base::{Piece, lire_piece};
use crate::pieces::{CleDerive, ErreurStockage, Stockage, StockageDerives, TypePiece};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Réglages du superviseur (réglages d'instance : [`crate::serveur::config`], `SIGMA_ANALYSE_*`).
/// Aucune valeur propre à un pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglages {
    /// Délai entre deux passages de la boucle.
    pub periode: Duration,
    /// Analyses prises par passage.
    pub lot: i64,
    /// Échecs d'**infrastructure** d'une même analyse avant de ranger la pièce.
    pub tentatives_max: i32,
    /// Bail d'une analyse prise : plus long que la durée du bac à sable, de l'antivirus et de la
    /// lecture de l'objet (ADR 0022 point 4).
    pub bail: time::Duration,
    /// Attente avant de relancer la boucle après son arrêt inattendu (panique).
    pub relance: Duration,
    /// Délai de **chaque** appel hors du bac à sable : lecture de l'objet, antivirus. Un appel qui
    /// ne répond pas ne doit pas arrêter la boucle séquentielle, donc tout le pipeline ; un délai
    /// dépassé vaut une panne de l'appel (rejeu, puis repli).
    pub delai_externe: Duration,
    /// Durée de conservation des dérivés (pages rasterisées) avant leur purge : réglage d'instance
    /// (`SIGMA_DERIVES_PURGE_HEURES`), jamais une valeur de pays.
    pub conservation_derives: time::Duration,
}

/// Raison pour laquelle le pipeline ne démarre pas (échec fermé). Codes stables, visibles à
/// l'administrateur dans le journal ; aucun détail de l'hôte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RefusDemarrage {
    /// Le bac à sable n'a pas passé l'auto-test (binaire absent, confinement refusé par le noyau,
    /// réponse inattendue).
    #[error("bac à sable indisponible : le pipeline des pièces ne démarre pas")]
    BacASable,
    /// Aucun antivirus n'est configuré : un fichier ne serait pas analysé.
    #[error("antivirus non configuré : le pipeline des pièces ne démarre pas")]
    AntivirusAbsent,
    /// L'antivirus ne répond pas ou ses signatures sont périmées.
    #[error("antivirus indisponible : le pipeline des pièces ne démarre pas")]
    AntivirusIndisponible,
    /// Aucun compartiment de dérivés n'est configuré : les pages rasterisées n'auraient pas de
    /// destination.
    #[error("dérivés non configurés : le pipeline des pièces ne démarre pas")]
    DerivesAbsents,
    /// Le compartiment des dérivés ne répond pas ou ne permet pas de supprimer (purge impossible).
    #[error("dérivés indisponibles : le pipeline des pièces ne démarre pas")]
    DerivesIndisponibles,
}

/// Contrôles de démarrage du pipeline (ADR 0035 point 3). Rend le superviseur prêt à tourner,
/// ou la raison du refus. L'appelant (le binaire) déclare ensuite l'analyse active
/// ([`crate::pieces::Pieces::activer_analyse`]) ; en cas de refus, il n'en fait rien et les
/// dépôts ne planifient aucune analyse.
///
/// # Errors
/// [`RefusDemarrage`].
pub async fn demarrer(
    pool: PgPool,
    stockage: Arc<dyn Stockage>,
    derives: Option<Arc<dyn StockageDerives>>,
    bac: BacASable,
    antivirus: Option<Arc<dyn Antivirus>>,
    horloge: Arc<dyn Horloge>,
    reglages: Reglages,
) -> Result<Superviseur, RefusDemarrage> {
    bac.auto_test()
        .await
        .map_err(|_| RefusDemarrage::BacASable)?;
    let antivirus = antivirus.ok_or(RefusDemarrage::AntivirusAbsent)?;
    antivirus
        .verifier()
        .await
        .map_err(|_| RefusDemarrage::AntivirusIndisponible)?;
    let derives = derives.ok_or(RefusDemarrage::DerivesAbsents)?;
    derives
        .verifier()
        .await
        .map_err(|_| RefusDemarrage::DerivesIndisponibles)?;
    Ok(Superviseur {
        pool,
        stockage,
        derives,
        bac,
        antivirus,
        horloge,
        reglages,
        suite_ia: false,
    })
}

/// Bilan d'un passage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Analyses prises.
    pub prises: u32,
    /// Pièces analysées et saines.
    pub analysees: u32,
    /// Pièces en quarantaine.
    pub quarantaines: u32,
    /// Pièces rangées en traitement manuel.
    pub manuelles: u32,
    /// Analyses rejouées plus tard (panne d'infrastructure).
    pub reportees: u32,
    /// Analyses sans objet (pièce absente ou écartée, état déjà passé).
    pub sans_objet: u32,
    /// Erreurs de base : la tâche reste prise, reprise au bail.
    pub erreurs: u32,
    /// Analyses **abandonnées** après [`Reglages::tentatives_max`] prises toutes en erreur : la
    /// tâche est terminée (issue `abandon`), la pièce reste à l'état `recue`, sans verdict.
    pub abandonnees: u32,
    /// Passage **suspendu** : l'antivirus ne répond pas ou ses signatures sont périmées ; aucune
    /// analyse n'a été prise.
    pub suspendu: bool,
    /// Dérivés purgés (pièces dont la conservation est échue).
    pub purgees: u32,
    /// Purges reportées (compartiment des dérivés injoignable).
    pub purges_reportees: u32,
}

/// Superviseur du bac à sable : prend les tâches `analyse` et les traite.
#[derive(Clone)]
pub struct Superviseur {
    pool: PgPool,
    stockage: Arc<dyn Stockage>,
    derives: Arc<dyn StockageDerives>,
    bac: BacASable,
    antivirus: Arc<dyn Antivirus>,
    horloge: Arc<dyn Horloge>,
    reglages: Reglages,
    /// Planifie l'étape `classification` du pipeline d'extraction quand la pièce est `analysee`
    /// (PR 8). Faux : la pièce reste `analysee` (pipeline d'extraction inactif).
    suite_ia: bool,
}

impl std::fmt::Debug for Superviseur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Superviseur")
            .field("reglages", &self.reglages)
            .finish_non_exhaustive()
    }
}

/// Mesure de qualité du **document** d'après les indicateurs du worker, déjà revérifiés par le
/// décodeur du message (bornes structurelles) et agrégés **au pire des pages** : netteté et
/// contraste les plus bas, rognage le plus haut. `None` dès qu'une page n'est pas mesurée ou
/// qu'une valeur sort de ses bornes : la qualité n'est alors jamais « suffisante » (ADR 0035
/// section M, ADR 0039 amendement de la PR 4d-2). La seule source est le worker confiné.
#[must_use]
pub fn mesure_du_document(indicateurs: &worker_documents::Indicateurs) -> Option<MesureImage> {
    let m = indicateurs.mesure?;
    MesureImage::nouvelle(indicateurs.cote_court, m.nettete, m.contraste, m.rognage)
}

/// Ce qu'une analyse décide pour la pièce.
enum Sortie {
    /// Pièce saine : état `analysee`.
    Analysee(NouvelleAnalyse, Vec<NouveauDerive>),
    /// Antivirus : `infecte` ou `indetermine`, état `quarantaine`.
    Quarantaine(NouvelleAnalyse, Verdict),
    /// Repli manuel : code stable, et l'analyse du bac à sable s'il a parlé.
    Manuelle(CodeManuel, Option<NouvelleAnalyse>),
    /// Rien à faire (pièce absente, écartée ou déjà traitée).
    SansObjet,
    /// Panne d'infrastructure : à rejouer (code de l'issue de la tâche).
    Rejouer(&'static str),
}

/// Issue d'une tâche, pour le bilan.
enum Fin {
    Analysee,
    Quarantaine,
    Manuelle,
    Reportee,
    SansObjet,
}

impl Superviseur {
    /// Active la suite du pipeline : une pièce `analysee` planifie sa classification (le
    /// pipeline d'extraction est démarré par le binaire, voie L4 PR 8).
    #[must_use]
    pub const fn avec_suite_ia(mut self, active: bool) -> Self {
        self.suite_ia = active;
        self
    }

    /// Un passage : prend les analyses échues, une à la fois (le bail ne couvre que celle qui est
    /// en cours), et les traite.
    ///
    /// # Errors
    /// Erreur de base lors de la prise. L'erreur d'une tâche n'interrompt pas les autres : elle
    /// est comptée dans [`Bilan::erreurs`].
    pub async fn passer(&self) -> Result<Bilan, ErreurBase> {
        let mut bilan = Bilan::default();
        // Des pièces ne sont pas déclarées saines sur un antivirus muet ou des signatures
        // périmées : le passage est suspendu (journal d'erreur), les tâches restent en attente.
        let antivirus_pret =
            tokio::time::timeout(self.reglages.delai_externe, self.antivirus.verifier())
                .await
                .is_ok_and(|r| r.is_ok());
        let analyses = if antivirus_pret {
            self.reglages.lot
        } else {
            bilan.suspendu = true;
            tracing::error!(
                target: CIBLE,
                erreur = "antivirus",
                "antivirus indisponible ou signatures périmées : analyses suspendues"
            );
            0
        };
        for _ in 0..analyses {
            let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
            let prises = tx
                .prendre_analyses(self.horloge.maintenant(), self.reglages.bail, 1)
                .await?;
            tx.confirmer().await?;
            if prises.is_empty() {
                break;
            }
            for tache in prises {
                bilan.prises += 1;
                match self.traiter(&tache).await {
                    Ok(Fin::Analysee) => bilan.analysees += 1,
                    Ok(Fin::Quarantaine) => bilan.quarantaines += 1,
                    Ok(Fin::Manuelle) => bilan.manuelles += 1,
                    Ok(Fin::Reportee) => bilan.reportees += 1,
                    Ok(Fin::SansObjet) => bilan.sans_objet += 1,
                    Err(erreur) => {
                        bilan.erreurs += 1;
                        if self.abandonner_si_epuisee(&tache, &erreur).await {
                            bilan.abandonnees += 1;
                        }
                    }
                }
            }
        }
        self.purger_les_derives(&mut bilan).await?;
        Ok(bilan)
    }

    /// Journalise l'erreur d'une tâche (code stable, jamais la valeur) et, si la tâche a été
    /// prise [`Reglages::tentatives_max`] fois sans jamais aboutir, la **termine** (issue
    /// `abandon`) : une tâche qui échoue toujours ne se reprend pas sans fin. La pièce reste à
    /// l'état `recue` (aucun verdict), comme au dépôt sans analyse. Rend `true` si la tâche est
    /// abandonnée.
    async fn abandonner_si_epuisee(&self, tache: &AnalysePrise, erreur: &ErreurBase) -> bool {
        let prises = tache.tentatives + 1;
        let epuisee = prises >= self.reglages.tentatives_max;
        tracing::error!(
            target: CIBLE,
            piece = %tache.piece,
            tache = %tache.id,
            erreur = code_erreur(erreur),
            prises,
            epuisee,
            "analyse d'une pièce en erreur"
        );
        if !epuisee {
            return false;
        }
        let maintenant = self.horloge.maintenant();
        let abandon = async {
            let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
            let terminee = tx
                .terminer(tache.id, tache.prise, "abandon", maintenant)
                .await?;
            tx.confirmer().await?;
            Ok::<bool, ErreurBase>(terminee)
        };
        match abandon.await {
            Ok(terminee) => {
                if terminee {
                    tracing::error!(
                        target: CIBLE,
                        piece = %tache.piece,
                        tache = %tache.id,
                        "analyse d'une pièce abandonnée : tentatives épuisées"
                    );
                }
                terminee
            }
            // La base ne répond pas : la tâche reste prise, reprise au bail.
            Err(_) => false,
        }
    }

    /// Purge les dérivés des pièces dont la conservation est échue (tâches `purge`).
    async fn purger_les_derives(&self, bilan: &mut Bilan) -> Result<(), ErreurBase> {
        for _ in 0..self.reglages.lot {
            let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
            let prises = tx
                .prendre_purges(self.horloge.maintenant(), self.reglages.bail, 1)
                .await?;
            tx.confirmer().await?;
            if prises.is_empty() {
                break;
            }
            for tache in prises {
                match self.purger(&tache).await {
                    Ok(true) => bilan.purgees += 1,
                    Ok(false) => bilan.purges_reportees += 1,
                    Err(erreur) => {
                        bilan.erreurs += 1;
                        tracing::error!(
                            target: CIBLE,
                            piece = %tache.piece,
                            tache = %tache.id,
                            erreur = code_erreur(&erreur),
                            "purge des dérivés en erreur"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Supprime les objets des dérivés non purgés de la pièce, puis les marque purgés et inscrit
    /// l'audit. Rend `false` si le compartiment n'a pas répondu : la tâche est reportée (rien n'est
    /// marqué purgé tant que l'objet existe).
    async fn purger(&self, tache: &AnalysePrise) -> Result<bool, ErreurBase> {
        let cabinet = IdCabinet::depuis_uuid(tache.cabinet);
        let dossier = IdDossier::depuis_uuid(tache.dossier);
        let contexte = ContexteTenant::systeme(cabinet, dossier);
        let mut lecture = ouvrir_transaction_lecture(&self.pool, contexte).await?;
        let derives = lister_derives(&mut lecture, tache.piece).await?;
        lecture.annuler().await?;
        let mut cles = Vec::new();
        for d in derives.iter().filter(|d| d.purgee_le.is_none()) {
            // Une clé qui ne porte pas le cabinet et le dossier de la tâche n'est jamais supprimée.
            if let Some(cle) = CleDerive::relue(&d.cle, cabinet, dossier) {
                cles.push(cle);
            }
        }
        for cle in &cles {
            if self.supprimer_derive(cle).await.is_err() {
                let maintenant = self.horloge.maintenant();
                let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
                tx.reporter(
                    tache.id,
                    tache.prise,
                    "derives",
                    maintenant + delai_de_rejeu(tache.tentatives),
                    maintenant,
                )
                .await?;
                tx.confirmer().await?;
                tracing::warn!(
                    target: CIBLE,
                    piece = %tache.piece,
                    issue = "derives",
                    "purge des dérivés reportée"
                );
                return Ok(false);
            }
        }
        let instant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction(&self.pool, contexte).await?;
        let mut n = 0u32;
        for cle in &cles {
            if marquer_derive_purge(&mut tx, tache.piece, cle.as_str(), instant).await? {
                n += 1;
            }
        }
        if n > 0 {
            let evenement = evenement_audit(
                "PurgerDerivesPiece",
                tache.piece,
                &[("derives", &n.to_string())],
            )?;
            inscrire(&mut tx, PorteeAudit::Dossier(dossier), instant, evenement).await?;
        }
        tx.confirmer().await?;
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        tx.terminer(tache.id, tache.prise, "purgee", self.horloge.maintenant())
            .await?;
        tx.confirmer().await?;
        tracing::info!(target: CIBLE, piece = %tache.piece, derives = n, "dérivés purgés");
        Ok(true)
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
                erreur = "analyse",
                "boucle d'analyse des pièces arrêtée, relance"
            );
            tokio::time::sleep(self.reglages.relance).await;
        }
    }

    /// Boucle jusqu'à ce que `arret` se termine ; une erreur de passage est journalisée (code
    /// seul) et la boucle continue.
    pub async fn boucler(&self, arret: impl std::future::Future<Output = ()>) {
        tokio::pin!(arret);
        loop {
            match self.passer().await {
                Ok(bilan) if bilan.prises > 0 => {
                    tracing::info!(
                        target: CIBLE,
                        prises = bilan.prises,
                        erreurs = bilan.erreurs,
                        "passage de l'analyse des pièces"
                    );
                }
                Ok(_) => {}
                Err(_) => {
                    tracing::error!(
                        target: CIBLE,
                        erreur = "base",
                        "passage de l'analyse des pièces interrompu"
                    );
                }
            }
            tokio::select! {
                () = &mut arret => return,
                () = tokio::time::sleep(self.reglages.periode) => {}
            }
        }
    }

    async fn traiter(&self, tache: &AnalysePrise) -> Result<Fin, ErreurBase> {
        let contexte = ContexteTenant::systeme(
            IdCabinet::depuis_uuid(tache.cabinet),
            IdDossier::depuis_uuid(tache.dossier),
        );
        let derniere = tache.tentatives + 1 >= self.reglages.tentatives_max;
        let sortie = self.analyser(tache, contexte, derniere).await?;
        let maintenant = self.horloge.maintenant();
        let (fin, issue) = match sortie {
            Sortie::Rejouer(issue) => {
                let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
                tx.reporter(
                    tache.id,
                    tache.prise,
                    issue,
                    maintenant + delai_de_rejeu(tache.tentatives),
                    maintenant,
                )
                .await?;
                tx.confirmer().await?;
                tracing::warn!(
                    target: CIBLE,
                    piece = %tache.piece,
                    issue,
                    tentatives = tache.tentatives + 1,
                    "analyse d'une pièce reportée"
                );
                return Ok(Fin::Reportee);
            }
            Sortie::SansObjet => (Fin::SansObjet, "sans_objet"),
            Sortie::Analysee(a, derives) => {
                let ecrit = self
                    .enregistrer(
                        tache,
                        contexte,
                        EtatTraitement::Analysee,
                        None,
                        Some(a),
                        &derives,
                    )
                    .await;
                if !matches!(ecrit, Ok(true)) {
                    // Rien n'est inscrit : les pages déjà écrites n'ont aucun lien en base.
                    self.retirer_orphelins(tache, contexte, &derives).await;
                }
                ecrit?;
                (Fin::Analysee, "analysee")
            }
            Sortie::Quarantaine(a, verdict) => {
                self.enregistrer(
                    tache,
                    contexte,
                    EtatTraitement::Quarantaine,
                    Some(verdict.nom()),
                    Some(a),
                    &[],
                )
                .await?;
                (Fin::Quarantaine, "quarantaine")
            }
            Sortie::Manuelle(code, analyse) => {
                self.enregistrer(
                    tache,
                    contexte,
                    EtatTraitement::Manuelle,
                    Some(code.nom()),
                    analyse,
                    &[],
                )
                .await?;
                (Fin::Manuelle, "manuelle")
            }
        };
        let mut tx = ouvrir_transaction_travailleur(&self.pool).await?;
        tx.terminer(tache.id, tache.prise, issue, self.horloge.maintenant())
            .await?;
        tx.confirmer().await?;
        Ok(fin)
    }

    /// Lit la pièce et son objet, interroge le bac à sable puis l'antivirus, sans rien écrire.
    async fn analyser(
        &self,
        tache: &AnalysePrise,
        contexte: ContexteTenant,
        derniere: bool,
    ) -> Result<Sortie, ErreurBase> {
        // 1. La pièce et son état, sous le contexte de son seul dossier.
        let mut lecture = ouvrir_transaction_lecture(&self.pool, contexte).await?;
        let piece = lire_piece(&mut lecture, tache.piece).await?;
        let etat = etat_courant(&mut lecture, tache.piece).await?;
        lecture.annuler().await?;
        let (Some(piece), Some(etat)) = (piece, etat) else {
            return Ok(Sortie::SansObjet);
        };
        if piece.ecart.is_some() || etat.etat != EtatTraitement::Recue {
            return Ok(Sortie::SansObjet);
        }
        let tentative = etat.tentative;
        // 2. L'objet, hors de toute transaction ; l'empreinte est recalculée (F3.1).
        let taille = usize::try_from(piece.taille).map_err(|_| ErreurBase::Donnee("taille"))?;
        let octets = match self.lire_objet(&piece, taille, derniere).await {
            Ok(o) => o,
            Err(sortie) => return Ok(sortie),
        };
        if Empreinte::calculer(&octets) != piece.empreinte {
            return Ok(Sortie::Manuelle(CodeManuel::Empreinte, None));
        }
        // 3. Le bac à sable : un processus confiné neuf.
        let instant = self.horloge.maintenant();
        let traitement = match self.bac.traiter(&octets).await {
            Ok(t) => t,
            Err(ErreurBac::ConfinementIndisponible | ErreurBac::Lancement) if !derniere => {
                return Ok(Sortie::Rejouer("bac_a_sable"));
            }
            Err(_) => {
                // Le bac à sable manque depuis plusieurs essais : la pièce est rangée, l'analyse
                // consigne un échec interne.
                let analyse = NouvelleAnalyse {
                    piece: tache.piece,
                    tentative,
                    analysee_le: instant,
                    issue: IssueBacASable::Echec(CodeErreur::ErreurInterne.identifiant()),
                    duree_ms: 0,
                };
                return Ok(Sortie::Manuelle(CodeManuel::BacASable, Some(analyse)));
            }
        };
        let duree_ms = u32::try_from(traitement.duree.as_millis()).unwrap_or(u32::MAX);
        let analyse = |issue| NouvelleAnalyse {
            piece: tache.piece,
            tentative,
            analysee_le: instant,
            issue,
            duree_ms,
        };
        let pages = match traitement.issue {
            Issue::Refus(code) => {
                return Ok(Sortie::Manuelle(
                    CodeManuel::BacASable,
                    Some(analyse(IssueBacASable::Refuse(code.identifiant()))),
                ));
            }
            Issue::Echec(code) => {
                return Ok(Sortie::Manuelle(
                    CodeManuel::BacASable,
                    Some(analyse(IssueBacASable::Echec(code.identifiant()))),
                ));
            }
            Issue::Pages(p) => p,
        };
        // Le type réel vu par le bac à sable est celui reconnu au dépôt : sinon le message est
        // incohérent avec la pièce (ADR 0035 point 4).
        let attendu = match piece.type_piece {
            TypePiece::Pdf => Some(TypeReel::Pdf),
            TypePiece::Jpeg => Some(TypeReel::Jpeg),
            TypePiece::Png => Some(TypeReel::Png),
            TypePiece::NoteOd | TypePiece::Texte => None,
        };
        if attendu != Some(pages.type_reel) {
            return Ok(Sortie::Manuelle(
                CodeManuel::BacASable,
                Some(analyse(IssueBacASable::Echec(
                    CodeErreur::SortieInvalide.identifiant(),
                ))),
            ));
        }
        let largeur_max = pages.images.iter().map(|i| i.largeur).max().unwrap_or(1);
        let hauteur_max = pages.images.iter().map(|i| i.hauteur).max().unwrap_or(1);
        // 4. L'antivirus, sur les octets de la pièce, **après** le bac à sable.
        let verdict = match self.verdict_antivirus(&octets, derniere).await {
            Ok(v) => v,
            Err(sortie) => return Ok(sortie),
        };
        let admis = analyse(IssueBacASable::Admis {
            type_reel: pages.type_reel.mime(),
            pages: pages.pages,
            largeur_max,
            hauteur_max,
            antivirus: verdict,
            qualite: mesure_du_document(&pages.indicateurs()),
        });
        if verdict != Verdict::Sain {
            return Ok(Sortie::Quarantaine(admis, verdict));
        }
        // 5. Les pages rasterisées ne sont écrites **qu'après** un verdict `sain` (ADR 0035
        // point 5) : jamais pour un fichier infecté, indéterminé ou refusé.
        self.ecrire_les_derives(tache, tentative, &pages, admis, derniere)
            .await
    }

    /// Écrit une page rasterisée par image dans le compartiment des dérivés (clé neuve chacune).
    async fn ecrire_les_derives(
        &self,
        tache: &AnalysePrise,
        tentative: i32,
        pages: &worker_documents::Succes,
        admis: NouvelleAnalyse,
        derniere: bool,
    ) -> Result<Sortie, ErreurBase> {
        let cabinet = IdCabinet::depuis_uuid(tache.cabinet);
        let dossier = IdDossier::depuis_uuid(tache.dossier);
        let mut ecrites: Vec<(CleDerive, NouveauDerive)> = Vec::new();
        for (i, image) in pages.images.iter().enumerate() {
            let cle = CleDerive::nouvelle(cabinet, dossier);
            let depot = tokio::time::timeout(
                self.reglages.delai_externe,
                self.derives.deposer(&cle, &image.octets),
            )
            .await;
            if !matches!(depot, Ok(Ok(()))) {
                // Écriture partielle : les pages déjà écrites sont retirées (au mieux), puis la
                // tâche est rejouée ou rangée. Un retrait qui échoue laisse des objets sans lien
                // en base : consigné (nombre seulement), l'exploitant les retire par la règle de
                // cycle de vie du compartiment.
                let mut restes = 0u32;
                for (cle, _) in &ecrites {
                    if self.supprimer_derive(cle).await.is_err() {
                        restes += 1;
                    }
                }
                if restes > 0 {
                    tracing::error!(
                        target: CIBLE,
                        piece = %tache.piece,
                        restes,
                        erreur = "derives_orphelins",
                        "dérivés écrits sans lien en base, retrait impossible"
                    );
                }
                return Ok(if derniere {
                    Sortie::Manuelle(CodeManuel::Stockage, Some(admis))
                } else {
                    Sortie::Rejouer("derives")
                });
            }
            let derive = NouveauDerive {
                piece: tache.piece,
                tentative,
                page: u32::try_from(i + 1).map_err(|_| ErreurBase::Donnee("page"))?,
                cle: cle.as_str().to_owned(),
                taille: image.octets.len(),
                empreinte: Empreinte::calculer(&image.octets),
                largeur: image.largeur,
                hauteur: image.hauteur,
                cree_le: self.horloge.maintenant(),
            };
            ecrites.push((cle, derive));
        }
        Ok(Sortie::Analysee(
            admis,
            ecrites.into_iter().map(|(_, d)| d).collect(),
        ))
    }

    /// Supprime un dérivé **sous délai** ([`Reglages::delai_externe`]) ; un délai dépassé vaut une
    /// panne du compartiment.
    async fn supprimer_derive(&self, cle: &CleDerive) -> Result<(), ErreurStockage> {
        tokio::time::timeout(self.reglages.delai_externe, self.derives.supprimer(cle))
            .await
            .unwrap_or(Err(ErreurStockage::Injoignable))
    }

    /// Retire les objets des dérivés dont l'inscription en base n'a **pas** abouti (erreur après
    /// l'écriture, ou état de la pièce changé entre-temps). Un échec de la base est ambigu (la
    /// validation a pu réussir) : seuls les objets **absents de la liste des dérivés de la pièce**
    /// sont supprimés, jamais un objet inscrit. Au mieux : ce qui ne peut être retiré est consigné
    /// (nombre seulement, jamais une clé : elle cite le cabinet et le dossier) pour que
    /// l'exploitant le retire par la règle de cycle de vie du compartiment.
    async fn retirer_orphelins(
        &self,
        tache: &AnalysePrise,
        contexte: ContexteTenant,
        derives: &[NouveauDerive],
    ) {
        if derives.is_empty() {
            return;
        }
        let (cabinet, dossier) = (
            IdCabinet::depuis_uuid(tache.cabinet),
            IdDossier::depuis_uuid(tache.dossier),
        );
        let inscrites = async {
            let mut lecture = ouvrir_transaction_lecture(&self.pool, contexte).await?;
            let l = lister_derives(&mut lecture, tache.piece).await?;
            lecture.annuler().await?;
            Ok::<_, ErreurBase>(l)
        }
        .await;
        let mut restes = 0u32;
        match inscrites {
            Ok(inscrites) => {
                for d in derives {
                    if inscrites.iter().any(|i| i.cle == d.cle) {
                        continue;
                    }
                    let retire = match CleDerive::relue(&d.cle, cabinet, dossier) {
                        Some(cle) => self.supprimer_derive(&cle).await.is_ok(),
                        None => false,
                    };
                    if !retire {
                        restes += 1;
                    }
                }
            }
            // La base ne répond pas : on ne sait pas lesquels sont inscrits, aucun n'est supprimé.
            Err(_) => restes = u32::try_from(derives.len()).unwrap_or(u32::MAX),
        }
        if restes > 0 {
            tracing::error!(
                target: CIBLE,
                piece = %tache.piece,
                restes,
                erreur = "derives_orphelins",
                "dérivés écrits sans lien en base, non retirés"
            );
        }
    }

    /// Lit l'objet dans le stockage, **sous délai** ([`Reglages::delai_externe`]) : un appel qui ne
    /// répond pas ne bloque pas la boucle. Absent : repli `stockage` ; panne ou délai dépassé :
    /// rejeu, puis repli à la dernière tentative.
    async fn lire_objet(
        &self,
        piece: &Piece,
        taille: usize,
        derniere: bool,
    ) -> Result<Vec<u8>, Sortie> {
        let lecture = tokio::time::timeout(
            self.reglages.delai_externe,
            self.stockage.lire(&piece.cle, &piece.version, taille),
        )
        .await;
        match lecture {
            Ok(Ok(o)) => Ok(o),
            Ok(Err(ErreurStockage::Absent)) => Err(Sortie::Manuelle(CodeManuel::Stockage, None)),
            Ok(Err(_)) | Err(_) if derniere => Err(Sortie::Manuelle(CodeManuel::Stockage, None)),
            Ok(Err(_)) | Err(_) => Err(Sortie::Rejouer("stockage")),
        }
    }

    /// Interroge l'antivirus **sous délai** ([`Reglages::delai_externe`]) : panne ou délai dépassé
    /// rejouent la tâche, puis valent `indetermine` à la dernière tentative.
    async fn verdict_antivirus(&self, octets: &[u8], derniere: bool) -> Result<Verdict, Sortie> {
        match tokio::time::timeout(self.reglages.delai_externe, self.antivirus.analyser(octets))
            .await
        {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(_)) | Err(_) if !derniere => Err(Sortie::Rejouer("antivirus")),
            Ok(Err(_)) | Err(_) => Ok(Verdict::Indetermine),
        }
    }

    /// Écrit l'analyse, la transition et l'audit dans **une** transaction de tenant, sous le
    /// verrou de la pièce. Si l'état de la pièce a changé entre-temps (autre passage), rien n'est
    /// écrit (`false`).
    async fn enregistrer(
        &self,
        tache: &AnalysePrise,
        contexte: ContexteTenant,
        etat: EtatTraitement,
        code: Option<&str>,
        analyse: Option<NouvelleAnalyse>,
        derives: &[NouveauDerive],
    ) -> Result<bool, ErreurBase> {
        let instant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction(&self.pool, contexte).await?;
        if !verrouiller_piece(&mut tx, tache.piece).await? {
            tx.annuler().await?;
            return Ok(false);
        }
        let courant = etat_courant(&mut tx, tache.piece).await?;
        let Some(courant) = courant.filter(|c| c.etat == EtatTraitement::Recue) else {
            tx.annuler().await?;
            return Ok(false);
        };
        if let Some(a) = &analyse {
            inserer_analyse(&mut tx, a).await?;
        }
        ajouter_etat(&mut tx, tache.piece, etat, code, instant).await?;
        for d in derives {
            inserer_derive(&mut tx, d).await?;
        }
        if self.suite_ia && etat == EtatTraitement::Analysee {
            // Même transaction : la tâche de classification n'existe que si l'état `analysee` est
            // écrit, et inversement (reprise idempotente, ADR 0039 point 2).
            planifier_etape(&mut tx, NatureEtape::Classification, tache.piece).await?;
        }
        if !derives.is_empty() {
            // Les dérivés sont purgés à la fin de leur conservation (tâche `purge`, même
            // transaction : elle n'existe que si l'analyse est enregistrée).
            planifier_purge(
                &mut tx,
                tache.piece,
                instant + self.reglages.conservation_derives,
            )
            .await?;
        }
        if etat == EtatTraitement::Quarantaine {
            // Même transaction : l'alerte n'existe que si la quarantaine est écrite. Une seule
            // alerte non terminée par dossier (index unique de `0692`), sans donnée de la pièce.
            alerter(&mut tx, SujetNotification::PieceEnQuarantaine, None, None).await?;
        }
        let tentative = courant.tentative.to_string();
        let nombre = derives.len().to_string();
        let mut donnees = vec![("etat", etat.nom()), ("tentative", tentative.as_str())];
        if let Some(code) = code {
            donnees.push(("code", code));
        }
        if !derives.is_empty() {
            donnees.push(("derives", nombre.as_str()));
        }
        let evenement = evenement_audit("AnalyserPiece", tache.piece, &donnees)?;
        inscrire(
            &mut tx,
            PorteeAudit::Dossier(IdDossier::depuis_uuid(tache.dossier)),
            instant,
            evenement,
        )
        .await?;
        tx.confirmer().await?;
        tracing::info!(
            target: CIBLE,
            piece = %tache.piece,
            etat = etat.nom(),
            code = code.unwrap_or("aucun"),
            "pièce analysée"
        );
        Ok(true)
    }
}

/// Code stable d'une erreur de base pour le journal (jamais le message : il peut citer une valeur).
const fn code_erreur(erreur: &ErreurBase) -> &'static str {
    match erreur {
        ErreurBase::Sqlx(_) => "base",
        ErreurBase::Audit(_) => "audit",
        ErreurBase::Donnee(_) => "donnee",
        ErreurBase::RoleTropPrivilegie(_)
        | ErreurBase::ContexteDeDossier
        | ErreurBase::VersionParametresIllisible => "contexte",
    }
}

/// Événement d'audit de l'acteur système sur une pièce : l'action, la pièce, des codes et des
/// nombres seulement (jamais un nom de fichier ni un contenu, F2.11).
fn evenement_audit(
    action: &str,
    piece: Uuid,
    donnees: &[(&str, &str)],
) -> Result<Evenement, ErreurBase> {
    let invalide = || ErreurBase::Audit("événement d'analyse invalide");
    let mut evenement = Evenement::new(
        Acteur::Systeme,
        Symbole::parse(action).map_err(|_| invalide())?,
        Ressource {
            genre: Symbole::parse("piece").map_err(|_| invalide())?,
            id: UuidAudit::depuis_octets(*piece.as_bytes()),
        },
    );
    for (nom, valeur) in donnees {
        evenement = evenement
            .avec_donnee(
                Symbole::parse(nom).map_err(|_| invalide())?,
                Texte::parse(valeur).map_err(|_| invalide())?,
            )
            .map_err(|_| invalide())?;
    }
    Ok(evenement)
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
    use compta_core::{DefautImage, QualiteImage, SeuilsQualiteImage, evaluer_image};
    use worker_documents::{FormatImage, ImagePage, IndicateursPage, Succes};

    use super::*;

    fn page(l: u32, h: u32, i: Option<(u32, u8, u16)>) -> ImagePage {
        ImagePage {
            format: FormatImage::Png,
            largeur: l,
            hauteur: h,
            indicateurs: i.map(|(nettete, contraste, rognage)| IndicateursPage {
                nettete,
                contraste,
                rognage,
            }),
            octets: Vec::new(),
        }
    }

    fn document(pages: Vec<ImagePage>) -> Succes {
        Succes {
            type_reel: TypeReel::Pdf,
            pages: u32::try_from(pages.len()).unwrap(),
            images: pages,
        }
    }

    #[test]
    fn le_document_est_juge_sur_sa_pire_page_jamais_sur_la_moyenne() {
        // Une page nette et une page floue : la moyenne des nettetés (1 025) passerait le seuil
        // « suffisant » (500), le pire des pages (50) non.
        let d = document(vec![
            page(1_240, 1_754, Some((2_000, 200, 0))),
            page(1_240, 1_754, Some((50, 200, 0))),
        ]);
        let m = mesure_du_document(&d.indicateurs()).unwrap();
        assert_eq!(m.nettete(), 50);
        let e = evaluer_image(Some(m), &SeuilsQualiteImage::DE_DEPART);
        assert_eq!(e.classe, QualiteImage::Basse);
        assert_eq!(e.defauts, vec![DefautImage::Nettete]);
        // Deux pages nettes : suffisante.
        let d = document(vec![
            page(1_240, 1_754, Some((2_000, 200, 0))),
            page(1_240, 1_754, Some((900, 150, 10))),
        ]);
        let m = mesure_du_document(&d.indicateurs()).unwrap();
        assert_eq!((m.nettete(), m.contraste(), m.rognage()), (900, 150, 10));
        assert_eq!(
            evaluer_image(Some(m), &SeuilsQualiteImage::DE_DEPART).classe,
            QualiteImage::Suffisante
        );
    }

    #[test]
    fn une_page_non_mesuree_ou_hors_bornes_rend_le_document_non_mesure() {
        let d = document(vec![
            page(1_240, 1_754, Some((2_000, 200, 0))),
            page(1_240, 1_754, None),
        ]);
        assert_eq!(mesure_du_document(&d.indicateurs()), None);
        let d = document(vec![page(1_240, 1_754, Some((u32::MAX, 200, 0)))]);
        assert_eq!(mesure_du_document(&d.indicateurs()), None);
        assert_eq!(
            mesure_du_document(&document(Vec::new()).indicateurs()),
            None
        );
    }

    #[test]
    fn les_bornes_de_compta_core_sont_celles_du_protocole() {
        assert_eq!(
            compta_core::qualite_image::NETTETE_MAX,
            worker_documents::NETTETE_MAX
        );
        assert_eq!(
            compta_core::qualite_image::ROGNAGE_MAX,
            worker_documents::ROGNAGE_MAX
        );
    }
}
