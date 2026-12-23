//! Le harnais mesure juste, détecte une régression simulée et n'absorbe aucune erreur de
//! configuration.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use commun::dossiers;
use evals_ia::ErreurEvals;
use evals_ia::dossier::Dossier;
use evals_ia::generateur::{DocumentSynthetique, generer_jeu};
use evals_ia::harnais::Harnais;
use evals_ia::mesure::{Mesure, NatureFournisseur, Rapport};
use evals_ia::oracle::{Defaut, DefautProgramme, Oracle};
use ia::{Cassette, ErreurFournisseur, FournisseurFictif, Rejoueur};
use rust_decimal::Decimal;

const GRAINE: u64 = 99;
const N: u64 = 40;

fn defaut(defaut: Defaut, un_sur: u64) -> Vec<DefautProgramme> {
    vec![DefautProgramme { defaut, un_sur }]
}

async fn mesurer_jeu(
    dossier: &Dossier,
    jeu: &[DocumentSynthetique],
    defauts: Vec<DefautProgramme>,
) -> Rapport {
    let oracle = Oracle::new(dossier, jeu, defauts).unwrap();
    Harnais::new(dossier)
        .executer(&oracle, "oracle-fictif", NatureFournisseur::Oracle, jeu)
        .await
        .unwrap()
}

async fn mesurer(dossier: &Dossier, defauts: Vec<DefautProgramme>) -> Rapport {
    let jeu = generer_jeu(dossier, GRAINE, N).unwrap();
    let oracle = Oracle::new(dossier, &jeu, defauts).unwrap();
    Harnais::new(dossier)
        .executer(&oracle, "oracle-fictif", NatureFournisseur::Oracle, &jeu)
        .await
        .unwrap()
}

#[tokio::test]
async fn un_modele_parfait_atteint_cent_pour_cent_partout() {
    for dossier in dossiers() {
        let r = mesurer(dossier, Vec::new()).await;
        assert_eq!(r.documents, N);
        assert_eq!(r.replis_manuels, 0, "{r:?}");
        assert_eq!(r.ecritures_proposees, N);
        for m in [
            r.classification,
            r.champs,
            r.montants,
            r.compte_tronc,
            r.tva,
            r.journal,
            r.sens,
        ] {
            assert!(m.total > 0);
            assert_eq!(m.reussis, m.total, "{r:?}");
        }
        assert_eq!((r.journal.total, r.sens.total), (N, N));
        assert_eq!(r.sous_le_seuil(), Vec::<&str>::new());
        // Un oracle n'est pas un modèle : ces 100 % valident la plomberie, rien d'autre.
        assert_eq!(r.fournisseur, "oracle-fictif");
        assert_eq!(r.nature, NatureFournisseur::Oracle);
        assert!(!r.mesure_un_modele());
    }
}

/// Une régression simulée sur un seul défaut : la métrique visée **baisse strictement**, son
/// dénominateur ne bouge pas (il ne dépend jamais du modèle).
async fn baisse(
    visee: fn(&Rapport) -> Mesure,
    defaut_programme: Defaut,
) -> (Mesure, Mesure, Rapport, Rapport) {
    let mut dernier = None;
    for dossier in dossiers() {
        let sain = mesurer(dossier, Vec::new()).await;
        let degrade = mesurer(dossier, defaut(defaut_programme, 2)).await;
        assert_eq!(
            visee(&degrade).total,
            visee(&sain).total,
            "{defaut_programme:?}"
        );
        assert!(
            visee(&degrade).reussis < visee(&sain).reussis,
            "{defaut_programme:?} : {degrade:?}"
        );
        dernier = Some((visee(&sain), visee(&degrade), sain, degrade));
    }
    dernier.unwrap()
}

#[tokio::test]
async fn la_classification_baisse_quand_le_type_est_faux() {
    baisse(|r| r.classification, Defaut::TypeFaux).await;
}

#[tokio::test]
async fn les_champs_baissent_d_exactement_un_par_document_degrade() {
    let (sain, degrade, ..) = baisse(|r| r.champs, Defaut::NumeroFaux).await;
    assert_eq!(sain.reussis - degrade.reussis, N / 2);
}

#[tokio::test]
async fn les_montants_baissent_quand_un_total_est_faux() {
    baisse(|r| r.montants, Defaut::MontantFaux).await;
}

#[tokio::test]
async fn le_compte_au_tronc_baisse_et_passe_sous_le_seuil() {
    let (_, degrade, ..) = baisse(|r| r.compte_tronc, Defaut::CompteFaux).await;
    assert!(degrade.pourcent().unwrap() < Decimal::from(85));
    let r = mesurer(dossiers()[0], defaut(Defaut::CompteFaux, 2)).await;
    assert!(r.sous_le_seuil().contains(&"Compte correct au tronc"));
}

#[tokio::test]
async fn la_ventilation_de_tva_baisse_quand_les_taux_sont_faux() {
    baisse(|r| r.tva, Defaut::TauxFaux).await;
}

