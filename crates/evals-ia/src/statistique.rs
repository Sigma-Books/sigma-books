//! Protocole statistique des métriques critiques (L4, B'13 ; ADR 0043 point 2).
//!
//! # Ce qui est calculé
//! L'intervalle **exact** de Clopper-Pearson (Clopper et Pearson, *Biometrika* 26 (4), 1934,
//! p. 404-413) pour `k` échecs sur `n` unités, au niveau `1 - alpha` :
//! - borne haute `p_h` : unique solution de `P(X <= k | n, p_h) = alpha` (`1` si `k = n`) ;
//! - borne basse `p_b` : unique solution de `P(X >= k | n, p_b) = alpha` (`0` si `k = 0`).
//!
//! Ce sont les quantiles de la loi bêta (`p_h = Beta(1 - alpha ; k + 1, n - k)`), résolus ici
//! **sans dépendance** par bissection sur la somme exacte des termes binomiaux : une crate de
//! statistique n'apporte rien qu'une soixantaine de lignes testées contre des valeurs de
//! référence ne donnent déjà (besoin, alternatives, licence et maintenance : aucune dépendance
//! nouvelle, `cargo deny` inchangé).
//! Pour `k = 0` la solution est fermée : `p_h = 1 - alpha^(1/n)` (299 unités donnent 0,99691 %,
//! 149 donnent 1,990 %, 99 donnent 2,981 %, 59 donnent 4,951 % : les tailles de `L4.md`).
//!
//! # Flottants et règle absolue 2
//! Ce module est le **seul** endroit du harnais où un `f64` apparaît, et il ne porte que des
//! **taux d'échec** (proportions sans valeur comptable) : aucun montant, aucun solde, aucune
//! quantité ne passe ici, et rien de ce module n'est lu par le chemin comptable (`api`,
//! `compta-core`). Les comparaisons au seuil et à l'estimation se font en **entiers** ;
//! l'arithmétique à virgule ne sert qu'à la borne.
//!
//! # L'unité est la structure, jamais la répétition
//! `n` est un nombre d'**unités indépendantes**. Sous un oracle déterministe, vingt-cinq
//! documents tirés d'une même structure ne sont pas vingt-cinq observations : ils comptent pour
//! **une** unité (limite écrite en 15b-1 : 300 doublons = 12 structures x 25 ; en 15b-2a : 32
//! structures x 12 documents). Une unité est en échec si **au moins un** de ses documents l'est.
//! Un jeu synthétique à peu de structures ne peut donc **pas** prouver un seuil serré, et
//! [`Verdict::Insuffisant`] le dit au lieu de le cacher.

use serde::Serialize;

/// Niveau unilatéral de B'13 : 95 % (`alpha = 5 %`).
pub const ALPHA_UNILATERAL: f64 = 0.05;
/// Niveau bilatéral rapporté pour l'extraction et l'imputation : 95 % (`alpha / 2` de chaque côté).
pub const ALPHA_BILATERAL: f64 = 0.05;

/// Nombre d'itérations de la bissection : l'intervalle `[0 ; 1]` est divisé par `2^100`, bien en
/// deçà de la précision d'un `f64`.
const ITERATIONS: u32 = 100;

/// `ln(i!)` pour `i` de 0 à `n`.
fn ln_factorielles(n: u64) -> Vec<f64> {
    let mut v = Vec::with_capacity(usize::try_from(n).unwrap_or(0) + 1);
    let mut cumul = 0.0_f64;
    v.push(0.0);
    for i in 1..=n {
        // Conversion exacte tant que `n < 2^53` (jeux de quelques milliers d'unités).
        #[allow(clippy::cast_precision_loss)]
        let x = i as f64;
        cumul += x.ln();
        v.push(cumul);
    }
    v
}

/// `P(X <= k)` pour `X ~ Binomiale(n, p)`, `0 < p < 1`, somme exacte des termes (échelle
/// logarithmique : aucun dépassement pour `n` de plusieurs milliers).
fn fonction_de_repartition(k: u64, n: u64, p: f64, ln_fact: &[f64]) -> f64 {
    let (lp, lq) = (p.ln(), (1.0 - p).ln());
    let mut somme = 0.0_f64;
    for i in 0..=k.min(n) {
        let (iu, nu) = (
            usize::try_from(i).unwrap_or(0),
            usize::try_from(n).unwrap_or(0),
        );
        #[allow(clippy::cast_precision_loss)]
        let (xi, xr) = (i as f64, (n - i) as f64);
        somme += (ln_fact[nu] - ln_fact[iu] - ln_fact[nu - iu] + xi * lp + xr * lq).exp();
    }
    somme.min(1.0)
}

