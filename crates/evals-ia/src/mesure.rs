//! Mesures : chaque métrique est documentée par (numérateur, dénominateur, jeu) (ADR 0043
//! point 2). Aucun flottant : le taux est un `Decimal` en pourcent.
//!
//! Les seuils sont ceux de la **spec §22.2** (tableau repris dans `docs/lots/L4.md`,
//! « Évaluations »). Cette PR ne les complète d'aucun chiffre : le protocole statistique des
//! métriques critiques (borne de Clopper-Pearson, B'13) et la comparaison aux tailles de jeu
//! viennent avec la PR 15b ; ici, « atteint » = estimation conforme.

use rust_decimal::Decimal;
use serde::Serialize;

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
pub const SEUILS: [Seuil; 6] = [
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
    Seuil {
        domaine: "Équilibre",
        metrique: "Écritures équilibrées",
        minimum: 100,
    },
];

/// Résultat d'une exécution complète du jeu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Rapport {
    /// Documents évalués.
    pub documents: u64,
    /// Documents repliés en traitement manuel (aucune proposition) : comptés **faux** dans les
    /// métriques d'imputation, jamais écartés du dénominateur.
    pub replis_manuels: u64,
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
    /// Journal correct : par document.
    pub journal: Mesure,
    /// Écritures équilibrées, parmi les écritures proposées.
    pub equilibre: Mesure,
}

impl Rapport {
    /// Mesures dans l'ordre de [`SEUILS`].
    #[must_use]
    pub const fn mesures_seuillees(&self) -> [Mesure; 6] {
        [
            self.champs,
            self.montants,
            self.compte_tronc,
            self.tva,
            self.journal,
            self.equilibre,
        ]
    }

    /// Métriques sous leur seuil (estimation) ; une métrique sans cas n'est pas atteinte.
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
        assert_eq!(Rapport::default().sous_le_seuil().len(), 6);
    }
}
