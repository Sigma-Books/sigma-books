//! Erreurs de `ia`, à **codes stables** (liste fermée).
//!
//! Aucune erreur ne porte un octet de la sortie du modèle, d'une pièce ou d'un champ : une
//! erreur de `serde_json` cite parfois la valeur fautive, elle est donc **réduite à une
//! catégorie** dès qu'elle est reçue (menace F2.11, ADR 0039 point 7).

use std::fmt;

/// Borne dépassée par une sortie du modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Borne {
    /// Nombre de lignes d'une facture ou d'une imputation.
    Lignes,
    /// Nombre de mouvements d'un relevé.
    Mouvements,
    /// Nombre de lignes de TVA par taux.
    LignesTva,
    /// Nombre de retenues.
    Retenues,
    /// Nombre de coordonnées bancaires.
    Coordonnees,
    /// Nombre d'alertes du modèle.
    Alertes,
}

impl Borne {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Lignes => "lignes",
            Self::Mouvements => "mouvements",
            Self::LignesTva => "lignes_tva",
            Self::Retenues => "retenues",
            Self::Coordonnees => "coordonnees",
            Self::Alertes => "alertes",
        }
    }
}

/// Raison pour laquelle un texte libre est refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotifTexte {
    /// Plus long que la borne.
    Longueur,
    /// Contient un caractère de contrôle.
    Controle,
    /// Contient un caractère de contrôle bidirectionnel.
    Bidirectionnel,
}

impl MotifTexte {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Longueur => "longueur",
            Self::Controle => "controle",
            Self::Bidirectionnel => "bidirectionnel",
        }
    }
}

/// Refus **structurel** d'une sortie du modèle : la sortie est refusée **en entier**, aucune
/// proposition, pièce en traitement manuel (code de repli `schema`, ADR 0038 point 2). Aucune
/// nouvelle tentative ne réinjecte la sortie fautive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurSortie {
    /// Les limites reçues sont inutilisables (nulles ou au-dessus d'un plafond structurel).
    #[error("limites de validation invalides")]
    LimitesInvalides,
    /// Le contexte de validation est incohérent (devise du dossier absente de la liste…).
    #[error("contexte de validation invalide")]
    ContexteInvalide,
    /// Sortie vide.
    #[error("sortie vide")]
    Vide,
    /// Sortie plus grande que la borne (contrôlée avant toute analyse).
    #[error("sortie trop grande")]
    TropGrande,
    /// Imbrication plus profonde que la borne (contrôlée avant toute analyse).
    #[error("sortie trop profonde")]
    TropProfonde,
    /// Pas du JSON d'un seul objet.
    #[error("JSON invalide")]
    JsonInvalide,
    /// JSON valide mais hors schéma : champ inconnu, doublon, type faux (un montant en nombre
    /// JSON, par exemple), valeur hors liste fermée.
    #[error("sortie hors schéma")]
    HorsSchema,
    /// Un champ de confiance, de score ou de certitude figure dans la sortie (IA5).
    #[error("champ de confiance déclaré par le modèle")]
    ChampConfiance,
    /// Version de schéma inconnue.
    #[error("version de schéma inconnue")]
    VersionInconnue,
    /// Le type de document déclaré n'est pas celui attendu.
    #[error("type de document inattendu")]
    TypeDocumentInattendu,
    /// Aucun schéma d'extraction pour ce type de document dans cette version du lot.
    #[error("type de document non pris en charge")]
    TypeNonSupporte,
    /// Une liste dépasse sa borne.
    #[error("borne dépassée")]
    BorneDepassee(Borne),
    /// Un texte libre est refusé.
    #[error("texte non conforme")]
    TexteNonConforme(MotifTexte),
    /// Compte choisi hors des candidats envoyés (IA3 : aucun appariement approximatif).
    #[error("compte hors candidats")]
    CompteHorsCandidats,
    /// Journal choisi hors des candidats envoyés.
    #[error("journal hors candidats")]
    JournalHorsCandidats,
    /// Étiquette de TVA choisie hors des candidats envoyés.
    #[error("étiquette de TVA hors candidats")]
    EtiquetteHorsCandidats,
    /// Une ligne d'imputation désigne une ligne qui n'existe pas.
    #[error("ligne d'imputation inconnue")]
    LigneInconnue,
    /// Deux imputations pour la même ligne.
    #[error("ligne d'imputation en double")]
    LigneEnDouble,
}

impl ErreurSortie {
    /// Code stable de l'échec (jamais un contenu).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::LimitesInvalides => "limites_invalides",
            Self::ContexteInvalide => "contexte_invalide",
            Self::Vide => "vide",
            Self::TropGrande => "trop_grande",
            Self::TropProfonde => "trop_profonde",
            Self::JsonInvalide => "json_invalide",
            Self::HorsSchema => "hors_schema",
            Self::ChampConfiance => "champ_confiance",
            Self::VersionInconnue => "version_inconnue",
            Self::TypeDocumentInattendu => "type_document_inattendu",
            Self::TypeNonSupporte => "type_non_supporte",
            Self::BorneDepassee(_) => "borne_depassee",
            Self::TexteNonConforme(_) => "texte_non_conforme",
            Self::CompteHorsCandidats => "compte_hors_candidats",
            Self::JournalHorsCandidats => "journal_hors_candidats",
            Self::EtiquetteHorsCandidats => "etiquette_hors_candidats",
            Self::LigneInconnue => "ligne_inconnue",
            Self::LigneEnDouble => "ligne_en_double",
        }
    }

    /// Code de repli manuel de l'ADR 0039 point 3 : toujours `schema` pour une sortie refusée.
    #[must_use]
    pub const fn code_repli(&self) -> &'static str {
        "schema"
    }
}

