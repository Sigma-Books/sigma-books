//! Analyseur MIME du dépôt par courriel (L4-29, ADR 0042 §6 et 0044 ; menaces F10.1 à F10.5).
//!
//! Le message est **hostile** : l'analyseur ne fait que **lire**, avec des bornes dures, et ne
//! rend que ce que le dépôt de pièces consomme :
//! - les **pièces jointes admises** (PDF, JPEG, PNG), reconnues par leur **signature**, jamais par
//!   l'en-tête annoncé ni l'extension ; leur nom est assaini ([`nom`]) ;
//! - un identifiant de message et un expéditeur **indicatifs** (jamais une authentification) ;
//! - l'empreinte SHA-256 du message tel que reçu.
//!
//! **Aucun corps n'est conservé ni rendu** : les parties de texte (`text/plain`, `text/html`) sont
//! sautées sans être décodées ; aucun HTML n'est interprété, aucune image distante n'est résolue,
//! aucune ressource n'est ouverte. Une pièce de type non admis (archive, exécutable, message
//! joint, partie de texte déguisée) est **écartée et comptée**, jamais déposée.
//!
//! Les bornes ([`Limites`]) sont des paramètres de l'instance fournis par l'appelant. Un dépassement
//! **refuse tout le message** ([`Refus`]) : aucun dépôt partiel qu'un client ne verrait pas. Les
//! erreurs ne portent aucune valeur lue dans le message (F2.11). Pur : aucune E/S, aucune horloge.

mod codage;
mod entetes;
mod expediteur;
mod nom;

use std::fmt;

use sha2::{Digest, Sha256};
use thiserror::Error;

use codage::Echec;
use entetes::{Entetes, structure};

/// Profondeur d'imbrication maximale quelle que soit la valeur demandée (la récursion est bornée
/// par construction).
const PROFONDEUR_ABSOLUE: usize = 16;
/// Octets décodés pour lire une signature de type.
const SIGNATURE_MAX: usize = 16;
/// Longueur maximale d'une frontière multipart (RFC 2046 : 70 ; marge pour les clients fautifs).
const FRONTIERE_MAX: usize = 200;

/// Bornes de l'analyse, **paramètres de l'instance** (jamais codées ici ; ADR 0042 §6).
///
/// Les en-têtes du **message complet** (`Received`, `DKIM-Signature`, `ARC-*`, `X-*` : plusieurs
/// dizaines de champs et plusieurs kilooctets sur un courriel réel) ont des bornes **distinctes**
/// et beaucoup plus larges que celles des **parties** (`Content-Type`, `Content-Disposition`…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limites {
    /// Taille maximale du message brut, en octets (vérifiée avant toute lecture).
    pub taille_message: usize,
    /// Taille maximale des en-têtes du message complet, en octets.
    pub taille_entetes_message: usize,
    /// Nombre maximal de champs d'en-tête du message complet.
    pub nombre_entetes_message: usize,
    /// Profondeur maximale d'imbrication des parties `multipart` (au plus 16 en pratique).
    pub profondeur: usize,
    /// Nombre maximal de parties, conteneurs compris.
    pub parties: usize,
    /// Taille maximale des en-têtes d'une partie, en octets.
    pub taille_entetes: usize,
    /// Nombre maximal de champs d'en-tête d'une partie.
    pub nombre_entetes: usize,
    /// Nombre maximal de pièces jointes admises (hors images en ligne). Au-delà : refus.
    pub pieces: usize,
    /// Nombre maximal d'images en ligne (partie avec `Content-ID`, hors disposition
    /// « attachment » : logos de signature) gardées comme pièces candidates. Au-delà : écartées,
    /// **jamais** un refus du message.
    pub pieces_en_ligne: usize,
    /// Taille maximale d'une pièce jointe décodée, en octets.
    pub taille_piece: usize,
    /// Taille maximale cumulée des pièces jointes décodées, en octets (le total des images en
    /// ligne est borné à part, par la même valeur).
    pub taille_pieces: usize,
    /// Longueur maximale d'un nom de fichier assaini, en octets UTF-8.
    pub longueur_nom: usize,
}

