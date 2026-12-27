//! Messages du protocole : la [`Requete`] du superviseur et la [`Reponse`] du bac à sable.
//!
//! **Format binaire canonique**, entiers en grand-boutiste, sans champ facultatif ni
//! remplissage : un message a une seule représentation, et un décodage qui n'épuise pas
//! exactement ses octets est refusé. Choix Sigma (aucun moteur de référence ne confine un
//! document, ADR 0035) : un format plat, sans imbrication, rend sans objet la « profondeur
//! bornée » d'un JSON et laisse passer des images sans les doubler en base64 ; les « champs
//! inconnus » de l'ADR 0035 point 4 sont refusés parce que toute étiquette hors de sa liste
//! fermée l'est.
//!
//! ```text
//! Requête  : version u16 | corrélation u64 | limites (48 octets) | taille u64 | fichier
//! Réponse  : version u16 | corrélation u64 | 0 | code u8                         (erreur)
//!                                         | 1 | type u8 | pages u32 | images u32 (succès)
//!                                           puis pour chaque image :
//!                                           format u8 | largeur u32 | hauteur u32
//!                                           | mesure u8 | nettete u32 | contraste u8 | rognage u16
//!                                           | longueur u32 | octets
//! ```
//!
//! `mesure` vaut 1 (indicateurs de qualité de la page, [`crate::qualite`]) ou 0 (page **non
//! mesurée** : les trois champs suivants valent alors zéro, une seule représentation). Une valeur
//! hors de ses bornes structurelles est refusée au décodage.
//!
//! La réponse est **toujours revalidée** par le superviseur ([`Reponse::decoder`]) : version
//! connue, corrélation de la tâche, code dans la liste des codes que le worker peut émettre,
//! nombre de pages et d'images dans les bornes, et pour chaque image la signature, les
//! dimensions de l'**en-tête** (comparées à celles annoncées), les bornes de dimensions et les
//! bornes des indicateurs de qualité. Aucun pixel n'est décodé.

use crate::entete::{Dimensions, lire_dimensions};
use crate::erreur::{CodeErreur, ErreurMessage};
use crate::limites::Limites;
use crate::qualite::IndicateursPage;
use crate::type_reel::{TypeReel, detecter};

/// Version du protocole. Version 2 (PR 3b) : la requête porte la résolution de rasterisation.
/// Version 3 (PR 4d-1) : chaque image de la réponse porte les indicateurs de qualité mesurés par
/// le worker (ADR 0035 point 4, amendement) ; la requête est inchangée. Le worker et le
/// superviseur sont livrés ensemble : aucune version antérieure n'est acceptée.
pub const VERSION_PROTOCOLE: u16 = 3;

/// Octets des indicateurs de qualité d'une image : `mesure`, netteté, contraste, rognage.
pub const LONGUEUR_INDICATEURS: usize = 1 + 4 + 1 + 2;

/// Longueur de l'en-tête d'une requête : version, corrélation, limites, taille du fichier.
pub const LONGUEUR_ENTETE_REQUETE: usize = 2 + 8 + Limites::LONGUEUR_ENCODEE + 8;

/// En-tête d'une requête, lu **avant** le fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnteteRequete {
    /// Numéro de corrélation opaque de la tâche (aucun lien avec les identifiants du dépôt,
    /// ADR 0035 point 1.3), rendu tel quel dans la réponse.
    pub correlation: u64,
    /// Bornes du traitement.
    pub limites: Limites,
    /// Taille annoncée du fichier, en octets.
    pub taille_fichier: u64,
}

/// Requête : bornes et octets du fichier, **dans cet ordre** (les bornes avant le fichier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requete {
    /// Numéro de corrélation opaque de la tâche.
    pub correlation: u64,
    /// Bornes du traitement.
    pub limites: Limites,
    /// Octets du fichier (non fiable).
    pub fichier: Vec<u8>,
}

/// Format d'une image rasterisée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatImage {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
}

impl FormatImage {
    const fn code(self) -> u8 {
        match self {
            Self::Png => 1,
            Self::Jpeg => 2,
        }
    }

