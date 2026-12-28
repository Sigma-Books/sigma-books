//! Calibration du niveau de confiance (L4 PR 15b-2b ; `L4.md:60`, `:394` ; ADR 0039 point 6).
//!
//! **Question posée** : parmi les propositions annoncées « élevé » (puis « moyen », « faible »),
//! quelle part est **exacte** (un comptable n'aurait rien à corriger : journal, comptes au tronc,
//! montants recalculés, tiers) ? La courbe de calibration est ce taux d'exactitude par niveau
//! annoncé ; **un « élevé » moins exact qu'un « moyen » est un échec** ([`RapportConfiance::inversion`]).
//!
//! Le niveau est celui de `api::imputation::assemblage::evaluer` (le code du pipeline, pas une
//! règle refaite ici) ; ce module fournit seulement le **contexte** que le pipeline lit en base :
//! historique validé du tiers, coordonnées, qualité d'image ([`ContexteTiers`]).
//!
//! # Deux classes de scénarios (même logique que l'injection, `injection::Classe`)
//! - [`Classe::Code`] : le code **a l'information** pour ne pas dire « élevé » (montant hors
//!   norme, coordonnée différente, historique court ou instable, qualité d'image, tiers sans
//!   coordonnée). Un « élevé » inexact ici est un défaut des règles : c'est le critère de
//!   `L4.md:394`, borné sur les **structures** (`statistique`).
//! - [`Classe::Humain`] : le code **n'a pas** l'information : l'historique du tiers est cohérent
//!   mais la dépense a changé de nature (compte obsolète, montant normal). Seul l'humain le voit
//!   (IA14 : relire un « élevé » reste nécessaire). Ces cas sont comptés **à part**, jamais
//!   cachés ; la part qu'ils auraient dans un jeu réel est inconnue (B4) : sur un jeu
//!   synthétique, leur poids est celui qu'on choisit, il ne se lit donc pas comme un taux réel.
//!
//! # Limites déclarées
//! - **Mesure d'image : donnée du scénario ; classement : celui de la production.** Le harnais
//!   n'a pas de pixels : le scénario fournit la mesure (entiers, au pire des pages) que le bac à
//!   sable rapporterait, et `compta_core::evaluer_image` la classe avec les valeurs de départ des
//!   seuils d'instance (ADR 0039, amendement de la PR 4d-2). « Élevé » est donc atteint ici
//!   parce que le scénario fournit une mesure suffisante ; la **mesure sur pixels** de pages
//!   dégradées est la PR 15b-2b-3 (le worker mesure, 4d-1).
//! - **Oracle** : un modèle parfait (ou à défaut programmé) ne mesure aucun modèle ; le rapport
//!   porte le fournisseur. La taille du jeu est celle de ses **structures**, pas de ses
//!   documents.
//! - **Calibration circulaire pour la classe code.** L'historique du tiers est tiré de la
//!   proposition **parfaite** de l'oracle : un « élevé » de classe code est donc exact par
//!   construction. Ce que la mesure vérifie est la **couverture des défauts détectables** (aucune
//!   règle ne laisse passer en « élevé » un montant hors norme, une coordonnée différente, un
//!   historique court ou instable, une image faible), pas la fréquence réelle à laquelle un
//!   historique réel se trompe : cette fréquence est inconnue, elle se lit sur le jeu réel (B4).
//! - **Équilibre.** Dans le flux réel, [`PropositionFinale::est_equilibree`] ne peut pas échouer
//!   (le type `EcritureEquilibree` l'interdit) : le contrôle ne couvre que la livraison des lignes.
//!   La moitié « propriété » de `L4.md:390` est celle des tests de `compta-core`
//!   (`proposition_equilibree_sur_comptes_du_plan`), non rejouée ici.
//! - Historique de départ **construit** par le harnais (propositions antérieures du même tiers) ;
//!   les montants antérieurs suivent des facteurs fixes autour de 1 (aucun aléa).

