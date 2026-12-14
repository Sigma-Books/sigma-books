//! Tests des écritures types (L4-18, spec §8.6) et des paramètres par défaut de l'IA. Les sources
//! sont la spec §8.6, la liste officielle (AUDCIF + SYSCOHADA, JO OHADA 15/02/2017) et le Guide
//! d'application (1er mai 2017) ; les pages citées ont été relues sur le texte du Guide.

use super::*;
use compta_core::{Sens, TypeJournal};
use proptest::prelude::*;

const TEXTE: &str = include_str!("../data/ecritures-types.toml");
const PARAMETRES: &str = include_str!("../data/parametres-ia.toml");

fn officiel() -> Referentiel {
    Referentiel::officiel().expect("référentiel embarqué valide")
}

fn types() -> EcrituresTypes {
    officiel()
        .ecritures_types()
        .expect("écritures types valides")
}

fn rejet(texte: &str) -> String {
    match officiel().ecritures_types_depuis_toml(texte) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("données invalides acceptées"),
    }
}

fn troncs(t: &[NumeroCompte]) -> Vec<&str> {
    t.iter().map(NumeroCompte::as_str).collect()
}

fn tous(t: &EcrituresTypes) -> Vec<&EcritureType> {
    t.types().iter().collect()
}

// --- Données embarquées --------------------------------------------------------------------

#[test]
fn le_tableau_8_6_est_entierement_represente() {
    let t = types();
    let codes: Vec<&str> = t.types().iter().map(EcritureType::code).collect();
    for attendu in [
        "achat_marchandises",
        "achat_matieres_fournitures",
        "transport",
        "services_exterieurs",
        "immobilisation",
        "vente_marchandises",
        "prestation_services",
        "retenue_a_la_source",
        "reglement_fournisseur",
        "encaissement_client",
        "frais_bancaires",
        "frais_operateur_monnaie_electronique",
        "virement_interne_sortie",
        "virement_interne_entree",
        "prelevement_paiement_recu_client",
        "prelevement_paiement_recu_produit",
        // Avoirs (L4-40).
        "avoir_achat_marchandises",
        "avoir_achat_matieres_fournitures",
        "avoir_transport",
        "avoir_services_exterieurs",
        "avoir_immobilisation",
        "avoir_achat_non_ventile",
        "avoir_vente_marchandises",
        "avoir_prestation_services",
        "avoir_vente_non_ventile",
    ] {
        assert!(codes.contains(&attendu), "type absent : {attendu}");
    }
    assert_eq!(codes.len(), 25);
}

#[test]
fn chaque_type_et_chaque_ligne_cite_sa_source_et_sa_confirmation() {
    for t in types().types() {
        assert_ne!(t.source().trim(), "", "{}", t.code());
        assert_ne!(t.lignes().len(), 0);
        for l in t.lignes() {
            assert_ne!(l.source().trim(), "", "{}", t.code());
            if l.categorie() != CategorieLigne::RoleDossier {
                assert!(
                    l.source().contains("p. PDF"),
                    "{} : {}",
                    t.code(),
                    l.source()
                );
            }
        }
    }
}

#[test]
fn les_pages_de_la_liste_officielle_sont_citees_pour_chaque_tronc() {
    let r = officiel();
    for t in types().types() {
        for l in t.lignes() {
            let pages = crate::ecritures_types::pages_de_la_liste(l.source());
            for tronc in l.troncs() {
                let page = r.compte(tronc).unwrap().page();
                assert!(pages.contains(&page), "{tronc} : {pages:?}");
            }
        }
    }
}

#[test]
fn les_pages_se_comparent_comme_des_entiers() {
    use crate::ecritures_types::pages_de_la_liste;
    let src = "AUDCIF + SYSCOHADA, JO OHADA 15/02/2017, Titre VII §3, p. PDF 226 (21), 227 (22) ; Guide, p. PDF 202 (4812)";
    assert_eq!(pages_de_la_liste(src), [226, 227]);
    // Ni un numéro de compte entre parenthèses, ni une page du Guide, ni un entier plus long.
    assert_eq!(pages_de_la_liste("Titre VII §3, p. PDF 2530 (601)"), [2530]);
    assert_eq!(
        pages_de_la_liste("Guide, p. PDF 253 (601)"),
        Vec::<u16>::new()
    );
    assert_eq!(
        pages_de_la_liste("Titre VII §3, p. PDF 25 (253), 26 (254)"),
        [25, 26]
    );
}

