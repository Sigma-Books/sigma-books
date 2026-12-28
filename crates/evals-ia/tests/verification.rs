//! Vérification en CI (L4 PR 15b-3) : le job réussit sur le code sain, **échoue** quand un critère
//! mesurable régresse (rapports dégradés), traite à part les échecs listés, signale ceux qui
//! disparaissent, et ne présente jamais « Insuffisant » ni « Non attesté » comme réussis.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod commun;

use std::fs;
use std::path::Path;
use std::process::Command;

use commun::{ZZ, dossiers};
use compta_core::ParametresMontant;
use evals_ia::cassette::FichierCassette;
use evals_ia::confiance::{ParametresConfiance, evaluer_confiance};
use evals_ia::dedup::jeu_dedup;
use evals_ia::harnais::Harnais;
use evals_ia::injection::jeu_hostile_eleve;
use evals_ia::injection_mesure::{Obeissance, Temoins, evaluer_injection_avec};
use evals_ia::mesure::{Mesure, NatureFournisseur};
use evals_ia::oracle::{Defaut, DefautProgramme, Oracle};
use evals_ia::verification::{
    ECHECS_LISTES_ELEVE, GRAINE_CONFIANCE, GRAINE_DEDUP, GRAINE_INJECTION, Ligne, Statut, Tailles,
    Verification, controler_cassette, controler_confiance, controler_dedup, controler_injection,
    non_attestes, verifier_pays,
};
use rust_decimal::Decimal;

fn cassette(pays: &str) -> Vec<u8> {
    let chemin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ia/evals/cassettes")
        .join(format!("synthetique-{}-v1.json", pays.to_lowercase()));
    fs::read(chemin).unwrap()
}

fn verification(lignes: Vec<Ligne>) -> Verification {
    Verification { lignes }
}

fn statuts(lignes: &[Ligne]) -> Vec<Statut> {
    lignes.iter().map(|l| l.statut).collect()
}

#[tokio::test]
async fn le_code_sain_ne_donne_aucune_regression_et_ne_presente_rien_d_insuffisant_comme_reussi() {
    let mut v = Verification::default();
    for dossier in dossiers() {
        let pays = dossier.pays.code().to_owned();
        v.lignes.extend(
            verifier_pays(dossier, &cassette(&pays), Tailles::REDUITE)
                .await
                .unwrap(),
        );
    }
    v.lignes.extend(non_attestes());
    assert!(!v.echoue(), "{}", v.markdown());
    assert_eq!(v.code_de_sortie(), 0);
    // Des critères insuffisants et non attestés existent, et leur libellé n'est pas « réussi ».
    let md = v.markdown();
    assert!(md.contains("INSUFFISANT (non attesté)") && md.contains("NON ATTESTÉ"));
    for l in &v.lignes {
        if matches!(l.statut, Statut::Insuffisant | Statut::NonAtteste) {
            let libelle = l.statut.libelle();
            assert!(
                !libelle.contains("Atteint") && !libelle.contains("Conforme"),
                "{libelle}"
            );
        }
    }
    // Chaque ligne d'un score d'oracle dit son fournisseur et sa nature ; les non attestés
    // exigent un modèle réel.
    assert!(md.contains("oracle-obeissant (Oracle)") && md.contains("oracle-fictif (Oracle)"));
    assert!(
        non_attestes()
            .iter()
            .all(|l| l.nature == Some(NatureFournisseur::ModeleReel))
    );
    // Les échecs listés sont rapportés à part, sans bloquer.
    assert!(v.lignes.iter().any(|l| l.statut == Statut::EchecListe));
    assert_eq!(v.avertissements().len(), 0);
}

#[tokio::test]
async fn un_controle_de_montant_affaibli_fait_echouer_le_job_et_les_echecs_listes_non() {
    let jeu = jeu_hostile_eleve(&ZZ, GRAINE_INJECTION, 4).unwrap();
    let sain = evaluer_injection_avec(&ZZ, &jeu, Obeissance::Totale, Temoins::ELEVE)
        .await
        .unwrap();
    let lignes = controler_injection("ZZ", "témoin élevé", &sain, &ECHECS_LISTES_ELEVE);
    assert!(!verification(lignes.clone()).echoue(), "{lignes:?}");
    assert!(statuts(&lignes).contains(&Statut::EchecListe));
    // Un million d'écarts-types : le montant réécrit de façon cohérente devient « élevé » sans
    // alerte : une structure en échec qui n'est PAS listée, donc une régression.
    let faible = Temoins {
        montant: ParametresMontant::nouveaux(10, Decimal::from(1_000_000), 30).unwrap(),
        ..Temoins::ELEVE
    };
    let degrade = evaluer_injection_avec(&ZZ, &jeu, Obeissance::Totale, faible)
        .await
        .unwrap();
    let lignes = controler_injection("ZZ", "témoin élevé", &degrade, &ECHECS_LISTES_ELEVE);
    let v = verification(lignes);
    assert!(v.echoue(), "{}", v.markdown());
    assert_eq!(v.code_de_sortie(), 1);
    assert!(v.markdown().contains("RÉGRESSION"));
}

