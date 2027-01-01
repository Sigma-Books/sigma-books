//! Étape `proposition` : imputation, écriture proposée, confiance et brouillon d'origine `ia`
//! (L4, PR 9 ; spec §8.4 à §8.7 ; ADR 0036 à 0039 ; règle absolue 6).
//!
//! # Déroulé
//! 1. **lecture** sous `sigma_ia` (décision Cedar `LireContexteImputation`) : état, extraction
//!    **revalidée** (jamais reprise telle que stockée), plan et journaux, tiers, historique validé du
//!    tiers, compte d'écart de change et réglages du dossier ; **aucune écriture** ;
//! 2. **cascade d'imputation** ([`crate::imputation`]) : première règle **active** du dossier qui
//!    correspond (PR 11b, revérifiée à chaque application, sans appel au modèle), historique du tiers, puis le modèle, qui choisit parmi des candidats ; l'appel
//!    passe par [`ServiceIa`](crate::ia::service::ServiceIa) (interrupteurs, localisation, plafonds,
//!    réservation de coût **soldée sur tous les chemins**) ;
//! 3. **construction** de l'écriture par `compta_core` (montants **recalculés**, équilibre par le
//!    type), **score de confiance calculé par le code** ;
//! 4. **une** transaction `sigma_ia` ([`Pipeline::enregistrer`]) : décision Cedar
//!    `ProposerAuBrouillard`, verrou de la pièce, brouillon d'origine `ia`, `proposition_ia`,
//!    transition `extraite` vers `proposee`, audit. Rien n'est validé : le brouillon se corrige et se
//!    valide à la main (règle absolue 6) ; « élevé » ne rend l'écriture qu'**éligible** à la
//!    validation par lot.
//!
//! # Relevé PDF ou image (PR 12a)
//! Un relevé lu n'a ni imputation ni brouillon : [`Pipeline::proposer_releve`] écrit ses lignes en
//! attente de revue (`releve_extrait*`, donnée dérivée) et range la pièce à `proposee`, sans appel au
//! modèle (voir [`super::releve`]).
//!
//! # Repli manuel, jamais de pièce orpheline
//! Toute donnée manquante ou refusée (`donnees_incompletes`, `tiers_inconnu`, `compte_a_creer`,
//! `devise_sans_cours`, `ecart_change_absent`, …) range la pièce en `manuelle` avec un code stable
//! et **sans brouillon** : un échec n'écrit jamais un brouillon à moitié construit. Une panne
//! d'infrastructure rejoue la tâche (délai doublé) puis range la pièce à la dernière tentative.
//!
//! # Ce qui n'est pas fait ici (choix Sigma, signalé dans la PR)
//! - **Qualité d'image** (PR 4d-2) : lue dans `analyse_piece` (écrite par le superviseur d'après la
//!   **seule** mesure du worker confiné, jamais recalculée ni acceptée de l'API) et classée par les
//!   seuils d'instance ; mesure absente, invalide ou d'une autre version du protocole : jamais
//!   « suffisante », donc jamais « élevé » (défaut sûr).
//! - **Étiquettes fiscales** : non posées par l'IA (`etiquette: None`) ; elles se posent à la
//!   relecture du brouillon, la validation les contrôle.
//! - **Devise étrangère** : aucune table de cours ; le contrôle de devise est bloquant à
//!   l'extraction. Si une telle pièce atteignait cette étape, le constructeur refuserait
//!   (`devise_sans_cours`) : la devise n'est jamais ramenée en silence à celle de tenue.

use std::collections::BTreeMap;

use authz::ActionIa;
use compta_core::controles_piece::ResultatControle;
use compta_core::{
    Coordonnee, DeviseTenue, EvaluationImage, Journaux, NatureDocument, NaturePiece, NumeroCompte,
    ParametresMontant, PlanComptes, QualiteLecture, VersionParametres, evaluer_image,
};
use ia::schema::{Extraction, Facture};
use ia::valeurs::{AvecDecimal, DepuisTexte, Taux};
use ia::{
    Candidat, ContexteImputation, Delimiteur, ErreurRequete, FournisseurModele, LigneContexte,
    ParametresContexte, RequeteModele, valider_imputation,
};
use rust_decimal::Decimal;
use uuid::Uuid;

use super::controles::bloquant_en_echec;
use super::releve::construire as construire_releve;
use super::{Ecriture, Lecture, Ligne, Pipeline, Sortie, Sortie2, frontiere, valider_sortie};
use crate::base::brouillard::LigneStockee;
use crate::base::doublon::candidats_du_dossier;
use crate::base::engagement::{
    Cible, NouvelleProposition as PropositionRapprochement, engagements_de_facture,
};
use crate::base::extraction::{brouillon_ia_existe, lire_classification, lire_extraction};
use crate::base::imputation::{
    EcritureHistorique, NouveauBrouillonIa, NouvelleProposition, ProvenanceModele,
    ReglagesImputation, TiersLu, compte_du_role, coordonnees_du_tiers, factures_du_tiers,
    historique_du_tiers, reglages_imputation, regles_actives, tiers_actifs, tiers_par_identifiant,
};
use crate::base::referentiel::{charger_plan_et_journaux, nom_type_journal};
use crate::base::traitement::{EtatTraitement, lire_mesure_qualite};
use crate::base::{ErreurBase, TransactionTenant, ouvrir_transaction};
use crate::doublon::{CANDIDATS_MAX, Doublons, cle_logique, proposer};
use crate::engagement::{Engagement, imputer_avoir};
use crate::imputation::application::{
    MotifEcarte, Recherche, RegleActive, effet_applicable, premiere_qui_correspond,
};
use crate::imputation::assemblage::{
    Assemblee, Choix, Entree, EntreeScore, assembler, controles_prealables, evaluer, rapport,
};
use crate::imputation::candidats::{comptes_candidats, types_du_document};
use crate::imputation::historique::{exemples, reprise};
use crate::imputation::lignes::{LigneALire, date_de, lignes_a_imputer};
use crate::imputation::origine::{Lien, proposer_le_lien};
use crate::imputation::reconnaissance::{identifiant_normalise, reconnaitre};
use crate::imputation::regles::imputation_de_lignes;
use crate::imputation::{Etage, TEXTE_BLOC_MAX};
use crate::parametres_fiscaux::ParametresDuDossier;
use crate::serveur::journal::CIBLE;

