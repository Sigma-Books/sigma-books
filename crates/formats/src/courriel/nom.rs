//! Nom de fichier d'une pièce jointe : assaini, jamais utilisé comme chemin.
//!
//! Le nom vient de l'expéditeur (non fiable : traversée de chemin, caractères de contrôle, texte
//! bidirectionnel piégé, noms réservés de Windows, double extension). Il n'est qu'un **libellé**
//! (la pièce est rangée sous une clé opaque, ADR 0015) ; ce module le rend inoffensif à l'affichage
//! et à l'export. Limites assumées : pas de normalisation Unicode (NFC) ni de détection des
//! homoglyphes.

/// Caractères invisibles ou de mise en forme : retirés (bidirectionnels, largeur nulle, séparateurs
/// de ligne, étiquettes).
const fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
        | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// Noms de périphériques réservés de Windows (sans extension, casse ignorée).
fn reserve(souche: &str) -> bool {
    let majuscules = souche.to_ascii_uppercase();
    matches!(majuscules.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (majuscules.len() == 4
            && (majuscules.starts_with("COM") || majuscules.starts_with("LPT"))
            && majuscules.ends_with(|c: char| ('1'..='9').contains(&c)))
}

/// Nom assaini : dernier composant, sans caractère de contrôle ni invisible, sans caractère
/// interdit des systèmes de fichiers, sans point ni espace aux bords, extension **imposée**
/// (`extension`, déduite du contenu : celle de l'expéditeur est écartée), longueur bornée à
/// `max_octets` (UTF-8, coupée sur une frontière de caractère ; jamais moins que `piece.<ext>`,
/// le nom de repli). Jamais vide.
pub(super) fn assainir(brut: &str, extension: &str, max_octets: usize) -> String {
    let composant = brut.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut propre = String::with_capacity(composant.len().min(max_octets.saturating_mul(2)));
    let mut espace = false;
    for c in composant.chars() {
        if (c.is_control() && !c.is_whitespace()) || invisible(c) {
            continue;
        }
        if c.is_whitespace() {
            espace = true;
            continue;
        }
        if espace && !propre.is_empty() {
            propre.push(' ');
        }
        espace = false;
        propre.push(
            if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\u{FFFD}') {
                '_'
            } else {
                c
            },
        );
    }
    let propre = propre.trim_matches(|c: char| c == '.' || c == ' ');
    // L'extension de l'expéditeur est écartée : seule compte celle du contenu.
    let souche = match propre.rsplit_once('.') {
        Some((debut, ext))
            if (1..=8).contains(&ext.len()) && ext.bytes().all(|o| o.is_ascii_alphanumeric()) =>
        {
            debut
        }
        _ => propre,
    };
    let souche = souche.trim_matches(|c: char| c == '.' || c == ' ');
    let mut souche = if souche.is_empty() {
        "piece".to_owned()
    } else {
        souche.to_owned()
    };
    if reserve(&souche) {
        souche.push('_');
    }
    let reste = max_octets.saturating_sub(extension.len() + 1);
    let mut fin = souche.len().min(reste);
    while !souche.is_char_boundary(fin) {
        fin -= 1;
    }
    souche.truncate(fin);
    let souche = souche.trim_end_matches(['.', ' ']);
    let souche = if souche.is_empty() { "piece" } else { souche };
    format!("{souche}.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dernier_composant_et_extension_imposee() {
        assert_eq!(assainir("../../etc/passwd", "pdf", 100), "passwd.pdf");
        assert_eq!(
            assainir("C:\\Users\\x\\facture.exe", "pdf", 100),
            "facture.pdf"
        );
        assert_eq!(assainir("facture.pdf.exe", "pdf", 100), "facture.pdf.pdf");
        assert_eq!(assainir("photo.JPEG", "jpg", 100), "photo.jpg");
    }

    #[test]
    fn retire_controles_invisibles_et_interdits() {
        assert_eq!(
            assainir("a\u{0}b\u{202E}c\u{200B}d.pdf", "pdf", 100),
            "abcd.pdf"
        );
        assert_eq!(assainir("a<b>:\"|?*c", "pdf", 100), "a_b______c.pdf");
        assert_eq!(assainir("a \t\n  b", "pdf", 100), "a b.pdf");
    }

    #[test]
    fn jamais_vide_ni_cache_ni_reserve() {
        assert_eq!(assainir("", "png", 100), "piece.png");
        assert_eq!(assainir("...", "png", 100), "piece.png");
        assert_eq!(assainir(".bashrc", "png", 100), "bashrc.png");
        assert_eq!(assainir("nul.txt", "pdf", 100), "nul_.pdf");
        assert_eq!(assainir("COM1", "pdf", 100), "COM1_.pdf");
        assert_eq!(assainir("com0", "pdf", 100), "com0.pdf");
    }

    #[test]
    fn longueur_bornee_sur_une_frontiere_de_caractere() {
        let nom = assainir(&"é".repeat(300), "pdf", 21);
        assert!(nom.len() <= 21, "{nom}");
        assert!(nom.strip_suffix(".pdf").is_some());
        assert_eq!(assainir("abcdefghij", "pdf", 8), "abcd.pdf");
        assert_eq!(assainir("abc", "pdf", 2), "piece.pdf");
    }
}
