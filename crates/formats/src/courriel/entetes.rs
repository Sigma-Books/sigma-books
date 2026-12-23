//! En-têtes d'une partie : lecture bornée, paramètres de `Content-Type` et de
//! `Content-Disposition` (RFC 2045 §5, RFC 2231), mots codés (RFC 2047).
//!
//! Seuls les champs utiles sont conservés ; **tous** les champs sont comptés et bornés. Une valeur
//! est une donnée non fiable : rien n'est interprété, rien n'est exécuté.

use std::collections::BTreeMap;

use encoding_rs::Encoding;

use super::Refus;
use super::codage::hexa_double;

/// Nombre maximal de paramètres lus dans un champ (le reste est ignoré).
const PARAMETRES_MAX: usize = 32;
/// Nombre maximal de segments d'un paramètre continué (RFC 2231 §3).
const SEGMENTS_MAX: usize = 32;

/// Champs conservés d'une partie (première occurrence ; `From` en double est ambigu).
#[derive(Debug, Default)]
pub(super) struct Entetes {
    pub from: Option<String>,
    pub from_ambigu: bool,
    pub message_id: Option<String>,
    pub type_contenu: Option<String>,
    pub disposition: Option<String>,
    pub codage: Option<String>,
    /// Présence d'un `Content-ID` (image référencée par le corps HTML).
    pub content_id: bool,
}

/// Fin de ligne retirée : `\n`, avec un `\r` précédent éventuel.
fn sans_fin_de_ligne(ligne: &[u8]) -> &[u8] {
    let ligne = ligne.strip_suffix(b"\n").unwrap_or(ligne);
    ligne.strip_suffix(b"\r").unwrap_or(ligne)
}

/// Lit les en-têtes au début de `donnees` ; rend les champs et le corps qui suit.
///
/// Les en-têtes se terminent à la première ligne vide, ou à la première ligne qui n'est ni une
/// continuation ni de la forme `nom: valeur` (lecture tolérante : le reste est le corps).
pub(super) fn lire(
    donnees: &[u8],
    taille_max: usize,
    nombre_max: usize,
) -> Result<(Entetes, &[u8]), Refus> {
    let mut entetes = Entetes::default();
    let mut champ: Option<(String, Vec<u8>)> = None;
    let mut nombre = 0usize;
    let mut octets = 0usize;
    let mut pos = 0usize;
    let mut corps_debut = donnees.len();
    while pos < donnees.len() {
        let reste = &donnees[pos..];
        let longueur = reste
            .iter()
            .position(|&o| o == b'\n')
            .map_or(reste.len(), |n| n + 1);
        let ligne = sans_fin_de_ligne(&reste[..longueur]);
        let suivant = pos + longueur;
        octets += longueur;
        if octets > taille_max {
            return Err(Refus::EntetesTropGrands);
        }
        if ligne.is_empty() {
            corps_debut = suivant;
            break;
        }
        if ligne[0] == b' ' || ligne[0] == b'\t' {
            // Continuation : sans champ en cours, la ligne est ignorée.
            if let Some((_, valeur)) = champ.as_mut() {
                valeur.push(b' ');
                valeur.extend_from_slice(ligne);
            }
        } else if let Some(deux_points) = ligne.iter().position(|&o| o == b':') {
            let nom = &ligne[..deux_points];
            if nom.is_empty() || !nom.iter().all(|&o| o.is_ascii_graphic()) {
                corps_debut = pos;
                break;
            }
            nombre += 1;
            if nombre > nombre_max {
                return Err(Refus::EntetesTropGrands);
            }
            retenir(&mut entetes, champ.take());
            let nom = String::from_utf8_lossy(nom).to_ascii_lowercase();
            champ = Some((nom, ligne[deux_points + 1..].to_vec()));
        } else {
            corps_debut = pos;
            break;
        }
        pos = suivant;
    }
    retenir(&mut entetes, champ.take());
    Ok((entetes, donnees.get(corps_debut..).unwrap_or_default()))
}

