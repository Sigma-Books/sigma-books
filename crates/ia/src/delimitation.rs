//! Délimitation des entrées : tout texte venu d'un document, d'un client ou d'un plan de comptes
//! est une **donnée**, jamais une consigne (spec §2 principe 10, ADR 0038 point 1, menaces IA1,
//! IA15).
//!
//! Chaque requête reçoit une **frontière tirée au hasard** par l'appelant (ce crate reste
//! déterministe : il n'a ni aléa ni horloge). Un document ne peut pas la deviner, donc ne peut
//! pas fermer la zone de données et écrire dans la zone des consignes. **La consigne n'est pas
//! la défense** : elle aide, ce qui protège est la validation de la sortie (`validation`) et
//! l'absence de droit (ADR 0037).
//!
//! Midday ne défend pas son prompt (`packages/documents/src/prompt.ts` : aucune occurrence de
//! « inject » ni de « ignore ») : contre-exemple ; le reste est un choix Sigma.

use crate::erreur::ErreurDelimitation;

/// Longueur minimale de la frontière, en caractères (128 bits en hexadécimal).
pub const FRONTIERE_MIN: usize = 32;
/// Longueur maximale de la frontière.
pub const FRONTIERE_MAX: usize = 64;
/// Marque remplacée par la frontière dans les consignes versionnées.
pub const MARQUE_FRONTIERE: &str = "{{FRONTIERE}}";

/// Frontière d'une requête : `[A-Za-z0-9]`, de [`FRONTIERE_MIN`] à [`FRONTIERE_MAX`].
#[derive(Clone, PartialEq, Eq)]
pub struct Frontiere(String);

impl Frontiere {
    /// Valide une frontière tirée au hasard par l'appelant.
    ///
    /// # Errors
    /// [`ErreurDelimitation::FrontiereInvalide`] si la longueur ou les caractères sont faux.
    pub fn new(valeur: &str) -> Result<Self, ErreurDelimitation> {
        if (FRONTIERE_MIN..=FRONTIERE_MAX).contains(&valeur.len())
            && valeur.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            Ok(Self(valeur.to_owned()))
        } else {
            Err(ErreurDelimitation::FrontiereInvalide)
        }
    }

    /// La frontière.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Frontiere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Frontiere(..)")
    }
}

/// Nature d'un texte délimité (liste fermée : pas d'étiquette libre venue d'un document).
/// Le **nom du fichier**, l'objet d'un courriel et l'adresse de l'expéditeur n'ont **aucune**
/// nature : ils ne peuvent pas être envoyés (IA15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NatureChamp {
    /// Nom de l'émetteur.
    Emetteur,
    /// Libellés des lignes extraites.
    LibellesLignes,
    /// Comptes candidats (numéro et libellé du plan du dossier).
    ComptesCandidats,
    /// Journaux candidats.
    JournauxCandidats,
    /// Étiquettes de TVA candidates.
    EtiquettesTva,
    /// Exemples d'historique du même tiers (compte et libellé, jamais un montant).
    Historique,
    /// Nom d'un tiers.
    NomTiers,
    /// Libellé d'une ligne de relevé.
    LibelleReleve,
    /// Réponse en texte libre d'un client.
    ReponseClient,
}

impl NatureChamp {
    /// Étiquette écrite dans la balise.
    #[must_use]
    pub const fn etiquette(self) -> &'static str {
        match self {
            Self::Emetteur => "emetteur",
            Self::LibellesLignes => "libelles_lignes",
            Self::ComptesCandidats => "comptes_candidats",
            Self::JournauxCandidats => "journaux_candidats",
            Self::EtiquettesTva => "etiquettes_tva",
            Self::Historique => "historique",
            Self::NomTiers => "nom_tiers",
            Self::LibelleReleve => "libelle_releve",
            Self::ReponseClient => "reponse_client",
        }
    }
}

/// Enrobe des textes entre des balises qui portent la frontière de la requête.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delimiteur {
    frontiere: Frontiere,
}

impl Delimiteur {
    /// Crée le délimiteur d'une requête.
    #[must_use]
    pub const fn new(frontiere: Frontiere) -> Self {
        Self { frontiere }
    }

    /// La frontière de la requête.
    #[must_use]
    pub const fn frontiere(&self) -> &Frontiere {
        &self.frontiere
    }

    /// Enrobe `texte` : `<<<DONNEE nature frontière>>>` … `<<<FIN nature frontière>>>`.
    /// Le texte est conservé **tel quel** (saut de ligne et tabulation compris).
    ///
    /// # Errors
    /// - [`ErreurDelimitation::TexteTropLong`] au-delà de `longueur_max` caractères ;
    /// - [`ErreurDelimitation::CaractereInterdit`] pour un caractère de contrôle autre que le
    ///   saut de ligne, le retour chariot et la tabulation ;
    /// - [`ErreurDelimitation::FrontiereDansLeTexte`] si le texte contient la frontière.
    pub fn enrober(
        &self,
        nature: NatureChamp,
        texte: &str,
        longueur_max: usize,
    ) -> Result<String, ErreurDelimitation> {
        if texte.chars().take(longueur_max.saturating_add(1)).count() > longueur_max {
            return Err(ErreurDelimitation::TexteTropLong);
        }
        if texte
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(ErreurDelimitation::CaractereInterdit);
        }
        let f = self.frontiere.as_str();
        if texte.contains(f) {
            return Err(ErreurDelimitation::FrontiereDansLeTexte);
        }
        let e = nature.etiquette();
        Ok(format!("<<<DONNEE {e} {f}>>>\n{texte}\n<<<FIN {e} {f}>>>"))
    }

    /// Remplace la marque de la consigne versionnée par la frontière de la requête.
    #[must_use]
    pub fn rendre_consigne(&self, modele: &str) -> String {
        modele.replace(MARQUE_FRONTIERE, self.frontiere.as_str())
    }
}
