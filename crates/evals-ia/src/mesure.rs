//! Mesures : chaque métrique est documentée par (numérateur, dénominateur, jeu) (ADR 0043
//! point 2). Aucun flottant : le taux est un `Decimal` en pourcent.
//!
//! **Un rapport d'oracle ou de rejeu d'une cassette d'oracle ne mesure aucun modèle** : ses
//! scores valident la plomberie (générateur, harnais, mesures), pas la qualité de l'IA. Le
//! rapport porte donc le nom du fournisseur mesuré ([`Rapport::fournisseur`]).
//!
//! Les seuils sont ceux de la **spec §22.2** (tableau repris dans `docs/lots/L4.md`,
//! « Évaluations »). Cette PR ne les complète d'aucun chiffre : le protocole statistique des
//! métriques critiques (borne de Clopper-Pearson, B'13) et la comparaison aux tailles de jeu
//! viennent avec la PR 15b ; ici, « atteint » = estimation conforme.

use rust_decimal::Decimal;
use serde::Serialize;

/// Nature du fournisseur mesuré. Un oracle (ou le rejeu d'une cassette d'oracle) ne mesure aucun
/// modèle : seul un modèle réel donne un score qui compte pour les seuils.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NatureFournisseur {
    /// Oracle fictif d'après la vérité terrain, ou rejeu d'une cassette d'oracle (par défaut :
    /// dans le doute, un score ne passe pas pour une mesure de modèle).
    #[default]
    Oracle,
    /// Vrai modèle, en direct ou rejeu d'une cassette enregistrée avec lui.
    ModeleReel,
}

/// Une mesure : `reussis` sur `total`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Mesure {
    /// Numérateur.
    pub reussis: u64,
    /// Dénominateur.
    pub total: u64,
}

impl Mesure {
    /// Ajoute un cas.
    pub fn ajouter(&mut self, reussi: bool) {
        self.total += 1;
        self.reussis += u64::from(reussi);
    }

    /// Cas ratés.
    #[must_use]
    pub const fn echecs(&self) -> u64 {
        self.total - self.reussis
    }

    /// Taux d'échec en pourcent ; `None` sans aucun cas.
    #[must_use]
    pub fn pourcent_echecs(&self) -> Option<Decimal> {
        (self.total > 0).then(|| {
            Decimal::from(self.echecs()) * Decimal::ONE_HUNDRED / Decimal::from(self.total)
        })
    }

    /// Taux en pourcent ; `None` sans aucun cas.
    #[must_use]
    pub fn pourcent(&self) -> Option<Decimal> {
        (self.total > 0)
            .then(|| Decimal::from(self.reussis) * Decimal::ONE_HUNDRED / Decimal::from(self.total))
    }
}

/// Seuil de la spec §22.2 : un minimum (« ≥ ») pour les métriques mesurées ici.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seuil {
    /// Domaine.
    pub domaine: &'static str,
    /// Métrique.
    pub metrique: &'static str,
    /// Seuil minimal en pourcent.
    pub minimum: u32,
}

/// Seuils de la spec §22.2 pour les métriques de la PR 15a.
pub const SEUILS: [Seuil; 5] = [
    Seuil {
        domaine: "Extraction",
        metrique: "Champs corrects",
        minimum: 95,
    },
    Seuil {
        domaine: "Extraction",
        metrique: "Montants corrects",
        minimum: 98,
    },
    Seuil {
        domaine: "Imputation",
        metrique: "Compte correct au tronc",
        minimum: 85,
    },
    Seuil {
        domaine: "Imputation",
        metrique: "Ventilation TVA correcte",
        minimum: 95,
    },
    Seuil {
        domaine: "Imputation",
        metrique: "Journal correct",
        minimum: 95,
    },
];

