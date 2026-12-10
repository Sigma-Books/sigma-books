//! Dimensions d'une image lues dans son **en-tête**, sans décoder un pixel.
//!
//! Lecteur minimal et borné (ADR 0035 point 4) : le superviseur s'en sert pour revérifier les
//! images que lui renvoie le bac à sable, sans jamais interpréter leurs pixels. La lecture est
//! linéaire en la longueur reçue et ne copie rien.

use crate::erreur::ErreurEntete;
use crate::type_reel::TypeReel;

/// Dimensions d'une image, en pixels (toujours non nulles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Dimensions {
    /// Largeur, en pixels.
    pub largeur: u32,
    /// Hauteur, en pixels.
    pub hauteur: u32,
}

impl Dimensions {
    /// Nombre de pixels (le produit de deux `u32` tient dans un `u64`).
    #[must_use]
    pub const fn pixels(self) -> u64 {
        self.largeur as u64 * self.hauteur as u64
    }
}

/// Plus grande dimension d'un PNG (spécification PNG 1.2 : entier de 31 bits).
const PNG_DIMENSION_MAX: u32 = 0x7FFF_FFFF;

/// Dimensions de l'image `octets`, du type `type_reel` (image) ; le PDF n'a pas de dimensions
/// d'image : [`ErreurEntete::Invalide`].
///
/// # Errors
/// [`ErreurEntete::Tronque`] si les octets s'arrêtent avant les dimensions,
/// [`ErreurEntete::Invalide`] si l'en-tête est mal formé ou si une dimension est nulle.
pub fn lire_dimensions(type_reel: TypeReel, octets: &[u8]) -> Result<Dimensions, ErreurEntete> {
    match type_reel {
        TypeReel::Png => dimensions_png(octets),
        TypeReel::Jpeg => dimensions_jpeg(octets),
        TypeReel::Pdf => Err(ErreurEntete::Invalide),
    }
}

fn u32_be(octets: &[u8], position: usize) -> Option<u32> {
    let bloc = octets.get(position..position.checked_add(4)?)?;
    Some(u32::from_be_bytes(bloc.try_into().ok()?))
}

fn u16_be(octets: &[u8], position: usize) -> Option<u16> {
    let bloc = octets.get(position..position.checked_add(2)?)?;
    Some(u16::from_be_bytes(bloc.try_into().ok()?))
}

/// PNG : signature (8 octets), puis le premier bloc, qui doit être `IHDR` de 13 octets
/// (longueur, type, largeur, hauteur).
fn dimensions_png(octets: &[u8]) -> Result<Dimensions, ErreurEntete> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let (Some(largeur), Some(hauteur)) = (u32_be(octets, 16), u32_be(octets, 20)) else {
        return Err(ErreurEntete::Tronque);
    };
    if !octets.starts_with(&SIGNATURE)
        || u32_be(octets, 8) != Some(13)
        || octets.get(12..16) != Some(b"IHDR")
    {
        return Err(ErreurEntete::Invalide);
    }
    if largeur == 0 || hauteur == 0 || largeur > PNG_DIMENSION_MAX || hauteur > PNG_DIMENSION_MAX {
        return Err(ErreurEntete::Invalide);
    }
    Ok(Dimensions { largeur, hauteur })
}