/// Bornes **de test et de fuzzing seulement** (une seule définition pour la cible de fuzzing, les
/// tests et les semences) ; en production, elles viennent des réglages de l'instance.
pub const LIMITES_ESSAI: Limites = Limites {
    taille_message: 64 * 1024,
    taille_entetes_message: 16 * 1024,
    nombre_entetes_message: 300,
    profondeur: 6,
    parties: 32,
    taille_entetes: 2_048,
    nombre_entetes: 40,
    pieces: 4,
    pieces_en_ligne: 3,
    taille_piece: 16 * 1024,
    taille_pieces: 32 * 1024,
    longueur_nom: 64,
};

/// Refus d'un message entier. Aucune valeur du message n'est reprise (F2.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refus {
    /// Message vide.
    #[error("courriel vide")]
    Vide,
    /// Message plus grand que la borne.
    #[error("courriel trop grand")]
    TropGrand,
    /// En-têtes d'une partie trop gros ou trop nombreux.
    #[error("en-têtes trop gros ou trop nombreux")]
    EntetesTropGrands,
    /// Imbrication de parties trop profonde.
    #[error("parties imbriquées trop profondément")]
    TropProfond,
    /// Trop de parties.
    #[error("trop de parties")]
    TropDeParties,
    /// Trop de pièces jointes admises.
    #[error("trop de pièces jointes")]
    TropDePieces,
    /// Une pièce jointe décodée dépasse la borne.
    #[error("pièce jointe trop grande")]
    PieceTropGrande,
    /// Les pièces jointes décodées dépassent ensemble la borne.
    #[error("pièces jointes trop grandes ensemble")]
    PiecesTropGrandes,
}

/// Types de contenu admis, reconnus par la **signature** à l'offset 0 (Fondations §3.8, F4.4).
/// Même liste que le dépôt de l'API (`api::pieces::TypePiece`) : l'API revérifie à l'enregistrement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeContenu {
    /// PDF (`%PDF-`).
    Pdf,
    /// JPEG (`FF D8 FF`).
    Jpeg,
    /// PNG (`89 50 4E 47 0D 0A 1A 0A`).
    Png,
}

impl TypeContenu {
    /// Type d'après les premiers octets ; `None` pour tout autre contenu (polyglotte compris :
    /// la signature n'est lue qu'au début).
    #[must_use]
    pub fn reconnaitre(octets: &[u8]) -> Option<Self> {
        if octets.starts_with(b"%PDF-") {
            Some(Self::Pdf)
        } else if octets.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if octets.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else {
            None
        }
    }

    /// Image (JPEG ou PNG) : seul type pouvant être une image « en ligne ».
    #[must_use]
    pub const fn est_image(self) -> bool {
        matches!(self, Self::Jpeg | Self::Png)
    }

    /// Type MIME canonique.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }

    /// Extension canonique, imposée au nom de fichier.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

/// Pièce jointe admise : à déposer comme toute pièce (source `courriel`).
///
/// `Debug` n'affiche ni le contenu ni le nom : seulement le type et la taille.
#[derive(Clone, PartialEq, Eq)]
pub struct PieceJointe {
    /// Rang de la partie dans le message (même numérotation que [`Ecart::rang`] : unique dans le
    /// message, pièces et parties écartées confondues).
    pub rang: usize,
    /// Nom de fichier assaini, extension imposée par le contenu.
    pub nom: String,
    /// Type réel, d'après la signature.
    pub type_contenu: TypeContenu,
    /// Contenu décodé.
    pub octets: Vec<u8>,
    /// Image « en ligne » (avec `Content-ID`, sans disposition « attachment »), comptée à part.
    pub en_ligne: bool,
}

impl fmt::Debug for PieceJointe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PieceJointe")
            .field("rang", &self.rang)
            .field("type_contenu", &self.type_contenu)
            .field("taille", &self.octets.len())
            .field("en_ligne", &self.en_ligne)
            .finish_non_exhaustive()
    }
}

/// Motif d'écart d'une partie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motif {
    /// Contenu qui n'est pas un type admis (archive, exécutable, message joint, polyglotte…).
    TypeNonAdmis,
    /// Codage de transfert inconnu.
    CodageInconnu,
    /// Contenu qui n'est pas du codage annoncé, ou conteneur sans frontière valide.
    Illisible,
    /// Image en ligne dépassant la taille d'une pièce ou le cumul : écartée, jamais un refus.
    EnLigneTropGrande,
    /// Image en ligne au-delà du plafond `pieces_en_ligne` : écartée, jamais un refus.
    EnLignePlafond,
}

