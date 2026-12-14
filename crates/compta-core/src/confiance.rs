//! Score de confiance d'une proposition : **calculé**, jamais repris du modèle (spec §8.7 ;
//! L4, ADR 0039 point 6, ADR 0038).
//!
//! Le niveau est obtenu par des **règles ordonnées**, la première qui s'applique l'emporte, et il
//! est retourné avec ses **raisons** (codes stables), pas par une somme pondérée :
//! 1. **faible** si une raison de faiblesse existe (contrôle bloquant en échec **ou requis non
//!    exécuté** : un rapport vide ou incomplet n'est pas un rapport « tout passé » ; compte manquant
//!    au plan, classification « illisible » ou « incomplet », champ illisible, qualité d'image
//!    sous le seuil bas, ou alerte `compte_a_creer` du modèle) ;
//! 2. **élevé** seulement si **toutes** les conditions de l'ADR 0039 point 6 sont réunies ;
//! 3. **moyen** sinon.
//!
//! Garanties de conception (propriétés testées) :
//! - [`EntreesConfiance`] n'a **aucun champ « confiance »** : le modèle n'a pas de canal pour
//!   déclarer son niveau ;
//! - les alertes du modèle ([`AlerteModele`]) sont **consultatives** : leur présence ne peut
//!   qu'**abaisser** le niveau, jamais le relever, et elles ne retirent aucune alerte calculée
//!   par le code ;
//! - sans nombre minimal de montants comparables, ou avec une coordonnée bancaire différente ou
//!   inconnue, le niveau n'est **jamais** « élevé » ;
//! - « élevé » rend l'écriture seulement **éligible** à la validation par lot : il n'y a aucune
//!   validation automatique (règle absolue 6).
//!
//! Références (ouvertes le 2026-12-13) :
//! - anomalie de montant : Odoo `addons/account/models/account_move.py:2274` (les dernières
//!   factures, de 10 à 30, donnent la distribution), `:2314` (écart-type **d'échantillon**
//!   `STDDEV_SAMP`), `:2321` (`row_number BETWEEN 10 AND 30`), `:2333` (sans historique : aucun
//!   avertissement), `:2355-2358` (hors de `moyenne ± 2 × écart-type`) ; Tryton n'a rien
//!   d'équivalent. Le nombre minimal *m* et le facteur *k* sont des **paramètres du dossier**
//!   dont les valeurs de départ sont celles d'Odoo ([`ParametresMontant::DE_DEPART`]) ;
//! - ne pas valider seul un « élevé » : Odoo `account_move.py:5976-5990` comptabilise seul la
//!   facture d'un tiers marqué « toujours » : **écart assumé**, Sigma ne le fait pas ;
//! - coordonnées bancaires, qualité d'image, règle ordonnée : **choix Sigma** (aucun moteur ne
//!   le fait ; ADR 0039).
//!
//! Aucune valeur de pays : seuils et paramètres sont fournis par l'appelant (dossier, instance).

use std::collections::BTreeSet;
use std::fmt;

use rust_decimal::Decimal;

use crate::compte::NumeroCompte;
use crate::controles_piece::{NaturePieceLue, RapportControles};
use crate::ecriture::Sens;
use crate::proposition::PropositionEcriture;

/// Niveau de confiance (ordre : faible < moyen < élevé).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Niveau {
    /// Faible.
    Faible,
    /// Moyen.
    Moyen,
    /// Élevé : éligible à la validation par lot, jamais validé automatiquement.
    Eleve,
}

impl Niveau {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Faible => "faible",
            Self::Moyen => "moyen",
            Self::Eleve => "eleve",
        }
    }
}

/// Qualité de lecture annoncée par le modèle : ne peut qu'**abaisser** la confiance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualiteLecture {
    /// Lisible.
    Lisible,
    /// Illisible.
    Illisible,
    /// Incomplet.
    Incomplet,
}

/// Qualité d'image **mesurée par le code** du bac à sable (résolution, netteté, contraste…).
/// Les seuils qui séparent les trois classes sont des paramètres de l'appelant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualiteImage {
    /// Sous le seuil bas : confiance « faible ».
    Basse,
    /// Entre les deux seuils : jamais « élevé ».
    Intermediaire,
    /// Suffisante.
    Suffisante,
}

/// D'où vient l'imputation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrigineImputation {
    /// Règle validée du dossier appliquée (spec §8.5 étage 1).
    RegleValidee,
    /// Historique du tiers (étage 2) ; `identique_aux_dernieres` : voir [`imputation_identique`].
    Historique {
        /// L'imputation est identique à celle des dernières écritures du tiers.
        identique_aux_dernieres: bool,
    },
    /// Choix du modèle (étage 3), sans confirmation par règle ni historique.
    Modele,
}

/// Alertes que le **modèle** peut signaler (spec §8.5). Consultatives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlerteModele {
    /// Immobilisation probable.
    ImmobilisationProbable,
    /// Charge constatée d'avance probable.
    CcaProbable,
    /// TVA peut-être non récupérable.
    TvaNonRecuperablePossible,
    /// Tiers nouveau.
    TiersNouveau,
    /// Aucun compte candidat ne convient.
    CompteACreer,
    /// Devise différente de celle du dossier.
    Devise,
    /// Retenue à la source mentionnée.
    RetenueALaSource,
}

/// Résultat du contrôle d'anomalie de montant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControleMontant {
    /// Pas assez de montants comparables : jamais « élevé ».
    Insuffisant,
    /// Dans la distribution du tiers.
    DansLaNorme,
    /// Hors de `moyenne ± k × écart-type`.
    Anormal,
    /// Calcul impossible (dépassement de capacité) : traité comme non vérifié.
    NonVerifiable,
}

/// Paramètres du contrôle de montant (paramètres du dossier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParametresMontant {
    minimum_comparables: usize,
    ecarts_types: Decimal,
    fenetre_max: usize,
}

/// Paramètres de montant invalides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurParametresMontant {
    /// Au moins deux comparables sont nécessaires pour un écart-type d'échantillon.
    #[error("il faut au moins 2 montants comparables")]
    MinimumTropBas,
    /// Le facteur doit être positif ou nul.
    #[error("le facteur d'écarts-types ne peut pas être négatif")]
    FacteurNegatif,
    /// La fenêtre doit contenir au moins le minimum.
    #[error("la fenêtre doit être au moins égale au minimum de comparables")]
    FenetreTropPetite,
}

