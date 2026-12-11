//! Corpus **hostile synthétique** (menaces F4.1, F4.4, F10.2 ; ADR 0035 point 1.9) : bombe de
//! décompression, 10 000 pages, image géante, PDF à scripts, fichiers joints et actions de
//! lancement, polyglottes, type annoncé différent du type réel, EICAR reconstitué à
//! l'exécution. Chaque fichier est **fabriqué par le test** (`commun/fabrique.rs`) : aucun
//! document réel, aucun fichier de test d'antivirus écrit tel quel.
//!
//! Les cas sans risque pour le processus de test passent par [`traiter`] ; ceux qui peuvent
//! épuiser la mémoire ou la pile passent par le **vrai binaire confiné** (processus séparé,
//! plafond de mémoire du noyau).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::many_single_char_names,
    clippy::cast_possible_truncation
)]

mod commun;

use std::fs;
use std::path::Path;

use commun::fabrique::{
    Pdf, blocs_png_secrets, bombe_zlib, eicar, jpeg_valide, png_rgba, png_valide,
    segments_jpeg_secrets,
};
use commun::processus::{Issue, lancer};
use commun::{CORRELATION_TEST, LIMITES};
use worker_documents::{CodeErreur, Limites, Resultat, Succes, TypeReel, traiter};

fn traiter_fichier(fichier: &[u8], limites: &Limites) -> Resultat {
    traiter(CORRELATION_TEST, fichier, limites).resultat
}

/// Signal de `seccomp` (`KILL_PROCESS`).
const SIGSYS: i32 = 31;

fn succes(fichier: &[u8], limites: &Limites) -> Succes {
    match traiter_fichier(fichier, limites) {
        Resultat::Succes(s) => s,
        Resultat::Erreur(c) => panic!("refusé : {c}"),
    }
}

fn erreur(fichier: &[u8], limites: &Limites) -> CodeErreur {
    match traiter_fichier(fichier, limites) {
        Resultat::Erreur(c) => c,
        Resultat::Succes(_) => panic!("succès inattendu"),
    }
}

/// Octets de toutes les images de sortie, concaténés.
fn octets_sortie(s: &Succes) -> Vec<u8> {
    s.images
        .iter()
        .flat_map(|i| i.octets.iter().copied())
        .collect()
}

fn contient(meule: &[u8], aiguille: &[u8]) -> bool {
    meule.windows(aiguille.len()).any(|f| f == aiguille)
}

/// Types des blocs d'un PNG, et vrai si le fichier se termine exactement par `IEND`.
fn blocs(png: &[u8]) -> (Vec<String>, bool) {
    let mut types = Vec::new();
    let mut i = 8;
    while i + 8 <= png.len() {
        let longueur = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
        types.push(String::from_utf8_lossy(&png[i + 4..i + 8]).into_owned());
        i += 12 + longueur;
    }
    (types, i == png.len())
}

fn rvb(png_octets: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut d = png::Decoder::new(std::io::Cursor::new(png_octets));
    d.set_transformations(png::Transformations::EXPAND);
    let mut l = d.read_info().unwrap();
    let mut tampon = vec![0; l.output_buffer_size().unwrap()];
    let info = l.next_frame(&mut tampon).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    (
        info.width,
        info.height,
        tampon[..info.buffer_size()].to_vec(),
    )
}

