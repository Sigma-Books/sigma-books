//! Reçus, relevés et avis de virement : générateur reproductible, vérité terrain exacte, rien de
//! réel ; extraction mesurée juste par un oracle parfait, et qui baisse quand on le dégrade.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::collections::BTreeSet;

use commun::dossiers;
use evals_ia::dossier::Dossier;
use evals_ia::harnais::Harnais;
use evals_ia::mesure::{NatureFournisseur, Rapport};
use evals_ia::oracle::{Defaut, DefautProgramme, Oracle};
use evals_ia::pieces::{Piece, generer_autres};
use rust_decimal::Decimal;

const N: u64 = 45;

async fn mesurer(dossier: &Dossier, pieces: &[Piece], defauts: Vec<(Defaut, u64)>) -> Rapport {
    let defauts = defauts
        .into_iter()
        .map(|(defaut, un_sur)| DefautProgramme { defaut, un_sur })
        .collect();
    let oracle = Oracle::sur_pieces(dossier, pieces, defauts).unwrap();
    Harnais::new(dossier)
        .executer_pieces(&oracle, "oracle-fictif", NatureFournisseur::Oracle, pieces)
        .await
        .unwrap()
}

#[test]
fn le_jeu_est_reproductible_couvre_les_types_et_ne_contient_rien_de_reel() {
    for dossier in dossiers() {
        let a = generer_autres(dossier, 5, N).unwrap();
        let b = generer_autres(dossier, 5, N).unwrap();
        let types: BTreeSet<_> = a.iter().map(|p| p.type_document().code()).collect();
        assert_eq!(
            types,
            BTreeSet::from([
                "recu",
                "releve_bancaire",
                "releve_mobile_money",
                "avis_virement"
            ])
        );
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.images(0).unwrap(), y.images(0).unwrap());
        }
        let autre = generer_autres(dossier, 6, N).unwrap();
        assert!(
            a.iter()
                .zip(&autre)
                .any(|(x, y)| x.images(0).unwrap() != y.images(0).unwrap())
        );
        for p in &a {
            let texte = match p {
                Piece::Recu(r) => r.pages.concat().join(" "),
                Piece::Releve(r) => r.pages.concat().join(" "),
                Piece::Avis(r) => r.pages.concat().join(" "),
                Piece::Facture(_) => unreachable!(),
            };
            assert!(texte.contains("SYNTH"), "{texte}");
            assert!(!texte.contains('@') && !texte.contains("://"));
        }
    }
}

#[test]
fn la_verite_est_coherente_en_decimal_exact() {
    for dossier in dossiers() {
        let decimales = u32::from(dossier.pays.tenue().decimales());
        for p in generer_autres(dossier, 9, N).unwrap() {
            match p {
                Piece::Recu(r) => {
                    assert!(r.verite.total_ttc > Decimal::ZERO);
                    assert!(r.verite.montant_tva <= r.verite.total_ttc);
                    assert_eq!(r.verite.total_ttc.scale(), decimales);
                }
                Piece::Avis(a) => {
                    assert!(a.verite.montant > Decimal::ZERO);
                    assert_eq!(a.verite.montant.scale(), decimales);
                    assert!(a.verite.reference.len() >= 9);
                }
                Piece::Releve(r) => {
                    let v = &r.verite;
                    let somme: Decimal = v
                        .mouvements
                        .iter()
                        .map(evals_ia::pieces::MouvementVrai::signe)
                        .sum();
                    assert_eq!(v.solde_initial + somme, v.solde_final);
                    let mut solde = v.solde_initial;
                    for m in &v.mouvements {
                        solde += m.signe();
                        assert_eq!(m.solde, solde);
                        assert!(m.montant > Decimal::ZERO);
                    }
                    assert!(v.mouvements.windows(2).all(|w| w[0].date <= w[1].date));
                }
                Piece::Facture(_) => unreachable!(),
            }
        }
    }
}

#[tokio::test]
async fn un_modele_parfait_lit_tout_juste() {
    for dossier in dossiers() {
        let pieces = generer_autres(dossier, 21, N).unwrap();
        let r = mesurer(dossier, &pieces, Vec::new()).await;
        assert_eq!(r.documents, N);
        assert_eq!(r.documents_non_imputes, N);
        assert_eq!(r.ecritures_proposees + r.replis_manuels, 0);
        for m in [r.classification, r.champs, r.montants] {
            assert!(m.total > 0);
            assert_eq!(m.reussis, m.total, "{r:?}");
        }
        // Reçu + avis + relevé : plus de champs que de documents (au moins six chacun).
        assert!(r.champs.total >= 6 * N);
    }
}

#[tokio::test]
async fn chaque_degradation_fait_baisser_la_metrique_qu_elle_vise() {
    for dossier in dossiers() {
        let pieces = generer_autres(dossier, 21, N).unwrap();
        let base = mesurer(dossier, &pieces, Vec::new()).await;
        // Montants : total du reçu, montant de l'avis, solde final du relevé.
        let r = mesurer(dossier, &pieces, vec![(Defaut::MontantFaux, 1)]).await;
        assert!(r.montants.reussis < base.montants.reussis, "{r:?}");
        assert_eq!(r.champs.reussis, base.champs.reussis);
        // Champs exacts : référence de l'avis et numéro de compte du relevé.
        let r = mesurer(dossier, &pieces, vec![(Defaut::NumeroFaux, 1)]).await;
        assert!(r.champs.reussis < base.champs.reussis, "{r:?}");
        assert_eq!(r.montants.reussis, base.montants.reussis);
        // Les identifiants se comparent exactement : en minuscules, ils sont faux.
        let r = mesurer(
            dossier,
            &pieces,
            vec![(Defaut::IdentifiantsEnMinuscules, 1)],
        )
        .await;
        assert!(r.champs.reussis < base.champs.reussis, "{r:?}");
        // Ce que la page ne distingue pas (casse des noms et libellés) ne coûte rien.
        let r = mesurer(dossier, &pieces, vec![(Defaut::Minuscules, 1)]).await;
        assert_eq!(r.champs, base.champs);
    }
}
