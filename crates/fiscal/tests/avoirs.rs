//! Avoirs (L4-40, décision D1, D8 et critère 2 du plan) : les écritures types d'avoir de
//! `syscohada`, appliquées par le constructeur de `compta-core` avec le taux et la devise d'un
//! paquet de pays, donnent une écriture **équilibrée, miroir de la facture** (mêmes comptes, même
//! montants positifs, sens inversé, TVA inversée sur le même compte). Pays réel (SN) et pays
//! factice (ZZ, `tests/fixtures/zz`, jamais dans `data/`).
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use compta_core::{
    CodeJournal, CompteTaxe, Devise, DeviseTenue, EntreeProposition, IdTiers, LigneImputee,
    NatureDocument, NaturePiece, NumeroCompte, PlanComptes, PropositionEcriture, Sens, TexteCourt,
    construire,
};
use fiscal::{ParametresFiscaux, Portee, Registre, Socle};
use rust_decimal::Decimal;
use syscohada::{CategorieLigne, EcritureType, PackPays, Referentiel};
use time::macros::date;

/// Paquet de pays et devise de tenue qui l'accompagne.
struct Pays {
    parametres: ParametresFiscaux,
    tenue: DeviseTenue,
}

fn senegal() -> Pays {
    let registre = Registre::officiel().unwrap();
    let parametres = registre.versions_du_pays("SN").last().unwrap().clone();
    let pack = PackPays::officiel().unwrap();
    let devise = pack.pays_par_code("SN").unwrap().devise();
    let tenue = pack.devise(devise).unwrap().tenue().unwrap();
    Pays { parametres, tenue }
}

fn factice() -> Pays {
    let chemin = |f: &str| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/zz/2026.1")
            .join(f)
    };
    let texte = [
        fs::read_to_string(chemin("version.toml")).unwrap(),
        fs::read_to_string(chemin("regimes-tva.toml")).unwrap(),
        fs::read_to_string(chemin("motifs-exoneration.toml")).unwrap(),
        fs::read_to_string(chemin("prelevements.toml")).unwrap(),
    ]
    .join("\n");
    let parametres =
        ParametresFiscaux::depuis_texte(&Socle::officiel().unwrap(), Portee::Pack, &texte).unwrap();
    // Devise inventée du pays factice : aucune valeur réelle.
    let tenue = DeviseTenue::nouvelle(Devise::parse("ZZZ").unwrap(), 2).unwrap();
    Pays { parametres, tenue }
}

/// Première feuille (compte de mouvement) du plan sous un tronc.
fn feuille(plan: &PlanComptes, tronc: &NumeroCompte) -> NumeroCompte {
    plan.comptes()
        .map(|c| c.numero().clone())
        .find(|n| {
            n.as_str().starts_with(tronc.as_str()) && plan.compte_de_mouvement_actif(n).is_ok()
        })
        .unwrap_or_else(|| panic!("aucune feuille sous {tronc}"))
}

fn formes(p: &PropositionEcriture) -> Vec<(NumeroCompte, Sens, Decimal)> {
    p.ecriture()
        .lignes()
        .iter()
        .map(|l| (l.compte().clone(), l.sens(), l.debit() + l.credit()))
        .collect()
}

fn entree(
    plan: &PlanComptes,
    pays: &Pays,
    t: &EcritureType,
    piece: NaturePiece,
) -> (EntreeProposition, Vec<(NumeroCompte, Sens)>) {
    let achat = t.documents().iter().all(|d| d.ends_with("achat"));
    let ligne = |categories: &[CategorieLigne]| {
        t.lignes()
            .iter()
            .find(|l| categories.contains(&l.categorie()))
            .unwrap()
    };
    let charge = ligne(&[
        CategorieLigne::Charge,
        CategorieLigne::Produit,
        CategorieLigne::Immobilisation,
    ]);
    let tva = ligne(&[CategorieLigne::Tva]);
    let tiers = ligne(&[CategorieLigne::Tiers]);
    let compte_charge = feuille(plan, &charge.troncs()[0]);
    let compte_tva = feuille(plan, &tva.troncs()[0]);
    let compte_tiers = feuille(plan, &tiers.troncs()[0]);
    let taux = *pays.parametres.taux_du_role("normal").unwrap();
    // Ce que les données disent, ligne par ligne (charge ou produit, TVA, tiers).
    let attendu = vec![
        (compte_charge.clone(), charge.sens()),
        (compte_tva.clone(), tva.sens()),
        (compte_tiers.clone(), tiers.sens()),
    ];
    let entree = EntreeProposition {
        nature: if achat {
            NatureDocument::Achat
        } else {
            NatureDocument::Vente
        },
        nature_piece: piece,
        journal: CodeJournal::parse(if achat { "AC" } else { "VT" }).unwrap(),
        date: date!(2026 - 08 - 01),
        libelle: TexteCourt::parse("Pièce de test").unwrap(),
        tenue: pays.tenue,
        devise_document: pays.tenue,
        cours: None,
        compte_tiers,
        tiers: Some(IdTiers::parse("T1").unwrap()),
        lignes: vec![LigneImputee {
            compte: compte_charge,
            base: Decimal::new(100_000, 0),
            taux: Some(taux),
            etiquette_base: None,
        }],
        taxes: vec![CompteTaxe {
            taux,
            compte: compte_tva,
            etiquette: None,
        }],
        compte_ecart_change: None,
        piece: None,
        version_parametres: None,
    };
    (entree, attendu)
}

fn verifier(pays: &Pays) {
    let referentiel = Referentiel::officiel().unwrap();
    let plan = PlanComptes::depuis_referentiel(referentiel.comptes_reference().unwrap()).unwrap();
    let types = referentiel.ecritures_types().unwrap();
    let mut verifies = 0;
    for t in types.types().iter().filter(|t| t.est_avoir()) {
        let (en_avoir, attendu_avoir) = entree(&plan, pays, t, NaturePiece::Avoir);
        let avoir = construire(&plan, &en_avoir).unwrap();
        // Le sens des données d'avoir est celui que produit le constructeur.
        let obtenu: Vec<_> = avoir
            .ecriture()
            .lignes()
            .iter()
            .map(|l| (l.compte().clone(), l.sens()))
            .collect();
        assert_eq!(obtenu, attendu_avoir, "{}", t.code());
        // Miroir de la facture construite sur les mêmes comptes : sens inversé, mêmes montants.
        let facture = construire(
            &plan,
            &EntreeProposition {
                nature_piece: NaturePiece::Facture,
                ..en_avoir
            },
        )
        .unwrap();
        let miroir: Vec<_> = formes(&facture)
            .into_iter()
            .map(|(c, s, m)| (c, s.inverse(), m))
            .collect();
        assert_eq!(formes(&avoir), miroir, "{}", t.code());
        assert_eq!(avoir.totaux(), facture.totaux(), "{}", t.code());
        assert!(avoir.totaux().tva > Decimal::ZERO, "{}", t.code());
        verifies += 1;
    }
    assert_eq!(verifies, 9);
}

#[test]
fn les_avoirs_sont_equilibres_et_miroirs_de_la_facture_au_senegal() {
    verifier(&senegal());
}

#[test]
fn les_avoirs_sont_equilibres_et_miroirs_de_la_facture_dans_le_pays_factice_zz() {
    verifier(&factice());
}
