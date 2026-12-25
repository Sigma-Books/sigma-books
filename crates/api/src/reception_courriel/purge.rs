//! Purge de la file `courriel_attente` (ADR 0044 amendement du 2026-12-24, « Purge indépendante du
//! travailleur du dépôt » ; ADR 0022). Boucle **propre**, qui ne dépend ni du bac à sable, ni du
//! stockage, ni de la décision Cedar : tant que l'instance tourne, aucun message n'est gardé
//! au-delà de `expire_le` (au plus 7 jours par contrainte de colonne ; 24 heures par défaut).
//!
//! Un message expiré est **pris** (bail, jeton de prise), son abandon est consigné
//! ([`super::abandon::consigner_abandon`]), puis la ligne est supprimée. Un arrêt entre les deux
//! étapes rejoue la consignation sans effet (idempotente).

use std::sync::Arc;

use sqlx::PgPool;

use super::abandon::{MessageAbandonne, consigner_abandon};
use super::config::ReglagesReception;
use super::{Commun, Echec, depuis_base, identite_depot};
use crate::alertes::AbandonAuDrop;
use crate::base::ErreurBase;
use crate::base::reception_courriel::{CodeCompteur, MotifAbandon, ouvrir_transaction_courriel};
use crate::serveur::journal::CIBLE;
use crate::serveur::session::Horloge;

/// Bilan d'un passage de la purge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BilanPurge {
    /// Messages expirés supprimés (abandon consigné ou compteur), forcés compris.
    pub purges: u32,
    /// Messages supprimés **sans** que leur abandon ait pu être consigné (après `tentatives_max`
    /// essais) : seul le compteur anonyme `abandon` en garde la trace (et ce bilan).
    pub forcees: u32,
}

/// La purge de la file du courriel.
#[derive(Clone)]
pub struct Purgeur(Commun);

impl std::fmt::Debug for Purgeur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Purgeur(..)")
    }
}

impl Purgeur {
    /// Purge sur le pool du rôle `sigma_courriel` ; l'utilisateur technique `depot_courriel` est
    /// résolu ici avec le pool applicatif (jamais passé par l'appelant).
    ///
    /// # Errors
    /// Erreur de base, ou utilisateur technique absent (instance non migrée).
    pub async fn nouveau(
        pool: PgPool,
        pool_application: &PgPool,
        horloge: Arc<dyn Horloge>,
        reglages: ReglagesReception,
    ) -> Result<Self, ErreurBase> {
        let depot = identite_depot(pool_application).await?;
        Ok(Self(Commun {
            pool,
            depot,
            horloge,
            reglages,
        }))
    }

