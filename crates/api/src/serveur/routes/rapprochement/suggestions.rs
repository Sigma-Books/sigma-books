//! Suggestions de pointage (spec §9.4 ; ADR 0034 point 9 et précisions de la PR 13a) : calcul
//! pur, **déterministe**, sans base ; elles ne pointent rien.
//!
//! Pour une ligne de relevé dont le résiduel n'est pas nul, les candidats sont les lignes
//! d'écriture du compte de trésorerie de **même signe** dont le résiduel n'est pas nul (OCA
//! n'apparie que des montants de même signe, `account_reconcile_oca/models/
//! account_bank_statement_line.py:992-996`) :
//! 1. **certain** : le numéro de l'écriture figure dans le libellé ou la référence de la ligne
//!    (spec : « référence de facture présente dans le libellé »), ou la référence de la ligne
//!    figure dans le libellé de l'écriture (OCA cherche la référence du relevé dans celles de
//!    l'écriture, `:1040-1054`), sans casse, **même tiers**, et ce candidat est **unique** (OCA
//!    `HAVING COUNT(*) = 1`, `:1059` ; Tryton, facture unique,
//!    `account_statement_rule/account.py:519-523`) ;
//! 2. **probable** : même résiduel, même tiers, dates à ± 30 jours ;
//! 3. **possible** : résiduels à ± 1 % (de celui de la ligne de relevé), même tiers ;
//! 4. sinon, la ligne est **à justifier**.
//!
//! **Même tiers** : un tiers de ligne de relevé inconnu ne restreint rien, comme OCA
//! (`(st_partner IS NULL OR st_partner = move_partner)`, `:1022-1027`) ; connu, il doit être
//! celui de l'écriture (un tiers d'écriture inconnu ne lui est pas égal). Les tiers sont résolus
//! (ADR 0031) par l'appelant.
//!
//! Les candidats sont rendus par niveau, puis par écart de dates croissant, puis dans l'ordre de
//! la chaîne ; le montant proposé est le plus petit des deux résiduels (pointage partiel).

use std::cmp::Ordering;

use rust_decimal::Decimal;
use time::Date;
use uuid::Uuid;

/// Critères réglables (spec §9.4 : « date ± 30 jours », « montant ± 1 % » ; réglages d'instance,
/// [`super::ReglagesRapprochement`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Criteres {
    /// Écart de dates au plus d'un candidat probable, en jours.
    pub(super) jours_probable: i64,
    /// Écart de montant au plus d'un candidat possible, en pour cent du résiduel de la ligne.
    pub(super) ecart_possible_pourcent: Decimal,
}

#[cfg(test)]
impl Default for Criteres {
    fn default() -> Self {
        Self {
            jours_probable: 30,
            ecart_possible_pourcent: Decimal::ONE,
        }
    }
}

/// Niveau d'une suggestion (spec §9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Niveau {
    /// Référence trouvée, candidat unique.
    Certain,
    /// Même montant, même tiers, date à ± 30 jours.
    Probable,
    /// Montant à ± 1 %, même tiers.
    Possible,
}

impl Niveau {
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Certain => "certain",
            Self::Probable => "probable",
            Self::Possible => "possible",
        }
    }
}

/// Code d'une ligne sans candidat (spec §9.4, point 4).
pub(super) const A_JUSTIFIER: &str = "a_justifier";

/// Texte comparé sans casse ni espaces de bord, **normalisé une seule fois** (à la construction
/// d'une ligne ou d'un candidat), jamais à chaque paire comparée.
fn normaliser(texte: &str) -> String {
    texte.trim().to_lowercase()
}

/// Ligne de relevé regardée (textes normalisés).
#[derive(Debug, Clone)]
pub(super) struct Regardee {
    libelle: String,
    reference: Option<String>,
    date: Date,
    residuel: Decimal,
    /// Tiers résolu, s'il est connu.
    tiers: Option<Uuid>,
}

impl Regardee {
    pub(super) fn nouvelle(
        libelle: &str,
        reference: Option<&str>,
        date: Date,
        residuel: Decimal,
        tiers: Option<Uuid>,
    ) -> Self {
        Self {
            libelle: normaliser(libelle),
            reference: reference.map(normaliser).filter(|r| !r.is_empty()),
            date,
            residuel,
            tiers,
        }
    }
}

/// Ligne d'écriture candidate (textes normalisés).
#[derive(Debug, Clone)]
pub(super) struct Candidat {
    numero: String,
    libelle: String,
    date: Date,
    residuel: Decimal,
    /// Tiers résolu de l'écriture, s'il est unique.
    tiers: Option<Uuid>,
}

impl Candidat {
    pub(super) fn nouveau(
        numero: &str,
        libelle: &str,
        date: Date,
        residuel: Decimal,
        tiers: Option<Uuid>,
    ) -> Self {
        Self {
            numero: normaliser(numero),
            libelle: normaliser(libelle),
            date,
            residuel,
            tiers,
        }
    }
}