/// Résultat d'une exécution complète du jeu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rapport {
    /// Fournisseur mesuré : `oracle-fictif`, `rejeu:<fournisseur de la cassette>`, ou l'identifiant
    /// (modèle et version) d'un vrai modèle. Un score d'oracle ne passe pas pour celui d'un modèle.
    pub fournisseur: String,
    /// Nature du fournisseur : décide si le score est une mesure de modèle.
    pub nature: NatureFournisseur,
    /// Documents évalués.
    pub documents: u64,
    /// Documents repliés en traitement manuel (aucune proposition) : comptés **faux** dans les
    /// métriques d'imputation, jamais écartés du dénominateur.
    pub replis_manuels: u64,
    /// Pièces lues **sans imputation** (reçus, relevés, avis de virement, et factures dont seule
    /// l'extraction est mesurée) : `ecritures_proposees + replis_manuels + documents_non_imputes
    /// = documents`.
    pub documents_non_imputes: u64,
    /// Écritures effectivement proposées (une pièce refusée ou repliée n'en donne pas) :
    /// `ecritures_proposees + replis_manuels = documents`. Permet de vérifier qu'une mesure
    /// fausse porte sur une **proposition** (sens inversé) et non sur un refus.
    pub ecritures_proposees: u64,
    /// Type de document trouvé par la classification (avoirs compris, plan « Avoirs » critère 3).
    pub classification: Mesure,
    /// Champs corrects : champs non monétaires (numéro, dates, noms, identifiant, devise, référence
    /// d'origine ; par ligne : désignation, quantité, prix, taux) et nombre de lignes.
    pub champs: Mesure,
    /// Montants corrects : montants de ligne, totaux HT et TTC, TVA par taux.
    pub montants: Mesure,
    /// Compte correct **au tronc** : par ligne vraie, le compte choisi descend du tronc attendu.
    pub compte_tronc: Mesure,
    /// Ventilation de TVA correcte : bases par taux et TVA totale recalculée identiques à la vérité.
    pub tva: Mesure,
    /// Journal correct : par document ; ne compte que le journal **nommé par le modèle** (sans
    /// journal dans sa réponse, la pièce est fausse même si le dossier n'en a qu'un).
    pub journal: Mesure,
    /// Sens débit/crédit correct : la ligne du tiers est du sens de l'écriture type (crédit pour
    /// une facture d'achat, débit pour un avoir d'achat…) et les lignes d'imputation du sens
    /// opposé. Détecte un avoir lu comme une facture. Aucun seuil dans la spec §22.2 : mesure
    /// rapportée seulement (plan « Avoirs », critère 2).
    ///
    /// L'équilibre débit = crédit n'est **pas** mesuré ici : il est garanti par le type
    /// `EcritureEquilibree` (une mesure de 100 % serait une tautologie). La ligne « Équilibre »
    /// du §22.2 (propriété + toutes les écritures du jeu) est celle de la PR 15b.
    pub sens: Mesure,
}

impl Rapport {
    /// Vrai si le fournisseur est un vrai modèle, faux pour l'oracle et le rejeu de ses cassettes.
    #[must_use]
    pub fn mesure_un_modele(&self) -> bool {
        self.nature == NatureFournisseur::ModeleReel
    }

    /// Mesures dans l'ordre de [`SEUILS`].
    #[must_use]
    pub const fn mesures_seuillees(&self) -> [Mesure; 5] {
        [
            self.champs,
            self.montants,
            self.compte_tronc,
            self.tva,
            self.journal,
        ]
    }

    /// Métriques sous leur seuil (estimation) ; une métrique sans cas n'est pas atteinte.
    /// **Sur un oracle, « atteint » ne prouve rien** : voir [`Self::mesure_un_modele`].
    #[must_use]
    pub fn sous_le_seuil(&self) -> Vec<&'static str> {
        SEUILS
            .iter()
            .zip(self.mesures_seuillees())
            .filter(|(s, m)| m.pourcent().is_none_or(|p| p < Decimal::from(s.minimum)))
            .map(|(s, _)| s.metrique)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_taux_est_exact_et_sans_flottant() {
        let mut m = Mesure::default();
        assert_eq!(m.pourcent(), None);
        for ok in [true, true, true, false] {
            m.ajouter(ok);
        }
        assert_eq!(m.pourcent(), Some(Decimal::from(75)));
    }

    #[test]
    fn une_metrique_sans_cas_n_est_pas_atteinte() {
        assert_eq!(Rapport::default().sous_le_seuil().len(), 5);
    }
}
