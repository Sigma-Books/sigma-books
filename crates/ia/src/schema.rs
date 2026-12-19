//! Schémas versionnés des sorties du modèle (ADR 0038 point 2).
//!
//! Chaque schéma : **un seul objet** JSON, `deny_unknown_fields` (tout champ inconnu refuse la
//! sortie en entier), montants en **chaînes décimales**, dates ISO, listes fermées pour tout
//! vocabulaire, **aucun champ de confiance** (le score est calculé par du code, jamais repris
//! du modèle, ADR 0039 point 6). Une clé absente vaut `null`, sauf `version` et
//! `type_document`, toujours obligatoires.
//!
//! Types d'extraction livrés en L4 (plan B'12) : facture d'achat et de vente, reçu, relevé,
//! avis de virement. Note de frais et récapitulatif de paie : L5 (le type existe à la
//! classification, pas à l'extraction). Les champs suivent la spec §8.3 ; `coordonnees_bancaires`
//! sert au contrôle d'anomalie de l'ADR 0039 point 6 (b).
//!
//! Rien ici n'est propre à un pays : les noms de champs sont génériques, les devises, taux,
//! comptes et journaux viennent du contexte de validation.

use serde::{Deserialize, Serialize};

use crate::valeurs::{
    Champ, CodeDevise, DateIso, Montant, MontantSigne, NombreDecimal, Taux, TexteCourt, liste,
};

/// Version des schémas de sortie, commune à tous (une nouvelle version = un nouveau prompt).
pub const VERSION_SCHEMA: u32 = 1;

/// Étape qui appelle un modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Etape {
    /// Type de document et qualité (spec §8.1).
    Classification,
    /// Champs structurés (spec §8.3).
    Extraction,
    /// Comptes, journal, TVA (spec §8.5, étage 3).
    Imputation,
}

impl Etape {
    /// Code stable.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Classification => "classification",
            Self::Extraction => "extraction",
            Self::Imputation => "imputation",
        }
    }
}

/// Type de document (spec §8.2), vocabulaire fermé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeDocument {
    /// Facture d'achat.
    FactureAchat,
    /// Facture de vente.
    FactureVente,
    /// Avoir d'achat : note de crédit reçue d'un fournisseur (L4-40, décision D1 : type distinct,
    /// montants positifs).
    AvoirAchat,
    /// Avoir de vente : note de crédit émise à un client.
    AvoirVente,
    /// Reçu ou ticket.
    Recu,
    /// Relevé bancaire.
    ReleveBancaire,
    /// Relevé de monnaie électronique (mobile money).
    ReleveMobileMoney,
    /// Avis de virement.
    AvisVirement,
    /// Note de frais (L5).
    NoteDeFrais,
    /// Récapitulatif de paie (L5).
    RecapitulatifPaie,
    /// Tout autre document.
    Autre,
}

impl TypeDocument {
    /// Code stable (identique à la valeur JSON).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::FactureAchat => "facture_achat",
            Self::FactureVente => "facture_vente",
            Self::AvoirAchat => "avoir_achat",
            Self::AvoirVente => "avoir_vente",
            Self::Recu => "recu",
            Self::ReleveBancaire => "releve_bancaire",
            Self::ReleveMobileMoney => "releve_mobile_money",
            Self::AvisVirement => "avis_virement",
            Self::NoteDeFrais => "note_de_frais",
            Self::RecapitulatifPaie => "recapitulatif_paie",
            Self::Autre => "autre",
        }
    }

    /// Vrai si un schéma d'extraction existe dans cette version du lot.
    #[must_use]
    pub const fn extractible(self) -> bool {
        matches!(
            self,
            Self::FactureAchat
                | Self::FactureVente
                | Self::AvoirAchat
                | Self::AvoirVente
                | Self::Recu
                | Self::ReleveBancaire
                | Self::ReleveMobileMoney
                | Self::AvisVirement
        )
    }
}

impl TypeDocument {
    /// Vrai pour un avoir (d'achat ou de vente).
    #[must_use]
    pub const fn est_avoir(self) -> bool {
        matches!(self, Self::AvoirAchat | Self::AvoirVente)
    }

    /// Vrai pour une pièce du schéma `Facture` : facture ou avoir, d'achat ou de vente.
    #[must_use]
    pub const fn est_facture_ou_avoir(self) -> bool {
        matches!(
            self,
            Self::FactureAchat | Self::FactureVente | Self::AvoirAchat | Self::AvoirVente
        )
    }

