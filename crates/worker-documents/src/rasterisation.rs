//! Rasterisation : un fichier admis devient **des images PNG, rien d'autre** (ADR 0035 point 1.9).
//!
//! Principe de **désarmement et reconstruction** : le worker n'a pas de « filtre de
//! métadonnées » à contourner, il **décode** le fichier en pixels (sous les bornes de
//! dimensions, de pages et de mémoire) puis **encode** lui-même un PNG minimal (en-tête, données,
//! fin ; aucun bloc auxiliaire). Tout ce qui n'est pas pixel disparaît par construction :
//! métadonnées (EXIF, GPS, XMP, profil ICC, commentaires, vignettes, dictionnaire `Info` d'un
//! PDF), octets après la fin du fichier, second format caché dans un polyglotte, scripts,
//! fichiers joints, actions de lancement, formulaires.
//!
//! - **PDF** : `hayro` (Rust sûr, sans C ni C++) rasterise les pages. Il n'exécute aucun
//!   JavaScript, ne lance aucune action, n'ouvre aucun fichier joint, ne suit aucune ressource
//!   externe (il n'a ni réseau ni système de fichiers : rien à ouvrir). Un document chiffré, même
//!   protégé par un mot de passe vide, est **refusé** (ADR 0035 point 1.9). Le nombre de pages
//!   est contrôlé **avant** de rasteriser la première.
//! - **PNG et JPEG** : décodés puis ré-encodés en PNG RVB 8 bits (transparence composée sur du
//!   blanc, une seule image : première image d'un PNG animé).
//!
//! Toute panique d'une dépendance sur un fichier piégé est interceptée et devient
//! [`CodeErreur::DocumentInvalide`] : jamais de trace sur l'erreur standard (F2.11).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use crate::entete::Dimensions;
use crate::erreur::CodeErreur;
use crate::limites::Limites;
use crate::message::{FormatImage, ImagePage, LONGUEUR_INDICATEURS, Succes};
use crate::mesure::mesurer;
use crate::type_reel::TypeReel;

/// Octets de messages réservés hors des images : version, corrélation, étiquette, type,
/// pages, nombre d'images.
const OCTETS_FIXES_MESSAGE: u64 = 2 + 8 + 1 + 1 + 4 + 4;
/// Octets de message par image hors de ses octets : format, largeur, hauteur, indicateurs de
/// qualité, longueur.
const OCTETS_PAR_IMAGE: u64 = 1 + 4 + 4 + LONGUEUR_INDICATEURS as u64 + 4;
/// Points par pouce d'une unité PDF (une unité utilisateur par défaut = 1/72 pouce).
const UNITES_PAR_POUCE: f32 = 72.0;
/// Nombre maximal de réductions de l'échelle (1 % chacune) pour faire entrer une page dans les
/// bornes malgré les arrondis ; au-delà, la page est refusée.
const ESSAIS_ECHELLE: u32 = 64;

/// Rasterise un fichier de type réel `type_reel` en pages PNG, sous `limites`.
///
/// # Errors
/// [`CodeErreur`] : [`CodeErreur::DocumentChiffre`], [`CodeErreur::DocumentInvalide`],
/// [`CodeErreur::TropDePages`], [`CodeErreur::DimensionsExcessives`],
/// [`CodeErreur::SortieTropGrande`] (les pages encodées ne tiennent pas dans le message).
pub fn rasteriser(
    type_reel: TypeReel,
    fichier: &[u8],
    limites: &Limites,
) -> Result<Succes, CodeErreur> {
    // Une panique d'une dépendance sur un fichier piégé n'est qu'un document illisible.
    catch_unwind(AssertUnwindSafe(|| match type_reel {
        TypeReel::Pdf => rasteriser_pdf(fichier, limites),
        TypeReel::Png | TypeReel::Jpeg => rasteriser_image(type_reel, fichier, limites),
    }))
    .unwrap_or(Err(CodeErreur::DocumentInvalide))
}

/// Compte des octets de sortie : refuse une page dont l'encodage ferait dépasser le message.
struct Budget {
    restant: u64,
}

impl Budget {
    const fn new(limites: &Limites, pages: u32) -> Option<Self> {
        let fixes = OCTETS_FIXES_MESSAGE + OCTETS_PAR_IMAGE * pages as u64;
        match (limites.taille_sortie as u64).checked_sub(fixes) {
            Some(restant) => Some(Self { restant }),
            None => None,
        }
    }

    fn depenser(&mut self, octets: usize) -> Result<(), CodeErreur> {
        let octets = octets as u64;
        if octets > self.restant {
            return Err(CodeErreur::SortieTropGrande);
        }
        self.restant -= octets;
        Ok(())
    }
}

