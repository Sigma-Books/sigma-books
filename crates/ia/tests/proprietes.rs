//! Propriétés (`proptest`) des invariants de la validation (règles absolues 2, 6 ; menaces F5.2,
//! IA3, IA5) : aucune panique sur des octets quelconques, un champ inconnu refuse toujours, un
//! montant en nombre JSON refuse toujours, un compte hors candidats refuse toujours, un montant
//! en chaîne est restitué **exactement**.

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]

mod commun;

use commun::{candidats, contexte, delimiteur, limites};
use ia::schema::Extraction;
use ia::valeurs::{DepuisTexte, Montant, MontantSigne};
use ia::{
    ErreurDelimitation, ErreurSortie, NatureChamp, TypeDocument, valider_classification,
    valider_extraction, valider_imputation,
};
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn facture_avec(champ: &str, valeur: Value) -> Value {
    let mut v = json!({"version": 1, "type_document": "facture_achat", "devise": "ZZD"});
    v[champ] = valeur;
    v
}

fn extraire(v: &Value) -> Result<ia::SortieValidee<Extraction>, ErreurSortie> {
    valider_extraction(
        v.to_string().as_bytes(),
        TypeDocument::FactureAchat,
        &limites(),
        &contexte(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Aucune panique, aucun dépassement de pile : octets quelconques, trois validateurs.
    #[test]
    fn octets_quelconques_ne_font_jamais_paniquer(octets in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let l = limites();
        let _ = valider_classification(&octets, &l);
        let _ = valider_imputation(&octets, &l, &candidats());
        for t in [TypeDocument::FactureAchat, TypeDocument::Recu, TypeDocument::ReleveBancaire,
                  TypeDocument::AvisVirement, TypeDocument::NoteDeFrais] {
            let _ = valider_extraction(&octets, t, &l, &contexte());
        }
    }

    /// Une sortie qui n'est pas un objet (tableau, nombre, texte…) est toujours refusée : `serde`
    /// lirait sinon un tableau comme une structure (défaut trouvé par la CI de la PR 6a).
    #[test]
    fn une_sortie_qui_n_est_pas_un_objet_est_toujours_refusee(
        elements in proptest::collection::vec(
            prop_oneof![
                any::<u32>().prop_map(|n| json!(n)),
                "[ -~]{0,8}".prop_map(|t| json!(t)),
                Just(json!(null)),
                Just(json!([])),
                Just(json!({})),
            ],
            0..6,
        )
    ) {
        let tableau = Value::Array(elements).to_string();
        let l = limites();
        prop_assert!(valider_classification(tableau.as_bytes(), &l).is_err());
        prop_assert!(valider_imputation(tableau.as_bytes(), &l, &candidats()).is_err());
        for t in [TypeDocument::FactureAchat, TypeDocument::Recu, TypeDocument::ReleveBancaire,
                  TypeDocument::AvisVirement] {
            prop_assert!(valider_extraction(tableau.as_bytes(), t, &l, &contexte()).is_err());
        }
    }

    /// Des structures JSON imbriquées arbitrairement ne font jamais paniquer ; au-delà de la
    /// borne de profondeur elles sont refusées avant l'analyse.
    #[test]
    fn imbrication_arbitraire(profondeur in 0_usize..3000, objet in any::<bool>()) {
        let (ouvre, ferme) = if objet { (r#"{"a":"#, "}") } else { ("[", "]") };
        let texte = format!("{}1{}", ouvre.repeat(profondeur), ferme.repeat(profondeur));
        let mut l = limites();
        l.taille_max_octets = 1 << 20;
        let r = valider_imputation(texte.as_bytes(), &l, &candidats());
        if profondeur > l.profondeur_max {
            prop_assert_eq!(r, Err(ErreurSortie::TropProfonde));
        } else {
            prop_assert!(r.is_err());
        }
    }

    /// Un champ inconnu refuse toujours la sortie en entier, quel que soit son nom ou sa valeur.
    #[test]
    fn un_champ_inconnu_refuse_toujours(nom in "[a-z_]{1,16}", valeur in "[ -~]{0,20}") {
        prop_assume!(!["version", "type_document", "emetteur", "destinataire", "numero", "date",
            "echeance", "lignes", "total_ht", "tva", "total_ttc", "retenues", "devise",
            "mode_paiement", "coordonnees_bancaires"].contains(&nom.as_str()));
        let mut v = facture_avec("numero", json!("F-1"));
        v[&nom] = json!(valeur);
        let r = extraire(&v);
        prop_assert!(matches!(r, Err(ErreurSortie::HorsSchema | ErreurSortie::ChampConfiance)), "{:?}", r);
    }

    /// Un montant écrit en nombre JSON refuse toujours la sortie (règle absolue 2).
    #[test]
    fn un_montant_en_nombre_json_refuse_toujours(entier in any::<i32>(), fraction in any::<bool>(), champ in 0_usize..3) {
        let nombre = if fraction { json!(f64::from(entier) / 100.0) } else { json!(entier) };
        let nom = ["total_ht", "total_ttc", "retenues"][champ];
        let valeur = if nom == "retenues" { json!([{"montant": nombre}]) } else { nombre };
        prop_assert_eq!(extraire(&facture_avec(nom, valeur)), Err(ErreurSortie::HorsSchema));
    }

    /// Un montant en chaîne est restitué **exactement** (aucun arrondi, aucun flottant).
    #[test]
    fn un_montant_en_chaine_est_exact(mantisse in 0_i64..1_000_000_000_000, echelle in 0_u32..=2) {
        let attendu = Decimal::new(mantisse, echelle);
        let texte = attendu.to_string();
        let v = facture_avec("total_ttc", json!(texte));
        let s = extraire(&v).unwrap();
        let Extraction::Facture(f) = s.valeur() else { panic!() };
        prop_assert_eq!(f.total_ttc.valeur().unwrap().valeur(), attendu);
        prop_assert!(s.alertes().is_empty());
        prop_assert_eq!(Montant::depuis_texte(&texte).unwrap().valeur().to_string(), texte);
    }

    /// Plus de décimales que la devise n'en a : champ illisible avec alerte, jamais arrondi.
    #[test]
    fn echelle_de_la_devise(entier in 0_u32..100_000, derniere in 1_u8..=9) {
        let texte = format!("{entier}.{:02}{derniere}", entier % 100);
        let s = extraire(&facture_avec("total_ttc", json!(texte))).unwrap();
        let Extraction::Facture(f) = s.valeur() else { panic!() };
        prop_assert!(f.total_ttc.est_illisible());
        prop_assert_eq!(s.alertes().len(), 1);
    }

    /// Aucun décimal admis ne contient autre chose que chiffres, signe et point.
    #[test]
    fn decimaux_stricts(texte in ".{0,45}") {
        if let Some(m) = MontantSigne::depuis_texte(&texte) {
            prop_assert!(texte.bytes().all(|b| b.is_ascii_digit() || b == b'-' || b == b'.'));
            prop_assert_eq!(Decimal::from_str_exact(&texte).unwrap(), m.valeur());
        }
        if Montant::depuis_texte(&texte).is_some() {
            prop_assert!(!texte.starts_with('-'));
        }
    }

    /// Un compte qui n'est pas exactement un candidat refuse toujours ; un candidat passe.
    #[test]
    fn compte_hors_candidats_refuse_toujours(compte in "[ -~]{0,12}") {
        let candidats_ok = ["6010", "6020", "4010"];
        let v = json!({"version": 1, "lignes": [{"ligne": 0, "compte": compte}]});
        let r = valider_imputation(v.to_string().as_bytes(), &limites(), &candidats());
        if candidats_ok.contains(&compte.as_str()) {
            prop_assert!(r.is_ok());
        } else {
            prop_assert_eq!(r, Err(ErreurSortie::CompteHorsCandidats));
        }
    }

    /// Un texte sans contrôle ni bidirectionnel, dans la borne, est restitué à l'identique ;
    /// un caractère de contrôle glissé n'importe où le refuse.
    #[test]
    fn texte_court(texte in "[^\\p{Cc}\u{061C}\u{200E}\u{200F}\u{202A}-\u{202E}\u{2066}-\u{2069}]{0,80}", rang in 0_usize..80) {
        let v = facture_avec("numero", json!(texte));
        let s = extraire(&v).unwrap();
        let Extraction::Facture(f) = s.valeur() else { panic!() };
        prop_assert_eq!(f.numero.as_ref().unwrap().as_str(), texte.as_str());
        let mut caracteres: Vec<char> = texte.chars().collect();
        let place = rang.min(caracteres.len());
        caracteres.insert(place, '\u{1}');
        let pollue: String = caracteres.into_iter().collect();
        prop_assert!(extraire(&facture_avec("numero", json!(pollue))).is_err());
    }

    /// La frontière n'est jamais forgeable depuis le texte : tout texte qui la contient est refusé ;
    /// sinon le texte est restitué tel quel entre les balises.
    #[test]
    fn delimitation(avant in "[ -~\n]{0,40}", apres in "[ -~\n]{0,40}") {
        let d = delimiteur();
        let f = commun::FRONTIERE;
        let avec = format!("{avant}{f}{apres}");
        prop_assert_eq!(
            d.enrober(NatureChamp::ReponseClient, &avec, 1000),
            Err(ErreurDelimitation::FrontiereDansLeTexte)
        );
        prop_assume!(!avant.contains(f));
        let bloc = d.enrober(NatureChamp::ReponseClient, &avant, 1000).unwrap();
        let debut = format!("<<<DONNEE reponse_client {f}>>>\n");
        let fin = format!("\n<<<FIN reponse_client {f}>>>");
        prop_assert!(bloc.starts_with(&debut));
        prop_assert!(bloc.ends_with(&fin));
        prop_assert!(bloc.contains(&avant));
        prop_assert_eq!(bloc.matches(f).count(), 2);
    }

    /// Imputation : la sortie validée ne contient que des choix parmi les candidats.
    #[test]
    fn imputation_validee_reste_dans_les_candidats(
        comptes in proptest::collection::vec(prop_oneof![Just("6010"), Just("6020"), Just("4010"), Just("999")], 0..4),
        journal in prop_oneof![Just("AC"), Just("OD"), Just("ZZ")],
    ) {
        let lignes: Vec<Value> = comptes.iter().enumerate()
            .map(|(i, c)| json!({"ligne": i % 2, "compte": c})).collect();
        let v = json!({"version": 1, "journal": journal, "lignes": lignes});
        if let Ok(s) = valider_imputation(v.to_string().as_bytes(), &limites(), &candidats()) {
            prop_assert!(["AC", "OD"].contains(&s.valeur().journal.as_deref().unwrap()));
            for l in &s.valeur().lignes {
                prop_assert!(["6010", "6020", "4010"].contains(&l.compte.as_deref().unwrap()));
                prop_assert!(l.ligne < 2);
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Un total négatif sur une facture donne toujours l'avoir de même opération, avec le même
    /// montant en valeur absolue et l'alerte ; une facture à total positif n'est jamais changée.
    #[test]
    fn le_total_negatif_donne_l_avoir_de_meme_operation(
        mantisse in 1_i64..1_000_000_000_000,
        echelle in 0_u32..=2,
        achat in any::<bool>(),
    ) {
        let montant = Decimal::new(mantisse, echelle);
        let (code, facture, avoir) = if achat {
            ("facture_achat", TypeDocument::FactureAchat, TypeDocument::AvoirAchat)
        } else {
            ("facture_vente", TypeDocument::FactureVente, TypeDocument::AvoirVente)
        };
        let brut = |signe: &str| json!({
            "version": 1, "type_document": code, "devise": "ZZD",
            "total_ttc": format!("{signe}{montant}"),
        });
        let lire = |v: &Value| valider_extraction(
            v.to_string().as_bytes(), facture, &limites(), &contexte());
        let (e, alertes) = lire(&brut("-")).unwrap().into_parts();
        prop_assert_eq!(e.type_document(), avoir);
        prop_assert!(alertes.iter().any(|a| a.code() == "total_negatif"));
        let Extraction::Facture(f) = e else { panic!("facture") };
        prop_assert_eq!(f.total_ttc.valeur().unwrap().valeur(), montant);
        let (e, alertes) = lire(&brut("")).unwrap().into_parts();
        prop_assert_eq!(e.type_document(), facture);
        prop_assert!(!alertes.iter().any(|a| a.code() == "total_negatif"));
    }
}
