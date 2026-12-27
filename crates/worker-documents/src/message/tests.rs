use proptest::prelude::*;

use super::*;
use crate::entete::fabrique::png as png_entete;
use crate::limites::tests::POUR_LES_TESTS;
use crate::qualite::{NETTETE_MAX, ROGNAGE_MAX};

const L: Limites = POUR_LES_TESTS;

/// Indicateurs de test (aucune valeur de production).
const INDICATEURS: IndicateursPage = IndicateursPage {
    nettete: 1_234,
    contraste: 200,
    rognage: 7,
};

/// PNG complet au sens du superviseur : IHDR, un IDAT, IEND, rien après.
fn png(largeur: u32, hauteur: u32) -> Vec<u8> {
    let mut o = png_entete(largeur, hauteur);
    o.extend_from_slice(&[0; 4]); // somme de contrôle de IHDR
    o.extend_from_slice(&[0; 4]); // longueur de IDAT
    o.extend_from_slice(b"IDAT");
    o.extend_from_slice(&[0; 4]);
    o.extend_from_slice(&[0; 4]); // longueur de IEND
    o.extend_from_slice(b"IEND");
    o.extend_from_slice(&[0; 4]);
    o
}

fn image_png(largeur: u32, hauteur: u32) -> ImagePage {
    ImagePage {
        format: FormatImage::Png,
        largeur,
        hauteur,
        indicateurs: Some(INDICATEURS),
        octets: png(largeur, hauteur),
    }
}

fn succes(pages: u32) -> Reponse {
    Reponse {
        correlation: 7,
        resultat: Resultat::Succes(Succes {
            type_reel: TypeReel::Pdf,
            pages,
            images: (0..pages).map(|i| image_png(100 + i, 200)).collect(),
        }),
    }
}

fn decoder(octets: &[u8]) -> Result<Reponse, ErreurMessage> {
    Reponse::decoder(octets, &L, 7)
}

#[test]
fn aller_retour_d_un_succes_et_d_une_erreur() {
    let r = succes(3);
    assert_eq!(decoder(&r.encoder().unwrap()), Ok(r));
    let mixte = Reponse {
        correlation: 7,
        resultat: Resultat::Succes(Succes {
            type_reel: TypeReel::Pdf,
            pages: 2,
            images: vec![image_png(10, 20), image_png(30, 40)],
        }),
    };
    assert_eq!(decoder(&mixte.encoder().unwrap()), Ok(mixte));
    for code in CodeErreur::TOUS
        .into_iter()
        .filter(|c| c.emis_par_le_worker())
    {
        let r = Reponse {
            correlation: 7,
            resultat: Resultat::Erreur(code),
        };
        assert_eq!(decoder(&r.encoder().unwrap()), Ok(r));
    }
}

#[test]
fn une_image_est_une_page() {
    let r = Reponse {
        correlation: 7,
        resultat: Resultat::Succes(Succes {
            type_reel: TypeReel::Png,
            pages: 1,
            images: vec![image_png(5, 6)],
        }),
    };
    assert_eq!(decoder(&r.encoder().unwrap()), Ok(r));
    let deux_pages = Reponse {
        correlation: 7,
        resultat: Resultat::Succes(Succes {
            type_reel: TypeReel::Png,
            pages: 2,
            images: vec![image_png(5, 6), image_png(5, 6)],
        }),
    };
    assert_eq!(
        decoder(&deux_pages.encoder().unwrap()),
        Err(ErreurMessage::ChampInvalide("pages d'une image"))
    );
}

#[test]
fn version_inconnue_refusee() {
    let mut o = succes(1).encoder().unwrap();
    // La version précédente (1) n'est plus admise : le format de la requête a changé.
    o[1] = 1;
    assert_eq!(decoder(&o), Err(ErreurMessage::VersionInconnue(1)));
    o[0] = 1;
    o[1] = 1;
    assert_eq!(decoder(&o), Err(ErreurMessage::VersionInconnue(0x0101)));
}

#[test]
fn correlation_d_une_autre_tache_refusee() {
    let o = succes(1).encoder().unwrap();
    assert_eq!(
        Reponse::decoder(&o, &L, 8),
        Err(ErreurMessage::CorrelationInattendue)
    );
}

