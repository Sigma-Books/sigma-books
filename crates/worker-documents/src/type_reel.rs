//! Type **réel** d'un fichier, d'après sa signature (Fondations §3.8 ; menace F4.4).
//!
//! Ni l'extension, ni le nom, ni le type annoncé par le client ne comptent. La signature est
//! lue à l'offset 0 seulement (comme Dolibarr `isRealPdf`, `htdocs/core/lib/files.lib.php:2594-2618`,
//! et comme la route de dépôt de `api`) : un fichier qui ne commence pas par la signature, dont
//! un polyglotte qui cacherait un PDF derrière un autre contenu, n'est pas du type.

/// Type admis d'un document déposé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeReel {
    /// PDF (`%PDF-`).
    Pdf,
    /// JPEG (`FF D8 FF`).
    Jpeg,
    /// PNG (`89 50 4E 47 0D 0A 1A 0A`).
    Png,
}

/// Signatures, dans l'ordre d'essai : aucune n'est le préfixe d'une autre.
const SIGNATURES: [(&[u8], TypeReel); 3] = [
    (b"%PDF-", TypeReel::Pdf),
    (&[0xFF, 0xD8, 0xFF], TypeReel::Jpeg),
    (
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        TypeReel::Png,
    ),
];

impl TypeReel {
    /// Valeur numérique dans le message (stable).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Pdf => 1,
            Self::Jpeg => 2,
            Self::Png => 3,
        }
    }

    /// Type d'après sa valeur numérique.
    #[must_use]
    pub const fn depuis_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Pdf),
            2 => Some(Self::Jpeg),
            3 => Some(Self::Png),
            _ => None,
        }
    }

    /// Type MIME.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }

    /// Le type est-il une image (une page, aucune rasterisation) ?
    #[must_use]
    pub const fn est_image(self) -> bool {
        !matches!(self, Self::Pdf)
    }
}

/// Type réel d'un fichier d'après ses premiers octets ; `None` pour tout autre contenu.
#[must_use]
pub fn detecter(octets: &[u8]) -> Option<TypeReel> {
    SIGNATURES
        .iter()
        .find(|(signature, _)| octets.starts_with(signature))
        .map(|(_, type_reel)| *type_reel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_reconnues() {
        assert_eq!(detecter(b"%PDF-1.7\n..."), Some(TypeReel::Pdf));
        assert_eq!(
            detecter(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10]),
            Some(TypeReel::Jpeg)
        );
        assert_eq!(
            detecter(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            Some(TypeReel::Png)
        );
    }

    #[test]
    fn autres_contenus_refuses() {
        for refuse in [
            &b""[..],
            b"%PDF",
            b" %PDF-1.7",
            b"\n%PDF-1.7",
            b"MZ\x90\0\x03\0\0\0",
            b"\x7fELF\x02\x01\x01",
            b"<html><body>%PDF-1.7",
            b"<?xml version=\"1.0\"?><svg/>",
            b"GIF89a",
            b"PK\x03\x04",
            b"\xFF\xD8",
            b"\x89PNG\r\n\x1a",
            b"II*\0",
            b"Rar!\x1a\x07",
        ] {
            assert_eq!(detecter(refuse), None, "{refuse:?}");
        }
    }

    #[test]
    fn le_nom_et_le_type_annonce_ne_comptent_pas() {
        // Un exécutable « nommé » facture.pdf n'est pas un PDF ; seul le contenu compte, et la
        // fonction ne reçoit d'ailleurs aucun nom.
        assert_eq!(detecter(b"MZ\x90\0 facture.pdf"), None);
    }

    #[test]
    fn polyglotte_traite_selon_sa_signature_reelle() {
        // Un fichier qui commence comme un PNG mais contient `%PDF-` plus loin est un PNG.
        let mut octets = b"\x89PNG\r\n\x1a\n".to_vec();
        octets.extend_from_slice(b"%PDF-1.7");
        assert_eq!(detecter(&octets), Some(TypeReel::Png));
        // Un fichier qui commence comme un PDF mais contient la signature JPEG plus loin : PDF.
        let mut octets = b"%PDF-1.4\n".to_vec();
        octets.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0]);
        assert_eq!(detecter(&octets), Some(TypeReel::Pdf));
    }

    #[test]
    fn codes_numeriques_aller_retour() {
        for t in [TypeReel::Pdf, TypeReel::Jpeg, TypeReel::Png] {
            assert_eq!(TypeReel::depuis_code(t.code()), Some(t));
        }
        assert_eq!(TypeReel::depuis_code(0), None);
        assert_eq!(TypeReel::depuis_code(4), None);
        assert!(!TypeReel::Pdf.est_image());
        assert!(TypeReel::Png.est_image());
        assert_eq!(TypeReel::Pdf.mime(), "application/pdf");
    }
}