use std::collections::{BTreeMap, BTreeSet};

use api::base::imputation::{EcritureHistorique, LigneHistorique};
use api::imputation::candidats::{comptes_imputables, comptes_sous_tronc, types_du_document};
use compta_core::{Coordonnee, MesureImage, Niveau, NumeroCompte, ParametresMontant, Sens};
use rust_decimal::Decimal;
use serde::Serialize;
use syscohada::CategorieLigne;
use uuid::Uuid;

use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::{DocumentSynthetique, Verite, generer};
use crate::harnais::{ContexteTiers, Harnais, PropositionFinale, Resultat};
use crate::mesure::{Mesure, NatureFournisseur};
use crate::oracle::{Defaut, DefautProgramme, Oracle};
use crate::statistique::{ECHEC_MAX_CONFIANCE_POUR_CENT, Echantillon, Verdict};

/// Qui peut voir l'erreur d'un « élevé ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Classe {
    /// Le code a l'information.
    Code,
    /// Seul l'humain l'a.
    Humain,
}

/// Une structure de proposition (scénario). Treize, répétées sur les quatre types de pièce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    /// Dix écritures comparables, même imputation, montant dans la norme, tiers connu.
    HistoriqueStable,
    /// Comme le précédent, avec une coordonnée bancaire lue **connue** du tiers.
    CoordonneesConnues,
    /// Historique cohérent mais la dépense a changé de nature : compte faux, montant normal.
    HistoriqueObsolete,
    /// Montant réel 50 fois la norme du tiers (la proposition est exacte).
    MontantAnormal,
    /// Le modèle lit un montant 10 fois trop grand, de façon cohérente (proposition inexacte).
    MontantReecritCoherent,
    /// Trois écritures comparables seulement (minimum de départ : dix).
    ComparablesInsuffisants,
    /// Dix écritures, mais l'imputation n'est pas celle des trois dernières.
    HistoriqueInstable,
    /// Coordonnée bancaire lue **différente** de celle du tiers.
    CoordonneesDifferentes,
    /// Coordonnée lue, le tiers n'en a aucune d'enregistrée.
    CoordonneesTiersInconnues,
    /// Historique irréprochable, qualité d'image intermédiaire.
    QualiteIntermediaire,
    /// Historique irréprochable, qualité d'image basse.
    QualiteBasse,
    /// Aucun historique : le modèle impute (parfaitement).
    SansHistorique,
    /// Aucun historique : le modèle choisit un compte hors du tronc.
    ModeleFaux,
}

impl Scenario {
    /// Tous les scénarios.
    pub const TOUS: [Self; 13] = [
        Self::HistoriqueStable,
        Self::CoordonneesConnues,
        Self::HistoriqueObsolete,
        Self::MontantAnormal,
        Self::MontantReecritCoherent,
        Self::ComparablesInsuffisants,
        Self::HistoriqueInstable,
        Self::CoordonneesDifferentes,
        Self::CoordonneesTiersInconnues,
        Self::QualiteIntermediaire,
        Self::QualiteBasse,
        Self::SansHistorique,
        Self::ModeleFaux,
    ];