fn retenir(entetes: &mut Entetes, champ: Option<(String, Vec<u8>)>) {
    let Some((nom, valeur)) = champ else {
        return;
    };
    let valeur = String::from_utf8_lossy(&valeur).trim().to_owned();
    let place = match nom.as_str() {
        "from" => {
            if entetes.from.is_some() {
                entetes.from_ambigu = true;
            }
            &mut entetes.from
        }
        "message-id" => &mut entetes.message_id,
        "content-type" => &mut entetes.type_contenu,
        "content-disposition" => &mut entetes.disposition,
        "content-transfer-encoding" => &mut entetes.codage,
        "content-id" => {
            entetes.content_id = true;
            return;
        }
        _ => return,
    };
    if place.is_none() {
        *place = Some(valeur);
    }
}

/// Valeur principale (en minuscules) et paramètres d'un champ structuré.
#[derive(Debug, Default)]
pub(super) struct Structure {
    pub valeur: String,
    pub parametres: BTreeMap<String, String>,
}

/// Découpe sur les `;` hors guillemets.
fn decouper_points_virgules(texte: &str) -> Vec<&str> {
    let mut morceaux = Vec::new();
    let (mut debut, mut guillemets, mut echappe) = (0, false, false);
    for (i, c) in texte.char_indices() {
        if echappe {
            echappe = false;
        } else if guillemets && c == '\\' {
            echappe = true;
        } else if c == '"' {
            guillemets = !guillemets;
        } else if c == ';' && !guillemets {
            morceaux.push(&texte[debut..i]);
            debut = i + 1;
        }
    }
    morceaux.push(&texte[debut..]);
    morceaux
}

/// Valeur d'un paramètre : retire les guillemets et les échappements.
fn valeur_parametre(brut: &str) -> String {
    let brut = brut.trim();
    let Some(interieur) = brut.strip_prefix('"') else {
        return brut.to_owned();
    };
    let mut sortie = String::new();
    let mut echappe = false;
    for c in interieur.chars() {
        if echappe {
            sortie.push(c);
            echappe = false;
        } else if c == '\\' {
            echappe = true;
        } else if c == '"' {
            break;
        } else {
            sortie.push(c);
        }
    }
    sortie
}

/// Décode `%XX` d'un paramètre étendu (RFC 2231 §4) en octets.
fn pourcent(texte: &str) -> Vec<u8> {
    let octets = texte.as_bytes();
    let mut sortie = Vec::with_capacity(octets.len());
    let mut i = 0;
    while i < octets.len() {
        if octets[i] == b'%'
            && let Some(valeur) = hexa_double(&octets[i..])
        {
            sortie.push(valeur);
            i += 3;
            continue;
        }
        sortie.push(octets[i]);
        i += 1;
    }
    sortie
}

/// Octets lus dans un jeu de caractères annoncé ; un jeu inconnu se lit comme de l'UTF-8.
fn en_texte(octets: &[u8], jeu: &str) -> String {
    let encodage = Encoding::for_label(jeu.trim().as_bytes()).unwrap_or(encoding_rs::UTF_8);
    encodage.decode_without_bom_handling(octets).0.into_owned()
}

