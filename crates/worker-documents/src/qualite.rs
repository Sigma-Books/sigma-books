//! Indicateurs de qualité d'image **mesurés par le code du bac à sable** (ADR 0035 point 4,
//! amendement de la PR 4d-1 ; ADR 0039 point 6).
//!
//! Ce module ne porte que les **types** du protocole (version 3) et leur agrégation ; la mesure
//! elle-même est dans `mesure` (fonctionnalité `moteur` : elle ne tourne que dans le worker, sur
//! les pixels qu'il vient de rasteriser). Le superviseur lit les indicateurs, les revérifie
//! contre leurs bornes structurelles et les agrège ; il ne décode jamais un pixel. Les **seuils**
//! qui séparent « basse », « intermédiaire » et « suffisante » ne sont **pas** ici : ce sont des
//! réglages d'instance lus par `api` (jamais propres à un pays, ADR 0039).
//!
//! Aucun nombre à virgule : les indicateurs sont des entiers, calculés en arithmétique entière,
//! donc **déterministes** (mêmes octets, mêmes mesures). Ils ne portent aucune valeur monétaire
//! (règle absolue 2 sans objet).
//!
//! Un worker compromis peut annoncer n'importe quelle valeur **dans les bornes** : l'indicateur ne
//! rend une écriture que **éligible** à « élevé » (jamais validée sans humain, règle absolue 6) ;
//! un worker compromis peut déjà rendre des images quelconques (menace F4.6, ADR 0035).

use crate::message::Succes;

/// Plus grande valeur possible de la netteté : la variance d'un laplacien à quatre voisins sur
/// des luminances de 0 à 255 ne dépasse pas le carré de sa valeur extrême, `4 × 255 = 1 020`.
pub const NETTETE_MAX: u32 = 1_020 * 1_020;

/// Plus grande valeur du rognage, en pour-mille.
pub const ROGNAGE_MAX: u16 = 1_000;

/// Indicateurs d'**une** page rasterisée.
///
/// Mesurés sur une version réduite de la page (côté long au plus 1 600 pixels, réduction par
/// blocs entiers), en luminance de 0 à 255 : comparables d'une résolution à l'autre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndicateursPage {
    /// **Netteté** : variance du laplacien de la luminance (plus c'est grand, plus c'est net ;
    /// de 0 à [`NETTETE_MAX`]). Une page floue ou uniforme est proche de 0.
    pub nettete: u32,
    /// **Contraste** : écart, en niveaux de luminance, entre le 1er et le 99e centile (de 0
    /// à 255). Une page pâle ou délavée est proche de 0.
    pub contraste: u8,
    /// **Rognage**, en pour-mille : part la plus forte, sur les quatre bords, de pixels « encre »
    /// dans une bande de 2 % du côté court le long du bord. Un contenu coupé par le bord en
    /// donne une part non nulle, une marge blanche zéro (de 0 à [`ROGNAGE_MAX`]).
    pub rognage: u16,
}

impl IndicateursPage {
    /// Les trois valeurs sont-elles dans leurs bornes structurelles ?
    #[must_use]
    pub const fn dans_les_bornes(&self) -> bool {
        self.nettete <= NETTETE_MAX && self.rognage <= ROGNAGE_MAX
    }
}

/// Indicateurs d'un **document**, agrégés au pire des pages (choix Sigma : une page illisible
/// rend le document peu sûr ; une page blanche seule abaisse donc la qualité, ce qui est prudent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indicateurs {
    /// Nombre de pages du document.
    pub pages: u32,
    /// **Résolution** : plus petit côté court, en pixels, parmi les pages rasterisées (déduit
    /// des dimensions de l'en-tête revérifiées par le superviseur, pas annoncé par le worker).
    pub cote_court: u32,
    /// Netteté la plus basse, contraste le plus bas, rognage le plus haut des pages. `None` si
    /// **une page au moins n'a pas pu être mesurée** (échec de mesure, valeur hors bornes) :
    /// la qualité n'est alors **pas** suffisante, jamais « élevée » par défaut.
    pub mesure: Option<IndicateursPage>,
}

impl Succes {
    /// Indicateurs du document, au pire des pages.
    #[must_use]
    pub fn indicateurs(&self) -> Indicateurs {
        let cote_court = self
            .images
            .iter()
            .map(|i| i.largeur.min(i.hauteur))
            .min()
            .unwrap_or(0);
        let mesure = self
            .images
            .iter()
            .map(|i| i.indicateurs.filter(IndicateursPage::dans_les_bornes))
            .try_fold(None::<IndicateursPage>, |pire, page| {
                let page = page?;
                Some(Some(pire.map_or(page, |p| IndicateursPage {
                    nettete: p.nettete.min(page.nettete),
                    contraste: p.contraste.min(page.contraste),
                    rognage: p.rognage.max(page.rognage),
                })))
            })
            .flatten();
        Indicateurs {
            pages: self.pages,
            cote_court,
            mesure,
        }
    }
}