    const fn depuis_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Png),
            2 => Some(Self::Jpeg),
            _ => None,
        }
    }

    /// Type réel attendu des octets de l'image.
    #[must_use]
    pub const fn type_reel(self) -> TypeReel {
        match self {
            Self::Png => TypeReel::Png,
            Self::Jpeg => TypeReel::Jpeg,
        }
    }
}

/// Une page rasterisée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePage {
    /// Format.
    pub format: FormatImage,
    /// Largeur annoncée, en pixels (revérifiée dans l'en-tête).
    pub largeur: u32,
    /// Hauteur annoncée, en pixels (revérifiée dans l'en-tête).
    pub hauteur: u32,
    /// Indicateurs de qualité mesurés par le worker ; `None` : page non mesurée (échec de la
    /// mesure), donc qualité **non suffisante** pour le superviseur.
    pub indicateurs: Option<IndicateursPage>,
    /// Octets de l'image.
    pub octets: Vec<u8>,
}

/// Résultat d'un traitement réussi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Succes {
    /// Type réel détecté.
    pub type_reel: TypeReel,
    /// Nombre de pages du document (une seule pour une image).
    pub pages: u32,
    /// Une image par page.
    pub images: Vec<ImagePage>,
}

/// Issue d'un traitement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultat {
    /// Pages rasterisées.
    Succes(Succes),
    /// Erreur typée (code émis par le worker).
    Erreur(CodeErreur),
}

/// Réponse : l'unique message du bac à sable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reponse {
    /// Numéro de corrélation de la requête.
    pub correlation: u64,
    /// Issue.
    pub resultat: Resultat,
}

/// Lecteur d'un tampon en mémoire, sans panique.
struct Lecteur<'a> {
    octets: &'a [u8],
}

impl<'a> Lecteur<'a> {
    const fn new(octets: &'a [u8]) -> Self {
        Self { octets }
    }

    fn prendre(&mut self, n: usize) -> Result<&'a [u8], ErreurMessage> {
        if n > self.octets.len() {
            return Err(ErreurMessage::Tronque);
        }
        let (tete, reste) = self.octets.split_at(n);
        self.octets = reste;
        Ok(tete)
    }

    fn u8(&mut self) -> Result<u8, ErreurMessage> {
        Ok(self.prendre(1)?.first().copied().unwrap_or_default())
    }

    fn u16(&mut self) -> Result<u16, ErreurMessage> {
        let bloc = self
            .prendre(2)?
            .try_into()
            .map_err(|_| ErreurMessage::Tronque)?;
        Ok(u16::from_be_bytes(bloc))
    }

    fn u32(&mut self) -> Result<u32, ErreurMessage> {
        let bloc = self
            .prendre(4)?
            .try_into()
            .map_err(|_| ErreurMessage::Tronque)?;
        Ok(u32::from_be_bytes(bloc))
    }

    fn u64(&mut self) -> Result<u64, ErreurMessage> {
        let bloc = self
            .prendre(8)?
            .try_into()
            .map_err(|_| ErreurMessage::Tronque)?;
        Ok(u64::from_be_bytes(bloc))
    }

    const fn restant(&self) -> usize {
        self.octets.len()
    }

    fn terminer(self) -> Result<(), ErreurMessage> {
        if self.octets.is_empty() {
            Ok(())
        } else {
            Err(ErreurMessage::OctetsEnTrop)
        }
    }
}

fn version(lecteur: &mut Lecteur<'_>) -> Result<(), ErreurMessage> {
    match lecteur.u16()? {
        VERSION_PROTOCOLE => Ok(()),
        autre => Err(ErreurMessage::VersionInconnue(autre)),
    }
}