/// Alertes de la proposition, plus celle du lien d'origine s'il est introuvable ou ambigu
/// (information, jamais bloquante), triées et sans doublon.
fn avec_alerte_du_lien(mut alertes: Vec<String>, lien: Lien) -> Vec<String> {
    if let Some(a) = lien.alerte() {
        alertes.push(a.to_owned());
        alertes.sort();
        alertes.dedup();
    }
    alertes
}

/// Préfixe de l'alerte de l'extraction qui trace un avoir déduit d'un total négatif
/// (`ia::AlerteCode::TotalNegatif`, stockée sous la forme `code:chemin`).
const ALERTE_TOTAL_NEGATIF: &str = "total_negatif";

/// Factures du tiers comparées au numéro cité par un avoir (les plus récentes d'abord ; borne
/// d'instance de lecture, choix Sigma : un tiers a rarement davantage de factures ouvertes que
/// l'historique utile).
const FACTURES_COMPAREES_MAX: i64 = 500;

/// Type de la pièce extraite : type de document de `ia`, opération, nature de pièce (facture ou
/// avoir, décision D1) et code du document des écritures types.
fn type_de_la_piece(
    code: &str,
) -> Option<(ia::TypeDocument, NatureDocument, NaturePiece, &'static str)> {
    use ia::TypeDocument as T;
    let (t, nature, nature_piece) = match code {
        "facture_achat" => (T::FactureAchat, NatureDocument::Achat, NaturePiece::Facture),
        "facture_vente" => (T::FactureVente, NatureDocument::Vente, NaturePiece::Facture),
        "avoir_achat" => (T::AvoirAchat, NatureDocument::Achat, NaturePiece::Avoir),
        "avoir_vente" => (T::AvoirVente, NatureDocument::Vente, NaturePiece::Avoir),
        _ => return None,
    };
    Some((t, nature, nature_piece, t.code()))
}

/// Tout ce que la lecture rend à l'imputation (valeurs possédées : la transaction est fermée avant
/// l'appel au modèle).
struct Preparation {
    l: Lecture,
    facture: Facture,
    nature: NatureDocument,
    document: &'static str,
    nature_piece: NaturePiece,
    /// Pièce déclarée facture lue comme un avoir d'après un total négatif (alerte de l'extraction).
    avoir_deduit: bool,
    /// Lien proposé vers la facture d'origine (avoir seulement ; décision D4).
    lien: Lien,
    /// Lignes de tiers ouvertes de la facture d'origine (avoir dont le lien est proposé et dont la
    /// facture est validée), pour la proposition de lettrage (décision D6).
    engagements_origine: Vec<Engagement>,
    lignes: Vec<LigneALire>,
    tiers: TiersLu,
    plan: PlanComptes,
    journaux: Journaux,
    ids_journaux: BTreeMap<compta_core::CodeJournal, Uuid>,
    historique: Vec<EcritureHistorique>,
    /// Règles **actives** du dossier visant ce tiers (ou aucun tiers), dans l'ordre d'application.
    regles: Vec<RegleActive>,
    coordonnees_tiers: Vec<Coordonnee>,
    controles: Vec<ResultatControle>,
    champ_illisible: bool,
    lecture: QualiteLecture,
    /// Qualité d'image mesurée par le bac à sable et classée par les seuils d'instance.
    qualite_image: EvaluationImage,
    reglages: ReglagesImputation,
    compte_ecart: Option<NumeroCompte>,
    version_parametres: Option<(String, VersionParametres)>,
    tenue: DeviseTenue,
    /// Doublons logiques proposés (couche 2, ADR 0040) : écrits **avec** l'issue de l'étape, quelle
    /// qu'elle soit.
    doublons: Doublons,
}

/// Issue de la lecture : prête, ou une sortie (reprise, sans objet, repli).
type Lue = Result<Preparation, Sortie>;

fn qualite_de(texte: &str) -> QualiteLecture {
    match texte {
        "lisible" => QualiteLecture::Lisible,
        "incomplet" => QualiteLecture::Incomplet,
        // Illisible ou valeur inattendue : échec fermé.
        _ => QualiteLecture::Illisible,
    }
}

fn alerte_du_modele(a: ia::AlerteModele) -> compta_core::AlerteModele {
    use compta_core::AlerteModele as C;
    use ia::AlerteModele as I;
    match a {
        I::ImmobilisationProbable => C::ImmobilisationProbable,
        I::CcaProbable => C::CcaProbable,
        I::TvaNonRecuperablePossible => C::TvaNonRecuperablePossible,
        I::TiersNouveau => C::TiersNouveau,
        I::CompteACreer => C::CompteACreer,
        I::Devise => C::Devise,
        I::RetenueALaSource => C::RetenueALaSource,
    }
}

fn parametres_montant(r: &ReglagesImputation) -> ParametresMontant {
    r.montant
        .and_then(|(min, k, fenetre)| {
            ParametresMontant::nouveaux(min as usize, k, fenetre as usize).ok()
        })
        .unwrap_or(ParametresMontant::DE_DEPART)
}

/// Issue d'une requête d'imputation refusée avant tout envoi : un code de repli manuel, ou une
/// erreur interne.
///
/// - un champ du document (libellé, nom du tiers) qui fausserait la structure du bloc, ou une
///   délimitation refusée : `contexte_invalide`, la pièce se traite à la main ;
/// - aucune ligne : `donnees_incompletes` ;
/// - bornes, exemples ou type : une erreur de configuration ou de programmation, **pas** un repli
///   manuel trompeur ni un plafond de coût : l'erreur remonte, la tâche est rejouée puis abandonnée
///   par la règle du pipeline.
fn repli_de_requete(e: ErreurRequete) -> Result<&'static str, ErreurBase> {
    match e {
        ErreurRequete::ChampInvalide | ErreurRequete::Delimitation(_) => Ok("contexte_invalide"),
        ErreurRequete::SansLigne => Ok("donnees_incompletes"),
        _ => Err(ErreurBase::Donnee("requête d'imputation invalide")),
    }
}

/// Type d'un relevé lu (bancaire ou mobile money), s'il en est un.
fn type_releve(code: &str) -> Option<ia::TypeDocument> {
    match code {
        "releve_bancaire" => Some(ia::TypeDocument::ReleveBancaire),
        "releve_mobile_money" => Some(ia::TypeDocument::ReleveMobileMoney),
        _ => None,
    }
}