#[test]
fn les_troncs_de_tva_ont_le_role_declare() {
    let r = officiel();
    let tva = r.comptes_de_tva().unwrap();
    for t in types().types() {
        for l in t
            .lignes()
            .iter()
            .filter(|l| l.categorie() == CategorieLigne::Tva)
        {
            for tronc in l.troncs() {
                assert_eq!(tva.role(tronc), l.role_tva(), "{tronc}");
            }
        }
    }
}

#[test]
fn tva_par_nature_selon_la_liste_officielle_et_le_guide() {
    let t = types();
    let tva = |code: &str| -> Vec<String> {
        t.type_de_code(code)
            .unwrap()
            .lignes()
            .iter()
            .filter(|l| l.categorie() == CategorieLigne::Tva)
            .flat_map(|l| l.troncs().iter().map(|x| x.as_str().to_owned()))
            .collect()
    };
    assert_eq!(tva("achat_marchandises"), ["4452"]);
    assert_eq!(tva("transport"), ["4453"]);
    assert_eq!(tva("services_exterieurs"), ["4454"]);
    assert_eq!(tva("immobilisation"), ["4451"]);
    assert_eq!(tva("vente_marchandises"), ["4431"]);
    // Écart de la spec §8.6 (4431) avec la liste officielle et le Guide p. PDF 36 (4432) : les
    // deux sont candidats, le compte officiel en premier.
    assert_eq!(tva("prestation_services"), ["4432", "4431"]);
}

#[test]
fn troncs_candidats_par_piece_et_categorie() {
    let t = types();
    let tous = tous(&t);
    assert_eq!(
        troncs(&t.troncs_candidats("facture_achat", CategorieLigne::Charge, &tous)),
        ["601", "602", "604", "605", "61", "62", "63"]
    );
    assert_eq!(
        troncs(&t.troncs_candidats("facture_achat", CategorieLigne::Immobilisation, &tous)),
        ["21", "22", "23", "24"]
    );
    assert_eq!(
        troncs(&t.troncs_candidats("facture_vente", CategorieLigne::Produit, &tous)),
        ["701", "706"]
    );
    assert_eq!(
        t.troncs_candidats("facture_vente", CategorieLigne::Charge, &tous),
        Vec::<NumeroCompte>::new()
    );
    assert_eq!(
        t.troncs_candidats("piece_inconnue", CategorieLigne::Charge, &tous),
        Vec::<NumeroCompte>::new()
    );
}

#[test]
fn les_lignes_de_tiers_portent_un_compte_collectif() {
    let r = officiel();
    for t in types().types() {
        for l in t
            .lignes()
            .iter()
            .filter(|l| l.categorie() == CategorieLigne::Tiers)
        {
            assert!(l.tiers().is_some());
            for tronc in l.troncs() {
                assert!(r.compte(tronc).unwrap().est_collectif(), "{tronc}");
            }
        }
    }
}

#[test]
fn la_retenue_est_une_ligne_seule_et_le_reste_est_complet() {
    let t = types();
    for e in t.types() {
        assert_eq!(
            e.est_complete(),
            e.code() != "retenue_a_la_source",
            "{}",
            e.code()
        );
    }
    let retenue = t.type_de_code("retenue_a_la_source").unwrap();
    assert_eq!(retenue.lignes().len(), 1);
    assert_eq!(retenue.lignes()[0].sens(), Sens::Credit);
    assert_eq!(retenue.a_confirmer_par(), Confirmation::Fiscaliste);
}

#[test]
fn le_prelevement_n_apparait_que_par_un_code_generique() {
    let t = types();
    let dependants: Vec<&str> = t
        .types()
        .iter()
        .filter(|e| e.prelevement().is_some())
        .map(EcritureType::code)
        .collect();
    assert_eq!(
        dependants,
        [
            "prelevement_paiement_recu_client",
            "prelevement_paiement_recu_produit"
        ]
    );
    for e in t.types().iter().filter(|e| e.prelevement().is_some()) {
        assert_eq!(e.prelevement(), Some("PRELEVEMENT_PAIEMENT_RECU"));
        // Le compte du prélèvement est un rôle du dossier, jamais un numéro.
        assert!(e.lignes().iter().any(|l| {
            l.categorie() == CategorieLigne::RoleDossier
                && l.role_compte() == Some(RoleCompte::ChargePrelevement)
        }));
    }
}

