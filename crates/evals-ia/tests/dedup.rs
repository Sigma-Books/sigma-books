//! Déduplication : le jeu de paires est sain, un modèle parfait n'a aucune erreur, et chaque
//! dégradation fait baisser la métrique qu'elle vise (ADR 0043 point 2 ; ADR 0040).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::collections::BTreeSet;

use commun::{ZZ, dossiers};
use evals_ia::dedup::{
    AMBIGUS_MAX, Attendu, Couche, JeuDedup, RapportDedup, VARIANTES_AVIS, VARIANTES_LOGIQUE,
    VARIANTES_RECU, jeu_dedup,
};
use evals_ia::dossier::Dossier;
use evals_ia::harnais::Harnais;
use evals_ia::mesure::{Mesure, NatureFournisseur};
use evals_ia::oracle::{Defaut, DefautProgramme, Oracle};
use rust_decimal::Decimal;

const GRAINE: u64 = 31;

async fn mesurer(dossier: &Dossier, jeu: &JeuDedup, defauts: &[(Defaut, u64)]) -> RapportDedup {
    let defauts = defauts
        .iter()
        .map(|(defaut, un_sur)| DefautProgramme {
            defaut: *defaut,
            un_sur: *un_sur,
        })
        .collect();
    let oracle = Oracle::sur_pieces(dossier, &jeu.pieces, defauts).unwrap();
    Harnais::new(dossier)
        .evaluer_dedup(&oracle, "oracle-fictif", NatureFournisseur::Oracle, jeu)
        .await
        .unwrap()
}

#[test]
fn le_jeu_est_reproductible_et_a_la_taille_de_mise_en_production() {
    let a = jeu_dedup(&ZZ, GRAINE, 25).unwrap();
    let b = jeu_dedup(&ZZ, GRAINE, 25).unwrap();
    assert_eq!(a.cas.len(), b.cas.len());
    for (x, y) in a.pieces.iter().zip(&b.pieces) {
        assert_eq!(x.images(0).unwrap(), y.images(0).unwrap());
    }
    let compte = |attendu| a.cas.iter().filter(|c| c.attendu == attendu).count();
    // L4.md, « Évaluations » : ≥ 300 paires de doublons et ≥ 300 paires distinctes, couches 2 à 4
    // représentées, dont des paires presque identiques.
    assert!(compte(Attendu::Doublon) >= 300);
    assert!(compte(Attendu::Distinct) >= 300);
    for couche in [Couche::Logique, Couche::AvisReleve, Couche::RecuFacture] {
        for attendu in [Attendu::Doublon, Attendu::Distinct] {
            assert!(
                a.cas
                    .iter()
                    .any(|c| c.couche == couche && c.attendu == attendu),
                "{couche:?} {attendu:?}"
            );
        }
    }
    let variantes: BTreeSet<_> = a.cas.iter().map(|c| (c.couche as u8, c.variante)).collect();
    assert_eq!(
        variantes.len(),
        VARIANTES_LOGIQUE.len() + VARIANTES_AVIS.len() + VARIANTES_RECU.len()
    );
    // Les pièces sont à plat dans l'ordre des paires : l'oracle les suit.
    for (rang, c) in a.cas.iter().enumerate() {
        assert_eq!((c.a, c.b), (2 * rang, 2 * rang + 1));
    }
}

#[tokio::test]
async fn un_modele_parfait_n_a_ni_doublon_manque_ni_fusion_a_tort() {
    for dossier in dossiers() {
        let jeu = jeu_dedup(dossier, GRAINE, 8).unwrap();
        let r = mesurer(dossier, &jeu, &[]).await;
        for (nom, c) in [
            ("logique", r.logique),
            ("avis", r.avis_releve),
            ("recu", r.recu_facture),
        ] {
            assert!(c.doublons.total > 0 && c.distincts.total > 0, "{nom}");
            assert_eq!(c.doublons.echecs(), 0, "{nom} {r:?}");
            assert_eq!(c.distincts.echecs(), 0, "{nom} {r:?}");
        }
        assert!(r.ambigus.total > 0);
        assert_eq!(r.ambigus.echecs(), 0, "{r:?}");
        // La force est lue juste sur chaque lien détecté, et il y en a.
        assert!(r.force_avis.total > 0);
        assert_eq!(r.force_avis.echecs(), 0, "{r:?}");
        assert_eq!(r.seuils_depasses(), Vec::<&str>::new());
        assert!(!r.mesure_un_modele());
    }
}

