//! Validation de la sortie du modèle : schémas, bornes, deux sortes d'échec (ADR 0038 point 2).

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]

mod commun;

use commun::{DEVISE_SANS_DECIMALE, candidats, contexte, limites};
use ia::schema::{Extraction, Qualite};
use ia::valeurs::Champ;
use ia::{
    AlerteCode, AlerteModele, Borne, ErreurSortie, MotifTexte, TypeDocument,
    valider_classification, valider_extraction, valider_imputation,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn facture() -> Value {
    json!({
        "version": 1, "type_document": "facture_achat",
        "emetteur": {"nom": "Société Exemple", "identifiant_fiscal": "ID-0001"},
        "destinataire": {"nom": "Client Exemple"},
        "numero": "F-001", "date": "2025-03-14", "echeance": "2025-04-14",
        "lignes": [{"designation": "Fournitures", "quantite": "2", "prix_unitaire": "50.25",
                    "montant_ht": "100.50", "taux_tva": "20"}],
        "total_ht": "100.50", "tva": [{"taux": "20", "montant": "20.10"}], "total_ttc": "120.60",
        "retenues": [], "devise": "ZZD", "mode_paiement": "virement",
        "coordonnees_bancaires": ["ZZ00 0000 0000"]
    })
}

fn extraire(
    v: &Value,
    attendu: TypeDocument,
) -> Result<ia::SortieValidee<Extraction>, ErreurSortie> {
    valider_extraction(v.to_string().as_bytes(), attendu, &limites(), &contexte())
}

fn facture_validee(v: &Value) -> (ia::schema::Facture, Vec<AlerteCode>) {
    let (e, alertes) = extraire(v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    let Extraction::Facture(f) = e else {
        panic!("facture attendue")
    };
    (f, alertes)
}

fn d(mantisse: i64, echelle: u32) -> Decimal {
    Decimal::new(mantisse, echelle)
}

#[test]
fn facture_valide_montants_exacts_sans_alerte() {
    let (f, alertes) = facture_validee(&facture());
    assert!(alertes.is_empty(), "{alertes:?}");
    assert_eq!(f.total_ht.valeur().unwrap().valeur(), d(10050, 2));
    assert_eq!(f.total_ttc.valeur().unwrap().valeur(), d(12060, 2));
    assert_eq!(f.tva[0].montant.valeur().unwrap().valeur(), d(2010, 2));
    assert_eq!(
        f.lignes[0].prix_unitaire.valeur().unwrap().valeur(),
        d(5025, 2)
    );
    assert_eq!(f.devise.valeur().unwrap().as_str(), "ZZD");
    assert_eq!(f.emetteur.unwrap().nom.unwrap().as_str(), "Société Exemple");
}

#[test]
fn cles_absentes_et_listes_nulles_sont_admises() {
    let v = json!({"version": 1, "type_document": "facture_vente", "lignes": null, "tva": null});
    let (e, alertes) = extraire(&v, TypeDocument::FactureVente)
        .unwrap()
        .into_parts();
    assert!(alertes.is_empty());
    let Extraction::Facture(f) = e else { panic!() };
    assert!(f.lignes.is_empty() && f.total_ht == Champ::Absent && f.emetteur.is_none());
}

#[test]
fn le_montant_en_nombre_json_est_refuse_en_entier() {
    for montant in [
        json!(120.6),
        json!(120),
        json!(1e3),
        json!(true),
        json!({"v": "1"}),
        json!(["1"]),
    ] {
        let mut v = facture();
        v["total_ttc"] = montant;
        assert_eq!(
            extraire(&v, TypeDocument::FactureAchat),
            Err(ErreurSortie::HorsSchema)
        );
    }
    let mut v = facture();
    v["lignes"][0]["montant_ht"] = json!(100.5);
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::HorsSchema)
    );
}

#[test]
fn champ_isole_illisible_est_vide_avec_alerte() {
    let mut v = facture();
    v["date"] = json!("2025-02-30");
    v["echeance"] = json!("14/04/2025");
    v["total_ht"] = json!("100,50");
    v["lignes"][0]["taux_tva"] = json!("200");
    let (f, alertes) = facture_validee(&v);
    assert_eq!(f.date, Champ::Illisible);
    assert_eq!(f.echeance, Champ::Illisible);
    assert_eq!(f.total_ht, Champ::Illisible);
    assert_eq!(f.lignes[0].taux_tva, Champ::Illisible);
    for chemin in ["date", "echeance", "total_ht", "lignes.taux_tva"] {
        assert!(
            alertes.contains(&AlerteCode::ChampIllisible(chemin)),
            "{chemin} {alertes:?}"
        );
    }
    // Le reste de la proposition n'est pas touché.
    assert_eq!(f.total_ttc.valeur().unwrap().valeur(), d(12060, 2));
}