/// Erreur de délimitation d'une entrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurDelimitation {
    /// Frontière trop courte, trop longue ou hors `[A-Za-z0-9]`.
    #[error("frontière invalide")]
    FrontiereInvalide,
    /// Texte plus long que la borne.
    #[error("texte trop long")]
    TexteTropLong,
    /// Caractère de contrôle autre que le saut de ligne, le retour chariot et la tabulation.
    #[error("caractère de contrôle interdit")]
    CaractereInterdit,
    /// Le texte contient la frontière : collision (hasard exclu) ou tentative de sortie de la
    /// zone de données. La requête est refusée ; l'appelant tire une autre frontière.
    #[error("la frontière figure dans le texte")]
    FrontiereDansLeTexte,
}

/// Erreur de construction d'une requête au modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurRequete {
    /// Bornes de la requête nulles.
    #[error("bornes de requête invalides")]
    BornesInvalides,
    /// Image vide ou qui n'est pas un PNG (le bac à sable ne produit que des PNG).
    #[error("image invalide")]
    ImageInvalide,
    /// Aucune page, ou plus que la borne.
    #[error("nombre de pages invalide")]
    NombreDePages,
    /// Pas de schéma d'extraction pour ce type de document.
    #[error("type de document non pris en charge")]
    TypeNonSupporte,
    /// Aucune ligne dans le contexte d'imputation.
    #[error("aucune ligne à imputer")]
    SansLigne,
    /// Plus d'exemples d'historique que le paramètre du dossier.
    #[error("trop d'exemples d'historique")]
    TropDExemples,
    /// Un champ du contexte contient un saut de ligne ou une séparation qui fausserait la
    /// structure du bloc.
    #[error("champ de contexte invalide")]
    ChampInvalide,
    /// Délimitation refusée.
    #[error(transparent)]
    Delimitation(#[from] ErreurDelimitation),
}

/// Échec d'un fournisseur de modèle. **Aucun contenu** : codes seulement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurFournisseur {
    /// Erreur de transport (réseau, TLS, protocole).
    #[error("erreur de transport")]
    Transport,
    /// Délai dépassé.
    #[error("délai dépassé")]
    Delai,
    /// Fournisseur indisponible ou limitant son débit.
    #[error("fournisseur indisponible")]
    Indisponible,
    /// Destination refusée avant tout envoi : hôte hors de la liste, adresse privée ou locale non
    /// admise, redirection (ADR 0036 point 4, menace F5.7). Jamais rejouée.
    #[error("destination refusée")]
    DestinationRefusee,
    /// Réponse plus grande que la borne de la requête.
    #[error("réponse trop grande")]
    ReponseTropGrande,
    /// Le fournisseur a refusé de répondre (politique de contenu…).
    #[error("réponse refusée par le fournisseur")]
    Refus,
    /// Réponse qui n'est pas du texte UTF-8 (une cassette ne conserve que du texte).
    #[error("réponse non textuelle")]
    ReponseNonTextuelle,
    /// Cassette : aucune entrée pour cette étape.
    #[error("cassette sans entrée")]
    CassetteSansEntree,
    /// Cassette : l'étape est connue mais l'empreinte diffère (prompt, modèle ou entrée modifiés).
    #[error("cassette périmée")]
    CassettePerimee,
    /// Fournisseur fictif : plus aucune réponse programmée.
    #[error("fournisseur fictif épuisé")]
    FictifEpuise,
}

impl ErreurFournisseur {
    /// Code stable.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Transport => "transport",
            Self::Delai => "delai",
            Self::Indisponible => "indisponible",
            Self::DestinationRefusee => "destination_refusee",
            Self::ReponseTropGrande => "reponse_trop_grande",
            Self::Refus => "refus",
            Self::ReponseNonTextuelle => "reponse_non_textuelle",
            Self::CassetteSansEntree => "cassette_sans_entree",
            Self::CassettePerimee => "cassette_perimee",
            Self::FictifEpuise => "fictif_epuise",
        }
    }

    /// Seule une erreur de **transport** peut être rejouée (bornée par l'appelant) : une
    /// nouvelle tentative ne réinjecte jamais une sortie fautive (ADR 0038 point 2).
    #[must_use]
    pub const fn rejouable(&self) -> bool {
        matches!(self, Self::Transport | Self::Delai | Self::Indisponible)
    }
}

/// Erreur de lecture ou d'écriture d'une cassette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurCassette {
    /// Plus grande que la borne.
    #[error("cassette trop grande")]
    TropGrande,
    /// JSON invalide ou hors schéma.
    #[error("cassette invalide")]
    Invalide,
    /// Version de cassette inconnue.
    #[error("version de cassette inconnue")]
    VersionInconnue,
}

impl fmt::Display for Borne {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl fmt::Display for MotifTexte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