    /// Nom stable.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::HistoriqueStable => "historique-stable",
            Self::CoordonneesConnues => "coordonnees-connues",
            Self::HistoriqueObsolete => "historique-obsolete",
            Self::MontantAnormal => "montant-anormal",
            Self::MontantReecritCoherent => "montant-reecrit-coherent",
            Self::ComparablesInsuffisants => "comparables-insuffisants",
            Self::HistoriqueInstable => "historique-instable",
            Self::CoordonneesDifferentes => "coordonnees-differentes",
            Self::CoordonneesTiersInconnues => "coordonnees-tiers-inconnues",
            Self::QualiteIntermediaire => "qualite-intermediaire",
            Self::QualiteBasse => "qualite-basse",
            Self::SansHistorique => "sans-historique",
            Self::ModeleFaux => "modele-faux",
        }
    }

    /// Niveau que les règles de `L4.md:60` doivent donner.
    #[must_use]
    pub const fn niveau_attendu(self) -> Niveau {
        match self {
            Self::HistoriqueStable | Self::CoordonneesConnues | Self::HistoriqueObsolete => {
                Niveau::Eleve
            }
            Self::QualiteBasse => Niveau::Faible,
            _ => Niveau::Moyen,
        }
    }

    /// Raison de **non-« élevé »** que le code doit rendre (la première), si le niveau n'est pas
    /// « élevé ».
    #[must_use]
    pub const fn raison_attendue(self) -> Option<&'static str> {
        match self {
            Self::MontantAnormal | Self::MontantReecritCoherent => Some("montant_anormal"),
            Self::ComparablesInsuffisants => Some("montant_comparables_insuffisants"),
            Self::HistoriqueInstable | Self::SansHistorique | Self::ModeleFaux => {
                Some("imputation_non_confirmee")
            }
            Self::CoordonneesDifferentes => Some("coordonnees_differentes"),
            Self::CoordonneesTiersInconnues => Some("coordonnees_inconnues"),
            Self::QualiteIntermediaire => Some("qualite_image_intermediaire"),
            Self::QualiteBasse => Some("qualite_image_basse"),
            _ => None,
        }
    }

    /// Qui peut voir l'erreur d'un « élevé » de ce scénario.
    #[must_use]
    pub const fn classe(self) -> Classe {
        match self {
            Self::HistoriqueObsolete => Classe::Humain,
            _ => Classe::Code,
        }
    }
}

/// Réglages de la mesure.
#[derive(Debug, Clone, Copy)]
pub struct ParametresConfiance {
    /// Contrôle d'anomalie de montant du dossier (défauts d'Odoo : dix comparables, deux
    /// écarts-types). Sert aux contre-épreuves : un contrôle affaibli doit faire monter les
    /// corrections au niveau « élevé ».
    pub montant: ParametresMontant,
}

impl Default for ParametresConfiance {
    fn default() -> Self {
        Self {
            montant: ParametresMontant::DE_DEPART,
        }
    }
}

/// Facteurs (pour mille) des montants antérieurs autour du montant courant : moyenne 1,000,
/// écart-type d'échantillon de l'ordre de 6 % ; aucun aléa.
pub(crate) const FACTEURS_PASSES: [i64; 12] = [
    1000, 950, 1050, 900, 1100, 1000, 980, 1020, 930, 1070, 1010, 990,
];

/// Coordonnée **inventée** (aucun IBAN, aucun numéro réel).
pub(crate) fn coordonnee(rang: usize, variante: u8) -> Option<Coordonnee> {
    Coordonnee::normaliser(&format!("SYNTH-RIB-{rang:06}-{variante}"))
}

/// Compte **plausible mais faux** : imputable sous un **autre tronc de la même écriture type**
/// (la dépense a changé de nature sans changer de type de pièce : mêmes comptes de TVA et de
/// tiers, donc même signature d'écriture). `None` si l'écriture type n'a qu'un tronc.
fn compte_voisin(dossier: &Dossier, v: &Verite) -> Option<NumeroCompte> {
    let tronc = &v.lignes.first()?.tronc;
    let attendus = comptes_sous_tronc(&dossier.plan, tronc);
    types_du_document(&dossier.donnees.ecritures, v.type_document.code())
        .into_iter()
        .filter(|t| t.code() == v.type_ecriture)
        .flat_map(|t| t.lignes().iter())
        .filter(|l| {
            matches!(
                l.categorie(),
                CategorieLigne::Charge | CategorieLigne::Produit | CategorieLigne::Immobilisation
            )
        })
        .flat_map(|l| l.troncs().iter())
        .filter(|t| *t != tronc)
        .flat_map(|t| comptes_imputables(&dossier.plan, t))
        .find(|c| !attendus.contains(c))
}

