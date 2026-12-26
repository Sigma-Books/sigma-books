//! Essais de la mesure sur des pages **synthétiques originales**, fabriquées ici (aucun document
//! réel, aucune donnée de tiers, règle absolue 10) : une page de « texte » (glyphes pseudo-aléatoires
//! déterministes sur fond blanc) puis ses dégradations contrôlées.

#![allow(clippy::many_single_char_names)]

use proptest::prelude::*;

use super::*;
use crate::qualite::{NETTETE_MAX, ROGNAGE_MAX};

/// Page RVB : fond blanc, lignes de glyphes (cases de 7 × 11 pixels, motif tiré d'un générateur
/// congruentiel fixe), marges de `marge` pixels. Même graine, mêmes pixels.
fn page(largeur: usize, hauteur: usize, marge: usize) -> Vec<u8> {
    let mut gris = vec![255u8; largeur * hauteur];
    let mut etat = 0x2545_F491u32;
    let mut suivant = || {
        etat = etat.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        etat >> 16
    };
    let mut y = marge;
    while y + 11 <= hauteur.saturating_sub(marge) {
        let mut x = marge;
        while x + 7 <= largeur.saturating_sub(marge) {
            // Un mot de cinq glyphes, puis un blanc de deux cases.
            for _ in 0..5 {
                if x + 7 > largeur.saturating_sub(marge) {
                    break;
                }
                let motif = suivant();
                for dy in 0..11 {
                    for dx in 0..6 {
                        let bit = (dx * 11 + dy) % 16;
                        if (motif >> bit) & 1 == 1 || dy == 5 {
                            gris[(y + dy) * largeur + x + dx] = 25;
                        }
                    }
                }
                x += 8;
            }
            x += 16;
        }
        y += 18;
    }
    gris.iter().flat_map(|g| [*g, *g, *g]).collect()
}

/// Flou par moyenne sur une fenêtre `(2r + 1)²`, bords repliés.
fn flou(rvb: &[u8], l: usize, h: usize, r: usize) -> Vec<u8> {
    let lum = |x: usize, y: usize| u32::from(rvb[(y * l + x) * 3]);
    let mut sortie = Vec::with_capacity(rvb.len());
    for y in 0..h {
        for x in 0..l {
            let (mut somme, mut n) = (0u32, 0u32);
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(l - 1) {
                    somme += lum(xx, yy);
                    n += 1;
                }
            }
            let v = u8::try_from(somme / n).unwrap();
            sortie.extend_from_slice(&[v, v, v]);
        }
    }
    sortie
}

/// Contraste ramené à `pourcent` % de l'original autour du blanc (le noir devient gris clair).
fn delave(rvb: &[u8], pourcent: u32) -> Vec<u8> {
    rvb.iter()
        .map(|v| u8::try_from(255 - (255 - u32::from(*v)) * pourcent / 100).unwrap())
        .collect()
}

/// Sous-rectangle `[x0, x0 + l) × [y0, y0 + h)` : un recadrage.
fn recadrer(rvb: &[u8], largeur: usize, x0: usize, y0: usize, l: usize, h: usize) -> Vec<u8> {
    let mut sortie = Vec::with_capacity(l * h * 3);
    for y in y0..y0 + h {
        let debut = (y * largeur + x0) * 3;
        sortie.extend_from_slice(&rvb[debut..debut + l * 3]);
    }
    sortie
}

fn mesure(rvb: &[u8], l: usize, h: usize) -> IndicateursPage {
    mesurer(u32::try_from(l).unwrap(), u32::try_from(h).unwrap(), rvb).expect("page mesurable")
}

const L: usize = 600;
const H: usize = 800;

#[test]
fn une_page_nette_et_contrastee_est_mesuree_sans_rognage() {
    let m = mesure(&page(L, H, 40), L, H);
    assert!(m.nettete > 1_000, "netteté {}", m.nettete);
    assert!(m.contraste >= 200, "contraste {}", m.contraste);
    assert_eq!(m.rognage, 0);
    assert!(m.dans_les_bornes_pour_les_tests());
}

