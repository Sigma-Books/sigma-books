//! Lien d'un avoir vers sa facture d'origine : **proposition** seulement (L4-40, décision D4 du
//! plan `docs/lots/L4.md`, section « Avoirs »).
//!
//! # Références ouvertes le 2026-12-14
//! - Odoo `addons/account/models/account_move.py:629-637` (`reversed_entry_id`, champ sans `required` :
//!   le lien d'origine est facultatif ; `:7442-7453` ne le prouve pas, `_refunds_origin_required`
//!   ne conditionnant que l'auto-liaison de `_set_reversed_entry`, limitée aux `out_refund` liés à
//!   des lignes de vente) ;
//! - Tryton `modules/account_invoice/invoice.py:2631` (`origin = fields.Reference(…,
//!   states=_states)`, sans `required` : le lien d'origine n'est jamais exigé) ;
//! - l'appariement par **numéro cité** sur l'avoir n'est lu dans aucune des deux références
//!   (Odoo `_set_reversed_entry` ne traite que les ventes liées à un bon de commande) : **choix
//!   Sigma**. L'IA propose, l'humain confirme (règle absolue 6).
//!
//! Le lien est au niveau de la **pièce** (choix Sigma, comme `proposition_ia.facture_origine_piece_id`).
//! Aucun contrôle bloquant : un avoir sans facture reste valide, un avoir supérieur à sa facture
//! aussi (décision D7). Fonctions **pures** : la lecture des factures du tiers est dans
//! `base::imputation`.

use uuid::Uuid;

/// Alerte : un numéro de facture d'origine est cité mais aucune facture du tiers ne le porte.
pub const ALERTE_INTROUVABLE: &str = "facture_origine_introuvable";
/// Alerte : plusieurs factures du tiers portent le numéro cité ; rien n'est proposé.
pub const ALERTE_AMBIGUE: &str = "facture_origine_ambigue";

/// Issue de la recherche de la facture d'origine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lien {
    /// L'avoir ne cite aucune facture : valide, sans lien ni alerte (décision D4).
    NonCite,
    /// Une facture unique du tiers porte le numéro cité : lien **proposé**.
    Propose(Uuid),
    /// Numéro cité, aucune facture du tiers ne le porte.
    Introuvable,
    /// Numéro cité, plusieurs factures du tiers le portent.
    Ambigu,
}

impl Lien {
    /// Pièce de la facture d'origine proposée.
    #[must_use]
    pub const fn piece(self) -> Option<Uuid> {
        match self {
            Self::Propose(p) => Some(p),
            _ => None,
        }
    }

    /// Code d'alerte (liste fermée), s'il y en a un.
    #[must_use]
    pub const fn alerte(self) -> Option<&'static str> {
        match self {
            Self::Introuvable => Some(ALERTE_INTROUVABLE),
            Self::Ambigu => Some(ALERTE_AMBIGUE),
            Self::NonCite | Self::Propose(_) => None,
        }
    }
}

/// Numéro normalisé pour la comparaison : sans espace ni caractère de contrôle, en minuscules.
/// Aucune autre transformation (« F-001 » et « F001 » restent distincts : correspondance exacte).
/// `None` si rien ne reste.
#[must_use]
pub fn numero_normalise(numero: &str) -> Option<String> {
    let n: String = numero
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .flat_map(char::to_lowercase)
        .collect();
    (!n.is_empty()).then_some(n)
}

