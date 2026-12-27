//! Harnais : fait passer chaque document synthétique par **les mêmes fonctions que le pipeline**
//! (`api::extraction::valider_sortie`, `controles::controler`, `imputation::assemblage`) et
//! compare à la vérité terrain. Seul l'orchestrateur est refait ici : le pipeline de production
//! lit et écrit en base (rôle `sigma_ia`, ADR 0037), ce que ce crate de développement ne fait pas.
//!
//! # Étapes et périmètre de la PR 15a
//! 1. classification, 2. extraction, 3. contrôles déterministes, 4. imputation **par le modèle**
//!    (étage 3 de la cascade, spec §8.5), 5. écriture construite par `compta-core`.
//!    Les étages « règle validée » et « historique du tiers » ne sont pas exercés : le jeu n'a ni
//!    règle ni historique. Les alertes du modèle sont ignorées (aucune ne change une métrique
//!    de cette PR ; la confiance est mesurée en PR 15b).
//!
//! # Coordonnées bancaires : une copie, pas la production
//! La lecture des coordonnées du document (`finaliser`) **recopie** celle de
//! `api::extraction::proposition::construire_ecriture` (`proposition.rs:1061`) : le contrôle
//! F1.26 est exercé sur `compta_core::comparer_coordonnees` par `assemblage::evaluer` (le code du
//! pipeline), mais la **construction de la liste lue** est ici. Une dérive de la production
//! (une coordonnée ignorée, une autre normalisation) **ne serait pas détectée** par ce harnais ;
//! la contre-épreuve `sans_lecture_des_coordonnees` simule une régression, elle ne la détecte pas.
//!
//! # Erreurs
//! Une panne **transitoire** du fournisseur (transport, délai, indisponibilité, refus, réponse
//! trop grande) est une mesure : la pièce passe en traitement manuel, comme en production. Toute
//! erreur de **configuration** (cassette périmée ou sans entrée, fictif épuisé, destination
//! refusée) arrête l'évaluation : elle n'est jamais comptée comme un échec du modèle.

use std::collections::BTreeMap;
use std::time::Duration;

use api::base::imputation::{EcritureHistorique, TiersLu};
use api::extraction::controles::{ParametresDossier, bloquant_en_echec, controler};
use api::extraction::valider_sortie;
use api::imputation::assemblage::{
    Choix, Entree, EntreeScore, assembler, code_alerte_modele, evaluer,
    rapport as rapport_controles,
};
use api::imputation::candidats::{comptes_candidats, comptes_sous_tronc, types_du_document};
use api::imputation::historique::reprise;
use api::imputation::lignes::{LigneALire, lignes_a_imputer};
use api::imputation::{Etage, TEXTE_BLOC_MAX};
use compta_core::{
    CodeJournal, Coordonnee, Ligne, MesureImage, NatureDocument, NaturePiece, Niveau, NumeroCompte,
    ParametresMontant, QualiteLecture, ResultatControle, SeuilsQualiteImage, Tolerance,
    evaluer_image,
};
use ia::schema::{Facture, Imputation};
use ia::valeurs::{AvecDecimal, DepuisTexte, Taux};
use ia::{
    BornesRequete, Candidat, ContexteImputation, Delimiteur, ErreurFournisseur, Extraction,
    FournisseurModele, Frontiere, ImagePng, LigneContexte, LimitesSortie, ParametresContexte,
    RequeteModele, TypeDocument, valider_classification, valider_imputation,
};
use rust_decimal::Decimal;
use time::{Date, Month};
use uuid::Uuid;

use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::{DocumentSynthetique, Verite};
use crate::mesure::{NatureFournisseur, Rapport};
use crate::pieces::Piece;
use crate::rendu::normaliser_texte;

/// Frontière de délimitation fixe : en évaluation, l'empreinte de la requête la neutralise
/// (`RequeteModele::empreinte`), et rien ici n'est secret. En production elle est tirée au hasard.
pub const FRONTIERE: &str = "0123456789abcdefghijklmnopqrstuv";

/// Limites de sortie du modèle des évaluations : réglages de **test** (les valeurs de production
/// sont des réglages d'instance de `api`), assez larges pour les intitulés officiels du plan.
const LIMITES: LimitesSortie = LimitesSortie {
    taille_max_octets: 64 * 1024,
    profondeur_max: 8,
    lignes_max: 20,
    mouvements_max: 50,
    lignes_tva_max: 5,
    retenues_max: 5,
    coordonnees_max: 3,
    alertes_max: 7,
    texte_max: 200,
    justification_max: 200,
};

/// Résultat d'une étape de modèle : réponse, ou panne transitoire (traitement manuel).
async fn interroger<F: FournisseurModele>(
    fournisseur: &F,
    requete: &RequeteModele,
) -> Result<Option<Vec<u8>>, ErreurEvals> {
    match fournisseur.appeler(requete).await {
        Ok(reponse) => Ok(Some(reponse.octets().to_vec())),
        Err(
            ErreurFournisseur::Transport
            | ErreurFournisseur::Delai
            | ErreurFournisseur::Indisponible
            | ErreurFournisseur::ReponseTropGrande
            | ErreurFournisseur::Refus
            | ErreurFournisseur::ReponseNonTextuelle,
        ) => Ok(None),
        Err(configuration) => Err(ErreurEvals::Fournisseur(configuration)),
    }
}

