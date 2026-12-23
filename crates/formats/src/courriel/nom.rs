//! Nom de fichier d'une pièce jointe : assaini, jamais utilisé comme chemin.
//!
//! Le nom vient de l'expéditeur (non fiable : traversée de chemin, caractères de contrôle, texte
//! bidirectionnel piégé, noms réservés de Windows, double extension). Il n'est qu'un **libellé**
//! (la pièce est rangée sous une clé opaque, ADR 0015) ; ce module le rend inoffensif à l'affichage
//! et à l'export. Limites assumées : pas de normalisation Unicode (NFC) ni de détection des
//! homoglyphes.

/// Caractères invisibles ou de mise en forme : retirés (bidirectionnels, largeur nulle, séparateurs
/// de ligne, étiquettes, sélecteurs de variante, remplisseurs qui s'affichent comme du blanc).
const fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
        | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Premier segment (avant le premier point) réservé par Windows, casse ignorée : `NUL.a`
/// désigne le périphérique comme `NUL`.
fn reserve(souche: &str) -> bool {
    let segment = souche.split('.').next().unwrap_or_default();
    let majuscules = segment.trim_end().to_ascii_uppercase();
    matches!(majuscules.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (majuscules.len() == 4
            && (majuscules.starts_with("COM") || majuscules.starts_with("LPT"))
            && majuscules.ends_with(|c: char| ('1'..='9').contains(&c)))
}

/// `souche` coupée à `max` octets sur une frontière de caractère, sans point ni espace final.
fn tronquer(souche: &str, max: usize) -> String {
    let mut fin = souche.len().min(max);
    while !souche.is_char_boundary(fin) {
        fin -= 1;
    }
    souche
        .get(..fin)
        .unwrap_or_default()
        .trim_end_matches(['.', ' '])
        .to_owned()
}

/// Nom assaini : dernier composant, sans caractère de contrôle ni invisible, sans caractère
/// interdit des systèmes de fichiers, sans point ni espace aux bords, jamais commençant par
/// `=`, `+`, `-` ou `@` (formule dans un tableur à l'export CSV : préfixe `_`), noms réservés de
/// Windows neutralisés (`NUL` et `NUL.a`), longueur bornée à `max_octets` (UTF-8, coupée sur une
/// frontière de caractère ; jamais moins que `piece.<ext>`, le nom de repli). Jamais vide.
///
/// Avec `extension: Some(e)`, l'extension de l'expéditeur est **écartée** et remplacée par `e`
/// (déduite du contenu). Avec `None` (type inconnu : partie écartée), son extension simple est
/// conservée.
pub(super) fn assainir(brut: &str, extension: Option<&str>, max_octets: usize) -> String {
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
    let (souche, ext_expediteur) = match propre.rsplit_once('.') {
        Some((debut, ext))
            if (1..=8).contains(&ext.len()) && ext.bytes().all(|o| o.is_ascii_alphanumeric()) =>
        {
            (debut, Some(ext.to_ascii_lowercase()))
        }
        _ => (propre, None),
    };
    let ext = extension.map(str::to_owned).or(ext_expediteur);
    let souche = souche.trim_matches(|c: char| c == '.' || c == ' ');
    let mut souche = if souche.is_empty() {
        "piece".to_owned()
    } else {
        souche.to_owned()
    };
    if souche.starts_with(['=', '+', '-', '@']) {
        souche.insert(0, '_');
    }
    if reserve(&souche) {
        let fin_segment = souche.find('.').unwrap_or(souche.len());
        souche.insert(fin_segment, '_');
    }
    let reste = max_octets.saturating_sub(ext.as_ref().map_or(0, |e| e.len() + 1));
    souche = tronquer(&souche, reste);
    // La coupure peut produire un nom réservé (`nulabc` coupé à 3 octets) : contrôle refait.
    if reserve(&souche) {
        souche = tronquer(&format!("_{souche}"), reste);
    }
    let souche = if souche.is_empty() {
        "piece"
    } else {
        souche.as_str()
    };
    match ext {
        Some(e) => format!("{souche}.{e}"),
        None => souche.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dernier_composant_et_extension_imposee() {
        assert_eq!(assainir("../../etc/passwd", Some("pdf"), 100), "passwd.pdf");
        assert_eq!(
            assainir("C:\\Users\\x\\facture.exe", Some("pdf"), 100),
            "facture.pdf"
        );
        assert_eq!(
            assainir("facture.pdf.exe", Some("pdf"), 100),
            "facture.pdf.pdf"
        );
        assert_eq!(assainir("photo.JPEG", Some("jpg"), 100), "photo.jpg");
    }

    #[test]
    fn retire_controles_invisibles_et_interdits() {
        assert_eq!(
            assainir("a\u{0}b\u{202E}c\u{200B}d.pdf", Some("pdf"), 100),
            "abcd.pdf"
        );
        assert_eq!(assainir("a<b>:\"|?*c", Some("pdf"), 100), "a_b______c.pdf");
        assert_eq!(assainir("a \t\n  b", Some("pdf"), 100), "a b.pdf");
    }

    #[test]
    fn jamais_vide_ni_cache_ni_reserve() {
        assert_eq!(assainir("", Some("png"), 100), "piece.png");
        assert_eq!(assainir("...", Some("png"), 100), "piece.png");
        assert_eq!(assainir(".bashrc", Some("png"), 100), "bashrc.png");
        assert_eq!(assainir("nul.txt", Some("pdf"), 100), "nul_.pdf");
        assert_eq!(assainir("COM1", Some("pdf"), 100), "COM1_.pdf");
        assert_eq!(assainir("com0", Some("pdf"), 100), "com0.pdf");
    }

    #[test]
    fn reserves_neutralises_meme_avec_un_point() {
        assert_eq!(assainir("NUL.a", Some("pdf"), 100), "NUL_.pdf");
        assert_eq!(assainir("nul.a.b", Some("pdf"), 100), "nul_.a.pdf");
        assert_eq!(assainir("aux.txt", None, 100), "aux_.txt");
        assert_eq!(assainir("lpt9.x.y", Some("png"), 100), "lpt9_.x.png");
    }

    #[test]
    fn formules_de_tableur_neutralisees() {
        for brut in ["=2+2.pdf", "+cmd.pdf", "-1.pdf", "@SUM(A1).pdf", "\t=x.pdf"] {
            assert!(assainir(brut, Some("pdf"), 100).starts_with('_'), "{brut}");
        }
        assert_eq!(assainir("a=b.pdf", Some("pdf"), 100), "a=b.pdf");
    }

    #[test]
    fn remplisseurs_invisibles_retires() {
        assert_eq!(
            assainir("a\u{3164}\u{FE0F}\u{2800}\u{FFA0}b.pdf", Some("pdf"), 100),
            "ab.pdf"
        );
    }

    #[test]
    fn sans_extension_imposee_garde_l_extension_simple() {
        assert_eq!(assainir("Archive.ZIP", None, 100), "Archive.zip");
        assert_eq!(assainir("sans-extension", None, 100), "sans-extension");
        assert_eq!(assainir("../x.tar.gz", None, 100), "x.tar.gz");
    }

    #[test]
    fn coupure_qui_produirait_un_nom_reserve() {
        // `nulabc` coupé à 3 octets donnerait `nul` : réservé.
        assert_eq!(assainir("nulabc", Some("pdf"), 7), "_nu.pdf");
        assert_eq!(assainir("auxabc", None, 3), "_au");
        assert!(!reserve("_nu"));
    }

    #[test]
    fn longueur_bornee_sur_une_frontiere_de_caractere() {
        let nom = assainir(&"é".repeat(300), Some("pdf"), 21);
        assert!(nom.len() <= 21, "{nom}");
        assert!(nom.strip_suffix(".pdf").is_some());
        assert_eq!(assainir("abcdefghij", Some("pdf"), 8), "abcd.pdf");
        assert_eq!(assainir("abc", Some("pdf"), 2), "piece.pdf");
    }
}