#[test]
fn applicables_suit_les_prelevements_du_pays() {
    let t = types();
    let sans: Vec<&str> = t.applicables(&[]).map(EcritureType::code).collect();
    assert_eq!(sans.len(), 23);
    assert!(!sans.iter().any(|c| c.starts_with("prelevement")));
    let avec: Vec<&str> = t
        .applicables(&["PRELEVEMENT_PAIEMENT_RECU", "TAXE_TRANSFERT_ARGENT"])
        .map(EcritureType::code)
        .collect();
    assert_eq!(avec.len(), 25);
    // Un autre prélèvement du pays n'active pas ces types.
    assert_eq!(t.applicables(&["TAXE_TRANSFERT_ARGENT"]).count(), 23);
}

#[test]
fn les_donnees_ne_nomment_aucun_pays() {
    // Citations de moteurs de référence admises : un nom de fichier d'Odoo, pas une valeur de
    // pays (le module `l10n_sn` et son fichier de taxes sont les seuls à porter ce suffixe).
    const LISTE_BLANCHE: [&str; 2] = ["l10n_sn", "account.tax-sn.csv"];
    const INTERDITS: [&str; 12] = [
        "senegal",
        "sénégal",
        "cgi",
        "xof",
        "fcfa",
        "ninea",
        "220 ter",
        "2025-17",
        "7853",
        "loi n°",
        "0,5 %",
        "uemoa",
    ];
    let t = types();
    let mut textes: Vec<String> = Vec::new();
    for d in t.documents() {
        textes.push(format!("{} {} {}", d.code(), d.intitule(), d.source()));
    }
    for e in t.types() {
        textes.push(format!("{} {} {}", e.code(), e.intitule(), e.source()));
        for l in e.lignes() {
            textes.push(l.source().to_owned());
        }
    }
    for texte in textes {
        let mut texte = texte.to_lowercase();
        for ok in LISTE_BLANCHE {
            texte = texte.replace(ok, "");
        }
        for interdit in INTERDITS {
            assert!(!texte.contains(interdit), "« {interdit} » dans : {texte}");
        }
    }
}

#[test]
fn encaissement_et_reglement_couvrent_les_memes_types_de_tresorerie() {
    let t = types();
    let ligne_tresorerie = |code: &str| {
        t.type_de_code(code)
            .unwrap()
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Tresorerie)
            .unwrap()
            .types_tresorerie()
            .to_vec()
    };
    assert_eq!(
        ligne_tresorerie("encaissement_client"),
        ligne_tresorerie("reglement_fournisseur")
    );
    assert_eq!(
        t.type_de_code("encaissement_client").unwrap().documents(),
        t.type_de_code("reglement_fournisseur").unwrap().documents()
    );
}

#[test]
fn le_type_de_journal_est_celui_du_document() {
    let t = types();
    for e in t.types() {
        if e.documents().iter().any(|d| d == "facture_achat") && e.est_complete() {
            assert_eq!(e.type_journal(), Some(TypeJournal::Achats), "{}", e.code());
        }
        if e.documents().iter().any(|d| d == "facture_vente") {
            assert_eq!(e.type_journal(), Some(TypeJournal::Ventes), "{}", e.code());
        }
        // Un avoir se passe dans le journal de sa facture (spec §8.2 : achats, ventes).
        if e.documents().iter().any(|d| d == "avoir_achat") {
            assert_eq!(e.type_journal(), Some(TypeJournal::Achats), "{}", e.code());
        }
        if e.documents().iter().any(|d| d == "avoir_vente") {
            assert_eq!(e.type_journal(), Some(TypeJournal::Ventes), "{}", e.code());
        }
    }
}

// --- Avoirs (L4-40) --------------------------------------------------------------------------

/// Codes des types d'avoir qui contre-passent un type de facture (les autres sont les types
/// « non ventilés », seconds candidats de la décision D3).
const AVOIRS_MIROIRS: [&str; 7] = [
    "achat_marchandises",
    "achat_matieres_fournitures",
    "transport",
    "services_exterieurs",
    "immobilisation",
    "vente_marchandises",
    "prestation_services",
];

