//! Bornes d'un traitement, **reçues de l'appelant** (ADR 0035 point 7).
//!
//! Ce sont des **réglages d'instance** lus par `api` et passés au bac à sable dans la requête :
//! aucune valeur n'est codée ici, aucune n'est propre à un pays. Les valeurs de départ sont
//! posées à la mesure par la PR 3b.

use crate::entete::Dimensions;
use crate::erreur::{CodeErreur, ErreurMessage};

/// Bornes d'un traitement. Toutes doivent être **non nulles** ([`Limites::valider`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limites {
    /// Taille maximale du fichier d'entrée, en octets.
    pub taille_fichier: u64,
    /// Nombre maximal de pages d'un document.
    pub pages: u32,
    /// Largeur maximale d'une image, en pixels.
    pub largeur: u32,
    /// Hauteur maximale d'une image, en pixels.
    pub hauteur: u32,
    /// Nombre maximal de pixels d'une image (largeur × hauteur).
    pub pixels: u64,
    /// Taille maximale du message de sortie, en octets (au plus [`Limites::TAILLE_SORTIE_MAX`]).
    pub taille_sortie: u32,
    /// Durée réelle maximale, en millisecondes. **Appliquée par le superviseur et le noyau**
    /// (processus tué au-delà) ; transmise au worker pour qu'il règle ses propres étapes.
    pub delai_ms: u32,
    /// Mémoire maximale, en octets. **Appliquée par le noyau** (`RLIMIT_AS`, mémoire
    /// virtuelle, posée par le worker lui-même avant de lire le fichier ; un cgroup du déploiement
    /// s'y ajoute éventuellement) ; transmise au worker pour ce motif.
    pub memoire_octets: u64,
    /// Résolution de rasterisation des pages d'un PDF, en points par pouce (réglage d'instance,
    /// jamais codé dans le worker). Une page trop grande pour les bornes de dimensions est
    /// rasterisée à une résolution plus basse, jamais refusée pour cette seule raison.
    pub resolution_dpi: u32,
}

impl Limites {
    /// Plafond **structurel** de `taille_sortie` : 256 Mio. Choix Sigma, hors réglage d'instance :
    /// le superviseur réserve jusqu'à deux fois cette taille pour lire et valider un message
    /// (tampon, puis copie des images) ; une borne au-delà est une erreur de configuration
    /// (`u32::MAX` laisserait un bac à sable compromis réclamer 8 Gio). `api` lit ses
    /// réglages avec ses propres bornes, plus basses.
    pub const TAILLE_SORTIE_MAX: u32 = 256 * 1024 * 1024;

    /// Plafond **structurel** de `resolution_dpi` (choix Sigma) : au-delà, une page A4 dépasse
    /// déjà les dimensions que les bornes d'instance admettent.
    pub const RESOLUTION_DPI_MAX: u32 = 1200;

    /// Longueur de l'encodage binaire d'une limite (8 + 4 + 4 + 4 + 8 + 4 + 4 + 8 + 4).
    pub(crate) const LONGUEUR_ENCODEE: usize = 48;

    /// Vérifie que chaque borne est non nulle (une borne nulle refuserait tout, ou signalerait
    /// un réglage oublié) et que `taille_sortie` ne dépasse pas son plafond structurel.
    ///
    /// # Errors
    /// [`ErreurMessage::ChampInvalide`] pour la première borne nulle.
    pub const fn valider(&self) -> Result<(), ErreurMessage> {
        if self.taille_fichier == 0 {
            return Err(ErreurMessage::ChampInvalide("limite taille_fichier nulle"));
        }
        if self.pages == 0 {
            return Err(ErreurMessage::ChampInvalide("limite pages nulle"));
        }
        if self.largeur == 0 || self.hauteur == 0 || self.pixels == 0 {
            return Err(ErreurMessage::ChampInvalide("limite de dimensions nulle"));
        }
        if self.taille_sortie == 0 {
            return Err(ErreurMessage::ChampInvalide("limite taille_sortie nulle"));
        }
        if self.taille_sortie > Self::TAILLE_SORTIE_MAX {
            return Err(ErreurMessage::ChampInvalide(
                "limite taille_sortie excessive",
            ));
        }
        if self.delai_ms == 0 {
            return Err(ErreurMessage::ChampInvalide("limite delai_ms nulle"));
        }
        if self.memoire_octets == 0 {
            return Err(ErreurMessage::ChampInvalide("limite memoire_octets nulle"));
        }
        if self.resolution_dpi == 0 || self.resolution_dpi > Self::RESOLUTION_DPI_MAX {
            return Err(ErreurMessage::ChampInvalide("résolution hors plage"));
        }
        Ok(())
    }