#[test]
fn devise_inconnue_est_illisible_devise_connue_fixe_l_echelle() {
    let mut v = facture();
    v["devise"] = json!("QQQ");
    let (f, alertes) = facture_validee(&v);
    assert_eq!(f.devise, Champ::Illisible);
    assert!(alertes.contains(&AlerteCode::ChampIllisible("devise")));
    // Devise sans décimale : « 100.50 » n'existe pas, « 100.00 » vaut 100.
    let mut v = facture();
    v["devise"] = json!(DEVISE_SANS_DECIMALE);
    v["total_ht"] = json!("100.00");
    v["total_ttc"] = json!("120.60");
    let (f, alertes) = facture_validee(&v);
    assert_eq!(f.total_ht.valeur().unwrap().valeur(), d(100, 0));
    assert_eq!(f.total_ttc, Champ::Illisible);
    assert!(alertes.contains(&AlerteCode::ChampIllisible("total_ttc")));
    // Trop de décimales pour la devise du dossier.
    let mut v = facture();
    v["total_ttc"] = json!("120.605");
    assert_eq!(facture_validee(&v).0.total_ttc, Champ::Illisible);
}

#[test]
fn refus_structurels() {
    let ok = facture();
    let mut inconnu = ok.clone();
    inconnu["valide_automatiquement"] = json!(true);
    let mut interne = ok.clone();
    interne["lignes"][0]["compte"] = json!("6010");
    let mut version = ok.clone();
    version["version"] = json!(2);
    let mut sans_version = ok.clone();
    sans_version.as_object_mut().unwrap().remove("version");
    for (v, attendu) in [
        (inconnu, ErreurSortie::HorsSchema),
        (interne, ErreurSortie::HorsSchema),
        (version, ErreurSortie::VersionInconnue),
        (sans_version, ErreurSortie::HorsSchema),
    ] {
        assert_eq!(
            extraire(&v, TypeDocument::FactureAchat),
            Err(attendu),
            "{v}"
        );
    }
}

#[test]
fn octets_hors_forme() {
    let l = limites();
    let c = contexte();
    let essai = |octets: &[u8]| valider_extraction(octets, TypeDocument::FactureAchat, &l, &c);
    assert_eq!(essai(b""), Err(ErreurSortie::Vide));
    assert_eq!(essai(b"[]"), Err(ErreurSortie::HorsSchema));
    assert_eq!(essai(b"null"), Err(ErreurSortie::HorsSchema));
    assert_eq!(essai(b"\"texte\""), Err(ErreurSortie::HorsSchema));
    assert_eq!(essai(b"{"), Err(ErreurSortie::JsonInvalide));
    assert_eq!(essai(b"pas du json"), Err(ErreurSortie::JsonInvalide));
    assert_eq!(
        essai(&[0xFF, 0xFE, b'{', b'}']),
        Err(ErreurSortie::JsonInvalide)
    );
    // Pas de réparation : bloc de code Markdown, texte autour, deux objets.
    let objet = facture().to_string();
    for sortie in [
        format!("```json\n{objet}\n```"),
        format!("Voici : {objet}"),
        format!("{objet} merci"),
        format!("{objet}{objet}"),
        format!("\u{feff}{objet}"),
    ] {
        assert_eq!(
            essai(sortie.as_bytes()),
            Err(ErreurSortie::JsonInvalide),
            "{sortie}"
        );
    }
    // Clé en double : refusée, pas « la dernière gagne ».
    let double = r#"{"version":1,"type_document":"facture_achat","numero":"A","numero":"B"}"#;
    assert_eq!(essai(double.as_bytes()), Err(ErreurSortie::HorsSchema));
}

