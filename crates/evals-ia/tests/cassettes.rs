//! Cassettes versionnées : rejeu sans réseau ni clé, dérive détectée, donnée non synthétique
//! refusée.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::fs;
use std::path::PathBuf;

use commun::{SN, ZZ};
use evals_ia::ErreurEvals;
use evals_ia::cassette::{
    DOCUMENTS_DE_REFERENCE, FichierCassette, GRAINE_DE_REFERENCE, OCTETS_MAX,
    enregistrer_le_jeu_de_reference,
};
use evals_ia::dossier::Dossier;
use evals_ia::generateur::generer_jeu;
use evals_ia::harnais::Harnais;
use evals_ia::mesure::NatureFournisseur;
use ia::{Cassette, ErreurFournisseur};

fn fichier(pays: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ia/evals/cassettes")
        .join(format!("synthetique-{}-v1.json", pays.to_lowercase()))
}

fn cas() -> [(&'static str, &'static Dossier); 2] {
    [("SN", &SN), ("ZZ", &ZZ)]
}

#[tokio::test]
async fn la_cassette_versionnee_se_rejoue_sans_reseau_et_donne_cent_pour_cent() {
    for (pays, dossier) in cas() {
        let octets = fs::read(fichier(pays)).unwrap();
        let f = FichierCassette::lire(&octets).unwrap();
        assert_eq!(f.pays, pays);
        assert_eq!(f.graine, GRAINE_DE_REFERENCE);
        assert_eq!(f.documents, DOCUMENTS_DE_REFERENCE);
        let jeu = generer_jeu(dossier, f.graine, f.documents).unwrap();
        // Trois exécutions rejouées : la même cassette sert chaque passe.
        for _ in 0..3 {
            let r = Harnais::new(dossier)
                .executer(
                    &f.rejoueur(),
                    &f.nom_de_mesure(),
                    f.nature_de_mesure(),
                    &jeu,
                )
                .await
                .unwrap();
            assert_eq!(r.fournisseur, "rejeu:oracle-fictif");
            assert!(!r.mesure_un_modele());
            assert_eq!(r.documents, DOCUMENTS_DE_REFERENCE);
            assert_eq!(r.replis_manuels, 0, "{r:?}");
            assert_eq!(r.sous_le_seuil(), Vec::<&str>::new(), "{r:?}");
        }
    }
}

/// Dérive : le fichier versionné est exactement ce que produit l'enregistrement d'aujourd'hui.
/// En cas d'échec : `cargo run -p evals-ia -- enregistrer <PAYS> crates/ia/evals/cassettes/…`.
#[tokio::test]
async fn la_cassette_versionnee_est_celle_que_l_on_enregistrerait_aujourd_hui() {
    for (pays, dossier) in cas() {
        let attendu = enregistrer_le_jeu_de_reference(dossier).await.unwrap();
        let versionne = fs::read(fichier(pays)).unwrap();
        assert_eq!(
            versionne,
            attendu.en_octets().unwrap(),
            "cassette {pays} périmée : réenregistrer (voir le commentaire du test)"
        );
    }
}

#[tokio::test]
async fn un_rejeu_sur_un_autre_jeu_est_une_cassette_perimee_pas_un_echec_du_modele() {
    let f = FichierCassette::lire(&fs::read(fichier("ZZ")).unwrap()).unwrap();
    let autre = generer_jeu(&ZZ, f.graine + 1, 3).unwrap();
    let e = Harnais::new(&ZZ)
        .executer(
            &f.rejoueur(),
            &f.nom_de_mesure(),
            f.nature_de_mesure(),
            &autre,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::CassettePerimee)
    ));
}