    /// L'avoir de la même opération (achat ou vente) que cette facture ; `None` si ce n'est pas
    /// une facture.
    #[must_use]
    pub const fn avoir_correspondant(self) -> Option<Self> {
        match self {
            Self::FactureAchat => Some(Self::AvoirAchat),
            Self::FactureVente => Some(Self::AvoirVente),
            _ => None,
        }
    }
}

/// Qualité de lecture annoncée par le modèle : elle ne peut que **abaisser** la confiance
/// (la qualité d'image est mesurée par le code du bac à sable, ADR 0039 point 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Qualite {
    /// Lisible.
    Lisible,
    /// Illisible.
    Illisible,
    /// Incomplet (page manquante, rognage).
    Incomplet,
}

/// Sortie de la classification.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Classification {
    /// Version du schéma.
    pub version: u32,
    /// Type de document.
    pub type_document: TypeDocument,
    /// Qualité de lecture.
    pub qualite: Qualite,
}

/// Une partie (émetteur, destinataire, commerçant, donneur d'ordre, bénéficiaire).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Partie {
    /// Nom.
    #[serde(default)]
    pub nom: Option<TexteCourt>,
    /// Identifiant fiscal lu sur le document. Son format n'est contrôlé que par le paquet du
    /// pays, ailleurs (spec §8.4).
    #[serde(default)]
    pub identifiant_fiscal: Option<TexteCourt>,
}

/// Ligne de facture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LigneFacture {
    /// Désignation.
    #[serde(default)]
    pub designation: Option<TexteCourt>,
    /// Quantité.
    #[serde(default)]
    pub quantite: Champ<NombreDecimal>,
    /// Prix unitaire.
    #[serde(default)]
    pub prix_unitaire: Champ<NombreDecimal>,
    /// Montant hors taxes de la ligne.
    #[serde(default)]
    pub montant_ht: Champ<Montant>,
    /// Taux de TVA de la ligne, en pourcentage.
    #[serde(default)]
    pub taux_tva: Champ<Taux>,
}

/// TVA d'un taux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TvaParTaux {
    /// Taux, en pourcentage.
    #[serde(default)]
    pub taux: Champ<Taux>,
    /// Montant de TVA à ce taux.
    #[serde(default)]
    pub montant: Champ<Montant>,
}

/// Retenue mentionnée sur le document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retenue {
    /// Libellé.
    #[serde(default)]
    pub libelle: Option<TexteCourt>,
    /// Montant retenu.
    #[serde(default)]
    pub montant: Champ<Montant>,
}

/// Facture ou avoir (achat ou vente), spec §8.3. L'avoir a le **même** schéma, montants positifs
/// (L4-40, décision D1) ; seule la référence de la facture d'origine lui est propre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facture {
    /// Version du schéma.
    pub version: u32,
    /// `facture_achat`, `facture_vente`, `avoir_achat` ou `avoir_vente`.
    pub type_document: TypeDocument,
    /// Émetteur.
    #[serde(default)]
    pub emetteur: Option<Partie>,
    /// Destinataire.
    #[serde(default)]
    pub destinataire: Option<Partie>,
    /// Numéro de la facture.
    #[serde(default)]
    pub numero: Option<TexteCourt>,
    /// Numéro de la **facture d'origine** cité sur un avoir (facultatif : un avoir sans facture
    /// reste valide, décision D4). Donnée non fiable : elle ne sert qu'à **proposer** un lien,
    /// jamais à en imposer un.
    #[serde(default)]
    pub facture_origine: Option<TexteCourt>,
    /// Date de la facture.
    #[serde(default)]
    pub date: Champ<DateIso>,
    /// Date d'échéance.
    #[serde(default)]
    pub echeance: Champ<DateIso>,
    /// Lignes.
    #[serde(default, deserialize_with = "liste")]
    pub lignes: Vec<LigneFacture>,
    /// Total hors taxes.
    #[serde(default)]
    pub total_ht: Champ<Montant>,
    /// TVA par taux.
    #[serde(default, deserialize_with = "liste")]
    pub tva: Vec<TvaParTaux>,
    /// Total toutes taxes comprises.
    #[serde(default)]
    pub total_ttc: Champ<Montant>,
    /// Retenues mentionnées.
    #[serde(default, deserialize_with = "liste")]
    pub retenues: Vec<Retenue>,
    /// Devise du document.
    #[serde(default)]
    pub devise: Champ<CodeDevise>,
    /// Mode de paiement.
    #[serde(default)]
    pub mode_paiement: Option<TexteCourt>,
    /// Coordonnées bancaires lues sur le document (comparées à celles du tiers par du code).
    #[serde(default, deserialize_with = "liste")]
    pub coordonnees_bancaires: Vec<TexteCourt>,
}