#[test]
fn le_flou_fait_baisser_la_nettete_a_chaque_degre() {
    let nette = page(L, H, 40);
    let mut precedente = mesure(&nette, L, H).nettete;
    for rayon in [1, 2, 3, 5] {
        let m = mesure(&flou(&nette, L, H, rayon), L, H);
        assert!(
            m.nettete < precedente,
            "rayon {rayon} : {} pas sous {precedente}",
            m.nettete
        );
        precedente = m.nettete;
    }
    // Un flou fort écrase la netteté à une petite fraction de l'original.
    assert!(precedente * 10 < mesure(&nette, L, H).nettete);
}

#[test]
fn un_faible_contraste_fait_baisser_le_contraste() {
    let nette = page(L, H, 40);
    let reference = mesure(&nette, L, H).contraste;
    let mut precedent = reference;
    for pourcent in [60, 30, 15] {
        let m = mesure(&delave(&nette, pourcent), L, H);
        assert!(m.contraste < precedent, "{pourcent} % : {}", m.contraste);
        precedent = m.contraste;
    }
    assert!(precedent < reference / 4);
    // La netteté (variance du laplacien) baisse aussi : le contraste est le principal facteur.
    assert!(mesure(&delave(&nette, 15), L, H).nettete < mesure(&nette, L, H).nettete / 10);
}

#[test]
fn un_recadrage_qui_coupe_le_contenu_fait_monter_le_rognage() {
    // Page sans marge (le texte touche les bords), puis page recadrée au milieu du texte.
    let large = page(L + 200, H + 200, 0);
    let sans_marge = recadrer(&large, L + 200, 100, 100, L, H);
    let marge = mesure(&page(L, H, 40), L, H).rognage;
    let coupee = mesure(&sans_marge, L, H).rognage;
    assert_eq!(marge, 0);
    assert!(coupee > 20, "rognage {coupee}");
    assert!(coupee <= ROGNAGE_MAX);
}

#[test]
fn un_bandeau_pleine_largeur_n_est_pas_un_rognage() {
    // Un bandeau sombre sur toute la largeur en haut (en-tête de facture) et un fond uniforme.
    let mut rvb = page(L, H, 40);
    for y in 0..12 {
        for x in 0..L {
            let i = (y * L + x) * 3;
            rvb[i..i + 3].copy_from_slice(&[30, 30, 30]);
        }
    }
    assert_eq!(mesure(&rvb, L, H).rognage, 0);
}

#[test]
fn une_page_uniforme_a_une_nettete_et_un_contraste_nuls() {
    for niveau in [0u8, 128, 255] {
        let rvb = vec![niveau; L * H * 3];
        let m = mesure(&rvb, L, H);
        assert_eq!((m.nettete, m.contraste, m.rognage), (0, 0, 0));
    }
}

#[test]
fn page_non_mesurable_rend_none_sans_panique() {
    assert_eq!(mesurer(0, 0, &[]), None);
    assert_eq!(mesurer(2, 2, &[0; 12]), None);
    assert_eq!(mesurer(3, 2, &[0; 18]), None);
    // Tampon plus court ou plus long que les dimensions annoncées.
    assert_eq!(mesurer(10, 10, &[0; 299]), None);
    assert_eq!(mesurer(10, 10, &[0; 301]), None);
    // Dimensions qui feraient déborder : aucune allocation, aucune panique.
    assert_eq!(mesurer(u32::MAX, u32::MAX, &[0; 3]), None);
    // Page très étroite : la grille réduite n'a pas trois pixels de côté.
    let etroite = vec![200u8; 60_000 * 2 * 3];
    assert_eq!(mesurer(60_000, 2, &etroite), None);
    // Trois pixels de côté : le plus petit cas mesurable.
    assert!(
        mesurer(
            3,
            3,
            &[
                10, 10, 10, 200, 200, 200, 10, 10, 10, 200, 200, 200, 10, 10, 10, 200, 200, 200,
                10, 10, 10, 200, 200, 200, 10, 10, 10
            ]
        )
        .is_some()
    );
}

