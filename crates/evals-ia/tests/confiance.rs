//! Calibration de la confiance (L4 PR 15b-2b ; `L4.md:60`, `:394`) : chaque scénario donne le
//! niveau et les raisons voulus, la courbe n'a pas d'inversion, la taille du jeu est celle de ses
//! structures, et chaque dégradation d'une règle ou d'une mesure fait baisser la métrique.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod commun;

use std::collections::{BTreeMap, BTreeSet};

use commun::{SN, ZZ, dossiers};
use compta_core::{Niveau, ParametresMontant};
use evals_ia::confiance::{
    AVERTISSEMENT, Classe, ParametresConfiance, RapportConfiance, Scenario, est_exacte,
    evaluer_confiance, evaluer_scenarios,
};
use evals_ia::generateur::generer;
use evals_ia::harnais::{Harnais, Resultat};
use evals_ia::mesure::{Mesure, NatureFournisseur};
use evals_ia::oracle::Oracle;
use evals_ia::statistique::Verdict;
use rust_decimal::Decimal;

const GRAINE: u64 = 41;

async fn calibrer(
    dossier: &evals_ia::dossier::Dossier,
    par_structure: u64,
    p: ParametresConfiance,
) -> RapportConfiance {
    evaluer_confiance(dossier, GRAINE, par_structure, p)
        .await
        .unwrap()
}

#[tokio::test]
async fn chaque_scenario_donne_son_niveau_et_ses_raisons() {
    for dossier in dossiers() {
        let r = calibrer(dossier, 3, ParametresConfiance::default()).await;
        assert_eq!(r.fournisseur, "oracle-fictif");
        assert!(!r.mesure_un_modele(), "un oracle ne mesure aucun modèle");
        for s in Scenario::TOUS {
            let ps = &r.par_scenario[s.nom()];
            assert!(ps.conforme.total > 0, "{}", s.nom());
            assert_eq!(
                ps.conforme.reussis,
                ps.conforme.total,
                "{} : niveaux {:?}, raisons {:?}",
                s.nom(),
                ps.niveaux,
                ps.raisons
            );
            // Un seul niveau par scénario, celui des règles de L4.md:60.
            assert_eq!(
                ps.niveaux.keys().collect::<Vec<_>>(),
                [&s.niveau_attendu().code().to_owned()],
                "{}",
                s.nom()
            );
        }
        // Le constructeur refuse un compte faux pour un type de pièce : le seul traitement manuel.
        assert!(r.manuels <= 3, "{}", r.manuels);
        // « Élevé » rend l'écriture éligible, jamais validée : l'équilibre des lignes livrées.
        assert_eq!(r.equilibre.reussis, r.equilibre.total);
        assert!(r.equilibre.total > 90);
    }
}

#[tokio::test]
async fn la_courbe_n_a_pas_d_inversion_et_la_limite_humaine_est_rapportee() {
    let r = calibrer(&SN, 2, ParametresConfiance::default()).await;
    // Classe code : tout « élevé » est exact ; « moyen » l'est moins (il contient le modèle qui se
    // trompe et le montant réécrit) : la courbe monte avec le niveau.
    assert_eq!(r.elevees_code.reussis, r.elevees_code.total);
    assert!(r.moyennes.echecs() > 0 && r.elevees_code.total > 0);
    assert!(!r.inversion());
    // Limite que le code ne peut pas voir (historique obsolète) : rapportée à part, en échec.
    assert!(r.elevees_humain.total > 0);
    assert_eq!(r.elevees_humain.reussis, 0);
    assert_eq!(Scenario::HistoriqueObsolete.classe(), Classe::Humain);
    // La courbe contient les trois niveaux. Limite humaine comprise (2 « élevé » faux sur 18), «    // élevé » reste plus exact que « moyen » : ce n'est vrai qu'au **poids synthétique choisi** de
    // la classe humaine (il suffirait d'en mettre davantage pour inverser) ; ce n'est donc pas un
    // critère, la limite est rapportée à part.
    for niveau in ["faible", "moyen", "eleve"] {
        assert!(r.courbe[niveau].total > 0, "{niveau}");
    }
    assert!(!r.inversion_avec_limite_humaine(), "{:?}", r.courbe);
    let mut lourd = r.clone();
    lourd.courbe.get_mut("eleve").unwrap().reussis = 8;
    assert!(
        lourd.inversion_avec_limite_humaine(),
        "plus de classe humaine : inversion"
    );
    assert!(r.avertissement.contains("indépendantes"));
}

#[test]
fn l_inversion_est_detectee_par_une_comparaison_exacte() {
    let mut r = RapportConfiance {
        fournisseur: "oracle-fictif".to_owned(),
        nature: NatureFournisseur::Oracle,
        documents: 0,
        manuels: 0,
        courbe: BTreeMap::default(),
        elevees_code: Mesure {
            reussis: 8,
            total: 10,
        },
        elevees_humain: Mesure::default(),
        moyennes: Mesure {
            reussis: 9,
            total: 10,
        },
        par_scenario: BTreeMap::default(),
        structures_elevees: BTreeSet::default(),
        structures_elevees_en_echec: BTreeSet::default(),
        raisons: BTreeMap::default(),
        equilibre: Mesure::default(),
        avertissement: AVERTISSEMENT,
    };
    assert!(r.inversion(), "80 % d'élevé contre 90 % de moyen");
    r.elevees_code = Mesure {
        reussis: 9,
        total: 10,
    };
    assert!(!r.inversion(), "à égalité : pas d'inversion");
    r.elevees_code = Mesure {
        reussis: 91,
        total: 100,
    };
    assert!(!r.inversion());
    r.elevees_code = Mesure::default();
    assert!(!r.inversion(), "rien à comparer");
}