    /// Un passage : les messages expirés, un à la fois.
    ///
    /// **Borne dure** : l'abandon d'un message se consigne dans son dossier ; si cette écriture
    /// échoue (droit refusé, audit, contrainte, panne), le message reste en file et est repris au
    /// bail suivant, **au plus `tentatives_max` fois**. À la dernière, la ligne et son corps sont
    /// supprimés **même si l'abandon n'a pas pu être consigné** : seul le compteur anonyme
    /// `abandon` reste. L'erreur n'est pas absorbée pour autant : elle est rendue (après le
    /// passage de tous les autres messages) pour que la boucle la journalise.
    ///
    /// # Errors
    /// [`Echec`] : la première erreur rencontrée (base, droits, audit).
    pub async fn passer(&self) -> Result<BilanPurge, Echec> {
        let c = &self.0;
        let mut bilan = BilanPurge::default();
        let mut premiere: Option<Echec> = None;
        for _ in 0..c.reglages.lot {
            let mut tx = ouvrir_transaction_courriel(&c.pool)
                .await
                .map_err(|e| depuis_base(&e))?;
            let prises = tx
                .prendre_expirees(c.horloge.maintenant(), c.reglages.bail, 1)
                .await
                .map_err(|e| depuis_base(&e))?;
            tx.confirmer().await.map_err(|e| depuis_base(&e))?;
            let Some(m) = prises.into_iter().next() else {
                break;
            };
            let resultat = consigner_abandon(
                c,
                &MessageAbandonne {
                    jeton_hache: &m.jeton_hache,
                    empreinte: &m.empreinte,
                    spf: m.spf,
                    dkim: m.dkim,
                    dmarc: m.dmarc,
                    recu_le: m.recu_le,
                    motif: MotifAbandon::Expire,
                },
            )
            .await;
            let (compteur, forcee) = match resultat {
                Ok(compteur) => (compteur, false),
                Err(e) => {
                    premiere.get_or_insert(e);
                    if m.tentatives < c.reglages.tentatives_max {
                        continue;
                    }
                    (Some(CodeCompteur::Abandon), true)
                }
            };
            let mut a_compter = compteur;
            if !forcee {
                // Cas normal : le compteur éventuel et la suppression dans une même transaction.
                match self.supprimer(&m, compteur).await {
                    Ok(()) => {
                        bilan.purges += 1;
                        continue;
                    }
                    Err(e) => {
                        premiere.get_or_insert(e);
                        if m.tentatives < c.reglages.tentatives_max {
                            continue;
                        }
                        // Dernière prise : la suppression ne dépend plus du compteur.
                        a_compter = Some(CodeCompteur::Abandon);
                    }
                }
            }
            // **Borne dure absolue** : on supprime D'ABORD, sans compteur dans la même transaction ;
            // un compteur qu'on ne peut pas écrire (droit refusé, contrainte) ne garde jamais un
            // corps. Le compteur vient ensuite ; son échec est journalisé (code seul), rendu à
            // la fin du passage, et n'arrête pas le lot.
            if let Err(e) = self.supprimer(&m, None).await {
                premiere.get_or_insert(e);
                continue;
            }
            bilan.purges += 1;
            bilan.forcees += 1;
            if let Some(code) = a_compter
                && let Err(e) = self.compter(code).await
            {
                tracing::error!(
                    target: CIBLE,
                    erreur = e.code(),
                    "compteur de la purge du courriel non écrit"
                );
                premiere.get_or_insert(e);
            }
        }
        premiere.map_or(Ok(bilan), Err)
    }

    /// Supprime la ligne prise (au jeton de prise), avec son compteur éventuel dans la même
    /// transaction.
    async fn supprimer(
        &self,
        m: &crate::base::reception_courriel::Expiree,
        compteur: Option<CodeCompteur>,
    ) -> Result<(), Echec> {
        let c = &self.0;
        let mut tx = ouvrir_transaction_courriel(&c.pool)
            .await
            .map_err(|e| depuis_base(&e))?;
        if let Some(code) = compteur {
            tx.compter(code, c.horloge.maintenant())
                .await
                .map_err(|e| depuis_base(&e))?;
        }
        tx.supprimer(m.id, m.prise)
            .await
            .map_err(|e| depuis_base(&e))?;
        tx.confirmer().await.map_err(|e| depuis_base(&e))
    }

    /// Incrémente un compteur anonyme, seul.
    async fn compter(&self, code: CodeCompteur) -> Result<(), Echec> {
        let c = &self.0;
        let mut tx = ouvrir_transaction_courriel(&c.pool)
            .await
            .map_err(|e| depuis_base(&e))?;
        tx.compter(code, c.horloge.maintenant())
            .await
            .map_err(|e| depuis_base(&e))?;
        tx.confirmer().await.map_err(|e| depuis_base(&e))
    }

    /// Supervise la boucle : relancée après un arrêt inattendu (panique).
    pub async fn superviser(&self) {
        loop {
            let boucle = self.clone();
            let mut issue = AbandonAuDrop(tokio::spawn(async move {
                boucle.boucler(std::future::pending()).await;
            }));
            let _ = (&mut issue.0).await;
            tracing::error!(
                target: CIBLE,
                erreur = "purge_courriel",
                "boucle de purge du courriel arrêtée, relance"
            );
            tokio::time::sleep(self.0.reglages.relance).await;
        }
    }

    /// Boucle jusqu'à ce que `arret` se termine. Une erreur est journalisée (code seul) et la
    /// boucle continue : la purge ne s'arrête pas pour une panne de base.
    pub async fn boucler(&self, arret: impl std::future::Future<Output = ()>) {
        tokio::pin!(arret);
        loop {
            if let Err(e) = self.passer().await {
                tracing::error!(
                    target: CIBLE,
                    erreur = e.code(),
                    "passage de la purge du courriel interrompu"
                );
            }
            tokio::select! {
                () = &mut arret => return,
                () = tokio::time::sleep(self.0.reglages.periode_purge) => {}
            }
        }
    }
}
