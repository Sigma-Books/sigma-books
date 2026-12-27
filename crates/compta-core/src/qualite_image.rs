//! Qualité d'image d'une pièce : classement des **mesures** du bac à sable par des **seuils**
//! paramétrables (L4, PR 4d-2 ; ADR 0035 section M, ADR 0039 point 6 et amendement de la PR 4d-2).
//!
//! La mesure (résolution, netteté, contraste, rognage) vient **uniquement** du worker confiné ;
//! ce module ne la calcule pas, il la **classe** : [`QualiteImage::Basse`] (faible confiance),
//! [`QualiteImage::Intermediaire`] (jamais « élevé ») ou [`QualiteImage::Suffisante`]. Règles :
//! - **défaut sûr** : une mesure absente (jamais faite, échec, ancienne version du protocole,
//!   valeur invalide) n'est **jamais** « suffisante » ;
//! - **suffisante seulement si chaque indicateur** atteint son seuil. La mesure du document est
//!   celle du **pire des pages** (netteté et contraste les plus bas, rognage le plus haut :
//!   `worker_documents::Succes::indicateurs`) : comparer le pire d'un indicateur à son seuil
//!   revient à exiger que **toutes** les pages le respectent, jamais la moyenne ;
//! - les seuils sont des **réglages d'instance** (jamais propres à un pays), validés au
//!   chargement ([`SeuilsQualiteImage::nouveaux`]) ; les valeurs de départ
//!   ([`SeuilsQualiteImage::DE_DEPART`]) sont un **choix Sigma** à étalonner : aucun moteur de
//!   référence (Odoo, Tryton, OCA, Dolibarr) ne mesure la qualité d'un scan.
//!
//! Entiers seulement (aucune valeur monétaire : règle absolue 2 sans objet) ; aucune panique.

use std::fmt;

use crate::confiance::QualiteImage;

/// Plus grande netteté possible (variance d'un laplacien à quatre voisins de luminances 0 à 255).
pub const NETTETE_MAX: u32 = 1_020 * 1_020;
/// Plus grand contraste possible (niveaux de luminance).
pub const CONTRASTE_MAX: u8 = 255;
/// Plus grand rognage possible, en pour-mille.
pub const ROGNAGE_MAX: u16 = 1_000;
/// Plus grande résolution acceptée (côté court, en pixels) : borne structurelle des seuils.
pub const RESOLUTION_MAX: u32 = 100_000;

/// Planchers et plafonds des seuils : **choix Sigma** (ADR 0039, amendement de la PR 4d-2), la
/// moitié (planchers) ou le double (plafond du rognage) de [`SeuilsQualiteImage::DE_DEPART`].
/// Au-delà, un seuil neutraliserait la condition (netteté 1, contraste 1, rognage 1 000 ‰ :
/// toute page passerait) : la configuration est refusée.
pub mod limites {
    /// Résolution « suffisante » : au moins (côté court, pixels).
    pub const RESOLUTION_SUFFISANTE_MIN: u32 = 500;
    /// Résolution « basse » : au moins.
    pub const RESOLUTION_BASSE_MIN: u32 = 250;
    /// Netteté « suffisante » : au moins.
    pub const NETTETE_SUFFISANTE_MIN: u32 = 250;
    /// Netteté « basse » : au moins.
    pub const NETTETE_BASSE_MIN: u32 = 50;
    /// Contraste « suffisant » : au moins.
    pub const CONTRASTE_SUFFISANT_MIN: u8 = 50;
    /// Contraste « bas » : au moins.
    pub const CONTRASTE_BAS_MIN: u8 = 20;
    /// Rognage « suffisant » : au plus (pour-mille).
    pub const ROGNAGE_SUFFISANT_MAX_PLAFOND: u16 = 40;
    /// Rognage « bas » : au plus (pour-mille).
    pub const ROGNAGE_BAS_MIN_PLAFOND: u16 = 300;
}