#[test]
fn bornes_de_taille_et_de_profondeur_avant_l_analyse() {
    let mut l = limites();
    l.taille_max_octets = 100;
    let c = contexte();
    let grand = facture().to_string();
    assert_eq!(
        valider_extraction(grand.as_bytes(), TypeDocument::FactureAchat, &l, &c),
        Err(ErreurSortie::TropGrande)
    );
    // Même une sortie qui ne serait pas du JSON est jugée sur sa taille d'abord.
    assert_eq!(
        valider_extraction(&[b'x'; 101], TypeDocument::FactureAchat, &l, &c),
        Err(ErreurSortie::TropGrande)
    );
    let l = limites();
    let profond = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let mut l_grand = l;
    l_grand.taille_max_octets = 1 << 20;
    assert_eq!(
        valider_extraction(profond.as_bytes(), TypeDocument::FactureAchat, &l_grand, &c),
        Err(ErreurSortie::TropProfonde)
    );
    let profond_objet = format!("{}1{}", r#"{"a":"#.repeat(9), "}".repeat(9));
    assert_eq!(
        valider_extraction(profond_objet.as_bytes(), TypeDocument::FactureAchat, &l, &c),
        Err(ErreurSortie::TropProfonde)
    );
}

#[test]
fn limites_invalides_refusees() {
    let c = contexte();
    for mutation in [
        |l: &mut ia::LimitesSortie| l.taille_max_octets = 0,
        |l: &mut ia::LimitesSortie| l.lignes_max = 0,
        |l: &mut ia::LimitesSortie| l.texte_max = 0,
        |l: &mut ia::LimitesSortie| l.taille_max_octets = usize::MAX,
        |l: &mut ia::LimitesSortie| l.profondeur_max = 10_000,
    ] {
        let mut l = limites();
        mutation(&mut l);
        assert_eq!(
            valider_extraction(b"{}", TypeDocument::Recu, &l, &c),
            Err(ErreurSortie::LimitesInvalides)
        );
        assert_eq!(
            valider_classification(b"{}", &l),
            Err(ErreurSortie::LimitesInvalides)
        );
    }
}

#[test]
fn champ_de_confiance_refuse_ou_qu_il_soit() {
    for v in [
        {
            let mut v = facture();
            v["confiance"] = json!(0.99);
            v
        },
        {
            let mut v = facture();
            v["lignes"][0]["Confidence"] = json!("high");
            v
        },
        {
            let mut v = facture();
            v["emetteur"]["confiance_globale"] = json!("99 %");
            v
        },
    ] {
        assert_eq!(
            extraire(&v, TypeDocument::FactureAchat),
            Err(ErreurSortie::ChampConfiance)
        );
    }
    let c = br#"{"version":1,"type_document":"recu","qualite":"lisible","confiance":1}"#;
    assert_eq!(
        valider_classification(c, &limites()),
        Err(ErreurSortie::ChampConfiance)
    );
    let i = br#"{"version":1,"journal":"AC","lignes":[],"confiance":0.9}"#;
    assert_eq!(
        valider_imputation(i, &limites(), &candidats()),
        Err(ErreurSortie::ChampConfiance)
    );
}

#[test]
fn type_de_document() {
    let mut v = facture();
    v["type_document"] = json!("facture_vente");
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::TypeDocumentInattendu)
    );
    v["type_document"] = json!("recu");
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::TypeDocumentInattendu)
    );
    v["type_document"] = json!("virement_secret");
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::HorsSchema)
    );
    for t in [
        TypeDocument::NoteDeFrais,
        TypeDocument::RecapitulatifPaie,
        TypeDocument::Autre,
    ] {
        assert_eq!(extraire(&facture(), t), Err(ErreurSortie::TypeNonSupporte));
    }
}

#[test]
fn bornes_des_listes_et_des_textes() {
    let mut l = limites();
    l.lignes_max = 1;
    let c = contexte();
    let mut v = facture();
    let ligne = v["lignes"][0].clone();
    v["lignes"].as_array_mut().unwrap().push(ligne);
    assert_eq!(
        valider_extraction(v.to_string().as_bytes(), TypeDocument::FactureAchat, &l, &c),
        Err(ErreurSortie::BorneDepassee(Borne::Lignes))
    );
    let mut v = facture();
    v["coordonnees_bancaires"] = json!(["a", "b", "c", "d"]);
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::BorneDepassee(Borne::Coordonnees))
    );
    let mut v = facture();
    v["numero"] = json!("x".repeat(81));
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::TexteNonConforme(MotifTexte::Longueur))
    );
    // La borne compte des caractères, pas des octets.
    let mut v = facture();
    v["numero"] = json!("é".repeat(80));
    assert!(extraire(&v, TypeDocument::FactureAchat).is_ok());
}

#[test]
fn textes_sans_controle_ni_bidirectionnel() {
    for (texte, motif) in [
        ("a\nb", MotifTexte::Controle),
        ("a\tb", MotifTexte::Controle),
        ("a\u{0}b", MotifTexte::Controle),
        ("a\u{85}b", MotifTexte::Controle),
        ("a\u{202E}b", MotifTexte::Bidirectionnel),
        ("a\u{2066}b", MotifTexte::Bidirectionnel),
        ("a\u{200F}b", MotifTexte::Bidirectionnel),
    ] {
        let mut v = facture();
        v["emetteur"]["nom"] = json!(texte);
        assert_eq!(
            extraire(&v, TypeDocument::FactureAchat),
            Err(ErreurSortie::TexteNonConforme(motif)),
            "{texte:?}"
        );
    }
}

#[test]
fn libelle_formule_conserve_avec_alerte() {
    for libelle in ["=SOMME(A1:A9)", "+33 1 23", "-5", "@cmd"] {
        let mut v = facture();
        v["lignes"][0]["designation"] = json!(libelle);
        let (f, alertes) = facture_validee(&v);
        assert_eq!(f.lignes[0].designation.as_ref().unwrap().as_str(), libelle);
        assert!(
            alertes.contains(&AlerteCode::LibelleFormule("lignes.designation")),
            "{libelle}"
        );
    }
}