fn rasteriser_pdf(fichier: &[u8], limites: &Limites) -> Result<Succes, CodeErreur> {
    // Mot de passe tiré au hasard : un document protégé par un mot de passe ne s'ouvre pas, et un
    // document dont l'auteur aurait choisi un mot de passe connu du code non plus. La
    // bibliothèque retombe sur le mot de passe vide : un PDF dont le mot de passe utilisateur
    // est vide (« protégé en impression ») s'ouvre, comme dans tout lecteur (ADR 0035,
    // amendement, section I).
    let mot_de_passe = format!("{:016x}", RandomState::new().build_hasher().finish());
    let pdf = match Pdf::new_with_password(fichier.to_vec(), &mot_de_passe) {
        Ok(pdf) => pdf,
        Err(LoadPdfError::Decryption(_)) => return Err(CodeErreur::DocumentChiffre),
        Err(LoadPdfError::Invalid) => return Err(CodeErreur::DocumentInvalide),
    };
    let pages = pdf.pages();
    let nombre = u32::try_from(pages.len()).map_err(|_| CodeErreur::TropDePages)?;
    if nombre == 0 {
        return Err(CodeErreur::DocumentInvalide);
    }
    limites.verifier_pages(nombre)?;
    let mut budget = Budget::new(limites, nombre).ok_or(CodeErreur::SortieTropGrande)?;
    let cache = RenderCache::new();
    let interpreteur = InterpreterSettings::default();
    let rendu = RenderSettings::default();
    let mut images = Vec::new();
    for page in pages.iter() {
        let (largeur, hauteur) = page.render_dimensions();
        let echelle = echelle_page(largeur, hauteur, limites)?;
        let pixmap = render(
            page,
            &cache,
            &interpreteur,
            &rendu,
            &PixmapSettings {
                x_scale: echelle,
                y_scale: echelle,
                bg_color: WHITE,
            },
        );
        let (l, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        // Le rendu relu : jamais plus grand que ce qui a été calculé (garde contre un écart
        // d'arrondi), et jamais nul.
        limites.verifier_dimensions(Dimensions {
            largeur: l,
            hauteur: h,
        })?;
        let rvb: Vec<u8> = pixmap
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        drop(pixmap);
        images.push(encoder_png(l, h, &rvb, &mut budget)?);
    }
    Ok(Succes {
        type_reel: TypeReel::Pdf,
        pages: nombre,
        images,
    })
}

/// Échelle de rasterisation d'une page : la résolution demandée, réduite au besoin pour que la
/// page entre dans les bornes de largeur, de hauteur et de pixels.
///
/// Calcul en `f32` : les conversions sont voulues (dimensions de page bornées par le plafond
/// `u16` du rastériseur, résolution plafonnée à 1 200) et chaque résultat est revérifié contre
/// les bornes entières.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn echelle_page(largeur: f32, hauteur: f32, limites: &Limites) -> Result<f32, CodeErreur> {
    if !(largeur.is_finite() && hauteur.is_finite()) || largeur < 1.0 || hauteur < 1.0 {
        return Err(CodeErreur::DocumentInvalide);
    }
    let mut echelle = limites.resolution_dpi as f32 / UNITES_PAR_POUCE;
    for _ in 0..ESSAIS_ECHELLE {
        // Même calcul que le rastériseur (`(dimension × échelle) as u16`).
        let l = (largeur * echelle) as u16;
        let h = (hauteur * echelle) as u16;
        if l == 0 || h == 0 {
            return Err(CodeErreur::DocumentInvalide);
        }
        let dimensions = Dimensions {
            largeur: u32::from(l),
            hauteur: u32::from(h),
        };
        if limites.verifier_dimensions(dimensions).is_ok() && l < u16::MAX && h < u16::MAX {
            return Ok(echelle);
        }
        // Réduction directe vers la borne la plus contraignante, puis marge de 1 %.
        let facteur_l = limites.largeur as f32 / (largeur * echelle);
        let facteur_h = limites.hauteur as f32 / (hauteur * echelle);
        let facteur_p = (limites.pixels as f32 / (largeur * echelle * hauteur * echelle)).sqrt();
        let facteur = facteur_l.min(facteur_h).min(facteur_p).min(1.0) * 0.99;
        echelle *= facteur;
    }
    Err(CodeErreur::DimensionsExcessives)
}

fn rasteriser_image(
    type_reel: TypeReel,
    fichier: &[u8],
    limites: &Limites,
) -> Result<Succes, CodeErreur> {
    // Les dimensions de l'en-tête sont déjà contrôlées par `analyser_entree` ; elles le sont
    // ici encore (cette fonction est publique) avant de réserver le moindre pixel.
    let entete = crate::entete::lire_dimensions(type_reel, fichier)
        .map_err(|_| CodeErreur::DocumentInvalide)?;
    limites.verifier_dimensions(entete)?;
    limites.verifier_pages(1)?;
    let mut budget = Budget::new(limites, 1).ok_or(CodeErreur::SortieTropGrande)?;
    let (largeur, hauteur, rvb) = match type_reel {
        TypeReel::Png => decoder_png(fichier, entete)?,
        TypeReel::Jpeg => decoder_jpeg(fichier, entete)?,
        TypeReel::Pdf => return Err(CodeErreur::ErreurInterne),
    };
    // Le décodeur doit confirmer l'en-tête (un fichier qui ment est refusé).
    if (largeur, hauteur) != (entete.largeur, entete.hauteur) {
        return Err(CodeErreur::DocumentInvalide);
    }
    let image = encoder_png(largeur, hauteur, &rvb, &mut budget)?;
    Ok(Succes {
        type_reel,
        pages: 1,
        images: vec![image],
    })
}