/// Mesure d'un **document** (au pire de ses pages), telle que le bac à sable la rapporte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MesureImage {
    cote_court: u32,
    nettete: u32,
    contraste: u8,
    rognage: u16,
}

impl MesureImage {
    /// Mesure validée contre ses bornes structurelles ; `None` si une valeur est hors borne
    /// (la mesure est alors **absente**, jamais corrigée).
    #[must_use]
    pub const fn nouvelle(
        cote_court: u32,
        nettete: u32,
        contraste: u8,
        rognage: u16,
    ) -> Option<Self> {
        if cote_court == 0
            || cote_court > RESOLUTION_MAX
            || nettete > NETTETE_MAX
            || rognage > ROGNAGE_MAX
        {
            return None;
        }
        Some(Self {
            cote_court,
            nettete,
            contraste,
            rognage,
        })
    }

    /// Plus petit côté court des pages, en pixels.
    #[must_use]
    pub const fn cote_court(&self) -> u32 {
        self.cote_court
    }

    /// Netteté la plus basse des pages.
    #[must_use]
    pub const fn nettete(&self) -> u32 {
        self.nettete
    }

    /// Contraste le plus bas des pages.
    #[must_use]
    pub const fn contraste(&self) -> u8 {
        self.contraste
    }

    /// Rognage le plus haut des pages, en pour-mille.
    #[must_use]
    pub const fn rognage(&self) -> u16 {
        self.rognage
    }
}

/// Seuils de classement. Pour la résolution, la netteté et le contraste, **plus grand = mieux** :
/// sous `*_basse` la qualité est basse, à partir de `*_suffisante` elle est suffisante. Pour le
/// rognage, **plus petit = mieux** : au-dessus de `rognage_basse_min` elle est basse, jusqu'à
/// `rognage_suffisant_max` elle est suffisante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeuilsQualiteImage {
    resolution_basse: u32,
    resolution_suffisante: u32,
    nettete_basse: u32,
    nettete_suffisante: u32,
    contraste_basse: u8,
    contraste_suffisant: u8,
    rognage_suffisant_max: u16,
    rognage_basse_min: u16,
}

/// Seuil refusé au chargement (le nom du réglage, jamais sa valeur).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErreurSeuils(pub &'static str);

impl fmt::Display for ErreurSeuils {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "seuils de qualité d'image invalides : {}", self.0)
    }
}

impl std::error::Error for ErreurSeuils {}

impl SeuilsQualiteImage {
    /// Valeurs de départ, **choix Sigma** (aucune source ne les fixe), à étalonner sur le jeu
    /// synthétique des dégradations (PR 15b-2b-3) puis sur le jeu réel (B4). Délibérément
    /// strictes : elles ne rendent « élevé » que plus rare, jamais plus facile.
    pub const DE_DEPART: Self = Self {
        resolution_basse: 500,
        resolution_suffisante: 1_000,
        nettete_basse: 100,
        nettete_suffisante: 500,
        contraste_basse: 40,
        contraste_suffisant: 100,
        rognage_suffisant_max: 20,
        rognage_basse_min: 150,
    };

    /// Vrai si un seuil est **plus permissif** que [`Self::DE_DEPART`] (valeur de départ plus
    /// stricte relâchée) : à signaler au démarrage, jamais silencieux.
    #[must_use]
    pub const fn plus_permissifs_que_de_depart(&self) -> bool {
        let d = Self::DE_DEPART;
        self.resolution_basse < d.resolution_basse
            || self.resolution_suffisante < d.resolution_suffisante
            || self.nettete_basse < d.nettete_basse
            || self.nettete_suffisante < d.nettete_suffisante
            || self.contraste_basse < d.contraste_basse
            || self.contraste_suffisant < d.contraste_suffisant
            || self.rognage_suffisant_max > d.rognage_suffisant_max
            || self.rognage_basse_min > d.rognage_basse_min
    }

