//! Politique de localisation des traitements (ADR 0036 point 2) : fonction **pure**, refus par
//! défaut.
//!
//! La politique est une **donnée de configuration** sans valeur par défaut qui autorise quoi que
//! ce soit : `api` la lit du fichier de l'exploitant et des paramètres du dossier, puis appelle
//! [`evaluer`] **à chaque étape** (désactiver à mi-parcours arrête le traitement). Aucun octet
//! n'est envoyé si la décision est un refus.
//!
//! Ce code **n'interprète aucun texte de loi** et ne dépend d'aucun pays : il compare le pays où
//! le traitement a lieu (région déclarée du fournisseur) à celui du dossier, lit les listes
//! déclarées et exige, hors du pays du dossier, une attestation que l'exploitant a consignée. La
//! seule donnée que le paquet de pays fournit ici est [`ExigencesPays::stockage_territoire`]
//! (ADR 0036 point 3) ; une attestation **ne prouve rien** au code, elle consigne une déclaration.
//!
//! Un dossier ne peut que **restreindre** (ADR 0036 point 2) : propriété vérifiée dans
//! `tests/politique.rs` (restreindre ne transforme jamais un refus en autorisation).

use std::collections::BTreeSet;
use std::fmt;

use crate::schema::Etape;

/// Erreur de construction d'un identifiant de politique (aucune valeur recopiée).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurPolitique {
    /// Nom logique hors de `^[a-z0-9_]{1,40}$`.
    #[error("nom logique invalide")]
    NomInvalide,
    /// Code de pays hors de `^[A-Z]{2}$`.
    #[error("code de pays invalide")]
    PaysInvalide,
    /// Politique incohérente (région ou fournisseur en double, référence inconnue).
    #[error("politique incohérente")]
    Incoherente,
}

/// Nom logique d'un fournisseur, d'une région ou d'un modèle : `^[a-z0-9_]{1,40}$`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NomLogique(String);

impl NomLogique {
    /// Construit un nom logique.
    ///
    /// # Errors
    /// [`ErreurPolitique::NomInvalide`].
    pub fn new(texte: &str) -> Result<Self, ErreurPolitique> {
        let valide = (1..=40).contains(&texte.len())
            && texte
                .bytes()
                .all(|o| o.is_ascii_lowercase() || o.is_ascii_digit() || o == b'_');
        if valide {
            Ok(Self(texte.to_owned()))
        } else {
            Err(ErreurPolitique::NomInvalide)
        }
    }

    /// Le nom.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NomLogique {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Code de pays sur deux lettres majuscules (`^[A-Z]{2}$`). Aucune liste de pays dans le code.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CodePays(String);

impl CodePays {
    /// Construit un code de pays.
    ///
    /// # Errors
    /// [`ErreurPolitique::PaysInvalide`].
    pub fn new(texte: &str) -> Result<Self, ErreurPolitique> {
        if texte.len() == 2 && texte.bytes().all(|o| o.is_ascii_uppercase()) {
            Ok(Self(texte.to_owned()))
        } else {
            Err(ErreurPolitique::PaysInvalide)
        }
    }