#[test]
fn les_documents_d_avoir_sont_declares_comme_tels() {
    let t = types();
    for (code, avoir) in [
        ("facture_achat", false),
        ("facture_vente", false),
        ("avoir_achat", true),
        ("avoir_vente", true),
        ("releve_bancaire", false),
        ("releve_mobile_money", false),
    ] {
        let d = t.documents().iter().find(|d| d.code() == code).unwrap();
        assert_eq!(d.est_avoir(), avoir, "{code}");
        let operation = match code {
            "facture_achat" | "avoir_achat" => Some(Operation::Achat),
            "facture_vente" | "avoir_vente" => Some(Operation::Vente),
            _ => None,
        };
        assert_eq!(d.operation(), operation, "{code}");
    }
    let avoirs: Vec<&str> = t
        .types()
        .iter()
        .filter(|e| e.est_avoir())
        .map(EcritureType::code)
        .collect();
    assert_eq!(avoirs.len(), 9);
    for e in t.types() {
        assert_eq!(
            e.est_avoir(),
            e.code().starts_with("avoir_"),
            "{}",
            e.code()
        );
    }
}

/// D1, D2 et D8 : l'avoir reprend les troncs, les rôles de TVA et les types de tiers de sa
/// facture, ligne à ligne, avec le sens inversé ; même type de journal.
#[test]
fn l_avoir_est_la_contre_passation_de_la_facture() {
    let t = types();
    for code in AVOIRS_MIROIRS {
        let facture = t.type_de_code(code).unwrap();
        let avoir = t.type_de_code(&format!("avoir_{code}")).unwrap();
        assert_eq!(avoir.type_journal(), facture.type_journal(), "{code}");
        assert_eq!(avoir.lignes().len(), facture.lignes().len(), "{code}");
        assert!(avoir.est_complete(), "{code}");
        assert_eq!(avoir.a_confirmer_par(), Confirmation::ExpertComptable);
        let achat = facture.documents() == ["facture_achat"];
        assert_eq!(
            avoir.documents(),
            [if achat { "avoir_achat" } else { "avoir_vente" }]
        );
        for (la, lf) in avoir.lignes().iter().zip(facture.lignes()) {
            assert_eq!(la.sens(), lf.sens().inverse(), "{code}");
            assert_eq!(la.categorie(), lf.categorie(), "{code}");
            assert_eq!(la.troncs(), lf.troncs(), "{code}");
            assert_eq!(la.role_tva(), lf.role_tva(), "{code}");
            assert_eq!(la.tiers(), lf.tiers(), "{code}");
        }
    }
}

/// D2 : le compte du tiers d'un avoir est 401x ou 411x (collectif de la facture), jamais 409 ou
/// 419 ; la TVA est celle de la facture (D8) ; chaque ligne cite une page.
#[test]
fn le_tiers_et_la_tva_d_un_avoir_sont_ceux_de_la_facture() {
    let t = types();
    for e in t.types().iter().filter(|e| e.est_avoir()) {
        let achat = e.documents() == ["avoir_achat"];
        for l in e.lignes() {
            assert!(l.source().contains("p. PDF"), "{}", e.code());
            match l.categorie() {
                CategorieLigne::Tiers => {
                    let attendus: &[&str] = if e.code() == "avoir_immobilisation" {
                        &["481", "404"]
                    } else if achat {
                        &["401"]
                    } else {
                        &["411"]
                    };
                    assert_eq!(troncs(l.troncs()), attendus, "{}", e.code());
                    // Fournisseur : débit (dette diminuée) ; client : crédit (créance diminuée).
                    assert_eq!(l.sens(), if achat { Sens::Debit } else { Sens::Credit });
                }
                CategorieLigne::Tva => {
                    // TVA récupérable de l'achat au crédit, TVA facturée de la vente au débit.
                    assert_eq!(l.sens(), if achat { Sens::Credit } else { Sens::Debit });
                    assert_eq!(
                        l.role_tva(),
                        Some(if achat {
                            RoleCompteTva::Recuperable
                        } else {
                            RoleCompteTva::Facturee
                        })
                    );
                }
                CategorieLigne::Charge | CategorieLigne::Immobilisation => {
                    assert!(achat);
                    assert_eq!(l.sens(), Sens::Credit, "{}", e.code());
                }
                CategorieLigne::Produit => {
                    assert!(!achat);
                    assert_eq!(l.sens(), Sens::Debit, "{}", e.code());
                }
                autre => panic!("{} : catégorie inattendue {autre:?}", e.code()),
            }
        }
    }
}