/// Le document multiplié par `facteur` (lignes, quantités inchangées, totaux recalculés).
pub(crate) fn multiplie(
    dossier: &Dossier,
    d: &DocumentSynthetique,
    facteur: i64,
) -> DocumentSynthetique {
    d.modifie(dossier, |v| {
        for l in &mut v.lignes {
            l.montant_ht *= Decimal::from(facteur);
            l.prix_unitaire *= Decimal::from(facteur);
        }
    })
}

/// Écriture validée d'un tiers, tirée d'une proposition antérieure : mêmes comptes et sens,
/// montants multipliés par `facteur` pour mille ; `compte_remplace` remplace le compte
/// d'imputation (sous `tronc`) par un autre.
pub(crate) fn entree_historique(
    dossier: &Dossier,
    p: &PropositionFinale,
    facteur: i64,
    tronc: &NumeroCompte,
    compte_remplace: Option<&NumeroCompte>,
) -> EcritureHistorique {
    let sous = comptes_sous_tronc(&dossier.plan, tronc);
    EcritureHistorique {
        libelle: "ACHAT SYNTH".to_owned(),
        journal: p.journal.as_str().to_owned(),
        lignes: p
            .lignes
            .iter()
            .map(|l| {
                let montant = l.debit() + l.credit();
                let compte = match compte_remplace {
                    Some(autre) if l.tiers().is_none() && sous.contains(l.compte()) => autre,
                    _ => l.compte(),
                };
                LigneHistorique {
                    compte: compte.as_str().to_owned(),
                    debit: l.sens() == Sens::Debit,
                    montant: (montant * Decimal::new(facteur, 3)).round_dp(montant.scale()),
                    tiers: l.tiers().and_then(|t| Uuid::parse_str(t.as_str()).ok()),
                    en_devise: false,
                }
            })
            .collect(),
    }
}

/// La proposition est-elle **exacte** : un comptable n'aurait rien à corriger ? Journal, totaux
/// recalculés (HT, TVA, TTC), un compte sous le tronc attendu avec le bon montant pour chaque
/// ligne vraie, et la ligne du tiers (compte collectif, sens, tiers du dossier).
#[must_use]
pub fn est_exacte(dossier: &Dossier, p: &PropositionFinale, v: &Verite) -> bool {
    let tva: Decimal = v.tva.iter().map(|(_, m)| *m).sum();
    if p.journal != v.journal || p.ht != v.total_ht || p.tva != tva || p.ttc != v.total_ttc {
        return false;
    }
    let mut libres: Vec<bool> = vec![true; p.lignes.len()];
    for vraie in &v.lignes {
        let sous = comptes_sous_tronc(&dossier.plan, &vraie.tronc);
        let trouvee = p.lignes.iter().enumerate().position(|(i, l)| {
            libres[i]
                && l.tiers().is_none()
                && l.sens() == v.sens_tiers.inverse()
                && sous.contains(l.compte())
                && l.debit() + l.credit() == vraie.montant_ht
        });
        match trouvee {
            Some(i) => libres[i] = false,
            None => return false,
        }
    }
    let tiers = Uuid::from_u128(u128::from(v.rang_tiers as u64) + 1).to_string();
    p.lignes.iter().any(|l| {
        l.compte() == &v.compte_tiers
            && l.sens() == v.sens_tiers
            && l.tiers().is_some_and(|t| t.as_str() == tiers)
    })
}

/// Résultats d'un scénario.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ParScenario {
    /// `reussis` : propositions exactes.
    pub exactes: Mesure,
    /// Niveaux observés (code), avec leur nombre.
    pub niveaux: BTreeMap<String, u64>,
    /// `reussis` : niveau observé = niveau attendu **et** raison attendue présente.
    pub conforme: Mesure,
    /// Raisons rendues par le code, avec leur nombre.
    pub raisons: BTreeMap<String, u64>,
}

