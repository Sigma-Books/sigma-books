//! Politique de localisation (ADR 0036 point 2) et plafonds (ADR 0039 point 4) : refus par défaut,
//! hors territoire, attestation, rétention, restriction du dossier, désactivation à mi-parcours.
//! Les pays sont fictifs (`ZZ`, `ZY`, `ZX`) : aucune valeur d'un pays réel.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::str::FromStr;

use ia::schema::Etape;
use ia::{
    AppelEnvisage, Attestation, AutorisationPays, ClasseDonnees, CodePays, Consommation, Decision,
    DemandeTraitement, Engagements, ExigencesPays, FournisseurDeclare, ModeHebergement, MotifRefus,
    NomLogique, ParametreDossier, Plafond, Plafonds, PlafondsMois, PlafondsPiece,
    PolitiqueInstance, RefusPlafond, Region, RestrictionDossier, Tarif, evaluer,
};
use proptest::prelude::*;
use rust_decimal::Decimal;

fn nom(t: &str) -> NomLogique {
    NomLogique::new(t).unwrap()
}
fn pays(t: &str) -> CodePays {
    CodePays::new(t).unwrap()
}
fn etapes(e: &[Etape]) -> BTreeSet<Etape> {
    e.iter().copied().collect()
}

/// Un fournisseur à deux régions : `local` (pays ZZ, mode instance) et `etranger` (pays ZY, tiers).
fn politique(aucune_retention: bool) -> PolitiqueInstance {
    let toutes = etapes(&[Etape::Classification, Etape::Extraction, Etape::Imputation]);
    let p = PolitiqueInstance {
        activee: true,
        fournisseurs: vec![FournisseurDeclare {
            nom: nom("modele_a"),
            regions: vec![
                Region {
                    nom: nom("local"),
                    pays: pays("ZZ"),
                    mode: ModeHebergement::Instance,
                },
                Region {
                    nom: nom("etranger"),
                    pays: pays("ZY"),
                    mode: ModeHebergement::Tiers,
                },
            ],
            etapes: toutes.clone(),
            classes: [
                ClasseDonnees::ImagesPiece,
                ClasseDonnees::ChampsExtraits,
                ClasseDonnees::ContexteImputation,
            ]
            .into_iter()
            .collect(),
            engagements: Engagements {
                aucune_retention,
                aucun_entrainement: true,
            },
        }],
        autorisations: ["local", "etranger"]
            .into_iter()
            .map(|r| AutorisationPays {
                pays_dossier: pays("ZZ"),
                fournisseur: nom("modele_a"),
                region: nom(r),
                etapes: toutes.clone(),
            })
            .collect(),
        attestations: vec![],
    };
    p.controler().unwrap();
    p
}

fn dossier_actif() -> ParametreDossier {
    ParametreDossier {
        ia_active: true,
        restriction: RestrictionDossier::default(),
    }
}

fn demande(region: &str, etape: Etape) -> DemandeTraitement {
    DemandeTraitement {
        pays_dossier: pays("ZZ"),
        fournisseur: nom("modele_a"),
        region: nom(region),
        etape,
        classes: ClasseDonnees::de_l_etape(etape),
    }
}

fn attester(p: &mut PolitiqueInstance) {
    p.attestations.push(Attestation {
        pays_dossier: pays("ZZ"),
        fournisseur: nom("modele_a"),
        region: nom("etranger"),
    });
}

const SANS: ExigencesPays = ExigencesPays {
    stockage_territoire: false,
};
const STOCKAGE: ExigencesPays = ExigencesPays {
    stockage_territoire: true,
};

#[test]
fn rien_n_est_autorise_par_defaut() {
    let d = demande("local", Etape::Extraction);
    assert_eq!(
        evaluer(
            &PolitiqueInstance::default(),
            &ParametreDossier::default(),
            SANS,
            &d
        ),
        Decision::Refuse(MotifRefus::IaDesactivee)
    );
    // Instance activée mais politique vide, dossier actif : refus de localisation.
    let vide = PolitiqueInstance {
        activee: true,
        ..PolitiqueInstance::default()
    };
    assert_eq!(
        evaluer(&vide, &dossier_actif(), SANS, &d),
        Decision::Refuse(MotifRefus::LocalisationRefusee)
    );
}