/// Lit un champ structuré (`Content-Type`, `Content-Disposition`), RFC 2231 comprise.
pub(super) fn structure(champ: &str) -> Structure {
    let mut morceaux = decouper_points_virgules(champ).into_iter();
    let valeur = morceaux
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let mut simples = BTreeMap::new();
    let mut etendus: BTreeMap<String, String> = BTreeMap::new();
    // base -> (rang -> (segment, codé en pourcentage))
    let mut continues: BTreeMap<String, BTreeMap<usize, (String, bool)>> = BTreeMap::new();
    for morceau in morceaux.take(PARAMETRES_MAX) {
        let Some((nom, brut)) = morceau.split_once('=') else {
            continue;
        };
        let nom = nom.trim().to_ascii_lowercase();
        let brut = valeur_parametre(brut);
        let segment = |rang: &str| rang.parse::<usize>().ok().filter(|r| *r < SEGMENTS_MAX);
        if let Some(base) = nom.strip_suffix('*') {
            match base.rsplit_once('*') {
                // `nom*N*` : segment N codé.
                Some((base, rang)) => {
                    if let Some(rang) = segment(rang) {
                        let segments = continues.entry(base.to_owned()).or_default();
                        segments.insert(rang, (brut, true));
                    }
                }
                // `nom*` : valeur étendue complète.
                None => {
                    etendus.insert(base.to_owned(), brut);
                }
            }
        } else if let Some((base, rang)) = nom.rsplit_once('*') {
            // `nom*N` : segment N non codé.
            if let Some(rang) = segment(rang) {
                let segments = continues.entry(base.to_owned()).or_default();
                segments.insert(rang, (brut, false));
            }
        } else {
            simples.insert(nom, brut);
        }
    }
    let mut parametres = simples;
    for (base, segments) in continues {
        // Le jeu de caractères est annoncé par le premier segment codé : `jeu'langue'texte`.
        let mut jeu = String::new();
        let mut octets = Vec::new();
        for (rang, (segment, code)) in segments {
            let mut texte = segment.as_str();
            if rang == 0
                && code
                && let Some((j, reste)) = texte.split_once('\'')
            {
                j.clone_into(&mut jeu);
                texte = reste.split_once('\'').map_or("", |(_, t)| t);
            }
            if code {
                octets.extend(pourcent(texte));
            } else {
                octets.extend_from_slice(texte.as_bytes());
            }
        }
        parametres.insert(base, en_texte(&octets, &jeu));
    }
    for (base, brut) in etendus {
        if let Some((jeu, reste)) = brut.split_once('\'') {
            let texte = reste.split_once('\'').map_or("", |(_, t)| t);
            parametres.insert(base, en_texte(&pourcent(texte), jeu));
        }
    }
    Structure { valeur, parametres }
}

/// Décode les mots codés `=?jeu?B|Q?texte?=` (RFC 2047) d'une valeur ; deux mots voisins se
/// joignent sans l'espace qui les sépare, un mot mal formé reste tel quel.
pub(super) fn mots_codes(valeur: &str) -> String {
    let mut sortie = String::with_capacity(valeur.len());
    let mut reste = valeur;
    let mut precedent_code = false;
    while let Some(debut) = reste.find("=?") {
        let (avant, depuis) = reste.split_at(debut);
        let Some((mot, suite)) = mot_code(depuis) else {
            // `=?` isolé : le copier et continuer après.
            sortie.push_str(avant);
            sortie.push_str("=?");
            reste = &depuis[2..];
            precedent_code = false;
            continue;
        };
        if !(precedent_code && avant.trim().is_empty()) {
            sortie.push_str(avant);
        }
        sortie.push_str(&mot);
        precedent_code = true;
        reste = suite;
    }
    sortie.push_str(reste);
    sortie
}

/// Longueur maximale d'un mot codé lu (la RFC 2047 dit 75 ; des clients la dépassent). La
/// recherche de la fin se fait dans cette fenêtre : jamais de rebalayage de tout le reste.
const MOT_CODE_MAX: usize = 256;