/// JPEG : marqueurs jusqu'au premier en-tête de trame (`SOF`), qui porte hauteur et largeur sur
/// 16 bits. Un `SOS`, un `EOI`, un second `SOI` ou un octet qui n'est pas un marqueur avant
/// la trame rendent le fichier invalide.
fn dimensions_jpeg(octets: &[u8]) -> Result<Dimensions, ErreurEntete> {
    if !octets.starts_with(&[0xFF, 0xD8]) {
        return Err(ErreurEntete::Invalide);
    }
    let mut position = 2;
    loop {
        // Un marqueur : 0xFF, des octets de remplissage 0xFF éventuels, puis son code.
        if *octets.get(position).ok_or(ErreurEntete::Tronque)? != 0xFF {
            return Err(ErreurEntete::Invalide);
        }
        while octets.get(position) == Some(&0xFF) {
            position += 1;
        }
        let marqueur = *octets.get(position).ok_or(ErreurEntete::Tronque)?;
        position += 1;
        match marqueur {
            // Sans segment : TEM et RSTn. Les autres (0x00 octet de bourrage, SOI, EOI, SOS)
            // n'ont pas leur place avant l'en-tête de trame.
            0x01 | 0xD0..=0xD7 => {}
            0x00 | 0xD8 | 0xD9 | 0xDA => return Err(ErreurEntete::Invalide),
            _ => {
                let longueur = usize::from(u16_be(octets, position).ok_or(ErreurEntete::Tronque)?);
                if longueur < 2 {
                    return Err(ErreurEntete::Invalide);
                }
                // SOFn : tous les marqueurs C0 à CF sauf DHT (C4), JPG (C8) et DAC (CC).
                if matches!(marqueur, 0xC0..=0xCF) && !matches!(marqueur, 0xC4 | 0xC8 | 0xCC) {
                    if longueur < 8 {
                        return Err(ErreurEntete::Invalide);
                    }
                    let hauteur = u16_be(octets, position + 3).ok_or(ErreurEntete::Tronque)?;
                    let largeur = u16_be(octets, position + 5).ok_or(ErreurEntete::Tronque)?;
                    if largeur == 0 || hauteur == 0 {
                        return Err(ErreurEntete::Invalide);
                    }
                    return Ok(Dimensions {
                        largeur: u32::from(largeur),
                        hauteur: u32::from(hauteur),
                    });
                }
                position += longueur;
                if position > octets.len() {
                    return Err(ErreurEntete::Tronque);
                }
            }
        }
    }
}

/// Fabrique des en-têtes minimaux pour les tests (aussi utilisés par les tests d'intégration
/// et les semences de fuzzing).
#[cfg(test)]
pub(crate) mod fabrique {
    pub(crate) fn png(largeur: u32, hauteur: u32) -> Vec<u8> {
        let mut o = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        o.extend_from_slice(b"IHDR");
        o.extend_from_slice(&largeur.to_be_bytes());
        o.extend_from_slice(&hauteur.to_be_bytes());
        o.extend_from_slice(&[8, 2, 0, 0, 0]);
        o
    }

