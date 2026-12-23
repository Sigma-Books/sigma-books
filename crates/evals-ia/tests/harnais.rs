//! Le harnais mesure juste, détecte une régression simulée et n'absorbe aucune erreur de
//! configuration.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use commun::dossiers;
use evals_ia::ErreurEvals;
use evals_ia::generateur::generer_jeu;
use evals_ia::harnais::Harnais;
use evals_ia::mesure::Rapport;
use evals_ia::oracle::{Defaut, DefautProgramme, Oracle};
use ia::{Cassette, ErreurFournisseur, FournisseurFictif, Rejoueur};
use rust_decimal::Decimal;

const GRAINE: u64 = 99;

async fn mesurer(
    dossier: &evals_ia::dossier::Dossier,
    n: u64,
    defauts: Vec<DefautProgramme>,
) -> Rapport {
    let jeu = generer_jeu(dossier, GRAINE, n).unwrap();
    let oracle = Oracle::new(dossier, &jeu, defauts).unwrap();
    Harnais::new(dossier).executer(&oracle, &jeu).await.unwrap()
}

#[tokio::test]
async fn un_modele_parfait_atteint_cent_pour_cent_partout() {
    for dossier in dossiers() {
        let r = mesurer(dossier, 40, Vec::new()).await;
        assert_eq!(r.documents, 40);
        assert_eq!(r.replis_manuels, 0, "{r:?}");
        for m in [
            r.classification,
            r.champs,
            r.montants,
            r.compte_tronc,
            r.tva,
            r.journal,
            r.equilibre,
        ] {
            assert!(m.total > 0);
            assert_eq!(m.reussis, m.total, "{r:?}");
        }
        assert_eq!(r.equilibre.total, 40);
        assert_eq!(r.journal.total, 40);
        assert_eq!(r.sous_le_seuil(), Vec::<&str>::new());
    }
}

#[tokio::test]
async fn une_regression_sur_un_champ_fait_baisser_les_champs_et_rien_d_autre() {
    for dossier in dossiers() {
        let sain = mesurer(dossier, 40, Vec::new()).await;
        let defauts = vec![DefautProgramme {
            defaut: Defaut::NumeroFaux,
            un_sur: 2,
        }];
        let r = mesurer(dossier, 40, defauts).await;
        assert!(r.champs.reussis < sain.champs.reussis);
        assert_eq!(
            r.champs.total, sain.champs.total,
            "le dénominateur ne dépend pas du modèle"
        );
        // 20 documents sur 40 ont un numéro faux : exactement 20 champs de moins.
        assert_eq!(sain.champs.reussis - r.champs.reussis, 20);
        assert_eq!(r.montants, sain.montants);
        assert_eq!(r.compte_tronc, sain.compte_tronc);
    }
}

#[tokio::test]
async fn une_regression_d_imputation_fait_baisser_le_compte_et_passe_sous_le_seuil() {
    for dossier in dossiers() {
        let sain = mesurer(dossier, 40, Vec::new()).await;
        let defauts = vec![DefautProgramme {
            defaut: Defaut::CompteFaux,
            un_sur: 2,
        }];
        let r = mesurer(dossier, 40, defauts).await;
        assert!(r.compte_tronc.reussis < sain.compte_tronc.reussis);
        assert_eq!(r.compte_tronc.total, sain.compte_tronc.total);
        assert!(r.compte_tronc.pourcent().unwrap() < Decimal::from(85));
        assert!(r.sous_le_seuil().contains(&"Compte correct au tronc"));
        assert_eq!(r.champs, sain.champs);
        assert_eq!(r.journal, sain.journal);
    }
}

#[tokio::test]
async fn une_erreur_de_configuration_n_est_jamais_une_mesure() {
    let dossier = dossiers()[1];
    let jeu = generer_jeu(dossier, GRAINE, 3).unwrap();
    let h = Harnais::new(dossier);

    // Fictif sans réponse programmée.
    let e = h
        .executer(&FournisseurFictif::new(), &jeu)
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::FictifEpuise)
    ));

    // Cassette vide.
    let e = h
        .executer(&Rejoueur::new(Cassette::vide()), &jeu)
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::CassetteSansEntree)
    ));
}