/// Partie écartée : rang, nom assaini (s'il y en a un) et motif. Aucun contenu.
///
/// `Debug` n'affiche que le rang et le motif (le nom peut être une donnée personnelle).
#[derive(Clone, PartialEq, Eq)]
pub struct Ecart {
    /// Rang de la partie, unique dans le message (le message lui-même est 1 ; les sous-parties
    /// d'un conteneur sont numérotées à la suite, conteneur après conteneur).
    pub rang: usize,
    /// Nom de fichier assaini (extension de l'expéditeur conservée : le type est inconnu).
    pub nom: Option<String>,
    /// Motif de l'écart.
    pub motif: Motif,
}

impl fmt::Debug for Ecart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ecart")
            .field("rang", &self.rang)
            .field("motif", &self.motif)
            .finish_non_exhaustive()
    }
}

/// Résultat de l'analyse d'un message accepté.
///
/// `Debug` n'affiche aucune donnée du message (ni expéditeur, ni identifiant, ni nom).
#[derive(Clone, PartialEq, Eq)]
pub struct Courriel {
    /// SHA-256 du message tel que reçu. Le rejeu ne repose **pas** sur le seul `Message-ID`
    /// (l'expéditeur le choisit) : 14b joint cette empreinte à l'identifiant.
    pub empreinte: [u8; 32],
    /// `Message-ID` sans chevrons : **indicatif**, écrit par l'expéditeur.
    pub identifiant_message: Option<String>,
    /// Adresse de `From`, normalisée : **indicative**, jamais une authentification ni une
    /// autorisation ; `None` si absente, ambiguë (plusieurs `From` ou plusieurs adresses) ou hors
    /// liste blanche.
    pub expediteur: Option<String>,
    /// Pièces jointes admises, dans l'ordre du message.
    pub pieces: Vec<PieceJointe>,
    /// Parties écartées, une entrée par partie.
    pub ecarts: Vec<Ecart>,
    /// Nombre de parties lues, conteneurs compris.
    pub parties: usize,
}

impl fmt::Debug for Courriel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Courriel")
            .field("pieces", &self.pieces)
            .field("ecarts", &self.ecarts)
            .field("parties", &self.parties)
            .finish_non_exhaustive()
    }
}

struct Lecture<'l> {
    limites: &'l Limites,
    profondeur_max: usize,
    parties: usize,
    /// Pièces jointes hors images en ligne (bornées par `pieces`).
    pieces_jointes: usize,
    octets_pieces: usize,
    en_ligne: usize,
    octets_en_ligne: usize,
    pieces: Vec<PieceJointe>,
    ecarts: Vec<Ecart>,
}

/// Analyse un message brut (RFC 5322 et MIME) dans les bornes données.
///
/// # Errors
/// Un [`Refus`] dès qu'une borne est dépassée ; le message n'est alors pas déposé du tout.
/// Les images en ligne ne provoquent **jamais** de refus : elles sont écartées au-delà de leurs
/// bornes propres.
pub fn analyser(brut: &[u8], limites: &Limites) -> Result<Courriel, Refus> {
    if brut.is_empty() {
        return Err(Refus::Vide);
    }
    if brut.len() > limites.taille_message {
        return Err(Refus::TropGrand);
    }
    let (entetes, corps) = entetes::lire(
        brut,
        limites.taille_entetes_message,
        limites.nombre_entetes_message,
    )?;
    let expediteur = if entetes.from_ambigu {
        None
    } else {
        entetes.from.as_deref().and_then(expediteur::adresse)
    };
    let identifiant_message = entetes
        .message_id
        .as_deref()
        .and_then(expediteur::identifiant);
    if limites.parties == 0 {
        return Err(Refus::TropDeParties);
    }
    let mut lecture = Lecture {
        limites,
        profondeur_max: limites.profondeur.min(PROFONDEUR_ABSOLUE),
        parties: 1,
        pieces_jointes: 0,
        octets_pieces: 0,
        en_ligne: 0,
        octets_en_ligne: 0,
        pieces: Vec::new(),
        ecarts: Vec::new(),
    };
    lecture.partie(&entetes, corps, 0, 1)?;
    Ok(Courriel {
        empreinte: Sha256::digest(brut).into(),
        identifiant_message,
        expediteur,
        pieces: lecture.pieces,
        ecarts: lecture.ecarts,
        parties: lecture.parties,
    })
}