#[tokio::test]
async fn la_taille_du_jeu_est_celle_de_ses_structures() {
    // 38 documents par structure : plus de 300 « élevé » de classe code (des propositions), mais
    // seulement huit structures indépendantes (deux scénarios x quatre types de pièce).
    let r = evaluer_scenarios(
        &SN,
        GRAINE,
        38,
        ParametresConfiance::default(),
        &[Scenario::HistoriqueStable, Scenario::CoordonneesConnues],
    )
    .await
    .unwrap();
    assert!(r.elevees_code.total >= 300, "{:?}", r.elevees_code);
    let e = r.echantillon_elevees();
    assert_eq!((e.unites, e.echecs), (8, 0), "{:?}", r.structures_elevees);
    // 0 échec sur 8 structures : borne haute de 31 % : le jeu ne peut pas conclure à 3 %, malgré
    // plus de 300 propositions.
    assert_eq!(r.verdict(), Verdict::Insuffisant);
    assert!(e.borne_haute() > 0.3 && e.borne_haute() < 0.32);
    // 99 unités indépendantes sans échec seraient nécessaires (`L4.md:394`) : 91 manquent.
    assert_eq!(e.unites_manquantes(3), Some(91));
}

#[tokio::test]
async fn un_controle_de_montant_affaibli_fait_monter_les_corrections_au_niveau_eleve() {
    for dossier in dossiers() {
        let sain = calibrer(dossier, 3, ParametresConfiance::default()).await;
        assert_eq!(sain.elevees_code.echecs(), 0);
        // Même règle, facteur de 1 000 000 écarts-types : aucun montant n'est jamais anormal. Le
        // montant lu 10 fois trop grand (de façon cohérente) devient un « élevé » inexact.
        let faible = ParametresConfiance {
            montant: ParametresMontant::nouveaux(10, Decimal::from(1_000_000), 30).unwrap(),
        };
        let degrade = calibrer(dossier, 3, faible).await;
        assert!(
            degrade.elevees_code.echecs() > sain.elevees_code.echecs(),
            "{:?}",
            degrade.elevees_code
        );
        assert!(
            degrade.echantillon_elevees().echecs >= 4,
            "une par type de pièce"
        );
        assert_eq!(degrade.verdict(), Verdict::NonAtteint);
        // Les scénarios ne sont plus conformes : la mesure de conformité le voit aussi.
        let ps = &degrade.par_scenario[Scenario::MontantReecritCoherent.nom()];
        assert_eq!(ps.conforme.reussis, 0);
        // La comparaison élevé/moyen voit la dégradation : l'élevé de classe code (montant
        // réécrit devenu « élevé ») est devenu moins exact que le moyen, qui a perdu ses cas faux.
        assert!(degrade.elevees_code.pourcent() < sain.elevees_code.pourcent());
        assert!(!sain.inversion());
        assert!(
            degrade.inversion(),
            "{:?} {:?}",
            degrade.elevees_code,
            degrade.moyennes
        );
    }
}

#[tokio::test]
async fn l_equilibre_et_l_exactitude_detectent_une_ligne_perdue_ou_une_valeur_fausse() {
    let dossier = &ZZ;
    let d = generer(dossier, GRAINE, 0).unwrap();
    let oracle = Oracle::new(dossier, std::slice::from_ref(&d), Vec::new()).unwrap();
    let Resultat::Propose(p) = Harnais::new(dossier).proposer(&oracle, &d).await.unwrap() else {
        panic!("l'oracle parfait propose");
    };
    assert!(p.est_equilibree());
    assert!(est_exacte(dossier, &p, &d.verite));

    let mut perdue = (*p).clone();
    perdue.lignes.pop();
    assert!(!perdue.est_equilibree(), "une ligne perdue déséquilibre");
    assert!(!est_exacte(dossier, &perdue, &d.verite));

    let mut ttc = (*p).clone();
    ttc.ttc += Decimal::ONE;
    assert!(!est_exacte(dossier, &ttc, &d.verite));

    let mut journal = (*p).clone();
    journal.journal = evals_ia::generateur::generer(dossier, GRAINE, 1)
        .unwrap()
        .verite
        .journal;
    if journal.journal != p.journal {
        assert!(!est_exacte(dossier, &journal, &d.verite));
    }

    // Une autre vérité (autre document) n'est pas la bonne.
    let autre = generer(dossier, GRAINE, 4).unwrap();
    assert!(!est_exacte(dossier, &p, &autre.verite));
}

#[test]
fn les_niveaux_attendus_couvrent_les_trois_niveaux() {
    let niveaux: std::collections::BTreeSet<_> =
        Scenario::TOUS.iter().map(|s| s.niveau_attendu()).collect();
    assert_eq!(
        niveaux,
        [Niveau::Faible, Niveau::Moyen, Niveau::Eleve]
            .into_iter()
            .collect()
    );
}
