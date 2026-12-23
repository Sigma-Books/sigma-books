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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limites {
    /// Taille maximale du message brut, en octets (vérifiée avant toute lecture).
    pub taille_message: usize,
    /// Profondeur maximale d'imbrication des parties `multipart` (au plus 16 en pratique).
    pub profondeur: usize,
    /// Nombre maximal de parties, conteneurs compris.
    pub parties: usize,
    /// Taille maximale des en-têtes d'une partie, en octets.
    pub taille_entetes: usize,
    /// Nombre maximal de champs d'en-tête d'une partie.
    pub nombre_entetes: usize,
    /// Nombre maximal de pièces jointes admises.
    pub pieces: usize,
    /// Taille maximale d'une pièce jointe décodée, en octets.
    pub taille_piece: usize,
    /// Taille maximale cumulée des pièces jointes décodées, en octets.
    pub taille_pieces: usize,
    /// Longueur maximale d'un nom de fichier assaini, en octets UTF-8.
    pub longueur_nom: usize,
}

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceJointe {
    /// Nom de fichier assaini, extension imposée par le contenu.
    pub nom: String,
    /// Type réel, d'après la signature.
    pub type_contenu: TypeContenu,
    /// Contenu décodé.
    pub octets: Vec<u8>,
}

/// Parties écartées, comptées par motif (aucun contenu).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ecarts {
    /// Partie dont le contenu n'est pas un type admis (archive, exécutable, message joint…).
    pub type_non_admis: usize,
    /// Partie dont le codage de transfert est inconnu.
    pub codage_inconnu: usize,
    /// Partie dont le contenu n'est pas du codage annoncé, ou conteneur sans frontière valide.
    pub illisibles: usize,
}

/// Résultat de l'analyse d'un message accepté.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Courriel {
    /// SHA-256 du message tel que reçu (clé de rejeu à défaut d'identifiant, ADR 0015).
    pub empreinte: [u8; 32],
    /// `Message-ID` sans chevrons : **indicatif**, écrit par l'expéditeur.
    pub identifiant_message: Option<String>,
    /// Adresse de `From`, normalisée : **indicative**, jamais une authentification ni une
    /// autorisation ; `None` si absente, ambiguë (plusieurs `From`) ou hors liste blanche.
    pub expediteur: Option<String>,
    /// Pièces jointes admises, dans l'ordre du message.
    pub pieces: Vec<PieceJointe>,
    /// Parties écartées.
    pub ecarts: Ecarts,
    /// Nombre de parties lues, conteneurs compris.
    pub parties: usize,
}

struct Lecture<'l> {
    limites: &'l Limites,
    profondeur_max: usize,
    parties: usize,
    octets_pieces: usize,
    pieces: Vec<PieceJointe>,
    ecarts: Ecarts,
}

/// Analyse un message brut (RFC 5322 et MIME) dans les bornes données.
///
/// # Errors
/// Un [`Refus`] dès qu'une borne est dépassée ; le message n'est alors pas déposé du tout.
pub fn analyser(brut: &[u8], limites: &Limites) -> Result<Courriel, Refus> {
    if brut.is_empty() {
        return Err(Refus::Vide);
    }
    if brut.len() > limites.taille_message {
        return Err(Refus::TropGrand);
    }
    let (entetes, corps) = entetes::lire(brut, limites.taille_entetes, limites.nombre_entetes)?;
    let expediteur = if entetes.from_ambigu {
        None
    } else {
        entetes.from.as_deref().and_then(expediteur::adresse)
    };
    let identifiant_message = entetes
        .message_id
        .as_deref()
        .and_then(expediteur::identifiant);
    let mut lecture = Lecture {
        limites,
        profondeur_max: limites.profondeur.min(PROFONDEUR_ABSOLUE),
        parties: 1,
        octets_pieces: 0,
        pieces: Vec::new(),
        ecarts: Ecarts::default(),
    };
    if lecture.parties > limites.parties {
        return Err(Refus::TropDeParties);
    }
    lecture.partie(&entetes, corps, 0)?;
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
    fn partie(&mut self, entetes: &Entetes, corps: &[u8], profondeur: usize) -> Result<(), Refus> {
        let type_contenu = structure(entetes.type_contenu.as_deref().unwrap_or("text/plain"));
        if type_contenu.valeur.starts_with("multipart/") {
            if profondeur >= self.profondeur_max {
                return Err(Refus::TropProfond);
            }
            let frontiere = type_contenu.parametres.get("boundary").map(String::as_str);
            let Some(frontiere) = frontiere.filter(|f| frontiere_valide(f)) else {
                self.ecarts.illisibles += 1;
                return Ok(());
            };
            let restant = self.limites.parties.saturating_sub(self.parties);
            let sous_parties = decouper(corps, frontiere, restant)?;
            // Comptées d'avance : le budget des niveaux inférieurs est alors exact.
            self.parties += sous_parties.len();
            for sous in sous_parties {
                let (sous_entetes, sous_corps) = entetes::lire(
                    sous,
                    self.limites.taille_entetes,
                    self.limites.nombre_entetes,
                )?;
                self.partie(&sous_entetes, sous_corps, profondeur + 1)?;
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
        self.piece(
            entetes.codage.as_deref(),
            nom_brut.map(String::as_str),
            corps,
        )
    }

    fn piece(
        &mut self,
        codage: Option<&str>,
        nom_brut: Option<&str>,
        corps: &[u8],
    ) -> Result<(), Refus> {
        let codage = codage.map(|c| c.trim().to_ascii_lowercase());
        let decoder = |max: usize, tronquer: bool| match codage.as_deref() {
            None | Some("7bit" | "8bit" | "binary") => {
                let borne = corps.len().min(max);
                if corps.len() > max && !tronquer {
                    Err(Echec::TropGrand)
                } else {
                    Ok(corps[..borne].to_vec())
                }
            }
            Some("base64") => codage::base64(corps, max, tronquer),
            Some("quoted-printable") => codage::quoted_printable(corps, max, tronquer),
            Some(_) => Err(Echec::Illisible),
        };
        if !matches!(
            codage.as_deref(),
            None | Some("7bit" | "8bit" | "binary" | "base64" | "quoted-printable")
        ) {
            self.ecarts.codage_inconnu += 1;
            return Ok(());
        }
        // Signature d'abord, sur quelques octets : un type non admis n'est jamais décodé en entier.
        let Ok(debut) = decoder(SIGNATURE_MAX, true) else {
            self.ecarts.illisibles += 1;
            return Ok(());
        };
        let Some(type_reel) = TypeContenu::reconnaitre(&debut) else {
            self.ecarts.type_non_admis += 1;
            return Ok(());
        };
        if self.pieces.len() >= self.limites.pieces {
            return Err(Refus::TropDePieces);
        }
        let octets = match decoder(self.limites.taille_piece, false) {
            Ok(octets) => octets,
            Err(Echec::TropGrand) => return Err(Refus::PieceTropGrande),
            Err(Echec::Illisible) => {
                self.ecarts.illisibles += 1;
                return Ok(());
            }
        };
        self.octets_pieces = self.octets_pieces.saturating_add(octets.len());
        if self.octets_pieces > self.limites.taille_pieces {
            return Err(Refus::PiecesTropGrandes);
        }
        let nom = nom::assainir(
            &entetes::mots_codes(nom_brut.unwrap_or_default()),
            type_reel.extension(),
            self.limites.longueur_nom,
        );
        self.pieces.push(PieceJointe {
            nom,
            type_contenu: type_reel,
            octets,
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