    /// Le code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CodePays {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Classe de données envoyée au modèle (ADR 0036 point 2, ADR 0038 point 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClasseDonnees {
    /// Pages rasterisées de la pièce.
    ImagesPiece,
    /// Champs extraits (émetteur, libellés de lignes, taux).
    ChampsExtraits,
    /// Contexte d'imputation (comptes candidats, historique du même tiers sans montant).
    ContexteImputation,
}

impl ClasseDonnees {
    /// Code stable (fichier de politique, journaux).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ImagesPiece => "images_piece",
            Self::ChampsExtraits => "champs_extraits",
            Self::ContexteImputation => "contexte_imputation",
        }
    }

    /// Classe d'après son code.
    #[must_use]
    pub fn depuis_code(code: &str) -> Option<Self> {
        [
            Self::ImagesPiece,
            Self::ChampsExtraits,
            Self::ContexteImputation,
        ]
        .into_iter()
        .find(|c| c.code() == code)
    }

    /// Classes que **porte** une étape (ADR 0038 point 1) : la classification et l'extraction
    /// lisent les images ; l'imputation reçoit les champs extraits et le contexte d'imputation,
    /// jamais l'image. Sert à construire la [`DemandeTraitement`] sans que l'appelant ne la
    /// décrive à la main.
    #[must_use]
    pub fn de_l_etape(etape: Etape) -> BTreeSet<Self> {
        match etape {
            Etape::Classification | Etape::Extraction => BTreeSet::from([Self::ImagesPiece]),
            Etape::Imputation => BTreeSet::from([Self::ChampsExtraits, Self::ContexteImputation]),
        }
    }
}

/// Mode d'hébergement d'une région de traitement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeHebergement {
    /// Modèle sous le contrôle de l'exploitant de l'instance.
    Instance,
    /// Service d'un tiers.
    Tiers,
}

/// Région de traitement d'un fournisseur : où le traitement a lieu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// Nom logique de la région.
    pub nom: NomLogique,
    /// Pays où le traitement a lieu.
    pub pays: CodePays,
    /// Mode d'hébergement.
    pub mode: ModeHebergement,
}

/// Engagements contractuels **déclarés** par l'exploitant (vérifiés par un humain avant la
/// première pièce réelle ; le code ne les prouve pas).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engagements {
    /// Le contrat exclut toute rétention des données par le fournisseur.
    pub aucune_retention: bool,
    /// Le contrat exclut tout entraînement sur les données.
    pub aucun_entrainement: bool,
}

/// Fournisseur déclaré (sans son adresse ni son protocole : ce sont des affaires de `api`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FournisseurDeclare {
    /// Nom logique.
    pub nom: NomLogique,
    /// Régions où il peut s'exécuter.
    pub regions: Vec<Region>,
    /// Étapes autorisées.
    pub etapes: BTreeSet<Etape>,
    /// Classes de données autorisées.
    pub classes: BTreeSet<ClasseDonnees>,
    /// Engagements déclarés.
    pub engagements: Engagements,
}

/// Triplet autorisé pour les dossiers d'un pays : fournisseur, région, étapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutorisationPays {
    /// Pays du dossier.
    pub pays_dossier: CodePays,
    /// Fournisseur.
    pub fournisseur: NomLogique,
    /// Région.
    pub region: NomLogique,
    /// Étapes permises pour ce triplet.
    pub etapes: BTreeSet<Etape>,
}

/// Attestation de formalités : l'exploitant **déclare** avoir accompli celles qu'exige le pays
/// du dossier pour ce traitement hors territoire. Aucune référence ici : elle n'est pas lue par
/// le code (elle reste dans le fichier de l'exploitant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    /// Pays du dossier concerné.
    pub pays_dossier: CodePays,
    /// Fournisseur.
    pub fournisseur: NomLogique,
    /// Région.
    pub region: NomLogique,
}

/// Politique d'**instance** : refus par défaut.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolitiqueInstance {
    /// `SIGMA_IA_ACTIVEE` : premier des trois interrupteurs.
    pub activee: bool,
    /// Fournisseurs déclarés.
    pub fournisseurs: Vec<FournisseurDeclare>,
    /// Triplets autorisés, par pays de dossier.
    pub autorisations: Vec<AutorisationPays>,
    /// Attestations consignées.
    pub attestations: Vec<Attestation>,
}