#[test]
fn etiquette_et_codes_hors_liste_refuses() {
    let mut o = succes(1).encoder().unwrap();
    o[10] = 2;
    assert_eq!(decoder(&o), Err(ErreurMessage::ChampInvalide("étiquette")));
    // Un code que seul le superviseur décide (taille, délai, mémoire, sortie refusée), le code
    // 7 retiré, ou inconnu. (12, « sortie trop grande », est admis : le worker le connaît.)
    for code in [0u8, 2, 7, 9, 10, 11, 13, 255] {
        let mut e = Reponse {
            correlation: 7,
            resultat: Resultat::Erreur(CodeErreur::ErreurInterne),
        }
        .encoder()
        .unwrap();
        e[11] = code;
        assert_eq!(
            decoder(&e),
            Err(ErreurMessage::ChampInvalide("code d'erreur")),
            "{code}"
        );
    }
}

#[test]
fn octets_en_trop_et_troncature_refuses() {
    let o = succes(2).encoder().unwrap();
    let mut trop = o.clone();
    trop.push(0);
    assert_eq!(decoder(&trop), Err(ErreurMessage::OctetsEnTrop));
    for n in 0..o.len() {
        assert!(decoder(&o[..n]).is_err(), "prefixe de {n} octets accepté");
    }
}

#[test]
fn trop_long_refuse_avant_decodage() {
    let o = succes(1).encoder().unwrap();
    let petites = Limites {
        taille_sortie: u32::try_from(o.len()).unwrap() - 1,
        ..L
    };
    assert!(matches!(
        Reponse::decoder(&o, &petites, 7),
        Err(ErreurMessage::TropLong { .. })
    ));
    assert_eq!(
        decoder(&vec![0xFF; 3_000_000]).map_err(|e| e.code_pour_la_piece()),
        Err(CodeErreur::SortieTropGrande)
    );
    let juste = Limites {
        taille_sortie: u32::try_from(o.len()).unwrap(),
        ..L
    };
    assert!(Reponse::decoder(&o, &juste, 7).is_ok());
}

#[test]
fn pages_hors_bornes_refusees() {
    // 0 page, plus que la borne, nombre d'images différent du nombre de pages.
    let mut o = succes(1).encoder().unwrap();
    o[12..16].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(
        decoder(&o),
        Err(ErreurMessage::ChampInvalide("nombre de pages"))
    );
    let r = succes(11);
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::ChampInvalide("nombre de pages"))
    );
    let mut o = succes(2).encoder().unwrap();
    o[16..20].copy_from_slice(&1u32.to_be_bytes());
    assert_eq!(
        decoder(&o),
        Err(ErreurMessage::ChampInvalide("nombre d'images"))
    );
}

#[test]
fn annonce_de_milliards_d_images_sans_reserver() {
    let mut o = succes(1).encoder().unwrap();
    let petites = Limites {
        pages: u32::MAX,
        ..L
    };
    o[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
    o[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        Reponse::decoder(&o, &petites, 7),
        Err(ErreurMessage::Tronque)
    );
}

#[test]
fn image_dont_la_signature_ne_correspond_pas_refusee() {
    let mut r = succes(1);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[0].format = FormatImage::Jpeg;
    }
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::Image {
            rang: 0,
            code: CodeErreur::TypeNonAdmis
        })
    );
    let mut r = succes(1);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[0].octets = b"%PDF-1.7 pas une image".to_vec();
    }
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::Image {
            rang: 0,
            code: CodeErreur::TypeNonAdmis
        })
    );
}

#[test]
fn image_dont_les_dimensions_mentent_ou_depassent_refusee() {
    // Dimensions annoncées différentes de celles de l'en-tête.
    let mut r = succes(2);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[1].largeur += 1;
    }
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::Image {
            rang: 1,
            code: CodeErreur::DocumentInvalide
        })
    );
    // En-tête illisible.
    let mut r = succes(1);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[0].octets.truncate(20);
    }
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::Image {
            rang: 0,
            code: CodeErreur::DocumentInvalide
        })
    );
    // Image géante annoncée honnêtement : hors bornes (« image géante », F4.4).
    for (largeur, hauteur) in [
        (4_001, 1),
        (1, 3_001),
        (4_000, 3_000),
        (0x7FFF_FFFF, 0x7FFF_FFFF),
    ] {
        let r = Reponse {
            correlation: 7,
            resultat: Resultat::Succes(Succes {
                type_reel: TypeReel::Pdf,
                pages: 1,
                images: vec![image_png(largeur, hauteur)],
            }),
        };
        assert_eq!(
            decoder(&r.encoder().unwrap()),
            Err(ErreurMessage::Image {
                rang: 0,
                code: CodeErreur::DimensionsExcessives
            }),
            "{largeur}x{hauteur}"
        );
    }
}