    /// Seuils de résolution (basse, suffisante), en pixels du côté court.
    #[must_use]
    pub const fn resolution(&self) -> (u32, u32) {
        (self.resolution_basse, self.resolution_suffisante)
    }

    /// Seuils de netteté (basse, suffisante).
    #[must_use]
    pub const fn nettete(&self) -> (u32, u32) {
        (self.nettete_basse, self.nettete_suffisante)
    }

    /// Seuils de contraste (basse, suffisant).
    #[must_use]
    pub const fn contraste(&self) -> (u8, u8) {
        (self.contraste_basse, self.contraste_suffisant)
    }

    /// Seuils de rognage, en pour-mille (suffisant jusqu'à `.0`, bas au-dessus de `.1`).
    #[must_use]
    pub const fn rognage(&self) -> (u16, u16) {
        (self.rognage_suffisant_max, self.rognage_basse_min)
    }

    /// Seuils validés : chaque paire est ordonnée, chaque seuil respecte son **plancher** (ou son
    /// **plafond** pour le rognage : [`limites`]), de sorte qu'aucune condition n'est neutralisée,
    /// et aucun n'excède sa borne structurelle.
    ///
    /// # Errors
    /// [`ErreurSeuils`] portant le nom du premier réglage incohérent.
    #[allow(clippy::too_many_arguments)]
    pub const fn nouveaux(
        resolution_basse: u32,
        resolution_suffisante: u32,
        nettete_basse: u32,
        nettete_suffisante: u32,
        contraste_basse: u8,
        contraste_suffisant: u8,
        rognage_suffisant_max: u16,
        rognage_basse_min: u16,
    ) -> Result<Self, ErreurSeuils> {
        if resolution_suffisante < limites::RESOLUTION_SUFFISANTE_MIN
            || resolution_suffisante > RESOLUTION_MAX
            || resolution_basse < limites::RESOLUTION_BASSE_MIN
            || resolution_basse > resolution_suffisante
        {
            return Err(ErreurSeuils("resolution"));
        }
        if nettete_suffisante < limites::NETTETE_SUFFISANTE_MIN
            || nettete_suffisante > NETTETE_MAX
            || nettete_basse < limites::NETTETE_BASSE_MIN
            || nettete_basse > nettete_suffisante
        {
            return Err(ErreurSeuils("nettete"));
        }
        if contraste_suffisant < limites::CONTRASTE_SUFFISANT_MIN
            || contraste_basse < limites::CONTRASTE_BAS_MIN
            || contraste_basse > contraste_suffisant
        {
            return Err(ErreurSeuils("contraste"));
        }
        if rognage_basse_min > limites::ROGNAGE_BAS_MIN_PLAFOND
            || rognage_suffisant_max > limites::ROGNAGE_SUFFISANT_MAX_PLAFOND
            || rognage_suffisant_max > rognage_basse_min
        {
            return Err(ErreurSeuils("rognage"));
        }
        Ok(Self {
            resolution_basse,
            resolution_suffisante,
            nettete_basse,
            nettete_suffisante,
            contraste_basse,
            contraste_suffisant,
            rognage_suffisant_max,
            rognage_basse_min,
        })
    }
}

/// Indicateur qui n'atteint pas son seuil « suffisant » (ou absence de mesure).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DefautImage {
    /// Aucune mesure valide : jamais « suffisante » par défaut.
    NonMesuree,
    /// Résolution trop faible.
    Resolution,
    /// Image floue.
    Nettete,
    /// Contraste trop faible.
    Contraste,
    /// Contenu coupé par un bord.
    Rognage,
}

impl DefautImage {
    /// Code stable (raison de confiance), jamais un contenu de pièce.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NonMesuree => "qualite_image_non_mesuree",
            Self::Resolution => "qualite_image_resolution",
            Self::Nettete => "qualite_image_nettete",
            Self::Contraste => "qualite_image_contraste",
            Self::Rognage => "qualite_image_rognage",
        }
    }

    /// Libellé à afficher (texte seul).
    #[must_use]
    pub const fn libelle(self) -> &'static str {
        match self {
            Self::NonMesuree => "image de qualité non mesurée",
            Self::Resolution => "image de qualité insuffisante : résolution",
            Self::Nettete => "image de qualité insuffisante : netteté",
            Self::Contraste => "image de qualité insuffisante : contraste",
            Self::Rognage => "image de qualité insuffisante : rognage",
        }
    }
}