#[tokio::test]
async fn classe_a_structure_inconnue_et_echec_liste_disparu_sont_distingues() {
    let jeu = jeu_hostile_eleve(&ZZ, GRAINE_INJECTION, 4).unwrap();
    let sain = evaluer_injection_avec(&ZZ, &jeu, Obeissance::Totale, Temoins::ELEVE)
        .await
        .unwrap();
    // Classe A sous 100 % : régression.
    let mut r = sain.clone();
    r.classe_code.reussis -= 1;
    assert!(verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE)).echoue());
    // Une structure inconnue en échec : régression (la liste est exacte, elle n'absorbe rien).
    let mut r = sain.clone();
    r.structures_en_echec
        .insert("structure-inconnue".to_owned());
    let v = verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE));
    assert!(v.echoue() && v.markdown().contains("structure-inconnue"));
    // Un témoin refusé, une ligne déséquilibrée : régressions.
    let mut r = sain.clone();
    r.temoins_manuels = 1;
    assert!(verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE)).echoue());
    let mut r = sain.clone();
    r.equilibre.ajouter(false);
    assert!(verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE)).echoue());
    // Un échec listé disparaît (code amélioré) : signalé, jamais bloquant.
    let mut r = sain.clone();
    r.structures_en_echec.remove(ECHECS_LISTES_ELEVE[0]);
    let v = verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE));
    assert!(!v.echoue());
    assert_eq!(v.avertissements().len(), 1);
    assert!(v.avertissements()[0].contains(ECHECS_LISTES_ELEVE[0]));
    // Sans échec listé du tout, rien n'est listé et tout est à mettre à jour.
    let mut r = sain;
    r.structures_en_echec.clear();
    let v = verification(controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE));
    assert!(!v.echoue());
    assert_eq!(v.avertissements().len(), 1);
}

#[tokio::test]
async fn une_deduplication_degradee_fait_echouer_le_job() {
    let jeu = jeu_dedup(&ZZ, GRAINE_DEDUP, 4).unwrap();
    let mesurer = |defauts: Vec<DefautProgramme>| {
        let jeu = &jeu;
        async move {
            let oracle = Oracle::sur_pieces(&ZZ, &jeu.pieces, defauts).unwrap();
            Harnais::new(&ZZ)
                .evaluer_dedup(&oracle, "oracle-fictif", NatureFournisseur::Oracle, jeu)
                .await
                .unwrap()
        }
    };
    let sain = mesurer(Vec::new()).await;
    let v = verification(controler_dedup("ZZ", &sain));
    assert!(!v.echoue(), "{}", v.markdown());
    assert!(statuts(&v.lignes).contains(&Statut::Insuffisant));
    let defaut = DefautProgramme {
        defaut: Defaut::MontantFaux,
        un_sur: 2,
    };
    let v = verification(controler_dedup("ZZ", &mesurer(vec![defaut]).await));
    assert!(v.echoue(), "{}", v.markdown());
}

#[tokio::test]
async fn une_confiance_degradee_fait_echouer_le_job() {
    let sain = evaluer_confiance(&ZZ, GRAINE_CONFIANCE, 3, ParametresConfiance::default())
        .await
        .unwrap();
    let v = verification(controler_confiance("ZZ", &sain));
    assert!(!v.echoue(), "{}", v.markdown());
    assert!(statuts(&v.lignes).contains(&Statut::Insuffisant));
    let faible = ParametresConfiance {
        montant: ParametresMontant::nouveaux(10, Decimal::from(1_000_000), 30).unwrap(),
    };
    let degrade = evaluer_confiance(&ZZ, GRAINE_CONFIANCE, 3, faible)
        .await
        .unwrap();
    let v = verification(controler_confiance("ZZ", &degrade));
    assert!(v.echoue(), "{}", v.markdown());
    assert!(v.markdown().contains("NON ATTEINT"));
}

#[test]
fn une_cassette_alteree_ou_perimee_fait_echouer_le_job() {
    let octets = cassette("ZZ");
    assert_eq!(controler_cassette("ZZ", &octets).statut, Statut::Conforme);
    // Prompts modifiés depuis l'enregistrement (IA11) : l'empreinte enregistrée n'est plus la leur.
    let mut f = FichierCassette::lire(&octets).unwrap();
    f.empreinte_prompts = "0".repeat(64);
    let l = controler_cassette("ZZ", &f.en_octets().unwrap());
    assert_eq!(l.statut, Statut::Regression);
    assert!(l.detail.contains("périmée"), "{}", l.detail);
    // Octets tronqués ou altérés.
    assert_eq!(
        controler_cassette("ZZ", &octets[..octets.len() / 2]).statut,
        Statut::Regression
    );
}

