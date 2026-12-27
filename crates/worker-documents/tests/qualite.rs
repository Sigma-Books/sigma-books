//! Indicateurs de qualité d'image, **de bout en bout du worker** (ADR 0035 point 4, amendement de
//! la PR 4d-1) : un fichier admis ressort avec ses indicateurs, mesurés sur les pixels
//! rasterisés ; chaque dégradation (flou, faible contraste, recadrage) les fait bouger dans le
//! bon sens ; une page trop petite pour être mesurée ressort **non mesurée**.
//!
//! Toutes les pages sont **synthétiques** (fabriquées ici : aucune donnée réelle, règle
//! absolue 10).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::many_single_char_names
)]

mod commun;

use commun::fabrique::{Pdf, jpeg_valide};
use commun::processus::{Issue, lancer};
use commun::{CORRELATION_TEST, LIMITES};
use worker_documents::{IndicateursPage, Reponse, Resultat, Succes, traiter};

const L: usize = 400;
const H: usize = 560;

/// Page de « texte » : fond blanc, lignes de blocs sombres de largeurs variables (graine fixe),
/// marge de `marge` pixels.
fn page(largeur: usize, hauteur: usize, marge: usize) -> Vec<u8> {
    let mut gris = vec![255u8; largeur * hauteur];
    let mut etat = 0x9E37_79B9u32;
    let mut suivant = || {
        etat = etat.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        usize::try_from(etat >> 24).unwrap()
    };
    let mut y = marge;
    while y + 9 <= hauteur.saturating_sub(marge) {
        let mut x = marge;
        while x + 5 <= largeur.saturating_sub(marge) {
            let mot = 6 + suivant() % 30;
            for dy in 2..8 {
                for dx in 0..mot.min(largeur.saturating_sub(marge) - x) {
                    if (dx + dy) % 4 != 3 {
                        gris[(y + dy) * largeur + x + dx] = 30;
                    }
                }
            }
            x += mot + 8;
        }
        y += 14;
    }
    gris.iter().flat_map(|g| [*g, *g, *g]).collect()
}

fn flou(rvb: &[u8], l: usize, h: usize, r: usize) -> Vec<u8> {
    let mut sortie = Vec::with_capacity(rvb.len());
    for y in 0..h {
        for x in 0..l {
            let (mut somme, mut n) = (0u32, 0u32);
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(l - 1) {
                    somme += u32::from(rvb[(yy * l + xx) * 3]);
                    n += 1;
                }
            }
            let v = u8::try_from(somme / n).unwrap();
            sortie.extend_from_slice(&[v, v, v]);
        }
    }
    sortie
}

fn delave(rvb: &[u8], pourcent: u32) -> Vec<u8> {
    rvb.iter()
        .map(|v| u8::try_from(255 - (255 - u32::from(*v)) * pourcent / 100).unwrap())
        .collect()
}

fn recadrer(rvb: &[u8], largeur: usize, x0: usize, y0: usize, l: usize, h: usize) -> Vec<u8> {
    let mut sortie = Vec::new();
    for y in y0..y0 + h {
        let debut = (y * largeur + x0) * 3;
        sortie.extend_from_slice(&rvb[debut..debut + l * 3]);
    }
    sortie
}

fn encoder_png(rvb: &[u8], l: usize, h: usize) -> Vec<u8> {
    let mut o = Vec::new();
    {
        let mut e = png::Encoder::new(&mut o, u32::try_from(l).unwrap(), u32::try_from(h).unwrap());
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(rvb).unwrap();
    }
    o
}

fn succes(fichier: &[u8]) -> Succes {
    let reponse = traiter(CORRELATION_TEST, fichier, &LIMITES);
    // Le message passe par le décodeur du superviseur : ce qui est lu ici est ce que `api` lirait.
    let octets = reponse.encoder().unwrap();
    match Reponse::decoder(&octets, &LIMITES, CORRELATION_TEST)
        .unwrap()
        .resultat
    {
        Resultat::Succes(s) => s,
        Resultat::Erreur(c) => panic!("refusé : {c}"),
    }
}