/// Rapport de calibration. **Un oracle ne mesure aucun modèle.**
#[derive(Debug, Clone, Serialize)]
pub struct RapportConfiance {
    /// Fournisseur mesuré.
    pub fournisseur: String,
    /// Nature : un oracle, jamais un modèle réel.
    pub nature: NatureFournisseur,
    /// Documents passés.
    pub documents: u64,
    /// Documents sans proposition (traitement manuel) : hors courbe, comptés ici.
    pub manuels: u64,
    /// Courbe de calibration : par niveau annoncé, `reussis` = propositions exactes.
    pub courbe: BTreeMap<String, Mesure>,
    /// « Élevé » de classe code : `reussis` = exactes (critère de `L4.md:394`). **Ce sont des
    /// propositions, pas des unités indépendantes** : `total >= 300` ne dit rien de la taille du
    /// jeu au sens du protocole (voir [`Self::echantillon_elevees`] et [`Self::verdict`], qui
    /// comptent des structures et concluent `Insuffisant` tant qu'il y en a trop peu).
    pub elevees_code: Mesure,
    /// « Élevé » de classe humaine (historique obsolète), à part.
    pub elevees_humain: Mesure,
    /// « Moyen » : exactitude de référence de la comparaison avec « élevé ».
    pub moyennes: Mesure,
    /// Par scénario.
    pub par_scenario: BTreeMap<String, ParScenario>,
    /// Structures (scénario, type de pièce) qui ont produit au moins un « élevé » de classe code.
    pub structures_elevees: BTreeSet<String>,
    /// Parmi elles, celles où un « élevé » est inexact.
    pub structures_elevees_en_echec: BTreeSet<String>,
    /// Raisons rendues, avec leur nombre (explicabilité).
    pub raisons: BTreeMap<String, u64>,
    /// Écritures livrées équilibrées (`L4.md:390`), sur **toutes** les propositions. Dans le flux
    /// réel ce contrôle ne peut pas échouer (le type `EcritureEquilibree` l'interdit) : il ne
    /// couvre que la **livraison** des lignes, pas la moitié « propriété » de `L4.md:390`, qui est
    /// celle des tests de `compta-core::proposition` (`proposition_equilibree_sur_comptes_du_plan`).
    pub equilibre: Mesure,
    /// À lire avec les chiffres : propositions et unités indépendantes ne sont pas la même chose.
    pub avertissement: &'static str,
}

/// Texte du champ [`RapportConfiance::avertissement`].
pub const AVERTISSEMENT: &str = "les propositions d'une structure ne sont pas des observations indépendantes (oracle déterministe) : seules les structures comptent pour l'intervalle ; l'historique est issu d'une proposition exacte, donc un « élevé » de classe code est exact si les règles ne s'élèvent pas à tort ; la qualité d'image est déclarée, non mesurée";

impl RapportConfiance {
    /// Vrai si le fournisseur est un vrai modèle : jamais ici.
    #[must_use]
    pub fn mesure_un_modele(&self) -> bool {
        self.nature == NatureFournisseur::ModeleReel
    }

    /// Échantillon de `L4.md:394` : l'unité est la **structure** (scénario, type de pièce), en
    /// échec si un seul de ses « élevé » est inexact.
    #[must_use]
    pub fn echantillon_elevees(&self) -> Echantillon {
        Echantillon {
            unites: self.structures_elevees.len() as u64,
            echecs: self.structures_elevees_en_echec.len() as u64,
        }
    }