/// Cherche la facture d'origine parmi les factures **du même tiers et de la même opération**
/// (`candidates` : pièce, numéro lu) ; la pièce de l'avoir lui-même n'en fait pas partie.
#[must_use]
pub fn proposer_le_lien(cite: Option<&str>, candidates: &[(Uuid, Option<String>)]) -> Lien {
    let Some(cite) = cite.and_then(numero_normalise) else {
        return Lien::NonCite;
    };
    let mut trouvees: Vec<Uuid> = candidates
        .iter()
        .filter(|(_, n)| n.as_deref().and_then(numero_normalise).as_deref() == Some(cite.as_str()))
        .map(|(p, _)| *p)
        .collect();
    trouvees.sort_unstable();
    trouvees.dedup();
    match trouvees.as_slice() {
        [] => Lien::Introuvable,
        [une] => Lien::Propose(*une),
        _ => Lien::Ambigu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn c(n: u128, numero: &str) -> (Uuid, Option<String>) {
        (id(n), Some(numero.to_owned()))
    }

    #[test]
    fn un_avoir_sans_numero_cite_est_valide_sans_lien_ni_alerte() {
        for cite in [None, Some(""), Some("  \t")] {
            let l = proposer_le_lien(cite, &[c(1, "F-1")]);
            assert_eq!(l, Lien::NonCite);
            assert_eq!((l.piece(), l.alerte()), (None, None));
        }
    }

    #[test]
    fn un_numero_unique_propose_le_lien_sans_tenir_compte_de_la_casse_ni_des_espaces() {
        let l = proposer_le_lien(Some(" f 001 "), &[c(1, "F-001"), c(2, "F 001")]);
        assert_eq!(l, Lien::Propose(id(2)));
        assert_eq!(l.piece(), Some(id(2)));
        assert_eq!(l.alerte(), None);
        // « F-001 » et « F001 » sont deux numéros : correspondance exacte, aucune approximation.
        assert_eq!(
            proposer_le_lien(Some("F001"), &[c(1, "F-001")]),
            Lien::Introuvable
        );
    }

    #[test]
    fn introuvable_et_ambigu_ne_proposent_rien_et_le_disent() {
        let l = proposer_le_lien(Some("F-9"), &[c(1, "F-1"), (id(2), None)]);
        assert_eq!(
            (l, l.piece(), l.alerte()),
            (Lien::Introuvable, None, Some(ALERTE_INTROUVABLE))
        );
        let l = proposer_le_lien(Some("F-1"), &[c(1, "F-1"), c(2, "f-1")]);
        assert_eq!(
            (l, l.piece(), l.alerte()),
            (Lien::Ambigu, None, Some(ALERTE_AMBIGUE))
        );
        // Deux tentatives de la même pièce ne font pas une ambiguïté.
        let l = proposer_le_lien(Some("F-1"), &[c(1, "F-1"), c(1, "F-1")]);
        assert_eq!(l, Lien::Propose(id(1)));
    }

    #[test]
    fn les_codes_d_alerte_respectent_le_format_de_la_base() {
        for a in [ALERTE_INTROUVABLE, ALERTE_AMBIGUE] {
            assert!(a.len() <= 40 && a.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
        }
    }

    proptest! {
        /// Jamais de lien proposé sans un numéro cité égal, après normalisation, à celui d'une
        /// facture candidate ; et le lien proposé est toujours l'une des candidates.
        #[test]
        fn un_lien_propose_est_toujours_une_candidate_au_meme_numero(
            cite in "[ -~]{0,12}",
            numeros in proptest::collection::vec("[ -~]{0,12}", 0..6),
        ) {
            let candidates: Vec<_> = numeros
                .iter()
                .enumerate()
                .map(|(i, n)| (id(i as u128 + 1), Some(n.clone())))
                .collect();
            match proposer_le_lien(Some(&cite), &candidates) {
                Lien::Propose(p) => {
                    let (_, n) = candidates.iter().find(|(q, _)| *q == p).unwrap();
                    prop_assert_eq!(numero_normalise(&cite), numero_normalise(n.as_deref().unwrap()));
                    prop_assert!(numero_normalise(&cite).is_some());
                }
                Lien::NonCite => prop_assert!(numero_normalise(&cite).is_none()),
                Lien::Introuvable | Lien::Ambigu => {}
            }
        }
    }
}