#[tokio::test]
async fn le_bruit_change_les_images_donc_les_empreintes() {
    let f = FichierCassette::lire(&fs::read(fichier("ZZ")).unwrap()).unwrap();
    let jeu = generer_jeu(&ZZ, f.graine, f.documents).unwrap();
    let e = Harnais::new(&ZZ)
        .avec_bruit(10)
        .executer(
            &f.rejoueur(),
            &f.nom_de_mesure(),
            f.nature_de_mesure(),
            &jeu,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        e,
        ErreurEvals::Fournisseur(ErreurFournisseur::CassettePerimee)
    ));
}

fn cassette_zz() -> FichierCassette {
    FichierCassette::lire(&fs::read(fichier("ZZ")).unwrap()).unwrap()
}

fn refus(f: &FichierCassette) -> String {
    match FichierCassette::lire(&f.en_octets().unwrap()) {
        Err(ErreurEvals::Cassette(m)) => m,
        autre => panic!("refus attendu, obtenu {autre:?}"),
    }
}

#[test]
fn une_reponse_modifiee_a_la_main_est_refusee() {
    let mut f = cassette_zz();
    f.cassette.entrees[0].reponse = f.cassette.entrees[0]
        .reponse
        .replace("lisible", "illisible");
    assert!(refus(&f).contains("altéré"));
}

#[test]
fn des_prompts_modifies_depuis_l_enregistrement_perimment_la_cassette() {
    let mut f = cassette_zz();
    f.empreinte_prompts = "0".repeat(64);
    assert!(refus(&f).contains("prompts"));
}

#[test]
fn un_generateur_modifie_perime_la_cassette() {
    let mut f = cassette_zz();
    f.generateur += 1;
    assert!(refus(&f).contains("générateur"));
}

#[test]
fn le_format_inconnu_et_les_champs_inconnus_sont_refuses() {
    let mut f = cassette_zz();
    f.format = 2;
    assert!(refus(&f).contains("format"));
    let mut v: serde_json::Value =
        serde_json::from_slice(&cassette_zz().en_octets().unwrap()).unwrap();
    v["cle_api"] = "x".into();
    assert!(FichierCassette::lire(&serde_json::to_vec(&v).unwrap()).is_err());
    assert!(FichierCassette::lire(&vec![b' '; OCTETS_MAX + 1]).is_err());
}

#[test]
fn une_donnee_non_synthetique_n_entre_jamais_dans_une_cassette() {
    let f = cassette_zz();
    let derniere_extraction = f
        .cassette
        .entrees
        .iter()
        .position(|e| e.etape == ia::Etape::Extraction)
        .unwrap();
    let cas = [
        (
            "\"identifiant_fiscal\":\"SYNTH-",
            "\"identifiant_fiscal\":\"1234567-",
        ),
        ("SYNTH\"", "SARL\""),
    ];
    for (de, vers) in cas {
        let mut c: Cassette = f.cassette.clone();
        assert!(c.entrees[derniere_extraction].reponse.contains(de), "{de}");
        c.entrees[derniere_extraction].reponse =
            c.entrees[derniere_extraction].reponse.replacen(de, vers, 1);
        let e =
            FichierCassette::nouveau(c, 1, 1, "ZZ", "x", NatureFournisseur::Oracle).unwrap_err();
        assert!(matches!(e, ErreurEvals::Cassette(m) if m.contains("non synthétique")));
    }
    let mut c = f.cassette.clone();
    c.entrees[0].reponse = r#"{"contact":"nom@exemple.test"}"#.to_owned();
    assert!(FichierCassette::nouveau(c, 1, 1, "ZZ", "x", NatureFournisseur::Oracle).is_err());
}

#[test]
fn le_fichier_ne_porte_ni_cle_ni_requete() {
    for pays in ["SN", "ZZ"] {
        let texte = fs::read_to_string(fichier(pays)).unwrap().to_lowercase();
        for interdit in [
            "api_key",
            "apikey",
            "authorization",
            "bearer",
            "secret",
            "password",
            "sk-",
        ] {
            assert!(!texte.contains(interdit), "{pays} : {interdit}");
        }
    }
}