impl PolitiqueInstance {
    /// Contrôle la cohérence : noms de fournisseurs et de régions uniques, autorisations et
    /// attestations qui désignent un fournisseur et une région **déclarés**, étapes d'une
    /// autorisation incluses dans celles du fournisseur.
    ///
    /// # Errors
    /// [`ErreurPolitique::Incoherente`].
    pub fn controler(&self) -> Result<(), ErreurPolitique> {
        let mut vus = BTreeSet::new();
        for f in &self.fournisseurs {
            if !vus.insert(f.nom.as_str()) {
                return Err(ErreurPolitique::Incoherente);
            }
            let mut regions = BTreeSet::new();
            if f.regions.is_empty()
                || f.etapes.is_empty()
                || f.classes.is_empty()
                || !f.regions.iter().all(|r| regions.insert(r.nom.as_str()))
            {
                return Err(ErreurPolitique::Incoherente);
            }
        }
        for a in &self.autorisations {
            let f = self
                .fournisseur(&a.fournisseur)
                .ok_or(ErreurPolitique::Incoherente)?;
            if f.region(&a.region).is_none() || !a.etapes.is_subset(&f.etapes) {
                return Err(ErreurPolitique::Incoherente);
            }
        }
        for t in &self.attestations {
            let f = self
                .fournisseur(&t.fournisseur)
                .ok_or(ErreurPolitique::Incoherente)?;
            if f.region(&t.region).is_none() {
                return Err(ErreurPolitique::Incoherente);
            }
        }
        Ok(())
    }

    /// Fournisseur déclaré de ce nom.
    #[must_use]
    pub fn fournisseur(&self, nom: &NomLogique) -> Option<&FournisseurDeclare> {
        self.fournisseurs.iter().find(|f| &f.nom == nom)
    }
}

impl FournisseurDeclare {
    /// Région déclarée de ce nom.
    #[must_use]
    pub fn region(&self, nom: &NomLogique) -> Option<&Region> {
        self.regions.iter().find(|r| &r.nom == nom)
    }
}

/// Restriction facultative d'un dossier : `None` = pas de restriction sur cette dimension. Un
/// dossier ne peut que **restreindre**.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RestrictionDossier {
    /// Fournisseurs permis.
    pub fournisseurs: Option<BTreeSet<NomLogique>>,
    /// Régions permises.
    pub regions: Option<BTreeSet<NomLogique>>,
    /// Étapes permises.
    pub etapes: Option<BTreeSet<Etape>>,
    /// Classes de données permises.
    pub classes: Option<BTreeSet<ClasseDonnees>>,
}

/// Réglage d'un dossier (`parametre_ia_dossier`) : `ia_active` est faux tant que personne ne le
/// pose.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParametreDossier {
    /// Interrupteur du dossier.
    pub ia_active: bool,
    /// Restriction du dossier.
    pub restriction: RestrictionDossier,
}

/// Ce que le paquet de pays dit du pays du dossier (ADR 0036 point 3). Absent du paquet = faux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExigencesPays {
    /// Les factures doivent être stockées sur le territoire (règle de stockage du paquet).
    pub stockage_territoire: bool,
}

/// Traitement envisagé, pour **une** étape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeTraitement {
    /// Pays du dossier.
    pub pays_dossier: CodePays,
    /// Fournisseur visé.
    pub fournisseur: NomLogique,
    /// Région visée.
    pub region: NomLogique,
    /// Étape.
    pub etape: Etape,
    /// Classes de données qui partiraient.
    pub classes: BTreeSet<ClasseDonnees>,
}

/// Motif de refus : code stable (ADR 0036 point 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotifRefus {
    /// Un des interrupteurs (instance, dossier) est éteint.
    IaDesactivee,
    /// Fournisseur, région, étape ou classe de données non autorisés (instance ou dossier).
    LocalisationRefusee,
    /// Hors territoire sans attestation de formalités.
    FormalitesAbsentes,
    /// Le paquet exige le stockage sur le territoire et la rétention déclarée n'est pas
    /// « aucune ».
    RetentionDeclaree,
}