/// Suggestion : indice du candidat, niveau et montant proposé (signé).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Suggestion {
    pub(super) indice: usize,
    pub(super) niveau: Niveau,
    pub(super) montant: Decimal,
}

/// `motif` (normalisé) figure dans `texte` (normalisé) ; un motif vide ne figure nulle part.
fn contient(texte: &str, motif: &str) -> bool {
    !motif.is_empty() && texte.contains(motif)
}

fn reference_trouvee(l: &Regardee, c: &Candidat) -> bool {
    contient(&l.libelle, &c.numero)
        || l.reference
            .as_deref()
            .is_some_and(|r| contient(r, &c.numero))
        || l.reference
            .as_deref()
            .is_some_and(|r| contient(&c.libelle, r))
}

fn meme_tiers(l: &Regardee, c: &Candidat) -> bool {
    l.tiers.is_none() || l.tiers == c.tiers
}

fn ecart_jours(a: Date, b: Date) -> i64 {
    (a - b).whole_days().abs()
}

/// Niveau d'un candidat sans la règle d'unicité du niveau « certain » : `Some(Certain)` signifie
/// « référence trouvée ».
fn niveau_brut(l: &Regardee, c: &Candidat, k: &Criteres) -> Option<Niveau> {
    if l.residuel.is_zero()
        || c.residuel.is_zero()
        || l.residuel.is_sign_negative() != c.residuel.is_sign_negative()
        || !meme_tiers(l, c)
    {
        return None;
    }
    if reference_trouvee(l, c) {
        return Some(Niveau::Certain);
    }
    if c.residuel == l.residuel && ecart_jours(l.date, c.date) <= k.jours_probable {
        return Some(Niveau::Probable);
    }
    // ± p % du résiduel de la ligne de relevé, en décimal exact : 100 × |écart| ≤ p × |résiduel|.
    let ecart = (c.residuel - l.residuel).abs();
    if ecart.checked_mul(Decimal::ONE_HUNDRED)?
        <= l.residuel.abs().checked_mul(k.ecart_possible_pourcent)?
    {
        return Some(Niveau::Possible);
    }
    None
}

/// Niveau quand la référence n'est pas retenue (candidat « certain » non unique).
fn niveau_sans_reference(l: &Regardee, c: &Candidat, k: &Criteres) -> Option<Niveau> {
    let sans = Candidat {
        numero: String::new(),
        libelle: String::new(),
        ..c.clone()
    };
    let l = Regardee {
        reference: None,
        ..l.clone()
    };
    niveau_brut(&l, &sans, k)
}