#[tokio::test]
async fn le_journal_baisse_quand_le_modele_n_en_nomme_aucun() {
    // Le dossier n'a qu'un journal par genre : sans « journal nommé », la mesure serait vide.
    let (_, _, _, degrade) = baisse(|r| r.journal, Defaut::JournalOmis).await;
    assert_eq!(
        degrade.replis_manuels, 0,
        "l'écriture se construit quand même"
    );
}

#[tokio::test]
async fn un_avoir_lu_comme_une_facture_inverse_le_sens_et_la_mesure_du_sens_baisse() {
    baisse(|r| r.sens, Defaut::TypeFaux).await;
    // Sur les seuls avoirs (tous mal lus), le sens est faux à chaque fois : jamais seulement
    // `débit == crédit`, que le type d'écriture garantit de toute façon.
    for dossier in dossiers() {
        let jeu: Vec<_> = generer_jeu(dossier, GRAINE, N)
            .unwrap()
            .into_iter()
            .filter(|d| d.verite.type_document.est_avoir())
            .collect();
        let sain = mesurer_jeu(dossier, &jeu, Vec::new()).await;
        assert_eq!(
            (sain.sens.reussis, sain.sens.total),
            (jeu.len() as u64, jeu.len() as u64)
        );
        let r = mesurer_jeu(dossier, &jeu, defaut(Defaut::TypeFaux, 1)).await;
        // Certains avoirs mal lus sont refusés (un compte « non ventilé » d'avoir n'est admis par
        // aucune écriture type de facture) : ils ne comptent pas comme « sens détecté ». Mais des
        // écritures **sont proposées**, et toutes ont le sens d'une facture : sens faux.
        assert_eq!(r.classification.reussis, 0);
        assert!(r.ecritures_proposees > 0, "{r:?}");
        assert_eq!(
            r.ecritures_proposees + r.replis_manuels,
            jeu.len() as u64,
            "{r:?}"
        );
        assert_eq!(r.sens.total, jeu.len() as u64);
        assert_eq!(r.sens.reussis, 0, "{r:?}");
        assert_eq!(sain.ecritures_proposees, jeu.len() as u64);
    }
}

#[test]
fn le_sens_attendu_d_un_avoir_est_le_miroir_de_celui_de_la_facture() {
    for dossier in dossiers() {
        let mut sens = std::collections::BTreeMap::new();
        for d in generer_jeu(dossier, GRAINE, 80).unwrap() {
            let v = &d.verite;
            sens.entry((v.est_achat(), v.type_document.est_avoir()))
                .or_insert_with(std::collections::BTreeSet::new)
                .insert(format!("{:?}", v.sens_tiers));
        }
        assert_eq!(sens.len(), 4);
        assert!(sens.values().all(|s| s.len() == 1), "{sens:?}");
        for achat in [true, false] {
            assert_ne!(
                sens[&(achat, false)],
                sens[&(achat, true)],
                "avoir = miroir de la facture"
            );
        }
        // Une facture d'achat crédite le fournisseur, une facture de vente débite le client.
        assert_ne!(sens[&(true, false)], sens[&(false, false)]);
    }
}

#[tokio::test]
async fn un_numero_ou_un_identifiant_en_minuscules_est_faux() {
    // Comparaison exacte pour le numéro, la référence d'origine et l'identifiant fiscal.
    for dossier in dossiers() {
        let sain = mesurer(dossier, Vec::new()).await;
        let r = mesurer(dossier, defaut(Defaut::IdentifiantsEnMinuscules, 1)).await;
        assert_eq!(r.champs.total, sain.champs.total);
        // Au moins le numéro et l'identifiant de chacun des N documents sont faux.
        assert!(sain.champs.reussis - r.champs.reussis >= 2 * N, "{r:?}");
        assert_eq!(r.montants, sain.montants);
    }
}

#[tokio::test]
async fn ce_que_la_page_ne_distingue_pas_ne_coute_aucun_point() {
    // Un modèle qui répond en minuscules (accents conservés) fait aussi bien que l'oracle pour
    // les noms et les désignations.
    for dossier in dossiers() {
        let sain = mesurer(dossier, Vec::new()).await;
        let minuscules = mesurer(dossier, defaut(Defaut::Minuscules, 1)).await;
        assert_eq!(minuscules.champs, sain.champs);
        assert_eq!(minuscules.champs.reussis, minuscules.champs.total);
        assert_eq!(minuscules.montants, sain.montants);
    }
}

#[tokio::test]
async fn une_erreur_de_configuration_n_est_jamais_une_mesure() {
    let dossier = dossiers()[1];
    let jeu = generer_jeu(dossier, GRAINE, 3).unwrap();
    let h = Harnais::new(dossier);

    // Fictif sans réponse programmée.
    let e = h
        .executer(
            &FournisseurFictif::new(),
            "fictif",
            NatureFournisseur::Oracle,
            &jeu,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::FictifEpuise)
    ));

    // Cassette vide.
    let e = h
        .executer(
            &Rejoueur::new(Cassette::vide()),
            "cassette",
            NatureFournisseur::Oracle,
            &jeu,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::CassetteSansEntree)
    ));
}
