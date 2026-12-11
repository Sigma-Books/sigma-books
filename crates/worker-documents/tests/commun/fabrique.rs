//! Fabrique de fichiers **synthétiques** pour les tests (aucune donnée réelle, aucun document de
//! tiers) : PNG et JPEG décodables, PDF construits à la main, bombes, polyglottes. Les motifs
//! « secrets » (`SECRET-…`) servent à vérifier que **rien** du fichier source ne survit à la
//! rasterisation, hors les pixels.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::many_single_char_names,
    clippy::trivially_copy_pass_by_ref
)]

/// CRC-32 d'un bloc PNG.
pub fn crc32(octets: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for o in octets {
        crc ^= u32::from(*o);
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

pub fn bloc_png(type_bloc: &[u8; 4], donnees: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    o.extend_from_slice(&u32::try_from(donnees.len()).unwrap().to_be_bytes());
    o.extend_from_slice(type_bloc);
    o.extend_from_slice(donnees);
    let mut pour_crc = type_bloc.to_vec();
    pour_crc.extend_from_slice(donnees);
    o.extend_from_slice(&crc32(&pour_crc).to_be_bytes());
    o
}

/// PNG RVB 8 bits décodable, au motif en dégradé ; `blocs` sont insérés après l'en-tête,
/// `suite` est ajouté après `IEND`.
pub fn png_valide(largeur: u32, hauteur: u32, blocs: &[Vec<u8>], suite: &[u8]) -> Vec<u8> {
    let mut base = Vec::new();
    {
        let mut e = png::Encoder::new(&mut base, largeur, hauteur);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().unwrap();
        let mut pixels = Vec::new();
        for y in 0..hauteur {
            for x in 0..largeur {
                pixels.extend_from_slice(&[
                    u8::try_from(x % 256).unwrap(),
                    u8::try_from(y % 256).unwrap(),
                    128,
                ]);
            }
        }
        w.write_image_data(&pixels).unwrap();
    }
    // 8 octets de signature + bloc IHDR de 25 octets.
    let mut o = base[..33].to_vec();
    for b in blocs {
        o.extend_from_slice(b);
    }
    o.extend_from_slice(&base[33..]);
    o.extend_from_slice(suite);
    o
}

/// PNG RGBA 8 bits uniforme (pour la composition sur blanc).
pub fn png_rgba(largeur: u32, hauteur: u32, pixel: [u8; 4]) -> Vec<u8> {
    let mut base = Vec::new();
    {
        let mut e = png::Encoder::new(&mut base, largeur, hauteur);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().unwrap();
        let pixels: Vec<u8> = (0..largeur * hauteur).flat_map(|_| pixel).collect();
        w.write_image_data(&pixels).unwrap();
    }
    base
}

/// Blocs auxiliaires PNG porteurs de métadonnées « secrètes ».
pub fn blocs_png_secrets() -> Vec<Vec<u8>> {
    vec![
        bloc_png(b"tEXt", b"Comment\0SECRET-TEXTE-PNG"),
        bloc_png(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0SECRET-XMP-PNG"),
        bloc_png(b"eXIf", b"MM\0*SECRET-EXIF-PNG-GPS"),
        bloc_png(b"tIME", &[0x07, 0xEA, 12, 11, 9, 0, 0]),
    ]
}

struct Bits {
    octets: Vec<u8>,
    courant: u8,
    n: u8,
}

impl Bits {
    fn nouveau() -> Self {
        Self {
            octets: Vec::new(),
            courant: 0,
            n: 0,
        }
    }
    fn bit(&mut self, b: u8) {
        self.courant = (self.courant << 1) | (b & 1);
        self.n += 1;
        if self.n == 8 {
            self.octets.push(self.courant);
            if self.courant == 0xFF {
                self.octets.push(0);
            }
            self.courant = 0;
            self.n = 0;
        }
    }
    fn valeur(&mut self, v: u32, n: u8) {
        for i in (0..n).rev() {
            self.bit(u8::try_from((v >> i) & 1).unwrap());
        }
    }
    fn finir(mut self) -> Vec<u8> {
        while self.n != 0 {
            self.bit(1);
        }
        self.octets
    }
}

fn segment(marqueur: u8, contenu: &[u8]) -> Vec<u8> {
    let mut o = vec![0xFF, marqueur];
    o.extend_from_slice(&u16::try_from(contenu.len() + 2).unwrap().to_be_bytes());
    o.extend_from_slice(contenu);
    o
}

/// JPEG de base (YCbCr, un échantillon par composante) **uniforme**, décodable. `segments` sont
/// des segments `APPn` ou `COM` (marqueur, contenu) insérés après `SOI` ; `suite` suit `EOI`.
pub fn jpeg_valide(
    largeur: u16,
    hauteur: u16,
    segments: &[(u8, Vec<u8>)],
    suite: &[u8],
) -> Vec<u8> {
    let mut o = vec![0xFF, 0xD8];
    for (m, c) in segments {
        o.extend_from_slice(&segment(*m, c));
    }
    o.extend_from_slice(&segment(0xDB, &[&[0u8][..], &[8u8; 64]].concat()));
    let mut sof = vec![8];
    sof.extend_from_slice(&hauteur.to_be_bytes());
    sof.extend_from_slice(&largeur.to_be_bytes());
    sof.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    o.extend_from_slice(&segment(0xC0, &sof));
    // DC : deux codes de longueur 2 (catégories 0 et 7) ; AC : un code de longueur 1 (fin de bloc).
    let mut dc = vec![0x00];
    dc.extend_from_slice(&[0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    dc.extend_from_slice(&[0, 7]);
    o.extend_from_slice(&segment(0xC4, &dc));
    let mut ac = vec![0x10];
    ac.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    ac.push(0);
    o.extend_from_slice(&segment(0xC4, &ac));
    o.extend_from_slice(&segment(0xDA, &[3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0]));
    let mcus = usize::from(largeur.div_ceil(8)) * usize::from(hauteur.div_ceil(8));
    let mut bits = Bits::nouveau();
    for i in 0..mcus {
        // Luminance : première MCU, différence +72 (catégorie 7) ; sinon 0.
        if i == 0 {
            bits.valeur(0b01, 2);
            bits.valeur(72, 7);
        } else {
            bits.valeur(0b00, 2);
        }
        bits.valeur(0, 1); // fin de bloc
        for _ in 0..2 {
            bits.valeur(0b00, 2);
            bits.valeur(0, 1);
        }
    }
    o.extend_from_slice(&bits.finir());
    o.extend_from_slice(&[0xFF, 0xD9]);
    o.extend_from_slice(suite);
    o
}

/// Segments `APPn` « secrets » : EXIF avec GPS, XMP, commentaire.
pub fn segments_jpeg_secrets() -> Vec<(u8, Vec<u8>)> {
    vec![
        (0xE1, b"Exif\0\0MM\0*SECRET-EXIF-JPEG-GPS".to_vec()),
        (
            0xE1,
            b"http://ns.adobe.com/xap/1.0/\0SECRET-XMP-JPEG".to_vec(),
        ),
        (0xFE, b"SECRET-COMMENTAIRE-JPEG".to_vec()),
    ]
}

/// Constructeur de PDF minimal : catalogue (1), arbre des pages (2), pages (3 à 2+n), un
/// contenu partagé (3+n), puis les objets supplémentaires (4+n, …).
pub struct Pdf {
    pub pages: usize,
    pub media_box: String,
    pub ressources: String,
    pub catalogue: String,
    pub page: String,
    pub contenu: Vec<u8>,
    pub filtre_contenu: String,
    pub extras: Vec<Vec<u8>>,
    pub trailer: String,
}

impl Pdf {
    pub fn nouveau() -> Self {
        Self {
            pages: 1,
            media_box: "[0 0 595 842]".to_owned(),
            ressources:
                "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"
                    .to_owned(),
            catalogue: String::new(),
            page: String::new(),
            contenu: b"BT /F1 24 Tf 72 700 Td (Facture de test) Tj ET 0 0 1 rg 100 100 200 50 re f"
                .to_vec(),
            filtre_contenu: String::new(),
            extras: Vec::new(),
            trailer: String::new(),
        }
    }

    /// Numéro du premier objet supplémentaire.
    pub fn premier_extra(&self) -> usize {
        4 + self.pages
    }

    pub fn octets(&self) -> Vec<u8> {
        let n = self.pages;
        let mut objets: Vec<Vec<u8>> = Vec::new();
        objets.push(format!("<< /Type /Catalog /Pages 2 0 R {} >>", self.catalogue).into_bytes());
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
        objets
            .push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).into_bytes());
        for _ in 0..n {
            objets.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox {} /Resources {} /Contents {} 0 R {} >>",
                    self.media_box,
                    self.ressources,
                    3 + n,
                    self.page
                )
                .into_bytes(),
            );
        }
        let mut flux = format!(
            "<< /Length {} {} >>\nstream\n",
            self.contenu.len(),
            self.filtre_contenu
        )
        .into_bytes();
        flux.extend_from_slice(&self.contenu);
        flux.extend_from_slice(b"\nendstream");
        objets.push(flux);
        objets.extend(self.extras.iter().cloned());
        let mut o = b"%PDF-1.7\n".to_vec();
        let mut positions = Vec::new();
        for (i, contenu) in objets.iter().enumerate() {
            positions.push(o.len());
            o.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            o.extend_from_slice(contenu);
            o.extend_from_slice(b"\nendobj\n");
        }
        let debut_xref = o.len();
        o.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objets.len() + 1).as_bytes(),
        );
        for p in positions {
            o.extend_from_slice(format!("{p:010} 00000 n \n").as_bytes());
        }
        o.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R {} >>\nstartxref\n{debut_xref}\n%%EOF\n",
                objets.len() + 1,
                self.trailer
            )
            .as_bytes(),
        );
        o
    }
}

