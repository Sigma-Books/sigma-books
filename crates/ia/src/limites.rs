//! Bornes de validation d'une sortie du modèle, **reçues de l'appelant** (réglages d'instance).
//!
//! Aucune valeur par défaut : `api` les lit de la configuration (ADR 0038 point 2), aucune n'est
//! propre à un pays. Seuls des **plafonds structurels** (choix Sigma) empêchent de les
//! desserrer au point de ruiner la défense : une borne nulle ou au-dessus du plafond est refusée.

use crate::erreur::ErreurSortie;

/// Plafond structurel de la taille d'une sortie : 8 Mio.
pub const TAILLE_PLAFOND: usize = 8 << 20;
/// Plafond structurel de la profondeur d'imbrication (la limite de récursion de `serde_json`
/// est 128).
pub const PROFONDEUR_PLAFOND: usize = 64;
/// Plafond structurel d'une liste.
pub const LISTE_PLAFOND: usize = 100_000;
/// Plafond structurel d'un texte court, en caractères.
pub const TEXTE_PLAFOND: usize = 10_000;

/// Bornes d'une sortie du modèle. Toutes doivent être **non nulles** et sous leur plafond
/// ([`LimitesSortie::controler`], appelé par chaque validateur).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitesSortie {
    /// Taille maximale de la sortie, en octets (contrôlée **avant** l'analyse).
    pub taille_max_octets: usize,
    /// Profondeur d'imbrication maximale (contrôlée **avant** l'analyse).
    pub profondeur_max: usize,
    /// Nombre maximal de lignes (facture, imputation).
    pub lignes_max: usize,
    /// Nombre maximal de mouvements d'un relevé.
    pub mouvements_max: usize,
    /// Nombre maximal de lignes de TVA par taux.
    pub lignes_tva_max: usize,
    /// Nombre maximal de retenues.
    pub retenues_max: usize,
    /// Nombre maximal de coordonnées bancaires lues.
    pub coordonnees_max: usize,
    /// Nombre maximal d'alertes du modèle.
    pub alertes_max: usize,
    /// Longueur maximale d'un texte court repris d'un document, en caractères.
    pub texte_max: usize,
    /// Longueur maximale de la justification du modèle, en caractères.
    pub justification_max: usize,
}

impl LimitesSortie {
    /// Vérifie que chaque borne est non nulle et sous son plafond structurel.
    ///
    /// # Errors
    /// [`ErreurSortie::LimitesInvalides`] sinon.
    pub fn controler(&self) -> Result<(), ErreurSortie> {
        let ok = |valeur: usize, plafond: usize| (1..=plafond).contains(&valeur);
        if ok(self.taille_max_octets, TAILLE_PLAFOND)
            && ok(self.profondeur_max, PROFONDEUR_PLAFOND)
            && ok(self.lignes_max, LISTE_PLAFOND)
            && ok(self.mouvements_max, LISTE_PLAFOND)
            && ok(self.lignes_tva_max, LISTE_PLAFOND)
            && ok(self.retenues_max, LISTE_PLAFOND)
            && ok(self.coordonnees_max, LISTE_PLAFOND)
            && ok(self.alertes_max, LISTE_PLAFOND)
            && ok(self.texte_max, TEXTE_PLAFOND)
            && ok(self.justification_max, TEXTE_PLAFOND)
        {
            Ok(())
        } else {
            Err(ErreurSortie::LimitesInvalides)
        }
    }
}