#[test]
fn une_grande_page_est_reduite_et_mesuree() {
    // 3 200 × 2 400 : réduction par blocs de 2, la grille garde la même allure.
    let grande = page(3_200, 2_400, 100);
    let m = mesure(&grande, 3_200, 2_400);
    assert!(m.nettete > 0);
    assert!(m.contraste > 100);
    assert_eq!(m.rognage, 0);
}

#[test]
fn les_mesures_sont_deterministes() {
    let rvb = page(L, H, 40);
    assert_eq!(mesurer(600, 800, &rvb), mesurer(600, 800, &rvb));
    let floue = flou(&rvb, L, H, 2);
    assert_eq!(mesurer(600, 800, &floue), mesurer(600, 800, &floue));
}

/// Valeurs de référence **calculées à part** (à la main, recoupées en `python3` par le relecteur).
#[test]
fn valeurs_de_reference_calculees_a_part() {
    // Point noir au centre d'une page blanche 5 × 5. Les neuf pixels intérieurs ont pour
    // laplacien : -1 020 (le point), +255 (ses quatre voisins), 0 (les quatre coins). Somme 0,
    // somme des carrés 1 020² + 4 × 255² = 1 300 500, variance 9 × 1 300 500 / 81 = 144 500.
    // Centiles : 1 % = 0 (un pixel noir sur 25), 99 % = 255 ; aucun pixel d'encre au bord.
    let mut rvb = vec![255u8; 5 * 5 * 3];
    rvb[(2 * 5 + 2) * 3..(2 * 5 + 2) * 3 + 3].copy_from_slice(&[0, 0, 0]);
    assert_eq!(
        mesurer(5, 5, &rvb),
        Some(IndicateursPage {
            nettete: 144_500,
            contraste: 255,
            rognage: 0
        })
    );
    // Damier 3 × 3 : un seul pixel intérieur, donc une variance nulle (un seul échantillon).
    let damier: Vec<u8> = (0..9)
        .flat_map(|i| if i % 2 == 0 { [0u8; 3] } else { [255u8; 3] })
        .collect();
    let m = mesurer(3, 3, &damier).expect("mesurable");
    assert_eq!(m.nettete, 0);
}

/// Réduction par blocs entiers **à part** : moyenne de la luminance de chaque bloc `f × f` (blocs
/// de bord plus petits moyennés sur leurs seuls pixels), arrondie comme la mesure.
fn reduire_a_part(rvb: &[u8], l: usize, h: usize, f: usize) -> (usize, usize, Vec<u8>) {
    let (gl, gh) = (l.div_ceil(f), h.div_ceil(f));
    let mut sortie = Vec::new();
    for gy in 0..gh {
        for gx in 0..gl {
            let (mut somme, mut n) = (0u64, 0u64);
            for y in gy * f..((gy + 1) * f).min(h) {
                for x in gx * f..((gx + 1) * f).min(l) {
                    let p = &rvb[(y * l + x) * 3..(y * l + x) * 3 + 3];
                    somme += (299 * u64::from(p[0])
                        + 587 * u64::from(p[1])
                        + 114 * u64::from(p[2])
                        + 500)
                        / 1000;
                    n += 1;
                }
            }
            let v = u8::try_from((somme + n / 2) / n).unwrap();
            sortie.extend_from_slice(&[v, v, v]);
        }
    }
    (gl, gh, sortie)
}

#[test]
fn un_bord_entierement_sombre_n_est_pas_compte_comme_rognage() {
    // Limite documentée (ADR 0035, section M) : le rognage n'est pas monotone. Un bord sombre sur
    // toute la hauteur (bord noir de scanner, tableau sombre) dépasse 900 ‰ dans sa bande et ne
    // compte plus pour son côté (seules ses extrémités, vues par les bords haut et bas, restent) ;
    // le même bord à moitié sombre (une ligne sur deux) compte, lui, pleinement.
    let bord = |une_ligne_sur: usize| {
        let mut rvb = page(L, H, 40);
        for y in (0..H).step_by(une_ligne_sur) {
            for x in 0..12 {
                let i = (y * L + x) * 3;
                rvb[i..i + 3].copy_from_slice(&[10, 10, 10]);
            }
        }
        mesure(&rvb, L, H).rognage
    };
    let plein = bord(1);
    let moitie = bord(2);
    assert!(plein < 30, "bord plein : {plein}");
    assert!(moitie > 300, "bord à moitié sombre : {moitie}");
}

