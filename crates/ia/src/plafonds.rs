//! Plafonds de coût et estimation du coût d'un appel (ADR 0039 point 4, décision B3) : fonctions
//! **pures**.
//!
//! **Aucune valeur par défaut** : les plafonds sont des réglages d'instance obligatoires et les
//! valeurs de départ se posent à la mesure. Sans plafonds configurés (`None`), **tout appel est
//! refusé** (`plafond_non_configure`). Les montants sont des [`Decimal`] (règle absolue 2), dans la
//! devise d'instance (réglage lu par `api`) ; ce module ne connaît aucune devise.
//!
//! Le cumul du mois est lu en base par `api` (résultats et réservations non soldées) ; ce module
//! ne fait que comparer et estimer.

use rust_decimal::{Decimal, RoundingStrategy};

/// Échelle (décimales) de tous les coûts : celle de la colonne `NUMERIC(20, 8)`.
pub const ECHELLE_COUT: u32 = 8;

/// Plafonds **par pièce**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlafondsPiece {
    /// Pages maximales envoyées pour une pièce (un appel).
    pub pages_max: u32,
    /// Appels maximaux au modèle pour une pièce (toutes étapes et tentatives confondues).
    pub appels_max: u32,
    /// Coût maximal cumulé d'une pièce.
    pub cout_max: Decimal,
}

/// Plafonds **du mois** pour un périmètre (un cabinet ou un dossier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlafondsMois {
    /// Coût maximal du mois civil.
    pub cout_max: Decimal,
    /// Pièces distinctes maximales du mois civil.
    pub pieces_max: u32,
}

/// Ensemble des plafonds de l'instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plafonds {
    /// Par pièce.
    pub piece: PlafondsPiece,
    /// Par mois et par cabinet.
    pub cabinet: PlafondsMois,
    /// Par mois et par dossier.
    pub dossier: PlafondsMois,
}

/// Consommation déjà enregistrée (lue en base par l'appelant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consommation {
    /// Appels déjà faits ou réservés pour la pièce.
    pub piece_appels: u32,
    /// Coût déjà consommé ou réservé pour la pièce.
    pub piece_cout: Decimal,
    /// La pièce est déjà comptée dans le mois (un appel antérieur ce mois-ci).
    pub piece_deja_comptee: bool,
    /// Coût du mois pour le cabinet.
    pub cabinet_cout: Decimal,
    /// Pièces distinctes du mois pour le cabinet.
    pub cabinet_pieces: u32,
    /// Coût du mois pour le dossier.
    pub dossier_cout: Decimal,
    /// Pièces distinctes du mois pour le dossier.
    pub dossier_pieces: u32,
}

/// Appel envisagé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppelEnvisage {
    /// Pages envoyées.
    pub pages: u32,
    /// Coût maximal estimé ([`Tarif::estimer_cout_max`]).
    pub cout_estime: Decimal,
}

/// Plafond atteint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plafond {
    /// Pages d'une pièce.
    PagesPiece,
    /// Appels d'une pièce.
    AppelsPiece,
    /// Coût d'une pièce.
    CoutPiece,
    /// Coût du mois du cabinet.
    CoutMoisCabinet,
    /// Pièces du mois du cabinet.
    PiecesMoisCabinet,
    /// Coût du mois du dossier.
    CoutMoisDossier,
    /// Pièces du mois du dossier.
    PiecesMoisDossier,
}

impl Plafond {
    /// Code stable (journaux techniques, alerte `plafond_ia`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::PagesPiece => "pages_piece",
            Self::AppelsPiece => "appels_piece",
            Self::CoutPiece => "cout_piece",
            Self::CoutMoisCabinet => "cout_mois_cabinet",
            Self::PiecesMoisCabinet => "pieces_mois_cabinet",
            Self::CoutMoisDossier => "cout_mois_dossier",
            Self::PiecesMoisDossier => "pieces_mois_dossier",
        }
    }
}

/// Refus de l'appel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusPlafond {
    /// Aucun plafond configuré : tout appel est refusé.
    NonConfigure,
    /// Un plafond serait dépassé.
    Depasse(Plafond),
    /// Dépassement de capacité du calcul (jamais une autorisation).
    Debordement,
}

impl RefusPlafond {
    /// Code du repli manuel (liste fermée de l'ADR 0039 point 3).
    #[must_use]
    pub const fn code_manuel(self) -> &'static str {
        match self {
            Self::NonConfigure => "plafond_non_configure",
            Self::Depasse(_) | Self::Debordement => "plafond",
        }
    }
}