impl ParametresMontant {
    /// Valeurs de départ d'Odoo (`account_move.py:2321` : de 10 à 30 factures ; `:2355` : 2
    /// écarts-types). À réviser d'après le taux de correction observé (spec §8.7).
    pub const DE_DEPART: Self = Self {
        minimum_comparables: 10,
        ecarts_types: Decimal::TWO,
        fenetre_max: 30,
    };

    /// Taille maximale de la fenêtre des montants comparables (écritures validées du tiers).
    #[must_use]
    pub const fn fenetre_max(&self) -> usize {
        self.fenetre_max
    }

    /// Construit des paramètres.
    ///
    /// # Errors
    /// [`ErreurParametresMontant`].
    pub fn nouveaux(
        minimum_comparables: usize,
        ecarts_types: Decimal,
        fenetre_max: usize,
    ) -> Result<Self, ErreurParametresMontant> {
        if minimum_comparables < 2 {
            return Err(ErreurParametresMontant::MinimumTropBas);
        }
        if ecarts_types.is_sign_negative() && !ecarts_types.is_zero() {
            return Err(ErreurParametresMontant::FacteurNegatif);
        }
        if fenetre_max < minimum_comparables {
            return Err(ErreurParametresMontant::FenetreTropPetite);
        }
        Ok(Self {
            minimum_comparables,
            ecarts_types,
            fenetre_max,
        })
    }
}

/// Contrôle d'anomalie de montant (calculé par le code, jamais par le modèle).
///
/// `comparables` : montants des écritures **validées** du même tiers, de même type et de même
/// devise, **du plus récent au plus ancien** (le filtrage est celui de l'appelant). Seuls les
/// `fenetre_max` plus récents comptent. Anormal si
/// `|montant − moyenne| > k × écart-type d'échantillon` (Odoo `:2355-2358`), évalué **sans
/// division ni racine** : avec `n` comparables, `S = Σx`, `Q = Σx²`, la condition équivaut à
/// `(n·x − S)² × (n − 1) > k² × n × (n·Q − S²)`.
#[must_use]
pub fn controler_montant(
    montant: Decimal,
    comparables: &[Decimal],
    parametres: ParametresMontant,
) -> ControleMontant {
    let utiles = &comparables[..comparables.len().min(parametres.fenetre_max)];
    if utiles.len() < parametres.minimum_comparables {
        return ControleMontant::Insuffisant;
    }
    match ecart_hors_norme(montant, utiles, parametres.ecarts_types) {
        Some(true) => ControleMontant::Anormal,
        Some(false) => ControleMontant::DansLaNorme,
        None => ControleMontant::NonVerifiable,
    }
}

fn ecart_hors_norme(montant: Decimal, valeurs: &[Decimal], k: Decimal) -> Option<bool> {
    let n = Decimal::from(valeurs.len());
    let somme = valeurs
        .iter()
        .try_fold(Decimal::ZERO, |s, v| s.checked_add(*v))?;
    let carres = valeurs
        .iter()
        .try_fold(Decimal::ZERO, |s, v| s.checked_add(v.checked_mul(*v)?))?;
    let gauche = n.checked_mul(montant)?.checked_sub(somme)?;
    let gauche = gauche
        .checked_mul(gauche)?
        .checked_mul(n.checked_sub(Decimal::ONE)?)?;
    let variance_n2 = n
        .checked_mul(carres)?
        .checked_sub(somme.checked_mul(somme)?)?;
    let droite = k.checked_mul(k)?.checked_mul(n)?.checked_mul(variance_n2)?;
    Some(gauche > droite)
}

/// Coordonnée bancaire normalisée (majuscules, sans espace ni séparateur). Valeur opaque : le
/// format (RIB, IBAN, numéro de portefeuille) relève du paquet du pays ; la comparaison est exacte.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Coordonnee(String);

impl Coordonnee {
    /// Normalise une coordonnée lue ; `None` si elle est vide après normalisation.
    #[must_use]
    pub fn normaliser(texte: &str) -> Option<Self> {
        let valeur: String = texte
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_uppercase)
            .collect();
        (!valeur.is_empty()).then_some(Self(valeur))
    }
}

// Pas d'affichage de la valeur : une coordonnée bancaire n'entre ni dans un journal ni dans un
// message d'erreur (F2.11).
impl fmt::Debug for Coordonnee {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Coordonnee(…)")
    }
}

/// Résultat de la comparaison des coordonnées lues à celles du tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparaisonCoordonnees {
    /// Aucune coordonnée lue sur le document.
    AucuneSurLeDocument,
    /// Toutes celles du document appartiennent au tiers.
    Connues,
    /// Au moins une diffère de celles du tiers : alerte, jamais « élevé ».
    Differentes,
    /// Le tiers n'a aucune coordonnée enregistrée (ou le tiers est inconnu) : alerte, jamais « élevé ».
    TiersSansCoordonnee,
}

/// Compare les coordonnées lues sur le document à celles du tiers (`tiers_compte_bancaire`).
#[must_use]
pub fn comparer_coordonnees(
    lues: &[Coordonnee],
    du_tiers: &[Coordonnee],
) -> ComparaisonCoordonnees {
    if lues.is_empty() {
        ComparaisonCoordonnees::AucuneSurLeDocument
    } else if du_tiers.is_empty() {
        ComparaisonCoordonnees::TiersSansCoordonnee
    } else if lues.iter().all(|c| du_tiers.contains(c)) {
        ComparaisonCoordonnees::Connues
    } else {
        ComparaisonCoordonnees::Differentes
    }
}

/// Valeur par défaut du nombre de dernières écritures comparées (spec §8.7 : « les 3 dernières
/// écritures du tiers »).
pub const DERNIERES_ECRITURES: usize = 3;