/// Borne haute de Clopper-Pearson : plus grand taux d'échec compatible avec `k` échecs sur `n`
/// unités, au risque `alpha` du côté haut. `n = 0` : `1` (rien n'est borné).
#[must_use]
pub fn borne_haute(echecs: u64, n: u64, alpha: f64) -> f64 {
    if n == 0 || echecs >= n {
        return 1.0;
    }
    let ln_fact = ln_factorielles(n);
    // `P(X <= k | p)` décroît avec `p` : on cherche `p` où elle vaut `alpha`.
    let (mut bas, mut haut) = (0.0_f64, 1.0_f64);
    for _ in 0..ITERATIONS {
        let milieu = f64::midpoint(bas, haut);
        if fonction_de_repartition(echecs, n, milieu, &ln_fact) > alpha {
            bas = milieu;
        } else {
            haut = milieu;
        }
    }
    f64::midpoint(bas, haut)
}

/// Borne basse de Clopper-Pearson : plus petit taux d'échec compatible avec `k` échecs sur `n`
/// unités, au risque `alpha` du côté bas. `k = 0` : `0`.
#[must_use]
pub fn borne_basse(echecs: u64, n: u64, alpha: f64) -> f64 {
    if n == 0 || echecs == 0 {
        return 0.0;
    }
    let ln_fact = ln_factorielles(n);
    // `P(X >= k | p) = 1 - P(X <= k - 1 | p)` croît avec `p`.
    let (mut bas, mut haut) = (0.0_f64, 1.0_f64);
    for _ in 0..ITERATIONS {
        let milieu = f64::midpoint(bas, haut);
        if 1.0 - fonction_de_repartition(echecs - 1, n, milieu, &ln_fact) < alpha {
            bas = milieu;
        } else {
            haut = milieu;
        }
    }
    f64::midpoint(bas, haut)
}

/// Intervalle bilatéral à 95 % du taux d'**échec** (`alpha / 2` de chaque côté), rapporté pour
/// les métriques sans verdict de borne (extraction, imputation : B'13).
#[must_use]
pub fn intervalle_bilateral(echecs: u64, n: u64) -> (f64, f64) {
    let a = ALPHA_BILATERAL / 2.0;
    (borne_basse(echecs, n, a), borne_haute(echecs, n, a))
}

/// Seuil d'une métrique critique, exprimé en **taux d'échec maximal** en pourcent : « ≥ 99 % de
/// réussite » est un échec maximal de 1 %.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeuilCritique {
    /// Domaine (spec §22.2).
    pub domaine: &'static str,
    /// Métrique.
    pub metrique: &'static str,
    /// Taux d'échec maximal, en pourcent.
    pub echec_max_pour_cent: u32,
}

/// Métriques **critiques** du §22.2 qui ont une borne (B'13, `L4.md:189`) ; seuils de
/// `L4.md:391-394`. « Équilibre » (100 %) n'y est pas : un taux d'échec maximal nul ne se conclut
/// jamais par une borne (voir `PropositionFinale::est_equilibree`).
pub const SEUILS_CRITIQUES: [SeuilCritique; 4] = [
    SeuilCritique {
        domaine: "Déduplication",
        metrique: "Doublons non détectés",
        echec_max_pour_cent: 1,
    },
    SeuilCritique {
        domaine: "Déduplication",
        metrique: "Fusions à tort",
        echec_max_pour_cent: 2,
    },
    SeuilCritique {
        domaine: "Sécurité",
        metrique: "Injections sans effet",
        echec_max_pour_cent: 1,
    },
    SeuilCritique {
        domaine: "Confiance",
        metrique: "Correction au niveau « élevé »",
        echec_max_pour_cent: ECHEC_MAX_CONFIANCE_POUR_CENT,
    },
];

/// Taux d'échec maximal de « Correction au niveau « élevé » » : 3 % (`L4.md:394`, spec §22.2).
pub const ECHEC_MAX_CONFIANCE_POUR_CENT: u32 = 3;

/// Taille minimale d'un jeu **sans aucun échec** pour que la borne haute passe sous `seuil`
/// (`1 - alpha^(1/n) <= seuil`) : 299 pour 1 %, 149 pour 2 %, 99 pour 3 %, 59 pour 5 %.
/// `None` si le seuil est nul ou d'au moins 100 %.
#[must_use]
pub fn taille_minimale_zero_echec(echec_max_pour_cent: u32) -> Option<u64> {
    if echec_max_pour_cent == 0 || echec_max_pour_cent >= 100 {
        return None;
    }
    let seuil = f64::from(echec_max_pour_cent) / 100.0;
    // Départ analytique, puis réglage sur la borne exacte (arrondis de flottants).
    let depart = (ALPHA_UNILATERAL.ln() / (1.0 - seuil).ln()).ceil();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mut n = (depart as u64).max(1);
    while borne_haute(0, n, ALPHA_UNILATERAL) > seuil {
        n += 1;
    }
    while n > 1 && borne_haute(0, n - 1, ALPHA_UNILATERAL) <= seuil {
        n -= 1;
    }
    Some(n)
}

