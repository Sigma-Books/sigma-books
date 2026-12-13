//! Données de protection des données personnelles (ADR 0036 point 3) : paquet SN embarqué,
//! pays factice ZZ, refus des données mal sourcées, sélection par date, immuabilité.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use fiscal::{ErreurFiscale, ProtectionDonnees, RegistreProtection};
use sha2::{Digest, Sha256};
use time::macros::date;

const ZZ_2026: &str = include_str!("fixtures/protection/zz/2026.1/protection-donnees.toml");
const ZZ_2027: &str = include_str!("fixtures/protection/zz/2027.1/protection-donnees.toml");
const SN: &str = include_str!("../data/protection/sn/2026.1/protection-donnees.toml");

fn zz() -> RegistreProtection {
    RegistreProtection::depuis_versions(vec![
        ProtectionDonnees::depuis_texte(ZZ_2026).unwrap(),
        ProtectionDonnees::depuis_texte(ZZ_2027).unwrap(),
    ])
    .unwrap()
}

#[test]
fn le_paquet_sn_est_charge_avec_ses_sources() {
    let r = RegistreProtection::officiel().unwrap();
    let sn = r.applicable("SN", date!(2026 - 12 - 13)).unwrap();
    assert_eq!(sn.identifiant(), "sn-protection-2026.1");
    assert!(sn.stockage_territoire());
    let stockage = sn.stockage_factures.as_ref().unwrap();
    assert_eq!(
        (stockage.source.document.as_str(), stockage.source.page),
        ("cgi-sn-2025-01", 311)
    );
    let formalites = sn.formalites_transfert.as_ref().unwrap();
    assert_eq!(formalites.source.reference, "art. 49 à 51");
    assert!(sn.autorite.is_some() && sn.loi.is_some());
    // Aucune durée sourcée dans les textes lus : la donnée est absente, pas supposée.
    assert!(sn.retention_traitement.is_none());
    // Avant la date d'effet, ou pour un pays sans données : aucune base légale connue.
    assert!(r.applicable("SN", date!(2024 - 12 - 31)).is_none());
    assert!(r.applicable("ZZ", date!(2026 - 12 - 13)).is_none());
}

#[test]
fn le_pays_factice_suit_les_versions_datees() {
    let r = zz();
    assert!(r.applicable("ZZ", date!(2025 - 12 - 31)).is_none());
    let v1 = r.applicable("ZZ", date!(2026 - 06 - 01)).unwrap();
    assert!(v1.stockage_territoire());
    assert_eq!(v1.retention_traitement.as_ref().unwrap().jours, 30);
    let v2 = r.applicable("ZZ", date!(2027 - 01 - 01)).unwrap();
    assert_eq!(v2.version(), "2027.1");
    assert!(!v2.stockage_territoire());
    // Une donnée absente de la version vaut « pas d'exigence connue ».
    assert!(v2.autorite.is_none());
}