fn mesure(fichier: &[u8]) -> IndicateursPage {
    succes(fichier).indicateurs().mesure.expect("page mesurée")
}

#[test]
fn une_page_nette_ressort_mesuree() {
    let png = encoder_png(&page(L, H, 30), L, H);
    let s = succes(&png);
    let i = s.indicateurs();
    assert_eq!((i.pages, i.cote_court), (1, 400));
    let m = i.mesure.expect("mesurée");
    assert!(
        m.nettete > 1_000 && m.contraste > 180 && m.rognage == 0,
        "{m:?}"
    );
}

#[test]
fn chaque_degradation_fait_bouger_son_indicateur() {
    let nette = page(L, H, 30);
    let ref_ = mesure(&encoder_png(&nette, L, H));
    // Flou : la netteté s'effondre.
    let floue = mesure(&encoder_png(&flou(&nette, L, H, 3), L, H));
    assert!(
        floue.nettete * 5 < ref_.nettete,
        "{floue:?} contre {ref_:?}"
    );
    // Faible contraste : le contraste s'effondre.
    let pale = mesure(&encoder_png(&delave(&nette, 15), L, H));
    assert!(
        pale.contraste * 3 < ref_.contraste,
        "{pale:?} contre {ref_:?}"
    );
    // Recadrage à travers le texte : le rognage monte.
    let large = page(L + 100, H + 100, 0);
    let coupee = mesure(&encoder_png(&recadrer(&large, L + 100, 50, 50, L, H), L, H));
    assert!(
        coupee.rognage > ref_.rognage + 20,
        "{coupee:?} contre {ref_:?}"
    );
    // Basse résolution : le plus petit côté en pixels diminue (déduit des dimensions vérifiées).
    let petite = succes(&encoder_png(&page(100, 140, 8), 100, 140));
    assert_eq!(petite.indicateurs().cote_court, 100);
    assert!(
        petite.indicateurs().cote_court
            < succes(&encoder_png(&nette, L, H)).indicateurs().cote_court
    );
}

#[test]
fn une_page_trop_petite_ressort_non_mesuree() {
    // 2 × 2 : admise et rasterisée, mais aucun laplacien possible : le document n'est pas mesuré.
    let png = encoder_png(
        &[10, 10, 10, 200, 200, 200, 200, 200, 200, 10, 10, 10],
        2,
        2,
    );
    let s = succes(&png);
    assert_eq!(s.images[0].indicateurs, None);
    let i = s.indicateurs();
    assert_eq!((i.pages, i.cote_court, i.mesure), (1, 2, None));
}

#[test]
fn un_pdf_a_deux_pages_est_mesure_page_par_page() {
    let mut pdf = Pdf::nouveau();
    pdf.pages = 2;
    let s = succes(&pdf.octets());
    assert_eq!(s.pages, 2);
    assert!(s.images.iter().all(|i| i.indicateurs.is_some()));
    let i = s.indicateurs();
    assert_eq!(i.pages, 2);
    assert!(i.mesure.is_some());
    // Page A4 à 150 points par pouce : 1 240 × 1 754, le côté court est le premier.
    assert!(i.cote_court >= 1_000, "{}", i.cote_court);
}

#[test]
fn un_jpeg_est_mesure_apres_decodage() {
    let jpeg = jpeg_valide(64, 48, &[], &[]);
    let s = succes(&jpeg);
    assert!(s.images[0].indicateurs.is_some());
}

#[test]
fn le_worker_confine_rend_les_memes_mesures_que_le_traitement_direct() {
    exiger_confinement!();
    let png = encoder_png(&flou(&page(L, H, 30), L, H, 1), L, H);
    let direct = succes(&png);
    match lancer(&png, &LIMITES) {
        Issue::Reponse(Reponse {
            resultat: Resultat::Succes(s),
            ..
        }) => assert_eq!(s.indicateurs(), direct.indicateurs()),
        autre => panic!("{autre:?}"),
    }
}