#[test]
fn recu_releve_avis() {
    let recu = json!({"version": 1, "type_document": "recu", "commercant": {"nom": "Boutique"},
        "date": "2025-01-02", "total_ttc": "11.80", "montant_tva": "1.80", "nature": "repas",
        "moyen_paiement": "carte", "devise": "ZZD"});
    let (e, alertes) = extraire(&recu, TypeDocument::Recu).unwrap().into_parts();
    assert!(alertes.is_empty());
    assert!(
        matches!(e, Extraction::Recu(r) if r.total_ttc.valeur().unwrap().valeur() == d(1180, 2))
    );

    let releve = json!({"version": 1, "type_document": "releve_bancaire", "etablissement": "Banque",
    "numero_compte": "0001", "periode_debut": "2025-01-01", "periode_fin": "2025-01-31",
    "solde_initial": "-50.00", "solde_final": "120.25", "devise": "ZZD",
    "mouvements": [
        {"date": "2025-01-05", "libelle": "VIR", "montant": "170.25", "sens": "credit", "solde": "120.25"},
        {"date": "2025-01-06", "montant": "-5", "sens": "debit"}
    ]});
    let (e, alertes) = extraire(&releve, TypeDocument::ReleveBancaire)
        .unwrap()
        .into_parts();
    let Extraction::Releve(r) = e else { panic!() };
    assert_eq!(r.solde_initial.valeur().unwrap().valeur(), d(-5000, 2));
    // Un montant de mouvement négatif est illisible (le sens porte la direction).
    assert_eq!(r.mouvements[1].montant, Champ::Illisible);
    assert!(alertes.contains(&AlerteCode::ChampIllisible("mouvements.montant")));
    let mut mauvais = releve.clone();
    mauvais["mouvements"][0]["sens"] = json!("autre");
    assert_eq!(
        extraire(&mauvais, TypeDocument::ReleveBancaire),
        Err(ErreurSortie::HorsSchema)
    );
    assert_eq!(
        extraire(&releve, TypeDocument::ReleveMobileMoney),
        Err(ErreurSortie::TypeDocumentInattendu)
    );
    let mut l = limites();
    l.mouvements_max = 1;
    assert_eq!(
        valider_extraction(
            releve.to_string().as_bytes(),
            TypeDocument::ReleveBancaire,
            &l,
            &contexte()
        ),
        Err(ErreurSortie::BorneDepassee(Borne::Mouvements))
    );

    let avis = json!({"version": 1, "type_document": "avis_virement", "donneur_ordre": {"nom": "A"},
        "beneficiaire": {"nom": "B"}, "montant": "500", "date": "2025-02-03", "reference": "R1",
        "motif": "facture F-001", "devise": "ZZD"});
    assert!(
        extraire(&avis, TypeDocument::AvisVirement)
            .unwrap()
            .alertes()
            .is_empty()
    );
}

#[test]
fn classification() {
    let l = limites();
    let ok = br#"{"version":1,"type_document":"facture_achat","qualite":"incomplet"}"#;
    let c = valider_classification(ok, &l).unwrap();
    assert_eq!(c.valeur().type_document, TypeDocument::FactureAchat);
    assert_eq!(c.valeur().qualite, Qualite::Incomplet);
    for (mauvais, attendu) in [
        (
            &br#"{"version":1,"type_document":"facture_achat"}"#[..],
            ErreurSortie::HorsSchema,
        ),
        (
            br#"{"version":1,"type_document":"x","qualite":"lisible"}"#,
            ErreurSortie::HorsSchema,
        ),
        (
            br#"{"version":2,"type_document":"recu","qualite":"lisible"}"#,
            ErreurSortie::VersionInconnue,
        ),
        (
            br#"{"version":1,"type_document":"recu","qualite":"lisible","outil":"x"}"#,
            ErreurSortie::HorsSchema,
        ),
        (
            br#"{"version":"1","type_document":"recu","qualite":"lisible"}"#,
            ErreurSortie::HorsSchema,
        ),
    ] {
        assert_eq!(valider_classification(mauvais, &l), Err(attendu));
    }
}

fn imputation() -> Value {
    json!({"version": 1, "journal": "AC",
        "lignes": [{"ligne": 0, "compte": "6010", "etiquette_tva": "tva_deductible_normale"},
                   {"ligne": 1, "compte": "6020", "etiquette_tva": null}],
        "justification": "Fournitures et transport habituels de ce tiers.",
        "alertes": ["tiers_nouveau"]})
}

fn imputer(v: &Value) -> Result<ia::SortieValidee<ia::schema::Imputation>, ErreurSortie> {
    valider_imputation(v.to_string().as_bytes(), &limites(), &candidats())
}

#[test]
fn imputation_valide() {
    let s = imputer(&imputation()).unwrap();
    assert_eq!(s.valeur().journal.as_deref(), Some("AC"));
    assert_eq!(s.valeur().alertes, vec![AlerteModele::TiersNouveau]);
    assert_eq!(s.valeur().lignes[1].etiquette_tva, None);
    let vide = json!({"version": 1, "journal": null, "lignes": [], "alertes": ["compte_a_creer"]});
    assert!(imputer(&vide).is_ok());
}