/// La sortie n'est qu'un PNG minimal : en-tête, données, fin, rien d'autre.
fn verifier_png_minimal(s: &Succes) {
    for image in &s.images {
        let (types, exact) = blocs(&image.octets);
        assert!(exact, "octets après IEND");
        assert_eq!(types.first().map(String::as_str), Some("IHDR"));
        assert_eq!(types.last().map(String::as_str), Some("IEND"));
        assert!(
            types
                .iter()
                .all(|t| matches!(t.as_str(), "IHDR" | "IDAT" | "IEND")),
            "blocs auxiliaires : {types:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Rendu et métadonnées

#[test]
fn un_pdf_est_rasterise_a_la_resolution_demandee() {
    let s = succes(&Pdf::nouveau().octets(), &LIMITES);
    assert_eq!((s.type_reel, s.pages), (TypeReel::Pdf, 1));
    verifier_png_minimal(&s);
    // A4 (595 × 842 points) à 150 points par pouce.
    let (l, h, pixels) = rvb(&s.images[0].octets);
    assert_eq!((l, h), (1239, 1754));
    // Le rectangle bleu de la page est dans l'image (le rendu n'est pas une page blanche).
    let (x, y) = (417usize, 1494usize);
    let p = &pixels[(y * l as usize + x) * 3..][..3];
    assert_eq!(p, [0, 0, 255], "rectangle bleu attendu en ({x}, {y})");
    let coin = &pixels[..3];
    assert_eq!(coin, [255, 255, 255], "fond blanc");
}

#[test]
fn la_resolution_vient_de_la_requete_et_les_pages_trop_grandes_sont_reduites() {
    let pdf = Pdf::nouveau().octets();
    for (dpi, attendu) in [(72, (595, 842)), (144, (1190, 1684))] {
        let s = succes(
            &pdf,
            &Limites {
                resolution_dpi: dpi,
                ..LIMITES
            },
        );
        assert_eq!(
            (s.images[0].largeur, s.images[0].hauteur),
            attendu,
            "{dpi} dpi"
        );
    }
    // 300 points par pouce donnerait 2479 × 3508 : au-delà de 3000 de hauteur, la page est
    // réduite (jamais refusée pour cette seule raison), proportions gardées.
    let s = succes(
        &pdf,
        &Limites {
            resolution_dpi: 300,
            ..LIMITES
        },
    );
    let (l, h) = (s.images[0].largeur, s.images[0].hauteur);
    assert!(
        l <= LIMITES.largeur
            && h <= LIMITES.hauteur
            && u64::from(l) * u64::from(h) <= LIMITES.pixels
    );
    assert!(h >= 2900, "réduite au plus juste : {l}x{h}");
    let rapport = f64::from(l) / f64::from(h);
    assert!((rapport - 595.0 / 842.0).abs() < 0.01);
}

#[test]
fn pages_geantes_ou_degenerees() {
    for media in [
        "[0 0 14400 14400]",
        "[0 0 1000000000 1000000000]",
        "[-5000 -5000 5000 5000]",
    ] {
        let mut pdf = Pdf::nouveau();
        pdf.media_box = media.to_owned();
        let s = succes(&pdf.octets(), &LIMITES);
        let (l, h) = (s.images[0].largeur, s.images[0].hauteur);
        assert!(
            l <= LIMITES.largeur && h <= LIMITES.hauteur,
            "{media} : {l}x{h}"
        );
        assert!(u64::from(l) * u64::from(h) <= LIMITES.pixels, "{media}");
    }
    // Rapport extrême : un côté tomberait à zéro pixel.
    let mut pdf = Pdf::nouveau();
    pdf.media_box = "[0 0 1000000000 1]".to_owned();
    assert_eq!(
        erreur(&pdf.octets(), &LIMITES),
        CodeErreur::DocumentInvalide
    );
}

#[test]
fn metadonnees_png_et_octets_apres_la_fin_disparaissent() {
    let propre = png_valide(32, 24, &[], &[]);
    let piege = png_valide(
        32,
        24,
        &blocs_png_secrets(),
        &[b"PK\x03\x04SECRET-ZIP-APRES-IEND".as_slice(), &eicar()].concat(),
    );
    let (a, b) = (succes(&propre, &LIMITES), succes(&piege, &LIMITES));
    verifier_png_minimal(&b);
    // Octet pour octet la même sortie : seule l'information des pixels a traversé.
    assert_eq!(octets_sortie(&a), octets_sortie(&b));
    let sortie = octets_sortie(&b);
    for secret in [
        &b"SECRET"[..],
        b"PK\x03\x04",
        b"EICAR",
        b"tEXt",
        b"eXIf",
        b"iTXt",
        b"tIME",
    ] {
        assert!(
            !contient(&sortie, secret),
            "{}",
            String::from_utf8_lossy(secret)
        );
    }
}

#[test]
fn metadonnees_jpeg_et_octets_apres_la_fin_disparaissent() {
    let propre = jpeg_valide(40, 24, &[], &[]);
    let piege = jpeg_valide(
        40,
        24,
        &segments_jpeg_secrets(),
        &[b"%PDF-1.7 SECRET-PDF-APRES-EOI ".as_slice(), &eicar()].concat(),
    );
    let (a, b) = (succes(&propre, &LIMITES), succes(&piege, &LIMITES));
    assert_eq!((a.type_reel, b.type_reel), (TypeReel::Jpeg, TypeReel::Jpeg));
    verifier_png_minimal(&b);
    assert_eq!(octets_sortie(&a), octets_sortie(&b));
    let sortie = octets_sortie(&b);
    for secret in [&b"SECRET"[..], b"Exif", b"%PDF", b"EICAR", b"JFIF"] {
        assert!(
            !contient(&sortie, secret),
            "{}",
            String::from_utf8_lossy(secret)
        );
    }
    // Les pixels sont décodés : gris uniforme attendu (luminance 200, chrominance neutre).
    let (_, _, pixels) = rvb(&b.images[0].octets);
    assert!(
        pixels
            .as_chunks::<3>()
            .0
            .iter()
            .all(|p| p.iter().all(|c| c.abs_diff(200) <= 2))
    );
}

#[test]
fn la_transparence_est_composee_sur_blanc() {
    let s = succes(&png_rgba(4, 4, [255, 0, 0, 0]), &LIMITES);
    assert!(rvb(&s.images[0].octets).2.iter().all(|c| *c == 255));
    let s = succes(&png_rgba(4, 4, [255, 0, 0, 255]), &LIMITES);
    assert_eq!(&rvb(&s.images[0].octets).2[..3], [255, 0, 0]);
}

#[test]
fn metadonnees_du_pdf_disparaissent() {
    let mut pdf = Pdf::nouveau();
    pdf.extras.push(
        b"<< /Author (SECRET-AUTEUR) /Title (SECRET-TITRE) /Producer (SECRET-OUTIL) >>".to_vec(),
    );
    pdf.trailer = format!("/Info {} 0 R", pdf.premier_extra());
    pdf.extras.push(
        b"<< /Type /Metadata /Subtype /XML /Length 20 >>\nstream\nSECRET-XMP-PDF-----\nendstream"
            .to_vec(),
    );
    pdf.catalogue = format!("/Metadata {} 0 R", pdf.premier_extra() + 1);
    let piege = succes(&pdf.octets(), &LIMITES);
    let propre = succes(&Pdf::nouveau().octets(), &LIMITES);
    assert_eq!(octets_sortie(&piege), octets_sortie(&propre));
    assert!(!contient(&octets_sortie(&piege), b"SECRET"));
}

// ---------------------------------------------------------------------------------------------
// PDF à scripts, fichiers joints, actions de lancement

#[test]
fn scripts_fichiers_joints_et_actions_de_lancement_sont_sans_effet() {
    let mut pdf = Pdf::nouveau();
    let e = pdf.premier_extra();
    // e : fichier joint (flux contenant EICAR) ; e+1 : sa spécification ; e+2 : script ;
    // e+3 : annotation de lien « lancer » ; e+4 : annotation de lien externe.
    let mut flux = b"<< /Type /EmbeddedFile /Length ".to_vec();
    let eicar = eicar();
    flux.extend_from_slice(eicar.len().to_string().as_bytes());
    flux.extend_from_slice(b" >>\nstream\n");
    flux.extend_from_slice(&eicar);
    flux.extend_from_slice(b"\nendstream");
    pdf.extras.push(flux);
    pdf.extras
        .push(format!("<< /Type /Filespec /F (facture.exe) /EF << /F {e} 0 R >> >>").into_bytes());
    pdf.extras.push(b"<< /S /JavaScript /JS (app.alert\\('SECRET-SCRIPT'\\); this.exportDataObject\\({cName:'facture.exe', nLaunch:2}\\);) >>".to_vec());
    pdf.extras.push(b"<< /Type /Annot /Subtype /Link /Rect [0 0 595 842] /A << /S /Launch /F (cmd.exe) /P (/c calc) >> >>".to_vec());
    pdf.extras.push(b"<< /Type /Annot /Subtype /Link /Rect [0 0 595 842] /A << /S /URI /URI (http://exemple.invalide/pixel) >> >>".to_vec());
    pdf.extras.push(b"<< /Type /Annot /Subtype /Link /Rect [0 0 595 842] /A << /S /GoToR /F (/etc/passwd) /D [0 /Fit] >> >>".to_vec());
    pdf.catalogue = format!(
        "/OpenAction {js} 0 R /AA << /WC {js} 0 R /WS {js} 0 R >> \
         /Names << /EmbeddedFiles << /Names [(facture.exe) {fs} 0 R] >> /JavaScript << /Names [(a) {js} 0 R] >> >> \
         /AcroForm << /Fields [] /XFA (SECRET-XFA) >>",
        js = e + 2,
        fs = e + 1
    );
    pdf.page = format!(
        "/AA << /O {js} 0 R /C {js} 0 R >> /Annots [{} 0 R {} 0 R {} 0 R]",
        e + 3,
        e + 4,
        e + 5,
        js = e + 2
    );
    let piege = succes(&pdf.octets(), &LIMITES);
    // Même rendu que le document sans aucun de ces éléments : rien n'a été exécuté, ouvert,
    // suivi ni dessiné ; rien du fichier joint n'a traversé.
    let propre = succes(&Pdf::nouveau().octets(), &LIMITES);
    assert_eq!(octets_sortie(&piege), octets_sortie(&propre));
    assert!(!contient(&octets_sortie(&piege), b"EICAR"));
    // Même chose dans le processus confiné : pas un appel système interdit (fichier, réseau,
    // processus) n'est tenté, sans quoi seccomp tuerait le processus (SIGSYS).
    exiger_confinement!();
    match lancer(&pdf.octets(), &LIMITES) {
        Issue::Reponse(r) => assert!(matches!(r.resultat, Resultat::Succes(_))),
        autre => panic!("{autre:?}"),
    }
}

/// PDF chiffré (RC4 40 bits, révision 2), dont `/U` est la valeur `valide` ou une valeur
/// arbitraire. La valeur valide (algorithme 4 de la norme PDF 1.7, avec ce `/O`, ce `/P` et cet
/// `/ID`) correspond au **mot de passe utilisateur vide**.
fn pdf_chiffre(u_valide: bool) -> Pdf {
    let mut pdf = Pdf::nouveau();
    let e = pdf.premier_extra();
    let u = if u_valide {
        "7a5c2c1866190e378a4961429d34bb280fc7774dff79f4155b570402b8dd0044".to_owned()
    } else {
        "11".repeat(32)
    };
    pdf.extras.push(
        format!(
            "<< /Filter /Standard /V 1 /R 2 /O <{o}> /U <{u}> /P -4 >>",
            o = "00".repeat(32)
        )
        .into_bytes(),
    );
    pdf.trailer = format!("/Encrypt {e} 0 R /ID [<{id}> <{id}>]", id = "22".repeat(16));
    pdf
}

#[test]
fn pdf_protege_par_mot_de_passe_refuse() {
    // `/U` arbitraire : aucun mot de passe connu ne l'ouvre.
    let pdf = pdf_chiffre(false);
    assert!(
        hayro::hayro_syntax::Pdf::new_with_password(pdf.octets(), "").is_err(),
        "le mot de passe vide ne doit pas ouvrir ce document"
    );
    assert_eq!(erreur(&pdf.octets(), &LIMITES), CodeErreur::DocumentChiffre);
}

#[test]
fn pdf_chiffre_sans_mot_de_passe_utilisateur_est_rasterise() {
    // Constat (ADR 0035, amendement, section I) : la bibliothèque retombe sur le mot de passe
    // vide quand le mot de passe fourni échoue ; un PDF « protégé en impression » (mot de
    // passe utilisateur vide) s'ouvre donc, comme dans tout lecteur. Il n'y a aucune barrière à
    // franchir, et la sortie reste un PNG reconstruit. Ce test fixe ce comportement.
    let pdf = pdf_chiffre(true);
    assert!(hayro::hayro_syntax::Pdf::new_with_password(pdf.octets(), "").is_ok());
    let s = succes(&pdf.octets(), &LIMITES);
    assert_eq!(s.pages, 1);
}

// ---------------------------------------------------------------------------------------------
// Bornes de pages, d'images, de mémoire

#[test]
fn dix_mille_pages_refusees_avant_toute_rasterisation() {
    let mut pdf = Pdf::nouveau();
    pdf.pages = 10_000;
    pdf.ressources = "<< >>".to_owned();
    pdf.contenu = b"0 g".to_vec();
    let fichier = pdf.octets();
    let limites = Limites {
        taille_fichier: fichier.len() as u64,
        ..LIMITES
    };
    let debut = std::time::Instant::now();
    assert_eq!(erreur(&fichier, &limites), CodeErreur::TropDePages);
    assert!(
        debut.elapsed().as_secs() < 20,
        "refus long : {:?}",
        debut.elapsed()
    );
}

#[test]
fn les_pages_sont_rasterisees_une_image_par_page() {
    let mut pdf = Pdf::nouveau();
    pdf.pages = 3;
    let s = succes(&pdf.octets(), &LIMITES);
    assert_eq!((s.pages, s.images.len()), (3, 3));
}

#[test]
fn image_geante_refusee_sur_l_en_tete() {
    for fichier in [commun::png(100_000, 100_000), commun::jpeg(65_535, 65_535)] {
        assert_eq!(erreur(&fichier, &LIMITES), CodeErreur::DimensionsExcessives);
    }
}

#[test]
fn sortie_plus_grande_que_la_borne_refusee_par_le_worker() {
    let limites = Limites {
        taille_sortie: 100,
        ..LIMITES
    };
    assert_eq!(
        erreur(&Pdf::nouveau().octets(), &limites),
        CodeErreur::SortieTropGrande
    );
    assert_eq!(
        erreur(&png_valide(64, 64, &[], &[]), &limites),
        CodeErreur::SortieTropGrande
    );
}

/// Un fichier illisible ou tronqué est refusé, sans panique.
#[test]
fn fichiers_illisibles_ou_tronques() {
    let png = png_valide(32, 24, &[], &[]);
    let jpeg = jpeg_valide(32, 24, &[], &[]);
    let pdf = Pdf::nouveau().octets();
    for (fichier, attendu) in [
        (png[..png.len() / 2].to_vec(), CodeErreur::DocumentInvalide),
        (
            jpeg[..jpeg.len() / 2].to_vec(),
            CodeErreur::DocumentInvalide,
        ),
        (pdf[..40].to_vec(), CodeErreur::DocumentInvalide),
        (
            b"%PDF-1.7\nn'importe quoi".to_vec(),
            CodeErreur::DocumentInvalide,
        ),
    ] {
        assert_eq!(erreur(&fichier, &LIMITES), attendu);
    }
}

/// Bombes et structures pathologiques : dans le **vrai binaire confiné**, plafond de mémoire du
/// noyau de 256 Mio (`RLIMIT_AS`, posé par le worker avant de lire le fichier).
///
/// Issues **admises**, et seulement celles-ci :
/// - une réponse d'**erreur typée** (`document_invalide`, `dimensions_excessives`,
///   `sortie_trop_grande`) : le worker a refusé ;
/// - la **mort par `SIGSYS`** (ou le code `128 + SIGSYS` relayé par bubblewrap) : l'allocation refusée par le plafond de mémoire fait abandonner
///   le processus de la bibliothèque (abandon, puis `tgkill` interdit par seccomp). C'est la
///   fin voulue d'un dépassement de mémoire (ADR 0035, section D) : elle est **attendue**, pas
///   tolérée.
///
/// Sont des échecs : un **succès** (la bombe n'a pas été arrêtée), le délai du test, toute autre
/// sortie (code, `SIGSEGV`, `SIGKILL`…). Que le plafond soit bien celui du noyau est prouvé à
/// part, par la sonde (`tests/confinement.rs::plafond_de_memoire`) : une allocation au-delà de la
/// limite échoue.
fn borne(issue: &Issue, nom: &str) {
    let admise = match issue {
        Issue::Reponse(r) => matches!(
            &r.resultat,
            Resultat::Erreur(
                CodeErreur::DocumentInvalide
                    | CodeErreur::DimensionsExcessives
                    | CodeErreur::SortieTropGrande
            )
        ),
        Issue::Signal(signal) => *signal == SIGSYS,
        // Lancé dans un espace de noms (`SIGMA_WORKER_PREFIXE`, bubblewrap), le worker est un
        // petit-fils : l'intermédiaire relaie sa mort par signal en code `128 + signal`.
        Issue::Sortie { code, .. } => {
            std::env::var_os("SIGMA_WORKER_PREFIXE").is_some() && *code == 128 + SIGSYS
        }
        Issue::Delai => false,
    };
    assert!(admise, "{nom} : issue inattendue : {issue:?}");
}

#[test]
fn bombe_de_decompression_dans_un_pdf() {
    exiger_confinement!();
    let limites = Limites {
        taille_fichier: 16 << 20,
        ..LIMITES
    };
    // Flux de contenu de 700 Mio décompressés (rapport 160 pour 1), au-delà des 256 Mio du noyau.
    let mut pdf = Pdf::nouveau();
    pdf.contenu = bombe_zlib(700 << 20);
    pdf.filtre_contenu = "/Filter /FlateDecode".to_owned();
    let fichier = pdf.octets();
    assert!(
        fichier.len() < 16 << 20,
        "bombe compacte : {}",
        fichier.len()
    );
    borne(&lancer(&fichier, &limites), "flux de contenu");
    // Image 60 000 × 60 000 à 1 bit (450 Mio décompressés) dans une page.
    let mut pdf = Pdf::nouveau();
    let e = pdf.premier_extra();
    let mut image = b"<< /Type /XObject /Subtype /Image /Width 60000 /Height 60000 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /FlateDecode /Length ".to_vec();
    let z = bombe_zlib(450_000_000);
    image.extend_from_slice(z.len().to_string().as_bytes());
    image.extend_from_slice(b" >>\nstream\n");
    image.extend_from_slice(&z);
    image.extend_from_slice(b"\nendstream");
    pdf.extras.push(image);
    pdf.ressources = format!("<< /XObject << /Im0 {e} 0 R >> >>");
    pdf.contenu = b"q 500 0 0 500 50 50 cm /Im0 Do Q".to_vec();
    borne(&lancer(&pdf.octets(), &limites), "image géante dans un PDF");
}

#[test]
fn bombe_de_decompression_dans_un_png() {
    exiger_confinement!();
    // En-tête 8 × 8 (dans les bornes), données qui se décompressent en 700 Mio.
    let propre = png_valide(8, 8, &[], &[]);
    let mut o = propre[..33].to_vec();
    o.extend_from_slice(&commun::fabrique::bloc_png(b"IDAT", &bombe_zlib(700 << 20)));
    o.extend_from_slice(&commun::fabrique::bloc_png(b"IEND", &[]));
    let limites = Limites {
        taille_fichier: 16 << 20,
        ..LIMITES
    };
    let issue = lancer(&o, &limites);
    borne(&issue, "PNG bombe");
    assert!(
        issue.succes().is_none(),
        "un PNG de 8 × 8 qui annonce 700 Mio n'est pas une image"
    );
}

#[test]
fn structures_pdf_pathologiques() {
    exiger_confinement!();
    let mut cas: Vec<(&str, Vec<u8>)> = Vec::new();
    cas.push((
        "arbre cyclique",
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [2 0 R] /Count 1 >>\nendobj\ntrailer\n<< /Root 1 0 R /Size 3 >>\n%%EOF\n".to_vec(),
    ));
    // 20 000 niveaux d'arbre de pages imbriqués.
    let mut profond = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec();
    for n in 2..20_002 {
        profond.extend_from_slice(
            format!(
                "{n} 0 obj\n<< /Type /Pages /Kids [{} 0 R] /Count 1 >>\nendobj\n",
                n + 1
            )
            .as_bytes(),
        );
    }
    profond.extend_from_slice(b"trailer\n<< /Root 1 0 R /Size 20003 >>\n%%EOF\n");
    cas.push(("arbre profond", profond));
    cas.push((
        "nombre de pages mensonger",
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [] /Count 1000000 >>\nendobj\ntrailer\n<< /Root 1 0 R /Size 3 >>\n%%EOF\n".to_vec(),
    ));
    // Tableaux imbriqués en profondeur dans un objet.
    let mut tableaux = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R /X ".to_vec();
    tableaux.extend_from_slice(&b"[".repeat(100_000));
    tableaux.extend_from_slice(&b"]".repeat(100_000));
    tableaux.extend_from_slice(b" >>\nendobj\ntrailer\n<< /Root 1 0 R /Size 3 >>\n%%EOF\n");
    cas.push(("tableaux imbriqués", tableaux));
    for (nom, fichier) in cas {
        let limites = Limites {
            taille_fichier: 4 << 20,
            ..LIMITES
        };
        let issue = lancer(&fichier, &limites);
        borne(&issue, nom);
        if let Some(s) = issue.succes() {
            assert!(s.pages <= LIMITES.pages, "{nom}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Polyglottes, type annoncé, EICAR

#[test]
fn polyglottes_traites_selon_la_signature_a_l_offset_zero() {
    let pdf = Pdf::nouveau().octets();
    let propre_pdf = octets_sortie(&succes(&pdf, &LIMITES));
    // PDF suivi d'une archive ZIP et d'un exécutable : traité comme PDF, la suite disparaît.
    let polyglotte = [
        pdf.as_slice(),
        b"PK\x03\x04SECRET-ZIP",
        b"MZ\x90\0SECRET-EXE",
    ]
    .concat();
    let s = succes(&polyglotte, &LIMITES);
    assert_eq!(s.type_reel, TypeReel::Pdf);
    assert_eq!(octets_sortie(&s), propre_pdf);
    // PNG suivi d'un PDF complet : traité comme PNG, le PDF n'est jamais lu.
    let png = png_valide(16, 16, &[], &[]);
    let png_pdf = [png.as_slice(), pdf.as_slice()].concat();
    let s = succes(&png_pdf, &LIMITES);
    assert_eq!(s.type_reel, TypeReel::Png);
    assert_eq!(octets_sortie(&s), octets_sortie(&succes(&png, &LIMITES)));
    // JPEG suivi d'un PDF.
    let jpeg = jpeg_valide(16, 16, &[], &[]);
    let s = succes(&[jpeg.as_slice(), pdf.as_slice()].concat(), &LIMITES);
    assert_eq!(s.type_reel, TypeReel::Jpeg);
    // Un PDF caché derrière une autre signature ou du texte n'est jamais atteint.
    for fichier in [
        [b"PK\x03\x04".as_slice(), pdf.as_slice()].concat(),
        [b"<html><body>".as_slice(), pdf.as_slice()].concat(),
        [b"GIF89a".as_slice(), pdf.as_slice()].concat(),
        [b" ".as_slice(), pdf.as_slice()].concat(),
        [b"\x7fELF".as_slice(), pdf.as_slice()].concat(),
    ] {
        assert_eq!(erreur(&fichier, &LIMITES), CodeErreur::TypeNonAdmis);
    }
}

#[test]
fn le_type_est_celui_des_octets_jamais_celui_qu_on_annonce() {
    // Le worker ne reçoit ni nom, ni type annoncé : un PNG présenté comme « facture.pdf » est un
    // PNG, un PDF présenté comme « photo.jpg » est un PDF. Le superviseur compare le type
    // rendu à celui qui est annoncé (PR 4) et refuse l'écart.
    let png = png_valide(16, 16, &[], &[]);
    assert_eq!(succes(&png, &LIMITES).type_reel, TypeReel::Png);
    assert_eq!(
        succes(&Pdf::nouveau().octets(), &LIMITES).type_reel,
        TypeReel::Pdf
    );
    for (fichier, nom) in [
        (b"MZ\x90\0\x03\0\0\0 facture.pdf".to_vec(), "exécutable"),
        (b"\x7fELF\x02\x01\x01 photo.jpg".to_vec(), "ELF"),
        (b"#!/bin/sh\nrm -rf / # %PDF-".to_vec(), "script"),
        (b"RIFF\0\0\0\0WEBPVP8 ".to_vec(), "WebP"),
        (eicar(), "EICAR reconstitué"),
        (Vec::new(), "vide"),
    ] {
        assert_eq!(
            erreur(&fichier, &LIMITES),
            CodeErreur::TypeNonAdmis,
            "{nom}"
        );
    }
}

/// Le fichier de test d'antivirus n'est jamais écrit d'un seul tenant dans le dépôt : aucun
/// fichier du crate (sources, tests, semences de fuzzing) ne contient la chaîne complète.
#[test]
fn eicar_n_est_jamais_ecrit_tel_quel() {
    let chaine = eicar();
    assert_eq!(chaine.len(), 68);
    let mut dossiers = vec![Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()];
    let mut lus = 0;
    while let Some(d) = dossiers.pop() {
        for entree in fs::read_dir(&d).unwrap() {
            let chemin = entree.unwrap().path();
            if chemin.is_dir() {
                if chemin
                    .file_name()
                    .is_some_and(|n| n == "target" || n == "corpus" || n == "artifacts")
                {
                    continue;
                }
                dossiers.push(chemin);
            } else {
                let octets = fs::read(&chemin).unwrap();
                assert!(!contient(&octets, &chaine), "{}", chemin.display());
                lus += 1;
            }
        }
    }
    assert!(lus > 20, "fichiers parcourus : {lus}");
}
