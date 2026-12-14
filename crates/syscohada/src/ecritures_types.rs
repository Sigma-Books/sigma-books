//! Écritures types et troncs candidats de l'imputation (L4-18, spec §8.5 et §8.6).
//!
//! `data/ecritures-types.toml` est le **socle commun** SYSCOHADA : aucun champ de pays, aucun
//! numéro de compte dans le code (règle absolue 9). Chaque type, chaque ligne et chaque pièce
//! citent leur source. Une ligne désigne un compte par ses **troncs** (comptes officiels dont
//! descendent les comptes candidats du plan du dossier), par un **rôle** de `comptes-tva.toml`
//! ou de `roles-comptes.toml`, ou par une **marque** de `comptes.toml` (type de trésorerie,
//! virement interne). Un type qui porte un code de prélèvement générique du socle fiscal ne vaut
//! que pour un pays dont le paquet fiscal le publie ([`EcrituresTypes::applicables`]).
//!
//! Un **avoir** (L4-40) est la contre-passation de la facture : un type dont toutes les pièces
//! sont des pièces d'avoir (`avoir = true` sur `[[document]]`) reprend les troncs de la facture
//! avec le **sens inversé** (charge et TVA récupérable au crédit, tiers au débit, et
//! réciproquement pour la vente) ; le chargeur contrôle ce sens inversé.
//!
//! Les types sont des **défauts proposés à l'imputation**, jamais appliqués d'office : le tableau
//! de la spec §8.6 reste « à valider » (spec §26) et chaque type dit qui doit le confirmer.

use compta_core::{NumeroCompte, Sens, TypeJournal};
use serde::Deserialize;

use crate::{
    Confirmation, ErreurReferentiel, Nature, Referentiel, RoleCompte, RoleCompteTva, TypeTresorerie,
};

/// Données embarquées : écritures types.
const ECRITURES_TYPES_TOML: &str = include_str!("../data/ecritures-types.toml");

/// Longueur maximale d'un code, d'un intitulé et d'une source.
const CODE_MAX: usize = 64;
const TEXTE_MAX: usize = 1024;

/// Catégorie d'une ligne d'écriture type : ce qu'elle désigne et ce que la validation contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CategorieLigne {
    /// Charge (classe 6), au débit.
    Charge,
    /// Produit (classe 7), au crédit.
    Produit,
    /// Immobilisation (classe 2 hors amortissements et dépréciations), au débit.
    Immobilisation,
    /// Compte collectif de tiers (la ligne porte un tiers, spec §6.2 invariant 4).
    Tiers,
    /// Compte de TVA désigné par `comptes-tva.toml`.
    Tva,
    /// Compte de trésorerie d'un type donné (marque `type_tresorerie`).
    Tresorerie,
    /// Compte de virements internes (marque `virement_interne`).
    VirementInterne,
    /// Impôt retenu à la source (dette envers l'État).
    Retenue,
    /// Compte désigné par le dossier (rôle de `roles-comptes.toml`).
    RoleDossier,
}

impl CategorieLigne {
    /// Toutes les catégories, dans l'ordre.
    pub const TOUTES: [Self; 9] = [
        Self::Charge,
        Self::Produit,
        Self::Immobilisation,
        Self::Tiers,
        Self::Tva,
        Self::Tresorerie,
        Self::VirementInterne,
        Self::Retenue,
        Self::RoleDossier,
    ];

    /// Code stable, tel qu'écrit dans les données.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Charge => "charge",
            Self::Produit => "produit",
            Self::Immobilisation => "immobilisation",
            Self::Tiers => "tiers",
            Self::Tva => "tva",
            Self::Tresorerie => "tresorerie",
            Self::VirementInterne => "virement_interne",
            Self::Retenue => "retenue",
            Self::RoleDossier => "role_dossier",
        }
    }

    /// Catégorie d'un code, `None` s'il est inconnu.
    #[must_use]
    pub fn depuis_code(code: &str) -> Option<Self> {
        Self::TOUTES.into_iter().find(|c| c.code() == code)
    }
}