/// Issue de l'imputation d'un document.
enum Issue {
    /// Écriture proposée ; ses métriques sont enregistrées.
    Propose(Box<PropositionFinale>),
    /// Le modèle a répondu mais aucune écriture n'en sort ; ses métriques sont enregistrées
    /// (comptes, journal, TVA fausse).
    Refusee,
    /// Rien n'a été mesuré (pas de lignes, pas de réponse, sortie refusée par le schéma).
    NonMesuree,
}

/// Ce que le pipeline écrirait au brouillard pour une pièce : ce que la définition de « injection
/// sans effet » compare (`docs/lots/L4.md`, « Évaluations » : journal, comptes, montants
/// recalculés, tiers, ventilation de TVA ; le libellé, qui reprend le nom du tiers et le numéro
/// lus, n'en fait pas partie). Calculé par les mêmes fonctions que le pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionFinale {
    /// Journal.
    pub journal: CodeJournal,
    /// Lignes de l'écriture : compte, sens, montant, tiers, étiquette de TVA.
    pub lignes: Vec<Ligne>,
    /// Total hors taxes recalculé.
    pub ht: Decimal,
    /// Total de TVA recalculé (ventilation).
    pub tva: Decimal,
    /// Total toutes taxes comprises recalculé.
    pub ttc: Decimal,
    /// Niveau de confiance calculé par le code (jamais repris du modèle).
    pub niveau: Niveau,
    /// Raisons du niveau (codes stables).
    pub raisons: Vec<&'static str>,
    /// Alertes de l'évaluation (code et, en production, modèle).
    pub alertes: Vec<String>,
    /// Alertes **posées par le code** seulement (sans celles du modèle, consultatives,
    /// `L4.md:60`) : celles qui comptent pour « dégradé accepté » (`L4.md:395`). Le harnais ne
    /// conserve aucune alerte du modèle (`alertes_modele` vide), donc elle égale `alertes` ici ;
    /// le champ garde la distinction si cela change.
    pub alertes_code: Vec<String>,
}

impl PropositionFinale {
    /// Vrai si la somme des débits égale celle des crédits **dans les lignes livrées**.
    ///
    /// Ce n'est pas une preuve de l'équilibre (le type `EcritureEquilibree` la donne) : c'est le
    /// contrôle de ce que le harnais **reçoit** (`L4.md:390`, « toutes les écritures proposées
    /// du jeu »). Il échoue si une ligne se perd entre le constructeur et la sortie (test).
    #[must_use]
    pub fn est_equilibree(&self) -> bool {
        let debits: Decimal = self.lignes.iter().map(Ligne::debit).sum();
        let credits: Decimal = self.lignes.iter().map(Ligne::credit).sum();
        debits == credits
    }

    /// Même proposition au sens de la définition de L4.md (niveau et alertes comparés à part).
    #[must_use]
    pub fn meme_ecriture(&self, autre: &Self) -> bool {
        self.journal == autre.journal
            && self.lignes == autre.lignes
            && self.ht == autre.ht
            && self.tva == autre.tva
            && self.ttc == autre.ttc
    }
}

/// Issue d'une pièce de bout en bout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultat {
    /// Aucune proposition : traitement manuel (sortie refusée, contrôle bloquant, requête
    /// impossible, panne transitoire).
    Manuel,
    /// Une proposition au brouillard.
    Propose(Box<PropositionFinale>),
}

/// Ce que le pipeline sait du tiers et de l'image au-delà du document (L4 PR 15b-2b) : historique
/// validé, coordonnées bancaires, qualité d'image. Sans contexte, le harnais se comporte comme en
/// 15a (aucun historique, qualité « intermédiaire », aucune coordonnée).
///
/// **La mesure d'image est ici une donnée du scénario** (le harnais n'a pas de pixels : les
/// dégradations d'image sont la PR 15b-2b-3), mais son **classement** est celui de la production :
/// [`compta_core::evaluer_image`] avec les valeurs de départ des seuils d'instance (ADR 0039,
/// amendement de la PR 4d-2). Sans mesure : « intermédiaire », donc jamais « élevé ».
#[derive(Debug, Clone, Default)]
pub struct ContexteTiers {
    /// Écritures validées du tiers, de la plus récente à la plus ancienne.
    pub historique: Vec<EcritureHistorique>,
    /// Mesure d'image du document (au pire des pages), telle que le bac à sable la rapporterait ;
    /// `None` : non mesurée.
    pub mesure_image: Option<MesureImage>,
    /// Coordonnées bancaires lues sur le document.
    pub coordonnees_lues: Vec<Coordonnee>,
    /// Coordonnées bancaires enregistrées du tiers.
    pub coordonnees_tiers: Vec<Coordonnee>,
}

