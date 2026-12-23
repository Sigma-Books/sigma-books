//! Rendu d'une page de texte en **PNG** monochrome (caractères tracés ici à partir de segments,
//! aucune dépendance, aucune police ni table de police tierce : règle absolue 10). Le PNG n'est pas compressé (blocs « stored » de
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

/// Tracés des caractères : lignes brisées sur une grille de 5 colonnes (x de 0 à 4) et 7 rangées
/// (y de 0 à 6, vers le bas). **Origine** : dessinés ici, un à un, comme des tracés de stylo ;
/// aucune table de police n'est reprise (règle absolue 10). Rendu volontairement rudimentaire.
type Trace = &'static [&'static [(i8, i8)]];

const O: &[(i8, i8)] = &[
    (1, 0),
    (3, 0),
    (4, 1),
    (4, 5),
    (3, 6),
    (1, 6),
    (0, 5),
    (0, 1),
    (1, 0),
];
const P: &[(i8, i8)] = &[(0, 6), (0, 0), (3, 0), (4, 1), (4, 2), (3, 3), (0, 3)];

const TRACES: &[(char, Trace)] = &[
    ('A', &[&[(0, 6), (2, 0), (4, 6)], &[(1, 4), (3, 4)]]),
    (
        'B',
        &[
            &[(0, 0), (0, 6)],
            &[(0, 0), (3, 0), (4, 1), (4, 2), (3, 3), (0, 3)],
            &[(3, 3), (4, 4), (4, 5), (3, 6), (0, 6)],
        ],
    ),
    (
        'C',
        &[&[
            (4, 1),
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 5),
            (1, 6),
            (3, 6),
            (4, 5),
        ]],
    ),
    (
        'D',
        &[&[(0, 0), (0, 6), (3, 6), (4, 5), (4, 1), (3, 0), (0, 0)]],
    ),
    ('E', &[&[(4, 0), (0, 0), (0, 6), (4, 6)], &[(0, 3), (3, 3)]]),
    ('F', &[&[(4, 0), (0, 0), (0, 6)], &[(0, 3), (3, 3)]]),
    (
        'G',
        &[&[
            (4, 1),
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 5),
            (1, 6),
            (3, 6),
            (4, 5),
            (4, 3),
            (2, 3),
        ]],
    ),
    (
        'H',
        &[&[(0, 0), (0, 6)], &[(4, 0), (4, 6)], &[(0, 3), (4, 3)]],
    ),
    (
        'I',
        &[&[(1, 0), (3, 0)], &[(2, 0), (2, 6)], &[(1, 6), (3, 6)]],
    ),
    ('J', &[&[(4, 0), (4, 5), (3, 6), (1, 6), (0, 5)]]),
    ('K', &[&[(0, 0), (0, 6)], &[(4, 0), (0, 3), (4, 6)]]),
    ('L', &[&[(0, 0), (0, 6), (4, 6)]]),
    ('M', &[&[(0, 6), (0, 0), (2, 3), (4, 0), (4, 6)]]),
    ('N', &[&[(0, 6), (0, 0), (4, 6), (4, 0)]]),
    ('O', &[O]),
    ('P', &[P]),
    ('Q', &[O, &[(2, 4), (4, 6)]]),
    ('R', &[P, &[(2, 3), (4, 6)]]),
    (
        'S',
        &[&[
            (4, 1),
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 2),
            (1, 3),
            (3, 3),
            (4, 4),
            (4, 5),
            (3, 6),
            (1, 6),
            (0, 5),
        ]],
    ),
    ('T', &[&[(0, 0), (4, 0)], &[(2, 0), (2, 6)]]),
    ('U', &[&[(0, 0), (0, 5), (1, 6), (3, 6), (4, 5), (4, 0)]]),
    ('V', &[&[(0, 0), (2, 6), (4, 0)]]),
    ('W', &[&[(0, 0), (1, 6), (2, 3), (3, 6), (4, 0)]]),
    ('X', &[&[(0, 0), (4, 6)], &[(4, 0), (0, 6)]]),
    ('Y', &[&[(0, 0), (2, 3), (4, 0)], &[(2, 3), (2, 6)]]),
    ('Z', &[&[(0, 0), (4, 0), (0, 6), (4, 6)]]),
    ('0', &[O, &[(1, 5), (3, 1)]]),
    ('1', &[&[(1, 1), (2, 0), (2, 6)], &[(1, 6), (3, 6)]]),
    (
        '2',
        &[&[(0, 1), (1, 0), (3, 0), (4, 1), (4, 2), (0, 6), (4, 6)]],
    ),
    (
        '3',
        &[&[
            (0, 0),
            (4, 0),
            (2, 2),
            (3, 3),
            (4, 4),
            (4, 5),
            (3, 6),
            (1, 6),
            (0, 5),
        ]],
    ),
    ('4', &[&[(3, 6), (3, 0), (0, 4), (4, 4)]]),
    (
        '5',
        &[&[
            (4, 0),
            (0, 0),
            (0, 3),
            (3, 3),
            (4, 4),
            (4, 5),
            (3, 6),
            (1, 6),
            (0, 5),
        ]],
    ),
    (
        '6',
        &[&[
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 5),
            (1, 6),
            (3, 6),
            (4, 5),
            (4, 4),
            (3, 3),
            (0, 3),
        ]],
    ),
    ('7', &[&[(0, 0), (4, 0), (1, 6)]]),
    (
        '8',
        &[
            &[
                (1, 0),
                (3, 0),
                (4, 1),
                (4, 2),
                (3, 3),
                (1, 3),
                (0, 2),
                (0, 1),
                (1, 0),
            ],
            &[
                (1, 3),
                (0, 4),
                (0, 5),
                (1, 6),
                (3, 6),
                (4, 5),
                (4, 4),
                (3, 3),
            ],
        ],
    ),
    (
        '9',
        &[&[
            (1, 6),
            (3, 6),
            (4, 5),
            (4, 1),
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 2),
            (1, 3),
            (4, 3),
        ]],
    ),
    ('.', &[&[(2, 5), (2, 6)]]),
    (',', &[&[(2, 5), (2, 6), (1, 6)]]),
    (':', &[&[(2, 1), (2, 1)], &[(2, 5), (2, 5)]]),
    ('-', &[&[(1, 3), (3, 3)]]),
    ('/', &[&[(4, 0), (0, 6)]]),
    (
        '%',
        &[
            &[(4, 0), (0, 6)],
            &[(0, 0), (1, 0), (1, 1), (0, 1), (0, 0)],
            &[(3, 5), (4, 5), (4, 6), (3, 6), (3, 5)],
        ],
    ),
    ('(', &[&[(3, 0), (1, 2), (1, 4), (3, 6)]]),
    (')', &[&[(1, 0), (3, 2), (3, 4), (1, 6)]]),
    ('+', &[&[(2, 1), (2, 5)], &[(0, 3), (4, 3)]]),
    ('|', &[&[(2, 0), (2, 6)]]),
    (
        '?',
        &[
            &[(0, 1), (1, 0), (3, 0), (4, 1), (4, 2), (2, 4)],
            &[(2, 6), (2, 6)],
        ],
    ),
];