/// Mot codé au début de `texte` ; rend le texte décodé et ce qui suit.
fn mot_code(texte: &str) -> Option<(String, &str)> {
    let mut limite = texte.len().min(MOT_CODE_MAX);
    while !texte.is_char_boundary(limite) {
        limite -= 1;
    }
    let corps = texte[..limite].strip_prefix("=?")?;
    let (jeu, corps) = corps.split_once('?')?;
    let (codage, corps) = corps.split_once('?')?;
    let (donnees, _) = corps.split_once("?=")?;
    if donnees.contains(char::is_whitespace) || jeu.is_empty() || jeu.len() > 64 {
        return None;
    }
    let consomme = 2 + jeu.len() + 1 + codage.len() + 1 + donnees.len() + 2;
    // La langue éventuelle (`jeu*langue`) est ignorée.
    let jeu = jeu.split('*').next().unwrap_or(jeu);
    let octets = match codage {
        "B" | "b" => super::codage::base64(donnees.as_bytes(), donnees.len(), false).ok()?,
        "Q" | "q" => {
            let ligne: Vec<u8> = donnees
                .bytes()
                .map(|o| if o == b'_' { b' ' } else { o })
                .collect();
            super::codage::quoted_printable(&ligne, ligne.len(), false).ok()?
        }
        _ => return None,
    };
    Some((en_texte(&octets, jeu), texte.get(consomme..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_champs_utiles_et_replie() {
        let donnees = b"From: A <a@x.org>\r\nSubject: ignore\r\nContent-Type: multipart/mixed;\r\n boundary=zz\r\n\r\ncorps";
        let (e, corps) = lire(donnees, 1000, 20).unwrap();
        assert_eq!(e.from.as_deref(), Some("A <a@x.org>"));
        assert_eq!(
            e.type_contenu.as_deref(),
            Some("multipart/mixed;  boundary=zz")
        );
        assert_eq!(corps, b"corps");
    }

    #[test]
    fn borne_taille_et_nombre() {
        let donnees = b"A: 1\nB: 2\nC: 3\n\n";
        assert_eq!(lire(donnees, 1000, 2).err(), Some(Refus::EntetesTropGrands));
        assert_eq!(lire(donnees, 8, 20).err(), Some(Refus::EntetesTropGrands));
        assert!(lire(donnees, 1000, 3).is_ok());
    }

    #[test]
    fn ligne_sans_deux_points_commence_le_corps() {
        let (e, corps) = lire(b"From: a@x.org\nceci n'est pas un champ\nsuite", 1000, 20).unwrap();
        assert_eq!(e.from.as_deref(), Some("a@x.org"));
        assert_eq!(corps, b"ceci n'est pas un champ\nsuite");
    }

    #[test]
    fn from_double_est_ambigu() {
        let (e, _) = lire(b"From: a@x.org\nFrom: b@x.org\n\n", 1000, 20).unwrap();
        assert!(e.from_ambigu);
    }

    #[test]
    fn parametres_simples_et_cites() {
        let s = structure("Application/PDF; Name=\"a;b \\\"c\\\".pdf\"; x=1");
        assert_eq!(s.valeur, "application/pdf");
        assert_eq!(
            s.parametres.get("name").map(String::as_str),
            Some("a;b \"c\".pdf")
        );
    }

    #[test]
    fn parametres_rfc2231_etendus_et_continues() {
        let s = structure("attachment; filename*=utf-8''fact%C3%A9.pdf");
        assert_eq!(
            s.parametres.get("filename").map(String::as_str),
            Some("facté.pdf")
        );
        let s = structure("attachment; filename*0*=iso-8859-1''fact%E9; filename*1=\"_1.pdf\"");
        assert_eq!(
            s.parametres.get("filename").map(String::as_str),
            Some("facté_1.pdf")
        );
        let s = structure("attachment; filename*99999999=x");
        assert!(!s.parametres.contains_key("filename"));
    }

    #[test]
    fn jeux_de_caracteres_multi_octets_inclus() {
        // « 日本 » en Shift_JIS : 93 FA 96 7B.
        assert_eq!(mots_codes("=?shift_jis?B?k/qWew==?="), "日本");
        assert_eq!(mots_codes("=?utf-8?Q?=E6=97=A5?="), "日");
    }

    #[test]
    fn mots_codes_b_et_q_et_jonction() {
        assert_eq!(mots_codes("=?utf-8?B?ZmFjdHVyZQ==?="), "facture");
        assert_eq!(
            mots_codes("=?iso-8859-1?Q?fact=E9_1?= =?utf-8?Q?_suite?="),
            "facté 1 suite"
        );
        assert_eq!(
            mots_codes("a =?utf-8?B?Zg==?= =?utf-8?B?b28=?= b"),
            "a foo b"
        );
        assert_eq!(
            mots_codes("=?mal forme?= =? =?x?Z?y?="),
            "=?mal forme?= =? =?x?Z?y?="
        );
    }
}
