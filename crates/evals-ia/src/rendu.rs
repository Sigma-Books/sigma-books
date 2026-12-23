//! Rendu d'une page de texte en **PNG** monochrome (police 5×7 écrite ici, aucune dépendance,
//! aucune police tierce : règle absolue 10). Le PNG n'est pas compressé (blocs « stored » de
//! zlib) : octets identiques sur toute machine, donc empreintes de requête stables.
//!
//! Limite assumée (ADR 0043, « le jeu synthétique ne remplace pas le réel ») : rendu net, une
//! seule police ; **seul le bruit** est une dégradation de cette PR. Rotation, flou, ombre,
//! compression et texte caché suivront avec le corpus hostile ; la lisibilité de ces pages pour
//! un vrai modèle se vérifie à la première évaluation réelle (manuelle, hors CI).

use crate::alea::Alea;

const ECHELLE: usize = 2;
const LARGEUR_CELLULE: usize = 6;
const HAUTEUR_CELLULE: usize = 9;
const MARGE: usize = 8;
const COLONNES_MIN: usize = 40;

/// Glyphes 5×7 (un octet par rangée, bit de poids fort à gauche sur 5 bits).
const GLYPHES: &[(char, [u8; 7])] = &[
    (' ', [0, 0, 0, 0, 0, 0, 0]),
    ('A', [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('B', [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E]),
    ('C', [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E]),
    ('D', [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E]),
    ('E', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F]),
    ('F', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10]),
    ('G', [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F]),
    ('H', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('I', [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('J', [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C]),
    ('K', [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11]),
    ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F]),
    ('M', [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11]),
    ('N', [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11]),
    ('O', [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('P', [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10]),
    ('Q', [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D]),
    ('R', [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11]),
    ('S', [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E]),
    ('T', [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('U', [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('V', [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04]),
    ('W', [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A]),
    ('X', [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11]),
    ('Y', [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04]),
    ('Z', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F]),
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('.', [0, 0, 0, 0, 0, 0x0C, 0x0C]),
    (',', [0, 0, 0, 0, 0x04, 0x04, 0x08]),
    (':', [0, 0x04, 0, 0, 0, 0x04, 0]),
    ('-', [0, 0, 0, 0x1F, 0, 0, 0]),
    ('/', [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10]),
    ('%', [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13]),
    ('(', [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02]),
    (')', [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08]),
    ('+', [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0]),
    ('|', [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('?', [0x0E, 0x11, 0x01, 0x02, 0x04, 0, 0x04]),
];

/// Majuscule sans accent ; tout caractère inconnu devient `?`.
fn normaliser(c: char) -> char {
    let c = match c {
        'à' | 'â' | 'ä' | 'À' | 'Â' | 'Ä' => 'A',
        'ç' | 'Ç' => 'C',
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'î' | 'ï' | 'Î' | 'Ï' => 'I',
        'ô' | 'ö' | 'Ô' | 'Ö' => 'O',
        'ù' | 'û' | 'ü' | 'Ù' | 'Û' | 'Ü' => 'U',
        '\'' | '’' => ' ',
        autre => autre.to_ascii_uppercase(),
    };
    if GLYPHES.iter().any(|(g, _)| *g == c) {
        c
    } else {
        '?'
    }
}

fn glyphe(c: char) -> [u8; 7] {
    GLYPHES
        .iter()
        .find(|(g, _)| *g == c)
        .map_or([0; 7], |(_, rangees)| *rangees)
}

fn crc32(octets: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in octets {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(octets: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for &o in octets {
        a = (a + u32::from(o)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn troncon(sortie: &mut Vec<u8>, nom: [u8; 4], donnees: &[u8]) {
    sortie.extend_from_slice(&u32::try_from(donnees.len()).unwrap_or(0).to_be_bytes());
    let debut = sortie.len();
    sortie.extend_from_slice(&nom);
    sortie.extend_from_slice(donnees);
    let crc = crc32(&sortie[debut..]);
    sortie.extend_from_slice(&crc.to_be_bytes());
}

/// Flux zlib en blocs « stored » (aucune compression : octets identiques partout).
fn zlib_non_compresse(brut: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01];
    let mut blocs = brut.chunks(65_535).peekable();
    while let Some(bloc) = blocs.next() {
        z.push(u8::from(blocs.peek().is_none()));
        let n = u16::try_from(bloc.len()).unwrap_or(0);
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(bloc);
    }
    z.extend_from_slice(&adler32(brut).to_be_bytes());
    z
}

/// Rend les lignes d'une page en PNG 1 bit (texte noir sur fond blanc). `bruit_pour_mille` :
/// part des pixels inversés, tirée de `alea`.
#[must_use]
pub fn png_page(lignes: &[String], bruit_pour_mille: u16, alea: &mut Alea) -> Vec<u8> {
    let colonnes = lignes
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0)
        .max(COLONNES_MIN);
    let largeur = 2 * MARGE + colonnes * LARGEUR_CELLULE * ECHELLE;
    let hauteur = 2 * MARGE + lignes.len().max(1) * HAUTEUR_CELLULE * ECHELLE;
    let mut pixels = vec![false; largeur * hauteur]; // vrai : noir
    for (r, ligne) in lignes.iter().enumerate() {
        for (c, car) in ligne.chars().enumerate() {
            for (y, rangee) in glyphe(normaliser(car)).iter().enumerate() {
                for x in 0..5 {
                    if rangee >> (4 - x) & 1 == 1 {
                        for (dy, dx) in (0..ECHELLE).flat_map(|a| (0..ECHELLE).map(move |b| (a, b)))
                        {
                            let py = MARGE + (r * HAUTEUR_CELLULE + y) * ECHELLE + dy;
                            let px = MARGE + (c * LARGEUR_CELLULE + x) * ECHELLE + dx;
                            pixels[py * largeur + px] = true;
                        }
                    }
                }
            }
        }
    }
    if bruit_pour_mille > 0 {
        for p in &mut pixels {
            if alea.borne(1000) < u64::from(bruit_pour_mille) {
                *p = !*p;
            }
        }
    }
    let octets_par_rangee = largeur.div_ceil(8);
    let mut brut = Vec::with_capacity((octets_par_rangee + 1) * hauteur);
    for y in 0..hauteur {
        brut.push(0); // filtre « aucun »
        for o in 0..octets_par_rangee {
            let mut octet = 0_u8;
            for bit in 0..8 {
                let x = o * 8 + bit;
                // 1 = blanc ; les bits de remplissage au bord sont blancs.
                let blanc = x >= largeur || !pixels[y * largeur + x];
                octet = (octet << 1) | u8::from(blanc);
            }
            brut.push(octet);
        }
    }
    let mut entete = Vec::with_capacity(13);
    entete.extend_from_slice(&u32::try_from(largeur).unwrap_or(0).to_be_bytes());
    entete.extend_from_slice(&u32::try_from(hauteur).unwrap_or(0).to_be_bytes());
    entete.extend_from_slice(&[1, 0, 0, 0, 0]); // 1 bit, niveaux de gris, deflate, filtre 0, sans entrelacement
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    troncon(&mut png, *b"IHDR", &entete);
    troncon(&mut png, *b"IDAT", &zlib_non_compresse(&brut));
    troncon(&mut png, *b"IEND", &[]);
    png
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valeurs_de_reference_des_sommes_de_controle() {
        // Valeurs publiées : CRC-32 de « 123456789 » et Adler-32 de « Wikipedia ».
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn le_rendu_est_un_png_identique_a_chaque_fois() {
        let page = vec!["FACTURE 0123".to_owned(), "TOTAL TTC : 118,00".to_owned()];
        let a = png_page(&page, 0, &mut Alea::new(1));
        assert_eq!(
            a,
            png_page(&page, 0, &mut Alea::new(2)),
            "sans bruit : aucun tirage"
        );
        assert_eq!(&a[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&a[12..16], b"IHDR");
        assert_eq!(&a[a.len() - 8..a.len() - 4], b"IEND");
    }

    #[test]
    fn le_bruit_est_reproductible_et_change_l_image() {
        let page = vec!["TOTAL".to_owned()];
        let propre = png_page(&page, 0, &mut Alea::new(1));
        let b1 = png_page(&page, 20, &mut Alea::new(1));
        assert_eq!(b1, png_page(&page, 20, &mut Alea::new(1)));
        assert_ne!(propre, b1);
    }

    #[test]
    fn les_accents_et_les_inconnus_sont_normalises() {
        assert_eq!(normaliser('é'), 'E');
        assert_eq!(normaliser('x'), 'X');
        assert_eq!(normaliser('€'), '?');
    }
}