#[test]
fn les_trois_interrupteurs_sont_tous_requis() {
    let d = demande("local", Etape::Extraction);
    let mut p = politique(true);
    assert!(evaluer(&p, &dossier_actif(), SANS, &d).est_autorise());
    p.activee = false;
    assert_eq!(
        evaluer(&p, &dossier_actif(), SANS, &d),
        Decision::Refuse(MotifRefus::IaDesactivee)
    );
    let p = politique(true);
    assert_eq!(
        evaluer(&p, &ParametreDossier::default(), SANS, &d),
        Decision::Refuse(MotifRefus::IaDesactivee)
    );
}

#[test]
fn dans_le_territoire_aucune_attestation_n_est_requise() {
    let p = politique(false);
    assert_eq!(
        evaluer(
            &p,
            &dossier_actif(),
            STOCKAGE,
            &demande("local", Etape::Extraction)
        ),
        Decision::Autorise {
            hors_territoire: false
        }
    );
}

#[test]
fn hors_territoire_exige_une_attestation_puis_la_retention() {
    let d = demande("etranger", Etape::Extraction);
    let mut p = politique(false);
    assert_eq!(
        evaluer(&p, &dossier_actif(), SANS, &d),
        Decision::Refuse(MotifRefus::FormalitesAbsentes)
    );
    attester(&mut p);
    p.controler().unwrap();
    assert_eq!(
        evaluer(&p, &dossier_actif(), SANS, &d),
        Decision::Autorise {
            hors_territoire: true
        }
    );
    // Le paquet exige le stockage sur le territoire et la rétention déclarée n'est pas « aucune ».
    assert_eq!(
        evaluer(&p, &dossier_actif(), STOCKAGE, &d),
        Decision::Refuse(MotifRefus::RetentionDeclaree)
    );
    // Avec « aucune rétention » déclarée, le même paquet autorise.
    let mut p = politique(true);
    attester(&mut p);
    assert!(evaluer(&p, &dossier_actif(), STOCKAGE, &d).est_autorise());
}

#[test]
fn l_attestation_d_un_autre_pays_ou_d_une_autre_region_ne_couvre_pas() {
    let d = demande("etranger", Etape::Extraction);
    let mut p = politique(true);
    p.attestations.push(Attestation {
        pays_dossier: pays("ZX"),
        fournisseur: nom("modele_a"),
        region: nom("etranger"),
    });
    p.attestations.push(Attestation {
        pays_dossier: pays("ZZ"),
        fournisseur: nom("modele_a"),
        region: nom("local"),
    });
    assert_eq!(
        evaluer(&p, &dossier_actif(), SANS, &d),
        Decision::Refuse(MotifRefus::FormalitesAbsentes)
    );
}

#[test]
fn le_triplet_doit_etre_autorise_pour_le_pays_du_dossier() {
    let p = politique(true);
    let mut d = demande("local", Etape::Extraction);
    d.pays_dossier = pays("ZX");
    assert_eq!(
        evaluer(&p, &dossier_actif(), SANS, &d),
        Decision::Refuse(MotifRefus::LocalisationRefusee)
    );
    let mut p = politique(true);
    p.autorisations[0].etapes = etapes(&[Etape::Classification]);
    assert_eq!(
        evaluer(
            &p,
            &dossier_actif(),
            SANS,
            &demande("local", Etape::Extraction)
        ),
        Decision::Refuse(MotifRefus::LocalisationRefusee)
    );
}