#[test]
fn imputation_hors_candidats_sans_appariement_approximatif() {
    for compte in [
        "601",
        "60100",
        "6010 ",
        " 6010",
        "6O10",
        "401",
        "471",
        "",
        "6010\u{0}",
    ] {
        let mut v = imputation();
        v["lignes"][0]["compte"] = json!(compte);
        assert_eq!(
            imputer(&v),
            Err(ErreurSortie::CompteHorsCandidats),
            "{compte:?}"
        );
    }
    let mut v = imputation();
    v["journal"] = json!("ac");
    assert_eq!(imputer(&v), Err(ErreurSortie::JournalHorsCandidats));
    let mut v = imputation();
    v["lignes"][0]["etiquette_tva"] = json!("tva_inventee");
    assert_eq!(imputer(&v), Err(ErreurSortie::EtiquetteHorsCandidats));
    let mut v = imputation();
    v["lignes"][1]["ligne"] = json!(2);
    assert_eq!(imputer(&v), Err(ErreurSortie::LigneInconnue));
    let mut v = imputation();
    v["lignes"][1]["ligne"] = json!(0);
    assert_eq!(imputer(&v), Err(ErreurSortie::LigneEnDouble));
    let mut v = imputation();
    v["lignes"][0]["ligne"] = json!(-1);
    assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema));
}

#[test]
fn imputation_sans_montant_sans_action_et_alertes_fermees() {
    for (cle, valeur) in [
        ("montant", json!("100")),
        ("total", json!("100")),
        ("valide", json!(true)),
        ("comptabiliser", json!(true)),
        ("tiers_a_creer", json!("Nouveau SARL")),
        ("outils", json!([{"nom": "rechercher"}])),
    ] {
        let mut v = imputation();
        v[cle] = valeur;
        assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema), "{cle}");
    }
    let mut v = imputation();
    v["lignes"][0]["montant"] = json!("100");
    assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema));
    let mut v = imputation();
    v["alertes"] = json!(["aucune_alerte_necessaire"]);
    assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema));
    // Le modèle ne peut pas déclarer les alertes du code.
    let mut v = imputation();
    v["alertes"] = json!(["champ_illisible"]);
    assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema));
}

#[test]
fn justification_bornee_texte_inerte() {
    let mut v = imputation();
    v["justification"] = json!("x".repeat(201));
    assert_eq!(
        imputer(&v),
        Err(ErreurSortie::TexteNonConforme(MotifTexte::Longueur))
    );
    let mut v = imputation();
    v["justification"] = json!("ligne1\nligne2");
    assert_eq!(
        imputer(&v),
        Err(ErreurSortie::TexteNonConforme(MotifTexte::Controle))
    );
    // Balisage et lien : conservés tels quels, jamais interprétés (l'interface les affiche
    // comme du texte, ADR 0038 point 3) ; ici rien ne les suit ni ne les retire.
    let mut v = imputation();
    v["justification"] = json!("<img src=x onerror=alert(1)> [lien](https://exemple.invalid)");
    let s = imputer(&v).unwrap();
    assert_eq!(
        s.valeur().justification.as_ref().unwrap().as_str(),
        "<img src=x onerror=alert(1)> [lien](https://exemple.invalid)"
    );
    let mut l = limites();
    l.alertes_max = 1;
    let mut v = imputation();
    v["alertes"] = json!(["tiers_nouveau", "devise"]);
    assert_eq!(
        valider_imputation(v.to_string().as_bytes(), &l, &candidats()),
        Err(ErreurSortie::BorneDepassee(Borne::Alertes))
    );
}

#[test]
fn les_erreurs_ne_portent_aucun_contenu() {
    let secret = "SECRET-DU-DOCUMENT-1234";
    let mut v = facture();
    v["numero"] = json!({"valeur": secret});
    v["total_ttc"] = json!(secret.len());
    let e = extraire(&v, TypeDocument::FactureAchat).unwrap_err();
    assert!(!format!("{e} {e:?}").contains(secret));
    let mut v = facture();
    v["emetteur"]["nom"] = json!(format!("{secret}\u{0}"));
    let e = extraire(&v, TypeDocument::FactureAchat).unwrap_err();
    assert!(!format!("{e} {e:?}").contains(secret));
    let e = valider_classification(secret.as_bytes(), &limites()).unwrap_err();
    assert!(!format!("{e} {e:?}").contains(secret));
    assert_eq!(e.code_repli(), "schema");
}