#[tokio::test]
async fn l_echelle_de_mise_en_production_se_mesure_aussi() {
    let jeu = jeu_dedup(&ZZ, GRAINE, 25).unwrap();
    let r = mesurer(&ZZ, &jeu, &[]).await;
    let t = r.total();
    assert!(t.doublons.total >= 300 && t.distincts.total >= 300);
    assert_eq!((t.doublons.echecs(), t.distincts.echecs()), (0, 0));
    // Part des paires ambiguës : 25 sur 700, sous le plafond (choix Sigma).
    assert_eq!((r.ambigus.total, r.paires()), (25, 700));
    assert!(r.part_ambigus().unwrap() < Decimal::from(AMBIGUS_MAX));
    assert!(!r.seuils_depasses().iter().any(|s| s.contains("ambiguës")));
}

#[test]
fn trop_de_paires_ambiguees_sont_signalees() {
    let mut r = RapportDedup::default();
    r.logique.doublons = Mesure {
        reussis: 90,
        total: 90,
    };
    r.logique.distincts = Mesure {
        reussis: 90,
        total: 90,
    };
    r.ambigus = Mesure {
        reussis: 20,
        total: 20,
    }; // 20 sur 200 = 10 %
    assert!(r.seuils_depasses().iter().any(|s| s.contains("ambiguës")));
}

#[tokio::test]
async fn une_somme_fausse_fait_manquer_des_doublons_dans_chaque_couche() {
    for dossier in dossiers() {
        let jeu = jeu_dedup(dossier, GRAINE, 8).unwrap();
        let base = mesurer(dossier, &jeu, &[]).await;
        // Un document sur deux (les premiers de chaque paire) lu avec un montant faux.
        let r = mesurer(dossier, &jeu, &[(Defaut::MontantFaux, 2)]).await;
        assert!(
            r.logique.doublons.echecs() > base.logique.doublons.echecs(),
            "{r:?}"
        );
        assert!(r.recu_facture.doublons.echecs() > 0, "{r:?}");
        assert!(r.avis_releve.doublons.echecs() > 0, "{r:?}");
        // Un avis lu avec un montant décalé de une unité rejoint la ligne de montant voisin
        // (fusion à tort, couche 3) et ne trouve plus les deux lignes ambiguës.
        assert!(
            r.avis_releve.distincts.echecs() > base.avis_releve.distincts.echecs(),
            "{r:?}"
        );
        assert!(r.ambigus.echecs() > base.ambigus.echecs(), "{r:?}");
        assert!(r.seuils_depasses().contains(&"Doublons non détectés"));
    }
}

#[tokio::test]
async fn un_avoir_lu_comme_une_facture_provoque_des_fusions_a_tort() {
    for dossier in dossiers() {
        let jeu = jeu_dedup(dossier, GRAINE, 8).unwrap();
        let base = mesurer(dossier, &jeu, &[]).await;
        // Couche 2 : un document sur deux (les premiers de chaque paire) change de type : la
        // facture lue comme un avoir ressemble à son avoir.
        let r = mesurer(dossier, &jeu, &[(Defaut::TypeFaux, 2)]).await;
        assert!(
            r.logique.distincts.echecs() > base.logique.distincts.echecs(),
            "{r:?}"
        );
        assert!(r.seuils_depasses().contains(&"Fusions à tort"));
        // Couche 4 : tous les types changent : l'avoir lu comme une facture d'achat est présenté
        // au reçu, que le pipeline n'aurait jamais comparé à un avoir.
        let r = mesurer(dossier, &jeu, &[(Defaut::TypeFaux, 1)]).await;
        assert!(r.recu_facture.distincts.echecs() > 0, "{r:?}");
    }
}

#[tokio::test]
async fn une_reference_fausse_fait_baisser_la_force_pas_la_detection() {
    for dossier in dossiers() {
        let jeu = jeu_dedup(dossier, GRAINE, 8).unwrap();
        let base = mesurer(dossier, &jeu, &[]).await;
        // La référence de l'avis, lue avec une lettre en trop, ne figure plus dans le libellé du
        // relevé : l'avis reste proposé en lien vers la bonne ligne (montant et date), mais plus
        // avec la preuve de la référence ; le leurre de même montant est proposé avec elle.
        let r = mesurer(dossier, &jeu, &[(Defaut::NumeroFaux, 1)]).await;
        assert_eq!(base.force_avis.echecs(), 0);
        assert!(r.force_avis.echecs() > 0, "{r:?}");
        assert_eq!(r.avis_releve.doublons.echecs(), 0, "{r:?}");
        assert_eq!(r.avis_releve.distincts.echecs(), 0, "{r:?}");
    }
}

#[tokio::test]
async fn la_casse_et_la_ponctuation_des_noms_ne_cassent_pas_la_deduplication() {
    for dossier in dossiers() {
        let jeu = jeu_dedup(dossier, GRAINE, 8).unwrap();
        let r = mesurer(dossier, &jeu, &[(Defaut::Minuscules, 1)]).await;
        assert!(r.seuils_depasses().is_empty(), "{r:?}");
    }
}

#[test]
fn un_rapport_sans_cas_ne_passe_pas_les_seuils() {
    assert_eq!(RapportDedup::default().seuils_depasses().len(), 2);
}