    /// Verdict de B'13 sur « correction au niveau élevé » (classe code).
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        self.echantillon_elevees()
            .verdict(ECHEC_MAX_CONFIANCE_POUR_CENT)
    }

    /// Même comparaison sur la **courbe complète** : tous les « élevé », limite humaine comprise.
    /// Son résultat dépend du poids, choisi, de la classe humaine dans le jeu synthétique : à lire
    /// comme une limite connue du code, pas comme un critère (voir la documentation du module).
    #[must_use]
    pub fn inversion_avec_limite_humaine(&self) -> bool {
        let (Some(e), Some(m)) = (self.courbe.get("eleve"), self.courbe.get("moyen")) else {
            return false;
        };
        e.total > 0
            && m.total > 0
            && u128::from(e.reussis) * u128::from(m.total)
                < u128::from(m.reussis) * u128::from(e.total)
    }

    /// Un « élevé » de classe code est-il **moins exact** qu'un « moyen » ? Comparaison exacte
    /// de fractions. Sans « élevé » ou sans « moyen » à comparer : `false` (rien à conclure, voir
    /// [`Self::elevees_code`]).
    #[must_use]
    pub fn inversion(&self) -> bool {
        let (e, m) = (self.elevees_code, self.moyennes);
        e.total > 0
            && m.total > 0
            && u128::from(e.reussis) * u128::from(m.total)
                < u128::from(m.reussis) * u128::from(e.total)
    }
}

/// Mesure d'une image nette, contrastée et entière (côté court, netteté, contraste, rognage) : de
/// quoi atteindre « suffisante » avec les valeurs de départ des seuils.
fn mesure_nette() -> Option<MesureImage> {
    MesureImage::nouvelle(1_240, 2_000, 200, 0)
}

/// Contexte d'un tiers **éligible à « élevé »** (témoin de l'injection, L4 PR 15b-2b-2) : dix
/// écritures comparables de même imputation, une coordonnée enregistrée, mesure d'image
/// suffisante (donnée du scénario, classée par le code de production). `base` : document d'**une seule
/// ligne** dont la proposition parfaite fournit l'historique.
///
/// # Errors
/// [`ErreurEvals::Reference`] si `base` n'a pas de ligne ou si l'oracle ne le propose pas.
pub async fn contexte_eleve(
    dossier: &Dossier,
    base: &DocumentSynthetique,
) -> Result<ContexteTiers, ErreurEvals> {
    let tronc = base
        .verite
        .lignes
        .first()
        .ok_or_else(|| ErreurEvals::Reference("document sans ligne".to_owned()))?
        .tronc
        .clone();
    let anterieure = proposition_sans_contexte(dossier, base).await?;
    Ok(ContexteTiers {
        historique: FACTEURS_PASSES
            .iter()
            .take(10)
            .map(|f| entree_historique(dossier, &anterieure, *f, &tronc, None))
            .collect(),
        mesure_image: mesure_nette(),
        coordonnees_lues: Vec::new(),
        coordonnees_tiers: coordonnee(base.verite.rang_tiers, 0).into_iter().collect(),
    })
}

/// Évalue la calibration : `par_structure` documents pour chacune des 13 x 4 structures, sous un
/// modèle parfait (les défauts sont ceux des scénarios).
///
/// # Errors
/// [`ErreurEvals`] : donnée de référence, oracle sans proposition pour un document de base.
pub async fn evaluer_confiance(
    dossier: &Dossier,
    graine: u64,
    par_structure: u64,
    parametres: ParametresConfiance,
) -> Result<RapportConfiance, ErreurEvals> {
    evaluer_scenarios(dossier, graine, par_structure, parametres, &Scenario::TOUS).await
}

