//! Mesure des indicateurs de qualité d'une page rasterisée (ADR 0035 point 4, amendement de la
//! PR 4d-1). **Ne tourne que dans le worker confiné**, sur les pixels qu'il vient de produire.
//!
//! Choix Sigma : aucun des moteurs de référence ne mesure la qualité d'un scan (Odoo se contente
//! de réduire une image trop grande, `odoo/odoo/addons/base/models/ir_attachment.py:378-406` ;
//! Tryton filtre les types MIME, `modules/document_incoming_ocr_typless/document.py:19-22` ;
//! OCA `edi` n'a rien). La netteté est la mesure classique de la **variance du laplacien** ; le
//! contraste est l'écart entre deux centiles de la luminance.
//!
//! # Sûreté
//! L'entrée est un tampon RVB 8 bits dont la longueur est **contrôlée** contre les dimensions
//! avant tout calcul ; les allocations sont **bornées par [`COTE_MESURE`], quelles que soient les
//! dimensions de la page** : la grille réduite (au plus `COTE_MESURE`² octets), la ligne de
//! sommes de la réduction (au plus `COTE_MESURE` entiers de 64 bits) et la liste des lignes de la
//! grille pour la netteté (au plus `COTE_MESURE` références) ; aucun indice, aucune
//! conversion tronquante, aucun débordement (arithmétique contrôlée ou assez large : `u64` et
//! `i128`). Une page trop petite ou un tampon incohérent n'est **pas mesuré** (`None`), jamais
//! une panique. Entiers seulement : mêmes octets, mêmes mesures.

use crate::qualite::IndicateursPage;

/// Côté maximal, en pixels, de la grille de mesure : la page est réduite par **blocs entiers**
/// (moyenne) jusqu'à ce que son côté long tienne dans cette borne. Rend les mesures comparables
/// d'une résolution à l'autre et borne le coût. Choix Sigma.
pub const COTE_MESURE: usize = 1_600;

/// Côté minimal de la grille pour calculer un laplacien (un pixel et ses quatre voisins).
const COTE_MIN: usize = 3;

/// Part du côté court occupée par la bande de bord du rognage : 1/50 (2 %).
const BANDE_DIVISEUR: usize = 50;

/// Une bande presque entièrement « encre » (900 ‰) est un bandeau pleine largeur ou un fond, pas
/// un contenu coupé par le bord : elle ne compte pas comme rognage. Choix Sigma.
const BANDE_PLEINE: u64 = 900;

/// Mesure les indicateurs d'une page de `largeur` × `hauteur` pixels, tampon `rvb` (3 octets par
/// pixel). `None` : page non mesurable (trop petite, tampon incohérent).
#[must_use]
pub fn mesurer(largeur: u32, hauteur: u32, rvb: &[u8]) -> Option<IndicateursPage> {
    let l = usize::try_from(largeur).ok()?;
    let h = usize::try_from(hauteur).ok()?;
    if l < COTE_MIN || h < COTE_MIN || rvb.len() != l.checked_mul(h)?.checked_mul(3)? {
        return None;
    }
    let grille = Grille::reduire(l, h, rvb)?;
    let histogramme = grille.histogramme();
    let total = u64::try_from(grille.lum.len()).ok()?;
    let p1 = centile(&histogramme, total, 1);
    let p99 = centile(&histogramme, total, 99);
    let contraste = u8::try_from(p99.saturating_sub(p1)).unwrap_or(u8::MAX);
    let fond = centile(&histogramme, total, 50);
    Some(IndicateursPage {
        nettete: grille.nettete()?,
        contraste,
        rognage: grille.rognage(fond, contraste),
    })
}

/// Luminance d'un pixel, de 0 à 255 (pondération BT.601, entiers).
fn luminance(pixel: [u8; 3]) -> u64 {
    let [r, g, b] = pixel.map(u64::from);
    (299 * r + 587 * g + 114 * b + 500) / 1000
}

/// Plus petite luminance dont l'effectif cumulé atteint `centile` % du total.
fn centile(histogramme: &[u64; 256], total: u64, centile: u64) -> u64 {
    let cible = total.saturating_mul(centile);
    let mut cumul = 0u64;
    for (niveau, effectif) in (0u64..).zip(histogramme) {
        cumul = cumul.saturating_add(*effectif);
        if cumul.saturating_mul(100) >= cible {
            return niveau;
        }
    }
    255
}

/// Luminance réduite : `largeur × hauteur` octets, rangée par lignes.
struct Grille {
    largeur: usize,
    hauteur: usize,
    lum: Vec<u8>,
}