/// D3 : le défaut est la contre-passation du compte de la facture ; les comptes « non ventilés »
/// (6019 à 6089, 7019) ne figurent que dans des types seconds, après les types miroirs, et
/// signalent leur confirmation attendue.
#[test]
fn les_comptes_non_ventiles_ne_sont_que_des_seconds_candidats() {
    let t = types();
    let tous = tous(&t);
    assert_eq!(
        troncs(&t.troncs_candidats("avoir_achat", CategorieLigne::Charge, &tous)),
        [
            "601", "602", "604", "605", "61", "62", "63", "6019", "6029", "6049", "6059", "6089"
        ]
    );
    assert_eq!(
        troncs(&t.troncs_candidats("avoir_vente", CategorieLigne::Produit, &tous)),
        ["701", "706", "7019"]
    );
    assert_eq!(
        troncs(&t.troncs_candidats("avoir_achat", CategorieLigne::Immobilisation, &tous)),
        ["21", "22", "23", "24"]
    );
    for code in ["avoir_achat_non_ventile", "avoir_vente_non_ventile"] {
        let e = t.type_de_code(code).unwrap();
        assert_eq!(e.a_confirmer_par(), Confirmation::ExpertComptable);
        assert!(e.source().contains("D3"), "{code}");
        // Le type second vient après tous les types miroirs de la même pièce.
        let rang = |c: &str| t.types().iter().position(|x| x.code() == c).unwrap();
        for miroir in AVOIRS_MIROIRS {
            let m = format!("avoir_{miroir}");
            if t.type_de_code(&m).unwrap().documents() == e.documents() {
                assert!(rang(&m) < rang(code), "{m} avant {code}");
            }
        }
    }
    // Aucun type de facture ne porte ces comptes à terminaison 9 comme tronc.
    for e in t.types().iter().filter(|e| !e.est_avoir()) {
        for l in e.lignes() {
            for tronc in l.troncs() {
                assert!(!["6019", "7019"].contains(&tronc.as_str()), "{}", e.code());
            }
        }
    }
}

#[test]
fn les_sources_des_avoirs_citent_le_guide_et_aucun_pays() {
    let t = types();
    for e in t.types().iter().filter(|e| e.est_avoir()) {
        assert!(e.source().contains("L4-40"), "{}", e.code());
        assert!(e.source().contains("Guide"), "{}", e.code());
    }
    // La contradiction du Guide avec la liste officielle (D3) est dite, pas masquée.
    assert!(
        t.type_de_code("avoir_vente_non_ventile")
            .unwrap()
            .source()
            .contains("CONTRADICTION")
    );
}

// --- Jeu de données factice (pays ZZ) --------------------------------------------------------

/// Un pays factice (ZZ) ne change pas le socle : il fournit seulement la liste de ses
/// prélèvements. Ce jeu inventé prouve que le chargeur n'a besoin d'aucun champ de pays.
const FACTICE_ZZ: &str = r#"
[[document]]
code = "facture_zz"
intitule = "Facture factice"
source = "Jeu de test ZZ, p. PDF 1"

[[ecriture_type]]
code = "achat_zz"
intitule = "Achat factice"
source = "Jeu de test ZZ"
documents = ["facture_zz"]
type_journal = "achats"
complete = true
a_confirmer_par = "expert_comptable"
prelevement = "PRELEVEMENT_ZZ"

[[ecriture_type.ligne]]
sens = "debit"
categorie = "charge"
troncs = ["605"]
source = "Liste officielle, Titre VII §3, p. PDF 254 (605)"

[[ecriture_type.ligne]]
sens = "credit"
categorie = "tiers"
tiers = "fournisseur"
troncs = ["401"]
source = "Liste officielle, Titre VII §3, p. PDF 240 (401)"
"#;

#[test]
fn un_jeu_factice_zz_se_charge_sans_toucher_au_socle() {
    let r = officiel();
    let zz = r.ecritures_types_depuis_toml(FACTICE_ZZ).unwrap();
    assert_eq!(zz.types().len(), 1);
    assert_eq!(zz.applicables(&[]).count(), 0);
    assert_eq!(zz.applicables(&["PRELEVEMENT_ZZ"]).count(), 1);
    // Le socle livré reste le même quel que soit le jeu chargé.
    assert_eq!(r.ecritures_types().unwrap(), types());
}

// --- Rejets --------------------------------------------------------------------------------

#[test]
fn rejette_un_champ_inconnu_comme_un_pays() {
    let texte = TEXTE.replacen("complete = true", "complete = true\npays = \"ZZ\"", 1);
    assert!(rejet(&texte).contains("pays"));
}