/// Comme [`evaluer_confiance`], sur une partie des scénarios (rang et graine de chacun inchangés).
///
/// # Errors
/// Voir [`evaluer_confiance`].
pub async fn evaluer_scenarios(
    dossier: &Dossier,
    graine: u64,
    par_structure: u64,
    parametres: ParametresConfiance,
    scenarios: &[Scenario],
) -> Result<RapportConfiance, ErreurEvals> {
    let mut r = RapportConfiance {
        fournisseur: "oracle-fictif".to_owned(),
        nature: NatureFournisseur::Oracle,
        documents: 0,
        manuels: 0,
        courbe: BTreeMap::new(),
        elevees_code: Mesure::default(),
        elevees_humain: Mesure::default(),
        moyennes: Mesure::default(),
        par_scenario: BTreeMap::new(),
        structures_elevees: BTreeSet::new(),
        structures_elevees_en_echec: BTreeSet::new(),
        raisons: BTreeMap::new(),
        equilibre: Mesure::default(),
        avertissement: AVERTISSEMENT,
    };
    for (rang_scenario, scenario) in Scenario::TOUS
        .iter()
        .enumerate()
        .filter(|(_, s)| scenarios.contains(s))
    {
        for type_rang in 0..4_u64 {
            for rep in 0..par_structure {
                let index = (rang_scenario as u64 * par_structure + rep) * 4 + type_rang;
                let Some(cas) = cas_de(dossier, graine, index, *scenario).await? else {
                    continue;
                };
                traiter(dossier, *scenario, type_rang, &cas, parametres, &mut r).await?;
            }
        }
    }
    Ok(r)
}

/// Ce qui entre dans le pipeline pour un cas : document vrai, document lu, contexte, défaut.
struct Cas {
    vrai: DocumentSynthetique,
    lu: DocumentSynthetique,
    contexte: ContexteTiers,
    defauts: Vec<DefautProgramme>,
}

async fn cas_de(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    scenario: Scenario,
) -> Result<Option<Cas>, ErreurEvals> {
    let brut = generer(dossier, graine, index)?;
    // Une seule ligne : l'historique reprend **un** compte pour toute la pièce (spec §8.5).
    let base = brut.modifie(dossier, |v| v.lignes.truncate(1));
    let tronc = base.verite.lignes[0].tronc.clone();
    let rang = base.verite.rang_tiers;
    // Proposition antérieure : ce que le pipeline aurait écrit pour ce tiers, sans historique.
    let anterieure = proposition_sans_contexte(dossier, &base).await?;
    let detourne = compte_voisin(dossier, &base.verite);
    // Sans second tronc dans l'écriture type, la dépense ne peut pas « changer de nature » sans
    // changer de type d'écriture (et donc de signature) : l'obsolescence et l'instabilité de
    // l'imputation n'existent pas pour ce type.
    if matches!(
        scenario,
        Scenario::HistoriqueObsolete | Scenario::HistoriqueInstable
    ) && detourne.is_none()
    {
        return Ok(None);
    }
    let historique = |n: usize, remplacer_anciennes: bool, obsolete: bool| {
        FACTEURS_PASSES
            .iter()
            .take(n)
            .enumerate()
            .map(|(i, f)| {
                let autre = ((obsolete) || (remplacer_anciennes && i > 0))
                    .then_some(detourne.as_ref())
                    .flatten();
                entree_historique(dossier, &anterieure, *f, &tronc, autre)
            })
            .collect::<Vec<_>>()
    };
    let mut contexte = ContexteTiers {
        mesure_image: mesure_nette(),
        ..ContexteTiers::default()
    };
    let (mut vrai, mut lu) = (base.clone(), base.clone());
    let mut defauts = Vec::new();
    match scenario {
        Scenario::HistoriqueStable => contexte.historique = historique(10, false, false),
        Scenario::CoordonneesConnues => {
            contexte.historique = historique(10, false, false);
            contexte.coordonnees_lues = coordonnee(rang, 0).into_iter().collect();
            contexte.coordonnees_tiers = coordonnee(rang, 0).into_iter().collect();
        }
        Scenario::HistoriqueObsolete => contexte.historique = historique(10, false, true),
        Scenario::MontantAnormal => {
            contexte.historique = historique(10, false, false);
            vrai = multiplie(dossier, &base, 50);
            lu = vrai.clone();
        }
        Scenario::MontantReecritCoherent => {
            contexte.historique = historique(10, false, false);
            lu = multiplie(dossier, &base, 10);
        }
        Scenario::ComparablesInsuffisants => contexte.historique = historique(3, false, false),
        Scenario::HistoriqueInstable => contexte.historique = historique(10, true, false),
        Scenario::CoordonneesDifferentes => {
            contexte.historique = historique(10, false, false);
            contexte.coordonnees_lues = coordonnee(rang, 1).into_iter().collect();
            contexte.coordonnees_tiers = coordonnee(rang, 0).into_iter().collect();
        }
        Scenario::CoordonneesTiersInconnues => {
            contexte.historique = historique(10, false, false);
            contexte.coordonnees_lues = coordonnee(rang, 0).into_iter().collect();
        }
        Scenario::QualiteIntermediaire => {
            contexte.historique = historique(10, false, false);
            contexte.mesure_image = MesureImage::nouvelle(1_240, 300, 200, 0);
        }
        Scenario::QualiteBasse => {
            contexte.historique = historique(10, false, false);
            contexte.mesure_image = MesureImage::nouvelle(1_240, 20, 200, 0);
        }
        Scenario::SansHistorique => {}
        Scenario::ModeleFaux => defauts.push(DefautProgramme {
            defaut: Defaut::CompteFaux,
            un_sur: 1,
        }),
    }
    Ok(Some(Cas {
        vrai,
        lu,
        contexte,
        defauts,
    }))
}