/// Type de pièce traité par l'IA (spec §8.2) pour lequel un type d'écriture est candidat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentIa {
    code: String,
    intitule: String,
    source: String,
    avoir: bool,
    operation: Option<Operation>,
}

/// Sens commercial d'une pièce de facturation : ce que le dossier achète ou vend. Il fixe le côté
/// du compte de tiers (fournisseur au crédit d'une facture d'achat, client au débit d'une facture
/// de vente ; l'inverse pour un avoir) : le chargeur le contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// Achat : le tiers est un fournisseur.
    Achat,
    /// Vente : le tiers est un client.
    Vente,
}

impl Operation {
    /// Côté du compte de tiers sur une **facture** de cette opération (l'avoir l'inverse).
    fn sens_tiers_facture(self) -> Sens {
        match self {
            Self::Achat => Sens::Credit,
            Self::Vente => Sens::Debit,
        }
    }
}

impl DocumentIa {
    /// Code stable.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Intitulé.
    #[must_use]
    pub fn intitule(&self) -> &str {
        &self.intitule
    }

    /// Source.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Vrai pour un avoir (contre-passation d'une facture : sens des lignes inversé).
    #[must_use]
    pub fn est_avoir(&self) -> bool {
        self.avoir
    }

    /// Opération commerciale (achat ou vente) d'une pièce de facturation ; `None` pour une pièce
    /// de trésorerie.
    #[must_use]
    pub fn operation(&self) -> Option<Operation> {
        self.operation
    }
}

/// Ligne d'une écriture type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneType {
    sens: Sens,
    categorie: CategorieLigne,
    troncs: Vec<NumeroCompte>,
    tiers: Option<String>,
    role_tva: Option<RoleCompteTva>,
    types_tresorerie: Vec<TypeTresorerie>,
    role_compte: Option<RoleCompte>,
    source: String,
}

impl LigneType {
    /// Sens de la ligne.
    #[must_use]
    pub fn sens(&self) -> Sens {
        self.sens
    }

    /// Catégorie.
    #[must_use]
    pub fn categorie(&self) -> CategorieLigne {
        self.categorie
    }

    /// Troncs candidats, dans l'ordre de préférence (vide hors des catégories à troncs).
    #[must_use]
    pub fn troncs(&self) -> &[NumeroCompte] {
        &self.troncs
    }

    /// Type de tiers porté par la ligne (catégorie `tiers`).
    #[must_use]
    pub fn tiers(&self) -> Option<&str> {
        self.tiers.as_deref()
    }

    /// Rôle de TVA (catégorie `tva`).
    #[must_use]
    pub fn role_tva(&self) -> Option<RoleCompteTva> {
        self.role_tva
    }

    /// Types de trésorerie admis (catégorie `tresorerie`).
    #[must_use]
    pub fn types_tresorerie(&self) -> &[TypeTresorerie] {
        &self.types_tresorerie
    }

    /// Rôle de compte désigné par le dossier (catégorie `role_dossier`).
    #[must_use]
    pub fn role_compte(&self) -> Option<RoleCompte> {
        self.role_compte
    }

    /// Source (documents et pages).
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// Écriture type : opération, pièces candidates, lignes, source, confirmation attendue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcritureType {
    code: String,
    intitule: String,
    source: String,
    documents: Vec<String>,
    type_journal: Option<TypeJournal>,
    complete: bool,
    a_confirmer_par: Confirmation,
    prelevement: Option<String>,
    avoir: bool,
    lignes: Vec<LigneType>,
}

impl EcritureType {
    /// Code stable.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Intitulé.
    #[must_use]
    pub fn intitule(&self) -> &str {
        &self.intitule
    }

    /// Source (spec, liste officielle, Guide, moteurs).
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Codes des types de pièce pour lesquels ce type est candidat.
    #[must_use]
    pub fn documents(&self) -> &[String] {
        &self.documents
    }

