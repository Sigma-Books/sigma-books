//! Décodages de transfert d'une partie (RFC 2045 §6) : base64 et quoted-printable, **bornés en
//! sortie**. Aucune allocation au-delà de la borne, quelle que soit l'entrée.

/// Échec d'un décodage de transfert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Echec {
    /// La sortie dépasserait la borne.
    TropGrand,
    /// Le contenu n'est pas du codage annoncé.
    Illisible,
}

/// Valeur d'un chiffre base64 (alphabet standard) ; `None` hors alphabet.
const fn sextet(octet: u8) -> Option<u8> {
    match octet {
        b'A'..=b'Z' => Some(octet - b'A'),
        b'a'..=b'z' => Some(octet - b'a' + 26),
        b'0'..=b'9' => Some(octet - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Décode du base64 MIME : les blancs (retours à la ligne compris) sont ignorés, le premier `=`
/// termine le contenu, tout autre octet hors alphabet est une erreur.
///
/// Si `tronquer` est vrai, la lecture s'arrête sans erreur dès que `max` octets sont produits
/// (lecture d'une signature) ; sinon, dépasser `max` est [`Echec::TropGrand`].
pub(super) fn base64(entree: &[u8], max: usize, tronquer: bool) -> Result<Vec<u8>, Echec> {
    let mut sortie = Vec::with_capacity(max.min(entree.len() / 4 * 3 + 3));
    let mut accu: u32 = 0;
    let mut bits: u8 = 0;
    let mut chiffres: usize = 0;
    for &octet in entree {
        if octet.is_ascii_whitespace() {
            continue;
        }
        if octet == b'=' {
            break;
        }
        let valeur = sextet(octet).ok_or(Echec::Illisible)?;
        chiffres += 1;
        accu = (accu << 6) | u32::from(valeur);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            let produit = u8::try_from((accu >> bits) & 0xFF).map_err(|_| Echec::Illisible)?;
            if sortie.len() == max {
                return if tronquer {
                    Ok(sortie)
                } else {
                    Err(Echec::TropGrand)
                };
            }
            sortie.push(produit);
            accu &= (1 << bits) - 1;
        }
    }
    // Un seul chiffre restant ne représente aucun octet : contenu tronqué ou corrompu.
    if chiffres % 4 == 1 {
        return Err(Echec::Illisible);
    }
    Ok(sortie)
}

const fn hexa(octet: u8) -> Option<u8> {
    match octet {
        b'0'..=b'9' => Some(octet - b'0'),
        b'A'..=b'F' => Some(octet - b'A' + 10),
        b'a'..=b'f' => Some(octet - b'a' + 10),
        _ => None,
    }
}

/// Octet désigné par `=XY` au début de `reste` (`reste[0]` est le `=`).
pub(super) fn hexa_double(reste: &[u8]) -> Option<u8> {
    let haut = hexa(*reste.get(1)?)?;
    let bas = hexa(*reste.get(2)?)?;
    Some((haut << 4) | bas)
}

/// Décode du quoted-printable : `=XY` donne un octet, `=` en fin de ligne est une coupure
/// douce, un `=` mal formé est conservé tel quel (lecture tolérante). Sortie bornée par `max`.
pub(super) fn quoted_printable(
    entree: &[u8],
    max: usize,
    tronquer: bool,
) -> Result<Vec<u8>, Echec> {
    let mut sortie = Vec::with_capacity(max.min(entree.len()));
    let mut i = 0;
    while i < entree.len() {
        let octet = entree[i];
        let (produit, avance) = if octet == b'=' {
            let reste = &entree[i..];
            if let Some(valeur) = hexa_double(reste) {
                (Some(valeur), 3)
            } else if reste.starts_with(b"=\r\n") {
                (None, 3)
            } else if reste.starts_with(b"=\n") {
                (None, 2)
            } else {
                (Some(b'='), 1)
            }
        } else {
            (Some(octet), 1)
        };
        if let Some(produit) = produit {
            if sortie.len() == max {
                return if tronquer {
                    Ok(sortie)
                } else {
                    Err(Echec::TropGrand)
                };
            }
            sortie.push(produit);
        }
        i += avance;
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_ignore_les_blancs_et_le_bourrage() {
        assert_eq!(base64(b"aGVs\r\nbG8=", 100, false), Ok(b"hello".to_vec()));
        assert_eq!(
            base64(b"aGVsbG8gd29ybGQ", 100, false),
            Ok(b"hello world".to_vec())
        );
        assert_eq!(base64(b"", 100, false), Ok(Vec::new()));
    }

    #[test]
    fn base64_refuse_hors_alphabet_et_chiffre_isole() {
        assert_eq!(base64(b"aGV*", 100, false), Err(Echec::Illisible));
        assert_eq!(base64(b"aGVsb", 100, false), Err(Echec::Illisible));
    }

    #[test]
    fn base64_borne_la_sortie() {
        assert_eq!(base64(b"aGVsbG8=", 4, false), Err(Echec::TropGrand));
        assert_eq!(base64(b"aGVsbG8=", 5, false), Ok(b"hello".to_vec()));
        assert_eq!(base64(b"aGVsbG8=", 3, true), Ok(b"hel".to_vec()));
    }

    #[test]
    fn quoted_printable_decode_et_tolere() {
        assert_eq!(
            quoted_printable(b"a=3Db=\r\nc=\nd=ZZ=", 100, false),
            Ok(b"a=bcd=ZZ=".to_vec())
        );
        assert_eq!(quoted_printable(b"abcdef", 3, false), Err(Echec::TropGrand));
        assert_eq!(quoted_printable(b"abcdef", 3, true), Ok(b"abc".to_vec()));
    }
}