impl EnteteRequete {
    /// Encode l'en-tête (au plus [`LONGUEUR_ENTETE_REQUETE`] octets).
    #[must_use]
    pub fn encoder(&self) -> Vec<u8> {
        let l = &self.limites;
        let mut o = Vec::with_capacity(LONGUEUR_ENTETE_REQUETE);
        o.extend_from_slice(&VERSION_PROTOCOLE.to_be_bytes());
        o.extend_from_slice(&self.correlation.to_be_bytes());
        o.extend_from_slice(&l.taille_fichier.to_be_bytes());
        o.extend_from_slice(&l.pages.to_be_bytes());
        o.extend_from_slice(&l.largeur.to_be_bytes());
        o.extend_from_slice(&l.hauteur.to_be_bytes());
        o.extend_from_slice(&l.pixels.to_be_bytes());
        o.extend_from_slice(&l.taille_sortie.to_be_bytes());
        o.extend_from_slice(&l.delai_ms.to_be_bytes());
        o.extend_from_slice(&l.memoire_octets.to_be_bytes());
        o.extend_from_slice(&l.resolution_dpi.to_be_bytes());
        o.extend_from_slice(&self.taille_fichier.to_be_bytes());
        o
    }

    /// Décode et valide l'en-tête : exactement [`LONGUEUR_ENTETE_REQUETE`] octets, version
    /// connue, bornes non nulles. La taille annoncée n'est **pas** comparée à la borne ici :
    /// c'est le rôle de [`Limites::verifier_taille`], avant toute lecture du fichier.
    ///
    /// # Errors
    /// [`ErreurMessage`] : tronqué, octets en trop, version inconnue, borne nulle.
    pub fn decoder(octets: &[u8]) -> Result<Self, ErreurMessage> {
        let mut l = Lecteur::new(octets);
        version(&mut l)?;
        let correlation = l.u64()?;
        let limites = Limites {
            taille_fichier: l.u64()?,
            pages: l.u32()?,
            largeur: l.u32()?,
            hauteur: l.u32()?,
            pixels: l.u64()?,
            taille_sortie: l.u32()?,
            delai_ms: l.u32()?,
            memoire_octets: l.u64()?,
            resolution_dpi: l.u32()?,
        };
        let taille_fichier = l.u64()?;
        l.terminer()?;
        limites.valider()?;
        Ok(Self {
            correlation,
            limites,
            taille_fichier,
        })
    }
}

impl Requete {
    /// En-tête de cette requête.
    ///
    /// # Errors
    /// [`ErreurMessage::ChampInvalide`] si la taille du fichier ne tient pas dans un `u64`.
    pub fn entete(&self) -> Result<EnteteRequete, ErreurMessage> {
        Ok(EnteteRequete {
            correlation: self.correlation,
            limites: self.limites,
            taille_fichier: u64::try_from(self.fichier.len())
                .map_err(|_| ErreurMessage::ChampInvalide("taille du fichier"))?,
        })
    }
}

const ETIQUETTE_ERREUR: u8 = 0;
const ETIQUETTE_SUCCES: u8 = 1;

/// Longueur minimale encodée d'une image (format, largeur, hauteur, longueur) : sert à refuser
/// un nombre d'images que le message ne peut pas contenir **avant** de réserver de la place.
const LONGUEUR_MIN_IMAGE: usize = 1 + 4 + 4 + LONGUEUR_INDICATEURS + 4;

impl Reponse {
    /// Encode la réponse (le contenu d'un message, sans sa longueur : voir
    /// [`crate::tube::ecrire_message`]).
    ///
    /// # Errors
    /// [`ErreurMessage::ChampInvalide`] si une longueur ne tient pas dans un `u32`.
    pub fn encoder(&self) -> Result<Vec<u8>, ErreurMessage> {
        let mut o = Vec::new();
        o.extend_from_slice(&VERSION_PROTOCOLE.to_be_bytes());
        o.extend_from_slice(&self.correlation.to_be_bytes());
        match &self.resultat {
            Resultat::Erreur(code) => {
                o.push(ETIQUETTE_ERREUR);
                o.push(code.code());
            }
            Resultat::Succes(s) => {
                o.push(ETIQUETTE_SUCCES);
                o.push(s.type_reel.code());
                o.extend_from_slice(&s.pages.to_be_bytes());
                let n = u32::try_from(s.images.len())
                    .map_err(|_| ErreurMessage::ChampInvalide("nombre d'images"))?;
                o.extend_from_slice(&n.to_be_bytes());
                for image in &s.images {
                    o.push(image.format.code());
                    o.extend_from_slice(&image.largeur.to_be_bytes());
                    o.extend_from_slice(&image.hauteur.to_be_bytes());
                    match image.indicateurs {
                        Some(i) => {
                            o.push(1);
                            o.extend_from_slice(&i.nettete.to_be_bytes());
                            o.push(i.contraste);
                            o.extend_from_slice(&i.rognage.to_be_bytes());
                        }
                        None => o.extend_from_slice(&[0; LONGUEUR_INDICATEURS]),
                    }
                    let longueur = u32::try_from(image.octets.len())
                        .map_err(|_| ErreurMessage::ChampInvalide("longueur d'image"))?;
                    o.extend_from_slice(&longueur.to_be_bytes());
                    o.extend_from_slice(&image.octets);
                }
            }
        }
        Ok(o)
    }

