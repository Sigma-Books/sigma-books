//! Historique **validé** d'un tiers : exemples pour le modèle, imputation reprise, montants
//! comparables (spec §8.5 étage 2, §8.7).
//!
//! Référence ouverte le 2026-12-14 : Tryton `modules/document_incoming_ocr/document.py:195-218`
//! reprend, pour une ligne, le compte de la **dernière ligne similaire** déjà validée, comptabilisée
//! ou payée (`order invoice_date DESC`, `limit 1`), **sans** filtre de tiers ; sinon un compte par
//! défaut (`:215-216`, non repris). Sigma est **plus strict** (choix Sigma) : même tiers, journal
//! du même type, écriture non contre-passée, et l'écriture la plus récente ne doit imputer qu'**un**
//! compte de charge ou de produit (appliqué à toutes les lignes) ; sinon l'étage ne conclut pas et
//! le modèle prend la suite.

use std::collections::BTreeSet;

use compta_core::{NumeroCompte, PlanComptes, Sens};
use ia::ExempleHistorique;
use rust_decimal::Decimal;
use syscohada::ComptesTva;
use uuid::Uuid;

use crate::base::imputation::EcritureHistorique;

/// Comptes d'imputation (charge, produit, immobilisation) d'une écriture validée : ses lignes sans
/// tiers qui ne sont pas des lignes de TVA désignées par les données du socle.
#[must_use]
pub fn comptes_d_imputation(
    comptes_tva: &ComptesTva,
    e: &EcritureHistorique,
) -> BTreeSet<NumeroCompte> {
    e.lignes
        .iter()
        .filter(|l| l.tiers.is_none())
        .filter_map(|l| NumeroCompte::parse(&l.compte).ok())
        .filter(|c| comptes_tva.role(c).is_none())
        .collect()
}

/// Imputation reprise de l'historique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reprise {
    /// Code du journal de l'écriture reprise.
    pub journal: String,
    /// Compte d'imputation unique, appliqué à toutes les lignes de la pièce.
    pub compte: NumeroCompte,
}

/// Imputation de la **dernière** écriture validée du tiers (`historique[0]`), si elle n'impute
/// qu'un compte et que ce compte est encore un compte de mouvement actif du plan.
#[must_use]
pub fn reprise(
    plan: &PlanComptes,
    comptes_tva: &ComptesTva,
    historique: &[EcritureHistorique],
) -> Option<Reprise> {
    let derniere = historique.first()?;
    let comptes = comptes_d_imputation(comptes_tva, derniere);
    let mut it = comptes.into_iter();
    let (Some(compte), None) = (it.next(), it.next()) else {
        return None;
    };
    plan.compte_de_mouvement_actif(&compte).ok()?;
    Some(Reprise {
        journal: derniere.journal.clone(),
        compte,
    })
}

/// Couples (compte, sens) d'une écriture validée, pour [`compta_core::imputation_identique`].
#[must_use]
pub fn signature(e: &EcritureHistorique) -> Vec<(NumeroCompte, Sens)> {
    e.lignes
        .iter()
        .filter_map(|l| {
            Some((
                NumeroCompte::parse(&l.compte).ok()?,
                if l.debit { Sens::Debit } else { Sens::Credit },
            ))
        })
        .collect()
}

/// Au plus `n` exemples pour le modèle : un par (compte d'imputation, écriture), de la plus
/// récente à la plus ancienne. Le libellé est celui de l'écriture (les lignes validées n'ont pas
/// de libellé propre) ; **ni montant ni identifiant bancaire** n'en fait partie.
#[must_use]
pub fn exemples(
    comptes_tva: &ComptesTva,
    historique: &[EcritureHistorique],
    n: usize,
) -> Vec<ExempleHistorique> {
    historique
        .iter()
        .flat_map(|e| {
            comptes_d_imputation(comptes_tva, e)
                .into_iter()
                .map(move |c| ExempleHistorique {
                    compte: c.as_str().to_owned(),
                    libelle_ligne: e.libelle.clone(),
                })
        })
        .take(n)
        .collect()
}

