//! Couche 4 de la déduplication : reçu d'un achat déjà facturé (L4, PR 10b-2 ; ADR 0040 point 1.4
//! et amendement de la PR 10b-2 ; spec §9.3 : « écriture d'achat (facture) + écriture de caisse
//! (reçu comme preuve du règlement) — jamais deux achats »).
//!
//! Une **proposition de lien** seulement (`doublon_piece`, couche 4) : aucune écriture, aucun
//! brouillon, aucune fusion. Un reçu n'a d'ailleurs aucune voie d'imputation (il se traite à la
//! main), donc « jamais deux achats » tient par construction ; la proposition aide l'humain à
//! rattacher le reçu à la facture déjà comptabilisée ou en cours, en **preuve du règlement**. La
//! décision (`lien` ou `distinct`) est humaine et journalisée (PR 10b-1, `DecideDoublon`).
//!
//! La recherche est **symétrique** : à l'arrivée du reçu, on cherche les factures d'achat du
//! dossier ; à l'arrivée d'une facture d'achat, on cherche les reçus. Avoirs et ventes ne sont
//! jamais lus (D5, et le type de document est un filtre de la requête). Tout reste dans le dossier
//! du contexte (RLS et filtres de requête, F3.5).

use compta_core::{CleAchatPaye, DeviseTenue};
use ia::TypeDocument;
use ia::schema::{Extraction, Facture};
use uuid::Uuid;

use super::avis_virement::reconnaitre_partie;
use super::{Ecriture, Lecture, Pipeline, Sortie, valider_sortie};
use crate::avis::FENETRE_PAR_DEFAUT_JOURS;
use crate::base::avis::reglages_de_rapprochement;
use crate::base::doublon::candidats_du_dossier;
use crate::base::imputation::{TiersLu, tiers_actifs};
use crate::base::traitement::EtatTraitement;
use crate::base::{ErreurBase, TransactionTenant};
use crate::doublon::{
    CANDIDATS_MAX, Doublons, cle_achat_facture, cle_achat_recu, proposer_achats_payes,
};
use ia::FournisseurModele;

/// Genre du tiers d'un achat.
const GENRE_FOURNISSEUR: &str = "fournisseur";

impl<F: FournisseurModele + 'static> Pipeline<F> {
    /// Étape `proposition` d'un **reçu** : aucune imputation (traitement manuel, comme avant), mais
    /// les factures d'achat du dossier qui sont le même achat sont **proposées en lien**
    /// (couche 4), écrites avec l'issue de l'étape.
    pub(super) async fn proposer_recu(
        &self,
        tx: &mut TransactionTenant,
        piece: Uuid,
        l: &Lecture,
        donnees: &str,
    ) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let manuelle = Ecriture::manuelle(
            EtatTraitement::Extraite,
            l.courant.tentative,
            "proposition",
            "imputation_absente",
        );
        // La sortie stockée est **revalidée** (ADR 0038 point 2) ; illisible : pas de couche 4.
        let Some((Extraction::Recu(recu), _, _)) = valider_sortie(
            donnees.as_bytes(),
            TypeDocument::Recu,
            &l.devise_tenue,
            l.decimales_tenue,
            &i.limites,
        ) else {
            return Ok(Sortie::Ecrire(manuelle));
        };
        let tenue = Self::devise_de_tenue(l)?;
        let tiers_du_dossier = tiers_actifs(tx).await?;
        let types_identifiant = Self::types_identifiant(&l.pays)?;
        let tiers = reconnaitre_partie(
            tx,
            &tiers_du_dossier,
            &types_identifiant,
            recu.commercant.as_ref(),
            GENRE_FOURNISSEUR,
        )
        .await?;
        let Some(cle) = cle_achat_recu(&recu, tiers, &tenue) else {
            return Ok(Sortie::Ecrire(manuelle));
        };
        let doublons = self
            .achats_payes(
                tx,
                piece,
                l,
                &cle,
                TypeDocument::FactureAchat,
                (&tiers_du_dossier, &types_identifiant),
                &tenue,
            )
            .await?;
        Ok(Sortie::Ecrire(manuelle.avec_doublons(&doublons)))
    }

    /// Reçus du dossier qui sont le même achat que cette **facture d'achat** (couche 4, sens
    /// inverse : la facture arrive après le reçu). Ni avoir ni vente : l'appelant ne présente que
    /// des factures d'achat.
    pub(super) async fn recus_de_la_facture(
        &self,
        tx: &mut TransactionTenant,
        piece: Uuid,
        l: &Lecture,
        (facture, tiers): (&Facture, Option<Uuid>),
        tiers_du_dossier: (&[TiersLu], &[String]),
        tenue: &DeviseTenue,
    ) -> Result<Doublons, ErreurBase> {
        let Some(cle) = cle_achat_facture(facture, tiers, tenue) else {
            return Ok(Doublons::default());
        };
        self.achats_payes(
            tx,
            piece,
            l,
            &cle,
            TypeDocument::Recu,
            tiers_du_dossier,
            tenue,
        )
        .await
    }

    /// Pièces du dossier de type `autre` qui sont le même achat que `cle`. Chaque candidat est
    /// **revalidé** et son tiers retrouvé **comme celui de la pièce** (jamais lu dans
    /// `proposition_ia`) : la paire ne dépend pas de l'ordre de traitement.
    #[allow(clippy::too_many_arguments)] // Une lecture et sa clé : regrouper n'éclairerait rien.
    async fn achats_payes(
        &self,
        tx: &mut TransactionTenant,
        piece: Uuid,
        l: &Lecture,
        cle: &CleAchatPaye,
        autre: TypeDocument,
        tiers_du_dossier: (&[TiersLu], &[String]),
        tenue: &DeviseTenue,
    ) -> Result<Doublons, ErreurBase> {
        let i = &self.0;
        let (tous_les_tiers, types_identifiant) = tiers_du_dossier;
        // Fenêtre : réglage du dossier, sinon le défaut du code (choix Sigma, comme la couche 3).
        let fenetre = reglages_de_rapprochement(tx)
            .await?
            .fenetre_jours
            .unwrap_or(FENETRE_PAR_DEFAUT_JOURS);
        let lus = candidats_du_dossier(
            tx,
            piece,
            autre.code(),
            cle.devise().code(),
            cle.montant(),
            "",
            CANDIDATS_MAX,
        )
        .await?;
        let mut candidats = Vec::with_capacity(lus.liste.len());
        for c in lus.liste {
            let Some((extraction, _, _)) = valider_sortie(
                c.donnees.as_bytes(),
                autre,
                &l.devise_tenue,
                l.decimales_tenue,
                &i.limites,
            ) else {
                continue;
            };
            let cle_candidat = match &extraction {
                Extraction::Facture(f) => {
                    let tiers = reconnaitre_partie(
                        tx,
                        tous_les_tiers,
                        types_identifiant,
                        f.emetteur.as_ref(),
                        GENRE_FOURNISSEUR,
                    )
                    .await?;
                    cle_achat_facture(f, tiers, tenue)
                }
                Extraction::Recu(r) => {
                    let tiers = reconnaitre_partie(
                        tx,
                        tous_les_tiers,
                        types_identifiant,
                        r.commercant.as_ref(),
                        GENRE_FOURNISSEUR,
                    )
                    .await?;
                    cle_achat_recu(r, tiers, tenue)
                }
                _ => None,
            };
            if let Some(k) = cle_candidat {
                candidats.push((c.piece, k));
            }
        }
        Ok(Doublons {
            propositions: proposer_achats_payes(piece, cle, &candidats, fenetre),
            tronque: lus.tronque,
        })
    }
}