#[test]
fn les_donnees_mal_sourcees_sont_refusees() {
    let charger = ProtectionDonnees::depuis_texte;
    // Page hors de la plage du document.
    let faux = ZZ_2026.replacen("page = 4", "page = 11", 1);
    assert!(matches!(
        charger(&faux),
        Err(ErreurFiscale::Page { page: 11, .. })
    ));
    // Document inconnu.
    let faux = ZZ_2026.replacen("[loi]", "[loi]\ndocument = \"fantome\"", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::Document(_))));
    // Référence vide.
    let faux = ZZ_2026.replacen("reference = \"art. 9\"", "reference = \" \"", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::SansSource(_))));
    // Texte vide, durée nulle, champ inconnu, pays, version, date.
    let faux = ZZ_2026.replacen("Autorité factice de ZZ.", "", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::SansLibelle(_))));
    let faux = ZZ_2026.replacen("jours = 30", "jours = 0", 1);
    assert!(matches!(
        charger(&faux),
        Err(ErreurFiscale::Incoherente { .. })
    ));
    let faux = ZZ_2026.replacen("version = ", "inconnu = 1\nversion = ", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::Syntaxe(_))));
    let faux = ZZ_2026.replacen("pays = \"ZZ\"", "pays = \"zz\"", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::Pays(_))));
    let faux = ZZ_2026.replacen("version = \"2026.1\"", "version = \"26\"", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::Version(_))));
    let faux = ZZ_2026.replacen("2026-01-01", "2026-13-01", 1);
    assert!(matches!(charger(&faux), Err(ErreurFiscale::Date(_))));
    // Deux documents : la source doit nommer le sien.
    let deux = format!(
        "{SN}\n[[document]]\nid = \"autre\"\ntitre = \"Autre\"\npages_min = 1\npages_max = 2\n"
    );
    assert!(ProtectionDonnees::depuis_texte(&deux).is_ok());
    let sans_nom = ZZ_2026.replacen(
        "[[document]]",
        "[[document]]\nid = \"deux\"\ntitre = \"d\"\npages_min = 1\npages_max = 2\n\n[[document]]",
        1,
    );
    assert!(charger(&sans_nom).is_err());
}

#[test]
fn deux_versions_du_meme_pays_ne_se_chevauchent_pas() {
    let a = ProtectionDonnees::depuis_texte(ZZ_2026).unwrap();
    assert!(matches!(
        RegistreProtection::depuis_versions(vec![a.clone(), a.clone()]),
        Err(ErreurFiscale::VersionEnDouble(_))
    ));
    let meme_jour = ZZ_2027.replacen("2027-01-01", "2026-01-01", 1);
    assert!(matches!(
        RegistreProtection::depuis_versions(vec![
            a,
            ProtectionDonnees::depuis_texte(&meme_jour).unwrap()
        ]),
        Err(ErreurFiscale::DateEffetEnDouble { .. })
    ));
}

/// Chaque version publiée est figée : `data/protection/EMPREINTES` (SHA-256), et chaque version du
/// disque est embarquée. Modifier une version publiée échoue ici : une correction est une nouvelle
/// version (ADR 0030 point 3).
#[test]
fn les_versions_publiees_sont_figees_et_embarquees() {
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/protection");
    let figees = fs::read_to_string(racine.join("EMPREINTES")).unwrap();
    let mut sur_disque = Vec::new();
    for pays in fs::read_dir(&racine).unwrap() {
        let pays = pays.unwrap().path();
        if !pays.is_dir() {
            continue;
        }
        for v in fs::read_dir(&pays).unwrap() {
            let v = v.unwrap().path();
            let fichiers: Vec<_> = fs::read_dir(&v)
                .unwrap()
                .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(fichiers, ["protection-donnees.toml"], "{}", v.display());
            let relatif = format!(
                "{}/{}/protection-donnees.toml",
                pays.file_name().unwrap().to_string_lossy(),
                v.file_name().unwrap().to_string_lossy()
            );
            let octets = fs::read(v.join("protection-donnees.toml")).unwrap();
            let empreinte = Sha256::digest(&octets)
                .iter()
                .fold(String::new(), |mut t, o| {
                    write!(t, "{o:02x}").unwrap();
                    t
                });
            assert!(
                figees
                    .lines()
                    .any(|l| l == format!("{empreinte}  {relatif}")),
                "{relatif} : empreinte absente ou différente de EMPREINTES"
            );
            sur_disque.push(relatif);
        }
    }
    assert_eq!(figees.lines().count(), sur_disque.len());
    // Tout ce qui est sur disque est dans le registre officiel.
    let officiel = RegistreProtection::officiel().unwrap();
    assert_eq!(officiel.versions_du_pays("SN").count(), 1);
    assert_eq!(
        SN,
        fs::read_to_string(racine.join("sn/2026.1/protection-donnees.toml")).unwrap()
    );
}