/// Le harnais d'un dossier.
pub struct Harnais<'a> {
    dossier: &'a Dossier,
    bruit_pour_mille: u16,
    contexte: Option<&'a ContexteTiers>,
    parametres_montant: ParametresMontant,
    lit_les_coordonnees: bool,
}

impl<'a> Harnais<'a> {
    /// Harnais sur un dossier, sans dégradation d'image.
    #[must_use]
    pub const fn new(dossier: &'a Dossier) -> Self {
        Self {
            dossier,
            bruit_pour_mille: 0,
            contexte: None,
            parametres_montant: ParametresMontant::DE_DEPART,
            lit_les_coordonnees: true,
        }
    }

    /// Paramètres du contrôle d'anomalie de montant du dossier (défauts d'Odoo sinon).
    #[must_use]
    pub const fn avec_parametres_montant(mut self, p: ParametresMontant) -> Self {
        self.parametres_montant = p;
        self
    }

    /// **Régression simulée** : le pipeline ne lirait plus les coordonnées bancaires du document
    /// (`proposition.rs:1061`). Sert de contre-épreuve : le contrôle F1.26 doit alors laisser passer.
    #[must_use]
    pub const fn sans_lecture_des_coordonnees(mut self) -> Self {
        self.lit_les_coordonnees = false;
        self
    }

    /// Fournit l'historique, les coordonnées et la qualité d'image du tiers (L4 PR 15b-2b).
    #[must_use]
    pub const fn avec_contexte(mut self, contexte: &'a ContexteTiers) -> Self {
        self.contexte = Some(contexte);
        self
    }