/// Flux zlib qui se décompresse en `n` espaces (octet 0x20), fabriqué **à la main** (bloc à
/// codes fixes : un littéral puis des répétitions de 258 octets à distance 1, 13 bits chacune,
/// soit un rapport de 160 pour 1). Aucune bibliothèque de compression.
pub fn bombe_zlib(n: u64) -> Vec<u8> {
    struct Flux {
        octets: Vec<u8>,
        courant: u32,
        n: u32,
    }
    impl Flux {
        /// Bits écrits de poids faible en premier (en-têtes, valeurs).
        fn lsb(&mut self, v: u32, nb: u32) {
            for i in 0..nb {
                self.pousser((v >> i) & 1);
            }
        }
        /// Codes de Huffman : poids fort en premier.
        fn msb(&mut self, v: u32, nb: u32) {
            for i in (0..nb).rev() {
                self.pousser((v >> i) & 1);
            }
        }
        fn pousser(&mut self, b: u32) {
            self.courant |= b << self.n;
            self.n += 1;
            if self.n == 8 {
                self.octets.push(u8::try_from(self.courant).unwrap());
                self.courant = 0;
                self.n = 0;
            }
        }
    }
    assert!(n >= 1);
    let repetitions = (n - 1) / 258;
    let reste = (n - 1) % 258;
    let mut f = Flux {
        octets: vec![0x78, 0x01],
        courant: 0,
        n: 0,
    };
    f.lsb(1, 1); // dernier bloc
    f.lsb(1, 2); // codes fixes
    f.msb(0x30 + 0x20, 8); // littéral 0x20
    for _ in 0..repetitions {
        f.msb(0xC0 + 5, 8); // longueur 258 (symbole 285)
        f.msb(0, 5); // distance 1
    }
    // Reste (moins de 258) : des littéraux, au plus 257 de 8 bits.
    for _ in 0..reste {
        f.msb(0x30 + 0x20, 8);
    }
    f.msb(0, 7); // fin de bloc
    while f.n != 0 {
        f.pousser(0);
    }
    // Somme de Adler-32 en forme fermée pour n octets valant 32.
    let n128 = u128::from(n);
    let a = (1 + 32 * n128) % 65_521;
    let b = (n128 + 32 * n128 * (n128 + 1) / 2) % 65_521;
    let mut o = f.octets;
    o.extend_from_slice(&u32::try_from((b << 16) | a).unwrap().to_be_bytes());
    o
}

/// Fichier de test d'un antivirus (EICAR), **reconstitué à l'exécution** : la chaîne n'est
/// jamais écrite d'un seul tenant dans le dépôt.
pub fn eicar() -> Vec<u8> {
    let parties: [&[u8]; 4] = [
        b"X5O!P%@AP[4\\PZX5",
        b"4(P^)7CC)7}$EICAR-STANDARD-",
        b"ANTIVIRUS-TEST-FILE!",
        b"$H+H*",
    ];
    parties.concat()
}