impl Lecture<'_> {
    fn ecarter(&mut self, rang: usize, nom: Option<String>, motif: Motif) {
        self.ecarts.push(Ecart { rang, nom, motif });
    }

    fn partie(
        &mut self,
        entetes: &Entetes,
        corps: &[u8],
        profondeur: usize,
        rang: usize,
    ) -> Result<(), Refus> {
        let type_contenu = structure(entetes.type_contenu.as_deref().unwrap_or("text/plain"));
        if type_contenu.valeur.starts_with("multipart/") {
            if profondeur >= self.profondeur_max {
                return Err(Refus::TropProfond);
            }
            let frontiere = type_contenu.parametres.get("boundary").map(String::as_str);
            let Some(frontiere) = frontiere.filter(|f| frontiere_valide(f)) else {
                self.ecarter(rang, None, Motif::Illisible);
                return Ok(());
            };
            let restant = self.limites.parties.saturating_sub(self.parties);
            let sous_parties = decouper(corps, frontiere, restant)?;
            // Comptées d'avance : le budget des niveaux inférieurs est alors exact.
            let premier = self.parties;
            self.parties += sous_parties.len();
            for (i, sous) in sous_parties.into_iter().enumerate() {
                let (sous_entetes, sous_corps) = entetes::lire(
                    sous,
                    self.limites.taille_entetes,
                    self.limites.nombre_entetes,
                )?;
                self.partie(&sous_entetes, sous_corps, profondeur + 1, premier + i + 1)?;
            }
            return Ok(());
        }
        let disposition = entetes.disposition.as_deref().map(structure);
        let nom_brut = disposition
            .as_ref()
            .and_then(|d| d.parametres.get("filename"))
            .or_else(|| type_contenu.parametres.get("name"));
        let joint = disposition
            .as_ref()
            .is_some_and(|d| d.valeur == "attachment");
        // Une partie de texte sans nom ni disposition « attachment » est le corps du message :
        // sautée sans être décodée (donnée non fiable, jamais conservée ni rendue).
        if type_contenu.valeur.starts_with("text/") && nom_brut.is_none() && !joint {
            return Ok(());
        }
        // Image « en ligne » candidate : référencée par `Content-ID` depuis le corps HTML (logo de
        // signature), sans disposition « attachment ». Elle ne l'est vraiment que si le contenu
        // est une **image** (signature JPEG ou PNG) : tout autre type portant un `Content-ID`
        // (PDF…) est une pièce normale, comptée et bornée. Les images en ligne sont des pièces
        // candidates comme les autres (Odoo les garde, `mail_thread.py:1689-1692`), comptées à
        // part et jamais cause de refus.
        let candidate_en_ligne = entetes.content_id && !joint;
        self.piece(
            rang,
            entetes.codage.as_deref(),
            nom_brut.map(String::as_str),
            candidate_en_ligne,
            corps,
        )
    }

    fn piece(
        &mut self,
        rang: usize,
        codage: Option<&str>,
        nom_brut: Option<&str>,
        candidate_en_ligne: bool,
        corps: &[u8],
    ) -> Result<(), Refus> {
        let nom_ecart = nom_brut
            .map(|n| nom::assainir(&entetes::mots_codes(n), None, self.limites.longueur_nom));
        let codage = codage.map(|c| c.trim().to_ascii_lowercase());
        if !matches!(
            codage.as_deref(),
            None | Some("7bit" | "8bit" | "binary" | "base64" | "quoted-printable")
        ) {
            self.ecarter(rang, nom_ecart, Motif::CodageInconnu);
            return Ok(());
        }
        let decoder = |max: usize, tronquer: bool| match codage.as_deref() {
            Some("base64") => codage::base64(corps, max, tronquer),
            Some("quoted-printable") => codage::quoted_printable(corps, max, tronquer),
            _ if corps.len() > max && !tronquer => Err(Echec::TropGrand),
            _ => Ok(corps
                .get(..max.min(corps.len()))
                .unwrap_or_default()
                .to_vec()),
        };
        // Signature d'abord, sur quelques octets : un type non admis n'est jamais décodé en entier.
        let Ok(debut) = decoder(SIGNATURE_MAX, true) else {
            self.ecarter(rang, nom_ecart, Motif::Illisible);
            return Ok(());
        };
        let Some(type_reel) = TypeContenu::reconnaitre(&debut) else {
            self.ecarter(rang, nom_ecart, Motif::TypeNonAdmis);
            return Ok(());
        };
        let en_ligne = candidate_en_ligne && type_reel.est_image();
        if en_ligne {
            if self.en_ligne >= self.limites.pieces_en_ligne {
                self.ecarter(rang, nom_ecart, Motif::EnLignePlafond);
                return Ok(());
            }
        } else if self.pieces_jointes >= self.limites.pieces {
            return Err(Refus::TropDePieces);
        }
        let octets = match decoder(self.limites.taille_piece, false) {
            Ok(octets) => octets,
            Err(Echec::TropGrand) if en_ligne => {
                self.ecarter(rang, nom_ecart, Motif::EnLigneTropGrande);
                return Ok(());
            }
            Err(Echec::TropGrand) => return Err(Refus::PieceTropGrande),
            Err(Echec::Illisible) => {
                self.ecarter(rang, nom_ecart, Motif::Illisible);
                return Ok(());
            }
        };
        if en_ligne {
            if self.octets_en_ligne.saturating_add(octets.len()) > self.limites.taille_pieces {
                self.ecarter(rang, nom_ecart, Motif::EnLigneTropGrande);
                return Ok(());
            }
            self.octets_en_ligne += octets.len();
            self.en_ligne += 1;
        } else {
            self.octets_pieces = self.octets_pieces.saturating_add(octets.len());
            if self.octets_pieces > self.limites.taille_pieces {
                return Err(Refus::PiecesTropGrandes);
            }
            self.pieces_jointes += 1;
        }
        let nom = nom::assainir(
            &entetes::mots_codes(nom_brut.unwrap_or_default()),
            Some(type_reel.extension()),
            self.limites.longueur_nom,
        );
        self.pieces.push(PieceJointe {
            rang,
            nom,
            type_contenu: type_reel,
            octets,
            en_ligne,
        });
        Ok(())
    }
}