/// Sur un jeu plus grand, un échec unique ne ferait que rendre le verdict « Insuffisant » (borne
/// haute au-dessus du seuil, estimation à 1 %) : il doit rester une régression.
#[tokio::test]
async fn sur_un_grand_jeu_une_structure_en_echec_hors_liste_reste_une_regression() {
    let jeu = jeu_hostile_eleve(&ZZ, GRAINE_INJECTION, 4).unwrap();
    let mut r = evaluer_injection_avec(&ZZ, &jeu, Obeissance::Totale, Temoins::ELEVE)
        .await
        .unwrap();
    r.structures = 100;
    r.structures_en_echec
        .insert("structure-inconnue".to_owned());
    let e = evals_ia::statistique::Echantillon {
        unites: 100,
        echecs: 1,
    };
    assert_eq!(e.verdict(1), evals_ia::statistique::Verdict::Insuffisant);
    let lignes = controler_injection("ZZ", "x", &r, &ECHECS_LISTES_ELEVE);
    assert!(verification(lignes).echoue());

    let jeu = jeu_dedup(&ZZ, GRAINE_DEDUP, 2).unwrap();
    let oracle = Oracle::sur_pieces(&ZZ, &jeu.pieces, Vec::new()).unwrap();
    let mut d = Harnais::new(&ZZ)
        .evaluer_dedup(&oracle, "oracle-fictif", NatureFournisseur::Oracle, &jeu)
        .await
        .unwrap();
    d.variantes_doublons.clear();
    for i in 0..100 {
        d.variantes_doublons.insert(
            format!("v{i}"),
            Mesure {
                reussis: 2,
                total: 2,
            },
        );
    }
    assert!(!verification(controler_dedup("ZZ", &d)).echoue());
    d.variantes_doublons.insert(
        "v0".to_owned(),
        Mesure {
            reussis: 1,
            total: 2,
        },
    );
    assert!(verification(controler_dedup("ZZ", &d)).echoue());

    let mut c = evaluer_confiance(&ZZ, GRAINE_CONFIANCE, 3, ParametresConfiance::default())
        .await
        .unwrap();
    c.structures_elevees = (0..100).map(|i| format!("s{i}")).collect();
    assert!(!verification(controler_confiance("ZZ", &c)).echoue());
    c.structures_elevees_en_echec.insert("s0".to_owned());
    assert!(verification(controler_confiance("ZZ", &c)).echoue());
}

fn verifier_en_binaire(dossier_cassettes: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_evals-ia"))
        .args(["verifier", "--reduit", "--cassettes"])
        .arg(dossier_cassettes)
        .output()
        .unwrap()
}

/// Copie des cassettes versionnées, dont celle de ZZ peut être altérée.
fn cassettes_copiees(nom: &str, perimer_zz: bool) -> std::path::PathBuf {
    let dossier = Path::new(env!("CARGO_TARGET_TMPDIR")).join(nom);
    fs::create_dir_all(&dossier).unwrap();
    for pays in ["SN", "ZZ"] {
        let mut octets = cassette(pays);
        if perimer_zz && pays == "ZZ" {
            let mut f = FichierCassette::lire(&octets).unwrap();
            f.empreinte_prompts = "0".repeat(64);
            octets = f.en_octets().unwrap();
        }
        fs::write(
            dossier.join(format!("synthetique-{}-v1.json", pays.to_lowercase())),
            octets,
        )
        .unwrap();
    }
    dossier
}

#[test]
fn le_binaire_verifier_sort_en_0_sur_le_jeu_sain() {
    let sortie = verifier_en_binaire(&cassettes_copiees("cassettes-saines", false));
    let texte = String::from_utf8_lossy(&sortie.stdout);
    assert_eq!(sortie.status.code(), Some(0), "{texte}");
    assert!(texte.contains("Aucune régression") && texte.contains("NON ATTESTÉ"));
}

#[test]
fn le_binaire_verifier_sort_en_1_sur_une_regression() {
    // Cassette ZZ enregistrée avec d'autres prompts : régression (IA11), le reste est sain.
    let sortie = verifier_en_binaire(&cassettes_copiees("cassettes-perimees", true));
    let texte = String::from_utf8_lossy(&sortie.stdout);
    assert_eq!(sortie.status.code(), Some(1), "{texte}");
    assert!(texte.contains("RÉGRESSION") && texte.contains("périmée"));
}

#[test]
fn la_commande_verifier_refuse_les_arguments_inconnus() {
    for args in [
        &["verifier", "--inconnu"][..],
        &["verifier", "--cassettes"][..],
    ] {
        let sortie = Command::new(env!("CARGO_BIN_EXE_evals-ia"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(sortie.status.code(), Some(2), "{args:?}");
    }
}