#[test]
fn le_png_reconstruit_est_admis_quel_que_soit_le_type_source() {
    // Le worker ré-encode toujours en PNG : le type de la source ne change rien.
    for type_reel in [TypeReel::Pdf, TypeReel::Png, TypeReel::Jpeg] {
        let r = Reponse {
            correlation: 7,
            resultat: Resultat::Succes(Succes {
                type_reel,
                pages: 1,
                images: vec![image_png(30, 40)],
            }),
        };
        assert_eq!(decoder(&r.encoder().unwrap()), Ok(r));
    }
}

fn avec_octets(octets: Vec<u8>) -> Vec<u8> {
    let mut r = succes(1);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[0].octets = octets;
    }
    r.encoder().unwrap()
}

#[test]
fn png_avec_bloc_auxiliaire_ou_queue_refuse() {
    let attendu = Err(ErreurMessage::Image {
        rang: 0,
        code: CodeErreur::DocumentInvalide,
    });
    let base = png(10, 20);
    // Octet après IEND.
    let mut queue = base.clone();
    queue.push(0);
    assert_eq!(decoder(&avec_octets(queue)), attendu);
    // Bloc auxiliaire (tEXt) inséré avant IDAT.
    let mut texte = png_entete(10, 20);
    texte.extend_from_slice(&[0; 4]);
    texte.extend_from_slice(&[0, 0, 0, 0]);
    texte.extend_from_slice(b"tEXt");
    texte.extend_from_slice(&[0; 4]);
    texte.extend_from_slice(&base[texte.len() - 12..]);
    assert_eq!(decoder(&avec_octets(texte)), attendu);
    // Pas de fin, pas de données.
    let mut sans_fin = base.clone();
    sans_fin.truncate(base.len() - 12);
    assert_eq!(decoder(&avec_octets(sans_fin)), attendu);
    let mut sans_donnees = png_entete(10, 20);
    sans_donnees.extend_from_slice(&[0; 4]);
    sans_donnees.extend_from_slice(&[0, 0, 0, 0]);
    sans_donnees.extend_from_slice(b"IEND");
    sans_donnees.extend_from_slice(&[0; 4]);
    assert_eq!(decoder(&avec_octets(sans_donnees)), attendu);
}

#[test]
fn image_jpeg_refusee_par_le_superviseur() {
    let mut r = succes(1);
    if let Resultat::Succes(s) = &mut r.resultat {
        s.images[0].format = FormatImage::Jpeg;
        s.images[0].octets = crate::entete::fabrique::jpeg(10, 20);
    }
    assert_eq!(
        decoder(&r.encoder().unwrap()),
        Err(ErreurMessage::Image {
            rang: 0,
            code: CodeErreur::TypeNonAdmis
        })
    );
}

#[test]
fn format_d_image_inconnu_refuse() {
    let mut o = succes(1).encoder().unwrap();
    o[20] = 9;
    assert_eq!(
        decoder(&o),
        Err(ErreurMessage::Image {
            rang: 0,
            code: CodeErreur::TypeNonAdmis
        })
    );
}

#[test]
fn longueur_d_image_mensongere_refusee() {
    let mut o = succes(1).encoder().unwrap();
    o[37..41].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(decoder(&o), Err(ErreurMessage::Tronque));
}

/// Message d'une page dont on remplace les huit octets d'indicateurs (octets 29 à 36 : 20 octets
/// de version, corrélation, étiquette, type, pages et nombre d'images, puis format et dimensions).
fn avec_indicateurs(octets: [u8; LONGUEUR_INDICATEURS]) -> Vec<u8> {
    let mut o = succes(1).encoder().unwrap();
    o[29..29 + LONGUEUR_INDICATEURS].copy_from_slice(&octets);
    o
}