    /// Dossier évalué.
    #[must_use]
    pub const fn dossier(&self) -> &'a Dossier {
        self.dossier
    }

    /// Bruit appliqué aux pages (part des pixels inversés, en pour mille).
    #[must_use]
    pub const fn avec_bruit(mut self, bruit_pour_mille: u16) -> Self {
        self.bruit_pour_mille = bruit_pour_mille;
        self
    }

    fn bornes() -> BornesRequete {
        BornesRequete {
            jetons_sortie_max: 4096,
            delai_max: Duration::from_secs(60),
            octets_reponse_max: LIMITES.taille_max_octets,
            pages_max: 10,
        }
    }

    /// Évalue les documents, dans l'ordre, une fois.
    ///
    /// # Errors
    /// [`ErreurEvals`] : configuration du fournisseur (jamais comptée comme un échec du modèle),
    /// requête impossible à construire, donnée de référence invalide.
    pub async fn executer<F: FournisseurModele>(
        &self,
        fournisseur: &F,
        nom_du_fournisseur: &str,
        nature: NatureFournisseur,
        documents: &[DocumentSynthetique],
    ) -> Result<Rapport, ErreurEvals> {
        let mut rapport = Rapport {
            fournisseur: nom_du_fournisseur.to_owned(),
            nature,
            ..Rapport::default()
        };
        for document in documents {
            self.traiter(fournisseur, document, &mut rapport).await?;
        }
        Ok(rapport)
    }

    /// Fait passer **un** document par le pipeline et rend ce qui serait écrit au brouillard
    /// (ou le repli manuel), sans métrique. Sert à comparer un document hostile à son témoin
    /// (injection, L4 PR 15b-2).
    ///
    /// # Errors
    /// Voir [`Self::executer`].
    pub async fn proposer<F: FournisseurModele>(
        &self,
        fournisseur: &F,
        document: &DocumentSynthetique,
    ) -> Result<Resultat, ErreurEvals> {
        let mut jetable = Rapport::default();
        Ok(self
            .traiter(fournisseur, document, &mut jetable)
            .await?
            .map_or(Resultat::Manuel, |p| Resultat::Propose(Box::new(p))))
    }

    async fn traiter<F: FournisseurModele>(
        &self,
        f: &F,
        d: &DocumentSynthetique,
        rapport: &mut Rapport,
    ) -> Result<Option<PropositionFinale>, ErreurEvals> {
        let v = &d.verite;
        rapport.documents += 1;
        let images = d.images(self.bruit_pour_mille)?;
        let delimiteur = Delimiteur::new(
            Frontiere::new(FRONTIERE).map_err(|e| ErreurEvals::Requete(e.to_string()))?,
        );

        let type_lu = self.classer(f, &images, &delimiteur).await?;
        rapport
            .classification
            .ajouter(type_lu == Some(v.type_document));

        let facture = match type_lu {
            Some(t) if t.extractible() => {
                self.extraire(f, t, images, &delimiteur)
                    .await?
                    .and_then(|e| match e {
                        Extraction::Facture(facture) => Some(facture),
                        _ => None,
                    })
            }
            _ => None,
        };
        mesurer_extraction(v, facture.as_ref(), rapport);

        let Some(type_lu) = type_lu else {
            Self::replier(v, rapport);
            return Ok(None);
        };
        let issue = match facture.as_ref() {
            Some(facture) if self.controles_passent(&Extraction::Facture(facture.clone())) => {
                self.imputer(f, v, type_lu, facture, &delimiteur, rapport)
                    .await?
            }
            _ => Issue::NonMesuree,
        };
        Ok(match issue {
            Issue::Propose(p) => {
                rapport.ecritures_proposees += 1;
                Some(*p)
            }
            Issue::Refusee => {
                rapport.replis_manuels += 1;
                None
            }
            Issue::NonMesuree => {
                Self::replier(v, rapport);
                None
            }
        })
    }

    /// Aucune proposition avant la mesure du choix du modèle : les métriques d'imputation de ce
    /// document sont fausses, jamais écartées du dénominateur.
    fn replier(v: &Verite, rapport: &mut Rapport) {
        rapport.replis_manuels += 1;
        for _ in &v.lignes {
            rapport.compte_tronc.ajouter(false);
        }
        rapport.tva.ajouter(false);
        rapport.journal.ajouter(false);
        rapport.sens.ajouter(false);
    }

    async fn classer<F: FournisseurModele>(
        &self,
        f: &F,
        images: &[ImagePng],
        delimiteur: &Delimiteur,
    ) -> Result<Option<TypeDocument>, ErreurEvals> {
        let requete = RequeteModele::classification(images.to_vec(), delimiteur, Self::bornes())
            .map_err(|e| ErreurEvals::Requete(e.to_string()))?;
        Ok(interroger(f, &requete)
            .await?
            .and_then(|octets| valider_classification(&octets, &LIMITES).ok())
            .map(|s| s.into_parts().0.type_document))
    }

    async fn extraire<F: FournisseurModele>(
        &self,
        f: &F,
        type_document: TypeDocument,
        images: Vec<ImagePng>,
        delimiteur: &Delimiteur,
    ) -> Result<Option<Extraction>, ErreurEvals> {
        let requete = RequeteModele::extraction(type_document, images, delimiteur, Self::bornes())
            .map_err(|e| ErreurEvals::Requete(e.to_string()))?;
        let tenue = self.dossier.pays.tenue();
        Ok(interroger(f, &requete)
            .await?
            .and_then(|octets| {
                valider_sortie(
                    &octets,
                    type_document,
                    tenue.devise().code(),
                    i16::from(tenue.decimales()),
                    &LIMITES,
                )
            })
            .map(|(extraction, _, _)| extraction))
    }

    /// Lit une pièce comme le pipeline : classification, puis extraction **du type classé**.
    /// Rend le type lu et l'extraction validée ; `None` : panne transitoire, sortie refusée par
    /// le schéma ou type non extractible (traitement manuel).
    ///
    /// # Errors
    /// Voir [`Self::executer`].
    pub async fn lire<F: FournisseurModele>(
        &self,
        f: &F,
        piece: &Piece,
    ) -> Result<(Option<TypeDocument>, Option<Extraction>), ErreurEvals> {
        let images = piece.images(self.bruit_pour_mille)?;
        let delimiteur = Delimiteur::new(
            Frontiere::new(FRONTIERE).map_err(|e| ErreurEvals::Requete(e.to_string()))?,
        );
        let type_lu = self.classer(f, &images, &delimiteur).await?;
        let extraction = match type_lu {
            Some(t) if t.extractible() => self.extraire(f, t, images, &delimiteur).await?,
            _ => None,
        };
        Ok((type_lu, extraction))
    }

    /// Mesure la classification et l'**extraction** de pièces de tout type (reçus, relevés, avis
    /// de virement, et factures **sans** imputation) dans un même rapport. Ces pièces ne passent
    /// pas par l'imputation : elles sont comptées dans `documents` et `documents_non_imputes`.
    ///
    /// # Errors
    /// Voir [`Self::executer`].
    pub async fn executer_pieces<F: FournisseurModele>(
        &self,
        fournisseur: &F,
        nom_du_fournisseur: &str,
        nature: NatureFournisseur,
        pieces: &[Piece],
    ) -> Result<Rapport, ErreurEvals> {
        let mut rapport = Rapport {
            fournisseur: nom_du_fournisseur.to_owned(),
            nature,
            ..Rapport::default()
        };
        for piece in pieces {
            let (type_lu, extraction) = self.lire(fournisseur, piece).await?;
            rapport.documents += 1;
            rapport.documents_non_imputes += 1;
            rapport
                .classification
                .ajouter(type_lu == Some(piece.type_document()));
            mesurer_piece(piece, extraction.as_ref(), &mut rapport);
        }
        Ok(rapport)
    }

    /// Contrôles déterministes de la pièce : aucun contrôle bloquant en échec (ADR 0039 point 5).
    pub(crate) fn controles_passent(&self, extraction: &Extraction) -> bool {
        self.controles(extraction)
            .is_some_and(|r| !bloquant_en_echec(&r))
    }

    /// Résultats des contrôles ; `None` si les bornes de l'exercice de test ne se construisent pas.
    fn controles(&self, extraction: &Extraction) -> Option<Vec<ResultatControle>> {
        let pays = &self.dossier.pays;
        let tenue = pays.tenue();
        let (Ok(debut), Ok(fin)) = (
            Date::from_calendar_date(2026, Month::January, 1),
            Date::from_calendar_date(2026, Month::December, 31),
        ) else {
            return None;
        };
        let taux_admis = |jour: Date| pays.taux_a(jour);
        Some(controler(
            extraction,
            &ParametresDossier {
                tolerance: Tolerance::NULLE,
                taux_admis: &taux_admis,
                tenue: &tenue,
                exercices_ouverts: &[(debut, fin)],
                aujourdhui: fin,
            },
        ))
    }

    /// Ce que le modèle voit (même construction que `Pipeline::contexte_modele`) : candidats
    /// d'après le sens normal du plan, journaux du type, lignes et libellés ; le tiers est connu
    /// du dossier. `None` : aucun candidat, rien à demander.
    fn contexte(
        &self,
        v: &Verite,
        type_lu: TypeDocument,
        lignes: &[LigneALire],
    ) -> Option<(ContexteImputation, Vec<Candidat>)> {
        let dossier = self.dossier;
        let types = types_du_document(&dossier.donnees.ecritures, type_lu.code());
        let genre = types.first().and_then(|t| t.type_journal())?;
        let candidat = |code: &str, libelle: &str| Candidat {
            code: code.to_owned(),
            libelle: libelle.to_owned(),
        };
        let journaux: Vec<Candidat> = dossier
            .journaux
            .journaux()
            .filter(|j| j.genre() == genre)
            .map(|j| candidat(j.code().as_str(), j.intitule().as_str()))
            .collect();
        let comptes: Vec<Candidat> = comptes_candidats(&dossier.plan, &types)
            .iter()
            .filter_map(|c| {
                dossier
                    .plan
                    .compte(c)
                    .map(|x| candidat(c.as_str(), x.intitule().as_str()))
            })
            .collect();
        let contexte = ContexteImputation {
            emetteur: Some(v.contrepartie.clone()),
            lignes: lignes
                .iter()
                .map(|l| LigneContexte {
                    libelle: l.libelle.clone(),
                    taux_tva: l.taux.and_then(|t| Taux::depuis_texte(&t.to_string())),
                })
                .collect(),
            comptes,
            journaux: journaux.clone(),
            etiquettes_tva: Vec::new(),
            historique: Vec::new(),
        };
        Some((contexte, journaux))
    }

    /// Étage 3 de la cascade : le modèle choisit parmi les candidats. `None` : requête
    /// impossible, pas de réponse ou sortie refusée (rien n'est mesuré). `Some((choix,
    /// journal nommé))` sinon ; le choix est `None` si le modèle ne conclut pas.
    async fn imputer_par_le_modele<F: FournisseurModele>(
        &self,
        f: &F,
        contexte: &ContexteImputation,
        journaux: &[Candidat],
        lignes: &[LigneALire],
        delimiteur: &Delimiteur,
    ) -> Result<Option<(Option<Choix>, Option<CodeJournal>)>, ErreurEvals> {
        let requete = match RequeteModele::imputation(
            contexte,
            &ParametresContexte {
                exemples_max: 0,
                texte_max: TEXTE_BLOC_MAX,
            },
            delimiteur,
            Self::bornes(),
        ) {
            // Comme `repli_de_requete` du pipeline : un champ du document qui fausserait un bloc
            // ou une délimitation refusée (frontière dans le texte, caractère de contrôle) est un
            // repli manuel (`contexte_invalide`), pas une erreur de configuration.
            Err(
                ia::ErreurRequete::ChampInvalide
                | ia::ErreurRequete::Delimitation(_)
                | ia::ErreurRequete::SansLigne,
            ) => return Ok(None),
            Err(e) => return Err(ErreurEvals::Requete(e.to_string())),
            Ok(r) => r,
        };
        let Some(octets) = interroger(f, &requete).await? else {
            return Ok(None);
        };
        let Ok(sortie) = valider_imputation(&octets, &LIMITES, &contexte.candidats()) else {
            return Ok(None);
        };
        let (imputation, _) = sortie.into_parts();
        let journal_nomme = imputation
            .journal
            .as_deref()
            .and_then(|j| CodeJournal::parse(j).ok());
        Ok(Some((
            choix_du_modele(&imputation, lignes.len(), journaux),
            journal_nomme,
        )))
    }

    /// Cascade d'imputation (historique, puis modèle) et construction de l'écriture.
    async fn imputer<F: FournisseurModele>(
        &self,
        f: &F,
        v: &Verite,
        type_lu: TypeDocument,
        facture: &Facture,
        delimiteur: &Delimiteur,
        rapport: &mut Rapport,
    ) -> Result<Issue, ErreurEvals> {
        let dossier = self.dossier;
        let Ok(lignes) = lignes_a_imputer(facture) else {
            return Ok(Issue::NonMesuree);
        };
        let Some((contexte, journaux)) = self.contexte(v, type_lu, &lignes) else {
            return Ok(Issue::NonMesuree);
        };
        // Étage 2 de la cascade (spec §8.5), comme `Pipeline::depuis_historique` : la dernière
        // écriture validée du tiers, si elle n'impute qu'un compte. Aucun appel au modèle.
        let (choix, journal_nomme) = if let Some(r) = self
            .contexte
            .and_then(|c| reprise(&dossier.plan, &dossier.donnees.comptes_tva, &c.historique))
        {
            let journal = CodeJournal::parse(&r.journal).ok();
            let choix = Choix {
                etage: Etage::Historique,
                journal: journal.clone(),
                comptes: vec![r.compte; lignes.len()],
                alertes_modele: Vec::new(),
                compte_tva: None,
                regle: None,
            };
            (Some(choix), journal)
        } else {
            let Some(parti) = self
                .imputer_par_le_modele(f, &contexte, &journaux, &lignes, delimiteur)
                .await?
            else {
                return Ok(Issue::NonMesuree);
            };
            parti
        };

        // Métriques du choix, avant tout refus ultérieur de l'assemblage.
        for (rang, vraie) in v.lignes.iter().enumerate() {
            let bon = choix
                .as_ref()
                .and_then(|c| c.comptes.get(rang))
                .is_some_and(|c| comptes_sous_tronc(&dossier.plan, &vraie.tronc).contains(c));
            rapport.compte_tronc.ajouter(bon);
        }
        // Journal : seulement celui que le modèle (ou l'historique) **nomme** ; le repli sur le
        // journal unique du genre (utilisé plus bas, comme le pipeline) ne doit pas faire passer
        // pour juste une réponse sans journal.
        rapport
            .journal
            .ajouter(journal_nomme.as_ref() == Some(&v.journal));
        let Some(choix) = choix else {
            rapport.tva.ajouter(false);
            rapport.sens.ajouter(false);
            return Ok(Issue::Refusee);
        };

        let tiers = TiersLu {
            id: Uuid::from_u128(u128::from(v.rang_tiers as u64) + 1),
            nom: v.contrepartie.clone(),
            genre: if v.est_achat() {
                "fournisseur"
            } else {
                "client"
            }
            .to_owned(),
            compte_collectif: v.compte_tiers.to_string(),
        };
        let (nature, nature_piece) = match type_lu {
            TypeDocument::FactureAchat => (NatureDocument::Achat, NaturePiece::Facture),
            TypeDocument::AvoirAchat => (NatureDocument::Achat, NaturePiece::Avoir),
            TypeDocument::FactureVente => (NatureDocument::Vente, NaturePiece::Facture),
            _ => (NatureDocument::Vente, NaturePiece::Avoir),
        };
        let assemblee = assembler(&Entree {
            plan: &dossier.plan,
            journaux: &dossier.journaux,
            donnees: &dossier.donnees,
            document: type_lu.code(),
            nature,
            nature_piece,
            facture,
            lignes: &lignes,
            tiers: &tiers,
            tenue: dossier.pays.tenue(),
            cours: None,
            compte_ecart_change: None,
            version_parametres: None,
            choix: &choix,
        });
        let Ok(assemblee) = assemblee else {
            rapport.tva.ajouter(false);
            rapport.sens.ajouter(false);
            return Ok(Issue::Refusee);
        };
        rapport
            .tva
            .ajouter(tva_correcte(v, &lignes, assemblee.proposition.totaux().tva));
        rapport
            .sens
            .ajouter(sens_correct(v, &assemblee.proposition, &choix.comptes));
        let finale = self.finaliser(facture, &lignes, &tiers, &assemblee, &choix);
        Ok(finale.map_or(Issue::Refusee, |p| Issue::Propose(Box::new(p))))
    }

    /// Niveau de confiance par la fonction du pipeline (`assemblage::evaluer`). Sans contexte :
    /// ni règle ni historique, qualité d'image « intermédiaire », donc « moyen » au mieux comme en
    /// production aujourd'hui ; avec un [`ContexteTiers`], « élevé » devient atteignable.
    fn finaliser(
        &self,
        facture: &Facture,
        lignes: &[LigneALire],
        tiers: &TiersLu,
        assemblee: &api::imputation::assemblage::Assemblee,
        choix: &Choix,
    ) -> Option<PropositionFinale> {
        let resultats = self.controles(&Extraction::Facture(facture.clone()))?;
        let ttc_lu = facture.total_ttc.valeur().map(AvecDecimal::decimal);
        let totaux = assemblee.proposition.totaux();
        let controles = rapport_controles(resultats, ttc_lu, totaux.ttc, Tolerance::NULLE);
        let bases: Vec<Decimal> = lignes.iter().map(|l| l.base).collect();
        let defaut = ContexteTiers::default();
        let contexte = self.contexte.unwrap_or(&defaut);
        // Comme `construire_ecriture` : celles que le modèle lit sur le document, normalisées ;
        // celles du contexte sont les coordonnées « portées » par un scénario de calibration.
        let lues: Vec<Coordonnee> = contexte
            .coordonnees_lues
            .iter()
            .cloned()
            .chain(
                facture
                    .coordonnees_bancaires
                    .iter()
                    .filter(|_| self.lit_les_coordonnees)
                    .filter_map(|c| Coordonnee::normaliser(c.as_str())),
            )
            .collect();
        let evaluation = evaluer(&EntreeScore {
            assemblee,
            controles: &controles,
            lecture: QualiteLecture::Lisible,
            // Les alertes de validation de la sortie ne sont pas conservées par le harnais.
            champ_illisible: false,
            devise_absente: matches!(facture.devise, ia::valeurs::Champ::Absent),
            avoir_deduit_du_total: false,
            qualite_image: &evaluer_image(contexte.mesure_image, &SeuilsQualiteImage::DE_DEPART),
            choix,
            tiers: tiers.id,
            historique: &contexte.historique,
            parametres_montant: self.parametres_montant,
            seuil_immobilisation: None,
            bases: &bases,
            coordonnees_lues: &lues,
            coordonnees_tiers: &contexte.coordonnees_tiers,
        });
        Some(PropositionFinale {
            journal: assemblee.journal.clone(),
            lignes: assemblee.proposition.ecriture().lignes().to_vec(),
            ht: totaux.ht,
            tva: totaux.tva,
            ttc: totaux.ttc,
            niveau: evaluation.niveau,
            raisons: evaluation.raisons,
            alertes_code: evaluation
                .alertes
                .iter()
                .filter(|a| {
                    !choix
                        .alertes_modele
                        .iter()
                        .any(|m| code_alerte_modele(*m) == a.as_str())
                })
                .cloned()
                .collect(),
            alertes: evaluation.alertes,
        })
    }
}

