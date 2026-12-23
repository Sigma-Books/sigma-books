//! Expéditeur et identifiant de message : lus dans les en-têtes, **indicatifs seulement**.
//!
//! `From` et `Message-ID` sont écrits par l'expéditeur : jamais une preuve d'identité, jamais une
//! autorisation (les verdicts SPF, DKIM et DMARC viennent du relais, hors de ce module). Ils ne
//! servent qu'à regrouper pour les limites et à reconnaître un rejeu.

/// Longueur maximale d'une adresse (RFC 5321) et de sa partie locale.
const ADRESSE_MAX: usize = 254;
const LOCAL_MAX: usize = 64;
/// Longueur maximale d'un identifiant de message (RFC 5322 : 998 par ligne ; borne Sigma).
const IDENTIFIANT_MAX: usize = 255;

/// Texte sans chaînes entre guillemets ni commentaires (`(…)`, imbriqués).
fn squelette(champ: &str) -> String {
    let mut sortie = String::with_capacity(champ.len());
    let (mut guillemets, mut echappe, mut commentaires) = (false, false, 0u32);
    for c in champ.chars() {
        if echappe {
            echappe = false;
        } else if (guillemets || commentaires > 0) && c == '\\' {
            echappe = true;
        } else if guillemets {
            guillemets = c != '"';
        } else if commentaires > 0 {
            match c {
                '(' => commentaires = commentaires.saturating_add(1),
                ')' => commentaires -= 1,
                _ => {}
            }
        } else if c == '"' {
            guillemets = true;
        } else if c == '(' {
            commentaires = 1;
        } else {
            sortie.push(c);
        }
    }
    sortie
}

const fn atome(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '!' | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '*'
                | '+'
                | '-'
                | '/'
                | '='
                | '?'
                | '^'
                | '_'
                | '`'
                | '{'
                | '|'
                | '}'
                | '~'
        )
}

fn etiquette(e: &str) -> bool {
    !e.is_empty()
        && e.len() <= 63
        && !e.starts_with('-')
        && !e.ends_with('-')
        && e.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Adresse normalisée (minuscules) du champ `From`, ou `None` si elle sort de la liste blanche :
/// ASCII, aucune citation, aucun commentaire, aucune adresse internationalisée (domaine en `xn--`).
pub(super) fn adresse(champ: &str) -> Option<String> {
    let sans = squelette(champ);
    // Plusieurs adresses (`a@x, b@y`), un groupe (`liste: a@x;`) ou plusieurs chevrons :
    // ambigu, donc absent (jamais « la dernière adresse »).
    if sans.matches('<').count() > 1 || sans.contains([',', ';', ':']) {
        return None;
    }
    let candidat = match sans.rfind('<') {
        Some(ouvrant) => {
            let reste = &sans[ouvrant + 1..];
            &reste[..reste.find('>')?]
        }
        None => sans.as_str(),
    }
    .trim();
    if candidat.len() > ADRESSE_MAX {
        return None;
    }
    let (local, domaine) = candidat.split_once('@')?;
    let domaine = domaine.to_ascii_lowercase();
    let local_valide = !local.is_empty()
        && local.len() <= LOCAL_MAX
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.chars().all(|c| atome(c) || c == '.');
    let domaine_valide = domaine.contains('.') && domaine.split('.').all(etiquette);
    (local_valide && domaine_valide).then(|| format!("{}@{domaine}", local.to_ascii_lowercase()))
}

/// Identifiant de message sans les chevrons, tel quel (la casse compte), s'il est en ASCII
/// imprimable sans blanc et de longueur bornée.
pub(super) fn identifiant(champ: &str) -> Option<String> {
    let sans = squelette(champ);
    let sans = sans.trim();
    let interieur = match sans.find('<') {
        Some(ouvrant) => {
            let reste = &sans[ouvrant + 1..];
            &reste[..reste.find('>')?]
        }
        None => sans,
    };
    let valide = !interieur.is_empty()
        && interieur.len() <= IDENTIFIANT_MAX
        && interieur
            .bytes()
            .all(|o| o.is_ascii_graphic() && o != b'<' && o != b'>');
    valide.then(|| interieur.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresse_forme_courante_et_decorations() {
        assert_eq!(
            adresse("Jean <Jean.Dupont@Exemple.ORG>").as_deref(),
            Some("jean.dupont@exemple.org")
        );
        assert_eq!(adresse("a@b.co").as_deref(), Some("a@b.co"));
        assert_eq!(
            adresse("\"x <evil@a.io>\" <ok@b.io>").as_deref(),
            Some("ok@b.io")
        );
        assert_eq!(
            adresse("ok@b.io (c'est <evil@a.io>)").as_deref(),
            Some("ok@b.io")
        );
        assert_eq!(adresse("o'brien+f@b.io").as_deref(), Some("o'brien+f@b.io"));
    }

    #[test]
    fn adresse_hors_liste_blanche() {
        for refus in [
            "",
            "sans-arobase",
            "a@b",
            "a@@b.io",
            "a b@c.io",
            ".a@c.io",
            "a..b@c.io",
            "a@-c.io",
            "\"a b\"@c.io",
            "a@c.io,d@e.io",
            "é@c.io",
            "a@é.io",
            "<a@c.io",
            "a\u{0}@c.io",
        ] {
            assert_eq!(adresse(refus), None, "{refus:?}");
        }
        assert_eq!(adresse(&format!("{}@c.io", "a".repeat(65))), None);
        // Plusieurs adresses : absent, jamais la dernière.
        assert_eq!(adresse("A <a@c.io>, B <b@c.io>"), None);
        assert_eq!(adresse("a@c.io, b@c.io"), None);
        assert_eq!(adresse("liste: a@c.io, b@c.io;"), None);
    }

    #[test]
    fn identifiant_borne_et_ascii() {
        assert_eq!(
            identifiant(" <abc.123@mx.exemple.org> ").as_deref(),
            Some("abc.123@mx.exemple.org")
        );
        assert_eq!(identifiant("abc@x").as_deref(), Some("abc@x"));
        assert_eq!(identifiant("<a b@x>"), None);
        assert_eq!(identifiant("<é@x>"), None);
        assert_eq!(identifiant("<>"), None);
        assert_eq!(identifiant(&format!("<{}>", "a".repeat(256))), None);
    }
}