fn indicateurs_octets(mesure: u8, nettete: u32, contraste: u8, rognage: u16) -> [u8; 8] {
    let mut o = [0; 8];
    o[0] = mesure;
    o[1..5].copy_from_slice(&nettete.to_be_bytes());
    o[5] = contraste;
    o[6..8].copy_from_slice(&rognage.to_be_bytes());
    o
}

#[test]
fn indicateurs_aller_retour_avec_et_sans_mesure() {
    let mesuree = decoder(&avec_indicateurs(indicateurs_octets(1, 1_234, 200, 7))).unwrap();
    let Resultat::Succes(s) = mesuree.resultat else {
        panic!("succès attendu");
    };
    assert_eq!(s.images[0].indicateurs, Some(INDICATEURS));
    // Page non mesurée : une seule représentation (trois zéros).
    let non_mesuree = decoder(&avec_indicateurs([0; 8])).unwrap();
    let Resultat::Succes(s) = non_mesuree.resultat else {
        panic!("succès attendu");
    };
    assert_eq!(s.images[0].indicateurs, None);
}

#[test]
fn indicateurs_hors_bornes_ou_non_canoniques_refuses() {
    let refus = Err(ErreurMessage::Image {
        rang: 0,
        code: CodeErreur::DocumentInvalide,
    });
    // Étiquette de mesure inconnue.
    assert_eq!(
        decoder(&avec_indicateurs(indicateurs_octets(2, 1, 1, 1))),
        refus
    );
    // Page non mesurée portant des valeurs.
    for non_canonique in [
        indicateurs_octets(0, 1, 0, 0),
        indicateurs_octets(0, 0, 1, 0),
        indicateurs_octets(0, 0, 0, 1),
    ] {
        assert_eq!(decoder(&avec_indicateurs(non_canonique)), refus);
    }
    // Netteté ou rognage au-delà de leur borne structurelle.
    assert_eq!(
        decoder(&avec_indicateurs(indicateurs_octets(
            1,
            NETTETE_MAX + 1,
            1,
            1
        ))),
        refus
    );
    assert_eq!(
        decoder(&avec_indicateurs(indicateurs_octets(1, u32::MAX, 1, 1))),
        refus
    );
    assert_eq!(
        decoder(&avec_indicateurs(indicateurs_octets(
            1,
            1,
            1,
            ROGNAGE_MAX + 1
        ))),
        refus
    );
    // Les bornes elles-mêmes sont admises.
    assert!(
        decoder(&avec_indicateurs(indicateurs_octets(
            1,
            NETTETE_MAX,
            255,
            ROGNAGE_MAX
        )))
        .is_ok()
    );
}

fn succes_avec(indicateurs: &[Option<IndicateursPage>], dimensions: &[(u32, u32)]) -> Succes {
    let images = indicateurs
        .iter()
        .zip(dimensions)
        .map(|(i, (l, h))| ImagePage {
            indicateurs: *i,
            ..image_png(*l, *h)
        })
        .collect::<Vec<_>>();
    Succes {
        type_reel: TypeReel::Pdf,
        pages: u32::try_from(images.len()).unwrap(),
        images,
    }
}

#[test]
fn le_document_est_juge_sur_sa_pire_page() {
    let bonne = IndicateursPage {
        nettete: 900,
        contraste: 180,
        rognage: 0,
    };
    let floue = IndicateursPage {
        nettete: 12,
        contraste: 200,
        rognage: 5,
    };
    let pale = IndicateursPage {
        nettete: 800,
        contraste: 30,
        rognage: 0,
    };
    let coupee = IndicateursPage {
        nettete: 700,
        contraste: 150,
        rognage: 90,
    };
    let s = succes_avec(
        &[Some(bonne), Some(floue), Some(pale), Some(coupee)],
        &[(1000, 1400), (900, 1300), (1100, 1500), (1200, 800)],
    );
    let i = s.indicateurs();
    assert_eq!(i.pages, 4);
    // Résolution : le plus petit côté court des pages (côtés déjà revérifiés par le décodage).
    assert_eq!(i.cote_court, 800);
    assert_eq!(
        i.mesure,
        Some(IndicateursPage {
            nettete: 12,
            contraste: 30,
            rognage: 90
        })
    );
}

