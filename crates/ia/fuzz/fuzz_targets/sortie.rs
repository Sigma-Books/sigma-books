//! Validateurs de sortie du modèle sur des octets quelconques (menace F5.2, ADR 0038 point 2) :
//! aucune panique, aucun dépassement de pile ; une sortie acceptée est un objet JSON et respecte toutes les bornes
//! reçues, ses comptes, journaux et étiquettes sont des candidats, ses textes sont conformes.
//!
//! Entrée : le premier octet choisit le validateur (type de document ou imputation), les trois
//! suivants les bornes (taille, profondeur, texte), le reste est la sortie du modèle.

#![no_main]
#![forbid(unsafe_code)]

use ia::valeurs::CodeDevise;
use ia::schema::Extraction;
use ia::{
    CandidatsImputation, ContexteSortie, DeviseConnue, LimitesSortie, TypeDocument,
    valider_classification, valider_extraction, valider_imputation,
};
use libfuzzer_sys::fuzz_target;

fn conforme(texte: &str, max: usize) -> bool {
    texte.chars().count() <= max && !texte.chars().any(char::is_control)
}

/// Une sortie acceptée est UN objet JSON (jamais un tableau lu comme une structure).
fn est_un_objet(sortie: &[u8]) -> bool {
    sortie.iter().find(|o| !o.is_ascii_whitespace()) == Some(&b'{')
}

fuzz_target!(|octets: &[u8]| {
    let [choix, taille, profondeur, texte, sortie @ ..] = octets else {
        return;
    };
    let limites = LimitesSortie {
        taille_max_octets: (usize::from(*taille) + 1) * 64,
        profondeur_max: usize::from(*profondeur) % 16 + 1,
        lignes_max: 8,
        mouvements_max: 16,
        lignes_tva_max: 4,
        retenues_max: 4,
        coordonnees_max: 3,
        alertes_max: 7,
        texte_max: usize::from(*texte) % 64 + 1,
        justification_max: 120,
    };
    let (Some(eur), Some(zzd)) = (CodeDevise::new("EUR"), CodeDevise::new("ZZD")) else {
        return;
    };
    let Ok(contexte) = ContexteSortie::new(
        eur.clone(),
        vec![
            DeviseConnue { code: eur, decimales: 2 },
            DeviseConnue { code: zzd, decimales: 0 },
        ],
    ) else {
        return;
    };
    let candidats = CandidatsImputation::new(
        ["6010", "6020", "4010"].map(str::to_owned),
        ["AC", "OD"].map(str::to_owned),
        ["tva_a"].map(str::to_owned),
        2,
    );
    let types = [
        TypeDocument::FactureAchat,
        TypeDocument::FactureVente,
        TypeDocument::AvoirAchat,
        TypeDocument::AvoirVente,
        TypeDocument::Recu,
        TypeDocument::ReleveBancaire,
        TypeDocument::ReleveMobileMoney,
        TypeDocument::AvisVirement,
    ];
    match *choix % 8 {
        0 => {
            if let Ok(s) = valider_classification(sortie, &limites) {
                assert!(sortie.len() <= limites.taille_max_octets && est_un_objet(sortie));
                assert_eq!(s.valeur().version, 1);
            }
        }
        1 => {
            if let Ok(s) = valider_imputation(sortie, &limites, &candidats) {
                assert!(sortie.len() <= limites.taille_max_octets && est_un_objet(sortie));
                let i = s.valeur();
                assert!(i.lignes.len() <= limites.lignes_max);
                assert!(i.alertes.len() <= limites.alertes_max);
                if let Some(j) = &i.journal {
                    assert!(j == "AC" || j == "OD");
                }
                let mut vues = Vec::new();
                for l in &i.lignes {
                    assert!(l.ligne < 2 && !vues.contains(&l.ligne));
                    vues.push(l.ligne);
                    if let Some(c) = &l.compte {
                        assert!(["6010", "6020", "4010"].contains(&c.as_str()));
                    }
                    if let Some(e) = &l.etiquette_tva {
                        assert_eq!(e, "tva_a");
                    }
                }
                if let Some(j) = &i.justification {
                    assert!(conforme(j.as_str(), limites.justification_max));
                }
            }
        }
        n => {
            let attendu = types[usize::from(n - 2)];
            if let Ok(s) = valider_extraction(sortie, attendu, &limites, &contexte) {
                assert!(sortie.len() <= limites.taille_max_octets && est_un_objet(sortie));
                match s.valeur() {
                    Extraction::Facture(f) => {
                        assert!(f.lignes.len() <= limites.lignes_max);
                        assert!(f.tva.len() <= limites.lignes_tva_max);
                        assert!(f.coordonnees_bancaires.len() <= limites.coordonnees_max);
                        for c in &f.coordonnees_bancaires {
                            assert!(conforme(c.as_str(), limites.texte_max));
                        }
                        if let Some(n) = &f.numero {
                            assert!(conforme(n.as_str(), limites.texte_max));
                        }
                    }
                    Extraction::Releve(r) => {
                        assert!(r.mouvements.len() <= limites.mouvements_max);
                    }
                    Extraction::Recu(_) | Extraction::AvisVirement(_) => {}
                }
            }
        }
    }
});