#[test]
fn rejette_un_avoir_au_sens_de_la_facture() {
    // Une charge au débit sur un avoir d'achat : c'est le sens d'une facture.
    let texte = TEXTE.replacen(
        "sens = \"credit\"\ncategorie = \"charge\"\ntroncs = [\"601\"]",
        "sens = \"debit\"\ncategorie = \"charge\"\ntroncs = [\"601\"]",
        2,
    );
    assert!(rejet(&texte).contains("sens inattendu"));
    // Une TVA récupérable au débit sur un avoir d'achat, une TVA facturée au crédit sur un avoir
    // de vente.
    let texte = TEXTE.replacen(
        "sens = \"credit\"\ncategorie = \"tva\"\nrole_tva = \"recuperable\"",
        "sens = \"debit\"\ncategorie = \"tva\"\nrole_tva = \"recuperable\"",
        1,
    );
    assert!(rejet(&texte).contains("sens inattendu"));
}

/// Remplace la **dernière** occurrence de `ancien` (les types d'avoir sont en fin de fichier).
fn remplacer_derniere(texte: &str, ancien: &str, nouveau: &str) -> String {
    let i = texte.rfind(ancien).expect("motif absent");
    format!("{}{nouveau}{}", &texte[..i], &texte[i + ancien.len()..])
}

#[test]
fn rejette_un_compte_de_tiers_du_mauvais_cote() {
    // Facture d'achat : le fournisseur est au crédit.
    let texte = TEXTE.replacen(
        "sens = \"credit\"\ncategorie = \"tiers\"\ntiers = \"fournisseur\"",
        "sens = \"debit\"\ncategorie = \"tiers\"\ntiers = \"fournisseur\"",
        1,
    );
    assert!(rejet(&texte).contains("mauvais côté"));
    // Avoir d'achat : le fournisseur est au débit, jamais au crédit.
    let texte = remplacer_derniere(
        TEXTE,
        "sens = \"debit\"\ncategorie = \"tiers\"\ntiers = \"fournisseur\"",
        "sens = \"credit\"\ncategorie = \"tiers\"\ntiers = \"fournisseur\"",
    );
    assert!(rejet(&texte).contains("mauvais côté"));
    // Avoir de vente : le client est au crédit, jamais au débit.
    let texte = remplacer_derniere(
        TEXTE,
        "sens = \"credit\"\ncategorie = \"tiers\"\ntiers = \"client\"",
        "sens = \"debit\"\ncategorie = \"tiers\"\ntiers = \"client\"",
    );
    assert!(rejet(&texte).contains("mauvais côté"));
    // Facture de vente : le client est au débit.
    let texte = TEXTE.replacen(
        "sens = \"debit\"\ncategorie = \"tiers\"\ntiers = \"client\"",
        "sens = \"credit\"\ncategorie = \"tiers\"\ntiers = \"client\"",
        1,
    );
    assert!(rejet(&texte).contains("mauvais côté"));
}

#[test]
fn rejette_une_operation_inconnue_absente_d_un_avoir_ou_melangee() {
    let texte = TEXTE.replacen("operation = \"achat\"", "operation = \"troc\"", 1);
    assert!(rejet(&texte).contains("opération inconnue"));
    let texte = TEXTE.replacen("avoir = true\noperation = \"achat\"", "avoir = true", 1);
    assert!(rejet(&texte).contains("un avoir déclare son opération"));
    let texte = TEXTE.replacen(
        "documents = [\"facture_achat\"]",
        "documents = [\"facture_achat\", \"facture_vente\"]",
        1,
    );
    assert!(rejet(&texte).contains("opérations différentes"));
}

#[test]
fn rejette_un_type_qui_melange_facture_et_avoir() {
    let texte = TEXTE.replacen(
        "documents = [\"avoir_achat\"]",
        "documents = [\"avoir_achat\", \"facture_achat\"]",
        1,
    );
    assert!(rejet(&texte).contains("mélangées"));
}

#[test]
fn rejette_un_avoir_declare_sur_une_facture() {
    // Retirer `avoir = true` rend le type d'avoir faux : ses lignes ont le sens inverse.
    let texte = TEXTE.replacen("avoir = true", "avoir = false", 1);
    assert!(rejet(&texte).contains("sens inattendu"));
}

#[test]
fn rejette_un_tronc_absent_de_la_liste_officielle() {
    let texte = TEXTE.replacen("troncs = [\"601\"]", "troncs = [\"6019999\"]", 1);
    assert!(rejet(&texte).contains("6019999") || rejet(&texte).contains("invalide"));
}