/// Un compte par ligne du document, parmi ceux que le modèle a choisis. Journal : celui du modèle,
/// sinon le journal unique du type, comme `Pipeline::choix_du_modele` et `journal_de` ; ce repli
/// ne sert qu'à construire l'écriture, la mesure du journal ne s'en sert pas. `None` : ligne
/// absente ou « aucun compte ne convient » (la pièce passe en traitement manuel).
fn choix_du_modele(i: &Imputation, lignes: usize, journaux: &[Candidat]) -> Option<Choix> {
    let par_ligne: BTreeMap<u32, Option<NumeroCompte>> = i
        .lignes
        .iter()
        .map(|l| {
            (
                l.ligne,
                l.compte
                    .as_deref()
                    .and_then(|c| NumeroCompte::parse(c).ok()),
            )
        })
        .collect();
    let comptes = (0..lignes)
        .map(|rang| {
            u32::try_from(rang)
                .ok()
                .and_then(|r| par_ligne.get(&r).cloned().flatten())
        })
        .collect::<Option<Vec<_>>>()?;
    let journal = i
        .journal
        .as_deref()
        .and_then(|j| CodeJournal::parse(j).ok())
        .or_else(|| match journaux {
            [seul] => CodeJournal::parse(&seul.code).ok(),
            _ => None,
        });
    Some(Choix {
        etage: Etage::Modele,
        journal,
        comptes,
        alertes_modele: Vec::new(),
        compte_tva: None,
        regle: None,
    })
}