#[test]
fn fournisseur_region_et_classes_inconnus_ou_non_declares_sont_refuses() {
    let p = politique(true);
    let mut d = demande("local", Etape::Extraction);
    d.fournisseur = nom("inconnu");
    assert!(!evaluer(&p, &dossier_actif(), SANS, &d).est_autorise());
    let mut d = demande("local", Etape::Extraction);
    d.region = nom("inconnue");
    assert!(!evaluer(&p, &dossier_actif(), SANS, &d).est_autorise());
    let mut d = demande("local", Etape::Extraction);
    d.classes.clear();
    assert!(!evaluer(&p, &dossier_actif(), SANS, &d).est_autorise());
    // Un fournisseur qui ne déclare pas la classe « images » ne les reçoit pas.
    let mut p = politique(true);
    p.fournisseurs[0].classes = [ClasseDonnees::ChampsExtraits].into_iter().collect();
    assert_eq!(
        evaluer(
            &p,
            &dossier_actif(),
            SANS,
            &demande("local", Etape::Extraction)
        ),
        Decision::Refuse(MotifRefus::LocalisationRefusee)
    );
    assert!(
        evaluer(&p, &dossier_actif(), SANS, &{
            let mut d = demande("local", Etape::Imputation);
            d.classes = [ClasseDonnees::ChampsExtraits].into_iter().collect();
            d
        })
        .est_autorise()
    );
}

#[test]
fn le_dossier_restreint_et_ne_peut_pas_elargir() {
    let p = politique(true);
    let d = demande("local", Etape::Extraction);
    let mut dossier = dossier_actif();
    dossier.restriction.etapes = Some(etapes(&[Etape::Classification]));
    assert_eq!(
        evaluer(&p, &dossier, SANS, &d),
        Decision::Refuse(MotifRefus::LocalisationRefusee)
    );
    // Une restriction qui nomme une région que la politique n'autorise pas n'en ouvre aucune.
    let mut dossier = dossier_actif();
    dossier.restriction.regions = Some([nom("etranger")].into_iter().collect());
    assert!(!evaluer(&p, &dossier, SANS, &d).est_autorise());
    let mut p2 = politique(true);
    p2.autorisations.retain(|a| a.region != nom("etranger"));
    assert!(!evaluer(&p2, &dossier, SANS, &demande("etranger", Etape::Extraction)).est_autorise());
    // Fournisseurs vides = rien n'est permis.
    let mut dossier = dossier_actif();
    dossier.restriction.fournisseurs = Some(BTreeSet::new());
    assert!(!evaluer(&p, &dossier, SANS, &d).est_autorise());
}

#[test]
fn les_codes_sont_stables_et_se_replient_sur_la_liste_fermee() {
    assert_eq!(MotifRefus::IaDesactivee.code(), "ia_desactivee");
    assert_eq!(
        MotifRefus::LocalisationRefusee.code(),
        "localisation_refusee"
    );
    assert_eq!(MotifRefus::FormalitesAbsentes.code(), "formalites_absentes");
    assert_eq!(MotifRefus::RetentionDeclaree.code(), "retention_declaree");
    assert_eq!(
        MotifRefus::FormalitesAbsentes.code_manuel(),
        "localisation_refusee"
    );
    assert_eq!(MotifRefus::IaDesactivee.code_manuel(), "ia_desactivee");
}

#[test]
fn une_politique_incoherente_est_refusee() {
    let mut p = politique(true);
    p.attestations.push(Attestation {
        pays_dossier: pays("ZZ"),
        fournisseur: nom("fantome"),
        region: nom("local"),
    });
    assert!(p.controler().is_err());
    let mut p = politique(true);
    p.fournisseurs.push(p.fournisseurs[0].clone());
    assert!(p.controler().is_err());
    let mut p = politique(true);
    p.autorisations[0].region = nom("fantome");
    assert!(p.controler().is_err());
    assert!(NomLogique::new("Majuscule").is_err());
    assert!(NomLogique::new("").is_err());
    assert!(CodePays::new("zz").is_err());
    assert!(CodePays::new("ZZZ").is_err());
}

fn etape_quelconque() -> impl Strategy<Value = Etape> {
    prop_oneof![
        Just(Etape::Classification),
        Just(Etape::Extraction),
        Just(Etape::Imputation)
    ]
}