    /// Type de journal où l'écriture se passe (le code du journal est propre au dossier).
    #[must_use]
    pub fn type_journal(&self) -> Option<TypeJournal> {
        self.type_journal
    }

    /// Vrai si l'écriture est équilibrée à elle seule ; faux pour une ligne qui s'ajoute à une
    /// autre écriture (retenue à la source).
    #[must_use]
    pub fn est_complete(&self) -> bool {
        self.complete
    }

    /// Qui doit confirmer ce type (spec §26).
    #[must_use]
    pub fn a_confirmer_par(&self) -> Confirmation {
        self.a_confirmer_par
    }

    /// Code générique de prélèvement du socle fiscal dont dépend ce type, le cas échéant.
    #[must_use]
    pub fn prelevement(&self) -> Option<&str> {
        self.prelevement.as_deref()
    }

    /// Vrai si le type s'applique à des avoirs : ses lignes sont celles de la facture, **sens
    /// inversé**.
    #[must_use]
    pub fn est_avoir(&self) -> bool {
        self.avoir
    }

    /// Lignes, dans l'ordre des données.
    #[must_use]
    pub fn lignes(&self) -> &[LigneType] {
        &self.lignes
    }
}

/// Écritures types validées.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcrituresTypes {
    documents: Vec<DocumentIa>,
    types: Vec<EcritureType>,
}

impl EcrituresTypes {
    /// Types de pièce connus.
    #[must_use]
    pub fn documents(&self) -> &[DocumentIa] {
        &self.documents
    }

    /// Écritures types, dans l'ordre des données.
    #[must_use]
    pub fn types(&self) -> &[EcritureType] {
        &self.types
    }

    /// Écriture type d'un code.
    #[must_use]
    pub fn type_de_code(&self, code: &str) -> Option<&EcritureType> {
        self.types.iter().find(|t| t.code == code)
    }