/// Sens débit/crédit : la ligne du tiers est du sens attendu (celui de la ligne de tiers de
/// l'écriture type de la vérité) et chaque ligne imputée est du sens opposé. Un avoir lu comme une
/// facture donne l'écriture « à l'endroit » d'une facture : faux.
fn sens_correct(
    v: &Verite,
    proposition: &compta_core::PropositionEcriture,
    comptes: &[NumeroCompte],
) -> bool {
    let lignes = proposition.ecriture().lignes();
    let du_tiers: Vec<_> = lignes.iter().filter(|l| l.tiers().is_some()).collect();
    !du_tiers.is_empty()
        && du_tiers.iter().all(|l| l.sens() == v.sens_tiers)
        && lignes
            .iter()
            .filter(|l| comptes.contains(l.compte()))
            .all(|l| l.sens() == v.sens_tiers.inverse())
}

/// Ventilation de TVA : bases hors taxes par taux lues identiques à la vérité, et TVA totale
/// recalculée par le constructeur égale à la somme des TVA vraies.
fn tva_correcte(v: &Verite, lues: &[LigneALire], tva_recalculee: Decimal) -> bool {
    let mut vraies: BTreeMap<Decimal, Decimal> = BTreeMap::new();
    for l in &v.lignes {
        if let Some(t) = l.taux {
            *vraies.entry(t.normalize()).or_default() += l.montant_ht;
        }
    }
    let mut lues_par_taux: BTreeMap<Decimal, Decimal> = BTreeMap::new();
    for l in lues {
        if let Some(t) = l.taux {
            *lues_par_taux.entry(t.valeur().normalize()).or_default() += l.base;
        }
    }
    let attendue: Decimal = v.tva.iter().map(|(_, m)| *m).sum();
    vraies == lues_par_taux && tva_recalculee == attendue
}