impl MotifRefus {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::IaDesactivee => "ia_desactivee",
            Self::LocalisationRefusee => "localisation_refusee",
            Self::FormalitesAbsentes => "formalites_absentes",
            Self::RetentionDeclaree => "retention_declaree",
        }
    }

    /// Code du repli manuel qui correspond (liste fermée de l'ADR 0039 point 3).
    #[must_use]
    pub const fn code_manuel(self) -> &'static str {
        match self {
            Self::IaDesactivee => "ia_desactivee",
            Self::LocalisationRefusee | Self::FormalitesAbsentes | Self::RetentionDeclaree => {
                "localisation_refusee"
            }
        }
    }
}

/// Décision de la politique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Autorisé ; `hors_territoire` dit si le traitement a lieu hors du pays du dossier.
    Autorise {
        /// Région de traitement dans un autre pays que celui du dossier.
        hors_territoire: bool,
    },
    /// Refusé, avec son motif.
    Refuse(MotifRefus),
}

impl Decision {
    /// Vrai si le traitement est autorisé.
    #[must_use]
    pub const fn est_autorise(&self) -> bool {
        matches!(self, Self::Autorise { .. })
    }
}

fn permis<T: Ord>(restriction: Option<&BTreeSet<T>>, valeur: &T) -> bool {
    restriction.is_none_or(|ensemble| ensemble.contains(valeur))
}

/// Évalue la politique pour une étape. Le premier refus rencontré l'emporte, dans l'ordre :
/// interrupteurs ; fournisseur, région, étape et classes déclarés ; triplet autorisé pour le pays
/// du dossier ; restriction du dossier ; attestation (hors territoire) ; rétention déclarée.
///
/// Pure : aucune base, aucune horloge, aucun réseau.
#[must_use]
pub fn evaluer(
    politique: &PolitiqueInstance,
    dossier: &ParametreDossier,
    exigences: ExigencesPays,
    demande: &DemandeTraitement,
) -> Decision {
    use Decision::Refuse;
    use MotifRefus::{FormalitesAbsentes, IaDesactivee, LocalisationRefusee, RetentionDeclaree};

    if !politique.activee || !dossier.ia_active {
        return Refuse(IaDesactivee);
    }
    let Some(fournisseur) = politique.fournisseur(&demande.fournisseur) else {
        return Refuse(LocalisationRefusee);
    };
    let Some(region) = fournisseur.region(&demande.region) else {
        return Refuse(LocalisationRefusee);
    };
    if demande.classes.is_empty()
        || !fournisseur.etapes.contains(&demande.etape)
        || !demande.classes.is_subset(&fournisseur.classes)
    {
        return Refuse(LocalisationRefusee);
    }
    let autorise_pour_le_pays = politique.autorisations.iter().any(|a| {
        a.pays_dossier == demande.pays_dossier
            && a.fournisseur == demande.fournisseur
            && a.region == demande.region
            && a.etapes.contains(&demande.etape)
    });
    if !autorise_pour_le_pays {
        return Refuse(LocalisationRefusee);
    }
    let r = &dossier.restriction;
    if !permis(r.fournisseurs.as_ref(), &demande.fournisseur)
        || !permis(r.regions.as_ref(), &demande.region)
        || !permis(r.etapes.as_ref(), &demande.etape)
        || !demande
            .classes
            .iter()
            .all(|c| permis(r.classes.as_ref(), c))
    {
        return Refuse(LocalisationRefusee);
    }
    let hors_territoire = region.pays != demande.pays_dossier;
    if hors_territoire {
        let attestee = politique.attestations.iter().any(|t| {
            t.pays_dossier == demande.pays_dossier
                && t.fournisseur == demande.fournisseur
                && t.region == demande.region
        });
        if !attestee {
            return Refuse(FormalitesAbsentes);
        }
        if exigences.stockage_territoire && !fournisseur.engagements.aucune_retention {
            return Refuse(RetentionDeclaree);
        }
    }
    Decision::Autorise { hors_territoire }
}