#[test]
fn rejette_une_charge_au_credit_et_un_tronc_de_la_mauvaise_nature() {
    let texte = TEXTE.replacen(
        "sens = \"debit\"\ncategorie = \"charge\"",
        "sens = \"credit\"\ncategorie = \"charge\"",
        1,
    );
    assert!(rejet(&texte).contains("sens inattendu"));
    let texte = TEXTE.replacen("troncs = [\"601\"]", "troncs = [\"701\"]", 1);
    assert!(rejet(&texte).contains("nature ou rôle inattendu"));
}

#[test]
fn rejette_une_page_absente_de_la_source() {
    let texte = TEXTE.replacen("p. PDF 253 (601)", "p. PDF 999 (601)", 1);
    assert!(rejet(&texte).contains("ne figure pas dans la source"));
}

#[test]
fn rejette_une_page_qui_n_est_qu_une_sous_chaine_d_un_autre_nombre() {
    // 253 est la page de 601 : « 2530 » la contient comme sous-chaîne, pas comme entier.
    let texte = TEXTE.replacen("p. PDF 253 (601)", "p. PDF 2530 (601)", 1);
    assert!(rejet(&texte).contains("ne figure pas dans la source"));
}

#[test]
fn rejette_une_source_sans_page() {
    let texte = TEXTE.replacen(
        "source = \"Marque `virement_interne` de comptes.toml : 585 (fiche du compte 58, p. PDF 430 ; liste officielle p. PDF 252)\"",
        "source = \"Marque de comptes.toml\"",
        1,
    );
    assert!(rejet(&texte).contains("sans page"));
}

#[test]
fn rejette_un_tiers_sur_un_compte_non_collectif_et_un_type_non_admis() {
    let texte = TEXTE.replacen(
        "categorie = \"tiers\"\ntiers = \"fournisseur\"\ntroncs = [\"401\"]",
        "categorie = \"tiers\"\ntiers = \"fournisseur\"\ntroncs = [\"4452\"]",
        1,
    );
    assert!(rejet(&texte).contains("collectif"));
    let texte = TEXTE.replacen(
        "categorie = \"tiers\"\ntiers = \"fournisseur\"\ntroncs = [\"401\"]",
        "categorie = \"tiers\"\ntiers = \"client\"\ntroncs = [\"401\"]",
        1,
    );
    assert!(rejet(&texte).contains("type de tiers non admis"));
}

#[test]
fn rejette_un_compte_de_tva_au_mauvais_role() {
    let texte = TEXTE.replacen("troncs = [\"4452\"]", "troncs = [\"4431\"]", 1);
    assert!(rejet(&texte).contains("nature ou rôle inattendu"));
}

#[test]
fn rejette_les_champs_incoherents_avec_la_categorie() {
    let texte = TEXTE.replacen(
        "categorie = \"tresorerie\"\ntypes_tresorerie = [\"banque\"]",
        "categorie = \"tresorerie\"\ntypes_tresorerie = [\"banque\"]\ntroncs = [\"521\"]",
        1,
    );
    assert!(rejet(&texte).contains("champs incohérents"));
}

#[test]
fn rejette_un_type_de_tresorerie_un_role_et_une_confirmation_inconnus() {
    assert!(
        rejet(&TEXTE.replacen(
            "types_tresorerie = [\"portefeuille\"]",
            "types_tresorerie = [\"tiroir\"]",
            1
        ))
        .contains("trésorerie")
    );
    assert!(
        rejet(&TEXTE.replacen(
            "role_compte = \"charge_prelevement\"",
            "role_compte = \"charge_inventee\"",
            1
        ))
        .contains("rôle inconnu")
    );
    assert!(
        rejet(&TEXTE.replacen(
            "a_confirmer_par = \"fiscaliste\"",
            "a_confirmer_par = \"devin\"",
            1
        ))
        .contains("confirmation")
    );
}

#[test]
fn rejette_une_ecriture_complete_sans_credit_et_une_piece_non_declaree() {
    let texte = TEXTE
        .replacen(
            "code = \"retenue_a_la_source\"",
            "code = \"retenue_a_la_source\"\n# marqueur",
            1,
        )
        .replacen("complete = false", "complete = true", 1);
    assert!(rejet(&texte).contains("sans débit ou sans crédit"));
    let texte = TEXTE.replacen(
        "documents = [\"facture_achat\"]",
        "documents = [\"facture_x\"]",
        1,
    );
    assert!(rejet(&texte).contains("pièce non déclarée"));
}