fn restriction() -> impl Strategy<Value = RestrictionDossier> {
    (
        proptest::option::of(proptest::collection::btree_set(
            prop_oneof![Just("modele_a"), Just("autre")],
            0..3,
        )),
        proptest::option::of(proptest::collection::btree_set(
            prop_oneof![Just("local"), Just("etranger")],
            0..3,
        )),
        proptest::option::of(proptest::collection::btree_set(etape_quelconque(), 0..4)),
    )
        .prop_map(|(f, r, e)| RestrictionDossier {
            fournisseurs: f.map(|s| s.into_iter().map(nom).collect()),
            regions: r.map(|s| s.into_iter().map(nom).collect()),
            etapes: e,
            classes: None,
        })
}

proptest! {
    /// Restreindre ne transforme jamais un refus en autorisation (ADR 0036 point 2).
    #[test]
    fn une_restriction_n_elargit_jamais(
        r in restriction(),
        etape in etape_quelconque(),
        region in prop_oneof![Just("local"), Just("etranger")],
        attestee in any::<bool>(),
        retention in any::<bool>(),
        stockage in any::<bool>(),
        actif in any::<bool>(),
    ) {
        let mut p = politique(retention);
        if attestee { attester(&mut p); }
        let exigences = ExigencesPays { stockage_territoire: stockage };
        let d = demande(region, etape);
        let sans = ParametreDossier { ia_active: actif, restriction: RestrictionDossier::default() };
        let avec = ParametreDossier { ia_active: actif, restriction: r };
        if evaluer(&p, &avec, exigences, &d).est_autorise() {
            prop_assert!(evaluer(&p, &sans, exigences, &d).est_autorise());
        }
    }

    /// Hors territoire, jamais d'autorisation sans attestation ; avec le stockage exigé et une
    /// rétention déclarée, jamais non plus.
    #[test]
    fn hors_territoire_jamais_sans_attestation(
        etape in etape_quelconque(),
        attestee in any::<bool>(),
        retention in any::<bool>(),
        stockage in any::<bool>(),
    ) {
        let mut p = politique(retention);
        if attestee { attester(&mut p); }
        let decision = evaluer(
            &p,
            &dossier_actif(),
            ExigencesPays { stockage_territoire: stockage },
            &demande("etranger", etape),
        );
        if decision.est_autorise() {
            prop_assert!(attestee);
            prop_assert!(!stockage || retention);
        }
    }
}

// --- Plafonds ---------------------------------------------------------------------------------

fn d(t: &str) -> Decimal {
    Decimal::from_str(t).unwrap()
}

fn plafonds() -> Plafonds {
    Plafonds {
        piece: PlafondsPiece {
            pages_max: 3,
            appels_max: 2,
            cout_max: d("1.00"),
        },
        cabinet: PlafondsMois {
            cout_max: d("10"),
            pieces_max: 5,
        },
        dossier: PlafondsMois {
            cout_max: d("4"),
            pieces_max: 2,
        },
    }
}

fn vide() -> Consommation {
    Consommation {
        piece_appels: 0,
        piece_cout: Decimal::ZERO,
        piece_deja_comptee: false,
        cabinet_cout: Decimal::ZERO,
        cabinet_pieces: 0,
        dossier_cout: Decimal::ZERO,
        dossier_pieces: 0,
    }
}

fn appel(pages: u32, cout: &str) -> AppelEnvisage {
    AppelEnvisage {
        pages,
        cout_estime: d(cout),
    }
}

#[test]
fn sans_plafond_configure_tout_appel_est_refuse() {
    let r = ia::plafonds::controler(None, &vide(), &appel(1, "0"));
    assert_eq!(r, Err(RefusPlafond::NonConfigure));
    assert_eq!(
        RefusPlafond::NonConfigure.code_manuel(),
        "plafond_non_configure"
    );
}