/// Imputation identique à celle des `n` dernières écritures du tiers : la **même suite de
/// couples (compte, sens)**, sans tenir compte des montants ni de l'ordre ni des répétitions.
/// `dernieres` : de la plus récente à la plus ancienne ; il en faut au moins `n` (et `n ≥ 1`).
#[must_use]
pub fn imputation_identique(
    proposee: &[(NumeroCompte, Sens)],
    dernieres: &[Vec<(NumeroCompte, Sens)>],
    n: usize,
) -> bool {
    if n == 0 || dernieres.len() < n {
        return false;
    }
    let signature = |lignes: &[(NumeroCompte, Sens)]| -> BTreeSet<(NumeroCompte, bool)> {
        lignes
            .iter()
            .map(|(c, s)| (c.clone(), *s == Sens::Debit))
            .collect()
    };
    let attendue = signature(proposee);
    !attendue.is_empty() && dernieres[..n].iter().all(|l| signature(l) == attendue)
}

/// Alerte calculée par le code : vrai si un seuil d'immobilisation est posé et qu'une base de
/// ligne l'atteint (spec §8.5 `immobilisation_probable` ; L4 C10 : **sans seuil, alerte
/// inactive**, aucune valeur par défaut).
#[must_use]
pub fn alerte_immobilisation(seuil: Option<Decimal>, bases_lignes: &[Decimal]) -> bool {
    seuil.is_some_and(|s| bases_lignes.iter().any(|b| *b >= s))
}

/// Faits dont le score est calculé. Aucun champ ne porte une confiance déclarée.
// Des faits booléens indépendants : une machine à états les ferait dépendre les uns des autres.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
pub struct EntreesConfiance<'a> {
    /// Contrôles déterministes de la pièce (spec §8.4).
    pub controles: &'a RapportControles,
    /// Nature de la pièce : fixe les contrôles **requis** ; un contrôle requis non exécuté
    /// donne « faible » (échec fermé, spec §8.7).
    pub piece: NaturePieceLue,
    /// L'écriture proposée. Le score en **dérive** deux faits qu'il ne peut donc pas oublier :
    /// la **devise étrangère** (jamais « élevé ») et la **ligne d'écart de change** (alerte
    /// obligatoire, jamais « élevé »).
    pub proposition: &'a PropositionEcriture,
    /// Qualité de lecture annoncée par le modèle (ne peut qu'abaisser).
    pub lecture: QualiteLecture,
    /// Un champ a été jugé illisible par la validation de sortie.
    pub champ_illisible: bool,
    /// Qualité d'image mesurée par le code.
    pub qualite_image: QualiteImage,
    /// Tous les comptes de l'imputation existent dans le plan (comme comptes de mouvement).
    pub comptes_au_plan: bool,
    /// Origine de l'imputation.
    pub imputation: OrigineImputation,
    /// Le tiers est connu du dossier.
    pub tiers_connu: bool,
    /// Contrôle d'anomalie de montant.
    pub montant: ControleMontant,
    /// Comparaison des coordonnées bancaires.
    pub coordonnees: ComparaisonCoordonnees,
    /// Alerte d'immobilisation calculée par le code ([`alerte_immobilisation`]).
    pub immobilisation: bool,
    /// La pièce déclarée facture est lue comme un **avoir** parce que son total est négatif
    /// (L4-40, plan L4 PR 8) : la déduction est tracée et le niveau n'est jamais « élevé ».
    pub avoir_deduit_du_total: bool,
    /// Alertes du modèle (consultatives).
    pub alertes_modele: &'a [AlerteModele],
}

/// Raison d'un niveau, code stable (jamais un contenu de pièce).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Raison {
    // --- raisons de niveau « faible » ---
    /// Un contrôle bloquant est en échec.
    ControleBloquant,
    /// Un contrôle requis pour cette nature de pièce n'a pas été exécuté.
    ControlesNonExecutes,
    /// Un compte manque au plan.
    CompteHorsPlan,
    /// Le modèle signale qu'aucun compte candidat ne convient.
    CompteACreerSignale,
    /// Classification « illisible ».
    ClassificationIllisible,
    /// Classification « incomplet ».
    ClassificationIncomplete,
    /// Un champ est illisible.
    ChampIllisible,
    /// Qualité d'image sous le seuil bas.
    QualiteImageBasse,
    // --- conditions de « élevé » non remplies ---
    /// Ni règle validée ni imputation identique aux dernières écritures du tiers.
    ImputationNonConfirmee,
    /// Tiers nouveau.
    TiersInconnu,
    /// Un contrôle d'alerte est en échec.
    AlerteControle,
    /// Une alerte du modèle est présente.
    AlerteModele,
    /// Qualité d'image intermédiaire.
    QualiteImageIntermediaire,
    /// Pas assez de montants comparables.
    MontantComparablesInsuffisants,
    /// Montant hors de la distribution du tiers.
    MontantAnormal,
    /// Montant non vérifiable (dépassement).
    MontantNonVerifiable,
    /// Coordonnée bancaire différente de celles du tiers.
    CoordonneesDifferentes,
    /// Le tiers n'a pas de coordonnée enregistrée.
    CoordonneesInconnues,
    /// Devise étrangère.
    DeviseEtrangere,
    /// Ligne d'écart de change ajoutée pour équilibrer l'écriture.
    EcartDeChange,
    /// Seuil d'immobilisation atteint.
    ImmobilisationProbable,
    /// Pièce déclarée facture lue comme un avoir d'après un total négatif.
    AvoirDeduitDuTotal,
    // --- raisons de « élevé » ---
    /// Règle validée appliquée.
    RegleValidee,
    /// Imputation identique aux dernières écritures du tiers.
    ImputationIdentiqueHistorique,
}

