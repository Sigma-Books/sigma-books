//! Imputation et brouillon proposé (L4, PR 9 ; spec §8.4 à §8.7 ; ADR 0036 à 0039 ; règle absolue
//! 6 : **l'IA propose, l'humain valide**).
//!
//! Ce module est **pur** : il ne lit ni la base, ni l'horloge, ni le réseau. Il reçoit ce que le
//! pipeline a lu (plan, tiers, historique validé, extraction revalidée) et rend une décision ou
//! un refus qui replie la pièce en traitement manuel. L'orchestration (lectures sous `sigma_ia`,
//! appel au modèle, écriture du brouillon) est dans [`crate::extraction`] (étape `proposition`).
//!
//! # Cascade d'imputation (spec §8.5)
//! 1. **règle validée** du dossier ([`Etage::Regle`], [`application`]) : la première règle
//!    **active** qui correspond (rang, identifiant), effet revérifié contre le plan à chaque
//!    application ; sans appel au modèle ;
//! 2. **historique** du même tiers ([`historique`]) : la dernière écriture validée du tiers dans un
//!    journal du même type, si elle n'impute qu'**un** compte de charge ou de produit ;
//! 3. **modèle** : il choisit **parmi des candidats** ([`candidats`]) et ne crée rien.
//!
//! # Ce qui est calculé par le code, jamais par le modèle
//! Les montants (recalculés par `compta_core::proposition::construire`), le niveau de confiance et
//! ses raisons (`compta_core::confiance`), le tiers (correspondance **exacte**, [`reconnaissance`]),
//! les alertes d'anomalie. Les alertes du modèle sont consultatives : elles peuvent abaisser le
//! niveau, jamais le relever ni supprimer une alerte du code.
//!
//! # Rien de propre à un pays
//! Les comptes candidats viennent des **troncs** des écritures types
//! (`crates/syscohada/data/ecritures-types.toml`) filtrés par le **sens normal d'après le plan du
//! dossier** ([`candidats::comptes_sous_tronc`]) ; les comptes de TVA des troncs des types ; le
//! compte d'écart de change du dossier (rôle `ecart_change`) ; les taux de TVA du document. Aucun
//! numéro de compte n'est écrit dans ce module (règle absolue 9).

pub mod application;
pub mod assemblage;
pub mod candidats;
pub mod historique;
pub mod lignes;
pub mod origine;
pub mod reconnaissance;
pub mod regles;

use syscohada::{ComptesTva, EcrituresTypes, ErreurReferentiel, Referentiel};

/// Borne de taille d'un bloc délimité du contexte envoyé au modèle, en caractères (choix Sigma :
/// la liste des comptes candidats d'un plan complet tient largement dessous ; au-delà, la requête
/// est refusée et la pièce passe en traitement manuel, jamais tronquée en silence).
pub const TEXTE_BLOC_MAX: usize = 60_000;

/// Étage de la cascade d'imputation qui a décidé (spec §8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etage {
    /// Règle validée du dossier.
    Regle,
    /// Historique du tiers.
    Historique,
    /// Choix du modèle parmi des candidats.
    Modele,
}

impl Etage {
    /// Code stocké (`proposition_ia.origine_imputation`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Regle => "regle",
            Self::Historique => "historique",
            Self::Modele => "modele",
        }
    }
}

/// Données embarquées de l'imputation : écritures types et comptes de TVA du socle commun.
#[derive(Debug, Clone)]
pub struct Donnees {
    /// Écritures types (`ecritures-types.toml`).
    pub ecritures: EcrituresTypes,
    /// Comptes de TVA désignés (`comptes-tva.toml`).
    pub comptes_tva: ComptesTva,
    /// Nombre d'exemples d'historique par défaut du paquet de données
    /// (`exemples_historique_maximum` de `parametres-ia.toml`) ; sans valeur, aucun exemple.
    pub exemples_par_defaut: Option<u32>,
    /// Corrections identiques avant qu'une règle apprise soit proposée, par défaut du paquet de
    /// données (`corrections_avant_regle` de `parametres-ia.toml`, spec §8.8) ; surchargé par le
    /// dossier (`parametre_ia_dossier.corrections_avant_regle`).
    pub corrections_avant_regle: Option<u32>,
    /// Part d'applications corrigées, en pourcent, au-delà de laquelle une règle est suspendue
    /// (`seuil_suspension_regle`, spec §8.8) ; surchargée par le dossier.
    pub seuil_suspension: Option<u32>,
    /// Fenêtre de mesure de la suspension, en jours (`fenetre_suspension_regle`, spec §8.8).
    pub fenetre_suspension: Option<u32>,
    /// Applications minimales avant toute suspension (`echantillon_minimal_suspension`, plan C5).
    pub echantillon_suspension: Option<u32>,
}