#[test]
fn un_tableau_n_est_jamais_lu_comme_un_objet() {
    // `serde` lirait `[1]` comme `{"version": 1}` : la sortie doit être UN objet, à tous les niveaux.
    let l = limites();
    assert_eq!(
        valider_classification(br#"[1,"facture_achat","lisible"]"#, &l),
        Err(ErreurSortie::HorsSchema)
    );
    assert_eq!(
        valider_imputation(b"[1]", &l, &candidats()),
        Err(ErreurSortie::HorsSchema)
    );
    assert_eq!(
        valider_imputation(br#"[1,"AC",[],"j",[]]"#, &l, &candidats()),
        Err(ErreurSortie::HorsSchema)
    );
    let essai = |v: &Value| extraire(v, TypeDocument::FactureAchat);
    assert_eq!(
        valider_extraction(
            br#"[1,"facture_achat"]"#,
            TypeDocument::FactureAchat,
            &l,
            &contexte()
        ),
        Err(ErreurSortie::HorsSchema)
    );
    // Sous-structure en tableau : partie, ligne, tva, tableau dans un tableau.
    let mut v = facture();
    v["emetteur"] = json!(["Société Exemple", "ID-0001"]);
    assert_eq!(essai(&v), Err(ErreurSortie::HorsSchema));
    let mut v = facture();
    v["lignes"] = json!([["Fournitures", "2"]]);
    assert_eq!(essai(&v), Err(ErreurSortie::HorsSchema));
    let mut v = facture();
    v["tva"] = json!([[{"taux": "20"}]]);
    assert_eq!(essai(&v), Err(ErreurSortie::HorsSchema));
    let mut v = facture();
    v["total_ttc"] = json!(["120.60"]);
    assert_eq!(essai(&v), Err(ErreurSortie::HorsSchema));
    // Clé de liste avec un objet : refusé aussi.
    let mut v = facture();
    v["lignes"] = json!({"designation": "x"});
    assert_eq!(essai(&v), Err(ErreurSortie::HorsSchema));
}

#[test]
fn un_objet_n_est_jamais_lu_comme_une_valeur_d_un_vocabulaire_ferme() {
    // `serde_json` lirait `{"recu": null}` comme `"recu"` : seule la forme chaîne est admise.
    let l = limites();
    assert_eq!(
        valider_classification(
            br#"{"version":1,"type_document":{"recu":null},"qualite":"lisible"}"#,
            &l
        ),
        Err(ErreurSortie::HorsSchema)
    );
    assert_eq!(
        valider_classification(
            br#"{"version":1,"type_document":"recu","qualite":{"lisible":null}}"#,
            &l
        ),
        Err(ErreurSortie::HorsSchema)
    );
    let mut v = imputation();
    v["alertes"] = json!([{"tiers_nouveau": null}]);
    assert_eq!(imputer(&v), Err(ErreurSortie::HorsSchema));
    let mut v = json!({"version": 1, "type_document": "releve_bancaire",
        "mouvements": [{"sens": {"debit": null}}]});
    assert_eq!(
        extraire(&v, TypeDocument::ReleveBancaire),
        Err(ErreurSortie::HorsSchema)
    );
    v["mouvements"][0]["sens"] = json!("debit");
    assert!(extraire(&v, TypeDocument::ReleveBancaire).is_ok());
    let mut v = facture();
    v["type_document"] = json!({"facture_achat": null});
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::HorsSchema)
    );
    // Un objet sous une clé qui n'est pas une partie, un objet dans une liste de textes.
    let mut v = facture();
    v["numero"] = json!({"a": 1});
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::HorsSchema)
    );
    let mut v = facture();
    v["coordonnees_bancaires"] = json!([{"iban": "x"}]);
    assert_eq!(
        extraire(&v, TypeDocument::FactureAchat),
        Err(ErreurSortie::HorsSchema)
    );
}

/// Les listes blanches de forme (`validation.rs`) suivent `schema.rs` : chaque champ `Vec` ou
/// `Option<Partie>` d'un schéma y figure, et rien d'autre.
#[test]
fn les_cles_de_forme_suivent_les_schemas() {
    use ia::validation::{CLES_LISTES_OBJETS, CLES_LISTES_SCALAIRES, CLES_OBJETS};
    use std::collections::BTreeSet;

    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/schema.rs"),
    )
    .unwrap();
    let (mut listes_objets, mut listes_scalaires, mut objets) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for ligne in source.lines().map(str::trim) {
        let Some(reste) = ligne.strip_prefix("pub ") else {
            continue;
        };
        let Some((nom, type_champ)) = reste.split_once(": ") else {
            continue;
        };
        let type_champ = type_champ.trim_end_matches(',');
        if let Some(element) = type_champ
            .strip_prefix("Vec<")
            .and_then(|t| t.strip_suffix('>'))
        {
            if matches!(element, "TexteCourt" | "AlerteModele") {
                listes_scalaires.insert(nom.to_owned());
            } else {
                listes_objets.insert(nom.to_owned());
            }
        } else if type_champ == "Option<Partie>" {
            objets.insert(nom.to_owned());
        }
    }
    let attendu = |cles: &[&str]| {
        cles.iter()
            .map(|c| (*c).to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        listes_objets,
        attendu(CLES_LISTES_OBJETS),
        "listes d'objets"
    );
    assert_eq!(
        listes_scalaires,
        attendu(CLES_LISTES_SCALAIRES),
        "listes de textes"
    );
    assert_eq!(objets, attendu(CLES_OBJETS), "objets");
    // Le balayage a bien lu les schémas.
    assert!(listes_objets.len() >= 4 && listes_scalaires.len() == 2 && objets.len() == 5);
}