    /// La taille du fichier est-elle admise ?
    ///
    /// # Errors
    /// [`CodeErreur::FichierTropGros`] au-delà de `taille_fichier`.
    pub const fn verifier_taille(&self, taille: u64) -> Result<(), CodeErreur> {
        if taille > self.taille_fichier {
            Err(CodeErreur::FichierTropGros)
        } else {
            Ok(())
        }
    }

    /// Le nombre de pages est-il admis ?
    ///
    /// # Errors
    /// [`CodeErreur::TropDePages`] au-delà de `pages`.
    pub const fn verifier_pages(&self, pages: u32) -> Result<(), CodeErreur> {
        if pages > self.pages {
            Err(CodeErreur::TropDePages)
        } else {
            Ok(())
        }
    }

    /// Les dimensions d'une image sont-elles admises ?
    ///
    /// # Errors
    /// [`CodeErreur::DimensionsExcessives`] si la largeur, la hauteur ou le nombre de pixels
    /// dépasse la borne.
    pub const fn verifier_dimensions(&self, d: Dimensions) -> Result<(), CodeErreur> {
        if d.largeur > self.largeur || d.hauteur > self.hauteur || d.pixels() > self.pixels {
            Err(CodeErreur::DimensionsExcessives)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Bornes **de test** (aucune valeur de production).
    pub(crate) const POUR_LES_TESTS: Limites = Limites {
        taille_fichier: 1_000_000,
        pages: 10,
        largeur: 4_000,
        hauteur: 3_000,
        pixels: 8_000_000,
        taille_sortie: 2_000_000,
        delai_ms: 30_000,
        memoire_octets: 512 * 1024 * 1024,
        resolution_dpi: 150,
    };

    #[test]
    fn bornes_nulles_refusees() {
        assert_eq!(POUR_LES_TESTS.valider(), Ok(()));
        let au_plafond = Limites {
            taille_sortie: Limites::TAILLE_SORTIE_MAX,
            ..POUR_LES_TESTS
        };
        assert_eq!(au_plafond.valider(), Ok(()));
        let l = POUR_LES_TESTS;
        for mauvaise in [
            Limites {
                taille_fichier: 0,
                ..l
            },
            Limites { pages: 0, ..l },
            Limites { largeur: 0, ..l },
            Limites { hauteur: 0, ..l },
            Limites { pixels: 0, ..l },
            Limites {
                taille_sortie: 0,
                ..l
            },
            Limites { delai_ms: 0, ..l },
            Limites {
                memoire_octets: 0,
                ..l
            },
            Limites {
                resolution_dpi: 0,
                ..l
            },
            Limites {
                resolution_dpi: Limites::RESOLUTION_DPI_MAX + 1,
                ..l
            },
        ] {
            assert!(matches!(
                mauvaise.valider(),
                Err(ErreurMessage::ChampInvalide(_))
            ));
        }
    }

    #[test]
    fn taille_pages_dimensions() {
        let l = POUR_LES_TESTS;
        assert_eq!(l.verifier_taille(1_000_000), Ok(()));
        assert_eq!(
            l.verifier_taille(1_000_001),
            Err(CodeErreur::FichierTropGros)
        );
        assert_eq!(l.verifier_pages(10), Ok(()));
        assert_eq!(l.verifier_pages(11), Err(CodeErreur::TropDePages));
        let ok = |largeur, hauteur| l.verifier_dimensions(Dimensions { largeur, hauteur });
        assert_eq!(ok(4_000, 2_000), Ok(()));
        assert_eq!(ok(4_001, 1), Err(CodeErreur::DimensionsExcessives));
        assert_eq!(ok(1, 3_001), Err(CodeErreur::DimensionsExcessives));
        // Chaque côté est dans la borne mais le produit la dépasse.
        assert_eq!(ok(4_000, 3_000), Err(CodeErreur::DimensionsExcessives));
        assert_eq!(
            ok(u32::MAX, u32::MAX),
            Err(CodeErreur::DimensionsExcessives)
        );
    }
}