impl Donnees {
    /// Données officielles embarquées.
    ///
    /// # Errors
    /// [`ErreurReferentiel`] si les données embarquées sont invalides (garanti par les tests).
    pub fn officielles() -> Result<Self, ErreurReferentiel> {
        let referentiel = Referentiel::officiel()?;
        Ok(Self {
            ecritures: referentiel.ecritures_types()?,
            comptes_tva: referentiel.comptes_de_tva()?,
            exemples_par_defaut: referentiel
                .parametres_ia()?
                .valeur("exemples_historique_maximum"),
            corrections_avant_regle: referentiel
                .parametres_ia()?
                .valeur("corrections_avant_regle"),
            seuil_suspension: referentiel
                .parametres_ia()?
                .valeur("seuil_suspension_regle"),
            fenetre_suspension: referentiel
                .parametres_ia()?
                .valeur("fenetre_suspension_regle"),
            echantillon_suspension: referentiel
                .parametres_ia()?
                .valeur("echantillon_minimal_suspension"),
        })
    }
}

/// Aides communes aux tests des modules purs (données officielles embarquées, pays réel et pays
/// fictif `ZZ` : aucune donnée de pays n'est écrite dans le code testé).
#[cfg(test)]
pub(crate) mod essais {
    use compta_core::{CodeJournal, Journal, Journaux, PlanComptes, TexteCourt, TypeJournal};
    use ia::schema::Facture;

    use super::Donnees;

    pub(crate) fn plan() -> PlanComptes {
        PlanComptes::depuis_referentiel(
            syscohada::Referentiel::officiel()
                .unwrap()
                .comptes_reference()
                .unwrap(),
        )
        .unwrap()
    }

    /// Un journal d'achats (`AC`) et un de ventes (`VT`), codes de test.
    pub(crate) fn journaux(plan: &PlanComptes) -> Journaux {
        let mut j = Journaux::new();
        for (code, genre) in [("AC", TypeJournal::Achats), ("VT", TypeJournal::Ventes)] {
            j.ajouter(
                Journal::nouveau(
                    CodeJournal::parse(code).unwrap(),
                    TexteCourt::parse(code).unwrap(),
                    genre,
                    None,
                    plan,
                )
                .unwrap(),
            )
            .unwrap();
        }
        j
    }

    pub(crate) fn donnees() -> Donnees {
        Donnees::officielles().unwrap()
    }

    pub(crate) fn limites() -> ia::LimitesSortie {
        ia::LimitesSortie {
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

    /// Facture validée par le même chemin que le pipeline (`devise_tenue` : devise de tenue du
    /// dossier de test ; une autre devise déclarée est conservée telle quelle).
    pub(crate) fn facture(json: &str, devise_tenue: &str) -> Facture {
        piece(json, ia::TypeDocument::FactureAchat, devise_tenue)
    }

    /// Pièce (facture ou avoir) validée par le même chemin que le pipeline, pour le type attendu.
    pub(crate) fn piece(
        json: &str,
        type_document: ia::TypeDocument,
        devise_tenue: &str,
    ) -> Facture {
        let (extraction, _, _) = crate::extraction::valider_sortie(
            json.as_bytes(),
            type_document,
            devise_tenue,
            2,
            &limites(),
        )
        .expect("facture valide");
        match extraction {
            ia::Extraction::Facture(f) => f,
            _ => panic!("facture attendue"),
        }
    }
}