#[test]
fn chaque_plafond_refuse_au_depassement_et_accepte_a_la_limite() {
    let p = plafonds();
    let ok = |c: &Consommation, a: &AppelEnvisage| ia::plafonds::controler(Some(&p), c, a);
    assert_eq!(ok(&vide(), &appel(3, "1.00")), Ok(()));
    assert_eq!(
        ok(&vide(), &appel(4, "0")),
        Err(RefusPlafond::Depasse(Plafond::PagesPiece))
    );
    let c = Consommation {
        piece_appels: 2,
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0")),
        Err(RefusPlafond::Depasse(Plafond::AppelsPiece))
    );
    let c = Consommation {
        piece_cout: d("0.60"),
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0.41")),
        Err(RefusPlafond::Depasse(Plafond::CoutPiece))
    );
    assert_eq!(ok(&c, &appel(1, "0.40")), Ok(()));
    let c = Consommation {
        cabinet_cout: d("9.5"),
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0.6")),
        Err(RefusPlafond::Depasse(Plafond::CoutMoisCabinet))
    );
    let c = Consommation {
        cabinet_pieces: 5,
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0")),
        Err(RefusPlafond::Depasse(Plafond::PiecesMoisCabinet))
    );
    // Une pièce déjà comptée ce mois-ci n'ajoute pas une pièce.
    let c = Consommation {
        cabinet_pieces: 5,
        dossier_pieces: 2,
        piece_deja_comptee: true,
        ..vide()
    };
    assert_eq!(ok(&c, &appel(1, "0")), Ok(()));
    let c = Consommation {
        dossier_cout: d("3.5"),
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0.6")),
        Err(RefusPlafond::Depasse(Plafond::CoutMoisDossier))
    );
    let c = Consommation {
        dossier_pieces: 2,
        ..vide()
    };
    assert_eq!(
        ok(&c, &appel(1, "0")),
        Err(RefusPlafond::Depasse(Plafond::PiecesMoisDossier))
    );
    assert_eq!(Plafond::PiecesMoisDossier.code(), "pieces_mois_dossier");
}

#[test]
fn un_debordement_refuse() {
    let p = plafonds();
    let c = Consommation {
        piece_cout: Decimal::MAX,
        ..vide()
    };
    assert_eq!(
        ia::plafonds::controler(Some(&p), &c, &appel(1, "1")),
        Err(RefusPlafond::Debordement)
    );
}

#[test]
fn le_cout_estime_majore_le_cout_reel_et_s_arrondit_par_exces() {
    let t = Tarif {
        entree_par_million: d("3"),
        sortie_par_million: d("15"),
        jetons_par_page_max: 1600,
    };
    // 2 pages × 1600 + 400 octets = 3600 jetons entrants ; 1000 sortants.
    // (3600×3 + 1000×15) / 1e6 = 0.0258
    assert_eq!(t.estimer_cout_max(2, 400, 1000), Some(d("0.0258")));
    // Un jeton entrant coûte 3e-6 : l'arrondi à 8 décimales se fait par excès.
    let petit = Tarif {
        entree_par_million: d("0.0000001"),
        sortie_par_million: Decimal::ZERO,
        jetons_par_page_max: 1,
    };
    assert_eq!(petit.cout_reel(1, 0), Some(d("0.00000001")));
    let reel = t.cout_reel(3000, 800).unwrap();
    assert!(reel <= t.estimer_cout_max(2, 400, 1000).unwrap());
    let enorme = Tarif {
        entree_par_million: Decimal::MAX,
        sortie_par_million: Decimal::MAX,
        jetons_par_page_max: u32::MAX,
    };
    assert_eq!(
        enorme.estimer_cout_max(u32::MAX, usize::MAX, u32::MAX),
        None
    );
}

proptest! {
    #[test]
    fn l_estimation_majore_toujours_le_reel(
        pages in 0u32..50, octets in 0usize..100_000, sortie in 1u32..10_000,
        entrants_reels in 0u32..100_000, sortants_reels in 0u32..10_000,
    ) {
        let t = Tarif { entree_par_million: d("2.5"), sortie_par_million: d("12"), jetons_par_page_max: 2000 };
        let max_entrants = u64::from(pages) * 2000 + octets as u64;
        let reel_entrants = u32::try_from(max_entrants.min(u64::from(entrants_reels))).unwrap();
        let reel_sortants = sortants_reels.min(sortie);
        let est = t.estimer_cout_max(pages, octets, sortie).unwrap();
        prop_assert!(t.cout_reel(reel_entrants, reel_sortants).unwrap() <= est);
    }
}