impl Raison {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ControleBloquant => "controle_bloquant",
            Self::ControlesNonExecutes => "controles_non_executes",
            Self::CompteHorsPlan => "compte_hors_plan",
            Self::CompteACreerSignale => "compte_a_creer_signale",
            Self::ClassificationIllisible => "classification_illisible",
            Self::ClassificationIncomplete => "classification_incomplete",
            Self::ChampIllisible => "champ_illisible",
            Self::QualiteImageBasse => "qualite_image_basse",
            Self::ImputationNonConfirmee => "imputation_non_confirmee",
            Self::TiersInconnu => "tiers_inconnu",
            Self::AlerteControle => "alerte_controle",
            Self::AlerteModele => "alerte_modele",
            Self::QualiteImageIntermediaire => "qualite_image_intermediaire",
            Self::MontantComparablesInsuffisants => "montant_comparables_insuffisants",
            Self::MontantAnormal => "montant_anormal",
            Self::MontantNonVerifiable => "montant_non_verifiable",
            Self::CoordonneesDifferentes => "coordonnees_differentes",
            Self::CoordonneesInconnues => "coordonnees_inconnues",
            Self::DeviseEtrangere => "devise_etrangere",
            Self::EcartDeChange => "ecart_de_change",
            Self::ImmobilisationProbable => "immobilisation_probable",
            Self::AvoirDeduitDuTotal => "avoir_deduit_du_total",
            Self::RegleValidee => "regle_validee",
            Self::ImputationIdentiqueHistorique => "imputation_identique_historique",
        }
    }
}

/// Niveau et raisons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confiance {
    niveau: Niveau,
    raisons: Vec<Raison>,
}

impl Confiance {
    /// Niveau.
    #[must_use]
    pub fn niveau(&self) -> Niveau {
        self.niveau
    }

    /// Raisons, sans doublon, dans l'ordre des règles. Au moins une.
    #[must_use]
    pub fn raisons(&self) -> &[Raison] {
        &self.raisons
    }
}