impl Grille {
    /// Réduit la page par blocs de `f × f` pixels (`f` entier, au moins 1) pour que le côté long
    /// tienne dans [`COTE_MESURE`] ; les blocs de bord, plus petits, sont moyennés sur leurs
    /// pixels : rien n'est écarté. `None` si la grille a moins de [`COTE_MIN`] pixels de côté.
    fn reduire(l: usize, h: usize, rvb: &[u8]) -> Option<Self> {
        let f = l.max(h).div_ceil(COTE_MESURE).max(1);
        let (gl, gh) = (l.div_ceil(f), h.div_ceil(f));
        if gl < COTE_MIN || gh < COTE_MIN {
            return None;
        }
        let mut lum = Vec::with_capacity(gl.checked_mul(gh)?);
        let mut somme = vec![0u64; gl];
        let longueur_ligne = l.checked_mul(3)?;
        for gy in 0..gh {
            somme.fill(0);
            let y0 = gy * f;
            let y1 = (y0 + f).min(h);
            for y in y0..y1 {
                let debut = y.checked_mul(longueur_ligne)?;
                let ligne = rvb.get(debut..debut.checked_add(longueur_ligne)?)?;
                for (s, bloc) in somme.iter_mut().zip(ligne.chunks(3 * f)) {
                    *s += bloc
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .copied()
                        .map(luminance)
                        .sum::<u64>();
                }
            }
            let lignes = u64::try_from(y1 - y0).ok()?;
            for (gx, s) in somme.iter().enumerate() {
                let colonnes = u64::try_from((gx * f + f).min(l) - gx * f).ok()?;
                let surface = lignes.checked_mul(colonnes)?.max(1);
                let moyenne = (s + surface / 2) / surface;
                lum.push(u8::try_from(moyenne.min(255)).ok()?);
            }
        }
        Some(Self {
            largeur: gl,
            hauteur: gh,
            lum,
        })
    }

    fn histogramme(&self) -> [u64; 256] {
        let mut histogramme = [0u64; 256];
        for v in &self.lum {
            if let Some(case) = histogramme.get_mut(usize::from(*v)) {
                *case += 1;
            }
        }
        histogramme
    }

    fn lignes(&self) -> impl Iterator<Item = &[u8]> {
        self.lum.chunks_exact(self.largeur)
    }

    /// Variance (entière, arrondie vers le bas) du laplacien à quatre voisins des pixels
    /// intérieurs.
    fn nettete(&self) -> Option<u32> {
        let (mut somme, mut carres, mut n) = (0i128, 0i128, 0i128);
        let lignes: Vec<&[u8]> = self.lignes().collect();
        for trio in lignes.windows(3) {
            let [haut, milieu, bas] = trio else { continue };
            let voisins = haut.iter().skip(1).zip(bas.iter().skip(1));
            for (fenetre, (h, b)) in milieu.windows(3).zip(voisins) {
                let [g, c, d] = fenetre else { continue };
                let laplacien = 4 * i128::from(*c)
                    - i128::from(*g)
                    - i128::from(*d)
                    - i128::from(*h)
                    - i128::from(*b);
                somme += laplacien;
                carres += laplacien * laplacien;
                n += 1;
            }
        }
        if n == 0 {
            return None;
        }
        let variance = (n * carres - somme * somme) / (n * n);
        u32::try_from(variance.max(0)).ok()
    }

    /// Rognage en pour-mille : part maximale d'« encre » (pixel plus sombre que le fond d'au
    /// moins la moitié du contraste) dans une bande de bord, hors bandes pleines. Les bandes
    /// gauche et droite excluent les coins.
    fn rognage(&self, fond: u64, contraste: u8) -> u16 {
        if contraste == 0 {
            return 0;
        }
        let ecart = u64::from(contraste / 2).max(1);
        let encre = |v: u8| fond.saturating_sub(u64::from(v)) >= ecart;
        let bande = (self.largeur.min(self.hauteur) / BANDE_DIVISEUR)
            .clamp(1, self.largeur.min(self.hauteur) / 2);
        let (l, h) = (self.largeur, self.hauteur);
        let (mut haut, mut bas, mut gauche, mut droite) = (0u64, 0u64, 0u64, 0u64);
        for (y, ligne) in self.lignes().enumerate() {
            for (x, v) in ligne.iter().enumerate() {
                if !encre(*v) {
                    continue;
                }
                haut += u64::from(y < bande);
                bas += u64::from(y >= h - bande);
                // Les bandes verticales excluent les coins : un bandeau horizontal ne compte
                // qu'une fois, sur son bord.
                if (bande..h - bande).contains(&y) {
                    gauche += u64::from(x < bande);
                    droite += u64::from(x >= l - bande);
                }
            }
        }
        let part = |encre: u64, surface: usize| {
            let surface = u64::try_from(surface).unwrap_or(u64::MAX).max(1);
            encre.saturating_mul(1_000) / surface
        };
        [
            part(haut, bande * l),
            part(bas, bande * l),
            part(gauche, bande * (h - 2 * bande)),
            part(droite, bande * (h - 2 * bande)),
        ]
        .into_iter()
        .filter(|p| *p < BANDE_PLEINE)
        .max()
        .map_or(0, |p| u16::try_from(p).unwrap_or(1_000))
    }
}

#[cfg(test)]
mod tests;