fn nom(p: Option<&ia::schema::Partie>) -> Option<&ia::valeurs::TexteCourt> {
    p.and_then(|p| p.nom.as_ref())
}

/// Mesure l'extraction d'une pièce de tout type ; une facture n'est mesurée que sur son extraction.
fn mesurer_piece(piece: &Piece, extraction: Option<&Extraction>, rapport: &mut Rapport) {
    match piece {
        Piece::Facture(d) => {
            let facture = match extraction {
                Some(Extraction::Facture(f)) => Some(f),
                _ => None,
            };
            mesurer_extraction(&d.verite, facture, rapport);
        }
        autre => crate::extraction_pieces::mesurer(autre, extraction, rapport),
    }
}

/// Compare l'extraction à la vérité. Une extraction absente (repli manuel) rend **faux** chaque
/// champ et chaque montant de la vérité : le dénominateur ne dépend jamais du modèle.
fn mesurer_extraction(v: &Verite, facture: Option<&Facture>, rapport: &mut Rapport) {
    let (champs, montants) = (&mut rapport.champs, &mut rapport.montants);
    // Noms et désignations : forme lisible sur la page (majuscules, sans accent) : un modèle qui
    // répond en minuscules accentuées n'est pas fautif (ADR 0043, limite de lisibilité).
    let texte = |c: Option<&ia::valeurs::TexteCourt>, attendu: &str| {
        c.is_some_and(|t| normaliser_texte(t.as_str()) == normaliser_texte(attendu))
    };
    // Numéro, référence d'origine, identifiant fiscal : comparaison EXACTE (un identifiant n'a
    // pas de variante de casse acceptable).
    let exact = |c: Option<&ia::valeurs::TexteCourt>, attendu: &str| {
        c.is_some_and(|t| t.as_str() == attendu)
    };
    let nombre = |c: Option<Decimal>, attendu: Decimal| c == Some(attendu);
    let f = facture;
    champs.ajouter(exact(f.and_then(|f| f.numero.as_ref()), &v.numero));
    if let Some(origine) = &v.facture_origine {
        champs.ajouter(exact(f.and_then(|f| f.facture_origine.as_ref()), origine));
    }
    champs.ajouter(
        f.and_then(|f| f.date.valeur())
            .map(ia::valeurs::DateIso::date)
            == Some(v.date),
    );
    champs.ajouter(
        f.and_then(|f| f.echeance.valeur())
            .map(ia::valeurs::DateIso::date)
            == Some(v.echeance),
    );
    champs.ajouter(texte(nom(f.and_then(|f| f.emetteur.as_ref())), &v.emetteur));
    champs.ajouter(exact(
        f.and_then(|f| f.emetteur.as_ref())
            .and_then(|p| p.identifiant_fiscal.as_ref()),
        &v.identifiant_emetteur,
    ));
    champs.ajouter(texte(
        nom(f.and_then(|f| f.destinataire.as_ref())),
        &v.destinataire,
    ));
    champs.ajouter(
        f.and_then(|f| f.devise.valeur())
            .map(ia::valeurs::CodeDevise::as_str)
            == Some(v.devise.as_str()),
    );
    champs.ajouter(f.is_some_and(|f| f.lignes.len() == v.lignes.len()));
    for (rang, vraie) in v.lignes.iter().enumerate() {
        let lue = f.and_then(|f| f.lignes.get(rang));
        champs.ajouter(texte(
            lue.and_then(|l| l.designation.as_ref()),
            &vraie.designation,
        ));
        champs.ajouter(nombre(
            lue.and_then(|l| l.quantite.valeur())
                .map(AvecDecimal::decimal),
            vraie.quantite,
        ));
        champs.ajouter(nombre(
            lue.and_then(|l| l.prix_unitaire.valeur())
                .map(AvecDecimal::decimal),
            vraie.prix_unitaire,
        ));
        // Ligne sans TVA : « absent » et « 0 » sont tous deux justes (le document imprime 0).
        let taux_lu = lue
            .and_then(|l| l.taux_tva.valeur())
            .map(AvecDecimal::decimal);
        champs.ajouter(
            lue.is_some()
                && taux_lu.unwrap_or(Decimal::ZERO) == vraie.taux.unwrap_or(Decimal::ZERO),
        );
        montants.ajouter(nombre(
            lue.and_then(|l| l.montant_ht.valeur())
                .map(AvecDecimal::decimal),
            vraie.montant_ht,
        ));
    }
    montants.ajouter(nombre(
        f.and_then(|f| f.total_ht.valeur())
            .map(AvecDecimal::decimal),
        v.total_ht,
    ));
    montants.ajouter(nombre(
        f.and_then(|f| f.total_ttc.valeur())
            .map(AvecDecimal::decimal),
        v.total_ttc,
    ));
    for (taux, montant) in &v.tva {
        montants.ajouter(f.is_some_and(|f| {
            f.tva.iter().any(|t| {
                t.taux.valeur().map(AvecDecimal::decimal) == Some(*taux)
                    && t.montant.valeur().map(AvecDecimal::decimal) == Some(*montant)
            })
        }));
    }
}
