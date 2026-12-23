//! Le générateur est reproductible, sa vérité terrain est exacte et rien n'y est réel.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::collections::BTreeSet;

use commun::{ZZ, dossiers};
use evals_ia::generateur::{NOMBRE_TIERS, generer, generer_jeu};
use ia::TypeDocument;
use proptest::prelude::*;
use rust_decimal::Decimal;

#[test]
fn meme_graine_memes_documents_et_memes_pages() {
    for d in dossiers() {
        let a = generer_jeu(d, 7, 12).unwrap();
        let b = generer_jeu(d, 7, 12).unwrap();
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.verite, y.verite);
            assert_eq!(x.pages, y.pages);
            assert_eq!(x.images(0).unwrap(), y.images(0).unwrap());
        }
        let autre = generer_jeu(d, 8, 12).unwrap();
        assert!(a.iter().zip(&autre).any(|(x, y)| x.verite != y.verite));
    }
}

#[test]
fn un_document_ne_depend_pas_de_la_taille_du_jeu() {
    let petit = generer_jeu(&ZZ, 3, 5).unwrap();
    let seul = generer(&ZZ, 3, 4).unwrap();
    assert_eq!(petit[4].verite, seul.verite);
}

#[test]
fn le_bruit_est_reproductible_et_change_les_pages() {
    let d = generer(&ZZ, 1, 0).unwrap();
    assert_eq!(d.images(30).unwrap(), d.images(30).unwrap());
    assert_ne!(d.images(30).unwrap(), d.images(0).unwrap());
}

#[test]
fn le_jeu_couvre_les_quatre_types_et_au_moins_vingt_tiers() {
    for dossier in dossiers() {
        let jeu = generer_jeu(dossier, 11, 200).unwrap();
        let types: BTreeSet<_> = jeu.iter().map(|d| d.verite.type_document).collect();
        assert_eq!(
            types,
            BTreeSet::from([
                TypeDocument::FactureAchat,
                TypeDocument::FactureVente,
                TypeDocument::AvoirAchat,
                TypeDocument::AvoirVente
            ])
        );
        let tiers: BTreeSet<_> = jeu.iter().map(|d| d.verite.rang_tiers).collect();
        assert!(
            tiers.len() >= 20 && tiers.len() <= NOMBRE_TIERS,
            "{}",
            tiers.len()
        );
        assert!(
            jeu.iter().any(|d| d.pages.len() > 1),
            "aucun document multipage"
        );
    }
}

#[test]
fn le_zz_n_emprunte_rien_au_pays_reel() {
    let jeu = generer_jeu(&ZZ, 5, 40).unwrap();
    assert!(jeu.iter().all(|d| d.verite.devise == "ZZD"));
    // Taux du pays factice seulement : 16 et 5.
    let taux: BTreeSet<_> = jeu
        .iter()
        .flat_map(|d| d.verite.tva.iter().map(|(t, _)| *t))
        .collect();
    assert!(taux.is_subset(&BTreeSet::from([Decimal::from(16), Decimal::from(5)])));
    assert!(!taux.is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Invariants de la vérité terrain : montants décimaux exacts à l'échelle de la devise,
    /// `HT + TVA = TTC`, totaux = somme des lignes, TVA = arrondi de base × taux, identifiants
    /// factices, désignation = intitulé officiel du tronc, compte sous son tronc.
    #[test]
    fn la_verite_terrain_est_exacte(graine in any::<u64>(), index in 0_u64..64) {
        for dossier in dossiers() {
            let tenue = dossier.pays.tenue();
            let echelle = u32::from(tenue.decimales());
            let d = generer(dossier, graine, index).unwrap();
            let v = &d.verite;
            for m in v.lignes.iter().map(|l| l.montant_ht)
                .chain([v.total_ht, v.total_ttc])
                .chain(v.tva.iter().map(|(_, m)| *m))
            {
                prop_assert_eq!(m.scale(), echelle);
                prop_assert!(m >= Decimal::ZERO);
            }
            let somme: Decimal = v.lignes.iter().map(|l| l.montant_ht).sum();
            prop_assert_eq!(somme, v.total_ht);
            let tva: Decimal = v.tva.iter().map(|(_, m)| *m).sum();
            prop_assert_eq!(v.total_ht + tva, v.total_ttc);
            for (taux, montant) in &v.tva {
                let base: Decimal = v.lignes.iter()
                    .filter(|l| l.taux.map(|t| t.normalize()) == Some(*taux))
                    .map(|l| l.montant_ht).sum();
                prop_assert_eq!(*montant, tenue.arrondir(base * *taux / Decimal::ONE_HUNDRED));
            }
            for l in &v.lignes {
                prop_assert!(l.tronc.est_ascendant_ou_egal(&l.compte));
                prop_assert_eq!(
                    &l.designation,
                    &dossier.plan.compte(&l.tronc).unwrap().intitule().as_str().to_owned()
                );
                prop_assert_eq!(l.montant_ht, tenue.arrondir(l.quantite * l.prix_unitaire));
            }
            prop_assert!(v.identifiant_emetteur.starts_with("SYNTH-"));
            prop_assert!(v.emetteur.contains("SYNTH") && v.destinataire.contains("SYNTH"));
            prop_assert_eq!(v.facture_origine.is_some(), v.type_document.est_avoir());
            prop_assert!(v.echeance > v.date);
        }
    }
}