/// Octets d'un tampon RVB 8 bits, sans dépassement.
fn taille_rvb(d: Dimensions) -> Result<usize, CodeErreur> {
    d.pixels()
        .checked_mul(3)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(CodeErreur::DimensionsExcessives)
}

fn decoder_png(fichier: &[u8], attendu: Dimensions) -> Result<(u32, u32, Vec<u8>), CodeErreur> {
    let rvb_attendu = taille_rvb(attendu)?;
    // Au plus quatre octets par pixel après expansion de la palette, plus la marge du décodeur.
    let plafond = rvb_attendu
        .checked_add(
            usize::try_from(attendu.pixels()).map_err(|_| CodeErreur::DimensionsExcessives)?,
        )
        .and_then(|n| n.checked_add(1 << 16))
        .ok_or(CodeErreur::DimensionsExcessives)?;
    let mut decodeur =
        png::Decoder::new_with_limits(Cursor::new(fichier), png::Limits { bytes: plafond });
    decodeur.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut lecteur = decodeur
        .read_info()
        .map_err(|_| CodeErreur::DocumentInvalide)?;
    let taille = lecteur
        .output_buffer_size()
        .filter(|t| *t <= plafond)
        .ok_or(CodeErreur::DimensionsExcessives)?;
    let mut tampon = vec![0u8; taille];
    let info = lecteur
        .next_frame(&mut tampon)
        .map_err(|_| CodeErreur::DocumentInvalide)?;
    let (largeur, hauteur) = (info.width, info.height);
    let pixels = &tampon[..info.buffer_size()];
    let rvb = match info.color_type {
        png::ColorType::Rgb => pixels.to_vec(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|g| [*g, *g, *g]).collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| {
                let g = sur_blanc(p[0], p[1]);
                [g, g, g]
            })
            .collect(),
        png::ColorType::Rgba => pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                [
                    sur_blanc(p[0], p[3]),
                    sur_blanc(p[1], p[3]),
                    sur_blanc(p[2], p[3]),
                ]
            })
            .collect(),
        png::ColorType::Indexed => return Err(CodeErreur::DocumentInvalide),
    };
    Ok((largeur, hauteur, rvb))
}

/// Compose un canal sur du blanc selon l'opacité `alpha` (0 à 255).
fn sur_blanc(canal: u8, alpha: u8) -> u8 {
    let (c, a) = (u16::from(canal), u16::from(alpha));
    let mele = (c * a + 255 * (255 - a) + 127) / 255;
    u8::try_from(mele.min(255)).unwrap_or(255)
}

fn decoder_jpeg(fichier: &[u8], attendu: Dimensions) -> Result<(u32, u32, Vec<u8>), CodeErreur> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let rvb_attendu = taille_rvb(attendu)?;
    let options = DecoderOptions::default()
        .set_max_width(attendu.largeur as usize)
        .set_max_height(attendu.hauteur as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decodeur = JpegDecoder::new_with_options(ZCursor::new(fichier), options);
    decodeur
        .decode_headers()
        .map_err(|_| CodeErreur::DocumentInvalide)?;
    let info = decodeur.info().ok_or(CodeErreur::DocumentInvalide)?;
    let annonce = Dimensions {
        largeur: u32::from(info.width),
        hauteur: u32::from(info.height),
    };
    if annonce != attendu || decodeur.output_buffer_size() != Some(rvb_attendu) {
        return Err(CodeErreur::DocumentInvalide);
    }
    let rvb = decodeur
        .decode()
        .map_err(|_| CodeErreur::DocumentInvalide)?;
    if rvb.len() != rvb_attendu {
        return Err(CodeErreur::DocumentInvalide);
    }
    Ok((annonce.largeur, annonce.hauteur, rvb))
}

/// Encode un PNG RVB 8 bits **minimal** (en-tête, données, fin), mesure la qualité de la page
/// sur les mêmes pixels, et décompte le budget.
fn encoder_png(
    largeur: u32,
    hauteur: u32,
    rvb: &[u8],
    budget: &mut Budget,
) -> Result<ImagePage, CodeErreur> {
    let mut octets = Vec::new();
    {
        let mut encodeur = png::Encoder::new(&mut octets, largeur, hauteur);
        encodeur.set_color(png::ColorType::Rgb);
        encodeur.set_depth(png::BitDepth::Eight);
        encodeur.set_compression(png::Compression::Fast);
        let mut ecrivain = encodeur
            .write_header()
            .map_err(|_| CodeErreur::ErreurInterne)?;
        ecrivain
            .write_image_data(rvb)
            .map_err(|_| CodeErreur::ErreurInterne)?;
    }
    budget.depenser(octets.len())?;
    Ok(ImagePage {
        format: FormatImage::Png,
        largeur,
        hauteur,
        indicateurs: mesurer(largeur, hauteur, rvb),
        octets,
    })
}