#[test]
fn rejette_un_doublon_et_un_code_mal_forme() {
    let double = TEXTE.replacen("code = \"transport\"", "code = \"achat_marchandises\"", 1);
    assert!(rejet(&double).contains("défini deux fois"));
    let mal = TEXTE.replacen("code = \"transport\"", "code = \"Transport\"", 1);
    assert!(rejet(&mal).contains("mal formé"));
    let prel = TEXTE.replacen(
        "prelevement = \"PRELEVEMENT_PAIEMENT_RECU\"",
        "prelevement = \"prelevement\"",
        1,
    );
    assert!(rejet(&prel).contains("prélèvement mal formé"));
}

#[test]
fn rejette_une_immobilisation_en_amortissement() {
    let texte = TEXTE
        .replacen(
            "troncs = [\"21\", \"22\", \"23\", \"24\"]",
            "troncs = [\"28\"]",
            1,
        )
        .replacen("p. PDF 226 (21)", "p. PDF 232 (28), p. PDF 226 (21)", 1);
    assert!(rejet(&texte).contains("nature ou rôle inattendu"));
}

proptest! {
    /// Quels que soient la pièce et la catégorie, les troncs candidats n'ont pas de doublon et
    /// sont tous des comptes de la liste officielle.
    #[test]
    fn troncs_candidats_sans_doublon_et_officiels(d in 0usize..6, c in 0usize..9) {
        let r = officiel();
        let t = types();
        let document = t.documents().get(d).map_or("inconnue", DocumentIa::code);
        let tous = tous(&t);
        let candidats = t.troncs_candidats(document, CategorieLigne::TOUTES[c], &tous);
        for (i, tronc) in candidats.iter().enumerate() {
            prop_assert!(r.compte(tronc).is_some());
            prop_assert!(!candidats[..i].contains(tronc));
        }
    }
}

// --- Paramètres de l'IA ----------------------------------------------------------------------

fn rejet_parametres(texte: &str) -> String {
    match officiel().parametres_ia_depuis_toml(texte) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("données invalides acceptées"),
    }
}

#[test]
fn parametres_par_defaut_sources() {
    let p = officiel().parametres_ia().unwrap();
    assert_eq!(p.valeur("corrections_avant_regle"), Some(3));
    assert_eq!(p.valeur("seuil_suspension_regle"), Some(20));
    assert_eq!(p.valeur("fenetre_suspension_regle"), Some(30));
    assert_eq!(p.valeur("echantillon_minimal_suspension"), Some(5));
    assert_eq!(p.valeur("tolerance_arithmetique"), Some(1));
    assert_eq!(
        p.parametre("echantillon_minimal_suspension")
            .unwrap()
            .origine(),
        "choix_sigma"
    );
    for e in p.entrees() {
        assert_ne!(e.source(), "");
        assert_eq!(
            e.valeur().is_some(),
            e.motif_absence().is_none(),
            "{}",
            e.code()
        );
    }
}

#[test]
fn aucun_chiffre_invente_pour_le_seuil_d_immobilisation_ni_les_exemples() {
    let p = officiel().parametres_ia().unwrap();
    for code in [
        "seuil_immobilisation_probable",
        "exemples_historique_maximum",
    ] {
        let e = p.parametre(code).unwrap();
        assert_eq!(e.valeur(), None);
        assert!(e.motif_absence().is_some());
    }
}

#[test]
fn rejette_des_parametres_invalides() {
    assert!(
        rejet_parametres(&PARAMETRES.replacen("valeur = 20", "valeur = 120", 1)).contains("100")
    );
    assert!(
        rejet_parametres(&PARAMETRES.replacen("valeur = 3", "valeur = 0", 1)).contains("nulle")
    );
    assert!(
        rejet_parametres(&PARAMETRES.replacen("valeur = 3\n", "", 1)).contains("exactement une")
    );
    assert!(
        rejet_parametres(&PARAMETRES.replacen("origine = \"spec\"", "origine = \"ailleurs\"", 1))
            .contains("origine")
    );
    assert!(
        rejet_parametres(&PARAMETRES.replacen(
            "corrections_avant_regle",
            "seuil_suspension_regle",
            1
        ))
        .contains("deux fois")
    );
    assert!(rejet_parametres(&format!("{PARAMETRES}\npays = \"ZZ\"")).contains("pays"));
}