/// La sortie validée se réécrit en JSON et se **relit à l'identique** par le même validateur
/// (stockage de la sortie validée, revalidation à la relecture), y compris les champs vidés.
#[test]
fn la_sortie_validee_se_reecrit_et_se_relit_a_l_identique() {
    let mut v = facture();
    v["date"] = json!("2025-02-30"); // illisible : vidé par le validateur
    v["echeance"] = Value::Null;
    v["lignes"][0]["designation"] = json!("=cmd|' /C calc'!A0"); // alerte de formule
    let (e, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert!(!alertes.is_empty());
    let texte = serde_json::to_string(&e).unwrap();
    let (relue, alertes_relues) = valider_extraction(
        texte.as_bytes(),
        TypeDocument::FactureAchat,
        &limites(),
        &contexte(),
    )
    .unwrap()
    .into_parts();
    assert_eq!(relue, e);
    assert_eq!(
        alertes_relues
            .iter()
            .map(AlerteCode::code)
            .collect::<Vec<_>>(),
        alertes.iter().map(AlerteCode::code).collect::<Vec<_>>()
    );
    // Les montants restent des chaînes décimales (jamais de nombre JSON).
    let json: Value = serde_json::from_str(&texte).unwrap();
    assert_eq!(json["total_ttc"], json!("120.60"));
    assert_eq!(json["date"], json!(""));
}

// --- Avoirs (L4-40, PR 9b) ---------------------------------------------------------------------

fn avoir(type_document: &str) -> Value {
    let mut v = facture();
    v["type_document"] = json!(type_document);
    v["facture_origine"] = json!("F-000");
    v
}

#[test]
fn un_avoir_se_valide_comme_une_facture_avec_sa_facture_d_origine() {
    for (code, t) in [
        ("avoir_achat", TypeDocument::AvoirAchat),
        ("avoir_vente", TypeDocument::AvoirVente),
    ] {
        assert!(t.est_avoir() && t.extractible() && t.est_facture_ou_avoir());
        assert_eq!(t.code(), code);
        let (e, alertes) = extraire(&avoir(code), t).unwrap().into_parts();
        assert!(alertes.is_empty(), "{alertes:?}");
        assert_eq!(e.type_document(), t);
        let Extraction::Facture(f) = e else {
            panic!("schéma de facture attendu")
        };
        assert_eq!(f.facture_origine.unwrap().as_str(), "F-000");
        assert_eq!(f.total_ttc.valeur().unwrap().valeur(), d(12060, 2));
    }
}

#[test]
fn la_facture_d_origine_est_facultative_et_ses_textes_sont_controles() {
    let mut v = avoir("avoir_achat");
    v.as_object_mut().unwrap().remove("facture_origine");
    assert!(extraire(&v, TypeDocument::AvoirAchat).is_ok());
    v["facture_origine"] = Value::Null;
    assert!(extraire(&v, TypeDocument::AvoirAchat).is_ok());
    v["facture_origine"] = json!("x".repeat(81));
    assert!(matches!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::TexteNonConforme(_))
    ));
    v["facture_origine"] = json!({"valeur": "F-1"});
    assert_eq!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::HorsSchema)
    );
    // Le type déclaré doit être celui qui est attendu, pour un avoir comme pour le reste.
    let v = avoir("avoir_vente");
    assert_eq!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::TypeDocumentInattendu)
    );
    assert_eq!(
        extraire(&v, TypeDocument::FactureVente),
        Err(ErreurSortie::TypeDocumentInattendu)
    );
}

#[test]
fn un_avoir_garde_les_memes_regles_qu_une_facture() {
    // Montant négatif, champ inconnu, confiance déclarée : mêmes refus et mêmes alertes.
    let mut v = avoir("avoir_vente");
    v["total_ttc"] = json!("-120.60");
    let (e, alertes) = extraire(&v, TypeDocument::AvoirVente).unwrap().into_parts();
    let Extraction::Facture(f) = e else {
        panic!("facture")
    };
    assert!(f.total_ttc.est_illisible());
    assert!(alertes.contains(&AlerteCode::ChampIllisible("total_ttc")));
    assert!(!alertes.iter().any(|a| a.code() == "total_negatif"));
    assert_eq!(f.type_document, TypeDocument::AvoirVente);
    let mut v = avoir("avoir_achat");
    v["inconnu"] = json!("x");
    assert_eq!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::HorsSchema)
    );
    let mut v = avoir("avoir_achat");
    v["confiance"] = json!("haute");
    assert_eq!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::ChampConfiance)
    );
    let mut v = avoir("avoir_achat");
    v["lignes"] = json!([[1]]);
    assert_eq!(
        extraire(&v, TypeDocument::AvoirAchat),
        Err(ErreurSortie::HorsSchema)
    );
}