/// Calcule le niveau de confiance et ses raisons.
#[must_use]
pub fn calculer_confiance(e: &EntreesConfiance<'_>) -> Confiance {
    // Règle 1 : raisons de faiblesse.
    let mut faibles = Vec::new();
    if e.controles.a_un_bloquant_en_echec() {
        faibles.push(Raison::ControleBloquant);
    }
    if e.piece
        .controles_requis()
        .iter()
        .any(|c| !e.controles.a_ete_execute(*c))
    {
        faibles.push(Raison::ControlesNonExecutes);
    }
    if !e.comptes_au_plan {
        faibles.push(Raison::CompteHorsPlan);
    }
    if e.alertes_modele.contains(&AlerteModele::CompteACreer) {
        faibles.push(Raison::CompteACreerSignale);
    }
    match e.lecture {
        QualiteLecture::Lisible => {}
        QualiteLecture::Illisible => faibles.push(Raison::ClassificationIllisible),
        QualiteLecture::Incomplet => faibles.push(Raison::ClassificationIncomplete),
    }
    if e.champ_illisible {
        faibles.push(Raison::ChampIllisible);
    }
    if e.qualite_image == QualiteImage::Basse {
        faibles.push(Raison::QualiteImageBasse);
    }
    if !faibles.is_empty() {
        return Confiance {
            niveau: Niveau::Faible,
            raisons: faibles,
        };
    }

    // Règle 2 : « élevé » seulement si toutes les conditions sont remplies.
    let mut manques = Vec::new();
    let confirmation = match e.imputation {
        OrigineImputation::RegleValidee => Some(Raison::RegleValidee),
        OrigineImputation::Historique {
            identique_aux_dernieres: true,
        } => Some(Raison::ImputationIdentiqueHistorique),
        OrigineImputation::Historique { .. } | OrigineImputation::Modele => None,
    };
    if confirmation.is_none() {
        manques.push(Raison::ImputationNonConfirmee);
    }
    if !e.tiers_connu {
        manques.push(Raison::TiersInconnu);
    }
    if e.controles.a_une_alerte() {
        manques.push(Raison::AlerteControle);
    }
    if !e.alertes_modele.is_empty() {
        manques.push(Raison::AlerteModele);
    }
    if e.qualite_image != QualiteImage::Suffisante {
        manques.push(Raison::QualiteImageIntermediaire);
    }
    match e.montant {
        ControleMontant::DansLaNorme => {}
        ControleMontant::Insuffisant => manques.push(Raison::MontantComparablesInsuffisants),
        ControleMontant::Anormal => manques.push(Raison::MontantAnormal),
        ControleMontant::NonVerifiable => manques.push(Raison::MontantNonVerifiable),
    }
    match e.coordonnees {
        ComparaisonCoordonnees::AucuneSurLeDocument | ComparaisonCoordonnees::Connues => {}
        ComparaisonCoordonnees::Differentes => manques.push(Raison::CoordonneesDifferentes),
        ComparaisonCoordonnees::TiersSansCoordonnee => {
            manques.push(Raison::CoordonneesInconnues);
        }
    }
    if e.proposition.en_devise_etrangere() {
        manques.push(Raison::DeviseEtrangere);
    }
    if e.proposition.ecart_de_change().is_some() {
        manques.push(Raison::EcartDeChange);
    }
    if e.immobilisation {
        manques.push(Raison::ImmobilisationProbable);
    }
    if e.avoir_deduit_du_total {
        manques.push(Raison::AvoirDeduitDuTotal);
    }
    match (manques.is_empty(), confirmation) {
        (true, Some(raison)) => Confiance {
            niveau: Niveau::Eleve,
            raisons: vec![raison],
        },
        // Règle 3 : moyen. (`manques` n'est vide que si la confirmation est présente.)
        _ => Confiance {
            niveau: Niveau::Moyen,
            raisons: manques,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controles_piece::{
        CodeControle, Issue, MontantsLus, NaturePieceLue, ResultatControle, Tolerance,
        controler_arithmetique,
    };
    use proptest::prelude::*;

    fn dec(texte: &str) -> Decimal {
        texte.parse().unwrap()
    }

    fn n(texte: &str) -> NumeroCompte {
        NumeroCompte::parse(texte).unwrap()
    }

    fn rapport(issues: &[(CodeControle, Issue)]) -> RapportControles {
        let mut r = RapportControles::vide();
        for (controle, issue) in issues {
            r.ajouter(ResultatControle {
                controle: *controle,
                issue: *issue,
            });
        }
        r
    }

    /// Rapport où les contrôles requis d'une facture ont été exécutés et ont réussi.
    fn complet() -> RapportControles {
        rapport(&[
            (CodeControle::Arithmetique, Issue::Reussi),
            (CodeControle::Devise, Issue::Reussi),
            (CodeControle::TtcRecalcule, Issue::Reussi),
        ])
    }

    /// Propositions de test, construites une fois : tenue, devise étrangère, devise avec écart.
    fn propositions() -> &'static [PropositionEcriture; 3] {
        static PROPOSITIONS: std::sync::OnceLock<[PropositionEcriture; 3]> =
            std::sync::OnceLock::new();
        PROPOSITIONS.get_or_init(crate::proposition::tests::propositions_de_test)
    }

    fn base(controles: &RapportControles) -> EntreesConfiance<'_> {
        EntreesConfiance {
            controles,
            piece: NaturePieceLue::Facture,
            proposition: &propositions()[0],
            lecture: QualiteLecture::Lisible,
            champ_illisible: false,
            qualite_image: QualiteImage::Suffisante,
            comptes_au_plan: true,
            imputation: OrigineImputation::RegleValidee,
            tiers_connu: true,
            montant: ControleMontant::DansLaNorme,
            coordonnees: ComparaisonCoordonnees::Connues,
            immobilisation: false,
            avoir_deduit_du_total: false,
            alertes_modele: &[],
        }
    }

    #[test]
    fn cas_eleve_avec_regle() {
        let r = complet();
        let c = calculer_confiance(&base(&r));
        assert_eq!(c.niveau(), Niveau::Eleve);
        assert_eq!(c.raisons(), &[Raison::RegleValidee]);
    }

    #[test]
    fn cas_eleve_avec_historique_identique_seulement() {
        let r = complet();
        let mut e = base(&r);
        e.imputation = OrigineImputation::Historique {
            identique_aux_dernieres: true,
        };
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Eleve);
        e.imputation = OrigineImputation::Historique {
            identique_aux_dernieres: false,
        };
        let c = calculer_confiance(&e);
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(c.raisons(), &[Raison::ImputationNonConfirmee]);
        e.imputation = OrigineImputation::Modele;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Moyen);
    }

    #[test]
    fn faible_prime_sur_tout() {
        let r = rapport(&[
            (CodeControle::Arithmetique, Issue::Echec),
            (CodeControle::Devise, Issue::Reussi),
            (CodeControle::TtcRecalcule, Issue::Reussi),
        ]);
        let c = calculer_confiance(&base(&r));
        assert_eq!(c.niveau(), Niveau::Faible);
        assert_eq!(c.raisons(), &[Raison::ControleBloquant]);

        let ok = complet();
        let mut e = base(&ok);
        e.comptes_au_plan = false;
        e.lecture = QualiteLecture::Illisible;
        e.champ_illisible = true;
        e.qualite_image = QualiteImage::Basse;
        let c = calculer_confiance(&e);
        assert_eq!(c.niveau(), Niveau::Faible);
        assert_eq!(c.raisons().len(), 4);
        e.lecture = QualiteLecture::Incomplet;
        assert!(
            calculer_confiance(&e)
                .raisons()
                .contains(&Raison::ClassificationIncomplete)
        );
    }

    #[test]
    fn une_alerte_de_controle_empeche_eleve_sans_bloquer() {
        let mut r = complet();
        r.ajouter(ResultatControle {
            controle: CodeControle::TauxTva,
            issue: Issue::Echec,
        });
        let c = calculer_confiance(&base(&r));
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(c.raisons(), &[Raison::AlerteControle]);
    }

    #[test]
    fn non_applicable_ne_compte_pas() {
        let mut r = complet();
        r.ajouter(ResultatControle {
            controle: CodeControle::IdentifiantFiscal,
            issue: Issue::NonApplicable,
        });
        assert_eq!(calculer_confiance(&base(&r)).niveau(), Niveau::Eleve);
    }

    #[test]
    fn alerte_du_modele_abaisse_mais_ne_releve_pas() {
        let r = complet();
        let mut e = base(&r);
        e.alertes_modele = &[AlerteModele::TiersNouveau];
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Moyen);
        e.alertes_modele = &[AlerteModele::CompteACreer];
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Faible);
    }

    #[test]
    fn jamais_eleve_sans_comparables_ni_avec_coordonnee_differente() {
        let r = complet();
        let mut e = base(&r);
        e.montant = ControleMontant::Insuffisant;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Moyen);
        e.montant = ControleMontant::DansLaNorme;
        e.coordonnees = ComparaisonCoordonnees::Differentes;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Moyen);
        e.coordonnees = ComparaisonCoordonnees::TiersSansCoordonnee;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Moyen);
        e.coordonnees = ComparaisonCoordonnees::AucuneSurLeDocument;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Eleve);
    }

    #[test]
    fn un_avoir_deduit_d_un_total_negatif_n_est_jamais_eleve() {
        let r = complet();
        let mut e = base(&r);
        e.avoir_deduit_du_total = true;
        let c = calculer_confiance(&e);
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(c.raisons(), &[Raison::AvoirDeduitDuTotal]);
        assert_eq!(Raison::AvoirDeduitDuTotal.code(), "avoir_deduit_du_total");
        // Faible reste faible : la raison de déduction n'efface aucune raison de faiblesse.
        e.champ_illisible = true;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Faible);
    }

    #[test]
    fn immobilisation_devise_tiers_inconnu_image_intermediaire() {
        let r = complet();
        let mut e = base(&r);
        e.immobilisation = true;
        assert_eq!(
            calculer_confiance(&e).raisons(),
            &[Raison::ImmobilisationProbable]
        );
        e.immobilisation = false;
        e.proposition = &propositions()[1];
        e.tiers_connu = false;
        e.qualite_image = QualiteImage::Intermediaire;
        let c = calculer_confiance(&e);
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(c.raisons().len(), 3);
    }

    #[test]
    fn alerte_immobilisation_sans_seuil_inactive() {
        assert!(!alerte_immobilisation(None, &[dec("1000000000")]));
        assert!(alerte_immobilisation(
            Some(dec("500")),
            &[dec("10"), dec("500")]
        ));
        assert!(!alerte_immobilisation(Some(dec("500")), &[dec("499")]));
    }

    #[test]
    fn montant_statistique_d_odoo() {
        let p = ParametresMontant::DE_DEPART;
        // 10 montants : 90..=99 → moyenne 94,5 ; écart-type d'échantillon ≈ 3,0277.
        let hist: Vec<Decimal> = (90..100).map(Decimal::from).collect();
        // Bornes : 94,5 ± 6,0553 → [88,4447 ; 100,5553].
        assert_eq!(
            controler_montant(dec("100"), &hist, p),
            ControleMontant::DansLaNorme
        );
        assert_eq!(
            controler_montant(dec("100.5"), &hist, p),
            ControleMontant::DansLaNorme
        );
        assert_eq!(
            controler_montant(dec("101"), &hist, p),
            ControleMontant::Anormal
        );
        assert_eq!(
            controler_montant(dec("88.5"), &hist, p),
            ControleMontant::DansLaNorme
        );
        assert_eq!(
            controler_montant(dec("88"), &hist, p),
            ControleMontant::Anormal
        );
        // Moins de 10 comparables.
        assert_eq!(
            controler_montant(dec("95"), &hist[..9], p),
            ControleMontant::Insuffisant
        );
    }

    #[test]
    fn montant_fenetre_limitee_aux_plus_recents() {
        let p = ParametresMontant::nouveaux(3, Decimal::TWO, 3).unwrap();
        // Les 3 plus récents sont identiques (écart-type nul) ; les anciens ne comptent pas.
        let hist = vec![dec("100"), dec("100"), dec("100"), dec("1"), dec("999")];
        assert_eq!(
            controler_montant(dec("100"), &hist, p),
            ControleMontant::DansLaNorme
        );
        assert_eq!(
            controler_montant(dec("101"), &hist, p),
            ControleMontant::Anormal
        );
    }

    #[test]
    fn montant_depassement_non_verifiable() {
        let p = ParametresMontant::nouveaux(2, Decimal::TWO, 5).unwrap();
        let hist = vec![Decimal::MAX, Decimal::MAX];
        assert_eq!(
            controler_montant(Decimal::ONE, &hist, p),
            ControleMontant::NonVerifiable
        );
    }

    #[test]
    fn parametres_montant_invalides() {
        assert!(ParametresMontant::nouveaux(1, Decimal::TWO, 30).is_err());
        assert!(ParametresMontant::nouveaux(10, dec("-1"), 30).is_err());
        assert!(ParametresMontant::nouveaux(10, Decimal::TWO, 9).is_err());
    }

    #[test]
    fn coordonnees() {
        let c = |t: &str| Coordonnee::normaliser(t).unwrap();
        assert_eq!(c("sn08 0123-45"), c("SN08012345"));
        assert!(Coordonnee::normaliser(" - ").is_none());
        let du_tiers = [c("AA11"), c("BB22")];
        assert_eq!(
            comparer_coordonnees(&[], &du_tiers),
            ComparaisonCoordonnees::AucuneSurLeDocument
        );
        assert_eq!(
            comparer_coordonnees(&[c("aa 11")], &du_tiers),
            ComparaisonCoordonnees::Connues
        );
        assert_eq!(
            comparer_coordonnees(&[c("AA11"), c("CC33")], &du_tiers),
            ComparaisonCoordonnees::Differentes
        );
        assert_eq!(
            comparer_coordonnees(&[c("AA11")], &[]),
            ComparaisonCoordonnees::TiersSansCoordonnee
        );
        // Le Debug ne divulgue pas la valeur.
        assert!(!format!("{:?}", c("AA11")).contains("AA11"));
    }

    #[test]
    fn historique_identique() {
        let l = |c: &str, s: Sens| (n(c), s);
        let proposee = vec![
            l("601", Sens::Debit),
            l("4452", Sens::Debit),
            l("401", Sens::Credit),
        ];
        let passee = vec![
            l("401", Sens::Credit),
            l("4452", Sens::Debit),
            l("601", Sens::Debit),
        ];
        let autre = vec![l("602", Sens::Debit), l("401", Sens::Credit)];
        let dernieres = vec![
            passee.clone(),
            passee.clone(),
            passee.clone(),
            autre.clone(),
        ];
        assert!(imputation_identique(&proposee, &dernieres, 3));
        assert!(!imputation_identique(&proposee, &dernieres, 4));
        assert!(!imputation_identique(&proposee, &dernieres[..2], 3));
        assert!(!imputation_identique(
            &proposee,
            &[passee.clone(), autre, passee],
            3
        ));
        assert!(!imputation_identique(&proposee, &dernieres, 0));
        assert!(!imputation_identique(&[], &[vec![], vec![], vec![]], 3));
        // Le sens compte.
        let inverse = vec![
            l("601", Sens::Credit),
            l("4452", Sens::Debit),
            l("401", Sens::Credit),
        ];
        assert!(!imputation_identique(
            &proposee,
            &[inverse.clone(), inverse.clone(), inverse],
            3
        ));
    }

    #[test]
    fn raisons_ont_des_codes_distincts() {
        let toutes = [
            Raison::ControleBloquant,
            Raison::ControlesNonExecutes,
            Raison::EcartDeChange,
            Raison::CompteHorsPlan,
            Raison::CompteACreerSignale,
            Raison::ClassificationIllisible,
            Raison::ClassificationIncomplete,
            Raison::ChampIllisible,
            Raison::QualiteImageBasse,
            Raison::ImputationNonConfirmee,
            Raison::TiersInconnu,
            Raison::AlerteControle,
            Raison::AlerteModele,
            Raison::QualiteImageIntermediaire,
            Raison::MontantComparablesInsuffisants,
            Raison::MontantAnormal,
            Raison::MontantNonVerifiable,
            Raison::CoordonneesDifferentes,
            Raison::CoordonneesInconnues,
            Raison::DeviseEtrangere,
            Raison::ImmobilisationProbable,
            Raison::AvoirDeduitDuTotal,
            Raison::RegleValidee,
            Raison::ImputationIdentiqueHistorique,
        ];
        let codes: BTreeSet<&str> = toutes.iter().map(|r| r.code()).collect();
        assert_eq!(codes.len(), toutes.len());
        assert_eq!(Niveau::Eleve.code(), "eleve");
    }

    #[test]
    fn controle_reel_alimente_le_score() {
        let m = MontantsLus {
            lignes_ht: vec![dec("10")],
            total_ht: dec("11"),
            tva: vec![],
            total_ttc: dec("11"),
        };
        let mut r = complet();
        r.ajouter(controler_arithmetique(&m, Tolerance::NULLE));
        assert_eq!(calculer_confiance(&base(&r)).niveau(), Niveau::Faible);
    }

    #[test]
    fn rapport_vide_ou_incomplet_donne_faible() {
        // Échec fermé (spec §8.7) : « contrôles bloquants tous passés » exige qu'ils aient tourné.
        let vide = RapportControles::vide();
        let c = calculer_confiance(&base(&vide));
        assert_eq!(c.niveau(), Niveau::Faible);
        assert_eq!(c.raisons(), &[Raison::ControlesNonExecutes]);
        let seulement_arith = rapport(&[(CodeControle::Arithmetique, Issue::Reussi)]);
        assert_eq!(
            calculer_confiance(&base(&seulement_arith)).niveau(),
            Niveau::Faible
        );
        // « Non applicable » ne vaut pas exécuté.
        let na = rapport(&[
            (CodeControle::Arithmetique, Issue::NonApplicable),
            (CodeControle::Devise, Issue::Reussi),
        ]);
        assert_eq!(calculer_confiance(&base(&na)).niveau(), Niveau::Faible);
        // Un relevé exige le contrôle du solde.
        let mut e = base(&seulement_arith);
        e.piece = NaturePieceLue::Releve;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Faible);
        let releve = rapport(&[
            (CodeControle::Devise, Issue::Reussi),
            (CodeControle::Releve, Issue::Reussi),
        ]);
        e.controles = &releve;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Eleve);
    }

    #[test]
    fn facture_sans_controle_du_ttc_donne_faible() {
        // Choix Sigma : le TTC recalculé est requis pour une facture ; l'oublier échoue fermé.
        let r = rapport(&[
            (CodeControle::Arithmetique, Issue::Reussi),
            (CodeControle::Devise, Issue::Reussi),
        ]);
        let c = calculer_confiance(&base(&r));
        assert_eq!(c.niveau(), Niveau::Faible);
        assert_eq!(c.raisons(), &[Raison::ControlesNonExecutes]);
        // Un relevé n'a pas de TTC.
        let releve = rapport(&[
            (CodeControle::Devise, Issue::Reussi),
            (CodeControle::Releve, Issue::Reussi),
        ]);
        let mut e = base(&releve);
        e.piece = NaturePieceLue::Releve;
        assert_eq!(calculer_confiance(&e).niveau(), Niveau::Eleve);
    }

    #[test]
    fn ecart_de_change_est_une_alerte() {
        let r = complet();
        let mut e = base(&r);
        // L'alerte est dérivée de la proposition : elle ne peut pas être oubliée.
        e.proposition = &propositions()[2];
        let c = calculer_confiance(&e);
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(
            c.raisons(),
            &[Raison::DeviseEtrangere, Raison::EcartDeChange]
        );
        // Devise étrangère sans écart : seule la devise abaisse.
        e.proposition = &propositions()[1];
        assert_eq!(calculer_confiance(&e).raisons(), &[Raison::DeviseEtrangere]);
    }

    #[test]
    fn ttc_different_du_ttc_lu_abaisse_a_moyen() {
        use crate::controles_piece::controler_ttc_recalcule;
        let mut r = complet();
        r.ajouter(controler_ttc_recalcule(
            dec("1770"),
            dec("1800"),
            Tolerance::NULLE,
        ));
        let c = calculer_confiance(&base(&r));
        assert_eq!(c.niveau(), Niveau::Moyen);
        assert_eq!(c.raisons(), &[Raison::AlerteControle]);
    }

    fn alertes_possibles() -> impl Strategy<Value = Vec<AlerteModele>> {
        proptest::collection::vec(
            prop::sample::select(vec![
                AlerteModele::ImmobilisationProbable,
                AlerteModele::CcaProbable,
                AlerteModele::TvaNonRecuperablePossible,
                AlerteModele::TiersNouveau,
                AlerteModele::CompteACreer,
                AlerteModele::Devise,
                AlerteModele::RetenueALaSource,
            ]),
            0..4,
        )
    }

    fn entrees_quelconques() -> impl Strategy<Value = (Vec<(CodeControle, Issue)>, [u8; 13])> {
        (
            proptest::collection::vec(
                (
                    prop::sample::select(vec![
                        CodeControle::Arithmetique,
                        CodeControle::TauxTva,
                        CodeControle::Date,
                        CodeControle::IdentifiantFiscal,
                        CodeControle::Devise,
                        CodeControle::Releve,
                    ]),
                    prop::sample::select(vec![Issue::Reussi, Issue::Echec, Issue::NonApplicable]),
                ),
                0..6,
            ),
            proptest::array::uniform13(0u8..4),
        )
    }

    fn construire_entrees<'a>(
        controles: &'a RapportControles,
        d: &[u8; 13],
        alertes: &'a [AlerteModele],
    ) -> EntreesConfiance<'a> {
        EntreesConfiance {
            controles,
            piece: if d[10] == 0 {
                NaturePieceLue::Releve
            } else {
                NaturePieceLue::Facture
            },
            proposition: &propositions()[if d[11] == 0 {
                2
            } else {
                usize::from(d[6] == 0)
            }],
            lecture: [
                QualiteLecture::Lisible,
                QualiteLecture::Illisible,
                QualiteLecture::Incomplet,
            ][d[0] as usize % 3],
            champ_illisible: d[1] == 0,
            qualite_image: [
                QualiteImage::Basse,
                QualiteImage::Intermediaire,
                QualiteImage::Suffisante,
            ][d[2] as usize % 3],
            comptes_au_plan: d[3] != 0,
            imputation: match d[4] % 4 {
                0 => OrigineImputation::RegleValidee,
                1 => OrigineImputation::Historique {
                    identique_aux_dernieres: true,
                },
                2 => OrigineImputation::Historique {
                    identique_aux_dernieres: false,
                },
                _ => OrigineImputation::Modele,
            },
            tiers_connu: d[5] != 0,
            montant: [
                ControleMontant::Insuffisant,
                ControleMontant::DansLaNorme,
                ControleMontant::Anormal,
                ControleMontant::NonVerifiable,
            ][d[7] as usize % 4],
            coordonnees: [
                ComparaisonCoordonnees::AucuneSurLeDocument,
                ComparaisonCoordonnees::Connues,
                ComparaisonCoordonnees::Differentes,
                ComparaisonCoordonnees::TiersSansCoordonnee,
            ][d[8] as usize % 4],
            immobilisation: d[9] == 0,
            avoir_deduit_du_total: d[12] == 0,
            alertes_modele: alertes,
        }
    }

    proptest! {
        /// Les alertes du modèle ne relèvent jamais le niveau.
        #[test]
        fn alertes_du_modele_n_elevent_jamais(
            (issues, d) in entrees_quelconques(),
            alertes in alertes_possibles(),
        ) {
            let r = rapport(&issues);
            let sans = calculer_confiance(&construire_entrees(&r, &d, &[]));
            let avec = calculer_confiance(&construire_entrees(&r, &d, &alertes));
            prop_assert!(avec.niveau() <= sans.niveau());
        }

        /// « Élevé » implique toutes les conditions de l'ADR 0039 point 6 ; chaque niveau a au
        /// moins une raison.
        #[test]
        fn eleve_implique_toutes_les_conditions(
            (issues, d) in entrees_quelconques(),
            alertes in alertes_possibles(),
        ) {
            let r = rapport(&issues);
            let e = construire_entrees(&r, &d, &alertes);
            let c = calculer_confiance(&e);
            prop_assert!(!c.raisons().is_empty());
            if c.niveau() == Niveau::Eleve {
                prop_assert!(r.permet_la_proposition() && !r.a_une_alerte());
                for requis in e.piece.controles_requis() {
                    prop_assert!(r.a_ete_execute(*requis));
                }
                prop_assert!(e.proposition.ecart_de_change().is_none());
                prop_assert!(e.comptes_au_plan && e.tiers_connu && alertes.is_empty());
                prop_assert_eq!(e.lecture, QualiteLecture::Lisible);
                prop_assert_eq!(e.qualite_image, QualiteImage::Suffisante);
                prop_assert_eq!(e.montant, ControleMontant::DansLaNorme);
                prop_assert!(matches!(
                    e.coordonnees,
                    ComparaisonCoordonnees::AucuneSurLeDocument | ComparaisonCoordonnees::Connues
                ));
                prop_assert!(!e.champ_illisible && !e.proposition.en_devise_etrangere() && !e.immobilisation);
                prop_assert!(!e.avoir_deduit_du_total);
                let confirmee = matches!(
                    e.imputation,
                    OrigineImputation::RegleValidee
                        | OrigineImputation::Historique { identique_aux_dernieres: true }
                );
                prop_assert!(confirmee);
            }
        }

        /// Un rapport auquel il manque un contrôle requis donne toujours « faible », quels que
        /// soient les autres faits (même tous favorables).
        #[test]
        fn rapport_incomplet_donne_toujours_faible(
            (issues, d) in entrees_quelconques(),
            alertes in alertes_possibles(),
        ) {
            let mut e_d = d;
            // Faits tous favorables, sauf la nature de la pièce tirée au hasard.
            e_d[0] = 0; e_d[1] = 1; e_d[2] = 2; e_d[3] = 1; e_d[4] = 0;
            e_d[5] = 1; e_d[6] = 1; e_d[7] = 1; e_d[8] = 1; e_d[9] = 1; e_d[11] = 1;
            let nature = if d[10] == 0 { NaturePieceLue::Releve } else { NaturePieceLue::Facture };
            // Retire du rapport tous les résultats d'un contrôle requis (le premier).
            let retire = nature.controles_requis()[0];
            let incomplet: Vec<_> = issues.into_iter().filter(|(c, _)| *c != retire).collect();
            let r = rapport(&incomplet);
            let c = calculer_confiance(&construire_entrees(&r, &e_d, &alertes));
            prop_assert_eq!(c.niveau(), Niveau::Faible);
            prop_assert!(c.raisons().contains(&Raison::ControlesNonExecutes));
        }

        /// Un contrôle bloquant en échec donne toujours « faible ».
        #[test]
        fn bloquant_en_echec_donne_faible(
            (mut issues, d) in entrees_quelconques(),
            alertes in alertes_possibles(),
        ) {
            issues.push((CodeControle::Arithmetique, Issue::Echec));
            let r = rapport(&issues);
            let c = calculer_confiance(&construire_entrees(&r, &d, &alertes));
            prop_assert_eq!(c.niveau(), Niveau::Faible);
        }

        /// Sans comparables suffisants, ou avec une coordonnée différente ou inconnue : jamais « élevé ».
        #[test]
        fn jamais_eleve_sans_garde_fous(
            (issues, mut d) in entrees_quelconques(),
            alertes in alertes_possibles(),
            cas in 0u8..3,
        ) {
            match cas {
                0 => d[7] = 0,
                1 => d[8] = 2,
                _ => d[8] = 3,
            }
            let r = rapport(&issues);
            let c = calculer_confiance(&construire_entrees(&r, &d, &alertes));
            prop_assert!(c.niveau() != Niveau::Eleve);
        }

        /// Le contrôle de montant décimal concorde avec la même formule évaluée en entiers
        /// 128 bits (pas de flottant), sur des montants entiers.
        #[test]
        fn montant_coherent_avec_les_entiers(
            hist in proptest::collection::vec(1i64..10_000, 10..30),
            x in 1i64..20_000,
        ) {
            let valeurs: Vec<Decimal> = hist.iter().map(|v| Decimal::from(*v)).collect();
            let nb = i128::try_from(hist.len()).unwrap();
            let somme: i128 = hist.iter().map(|v| i128::from(*v)).sum();
            let carres: i128 = hist.iter().map(|v| i128::from(*v) * i128::from(*v)).sum();
            let gauche = (nb * i128::from(x) - somme).pow(2) * (nb - 1);
            let droite = 4 * nb * (nb * carres - somme * somme);
            let attendu = if gauche > droite { ControleMontant::Anormal } else { ControleMontant::DansLaNorme };
            prop_assert_eq!(
                controler_montant(Decimal::from(x), &valeurs, ParametresMontant::DE_DEPART),
                attendu
            );
        }
    }
}