impl<F: FournisseurModele + 'static> Pipeline<F> {
    /// Étape `proposition` d'un **relevé** (PR 12a) : l'extraction est **revalidée**, ses contrôles
    /// sont **recalculés** (solde bloquant s'il échoue), puis les lignes lues sont proposées à la
    /// revue (`releve_extrait*`, donnée dérivée) et la pièce passe à `proposee`. Aucun appel au
    /// modèle, aucun brouillon, aucun compte : l'import dans le compte de trésorerie est un acte
    /// humain par la voie de L3 (règle absolue 6).
    fn proposer_releve(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        l: &Lecture,
        donnees: &str,
        type_document: ia::TypeDocument,
    ) -> Result<Sortie, ErreurBase> {
        let t = l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            )))
        };
        let Some((extraction, _, _)) = valider_sortie(
            donnees.as_bytes(),
            type_document,
            &l.devise_tenue,
            l.decimales_tenue,
            &self.0.limites,
        ) else {
            return manuel("schema");
        };
        let controles = self.controler(&extraction, l)?;
        let Extraction::Releve(releve) = &extraction else {
            return manuel("schema");
        };
        if bloquant_en_echec(&controles) {
            return manuel("controle_bloquant");
        }
        let nouveau = match construire_releve(releve, tache.piece, t, self.0.horloge.maintenant()) {
            Ok(n) => n,
            Err(refus) => return manuel(refus.code()),
        };
        // Audit : des codes et un compte, jamais un libellé, un solde ni un numéro de compte (F2.11).
        let audit = vec![
            ("document", nouveau.type_document.to_owned()),
            ("lignes", nouveau.lignes.len().to_string()),
            ("controle_solde", nouveau.controle_solde.to_owned()),
        ];
        Ok(Sortie::Ecrire(Ecriture {
            attendu: EtatTraitement::Extraite,
            tentative: t,
            etape: "proposition",
            lignes: vec![Ligne::ReleveExtrait(Box::new(nouveau))],
            vers: vec![(EtatTraitement::Proposee, None)],
            suite: None,
            manuelle: false,
            audit,
        }))
    }

    /// Étape `proposition`. Voir le module.
    pub(super) async fn proposer(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        derniere: bool,
    ) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let _ = self.verdict(ActionIa::LireContexteImputation, tache)?;
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let lue = self.preparer(&mut tx, tache).await;
        tx.annuler().await?;
        let prep = match lue? {
            Ok(prep) => prep,
            Err(sortie) => return Ok(sortie),
        };
        let sortie = self.conclure(tache, &prep, derniere).await?;
        // Les doublons proposés (couche 2) s'écrivent avec l'issue de l'étape, quelle qu'elle soit.
        Ok(match sortie {
            Sortie::Ecrire(e) => Sortie::Ecrire(e.avec_doublons(&prep.doublons)),
            autre => autre,
        })
    }

    /// Imputation, appel au modèle si besoin et construction de l'écriture proposée.
    async fn conclure(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        prep: &Preparation,
        derniere: bool,
    ) -> Result<Sortie, ErreurBase> {
        let t = prep.l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            )))
        };

        // Avant tout appel payant : devise, compte du tiers, comptes de TVA et journal ne dépendent
        // pas du choix du modèle.
        if let Err(code) = self.controles_prealables(prep) {
            return manuel(code);
        }
        // Étage 1 : la première règle active qui correspond (PR 11b) ; son effet est revérifié contre
        // le plan à **chaque** application. Inapplicable : aucune règle ne s'applique, motif gardé.
        // Étage 2 : historique du même tiers.
        let mut modele: Option<ProvenanceModele> = None;
        let (par_regle, ecartee) = self.depuis_regle(prep);
        let mut decision = match par_regle {
            Some(d) => Some(d),
            None => self.depuis_historique(prep),
        };
        if let Some(Err(code)) = &decision
            && !matches!(*code, "imputation_incompatible" | "journal_indetermine")
        {
            return manuel(code);
        }
        // Étage 3 : le modèle, si l'historique n'a pas conclu.
        if !matches!(decision, Some(Ok(_))) {
            match self.interroger(tache, prep, derniere).await? {
                Ok((choix, provenance)) => {
                    modele = Some(provenance);
                    decision = Some(self.assembler(prep, choix));
                }
                Err(s) => return Ok(s.en(EtatTraitement::Extraite, t, "proposition")),
            }
        }
        let (choix, assemblee) = match decision {
            Some(Ok(d)) => d,
            Some(Err(code)) => return manuel(code),
            None => return manuel("imputation_absente"),
        };
        match self.construire_ecriture(tache, prep, (&choix, ecartee), &assemblee, modele) {
            Ok(e) => Ok(Sortie::Ecrire(e)),
            Err(code) => manuel(code),
        }
    }

    /// Lit tout ce qu'exige l'imputation, sous le contexte de tenant du dossier.
    #[allow(clippy::too_many_lines)] // Une lecture linéaire : chaque repli manuel a sa ligne.
    async fn preparer(
        &self,
        tx: &mut TransactionTenant,
        tache: &crate::base::taches::AnalysePrise,
    ) -> Result<Lue, ErreurBase> {
        let i = &self.0;
        let l = match self
            .lire_dans(
                tx,
                tache,
                EtatTraitement::Extraite,
                EtatTraitement::Proposee,
                true,
            )
            .await?
        {
            Ok(l) => l,
            Err(s) => return Ok(Err(s)),
        };
        let t = l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Err(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            ))))
        };
        // Interrupteur du dossier relu **avant tout brouillon** (ADR 0039 point 1 : « à chaque étape,
        // avant tout appel » ; ADR 0036 point 2 : désactiver à mi-parcours arrête le traitement). Le
        // contrôle du service IA ne précède que l'appel au modèle : une pièce imputée par règle ou par
        // historique, sans appel, donnerait sinon encore un brouillon `ia` après la désactivation.
        if !crate::base::appel_ia::lire_parametre(tx)
            .await?
            .is_some_and(|p| p.ia_active)
        {
            return manuel("ia_desactivee");
        }
        // Idempotence (ADR 0039 point 2) : aucun brouillon d'origine `ia` déjà lié à la pièce.
        if brouillon_ia_existe(tx, tache.piece).await? {
            return manuel("proposition_existante");
        }
        let Some(lue) = lire_extraction(tx, tache.piece, t).await? else {
            return manuel("schema");
        };
        // Relevé PDF ou image : sa propre voie (lignes en attente de revue), pas d'imputation.
        if let Some(type_releve) = type_releve(&lue.type_document) {
            return Ok(Err(self.proposer_releve(
                tache,
                &l,
                &lue.donnees,
                type_releve,
            )?));
        }
        // Avis de virement : sa propre voie (ligne de relevé ou mouvement provisoire, PR 12b-1).
        if lue.type_document == "avis_virement" {
            return Ok(Err(self.proposer_avis(tx, tache, &l, &lue.donnees).await?));
        }
        // Reçu : aucune écriture type de facture, la pièce se traite à la main ; seul le lien avec la
        // facture d'achat déjà reçue est proposé (couche 4, PR 10b-2).
        if lue.type_document == "recu" {
            return Ok(Err(self
                .proposer_recu(tx, tache.piece, &l, &lue.donnees)
                .await?));
        }
        let Some((type_document, nature, nature_piece, document)) =
            type_de_la_piece(lue.type_document.as_str())
        else {
            return manuel("imputation_absente");
        };
        // La sortie stockée est **revalidée** : jamais reprise sans contrôle (ADR 0038 point 2).
        let Some((extraction, alertes, _)) = valider_sortie(
            lue.donnees.as_bytes(),
            type_document,
            &l.devise_tenue,
            l.decimales_tenue,
            &i.limites,
        ) else {
            return manuel("schema");
        };
        let controles = self.controler(&extraction, &l)?;
        let Extraction::Facture(facture) = extraction else {
            return manuel("schema");
        };
        // Doublon logique (couche 2, ADR 0040) : cherché **avant** tout repli manuel, parce qu'une
        // pièce rangée en traitement manuel peut être le doublon d'une autre. Une proposition,
        // jamais un blocage ni une action (Odoo `:2099-2205`, Tryton `:2198-2224` : avertissement).
        let tenue = Self::devise_de_tenue(&l)?;
        let tiers_du_dossier = tiers_actifs(tx).await?;
        let types_identifiant = Self::types_identifiant(&l.pays)?;
        let tiers =
            Self::retrouver_le_tiers(tx, &tiers_du_dossier, &types_identifiant, &facture, nature)
                .await?;
        let reglages = reglages_imputation(tx).await?;
        let mut doublons = self
            .doublons_logiques(
                tx,
                tache.piece,
                &l,
                (&facture, lue.type_document.as_str(), nature, nature_piece),
                (&tiers_du_dossier, &types_identifiant),
                tiers.as_ref().map(|x| x.id),
                &tenue,
                reglages.doublon_fenetre_jours,
            )
            .await?;
        // Couche 4 : les reçus du même achat, payé comptant (factures d'achat seulement, D5).
        if type_document == ia::TypeDocument::FactureAchat {
            let recus = self
                .recus_de_la_facture(
                    tx,
                    tache.piece,
                    &l,
                    (&facture, tiers.as_ref().map(|x| x.id)),
                    (&tiers_du_dossier, &types_identifiant),
                    &tenue,
                )
                .await?;
            doublons.propositions.extend(recus.propositions);
            doublons.tronque |= recus.tronque;
        }
        let manuel = |code: &'static str| {
            Ok(Err(Sortie::Ecrire(
                Ecriture::manuelle(EtatTraitement::Extraite, t, "proposition", code)
                    .avec_doublons(&doublons),
            )))
        };
        let lignes = match lignes_a_imputer(&facture) {
            Ok(v) => v,
            Err(code) => return manuel(code),
        };
        let date = match date_de(&facture) {
            Ok(d) => d,
            Err(code) => return manuel(code),
        };
        let classification = lire_classification(tx, tache.piece, t).await?;
        let lecture = classification.map_or(QualiteLecture::Illisible, |c| qualite_de(&c.qualite));

        let (cabinet, dossier) = (tache.cabinet, tache.dossier);
        let (plan, journaux, _, ids_journaux, _) =
            charger_plan_et_journaux(tx, cabinet, dossier).await?;

        let Some(tiers) = tiers else {
            return manuel("tiers_inconnu");
        };
        let id = tiers.id;
        // Avoir : le lien vers la facture d'origine est **proposé**, jamais exigé (décision D4).
        let lien = if nature_piece == NaturePiece::Avoir {
            let type_facture = match nature {
                NatureDocument::Achat => "facture_achat",
                NatureDocument::Vente => "facture_vente",
            };
            let candidates =
                factures_du_tiers(tx, id, type_facture, tache.piece, FACTURES_COMPAREES_MAX)
                    .await?;
            proposer_le_lien(
                facture
                    .facture_origine
                    .as_ref()
                    .map(ia::valeurs::TexteCourt::as_str),
                &candidates,
            )
        } else {
            Lien::NonCite
        };

        let types = types_du_document(&i.donnees.ecritures, document);
        let Some(genre_journal) = types.first().and_then(|t| t.type_journal()) else {
            return manuel("imputation_absente");
        };
        let (historique, coordonnees_tiers) = Self::lire_du_tiers(
            tx,
            id,
            genre_journal,
            &parametres_montant(&reglages),
            reglages.exemples_max.or(i.donnees.exemples_par_defaut),
        )
        .await?;
        // Compte d'écart de change : celui que le dossier a désigné, sinon aucun (jamais un
        // numéro inventé : le constructeur refusera si un écart apparaît).
        let compte_ecart = compte_du_role(tx, syscohada::RoleCompte::EcartChange.code())
            .await?
            .and_then(|n| NumeroCompte::parse(&n).ok());
        let version_parametres = self.version_des_parametres(&l, date);
        let regles = regles_actives(tx, id).await?;
        // Qualité d'image : la mesure du worker, lue sous le contexte du dossier (`sigma_ia` lit
        // `analyse_piece` en lecture seule), classée par les seuils d'instance.
        let qualite_image = evaluer_image(
            lire_mesure_qualite(tx, tache.piece, t).await?,
            &i.seuils_qualite,
        );
        // Avoir : lignes ouvertes de sa facture d'origine, **si** elle est déjà validée (sinon rien à
        // lettrer encore). La facture d'un achat est au crédit du tiers, celle d'une vente au débit.
        let engagements_origine = match lien.piece() {
            Some(facture) => {
                let sens = match nature {
                    NatureDocument::Achat => "credit",
                    NatureDocument::Vente => "debit",
                };
                engagements_de_facture(tx, id, facture, sens).await?
            }
            None => Vec::new(),
        };
        Ok(Ok(Preparation {
            champ_illisible: alertes
                .iter()
                .any(|a| matches!(a, ia::AlerteCode::ChampIllisible(_))),
            l,
            facture,
            nature,
            document,
            nature_piece,
            avoir_deduit: lue
                .alertes
                .iter()
                .any(|a| a.starts_with(ALERTE_TOTAL_NEGATIF)),
            lien,
            engagements_origine,
            lignes,
            tiers,
            plan,
            journaux,
            ids_journaux,
            historique,
            regles,
            coordonnees_tiers,
            controles,
            lecture,
            qualite_image,
            reglages,
            compte_ecart,
            version_parametres,
            tenue,
            doublons,
        }))
    }

    /// Doublons logiques (couche 2, ADR 0040) de la pièce : comparée aux dernières extractions des
    /// **autres pièces du même dossier** (RLS et filtres de requête), jamais à un autre dossier.
    /// `(facture, type_document, nature, nature_piece)` : la pièce lue et son type stocké ;
    /// `(tiers du dossier, types d'identifiant)` : de quoi retrouver le tiers de **chaque côté de la
    /// même façon** (celui d'un candidat n'est pas lu dans `proposition_ia`, absent d'une pièce
    /// rangée en manuel : la paire ne dépendrait plus de l'ordre de traitement).
    #[allow(clippy::too_many_arguments)] // Une lecture et sa clé : regrouper n'éclairerait rien.
    async fn doublons_logiques(
        &self,
        tx: &mut TransactionTenant,
        piece: Uuid,
        l: &Lecture,
        lue: (&Facture, &str, NatureDocument, NaturePiece),
        tiers_du_dossier: (&[TiersLu], &[String]),
        tiers: Option<Uuid>,
        tenue: &DeviseTenue,
        fenetre_jours: Option<u32>,
    ) -> Result<Doublons, ErreurBase> {
        let i = &self.0;
        let (facture, type_document, nature, nature_piece) = lue;
        let (tous_les_tiers, types_identifiant) = tiers_du_dossier;
        // L'identifiant légal ne compte que si le paquet du pays en définit le type (ADR 0027).
        let identifiants_definis = !types_identifiant.is_empty();
        let Some(cle) = cle_logique(
            facture,
            nature,
            nature_piece,
            tiers,
            identifiants_definis,
            tenue,
        ) else {
            return Ok(Doublons::default());
        };
        let (Some(total), Some(numero)) = (
            facture.total_ttc.valeur().map(AvecDecimal::decimal),
            facture.numero.as_ref(),
        ) else {
            return Ok(Doublons::default());
        };
        let lus = candidats_du_dossier(
            tx,
            piece,
            type_document,
            &l.devise_tenue,
            total,
            &compta_core::normaliser_numero(numero.as_str()),
            CANDIDATS_MAX,
        )
        .await?;
        let mut candidats = Vec::with_capacity(lus.liste.len());
        for c in lus.liste {
            // Chaque candidat est **revalidé** comme la pièce (jamais repris tel que stocké).
            let Some((type_candidat, nature_c, nature_piece_c, _)) =
                type_de_la_piece(&c.type_document)
            else {
                continue;
            };
            let Some((Extraction::Facture(f), _, _)) = valider_sortie(
                c.donnees.as_bytes(),
                type_candidat,
                &l.devise_tenue,
                l.decimales_tenue,
                &i.limites,
            ) else {
                continue;
            };
            let tiers_c =
                Self::retrouver_le_tiers(tx, tous_les_tiers, types_identifiant, &f, nature_c)
                    .await?
                    .map(|t| t.id);
            if let Some(autre) = cle_logique(
                &f,
                nature_c,
                nature_piece_c,
                tiers_c,
                identifiants_definis,
                tenue,
            ) {
                candidats.push((c.piece, autre));
            }
        }
        Ok(Doublons {
            propositions: proposer(piece, &cle, &candidats, fenetre_jours),
            tronque: lus.tronque,
        })
    }

    /// Types d'identifiant légal que le paquet du pays définit (vide si le pays n'en définit aucun
    /// ou n'est pas dans le paquet). Le paquet embarqué illisible est une **erreur** (jamais un
    /// repli silencieux qui ferait ignorer l'identifiant).
    pub(super) fn types_identifiant(pays: &str) -> Result<Vec<String>, ErreurBase> {
        let pack = syscohada::PackPays::officiel()
            .map_err(|_| ErreurBase::Donnee("paquet de pays illisible"))?;
        Ok(pack.pays_par_code(pays).map_or_else(Vec::new, |pays| {
            pays.identifiants()
                .iter()
                .map(|t| t.code().to_owned())
                .collect()
        }))
    }

    /// Tiers du dossier désigné par la pièce : correspondance **exacte** de l'identifiant légal
    /// (types du paquet du pays), puis du nom ; unique, sinon inconnu (choix Sigma : l'IA ne crée
    /// ni ne devine jamais un tiers). `tiers` : les tiers actifs du dossier, lus **une fois** (la
    /// pièce et les candidats du doublon logique se comparent sur la même liste).
    async fn retrouver_le_tiers(
        tx: &mut TransactionTenant,
        tiers: &[TiersLu],
        types_identifiant: &[String],
        facture: &Facture,
        nature: NatureDocument,
    ) -> Result<Option<TiersLu>, ErreurBase> {
        let (partie, genre) = match nature {
            NatureDocument::Achat => (facture.emetteur.as_ref(), "fournisseur"),
            NatureDocument::Vente => (facture.destinataire.as_ref(), "client"),
        };
        let par_identifiant = match partie
            .and_then(|x| x.identifiant_fiscal.as_ref())
            .and_then(|v| identifiant_normalise(v.as_str()))
        {
            Some(v) if !types_identifiant.is_empty() => {
                tiers_par_identifiant(tx, types_identifiant, &v).await?
            }
            _ => Vec::new(),
        };
        let nom = partie
            .and_then(|x| x.nom.as_ref())
            .map(ia::valeurs::TexteCourt::as_str);
        Ok(reconnaitre(nom, genre, tiers, &par_identifiant)
            .and_then(|id| tiers.iter().find(|x| x.id == id).cloned()))
    }

    /// Historique validé du tiers (assez d'écritures pour le contrôle de montant et les exemples) et
    /// ses coordonnées bancaires normalisées.
    async fn lire_du_tiers(
        tx: &mut TransactionTenant,
        tiers: Uuid,
        genre_journal: compta_core::TypeJournal,
        montant: &ParametresMontant,
        exemples_max: Option<u32>,
    ) -> Result<(Vec<EcritureHistorique>, Vec<Coordonnee>), ErreurBase> {
        let limite = montant
            .fenetre_max()
            .max(compta_core::confiance::DERNIERES_ECRITURES)
            .max(exemples_max.unwrap_or(0) as usize);
        let limite = i64::try_from(limite).unwrap_or(i64::MAX);
        let historique =
            historique_du_tiers(tx, tiers, nom_type_journal(genre_journal), limite).await?;
        let coordonnees = coordonnees_du_tiers(tx, tiers)
            .await?
            .iter()
            .filter_map(|c| Coordonnee::normaliser(c))
            .collect();
        Ok((historique, coordonnees))
    }

    /// Version des paramètres fiscaux applicable à la date du document, si le pays en a une.
    fn version_des_parametres(
        &self,
        l: &Lecture,
        date: time::Date,
    ) -> Option<(String, VersionParametres)> {
        ParametresDuDossier::nouveau(&self.0.registre, &l.pays, &l.propres)
            .applicable(date)
            .and_then(|v| {
                let id = v.identifiant().to_owned();
                VersionParametres::parse(&id).ok().map(|vp| (id, vp))
            })
    }

    pub(super) fn devise_de_tenue(l: &Lecture) -> Result<DeviseTenue, ErreurBase> {
        let devise = compta_core::Devise::parse(&l.devise_tenue)
            .map_err(|_| ErreurBase::Donnee("devise de tenue du dossier"))?;
        let decimales = u8::try_from(l.decimales_tenue)
            .map_err(|_| ErreurBase::Donnee("décimales de la devise de tenue"))?;
        DeviseTenue::nouvelle(devise, decimales)
            .map_err(|_| ErreurBase::Donnee("devise de tenue du dossier"))
    }

    /// Entrée de l'assemblage pour un choix d'imputation.
    fn entree<'a>(&'a self, prep: &'a Preparation, choix: &'a Choix) -> Entree<'a> {
        Entree {
            plan: &prep.plan,
            journaux: &prep.journaux,
            donnees: &self.0.donnees,
            document: prep.document,
            nature: prep.nature,
            nature_piece: prep.nature_piece,
            facture: &prep.facture,
            lignes: &prep.lignes,
            tiers: &prep.tiers,
            tenue: prep.tenue,
            // Aucune table de cours : une devise étrangère est refusée par le constructeur.
            cours: None,
            compte_ecart_change: prep.compte_ecart.clone(),
            version_parametres: prep.version_parametres.as_ref().map(|(_, v)| v.clone()),
            choix,
        }
    }

    /// Contrôles indépendants du modèle, **avant** tout appel payant.
    fn controles_prealables(&self, prep: &Preparation) -> Result<(), &'static str> {
        let vide = Choix {
            etage: Etage::Modele,
            journal: None,
            comptes: Vec::new(),
            alertes_modele: Vec::new(),
            compte_tva: None,
            regle: None,
        };
        controles_prealables(&self.entree(prep, &vide))
    }

    /// Assemble l'écriture pour un choix d'imputation.
    fn assembler(
        &self,
        prep: &Preparation,
        choix: Choix,
    ) -> Result<(Choix, Assemblee), &'static str> {
        let assemblee = assembler(&self.entree(prep, &choix))?;
        Ok((choix, assemblee))
    }

    /// Étage 1 : la première règle **active** qui correspond à la pièce.
    ///
    /// Rend la décision (`None` : aucune règle n'a décidé) et, si une règle a correspondu (ou n'a pu
    /// être évaluée) sans pouvoir s'appliquer, son identifiant et le motif **stable** (conservé avec
    /// la proposition). Une règle qui correspond mais dont l'effet est refusé (compte archivé depuis,
    /// devenu collectif, journal disparu, assemblage incompatible) n'est **pas** remplacée par la
    /// suivante : l'historique, puis le modèle, prennent la suite (voir [`application`]). Toute autre
    /// erreur de l'assemblage (devise, compte du tiers…) ne dépend pas de la règle : repli manuel
    /// comme pour l'historique.
    #[allow(clippy::type_complexity)] // Couple (décision, règle écartée), lu une seule fois.
    fn depuis_regle(
        &self,
        prep: &Preparation,
    ) -> (
        Option<Result<(Choix, Assemblee), &'static str>>,
        Option<(Uuid, MotifEcarte)>,
    ) {
        let i = &self.0;
        let libelles: Vec<Option<&str>> =
            prep.lignes.iter().map(|l| l.libelle.as_deref()).collect();
        let regle = match premiere_qui_correspond(
            &prep.regles,
            prep.tiers.id,
            &libelles,
            &i.bornes_motif,
        ) {
            Recherche::Trouvee(r) => r,
            Recherche::Aucune => return (None, None),
            // Règle non évaluable : aucune autre ne passe devant elle (voir `application`).
            Recherche::Illisible(id) => return (None, Some((id, MotifEcarte::MotifInvalide))),
        };
        let ecartee = |m| (None, Some((regle.id, m)));
        let effet =
            match effet_applicable(regle, &prep.plan, &prep.journaux, &i.donnees.comptes_tva) {
                Ok(e) => e,
                Err(m) => return ecartee(m),
            };
        let choix = Choix {
            etage: Etage::Regle,
            journal: effet.journal,
            comptes: vec![effet.compte; prep.lignes.len()],
            alertes_modele: Vec::new(),
            compte_tva: effet.compte_tva,
            regle: Some((regle.id, regle.version)),
        };
        match self.assembler(prep, choix) {
            Err("imputation_incompatible" | "journal_indetermine") => {
                ecartee(MotifEcarte::EffetIncompatible)
            }
            autre => (Some(autre), None),
        }
    }

    /// Étage 2 : imputation de la dernière écriture validée du tiers, si elle conclut.
    /// `None` : l'historique ne conclut pas (le modèle prend la suite).
    fn depuis_historique(
        &self,
        prep: &Preparation,
    ) -> Option<Result<(Choix, Assemblee), &'static str>> {
        let i = &self.0;
        let r = reprise(&prep.plan, &i.donnees.comptes_tva, &prep.historique)?;
        let choix = Choix {
            etage: Etage::Historique,
            journal: compta_core::CodeJournal::parse(&r.journal).ok(),
            comptes: vec![r.compte; prep.lignes.len()],
            alertes_modele: Vec::new(),
            compte_tva: None,
            regle: None,
        };
        Some(self.assembler(prep, choix))
    }

    /// Ce que le modèle voit : candidats (comptes d'après le sens normal du plan, journaux du type),
    /// lignes et exemples d'historique. `None` : aucun candidat, donc rien à demander.
    fn contexte_modele(&self, prep: &Preparation) -> Option<(ContexteImputation, usize)> {
        let donnees = &self.0.donnees;
        let types = types_du_document(&donnees.ecritures, prep.document);
        let comptes = comptes_candidats(&prep.plan, &types);
        let genre = types.first().and_then(|t| t.type_journal())?;
        if comptes.is_empty() {
            return None;
        }
        let candidat = |code: &str, libelle: &str| Candidat {
            code: code.to_owned(),
            libelle: libelle.to_owned(),
        };
        let journaux = prep
            .journaux
            .journaux()
            .filter(|j| j.genre() == genre)
            .map(|j| candidat(j.code().as_str(), j.intitule().as_str()))
            .collect();
        let comptes = comptes
            .iter()
            .filter_map(|c| {
                prep.plan
                    .compte(c)
                    .map(|x| candidat(c.as_str(), x.intitule().as_str()))
            })
            .collect();
        let exemples_max = prep
            .reglages
            .exemples_max
            .or(donnees.exemples_par_defaut)
            .map_or(0, |n| n as usize);
        let contexte = ContexteImputation {
            emetteur: Some(prep.tiers.nom.clone()),
            lignes: prep
                .lignes
                .iter()
                .map(|l| LigneContexte {
                    libelle: l.libelle.clone(),
                    taux_tva: l.taux.and_then(|t| Taux::depuis_texte(&t.to_string())),
                })
                .collect(),
            comptes,
            journaux,
            // Les étiquettes fiscales ne sont pas posées par l'IA (voir le module).
            etiquettes_tva: Vec::new(),
            historique: exemples(&donnees.comptes_tva, &prep.historique, exemples_max),
        };
        Some((contexte, exemples_max))
    }

    /// Un compte par ligne du document, parmi ceux que le modèle a choisis (déjà restreints aux
    /// candidats par `ia`). Ligne absente : sortie incomplète (`schema`) ; « aucun ne convient » :
    /// le modèle ne crée pas de compte (`compte_a_creer`).
    fn choix_du_modele(
        imputation: &ia::schema::Imputation,
        lignes: usize,
    ) -> Result<Choix, &'static str> {
        let mut par_ligne: BTreeMap<u32, Option<NumeroCompte>> = BTreeMap::new();
        for ligne in &imputation.lignes {
            par_ligne.insert(
                ligne.ligne,
                ligne
                    .compte
                    .as_deref()
                    .and_then(|c| NumeroCompte::parse(c).ok()),
            );
        }
        let mut comptes = Vec::with_capacity(lignes);
        for rang in 0..lignes {
            let rang = u32::try_from(rang).map_err(|_| "schema")?;
            match par_ligne.get(&rang) {
                None => return Err("schema"),
                Some(None) => return Err("compte_a_creer"),
                Some(Some(c)) => comptes.push(c.clone()),
            }
        }
        Ok(Choix {
            etage: Etage::Modele,
            journal: imputation
                .journal
                .as_deref()
                .and_then(|j| compta_core::CodeJournal::parse(j).ok()),
            comptes,
            alertes_modele: imputation
                .alertes
                .iter()
                .map(|a| alerte_du_modele(*a))
                .collect(),
            compte_tva: None,
            regle: None,
        })
    }

    /// Étage 3 : le modèle choisit parmi les candidats. Aucun compte, journal, tiers ni étiquette
    /// n'est créé ; une sortie hors candidats est refusée en entier par `ia`.
    async fn interroger(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        prep: &Preparation,
        derniere: bool,
    ) -> Result<Result<(Choix, ProvenanceModele), Sortie2>, ErreurBase> {
        let Some((contexte, exemples_max)) = self.contexte_modele(prep) else {
            return Ok(Err(Sortie2::Manuelle("compte_a_creer")));
        };
        let delimiteur = Delimiteur::new(frontiere()?);
        let requete = match RequeteModele::imputation(
            &contexte,
            &ParametresContexte {
                exemples_max,
                texte_max: TEXTE_BLOC_MAX,
            },
            &delimiteur,
            self.bornes(),
        ) {
            Ok(r) => r,
            // Un champ du document (libellé, nom du tiers) qui fausserait la structure du bloc :
            // refusé, la pièce se traite à la main.
            Err(e) => {
                return match repli_de_requete(e) {
                    Ok(code) => Ok(Err(Sortie2::Manuelle(code))),
                    Err(erreur) => Err(erreur),
                };
            }
        };
        let tentative = prep.l.courant.tentative;
        let (octets, fournisseur, modele) = match self
            .appeler(
                tache,
                &prep.l.pays,
                tache.piece,
                tentative,
                &requete,
                derniere,
            )
            .await
        {
            Ok(r) => r,
            Err(s) => return Ok(Err(s)),
        };
        let Ok(sortie) = valider_imputation(&octets, &self.0.limites, &contexte.candidats()) else {
            return Ok(Err(Sortie2::Manuelle("schema")));
        };
        let (imputation, _) = sortie.into_parts();
        let choix = match Self::choix_du_modele(&imputation, prep.lignes.len()) {
            Ok(c) => c,
            Err(code) => return Ok(Err(Sortie2::Manuelle(code))),
        };
        Ok(Ok((
            choix,
            ProvenanceModele {
                fournisseur,
                modele,
                prompt_nom: requete.prompt().nom.to_owned(),
                prompt_version: requete.prompt().version,
            },
        )))
    }

    /// Score, brouillon et proposition à écrire.
    #[allow(clippy::too_many_lines)]
    fn construire_ecriture(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        prep: &Preparation,
        (choix, ecartee): (&Choix, Option<(Uuid, MotifEcarte)>),
        a: &Assemblee,
        modele: Option<ProvenanceModele>,
    ) -> Result<Ecriture, &'static str> {
        let i = &self.0;
        let t = prep.l.courant.tentative;
        let ttc_lu = prep.facture.total_ttc.valeur().map(AvecDecimal::decimal);
        let controles = rapport(
            prep.controles.clone(),
            ttc_lu,
            a.proposition.totaux().ttc,
            i.tolerance,
        );
        let bases: Vec<Decimal> = prep.lignes.iter().map(|l| l.base).collect();
        let lues: Vec<Coordonnee> = prep
            .facture
            .coordonnees_bancaires
            .iter()
            .filter_map(|c| Coordonnee::normaliser(c.as_str()))
            .collect();
        let evaluation = evaluer(&EntreeScore {
            assemblee: a,
            controles: &controles,
            lecture: prep.lecture,
            champ_illisible: prep.champ_illisible,
            devise_absente: matches!(prep.facture.devise, ia::valeurs::Champ::Absent),
            avoir_deduit_du_total: prep.avoir_deduit,
            qualite_image: &prep.qualite_image,
            choix,
            tiers: prep.tiers.id,
            historique: &prep.historique,
            parametres_montant: parametres_montant(&prep.reglages),
            seuil_immobilisation: prep.reglages.seuil_immobilisation,
            bases: &bases,
            coordonnees_lues: &lues,
            coordonnees_tiers: &prep.coordonnees_tiers,
        });
        let journal_id = *prep
            .ids_journaux
            .get(&a.journal)
            .ok_or("journal_indetermine")?;
        let mut lignes = Vec::new();
        for l in a.proposition.ecriture().lignes() {
            let mut stockee = LigneStockee::depuis(l).map_err(|_| "proposition_refusee")?;
            if l.tiers().is_some() {
                stockee.date_echeance = a.echeance;
            }
            lignes.push(stockee);
        }
        let alertes = avec_alerte_du_lien(evaluation.alertes, prep.lien);
        let niveau = evaluation.niveau.code();
        let raisons: Vec<String> = evaluation.raisons.iter().map(|r| (*r).to_owned()).collect();
        let brouillon = NouveauBrouillonIa {
            id: Uuid::new_v4(),
            journal_id,
            date: a.date,
            libelle: a.libelle.clone(),
            lignes,
            devise_tenue: prep.tenue.devise().code().to_owned(),
            decimales_tenue: prep.tenue.decimales(),
            version_parametres: prep.version_parametres.as_ref().map(|(id, _)| id.clone()),
            niveau,
            raisons: raisons.clone(),
            alertes: alertes.clone(),
            piece: tache.piece,
        };
        let proposition = NouvelleProposition {
            piece: tache.piece,
            tentative: t,
            brouillon: brouillon.id,
            tiers: prep.tiers.id,
            niveau,
            raisons,
            alertes,
            origine_imputation: choix.etage.code(),
            regle: choix.regle,
            regle_ecartee: ecartee.map(|(id, m)| (id, m.code())),
            ecriture_type: a.type_code.clone(),
            imputation: imputation_de_lignes(
                &i.donnees.comptes_tva,
                a.journal.as_str(),
                a.proposition
                    .ecriture()
                    .lignes()
                    .iter()
                    .map(|l| (l.compte().as_str(), l.tiers().is_some())),
            ),
            modele,
            facture_origine: prep.lien.piece(),
            instant: i.horloge.maintenant(),
        };
        // Codes seulement dans l'audit (F2.11) : niveau, étage, type d'écriture.
        let audit = vec![
            ("niveau", niveau.to_owned()),
            ("imputation", choix.etage.code().to_owned()),
            ("ecriture_type", a.type_code.clone()),
        ];
        tracing::info!(
            target: CIBLE,
            piece = %tache.piece,
            niveau,
            imputation = choix.etage.code(),
            "écriture proposée au brouillard"
        );
        // Décision D6 : l'avoir se **propose** au lettrage avec sa facture d'origine (jamais écrit : un
        // humain lettre, une fois les deux écritures validées).
        let montant_avoir: Decimal = a
            .proposition
            .ecriture()
            .lignes()
            .iter()
            .filter(|l| l.tiers().is_some())
            .map(|l| l.montant().valeur())
            .sum();
        let instant = i.horloge.maintenant();
        let brouillon_id = brouillon.id;
        let rapprochements: Vec<Ligne> = imputer_avoir(montant_avoir, &prep.engagements_origine)
            .into_iter()
            .zip(1_i16..)
            .map(|(p, rang)| {
                Ligne::Rapprochement(Box::new(PropositionRapprochement {
                    piece: tache.piece,
                    tentative: t,
                    rang,
                    nature: "avoir",
                    niveau: p.niveau.code(),
                    cible: Some(Cible {
                        ecriture: p.ecriture,
                        position: p.position,
                        critere: p.critere.code(),
                        montant: p.montant,
                    }),
                    brouillon: Some(brouillon_id),
                    instant,
                }))
            })
            .collect();
        let mut lignes = vec![Ligne::Brouillon(Box::new((brouillon, proposition)))];
        lignes.extend(rapprochements);
        Ok(Ecriture {
            attendu: EtatTraitement::Extraite,
            tentative: t,
            etape: "proposition",
            lignes,
            vers: vec![(EtatTraitement::Proposee, None)],
            suite: None,
            manuelle: false,
            audit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_requete_refusee_se_replie_ou_remonte_sans_repli_trompeur() {
        assert_eq!(
            repli_de_requete(ErreurRequete::ChampInvalide).ok(),
            Some("contexte_invalide")
        );
        assert_eq!(
            repli_de_requete(ErreurRequete::SansLigne).ok(),
            Some("donnees_incompletes")
        );
        // Une erreur interne n'est jamais rangée en traitement manuel ni en plafond de coût.
        for e in [
            ErreurRequete::BornesInvalides,
            ErreurRequete::TropDExemples,
            ErreurRequete::TypeNonSupporte,
            ErreurRequete::NombreDePages,
            ErreurRequete::ImageInvalide,
        ] {
            assert!(repli_de_requete(e).is_err(), "{e}");
        }
        // Chaque code de repli émis est dans la liste fermée du pipeline.
        for code in ["contexte_invalide", "donnees_incompletes"] {
            assert!(crate::base::traitement::CODES_MANUELS_PIPELINE.contains(&code));
        }
    }
}