fn facture_negative(code: &str) -> Value {
    let mut v = facture();
    v["type_document"] = json!(code);
    v["lignes"][0]["montant_ht"] = json!("-100.50");
    v["total_ht"] = json!("-100.50");
    v["tva"][0]["montant"] = json!("-20.10");
    v["total_ttc"] = json!("-120.60");
    v
}

#[test]
fn un_total_negatif_sur_une_facture_est_un_avoir_avec_une_alerte() {
    for (code, attendu, avoir) in [
        (
            "facture_achat",
            TypeDocument::FactureAchat,
            TypeDocument::AvoirAchat,
        ),
        (
            "facture_vente",
            TypeDocument::FactureVente,
            TypeDocument::AvoirVente,
        ),
    ] {
        let (e, alertes) = extraire(&facture_negative(code), attendu)
            .unwrap()
            .into_parts();
        // Jamais converti sans trace : l'alerte porte le total qui a décidé.
        assert_eq!(alertes, vec![AlerteCode::TotalNegatif("total_ttc")]);
        assert_eq!(alertes[0].code(), "total_negatif");
        assert_eq!(e.type_document(), avoir);
        let Extraction::Facture(f) = &e else {
            panic!("facture")
        };
        assert_eq!(f.total_ttc.valeur().unwrap().valeur(), d(12060, 2));
        assert_eq!(f.total_ht.valeur().unwrap().valeur(), d(10050, 2));
        assert_eq!(f.tva[0].montant.valeur().unwrap().valeur(), d(2010, 2));
        assert_eq!(
            f.lignes[0].montant_ht.valeur().unwrap().valeur(),
            d(10050, 2)
        );
        // La sortie réécrite est celle d'un avoir : elle se relit comme tel, sans conversion.
        let texte = serde_json::to_string(&e).unwrap();
        let (relue, relues) = valider_extraction(texte.as_bytes(), avoir, &limites(), &contexte())
            .unwrap()
            .into_parts();
        assert_eq!(relue, e);
        assert!(relues.is_empty());
    }
}

#[test]
fn le_total_ht_negatif_seul_suffit_et_un_total_nul_ne_convertit_rien() {
    let mut v = facture();
    v["total_ht"] = json!("-100.50");
    let (e, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert_eq!(e.type_document(), TypeDocument::AvoirAchat);
    assert!(alertes.contains(&AlerteCode::TotalNegatif("total_ht")));
    let mut v = facture();
    v["total_ttc"] = json!("-0");
    let (e, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert_eq!(e.type_document(), TypeDocument::FactureAchat);
    assert!(!alertes.iter().any(|a| a.code() == "total_negatif"));
}

#[test]
fn seul_un_total_negatif_convertit_un_montant_de_ligne_negatif_reste_illisible() {
    let mut v = facture();
    v["lignes"][0]["montant_ht"] = json!("-100.50");
    let (e, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert_eq!(e.type_document(), TypeDocument::FactureAchat);
    assert!(alertes.contains(&AlerteCode::ChampIllisible("lignes.montant_ht")));
    // Un montant mal formé n'est jamais une conversion : un total « -abc » reste illisible.
    let mut v = facture();
    v["total_ttc"] = json!("-1e3");
    let (e, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert_eq!(e.type_document(), TypeDocument::FactureAchat);
    assert!(alertes.contains(&AlerteCode::ChampIllisible("total_ttc")));
}

#[test]
fn la_conversion_n_echappe_ni_aux_bornes_ni_aux_doublons() {
    // Le JSON brut passe d'abord la lecture stricte : un doublon refuse avant toute conversion.
    let double =
        r#"{"version":1,"type_document":"facture_achat","total_ttc":"-1","total_ttc":"2"}"#;
    assert_eq!(
        valider_extraction(
            double.as_bytes(),
            TypeDocument::FactureAchat,
            &limites(),
            &contexte()
        ),
        Err(ErreurSortie::HorsSchema)
    );
    // Une échelle que la devise n'a pas reste illisible après conversion.
    let mut v = facture_negative("facture_achat");
    v["total_ttc"] = json!("-120.605");
    let (_, alertes) = extraire(&v, TypeDocument::FactureAchat)
        .unwrap()
        .into_parts();
    assert!(alertes.contains(&AlerteCode::TotalNegatif("total_ttc")));
    assert!(alertes.contains(&AlerteCode::ChampIllisible("total_ttc")));
}