/// Suggestions pour la ligne `l` parmi `candidats`, `max` au plus, dans l'ordre de présentation.
pub(super) fn suggerer(
    l: &Regardee,
    candidats: &[Candidat],
    k: &Criteres,
    max: usize,
) -> Vec<Suggestion> {
    let bruts: Vec<Option<Niveau>> = candidats.iter().map(|c| niveau_brut(l, c, k)).collect();
    let certains = bruts
        .iter()
        .filter(|n| **n == Some(Niveau::Certain))
        .count();
    let mut retenus: Vec<(usize, Niveau)> = bruts
        .iter()
        .enumerate()
        .filter_map(|(i, n)| match n {
            Some(Niveau::Certain) if certains == 1 => Some((i, Niveau::Certain)),
            Some(Niveau::Certain) => niveau_sans_reference(l, &candidats[i], k).map(|n| (i, n)),
            Some(n) => Some((i, *n)),
            None => None,
        })
        .collect();
    retenus.sort_by(|(i, a), (j, b)| {
        a.cmp(b)
            .then_with(|| {
                ecart_jours(l.date, candidats[*i].date)
                    .cmp(&ecart_jours(l.date, candidats[*j].date))
            })
            .then_with(|| i.cmp(j))
    });
    retenus
        .into_iter()
        .take(max)
        .map(|(indice, niveau)| {
            let c = candidats[indice].residuel;
            let montant = match c.abs().cmp(&l.residuel.abs()) {
                Ordering::Less => c,
                _ => l.residuel,
            };
            Suggestion {
                indice,
                niveau,
                montant,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn ligne(libelle: &str, reference: Option<&str>, montant: &str) -> Regardee {
        Regardee::nouvelle(libelle, reference, date!(2026 - 03 - 10), d(montant), None)
    }

    fn candidat(numero: &str, libelle: &str, montant: &str, jour: u8) -> Candidat {
        Candidat::nouveau(
            numero,
            libelle,
            date!(2026 - 03 - 01).replace_day(jour).unwrap(),
            d(montant),
            None,
        )
    }

    fn niveaux(s: &[Suggestion]) -> Vec<(usize, &'static str)> {
        s.iter().map(|x| (x.indice, x.niveau.code())).collect()
    }

    #[test]
    fn reference_unique_certaine_sinon_selon_le_montant() {
        let l = ligne("VIR CLIENT BQ1-2026-000012", None, "1000");
        let c = [
            candidat("BQ1-2026-000012", "Encaissement", "990", 1),
            candidat("BQ1-2026-000013", "Encaissement", "1000", 9),
            candidat("BQ1-2026-000014", "Encaissement", "-1000", 10),
        ];
        // Le numéro dans le libellé : certain (même avec 1 % d'écart) ; le montant égal à ± 30
        // jours : probable ; le signe contraire n'est jamais candidat.
        assert_eq!(
            niveaux(&suggerer(&l, &c, &Criteres::default(), 5)),
            vec![(0, "certain"), (1, "probable")]
        );
        // Deux références trouvées : aucune n'est certaine ; elles retombent sur le montant.
        let l = ligne("BQ1-2026-000012 BQ1-2026-000013", None, "1000");
        assert_eq!(
            niveaux(&suggerer(&l, &c, &Criteres::default(), 5)),
            vec![(1, "probable"), (0, "possible")]
        );
        // Référence de la ligne dans le libellé de l'écriture (sens d'OCA), sans casse.
        let l = ligne("VIREMENT", Some("fac-77"), "250");
        let c = [candidat("OD-2026-000001", "Règlement FAC-77", "100", 2)];
        let s = suggerer(&l, &c, &Criteres::default(), 5);
        assert_eq!(niveaux(&s), vec![(0, "certain")]);
        // Montant proposé : le plus petit des résiduels (pointage partiel).
        assert_eq!(s[0].montant, d("100"));
    }

    #[test]
    fn probable_dans_les_trente_jours_possible_a_un_pour_cent() {
        let mut l = ligne("Remise", None, "-500");
        l.date = date!(2026 - 03 - 31);
        let c = [
            candidat("A", "", "-500", 1),  // 30 jours : probable
            candidat("B", "", "-500", 1),  // idem, plus loin dans la chaîne
            candidat("C", "", "-495", 31), // 1 % exactement : possible
            candidat("D", "", "-494.99", 31),
        ];
        let mut lointain = c[0].clone();
        lointain.date = date!(2026 - 02 - 28);
        let s = suggerer(&l, &c, &Criteres::default(), 5);
        assert_eq!(
            niveaux(&s),
            vec![(0, "probable"), (1, "probable"), (2, "possible")]
        );
        // Au-delà de 30 jours, le même montant n'est que possible (écart nul ≤ 1 %).
        let s = suggerer(&l, &[lointain], &Criteres::default(), 5);
        assert_eq!(niveaux(&s), vec![(0, "possible")]);
        // Borne du nombre de suggestions.
        assert_eq!(suggerer(&l, &c, &Criteres::default(), 1).len(), 1);
    }

    #[test]
    fn criteres_reglables_par_l_instance() {
        let l = ligne("Remise", None, "-500");
        let c = [
            candidat("A-1", "", "-490", 2),
            candidat("A-2", "", "-500", 1),
        ];
        // Par défaut (spec §9.4) : 2 % d'écart n'est pas « possible » ; 9 jours restent « probable ».
        assert_eq!(
            niveaux(&suggerer(&l, &c, &Criteres::default(), 5)),
            vec![(1, "probable")]
        );
        let large = Criteres {
            jours_probable: 3,
            ecart_possible_pourcent: Decimal::TWO,
        };
        assert_eq!(
            niveaux(&suggerer(&l, &c, &large, 5)),
            vec![(0, "possible"), (1, "possible")]
        );
    }

    #[test]
    fn tiers_inconnu_ne_restreint_rien_tiers_connu_exige_le_meme() {
        let t = Uuid::new_v4();
        let mut c = candidat("X", "", "10", 10);
        let l = ligne("", None, "10");
        assert_eq!(
            suggerer(&l, std::slice::from_ref(&c), &Criteres::default(), 5).len(),
            1
        );
        let l = Regardee {
            tiers: Some(t),
            ..ligne("", None, "10")
        };
        assert_eq!(
            suggerer(&l, std::slice::from_ref(&c), &Criteres::default(), 5).len(),
            0
        );
        c.tiers = Some(t);
        assert_eq!(
            suggerer(&l, std::slice::from_ref(&c), &Criteres::default(), 5).len(),
            1
        );
        c.tiers = Some(Uuid::new_v4());
        assert_eq!(
            suggerer(&l, std::slice::from_ref(&c), &Criteres::default(), 5).len(),
            0
        );
    }

    #[test]
    fn rien_a_suggerer() {
        let l = ligne("Frais", None, "-5");
        assert_eq!(
            suggerer(
                &l,
                &[candidat("OD-1", "", "-7", 10)],
                &Criteres::default(),
                5
            ),
            []
        );
        assert_eq!(suggerer(&l, &[], &Criteres::default(), 5), []);
        let nul = ligne("", None, "0");
        assert_eq!(
            suggerer(
                &nul,
                &[candidat("OD-1", "", "0", 10)],
                &Criteres::default(),
                5
            ),
            []
        );
    }
}