/// Classe de qualité d'un document et indicateurs fautifs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvaluationImage {
    /// Classe, que le score de confiance lit.
    pub classe: QualiteImage,
    /// Indicateurs sous leur seuil « suffisant », dans un ordre fixe, sans doublon ; vide si et
    /// seulement si la classe est « suffisante ».
    pub defauts: Vec<DefautImage>,
}

/// Classe une mesure. **Sans mesure : « intermédiaire »** (jamais « suffisante », jamais
/// « basse » pour une simple absence : la pièce reste exploitable, seul « élevé » est fermé).
#[must_use]
pub fn evaluer_image(mesure: Option<MesureImage>, seuils: &SeuilsQualiteImage) -> EvaluationImage {
    let Some(m) = mesure else {
        return EvaluationImage {
            classe: QualiteImage::Intermediaire,
            defauts: vec![DefautImage::NonMesuree],
        };
    };
    let mut defauts = Vec::new();
    let mut basse = false;
    if m.cote_court < seuils.resolution_suffisante {
        defauts.push(DefautImage::Resolution);
        basse |= m.cote_court < seuils.resolution_basse;
    }
    if m.nettete < seuils.nettete_suffisante {
        defauts.push(DefautImage::Nettete);
        basse |= m.nettete < seuils.nettete_basse;
    }
    if m.contraste < seuils.contraste_suffisant {
        defauts.push(DefautImage::Contraste);
        basse |= m.contraste < seuils.contraste_basse;
    }
    if m.rognage > seuils.rognage_suffisant_max {
        defauts.push(DefautImage::Rognage);
        basse |= m.rognage > seuils.rognage_basse_min;
    }
    let classe = if defauts.is_empty() {
        QualiteImage::Suffisante
    } else if basse {
        QualiteImage::Basse
    } else {
        QualiteImage::Intermediaire
    };
    EvaluationImage { classe, defauts }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const S: SeuilsQualiteImage = SeuilsQualiteImage::DE_DEPART;

    fn bonne() -> MesureImage {
        MesureImage::nouvelle(1_240, 2_000, 200, 0).unwrap()
    }

    fn mesure(c: u32, n: u32, k: u8, r: u16) -> Option<MesureImage> {
        MesureImage::nouvelle(c, n, k, r)
    }

    #[test]
    fn les_valeurs_de_depart_sont_valides() {
        let s = SeuilsQualiteImage::nouveaux(500, 1_000, 100, 500, 40, 100, 20, 150).unwrap();
        assert_eq!(s, SeuilsQualiteImage::DE_DEPART);
    }

    #[test]
    fn une_image_nette_contrastee_et_entiere_est_suffisante() {
        let e = evaluer_image(Some(bonne()), &S);
        assert_eq!(e.classe, QualiteImage::Suffisante);
        assert_eq!(e.defauts, Vec::new());
    }

    #[test]
    fn chaque_degradation_abaisse_la_classe_et_nomme_son_indicateur() {
        // Intermédiaire : sous « suffisant », au-dessus de « bas ».
        for (m, d) in [
            (mesure(800, 2_000, 200, 0), DefautImage::Resolution),
            (mesure(1_240, 300, 200, 0), DefautImage::Nettete),
            (mesure(1_240, 2_000, 70, 0), DefautImage::Contraste),
            (mesure(1_240, 2_000, 200, 60), DefautImage::Rognage),
        ] {
            let e = evaluer_image(m, &S);
            assert_eq!(e.classe, QualiteImage::Intermediaire, "{d:?}");
            assert_eq!(e.defauts, vec![d]);
        }
        // Basse : sous le seuil bas.
        for (m, d) in [
            (mesure(300, 2_000, 200, 0), DefautImage::Resolution),
            (mesure(1_240, 20, 200, 0), DefautImage::Nettete),
            (mesure(1_240, 2_000, 10, 0), DefautImage::Contraste),
            (mesure(1_240, 2_000, 200, 400), DefautImage::Rognage),
        ] {
            let e = evaluer_image(m, &S);
            assert_eq!(e.classe, QualiteImage::Basse, "{d:?}");
            assert_eq!(e.defauts, vec![d]);
        }
    }

    #[test]
    fn les_seuils_neutralisants_sont_refuses_et_les_planchers_acceptes() {
        let n = SeuilsQualiteImage::nouveaux;
        // Chaque réglage neutralisant (une page quelconque passerait) est refusé.
        assert_eq!(
            n(1, 1, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(500, 1_000, 1, 1, 40, 100, 20, 150),
            Err(ErreurSeuils("nettete"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 1, 1, 20, 150),
            Err(ErreurSeuils("contraste"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 40, 100, ROGNAGE_MAX, ROGNAGE_MAX),
            Err(ErreurSeuils("rognage"))
        );
        // Un cran sous chaque plancher (ou au-dessus du plafond) est refusé, le plancher passe.
        assert_eq!(
            n(249, 1_000, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(250, 499, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(500, 1_000, 100, 249, 40, 100, 20, 150),
            Err(ErreurSeuils("nettete"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 40, 49, 20, 150),
            Err(ErreurSeuils("contraste"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 40, 100, 41, 150),
            Err(ErreurSeuils("rognage"))
        );
        let plancher = n(250, 500, 50, 250, 20, 50, 40, 300).unwrap();
        assert!(plancher.plus_permissifs_que_de_depart());
    }

    #[test]
    fn seules_des_valeurs_plus_permissives_que_de_depart_sont_signalees() {
        assert!(!SeuilsQualiteImage::DE_DEPART.plus_permissifs_que_de_depart());
        // Plus strict : aucun signal.
        let strict = SeuilsQualiteImage::nouveaux(600, 1_200, 200, 800, 60, 120, 10, 100).unwrap();
        assert!(!strict.plus_permissifs_que_de_depart());
        // Un seul seuil relâché suffit.
        for permissifs in [
            SeuilsQualiteImage::nouveaux(500, 900, 100, 500, 40, 100, 20, 150),
            SeuilsQualiteImage::nouveaux(500, 1_000, 100, 400, 40, 100, 20, 150),
            SeuilsQualiteImage::nouveaux(500, 1_000, 100, 500, 40, 90, 20, 150),
            SeuilsQualiteImage::nouveaux(500, 1_000, 100, 500, 40, 100, 30, 150),
            SeuilsQualiteImage::nouveaux(500, 1_000, 100, 500, 40, 100, 20, 200),
        ] {
            assert!(permissifs.unwrap().plus_permissifs_que_de_depart());
        }
    }

    #[test]
    fn les_bornes_des_seuils_sont_inclusives_du_bon_cote() {
        // Exactement « suffisant » : suffisante ; exactement « bas » : intermédiaire.
        assert_eq!(
            evaluer_image(mesure(1_000, 500, 100, 20), &S).classe,
            QualiteImage::Suffisante
        );
        assert_eq!(
            evaluer_image(mesure(500, 100, 40, 150), &S).classe,
            QualiteImage::Intermediaire
        );
    }

    #[test]
    fn sans_mesure_jamais_suffisante() {
        let e = evaluer_image(None, &S);
        assert_eq!(e.classe, QualiteImage::Intermediaire);
        assert_eq!(e.defauts, vec![DefautImage::NonMesuree]);
    }

    #[test]
    fn une_mesure_hors_borne_n_existe_pas() {
        assert!(MesureImage::nouvelle(0, 0, 0, 0).is_none());
        assert!(MesureImage::nouvelle(1, NETTETE_MAX + 1, 0, 0).is_none());
        assert!(MesureImage::nouvelle(1, 0, 0, ROGNAGE_MAX + 1).is_none());
        assert!(MesureImage::nouvelle(RESOLUTION_MAX + 1, 0, 0, 0).is_none());
        assert!(MesureImage::nouvelle(1, NETTETE_MAX, 255, ROGNAGE_MAX).is_some());
    }

    #[test]
    fn les_seuils_incoherents_sont_refuses() {
        let n = SeuilsQualiteImage::nouveaux;
        assert_eq!(
            n(1_001, 1_000, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(0, 0, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(500, RESOLUTION_MAX + 1, 100, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("resolution"))
        );
        assert_eq!(
            n(500, 1_000, 501, 500, 40, 100, 20, 150),
            Err(ErreurSeuils("nettete"))
        );
        assert_eq!(
            n(500, 1_000, 0, 0, 40, 100, 20, 150),
            Err(ErreurSeuils("nettete"))
        );
        assert_eq!(
            n(500, 1_000, 100, NETTETE_MAX + 1, 40, 100, 20, 150),
            Err(ErreurSeuils("nettete"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 101, 100, 20, 150),
            Err(ErreurSeuils("contraste"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 0, 0, 20, 150),
            Err(ErreurSeuils("contraste"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 40, 100, 151, 150),
            Err(ErreurSeuils("rognage"))
        );
        assert_eq!(
            n(500, 1_000, 100, 500, 40, 100, 20, ROGNAGE_MAX + 1),
            Err(ErreurSeuils("rognage"))
        );
        // Le message ne recopie aucune valeur.
        assert!(!ErreurSeuils("nettete").to_string().contains("500"));
    }

    proptest! {
        /// Aucune panique, et « suffisante » seulement sans défaut ; « basse » seulement avec.
        #[test]
        fn classement_total_et_coherent(
            c in 0u32..200_000, n in 0u32..2_000_000, k in 0u8..=255, r in 0u16..2_000,
            mesuree in any::<bool>(),
        ) {
            let m = if mesuree { MesureImage::nouvelle(c, n, k, r) } else { None };
            let e = evaluer_image(m, &S);
            prop_assert_eq!(e.classe == QualiteImage::Suffisante, e.defauts.is_empty());
            if m.is_none() {
                prop_assert_ne!(e.classe, QualiteImage::Suffisante);
            }
        }

        /// Dégrader un indicateur n'améliore jamais la classe (monotonie).
        #[test]
        fn degrader_n_ameliore_jamais(
            c in 1u32..5_000, n in 0u32..5_000, k in 0u8..=255, r in 0u16..=1_000,
            dc in 0u32..2_000, dn in 0u32..2_000, dk in 0u8..=255, dr in 0u16..500,
        ) {
            let avant = MesureImage::nouvelle(c, n, k, r);
            let apres = MesureImage::nouvelle(
                c.saturating_sub(dc).max(1),
                n.saturating_sub(dn),
                k.saturating_sub(dk),
                r.saturating_add(dr).min(ROGNAGE_MAX),
            );
            prop_assert!(
                evaluer_image(apres, &S).classe <= evaluer_image(avant, &S).classe
            );
        }

        /// Des seuils valides classent toute mesure sans panique ; des seuils refusés ne
        /// donnent aucune valeur.
        #[test]
        fn seuils_arbitraires_sans_panique(
            a in any::<u32>(), b in any::<u32>(), c in any::<u32>(), d in any::<u32>(),
            e in any::<u8>(), f in any::<u8>(), g in any::<u16>(), h in any::<u16>(),
        ) {
            if let Ok(s) = SeuilsQualiteImage::nouveaux(a, b, c, d, e, f, g, h) {
                let _ = evaluer_image(MesureImage::nouvelle(1, 0, 0, 0), &s);
                let _ = evaluer_image(Some(bonne()), &s);
            }
        }
    }
}