#[test]
fn une_page_non_mesuree_ou_invalide_rend_le_document_non_mesure() {
    let bonne = IndicateursPage {
        nettete: 900,
        contraste: 180,
        rognage: 0,
    };
    let s = succes_avec(&[Some(bonne), None], &[(1000, 1400), (1000, 1400)]);
    assert_eq!(s.indicateurs().mesure, None);
    // Une valeur hors bornes (construite à la main, hors décodeur) est traitée comme absente :
    // jamais « mesurée » par défaut.
    let hors_bornes = IndicateursPage {
        nettete: NETTETE_MAX + 1,
        ..bonne
    };
    let s = succes_avec(&[Some(hors_bornes)], &[(1000, 1400)]);
    assert_eq!(s.indicateurs().mesure, None);
    // Aucune image : aucune mesure, résolution nulle.
    let vide = Succes {
        type_reel: TypeReel::Pdf,
        pages: 0,
        images: vec![],
    };
    assert_eq!(vide.indicateurs().mesure, None);
    assert_eq!(vide.indicateurs().cote_court, 0);
}

#[test]
fn entete_de_requete_aller_retour_et_refus() {
    let e = EnteteRequete {
        correlation: 42,
        limites: L,
        taille_fichier: 123,
    };
    let o = e.encoder();
    assert_eq!(o.len(), LONGUEUR_ENTETE_REQUETE);
    assert_eq!(EnteteRequete::decoder(&o), Ok(e));
    assert_eq!(
        EnteteRequete::decoder(&o[..o.len() - 1]),
        Err(ErreurMessage::Tronque)
    );
    let mut trop = o.clone();
    trop.push(0);
    assert_eq!(
        EnteteRequete::decoder(&trop),
        Err(ErreurMessage::OctetsEnTrop)
    );
    let mut version = o.clone();
    version[1] = 9;
    assert_eq!(
        EnteteRequete::decoder(&version),
        Err(ErreurMessage::VersionInconnue(9))
    );
    let mut nulle = o;
    nulle[10..18].copy_from_slice(&0u64.to_be_bytes());
    assert!(matches!(
        EnteteRequete::decoder(&nulle),
        Err(ErreurMessage::ChampInvalide(_))
    ));
}

fn image_arbitraire() -> impl Strategy<Value = ImagePage> {
    (1u32..=4_000, 1u32..=2_000).prop_map(|(l, h)| image_png(l, h))
}

proptest! {
    /// Un message valide se décode à l'identique, et son encodage est canonique.
    #[test]
    fn aller_retour(images in proptest::collection::vec(image_arbitraire(), 1..=10), correlation in any::<u64>()) {
        let r = Reponse {
            correlation,
            resultat: Resultat::Succes(Succes {
                type_reel: TypeReel::Pdf,
                pages: u32::try_from(images.len()).unwrap(),
                images,
            }),
        };
        let o = r.encoder().unwrap();
        let relu = Reponse::decoder(&o, &L, correlation).unwrap();
        prop_assert_eq!(&relu, &r);
        prop_assert_eq!(relu.encoder().unwrap(), o);
    }

    /// Aucun octet quelconque ne fait paniquer le décodeur ; un message accepté se réécrit à
    /// l'identique et respecte les bornes.
    #[test]
    fn decodage_sans_panique(octets in proptest::collection::vec(any::<u8>(), 0..300)) {
        if let Ok(r) = Reponse::decoder(&octets, &L, 0) {
            prop_assert_eq!(r.encoder().unwrap(), octets);
        }
    }

    /// Même chose sur un message valide dont on altère un octet : refus ou message conforme.
    #[test]
    fn alteration_d_un_octet(rang in 0usize..80, valeur in any::<u8>()) {
        let mut o = succes(1).encoder().unwrap();
        let i = rang % o.len();
        o[i] = valeur;
        if let Ok(r) = decoder(&o) {
            prop_assert_eq!(r.encoder().unwrap(), o);
            if let Resultat::Succes(s) = r.resultat {
                prop_assert!(s.pages <= L.pages);
                prop_assert_eq!(s.images.len(), usize::try_from(s.pages).unwrap());
            }
        }
    }
}