/// Montant de chaque écriture du tiers, du plus récent au plus ancien : la somme de ses lignes
/// de tiers en devise de tenue. Une écriture qui porte une ligne en devise étrangère n'est pas
/// comparable (pas de mélange de devises) et est écartée.
#[must_use]
pub fn montants_comparables(historique: &[EcritureHistorique], tiers: Uuid) -> Vec<Decimal> {
    historique
        .iter()
        .filter(|e| e.lignes.iter().all(|l| !l.en_devise))
        .filter_map(|e| {
            e.lignes
                .iter()
                .filter(|l| l.tiers == Some(tiers))
                .try_fold(Decimal::ZERO, |s, l| s.checked_add(l.montant))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::imputation::LigneHistorique;
    use crate::imputation::candidats::{comptes_candidats, premier_compte_sous, types_du_document};
    use crate::imputation::essais::{donnees, plan};
    use syscohada::CategorieLigne;

    fn ligne(compte: &str, debit: bool, montant: i64, tiers: Option<Uuid>) -> LigneHistorique {
        LigneHistorique {
            compte: compte.to_owned(),
            debit,
            montant: Decimal::from(montant),
            tiers,
            en_devise: false,
        }
    }

    fn tva() -> ComptesTva {
        syscohada::Referentiel::officiel()
            .unwrap()
            .comptes_de_tva()
            .unwrap()
    }

    /// Compte de charge de l'écriture type d'achat de marchandises (n-ième candidat des données).
    fn charge(rang: usize) -> String {
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let t = types
            .iter()
            .find(|t| t.code() == "achat_marchandises")
            .unwrap();
        comptes_candidats(&plan(), &[*t])[rang].to_string()
    }

    /// Premier compte des données pour la ligne de cette catégorie de l'écriture type d'achat.
    fn compte_de(categorie: CategorieLigne) -> String {
        let d = donnees();
        let plan = plan();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let troncs = types[0]
            .lignes()
            .iter()
            .find(|l| l.categorie() == categorie)
            .map(|l| l.troncs().to_vec())
            .unwrap();
        premier_compte_sous(&plan, &troncs, |c| match categorie {
            CategorieLigne::Tva => d.comptes_tva.role(c).is_some(),
            _ => plan
                .compte(c)
                .is_some_and(compta_core::Compte::est_collectif),
        })
        .unwrap()
        .to_string()
    }

    fn ecriture(compte: &str, tiers: Uuid, ttc: i64) -> EcritureHistorique {
        EcritureHistorique {
            libelle: "Achat".to_owned(),
            journal: "AC".to_owned(),
            lignes: vec![
                ligne(compte, true, ttc - 18, None),
                ligne(&compte_de(CategorieLigne::Tva), true, 18, None),
                ligne(&compte_de(CategorieLigne::Tiers), false, ttc, Some(tiers)),
            ],
        }
    }

    #[test]
    fn les_lignes_de_tva_et_de_tiers_ne_sont_pas_des_imputations() {
        let t = Uuid::from_u128(1);
        let c = comptes_d_imputation(&tva(), &ecriture(&charge(0), t, 118));
        assert_eq!(
            c.iter().map(NumeroCompte::as_str).collect::<Vec<_>>(),
            vec![charge(0).as_str()]
        );
    }

    #[test]
    fn deux_comptes_dans_la_derniere_ecriture_ne_donnent_pas_de_reprise() {
        let t = Uuid::from_u128(1);
        let mut e = ecriture(&charge(0), t, 118);
        e.lignes.insert(1, ligne(&charge(1), true, 10, None));
        let plan = PlanComptes::depuis_referentiel(
            syscohada::Referentiel::officiel()
                .unwrap()
                .comptes_reference()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(reprise(&plan, &tva(), &[e]), None);
    }

    #[test]
    fn les_montants_comparables_ecartent_les_ecritures_en_devise() {
        let t = Uuid::from_u128(1);
        let mut etrangere = ecriture(&charge(0), t, 200);
        etrangere.lignes[0].en_devise = true;
        let h = [
            ecriture(&charge(0), t, 118),
            etrangere,
            ecriture(&charge(0), t, 236),
        ];
        assert_eq!(
            montants_comparables(&h, t),
            vec![Decimal::from(118), Decimal::from(236)]
        );
    }

    #[test]
    fn les_exemples_sont_bornes_et_sans_montant() {
        let t = Uuid::from_u128(1);
        let h = [ecriture(&charge(0), t, 118), ecriture(&charge(1), t, 59)];
        let e = exemples(&tva(), &h, 1);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].compte, charge(0));
        assert_eq!(exemples(&tva(), &h, 0).len(), 0);
    }
}