    pub(crate) fn jpeg(largeur: u16, hauteur: u16) -> Vec<u8> {
        let mut o = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, b'J', b'F'];
        o.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8]);
        o.extend_from_slice(&hauteur.to_be_bytes());
        o.extend_from_slice(&largeur.to_be_bytes());
        o.extend_from_slice(&[1, 1, 0x11, 0]);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::fabrique::{jpeg, png};
    use super::*;

    #[test]
    fn png_dimensions() {
        assert_eq!(
            lire_dimensions(TypeReel::Png, &png(640, 480)),
            Ok(Dimensions {
                largeur: 640,
                hauteur: 480
            })
        );
        assert_eq!(
            Dimensions {
                largeur: 640,
                hauteur: 480
            }
            .pixels(),
            307_200
        );
        assert_eq!(
            Dimensions {
                largeur: u32::MAX,
                hauteur: u32::MAX
            }
            .pixels(),
            0xFFFF_FFFE_0000_0001
        );
    }

    #[test]
    fn png_refus() {
        assert_eq!(
            lire_dimensions(TypeReel::Png, &png(0, 480)),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(TypeReel::Png, &png(480, 0)),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(TypeReel::Png, &png(0x8000_0000, 1)),
            Err(ErreurEntete::Invalide)
        );
        let entier = png(1, 1);
        for n in 0..24 {
            assert_eq!(
                lire_dimensions(TypeReel::Png, entier.get(..n).unwrap_or_default()),
                Err(ErreurEntete::Tronque),
                "{n}"
            );
        }
        let mut mauvais_bloc = png(1, 1);
        mauvais_bloc[12..16].copy_from_slice(b"IDAT");
        assert_eq!(
            lire_dimensions(TypeReel::Png, &mauvais_bloc),
            Err(ErreurEntete::Invalide)
        );
        let mut mauvaise_longueur = png(1, 1);
        mauvaise_longueur[11] = 12;
        assert_eq!(
            lire_dimensions(TypeReel::Png, &mauvaise_longueur),
            Err(ErreurEntete::Invalide)
        );
        let mut mauvaise_signature = png(1, 1);
        mauvaise_signature[1] = b'X';
        assert_eq!(
            lire_dimensions(TypeReel::Png, &mauvaise_signature),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(TypeReel::Png, &[0u8; 30]),
            Err(ErreurEntete::Invalide)
        );
    }

    #[test]
    fn jpeg_dimensions() {
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &jpeg(1200, 800)),
            Ok(Dimensions {
                largeur: 1200,
                hauteur: 800
            })
        );
        // Octets de remplissage 0xFF avant le marqueur, segment progressif (SOF2).
        let mut o = vec![
            0xFF, 0xD8, 0xFF, 0xFF, 0xFF, 0xC2, 0, 11, 8, 0, 20, 0, 10, 1, 1, 0x11, 0,
        ];
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &o),
            Ok(Dimensions {
                largeur: 10,
                hauteur: 20
            })
        );
        // DHT (C4) n'est pas un en-tête de trame : on le saute.
        let mut avec_dht = vec![0xFF, 0xD8, 0xFF, 0xC4, 0, 3, 0];
        avec_dht.extend_from_slice(&jpeg(7, 9)[2..]);
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &avec_dht),
            Ok(Dimensions {
                largeur: 7,
                hauteur: 9
            })
        );
        o[10] = 0;
        o[9] = 0;
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &o),
            Err(ErreurEntete::Invalide)
        );
    }

    #[test]
    fn jpeg_refus() {
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &jpeg(0, 5)),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &jpeg(5, 0)),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, b"GIF89a"),
            Err(ErreurEntete::Invalide)
        );
        // SOS, EOI, second SOI, octet de bourrage avant la trame ; octet qui n'est pas un marqueur.
        for avant in [[0xDA, 0, 2], [0xD9, 0, 0], [0xD8, 0, 0], [0x00, 0, 0]] {
            let mut o = vec![0xFF, 0xD8, 0xFF];
            o.extend_from_slice(&avant);
            assert_eq!(
                lire_dimensions(TypeReel::Jpeg, &o),
                Err(ErreurEntete::Invalide),
                "{avant:?}"
            );
        }
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &[0xFF, 0xD8, 0x12, 0x34]),
            Err(ErreurEntete::Invalide)
        );
        // Longueur de segment impossible ou trop courte pour une trame.
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &[0xFF, 0xD8, 0xFF, 0xE0, 0, 1]),
            Err(ErreurEntete::Invalide)
        );
        assert_eq!(
            lire_dimensions(
                TypeReel::Jpeg,
                &[0xFF, 0xD8, 0xFF, 0xC0, 0, 5, 8, 0, 1, 0, 1]
            ),
            Err(ErreurEntete::Invalide)
        );
        // Segment qui déborde, trame tronquée.
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, &[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 1]),
            Err(ErreurEntete::Tronque)
        );
        let entier = jpeg(3, 4);
        for n in 2..entier.len() - 4 {
            assert!(
                lire_dimensions(TypeReel::Jpeg, entier.get(..n).unwrap_or_default()).is_err(),
                "{n}"
            );
        }
        assert_eq!(
            lire_dimensions(TypeReel::Jpeg, b""),
            Err(ErreurEntete::Invalide)
        );
    }

    #[test]
    fn le_pdf_n_a_pas_de_dimensions_d_image() {
        assert_eq!(
            lire_dimensions(TypeReel::Pdf, b"%PDF-1.7"),
            Err(ErreurEntete::Invalide)
        );
    }
}