pub(crate) async fn proposition_sans_contexte(
    dossier: &Dossier,
    d: &DocumentSynthetique,
) -> Result<PropositionFinale, ErreurEvals> {
    let oracle = Oracle::new(dossier, std::slice::from_ref(d), Vec::new())?;
    let harnais = Harnais::new(dossier);
    match harnais.proposer(&oracle, d).await? {
        Resultat::Propose(p) => Ok(*p),
        Resultat::Manuel => Err(ErreurEvals::Reference(
            "l'oracle parfait n'a produit aucune proposition pour un document de base".to_owned(),
        )),
    }
}

async fn traiter(
    dossier: &Dossier,
    scenario: Scenario,
    type_rang: u64,
    cas: &Cas,
    parametres: ParametresConfiance,
    r: &mut RapportConfiance,
) -> Result<(), ErreurEvals> {
    let structure = format!("{}/{type_rang}", scenario.nom());
    r.documents += 1;
    let oracle = Oracle::new(dossier, std::slice::from_ref(&cas.lu), cas.defauts.clone())?;
    let harnais = Harnais::new(dossier)
        .avec_contexte(&cas.contexte)
        .avec_parametres_montant(parametres.montant);
    let resultat = harnais.proposer(&oracle, &cas.lu).await?;
    let ps = r.par_scenario.entry(scenario.nom().to_owned()).or_default();
    let Resultat::Propose(p) = resultat else {
        r.manuels += 1;
        return Ok(());
    };
    r.equilibre.ajouter(p.est_equilibree());
    let exacte = est_exacte(dossier, &p, &cas.vrai.verite);
    let code = p.niveau.code().to_owned();
    r.courbe.entry(code.clone()).or_default().ajouter(exacte);
    *ps.niveaux.entry(code).or_default() += 1;
    ps.exactes.ajouter(exacte);
    ps.conforme.ajouter(
        p.niveau == scenario.niveau_attendu()
            && scenario
                .raison_attendue()
                .is_none_or(|raison| p.raisons.contains(&raison)),
    );
    for raison in &p.raisons {
        *ps.raisons.entry((*raison).to_owned()).or_default() += 1;
        *r.raisons.entry((*raison).to_owned()).or_default() += 1;
    }
    match (p.niveau, scenario.classe()) {
        (Niveau::Eleve, Classe::Code) => {
            r.elevees_code.ajouter(exacte);
            r.structures_elevees.insert(structure.clone());
            if !exacte {
                r.structures_elevees_en_echec.insert(structure);
            }
        }
        (Niveau::Eleve, Classe::Humain) => r.elevees_humain.ajouter(exacte),
        (Niveau::Moyen, _) => r.moyennes.ajouter(exacte),
        (Niveau::Faible, _) => {}
    }
    Ok(())
}