/// Caractères rendus : l'espace et les `TRACES`.
fn connu(c: char) -> bool {
    c == ' ' || TRACES.iter().any(|(g, _)| *g == c)
}

/// Texte tel qu'il est **lisible sur la page** : majuscules sans accent, apostrophes en espaces,
/// tout caractère non rendu en `?`, espaces réduits. C'est la forme sur laquelle le harnais
/// compare les textes (un modèle ne peut pas distinguer ce que la page ne distingue pas).
#[must_use]
pub fn normaliser_texte(texte: &str) -> String {
    texte
        .chars()
        .map(normaliser)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Majuscule sans accent ; tout caractère non rendu devient `?`. **Limite assumée** : `&`, `€`,
/// `œ`, `«` et les autres caractères sans dessin se confondent en `?` (« A&B » et « A€B » sont
/// égaux sous cette normalisation) : la page ne les distingue pas non plus.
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
    if connu(c) { c } else { '?' }
}

/// Trace une ligne entre deux points de la grille (algorithme de Bresenham, entiers).
fn tracer(rangees: &mut [u8; 7], (x0, y0): (i8, i8), (x1, y1): (i8, i8)) {
    let (mut x, mut y) = (i32::from(x0), i32::from(y0));
    let (fx, fy) = (i32::from(x1), i32::from(y1));
    let (dx, dy) = ((fx - x).abs(), -(fy - y).abs());
    let (sx, sy) = (if x < fx { 1 } else { -1 }, if y < fy { 1 } else { -1 });
    let mut erreur = dx + dy;
    loop {
        if let (Ok(c), Ok(r)) = (usize::try_from(y), u8::try_from(4 - x))
            && let Some(rangee) = rangees.get_mut(c)
        {
            *rangee |= 1 << r;
        }
        if x == fx && y == fy {
            break;
        }
        let e2 = 2 * erreur;
        if e2 >= dy {
            erreur += dy;
            x += sx;
        }
        if e2 <= dx {
            erreur += dx;
            y += sy;
        }
    }
}

/// Rangées de la grille 5×7 d'un caractère normalisé (bit de poids faible à droite).
fn glyphe(c: char) -> [u8; 7] {
    let mut rangees = [0_u8; 7];
    if let Some((_, trace)) = TRACES.iter().find(|(g, _)| *g == c) {
        for ligne in *trace {
            for paire in ligne.windows(2) {
                tracer(&mut rangees, paire[0], paire[1]);
            }
            if let [seul] = ligne {
                tracer(&mut rangees, *seul, *seul);
            }
        }
    }
    rangees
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

    #[test]
    fn le_texte_normalise_est_ce_qui_se_lit_sur_la_page() {
        assert_eq!(
            normaliser_texte("  Achats d'étude & ventes "),
            "ACHATS D ETUDE ? VENTES"
        );
        assert_eq!(
            normaliser_texte("achats de marchandises"),
            normaliser_texte("ACHATS  DE MARCHANDISES")
        );
    }

    #[test]
    fn chaque_caractere_a_un_dessin_non_vide_et_distinct() {
        let mut vus = std::collections::BTreeMap::new();
        for (c, _) in TRACES {
            let g = glyphe(*c);
            assert_ne!(g, [0; 7], "{c} sans dessin");
            if let Some(autre) = vus.insert(g, *c) {
                panic!("{c} et {autre} ont le même dessin");
            }
        }
        assert_eq!(glyphe(' '), [0; 7]);
    }
}