/// Reçu ou ticket, spec §8.3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recu {
    /// Version du schéma.
    pub version: u32,
    /// `recu`.
    pub type_document: TypeDocument,
    /// Commerçant.
    #[serde(default)]
    pub commercant: Option<Partie>,
    /// Date.
    #[serde(default)]
    pub date: Champ<DateIso>,
    /// Total toutes taxes comprises.
    #[serde(default)]
    pub total_ttc: Champ<Montant>,
    /// TVA totale mentionnée.
    #[serde(default)]
    pub montant_tva: Champ<Montant>,
    /// Nature de la dépense.
    #[serde(default)]
    pub nature: Option<TexteCourt>,
    /// Moyen de paiement.
    #[serde(default)]
    pub moyen_paiement: Option<TexteCourt>,
    /// Devise.
    #[serde(default)]
    pub devise: Champ<CodeDevise>,
}

/// Sens d'un mouvement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sens {
    /// Débit du compte.
    Debit,
    /// Crédit du compte.
    Credit,
}

/// Mouvement d'un relevé.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mouvement {
    /// Date d'opération.
    #[serde(default)]
    pub date: Champ<DateIso>,
    /// Date de valeur.
    #[serde(default)]
    pub date_valeur: Champ<DateIso>,
    /// Libellé (donnée non fiable : IA15).
    #[serde(default)]
    pub libelle: Option<TexteCourt>,
    /// Montant (positif : le sens le dit).
    #[serde(default)]
    pub montant: Champ<Montant>,
    /// Sens.
    #[serde(default)]
    pub sens: Option<Sens>,
    /// Solde après le mouvement.
    #[serde(default)]
    pub solde: Champ<MontantSigne>,
}

/// Relevé bancaire ou de monnaie électronique, spec §8.3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Releve {
    /// Version du schéma.
    pub version: u32,
    /// `releve_bancaire` ou `releve_mobile_money`.
    pub type_document: TypeDocument,
    /// Établissement ou opérateur.
    #[serde(default)]
    pub etablissement: Option<TexteCourt>,
    /// Numéro de compte ou de portefeuille.
    #[serde(default)]
    pub numero_compte: Option<TexteCourt>,
    /// Début de la période.
    #[serde(default)]
    pub periode_debut: Champ<DateIso>,
    /// Fin de la période.
    #[serde(default)]
    pub periode_fin: Champ<DateIso>,
    /// Solde initial.
    #[serde(default)]
    pub solde_initial: Champ<MontantSigne>,
    /// Solde final.
    #[serde(default)]
    pub solde_final: Champ<MontantSigne>,
    /// Devise.
    #[serde(default)]
    pub devise: Champ<CodeDevise>,
    /// Mouvements.
    #[serde(default, deserialize_with = "liste")]
    pub mouvements: Vec<Mouvement>,
}

/// Avis de virement, spec §8.3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvisVirement {
    /// Version du schéma.
    pub version: u32,
    /// `avis_virement`.
    pub type_document: TypeDocument,
    /// Donneur d'ordre.
    #[serde(default)]
    pub donneur_ordre: Option<Partie>,
    /// Bénéficiaire.
    #[serde(default)]
    pub beneficiaire: Option<Partie>,
    /// Montant.
    #[serde(default)]
    pub montant: Champ<Montant>,
    /// Date.
    #[serde(default)]
    pub date: Champ<DateIso>,
    /// Référence.
    #[serde(default)]
    pub reference: Option<TexteCourt>,
    /// Motif.
    #[serde(default)]
    pub motif: Option<TexteCourt>,
    /// Devise.
    #[serde(default)]
    pub devise: Champ<CodeDevise>,
}

/// Sortie de l'extraction, selon le type de document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extraction {
    /// Facture d'achat ou de vente.
    Facture(Facture),
    /// Reçu.
    Recu(Recu),
    /// Relevé.
    Releve(Releve),
    /// Avis de virement.
    AvisVirement(AvisVirement),
}