/// Contrôle un appel avant son envoi. `plafonds` à `None` = rien de configuré : refus. Le premier
/// plafond atteint, dans l'ordre pièce, cabinet, dossier, est rendu.
///
/// # Errors
/// [`RefusPlafond`].
pub fn controler(
    plafonds: Option<&Plafonds>,
    conso: &Consommation,
    appel: &AppelEnvisage,
) -> Result<(), RefusPlafond> {
    let p = plafonds.ok_or(RefusPlafond::NonConfigure)?;
    let somme = |a: Decimal, b: Decimal| a.checked_add(b).ok_or(RefusPlafond::Debordement);
    let sup = |n: u32, plus: u32, max: u32| n.checked_add(plus).is_none_or(|t| t > max);
    let nouvelle = u32::from(!conso.piece_deja_comptee);

    if appel.pages > p.piece.pages_max {
        return Err(RefusPlafond::Depasse(Plafond::PagesPiece));
    }
    if sup(conso.piece_appels, 1, p.piece.appels_max) {
        return Err(RefusPlafond::Depasse(Plafond::AppelsPiece));
    }
    if somme(conso.piece_cout, appel.cout_estime)? > p.piece.cout_max {
        return Err(RefusPlafond::Depasse(Plafond::CoutPiece));
    }
    if somme(conso.cabinet_cout, appel.cout_estime)? > p.cabinet.cout_max {
        return Err(RefusPlafond::Depasse(Plafond::CoutMoisCabinet));
    }
    if sup(conso.cabinet_pieces, nouvelle, p.cabinet.pieces_max) {
        return Err(RefusPlafond::Depasse(Plafond::PiecesMoisCabinet));
    }
    if somme(conso.dossier_cout, appel.cout_estime)? > p.dossier.cout_max {
        return Err(RefusPlafond::Depasse(Plafond::CoutMoisDossier));
    }
    if sup(conso.dossier_pieces, nouvelle, p.dossier.pieces_max) {
        return Err(RefusPlafond::Depasse(Plafond::PiecesMoisDossier));
    }
    Ok(())
}

/// Tarif **déclaré** d'un modèle (fichier de l'exploitant ; aucun prix n'est connu du code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tarif {
    /// Prix d'un million de jetons entrants, dans la devise d'instance.
    pub entree_par_million: Decimal,
    /// Prix d'un million de jetons sortants.
    pub sortie_par_million: Decimal,
    /// Majorant déclaré des jetons entrants d'une page (image).
    pub jetons_par_page_max: u32,
}

const MILLION: Decimal = Decimal::from_parts(1_000_000, 0, 0, false, 0);

impl Tarif {
    fn cout(&self, entrants: u64, sortants: u64) -> Option<Decimal> {
        let e = Decimal::from(entrants).checked_mul(self.entree_par_million)?;
        let s = Decimal::from(sortants).checked_mul(self.sortie_par_million)?;
        let total = e.checked_add(s)?.checked_div(MILLION)?;
        // Arrondi **par excès** : une estimation est un majorant, un coût réel ne se sous-évalue pas.
        Some(total.round_dp_with_strategy(ECHELLE_COUT, RoundingStrategy::ToPositiveInfinity))
    }

    /// Majorant du coût d'un appel : `pages` pages au majorant déclaré, un texte de `octets_texte`
    /// octets (un jeton compte **au moins** un octet, donc le nombre d'octets majore le nombre de
    /// jetons), et `jetons_sortie_max` jetons de sortie (borne de la requête). `None` si le
    /// calcul déborde.
    #[must_use]
    pub fn estimer_cout_max(
        &self,
        pages: u32,
        octets_texte: usize,
        jetons_sortie_max: u32,
    ) -> Option<Decimal> {
        let entrants = u64::from(pages)
            .checked_mul(u64::from(self.jetons_par_page_max))?
            .checked_add(u64::try_from(octets_texte).ok()?)?;
        self.cout(entrants, u64::from(jetons_sortie_max))
    }

    /// Coût réel d'après les jetons que le fournisseur a comptés. `None` si le calcul déborde.
    #[must_use]
    pub fn cout_reel(&self, jetons_entrants: u32, jetons_sortants: u32) -> Option<Decimal> {
        self.cout(u64::from(jetons_entrants), u64::from(jetons_sortants))
    }
}
