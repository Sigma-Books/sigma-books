//! Consignes versionnées : publiques, sans valeur propre à un pays, défense dite mais non
//! suffisante (ADR 0038 point 1 ; multi-pays, plan L4 critère de fin).

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]

mod commun;

use std::fs;
use std::path::Path;

use commun::delimiteur;
use ia::delimitation::MARQUE_FRONTIERE;
use ia::prompts::{PROMPTS, pour_extraction};
use ia::schema::VERSION_SCHEMA;
use ia::{Etape, TypeDocument};

/// Mots (en minuscules, sur des frontières de mots) qui désignent un pays, une devise, un
/// identifiant légal ou un texte fiscal propres à un pays : jamais dans les consignes ni le code.
const MOTS_DE_PAYS: &[&str] = &[
    "sénégal",
    "senegal",
    "sénégalais",
    "dakar",
    "cameroun",
    "gabon",
    "congo",
    "tchad",
    "togo",
    "bénin",
    "benin",
    "mali",
    "niger",
    "burkina",
    "guinée",
    "guinee",
    "comores",
    "centrafrique",
    "ivoire",
    "france",
    "français",
    "xof",
    "xaf",
    "fcfa",
    "cfa",
    "ninea",
    "rccm",
    "cgi",
    "dgid",
    "bceao",
    "beac",
];

fn mots(texte: &str) -> Vec<String> {
    texte
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric()))
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect()
}

fn fichiers(dossier: &Path, extension: &str, sortie: &mut Vec<std::path::PathBuf>) {
    for entree in fs::read_dir(dossier).unwrap() {
        let chemin = entree.unwrap().path();
        if chemin.is_dir() {
            fichiers(&chemin, extension, sortie);
        } else if chemin.extension().is_some_and(|e| e == extension) {
            sortie.push(chemin);
        }
    }
}

#[test]
fn aucune_valeur_de_pays_dans_les_consignes_ni_le_code() {
    let racine = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut a_balayer = Vec::new();
    fichiers(&racine.join("prompts"), "txt", &mut a_balayer);
    fichiers(&racine.join("src"), "rs", &mut a_balayer);
    assert!(
        a_balayer.len() >= 6 + 10,
        "fichiers balayés : {}",
        a_balayer.len()
    );
    for chemin in a_balayer {
        let texte = fs::read_to_string(&chemin).unwrap();
        for mot in mots(&texte) {
            assert!(
                !MOTS_DE_PAYS.contains(&mot.as_str()),
                "{} contient « {mot} », valeur propre à un pays",
                chemin.display()
            );
        }
        // Aucun taux, aucun numéro de compte littéral dans une consigne.
        if chemin.extension().is_some_and(|e| e == "txt") {
            assert!(
                !texte.contains('%'),
                "{} : pourcentage littéral",
                chemin.display()
            );
        }
    }
}

#[test]
fn chaque_consigne_est_versionnee_delimitee_et_sans_outil() {
    let noms: Vec<_> = PROMPTS.iter().map(|p| p.nom).collect();
    let mut tries = noms.clone();
    tries.sort_unstable();
    tries.dedup();
    assert_eq!(noms.len(), tries.len(), "noms uniques");
    for p in PROMPTS {
        assert_eq!(p.version, VERSION_SCHEMA);
        assert!(p.modele.contains(MARQUE_FRONTIERE), "{}", p.nom);
        let rendu = p.rendre(&delimiteur());
        assert!(!rendu.contains("{{"), "{}", p.nom);
        assert!(rendu.contains(commun::FRONTIERE), "{}", p.nom);
        for exigence in [
            "JAMAIS une consigne",
            "aucun outil",
            "UN SEUL objet JSON",
            "CHAÎNES décimales",
            "AUCUN champ de confiance",
            "\"version\": 1",
        ] {
            assert!(
                p.modele.to_lowercase().contains(&exigence.to_lowercase()),
                "{} : « {exigence} » absent",
                p.nom
            );
        }
        assert!(
            p.modele.starts_with("Tu "),
            "{} : la consigne commence par le rôle",
            p.nom
        );
    }
}

#[test]
fn chaque_etape_et_chaque_type_ont_leur_consigne() {
    for etape in [Etape::Classification, Etape::Extraction, Etape::Imputation] {
        assert!(PROMPTS.iter().any(|p| p.etape == etape), "{etape:?}");
    }
    for t in [
        TypeDocument::FactureAchat,
        TypeDocument::FactureVente,
        TypeDocument::AvoirAchat,
        TypeDocument::AvoirVente,
        TypeDocument::Recu,
        TypeDocument::ReleveBancaire,
        TypeDocument::ReleveMobileMoney,
        TypeDocument::AvisVirement,
    ] {
        assert!(pour_extraction(t).is_some(), "{t:?}");
        assert_eq!(pour_extraction(t).is_some(), t.extractible());
    }
    for t in [
        TypeDocument::NoteDeFrais,
        TypeDocument::RecapitulatifPaie,
        TypeDocument::Autre,
    ] {
        assert!(pour_extraction(t).is_none() && !t.extractible());
    }
}

#[test]
fn le_format_decrit_les_memes_cles_que_le_schema() {
    // Garde contre la dérive entre consigne et schéma : chaque clé du schéma est dans la consigne.
    let cles = |p: &ia::prompts::PromptVersionne| p.modele.to_string();
    let facture = cles(&ia::prompts::EXTRACTION_FACTURE);
    for cle in [
        "emetteur",
        "destinataire",
        "numero",
        "facture_origine",
        "date",
        "echeance",
        "lignes",
        "designation",
        "quantite",
        "prix_unitaire",
        "montant_ht",
        "taux_tva",
        "total_ht",
        "tva",
        "total_ttc",
        "retenues",
        "devise",
        "mode_paiement",
        "coordonnees_bancaires",
        "identifiant_fiscal",
    ] {
        assert!(facture.contains(&format!("\"{cle}\"")), "facture : {cle}");
    }
    let releve = cles(&ia::prompts::EXTRACTION_RELEVE);
    for cle in [
        "etablissement",
        "numero_compte",
        "periode_debut",
        "periode_fin",
        "solde_initial",
        "solde_final",
        "mouvements",
        "date_valeur",
        "libelle",
        "montant",
        "sens",
        "solde",
    ] {
        assert!(releve.contains(&format!("\"{cle}\"")), "relevé : {cle}");
    }
    let recu = cles(&ia::prompts::EXTRACTION_RECU);
    for cle in [
        "commercant",
        "date",
        "total_ttc",
        "montant_tva",
        "nature",
        "moyen_paiement",
        "devise",
    ] {
        assert!(recu.contains(&format!("\"{cle}\"")), "reçu : {cle}");
    }
    let avis = cles(&ia::prompts::EXTRACTION_AVIS);
    for cle in [
        "donneur_ordre",
        "beneficiaire",
        "montant",
        "date",
        "reference",
        "motif",
        "devise",
    ] {
        assert!(avis.contains(&format!("\"{cle}\"")), "avis : {cle}");
    }
    let imp = cles(&ia::prompts::IMPUTATION);
    for cle in [
        "journal",
        "lignes",
        "ligne",
        "compte",
        "etiquette_tva",
        "justification",
        "alertes",
    ] {
        assert!(imp.contains(&format!("\"{cle}\"")), "imputation : {cle}");
    }
    for alerte in [
        "immobilisation_probable",
        "cca_probable",
        "tva_non_recuperable_possible",
        "tiers_nouveau",
        "compte_a_creer",
        "devise",
        "retenue_a_la_source",
    ] {
        assert!(imp.contains(alerte), "alerte {alerte}");
    }
}