trait PourLesTests {
    fn dans_les_bornes_pour_les_tests(&self) -> bool;
}

impl PourLesTests for IndicateursPage {
    fn dans_les_bornes_pour_les_tests(&self) -> bool {
        self.nettete <= NETTETE_MAX && self.rognage <= ROGNAGE_MAX
    }
}

proptest! {
    /// Aucune panique sur de petites dimensions (moins de 40 pixels de côté, grille non réduite)
    /// et des octets quelconques, y compris un tampon de mauvaise longueur ; une mesure rendue est
    /// toujours dans ses bornes et ne dépend que des octets.
    #[test]
    fn aucune_panique_sur_petites_dimensions_et_octets_quelconques(
        l in 0u32..40,
        h in 0u32..40,
        octets in proptest::collection::vec(any::<u8>(), 0..5_000),
    ) {
        let m = mesurer(l, h, &octets);
        prop_assert_eq!(m, mesurer(l, h, &octets));
        if let Some(m) = m {
            prop_assert!(m.nettete <= NETTETE_MAX);
            prop_assert!(m.rognage <= ROGNAGE_MAX);
        }
    }

    /// Pages **larges** (réduction par blocs, `f > 1`, avec blocs de bord partiels : largeurs non
    /// multiples de `f`) : la mesure est celle de la page réduite **à part**, jamais une panique,
    /// toujours dans ses bornes ; non mesurée seulement si la grille a moins de 3 pixels de côté.
    #[test]
    fn reduction_par_blocs_avec_blocs_de_bord_partiels(
        l in 1_601usize..5_000,
        h in 3usize..30,
        graine in any::<u8>(),
    ) {
        let rvb: Vec<u8> = (0..l * h * 3)
            .map(|i| graine.wrapping_add(u8::try_from((i * 7 + i / 5) % 251).unwrap()))
            .collect();
        let f = l.max(h).div_ceil(COTE_MESURE);
        prop_assert!(f >= 2);
        let (gl, gh, reduite) = reduire_a_part(&rvb, l, h, f);
        let m = mesurer(u32::try_from(l).unwrap(), u32::try_from(h).unwrap(), &rvb);
        if gl < 3 || gh < 3 {
            prop_assert_eq!(m, None);
        } else {
            prop_assert!(m.is_some());
            // La page réduite tient dans la grille : sa propre réduction est l'identité.
            prop_assert_eq!(
                m,
                mesurer(u32::try_from(gl).unwrap(), u32::try_from(gh).unwrap(), &reduite)
            );
        }
    }

    /// Un tampon de la bonne longueur est toujours mesuré dès que la page a trois pixels de côté.
    #[test]
    fn un_tampon_coherent_est_mesure(
        l in 3usize..40,
        h in 3usize..40,
        graine in any::<u8>(),
    ) {
        let rvb: Vec<u8> = (0..l * h * 3).map(|i| graine.wrapping_mul(31).wrapping_add(u8::try_from(i % 251).unwrap())).collect();
        let m = mesurer(u32::try_from(l).unwrap(), u32::try_from(h).unwrap(), &rvb);
        prop_assert!(m.is_some());
    }

    /// Dimensions extrêmes avec un tampon minuscule : refus immédiat, jamais d'allocation.
    #[test]
    fn dimensions_extremes_sans_allocation(l in any::<u32>(), h in any::<u32>()) {
        // Un tampon de neuf octets ne couvre que 3 pixels : aucune page de ces dimensions ne
        // lui correspond sauf 1 × 3 ou 3 × 1, trop petites pour être mesurées.
        prop_assert_eq!(mesurer(l, h, &[0; 9]), None);
    }
}