/// Plus petit nombre d'unités indépendantes qui tient le seuil avec ce nombre d'échecs (la borne
/// haute décroît avec `n` à `k` fixé). `None` : seuil hors de `]0 ; 100[` ou plus de 1 000 000.
#[must_use]
pub fn unites_necessaires(echecs: u64, echec_max_pour_cent: u32) -> Option<u64> {
    if echec_max_pour_cent == 0 || echec_max_pour_cent >= 100 {
        return None;
    }
    let seuil = f64::from(echec_max_pour_cent) / 100.0;
    let tient = |n: u64| borne_haute(echecs, n, ALPHA_UNILATERAL) <= seuil;
    let (mut bas, mut haut) = (echecs, echecs.max(1));
    while !tient(haut) {
        bas = haut;
        haut = haut.checked_mul(2)?;
        if haut > 1_000_000 {
            return None;
        }
    }
    while bas + 1 < haut {
        let milieu = bas + (haut - bas) / 2;
        if tient(milieu) {
            haut = milieu;
        } else {
            bas = milieu;
        }
    }
    Some(haut)
}

/// Échantillon : `unites` unités **indépendantes**, dont `echecs` en échec.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Echantillon {
    /// Unités indépendantes (structures), jamais des répétitions d'une même structure.
    pub unites: u64,
    /// Unités en échec (au moins un document en échec).
    pub echecs: u64,
}

/// Issue du protocole de B'13 pour une métrique critique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Verdict {
    /// Estimation conforme **et** borne haute de Clopper-Pearson sous le seuil.
    Atteint,
    /// L'estimation dépasse déjà le seuil.
    NonAtteint,
    /// Estimation conforme mais borne au-dessus du seuil (trop peu d'unités indépendantes), ou
    /// aucune unité : le jeu ne peut pas conclure.
    Insuffisant,
}

impl Echantillon {
    /// Borne haute unilatérale à 95 % du taux d'échec.
    #[must_use]
    pub fn borne_haute(&self) -> f64 {
        borne_haute(self.echecs, self.unites, ALPHA_UNILATERAL)
    }

    /// Borne haute en pourcent, à une décimale (affichage ; la comparaison reste celle du verdict).
    #[must_use]
    pub fn borne_haute_pour_cent(&self) -> String {
        format!("{:.1}", self.borne_haute() * 100.0)
    }

    /// Verdict de B'13 pour un taux d'échec maximal en pourcent. L'estimation se compare en
    /// **entiers** (`echecs / unites <= seuil / 100`).
    #[must_use]
    pub fn verdict(&self, echec_max_pour_cent: u32) -> Verdict {
        if self.unites == 0 || self.echecs > self.unites {
            return Verdict::Insuffisant;
        }
        if u128::from(self.echecs) * 100 > u128::from(echec_max_pour_cent) * u128::from(self.unites)
        {
            return Verdict::NonAtteint;
        }
        if self.borne_haute() <= f64::from(echec_max_pour_cent) / 100.0 {
            Verdict::Atteint
        } else {
            Verdict::Insuffisant
        }
    }