    /// Décode et **valide** le message d'un bac à sable non fiable.
    ///
    /// Vérifie, dans cet ordre : longueur ≤ `limites.taille_sortie` ; version connue ;
    /// corrélation = `correlation` ; étiquette connue ; code d'erreur dans la liste de ceux que
    /// le worker émet ; type réel connu ; `1 ≤ pages ≤ limites.pages` (une page pour une
    /// image) ; une image par page, sans octet en trop ; pour chaque image, format connu,
    /// signature conforme, dimensions de l'en-tête égales à celles annoncées et dans les
    /// bornes.
    ///
    /// # Errors
    /// [`ErreurMessage`] ; [`ErreurMessage::code_pour_la_piece`] donne le code à attacher à la
    /// pièce.
    pub fn decoder(
        octets: &[u8],
        limites: &Limites,
        correlation: u64,
    ) -> Result<Self, ErreurMessage> {
        let longueur = octets.len() as u64;
        if longueur > u64::from(limites.taille_sortie) {
            return Err(ErreurMessage::TropLong {
                annonce: longueur,
                borne: u64::from(limites.taille_sortie),
            });
        }
        let mut l = Lecteur::new(octets);
        version(&mut l)?;
        if l.u64()? != correlation {
            return Err(ErreurMessage::CorrelationInattendue);
        }
        let resultat = match l.u8()? {
            ETIQUETTE_ERREUR => {
                let code = CodeErreur::depuis_code(l.u8()?)
                    .filter(|c| c.emis_par_le_worker())
                    .ok_or(ErreurMessage::ChampInvalide("code d'erreur"))?;
                Resultat::Erreur(code)
            }
            ETIQUETTE_SUCCES => Resultat::Succes(Self::decoder_succes(&mut l, limites)?),
            _ => return Err(ErreurMessage::ChampInvalide("étiquette")),
        };
        l.terminer()?;
        Ok(Self {
            correlation,
            resultat,
        })
    }

    /// Indicateurs d'une image : `mesure` 0 ou 1 ; page non mesurée = trois zéros ; valeurs dans
    /// leurs bornes.
    fn decoder_indicateurs(l: &mut Lecteur<'_>) -> Result<Option<IndicateursPage>, ErreurMessage> {
        let mesure = l.u8()?;
        let lues = IndicateursPage {
            nettete: l.u32()?,
            contraste: l.u8()?,
            rognage: l.u16()?,
        };
        match mesure {
            0 if lues.nettete == 0 && lues.contraste == 0 && lues.rognage == 0 => Ok(None),
            1 if lues.dans_les_bornes() => Ok(Some(lues)),
            _ => Err(ErreurMessage::ChampInvalide("indicateurs de qualité")),
        }
    }

