//! Générateur pseudo-aléatoire **déterministe** (`SplitMix64`) : la graine est un paramètre
//! explicite, rien n'est lu de l'horloge ni du système (ADR 0043 point 1, règle absolue 3 pour
//! `compta-core`). Même graine et même index : mêmes tirages, sur toute machine.
//!
//! Choix Sigma : algorithme de dix lignes plutôt qu'une dépendance (`rand`), car le générateur
//! doit rester **identique dans le temps** (une mise à jour de bibliothèque changerait les
//! tirages et rendrait les cassettes périmées).

/// Flux de tirages reproductible.
#[derive(Debug, Clone)]
pub struct Alea {
    etat: u64,
}

const INCREMENT: u64 = 0x9E37_79B9_7F4A_7C15;

impl Alea {
    /// Flux issu d'une graine.
    #[must_use]
    pub const fn new(graine: u64) -> Self {
        Self { etat: graine }
    }

    /// Flux **propre au document** `index` : ne dépend pas du nombre de documents générés
    /// (le document 7 est le même dans un jeu de 10 et dans un jeu de 1 000).
    #[must_use]
    pub fn pour_document(graine: u64, index: u64) -> Self {
        let mut a = Self::new(graine ^ index.wrapping_mul(INCREMENT));
        a.suivant();
        a
    }

    /// Tirage suivant.
    pub fn suivant(&mut self) -> u64 {
        self.etat = self.etat.wrapping_add(INCREMENT);
        let mut z = self.etat;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Entier dans `0..n` (0 si `n` est nul). Le biais du modulo est négligeable pour des bornes
    /// minuscules devant 2^64 : ce sont des données de test, pas de la cryptographie.
    pub fn borne(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.suivant() % n }
    }

    /// Indice dans `0..n` (0 si `n` est nul).
    pub fn indice(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        usize::try_from(self.borne(n)).unwrap_or(0)
    }

    /// Entier dans `min..=max`.
    pub fn entre(&mut self, min: u64, max: u64) -> u64 {
        min + self.borne(max.saturating_sub(min) + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meme_graine_meme_suite() {
        let (mut a, mut b) = (Alea::new(42), Alea::new(42));
        for _ in 0..100 {
            assert_eq!(a.suivant(), b.suivant());
        }
    }

    #[test]
    fn valeur_de_reference_de_splitmix64() {
        // Première sortie de SplitMix64 pour la graine 0 (valeur publiée de l'algorithme).
        assert_eq!(Alea::new(0).suivant(), 0xE220_A839_7B1D_CDAF);
    }

    #[test]
    fn un_document_ne_depend_pas_des_autres() {
        let mut a = Alea::pour_document(7, 3);
        let mut b = Alea::pour_document(7, 3);
        assert_eq!(a.suivant(), b.suivant());
        assert_ne!(
            Alea::pour_document(7, 3).suivant(),
            Alea::pour_document(7, 4).suivant()
        );
    }

    #[test]
    fn les_bornes_sont_respectees() {
        let mut a = Alea::new(1);
        for _ in 0..1000 {
            assert!(a.borne(5) < 5);
            assert!((3..=9).contains(&a.entre(3, 9)));
        }
        assert_eq!(a.borne(0), 0);
    }
}