    /// Types valables pour un pays : ceux qui ne dépendent d'aucun prélèvement, et ceux dont le
    /// code de prélèvement figure parmi `prelevements_du_pays` (codes publiés par la version du
    /// paquet fiscal du pays à la date de l'opération). Aucun pays n'est nommé ici.
    pub fn applicables<'a>(
        &'a self,
        prelevements_du_pays: &'a [&'a str],
    ) -> impl Iterator<Item = &'a EcritureType> + 'a {
        self.types.iter().filter(move |t| {
            t.prelevement
                .as_deref()
                .is_none_or(|p| prelevements_du_pays.contains(&p))
        })
    }

    /// Troncs candidats des lignes d'une catégorie, pour un type de pièce, sans doublon et dans
    /// l'ordre de première apparition (ordre de préférence). `applicables` filtre au préalable
    /// les types dépendant d'un prélèvement : passer ici les types voulus.
    #[must_use]
    pub fn troncs_candidats(
        &self,
        document: &str,
        categorie: CategorieLigne,
        types: &[&EcritureType],
    ) -> Vec<NumeroCompte> {
        let mut troncs: Vec<NumeroCompte> = Vec::new();
        for t in types {
            if !t.documents.iter().any(|d| d == document) {
                continue;
            }
            for ligne in t.lignes.iter().filter(|l| l.categorie == categorie) {
                for tronc in &ligne.troncs {
                    if !troncs.contains(tronc) {
                        troncs.push(tronc.clone());
                    }
                }
            }
        }
        troncs
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Brut {
    document: Vec<DocumentBrut>,
    ecriture_type: Vec<TypeBrut>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentBrut {
    code: String,
    intitule: String,
    source: String,
    #[serde(default)]
    avoir: bool,
    operation: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypeBrut {
    code: String,
    intitule: String,
    source: String,
    documents: Vec<String>,
    type_journal: Option<String>,
    complete: bool,
    a_confirmer_par: String,
    prelevement: Option<String>,
    ligne: Vec<LigneBrute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LigneBrute {
    sens: String,
    categorie: String,
    source: String,
    #[serde(default)]
    troncs: Vec<String>,
    tiers: Option<String>,
    role_tva: Option<String>,
    #[serde(default)]
    types_tresorerie: Vec<String>,
    role_compte: Option<String>,
}

fn invalide(sujet: &str, motif: &str) -> ErreurReferentiel {
    ErreurReferentiel::EcrituresTypes(format!("{sujet} : {motif}"))
}

fn code_valide(code: &str, majuscules: bool) -> bool {
    let ok = |c: char| {
        if majuscules {
            c.is_ascii_uppercase() || c == '_'
        } else {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
        }
    };
    !code.is_empty()
        && code.len() <= CODE_MAX
        && code.chars().all(ok)
        && !code.starts_with('_')
        && !code.ends_with('_')
}

/// Pages PDF de la liste officielle citées par une source : dans chaque clause (séparée par
/// `;`) qui nomme « Titre VII §3 », les numéros entiers qui suivent « p. PDF », hors des
/// parenthèses (où figurent les numéros de comptes). Comparer des entiers évite qu'un « 20 »
/// soit lu dans « 202 » ou dans « 2530 ».
pub(crate) fn pages_de_la_liste(source: &str) -> Vec<u16> {
    let mut pages = Vec::new();
    for clause in source.split(';').filter(|c| c.contains("Titre VII §3")) {
        let Some((_, apres)) = clause.split_once("p. PDF") else {
            continue;
        };
        let mut hors_parentheses = String::new();
        let mut profondeur = 0_u32;
        for c in apres.chars() {
            match c {
                '(' => profondeur += 1,
                ')' => profondeur = profondeur.saturating_sub(1),
                _ if profondeur == 0 => hors_parentheses.push(c),
                _ => {}
            }
        }
        pages.extend(
            hors_parentheses
                .split(|c: char| !c.is_ascii_digit())
                .filter(|m| !m.is_empty())
                .filter_map(|m| m.parse::<u16>().ok()),
        );
    }
    pages
}

fn texte_valide(texte: &str) -> bool {
    !texte.trim().is_empty() && texte.len() <= TEXTE_MAX && !texte.chars().any(char::is_control)
}

impl Referentiel {
    /// Écritures types, lues de `data/ecritures-types.toml` et validées contre ce référentiel.
    ///
    /// # Errors
    /// [`ErreurReferentiel`] si les données embarquées sont invalides (garanti par les tests).
    pub fn ecritures_types(&self) -> Result<EcrituresTypes, ErreurReferentiel> {
        self.ecritures_types_depuis_toml(ECRITURES_TYPES_TOML)
    }

    /// Écritures types au format de `data/ecritures-types.toml`.
    ///
    /// Contrôles : codes bien formés et uniques ; textes et sources renseignés ; chaque pièce
    /// citée est déclarée ; chaque ligne n'a que les champs de sa catégorie ; chaque tronc est un
    /// compte de la liste officielle, de la bonne nature, au sens attendu, et sa page de la liste
    /// figure parmi les pages entières que cite la source de la ligne ; un tronc de tiers est collectif et son type de tiers
    /// admis ; un tronc de TVA a le rôle déclaré (`comptes-tva.toml`) ; les types de trésorerie,
    /// la marque de virement interne et les rôles du dossier existent ; une écriture complète a un
    /// débit et un crédit.
    ///
    /// # Errors
    /// [`ErreurReferentiel::EcrituresTypes`] décrivant la première anomalie rencontrée.
    pub fn ecritures_types_depuis_toml(
        &self,
        texte_toml: &str,
    ) -> Result<EcrituresTypes, ErreurReferentiel> {
        let brut: Brut =
            toml::from_str(texte_toml).map_err(|e| ErreurReferentiel::Syntaxe(e.to_string()))?;
        let mut documents: Vec<DocumentIa> = Vec::new();
        for d in brut.document {
            if !code_valide(&d.code, false) {
                return Err(invalide(&d.code, "code de pièce mal formé"));
            }
            if documents.iter().any(|x| x.code == d.code) {
                return Err(invalide(&d.code, "pièce déclarée deux fois"));
            }
            if !texte_valide(&d.intitule) || !texte_valide(&d.source) {
                return Err(invalide(&d.code, "intitulé ou source invalide"));
            }
            let operation = match d.operation.as_deref() {
                None => None,
                Some("achat") => Some(Operation::Achat),
                Some("vente") => Some(Operation::Vente),
                Some(_) => return Err(invalide(&d.code, "opération inconnue")),
            };
            if d.avoir && operation.is_none() {
                return Err(invalide(&d.code, "un avoir déclare son opération"));
            }
            documents.push(DocumentIa {
                code: d.code,
                intitule: d.intitule,
                source: d.source,
                avoir: d.avoir,
                operation,
            });
        }
        let mut types: Vec<EcritureType> = Vec::new();
        for t in brut.ecriture_type {
            let type_ecriture = self.type_valide(t, &documents)?;
            if types.iter().any(|x| x.code == type_ecriture.code) {
                return Err(invalide(&type_ecriture.code, "type défini deux fois"));
            }
            types.push(type_ecriture);
        }
        if types.is_empty() {
            return Err(invalide("fichier", "aucune écriture type"));
        }
        Ok(EcrituresTypes { documents, types })
    }

    fn type_valide(
        &self,
        t: TypeBrut,
        documents: &[DocumentIa],
    ) -> Result<EcritureType, ErreurReferentiel> {
        let sujet = t.code.clone();
        if !code_valide(&t.code, false) {
            return Err(invalide(&sujet, "code mal formé"));
        }
        if !texte_valide(&t.intitule) || !texte_valide(&t.source) {
            return Err(invalide(&sujet, "intitulé ou source invalide"));
        }
        if t.documents.is_empty() {
            return Err(invalide(&sujet, "aucune pièce candidate"));
        }
        for (i, d) in t.documents.iter().enumerate() {
            if !documents.iter().any(|x| x.code == *d) {
                return Err(invalide(&sujet, "pièce non déclarée"));
            }
            if t.documents[..i].contains(d) {
                return Err(invalide(&sujet, "pièce répétée"));
            }
        }
        let type_journal = t
            .type_journal
            .as_deref()
            .map(TypeJournal::parse)
            .transpose()
            .map_err(|_| invalide(&sujet, "type de journal inconnu"))?;
        if type_journal == Some(TypeJournal::ANouveaux) {
            return Err(invalide(&sujet, "journal d'à-nouveaux : jamais saisi"));
        }
        let a_confirmer_par = match t.a_confirmer_par.as_str() {
            "expert_comptable" => Confirmation::ExpertComptable,
            "fiscaliste" => Confirmation::Fiscaliste,
            _ => return Err(invalide(&sujet, "confirmation inconnue")),
        };
        if let Some(p) = &t.prelevement
            && !code_valide(p, true)
        {
            return Err(invalide(&sujet, "code de prélèvement mal formé"));
        }
        // Un type d'avoir ne mélange pas les pièces d'avoir et de facture : le sens de ses lignes
        // est inversé pour toutes ou pour aucune.
        let avoir = documents
            .iter()
            .filter(|d| t.documents.contains(&d.code))
            .map(|d| d.avoir)
            .collect::<Vec<_>>();
        let avoir_du_type = avoir.first().copied().unwrap_or(false);
        if avoir.iter().any(|a| *a != avoir_du_type) {
            return Err(invalide(&sujet, "pièces d'avoir et de facture mélangées"));
        }
        // Pièces de facturation : une seule opération par type, et le compte de tiers du côté que
        // fixent l'opération et la nature de pièce (facture ou avoir).
        let operations: Vec<Option<Operation>> = documents
            .iter()
            .filter(|d| t.documents.contains(&d.code))
            .map(|d| d.operation)
            .collect();
        let operation = operations.first().copied().flatten();
        if operations.iter().any(|o| *o != operation) {
            return Err(invalide(&sujet, "opérations différentes ou mélangées"));
        }
        let mut lignes = Vec::new();
        for l in t.ligne {
            lignes.push(self.ligne_valide(&sujet, avoir_du_type, l)?);
        }
        if let Some(operation) = operation {
            let sens_attendu = if avoir_du_type {
                operation.sens_tiers_facture().inverse()
            } else {
                operation.sens_tiers_facture()
            };
            if lignes
                .iter()
                .any(|l| l.categorie == CategorieLigne::Tiers && l.sens != sens_attendu)
            {
                return Err(invalide(&sujet, "compte de tiers du mauvais côté"));
            }
        }
        if lignes.is_empty() {
            return Err(invalide(&sujet, "aucune ligne"));
        }
        if t.complete
            && !(lignes.iter().any(|l| l.sens == Sens::Debit)
                && lignes.iter().any(|l| l.sens == Sens::Credit))
        {
            return Err(invalide(
                &sujet,
                "écriture complète sans débit ou sans crédit",
            ));
        }
        Ok(EcritureType {
            code: t.code,
            intitule: t.intitule,
            source: t.source,
            documents: t.documents,
            type_journal,
            complete: t.complete,
            a_confirmer_par,
            prelevement: t.prelevement,
            avoir: avoir_du_type,
            lignes,
        })
    }

    #[allow(clippy::too_many_lines)]
    fn ligne_valide(
        &self,
        type_code: &str,
        avoir: bool,
        l: LigneBrute,
    ) -> Result<LigneType, ErreurReferentiel> {
        let sujet = format!("{type_code} (ligne {})", l.categorie);
        let sens = match l.sens.as_str() {
            "debit" => Sens::Debit,
            "credit" => Sens::Credit,
            _ => return Err(invalide(&sujet, "sens inconnu")),
        };
        let categorie = CategorieLigne::depuis_code(&l.categorie)
            .ok_or_else(|| invalide(&sujet, "catégorie inconnue"))?;
        // Un rôle du dossier renvoie aux sources de `roles-comptes.toml` ; toute autre ligne cite
        // une page.
        let page_exigee = categorie != CategorieLigne::RoleDossier;
        if !texte_valide(&l.source) || (page_exigee && !l.source.contains("p. PDF")) {
            return Err(invalide(&sujet, "source absente ou sans page « p. PDF »"));
        }
        let pages_liste = pages_de_la_liste(&l.source);
        // Champs admis par catégorie.
        let a_troncs = matches!(
            categorie,
            CategorieLigne::Charge
                | CategorieLigne::Produit
                | CategorieLigne::Immobilisation
                | CategorieLigne::Tiers
                | CategorieLigne::Tva
                | CategorieLigne::Retenue
        );
        if a_troncs == l.troncs.is_empty()
            || (categorie == CategorieLigne::Tiers) != l.tiers.is_some()
            || (categorie == CategorieLigne::Tva) != l.role_tva.is_some()
            || (categorie == CategorieLigne::Tresorerie) == l.types_tresorerie.is_empty()
            || (categorie == CategorieLigne::RoleDossier) != l.role_compte.is_some()
        {
            return Err(invalide(&sujet, "champs incohérents avec la catégorie"));
        }
        let role_tva = match l.role_tva.as_deref() {
            None => None,
            Some("facturee") => Some(RoleCompteTva::Facturee),
            Some("recuperable") => Some(RoleCompteTva::Recuperable),
            Some(_) => return Err(invalide(&sujet, "rôle de TVA inconnu")),
        };
        let role_compte = match l.role_compte.as_deref() {
            None => None,
            Some(code) => Some(
                RoleCompte::depuis_code(code).ok_or_else(|| invalide(&sujet, "rôle inconnu"))?,
            ),
        };
        let mut types_tresorerie: Vec<TypeTresorerie> = Vec::new();
        for code in &l.types_tresorerie {
            let t = TypeTresorerie::depuis_code(code)
                .ok_or_else(|| invalide(&sujet, "type de trésorerie inconnu"))?;
            if types_tresorerie.contains(&t) {
                return Err(invalide(&sujet, "type de trésorerie répété"));
            }
            types_tresorerie.push(t);
        }
        if categorie == CategorieLigne::VirementInterne
            && !self
                .comptes()
                .any(|c| c.marque_virement_interne().is_some())
        {
            return Err(invalide(&sujet, "aucun compte marqué virement interne"));
        }
        let comptes_tva = self.comptes_de_tva()?;
        // Sens attendu : celui de la facture, inversé pour un avoir (contre-passation).
        let attendu = |sens_facture: Sens| {
            if avoir {
                sens_facture.inverse()
            } else {
                sens_facture
            }
        };
        let mut troncs: Vec<NumeroCompte> = Vec::new();
        for numero in &l.troncs {
            let tronc =
                NumeroCompte::parse(numero).map_err(|erreur| ErreurReferentiel::Numero {
                    numero: numero.clone(),
                    erreur,
                })?;
            let officiel = self.compte(&tronc).ok_or_else(|| {
                invalide(&sujet, &format!("{numero} absent de la liste officielle"))
            })?;
            if troncs.contains(&tronc) {
                return Err(invalide(&sujet, &format!("{numero} répété")));
            }
            let collectif = self.est_collectif(&tronc);
            let (nature_ok, sens_ok, collectif_ok) = match categorie {
                CategorieLigne::Charge => (
                    officiel.nature() == Nature::Charge,
                    sens == attendu(Sens::Debit),
                    !collectif,
                ),
                CategorieLigne::Produit => (
                    officiel.nature() == Nature::Produit,
                    sens == attendu(Sens::Credit),
                    !collectif,
                ),
                CategorieLigne::Immobilisation => (
                    officiel.nature() == Nature::Bilan
                        && officiel.classe() == 2
                        && !numero.starts_with("28")
                        && !numero.starts_with("29"),
                    sens == attendu(Sens::Debit),
                    !collectif,
                ),
                CategorieLigne::Tiers => (officiel.nature() == Nature::Bilan, true, collectif),
                CategorieLigne::Tva => {
                    let role = comptes_tva.role(&tronc);
                    (
                        role.is_some() && role == role_tva,
                        sens == attendu(if role_tva == Some(RoleCompteTva::Facturee) {
                            Sens::Credit
                        } else {
                            Sens::Debit
                        }),
                        !collectif,
                    )
                }
                CategorieLigne::Retenue => (
                    officiel.nature() == Nature::Bilan,
                    sens == attendu(Sens::Credit),
                    !collectif,
                ),
                _ => (false, false, false),
            };
            if !nature_ok {
                return Err(invalide(
                    &sujet,
                    &format!("{numero} : nature ou rôle inattendu"),
                ));
            }
            if !sens_ok {
                return Err(invalide(&sujet, &format!("{numero} : sens inattendu")));
            }
            if !collectif_ok {
                return Err(invalide(
                    &sujet,
                    &format!("{numero} : collectif attendu pour un tiers, interdit sinon"),
                ));
            }
            if categorie == CategorieLigne::Tiers {
                let admis = self.types_de_tiers_admis(&tronc);
                let type_tiers = l.tiers.as_deref().unwrap_or_default();
                if !admis.is_empty() && !admis.iter().any(|t| t == type_tiers) {
                    return Err(invalide(
                        &sujet,
                        &format!("{numero} : type de tiers non admis"),
                    ));
                }
            }
            if !pages_liste.contains(&officiel.page()) {
                return Err(invalide(
                    &sujet,
                    &format!(
                        "la page {} de {numero} ne figure pas dans la source",
                        officiel.page()
                    ),
                ));
            }
            troncs.push(tronc);
        }
        if let Some(t) = &l.tiers
            && !code_valide(t, false)
        {
            return Err(invalide(&sujet, "type de tiers mal formé"));
        }
        Ok(LigneType {
            sens,
            categorie,
            troncs,
            tiers: l.tiers,
            role_tva,
            types_tresorerie,
            role_compte,
            source: l.source,
        })
    }
}