fn frontiere_valide(frontiere: &str) -> bool {
    !frontiere.is_empty()
        && frontiere.len() <= FRONTIERE_MAX
        && frontiere.bytes().all(|o| o.is_ascii_graphic() || o == b' ')
}

/// Parties d'un corps `multipart`, séparées par des lignes `--frontière`, jusqu'à la ligne de
/// fin `--frontière--` (ou la fin du corps si elle manque). Préambule et épilogue sont ignorés.
/// Un seul passage ; refuse dès que le nombre de parties dépasse `budget`.
fn decouper<'c>(corps: &'c [u8], frontiere: &str, budget: usize) -> Result<Vec<&'c [u8]>, Refus> {
    let delimiteur = [b"--", frontiere.as_bytes()].concat();
    let mut parties: Vec<&[u8]> = Vec::new();
    let mut debut: Option<usize> = None;
    let mut pos = 0usize;
    while pos < corps.len() {
        let reste = &corps[pos..];
        let longueur = reste
            .iter()
            .position(|&o| o == b'\n')
            .map_or(reste.len(), |n| n + 1);
        let suivant = pos + longueur;
        let ligne = reste[..longueur].trim_ascii_end();
        let fin_de_partie = |d: usize| {
            let partie = &corps[d..pos];
            let partie = partie.strip_suffix(b"\n").unwrap_or(partie);
            partie.strip_suffix(b"\r").unwrap_or(partie)
        };
        if let Some(apres) = ligne.strip_prefix(delimiteur.as_slice()) {
            let final_ = apres == b"--";
            if apres.is_empty() || final_ {
                if let Some(d) = debut {
                    parties.push(fin_de_partie(d));
                    if parties.len() > budget {
                        return Err(Refus::TropDeParties);
                    }
                }
                if final_ {
                    return Ok(parties);
                }
                debut = Some(suivant);
            }
        }
        pos = suivant;
    }
    // Frontière de fin absente : la dernière partie va jusqu'à la fin du corps.
    if let Some(d) = debut {
        parties.push(&corps[d..]);
        if parties.len() > budget {
            return Err(Refus::TropDeParties);
        }
    }
    Ok(parties)
}

#[cfg(test)]
mod tests;