/// Réécriture de la sortie **validée** (champs illisibles vidés par le validateur) : le JSON
/// obtenu se relit par le même schéma, ce qui permet de la **revalider** à chaque relecture.
impl Extraction {
    /// Type de la pièce **extraite** : celui de la sortie validée, qui peut différer du type
    /// attendu (une « facture » à total négatif est lue comme un avoir, avec une alerte
    /// [`AlerteCode::TotalNegatif`]).
    #[must_use]
    pub const fn type_document(&self) -> TypeDocument {
        match self {
            Self::Facture(v) => v.type_document,
            Self::Recu(v) => v.type_document,
            Self::Releve(v) => v.type_document,
            Self::AvisVirement(v) => v.type_document,
        }
    }
}

impl Serialize for Extraction {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Facture(v) => v.serialize(s),
            Self::Recu(v) => v.serialize(s),
            Self::Releve(v) => v.serialize(s),
            Self::AvisVirement(v) => v.serialize(s),
        }
    }
}

/// Alertes que le **modèle** peut signaler (spec §8.5), liste fermée. Elles sont
/// **consultatives** : elles peuvent abaisser un niveau de confiance, jamais le relever ni
/// supprimer une alerte calculée par le code (ADR 0038 point 2, ADR 0039 point 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlerteModele {
    /// Immobilisation probable (montant et bien durable).
    ImmobilisationProbable,
    /// Charge constatée d'avance probable (période au-delà de l'exercice).
    CcaProbable,
    /// TVA peut-être non récupérable.
    TvaNonRecuperablePossible,
    /// Le tiers n'est pas connu.
    TiersNouveau,
    /// Aucun compte candidat ne convient : le modèle ne crée pas de compte, il le dit.
    CompteACreer,
    /// Devise différente de celle du dossier.
    Devise,
    /// Retenue à la source mentionnée.
    RetenueALaSource,
}

/// Choix du modèle pour une ligne.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LigneImputation {
    /// Index de la ligne du contexte (à partir de zéro).
    pub ligne: u32,
    /// Compte choisi **parmi les candidats** ; `null` si aucun ne convient.
    #[serde(default)]
    pub compte: Option<String>,
    /// Étiquette de TVA choisie **parmi les candidates** ; `null` si aucune.
    #[serde(default)]
    pub etiquette_tva: Option<String>,
}

/// Sortie de l'imputation (spec §8.5, étage 3) : comptes par ligne, journal, ventilation de
/// TVA, justification courte, alertes. **Aucun montant** : ils sont recalculés par `compta-core`
/// (ADR 0038 point 2, IA4).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Imputation {
    /// Version du schéma.
    pub version: u32,
    /// Journal choisi **parmi les candidats** ; `null` si aucun ne convient.
    #[serde(default)]
    pub journal: Option<String>,
    /// Choix par ligne.
    #[serde(default, deserialize_with = "liste")]
    pub lignes: Vec<LigneImputation>,
    /// Justification courte, affichée **comme du texte**.
    #[serde(default)]
    pub justification: Option<TexteCourt>,
    /// Alertes du modèle.
    #[serde(default, deserialize_with = "liste")]
    pub alertes: Vec<AlerteModele>,
}

/// Alerte **calculée par le code** pendant la validation (jamais par le modèle).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlerteCode {
    /// Champ présent mais illisible (date inexistante, montant mal formé ou à une échelle
    /// impossible, devise inconnue, taux hors bornes). Le champ est laissé vide ; le niveau de
    /// confiance passe à « faible » (ADR 0039 point 6).
    ChampIllisible(&'static str),
    /// Texte repris d'un document commençant par `=`, `+`, `-`, `@`, une tabulation ou un
    /// retour chariot : conservé **tel quel** ; la neutralisation à l'export est de L7
    /// (ADR 0038 point 3).
    LibelleFormule(&'static str),
    /// Un **total négatif** sur une pièce déclarée facture : elle est lue comme un **avoir**, les
    /// montants négatifs étant pris en valeur absolue (L4-40, plan L4 PR 8). Jamais convertie sans
    /// trace : l'alerte reste dans l'extraction et abaisse la confiance.
    TotalNegatif(&'static str),
}

impl AlerteCode {
    /// Code stable de l'alerte.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ChampIllisible(_) => "champ_illisible",
            Self::LibelleFormule(_) => "libelle_formule",
            Self::TotalNegatif(_) => "total_negatif",
        }
    }

    /// Chemin du champ concerné (identifiant statique, jamais un contenu).
    #[must_use]
    pub const fn chemin(&self) -> &'static str {
        match self {
            Self::ChampIllisible(c) | Self::LibelleFormule(c) | Self::TotalNegatif(c) => c,
        }
    }
}