    fn decoder_succes(l: &mut Lecteur<'_>, limites: &Limites) -> Result<Succes, ErreurMessage> {
        let type_reel =
            TypeReel::depuis_code(l.u8()?).ok_or(ErreurMessage::ChampInvalide("type réel"))?;
        let pages = l.u32()?;
        if pages == 0 || limites.verifier_pages(pages).is_err() {
            return Err(ErreurMessage::ChampInvalide("nombre de pages"));
        }
        if type_reel.est_image() && pages != 1 {
            return Err(ErreurMessage::ChampInvalide("pages d'une image"));
        }
        if l.u32()? != pages {
            return Err(ErreurMessage::ChampInvalide("nombre d'images"));
        }
        // Le message doit pouvoir contenir `pages` images : refus rapide, avant toute lecture.
        if usize::try_from(pages)
            .unwrap_or(usize::MAX)
            .saturating_mul(LONGUEUR_MIN_IMAGE)
            > l.restant()
        {
            return Err(ErreurMessage::Tronque);
        }
        // Aucune réservation d'avance : la mémoire suit les images **validées** (chacune porte au
        // moins un en-tête de 24 octets), et chaque image n'est copiée qu'**après** validation
        // sur le tampon du message (copie unique, au plus la taille du message).
        let mut images = Vec::new();
        for rang in 0..pages {
            let erreur_image = |code| ErreurMessage::Image { rang, code };
            let format = FormatImage::depuis_code(l.u8()?)
                .ok_or_else(|| erreur_image(CodeErreur::TypeNonAdmis))?;
            // Le worker ne produit que du PNG reconstruit (désarmement et reconstruction,
            // PR 3b), quel que soit le type du fichier source.
            if format != FormatImage::Png {
                return Err(erreur_image(CodeErreur::TypeNonAdmis));
            }
            let annonce = Dimensions {
                largeur: l.u32()?,
                hauteur: l.u32()?,
            };
            let indicateurs = Self::decoder_indicateurs(l).map_err(|e| match e {
                ErreurMessage::Tronque => e,
                _ => erreur_image(CodeErreur::DocumentInvalide),
            })?;
            let longueur = usize::try_from(l.u32()?).unwrap_or(usize::MAX);
            let octets = l.prendre(longueur)?;
            if detecter(octets) != Some(format.type_reel()) {
                return Err(erreur_image(CodeErreur::TypeNonAdmis));
            }
            if !structure_png_minimale(octets) {
                return Err(erreur_image(CodeErreur::DocumentInvalide));
            }
            let dimensions = lire_dimensions(format.type_reel(), octets)
                .map_err(|_| erreur_image(CodeErreur::DocumentInvalide))?;
            if dimensions != annonce {
                return Err(erreur_image(CodeErreur::DocumentInvalide));
            }
            limites
                .verifier_dimensions(dimensions)
                .map_err(erreur_image)?;
            images.push(ImagePage {
                format,
                largeur: dimensions.largeur,
                hauteur: dimensions.hauteur,
                indicateurs,
                octets: octets.to_vec(),
            });
        }
        Ok(Succes {
            type_reel,
            pages,
            images,
        })
    }
}

#[cfg(test)]
mod tests;

/// Le PNG fabriqué par le worker n'a que trois sortes de blocs : `IHDR` (13 octets, en premier),
/// au moins un `IDAT`, `IEND` (vide, en dernier), et **rien après**. Un bloc auxiliaire
/// (`tEXt`, `eXIf`…) ou un octet de queue révèle un worker compromis. Les sommes de contrôle
/// ne sont pas vérifiées : le décodeur qui affichera l'image le fait.
fn structure_png_minimale(octets: &[u8]) -> bool {
    let mut position = 8usize;
    let mut rang = 0usize;
    let mut donnees = 0usize;
    loop {
        let Some(entete) = octets.get(position..position.saturating_add(8)) else {
            return false;
        };
        let (Some(longueur), Some(type_bloc)) = (
            entete
                .get(..4)
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map(u32::from_be_bytes),
            entete.get(4..8),
        ) else {
            return false;
        };
        let Ok(longueur) = usize::try_from(longueur) else {
            return false;
        };
        let Some(suivant) = position
            .checked_add(12)
            .and_then(|p| p.checked_add(longueur))
        else {
            return false;
        };
        if suivant > octets.len() {
            return false;
        }
        match (rang, type_bloc) {
            (0, b"IHDR") if longueur == 13 => {}
            (0, _) => return false,
            (_, b"IDAT") => donnees += 1,
            (_, b"IEND") => return longueur == 0 && donnees > 0 && suivant == octets.len(),
            _ => return false,
        }
        position = suivant;
        rang += 1;
    }
}