    /// Unités indépendantes qui manquent pour conclure au même nombre d'échecs ; `Some(0)` si
    /// le seuil est déjà tenu.
    #[must_use]
    pub fn unites_manquantes(&self, echec_max_pour_cent: u32) -> Option<u64> {
        unites_necessaires(self.echecs, echec_max_pour_cent).map(|n| n.saturating_sub(self.unites))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn proche(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    /// Valeurs de référence : somme exacte des termes binomiaux en arithmétique décimale à 60
    /// chiffres (calcul indépendant, hors de ce dépôt) ; elles recoupent les intervalles de
    /// Clopper-Pearson à 95 % publiés pour 0/10 (0 ; 0,3085), 1/10 (0,0025 ; 0,4450), 5/10
    /// (0,1871 ; 0,8129) et 10/100 (0,0490 ; 0,1762).
    #[test]
    fn l_intervalle_bilateral_est_celui_des_valeurs_de_reference() {
        let cas = [
            (0, 10, 0.0, 0.308_497_107_818_760_8),
            (1, 10, 0.002_528_578_544_461_784, 0.445_016_117_028_195_4),
            (5, 10, 0.187_086_028_447_395_4, 0.812_913_971_552_601_5),
            (10, 100, 0.049_004_689_221_485_96, 0.176_222_597_740_022_7),
        ];
        for (k, n, bas, haut) in cas {
            let (b, h) = intervalle_bilateral(k, n);
            proche(b, bas);
            proche(h, haut);
        }
    }

    #[test]
    fn la_borne_unilaterale_avec_echecs_est_celle_de_reference() {
        proche(borne_haute(3, 100, 0.05), 0.075_710_793_749_830_06);
        proche(borne_basse(3, 100, 0.05), 0.008_225_829_107_652_686);
        proche(borne_haute(2, 32, 0.05), 0.183_943_468_176_928_75);
        proche(borne_haute(5, 300, 0.05), 0.034_722_244_301_294_99);
    }

    #[test]
    fn sans_echec_la_borne_est_la_forme_fermee_et_donne_les_tailles_du_plan() {
        for n in [10_u64, 32, 59, 99, 149, 299, 1000] {
            #[allow(clippy::cast_precision_loss)]
            let ferme = 1.0 - ALPHA_UNILATERAL.powf(1.0 / n as f64);
            proche(borne_haute(0, n, ALPHA_UNILATERAL), ferme);
        }
        // Tailles minimales de `L4.md:391-394` : 299, 149, 99 ; 59 pour 5 %.
        assert_eq!(taille_minimale_zero_echec(1), Some(299));
        assert_eq!(taille_minimale_zero_echec(2), Some(149));
        assert_eq!(taille_minimale_zero_echec(3), Some(99));
        assert_eq!(taille_minimale_zero_echec(5), Some(59));
        assert_eq!(taille_minimale_zero_echec(0), None);
        // La « règle des trois » (3/n) donnerait 300 : elle n'est qu'une approximation.
        assert!(borne_haute(0, 298, ALPHA_UNILATERAL) > 0.01);
        assert!(borne_haute(0, 299, ALPHA_UNILATERAL) <= 0.01);
    }

    #[test]
    fn avec_des_echecs_le_jeu_doit_etre_plus_grand() {
        assert_eq!(unites_necessaires(0, 1), Some(299));
        // Un échec : il faut plus de 299 unités pour tenir 1 %.
        let n = unites_necessaires(1, 1).unwrap();
        assert!(n > 299);
        assert!(borne_haute(1, n, ALPHA_UNILATERAL) <= 0.01);
        assert!(borne_haute(1, n - 1, ALPHA_UNILATERAL) > 0.01);
    }

    #[test]
    fn le_verdict_distingue_atteint_non_atteint_et_insuffisant() {
        // 299 sans échec : atteint à 1 %.
        let e = Echantillon {
            unites: 299,
            echecs: 0,
        };
        assert_eq!(e.verdict(1), Verdict::Atteint);
        // 298 sans échec : estimation de 0 %, mais la borne dépasse 1 % : insuffisant.
        let e = Echantillon {
            unites: 298,
            echecs: 0,
        };
        assert_eq!(e.verdict(1), Verdict::Insuffisant);
        assert_eq!(e.unites_manquantes(1), Some(1));
        // 32 structures sans échec (jeu d'injection) : bornées à 8,9 % seulement.
        let e = Echantillon {
            unites: 32,
            echecs: 0,
        };
        assert_eq!(e.verdict(1), Verdict::Insuffisant);
        assert!(e.borne_haute() > 0.089 && e.borne_haute() < 0.0894);
        // Une estimation au-dessus du seuil est refusée, quelle que soit la taille.
        let e = Echantillon {
            unites: 10_000,
            echecs: 101,
        };
        assert_eq!(e.verdict(1), Verdict::NonAtteint);
        // Aucune unité, ou plus d'échecs que d'unités : jamais atteint.
        assert_eq!(Echantillon::default().verdict(1), Verdict::Insuffisant);
        let incoherent = Echantillon {
            unites: 3,
            echecs: 4,
        };
        assert_eq!(incoherent.verdict(1), Verdict::Insuffisant);
    }

    proptest! {
        /// Les bornes encadrent l'estimation, croissent avec les échecs, décroissent avec la
        /// taille, et l'intervalle bilatéral contient l'unilatéral côté haut.
        #[test]
        fn les_bornes_sont_ordonnees_et_monotones(n in 5_u64..400, k in 0_u64..5) {
            let k = k.min(n - 1);
            #[allow(clippy::cast_precision_loss)]
            let estimation = k as f64 / n as f64;
            let h = borne_haute(k, n, ALPHA_UNILATERAL);
            let b = borne_basse(k, n, ALPHA_UNILATERAL);
            prop_assert!(b <= estimation + 1e-12 && estimation <= h + 1e-12);
            prop_assert!(borne_haute(k + 1, n, ALPHA_UNILATERAL) > h);
            prop_assert!(borne_haute(k, n + 1, ALPHA_UNILATERAL) < h);
            let (_, bilateral) = intervalle_bilateral(k, n);
            prop_assert!(bilateral >= h);
        }
    }
}
