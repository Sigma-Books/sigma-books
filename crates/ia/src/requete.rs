//! Requête typée au modèle et réponse brute bornée (ADR 0036 point 1).
//!
//! **Ce que le type interdit** (minimisation par construction, ADR 0038 point 1, menaces F5.3,
//! IA7, IA15, IA17) : une requête n'a **aucun champ pour un outil** (ni appel de fonction, ni
//! recherche en ligne, ni navigation), **aucun pour le nom du fichier**, l'objet d'un courriel
//! ou l'adresse d'un expéditeur, **aucun montant** dans le contexte d'imputation ni identifiant
//! bancaire, **aucune donnée d'un autre dossier** (le contexte est construit par l'appelant
//! pour un seul dossier). La température est toujours la plus basse admise.
//!
//! `Debug` n'affiche **jamais** le contenu : seulement l'étape, les tailles et le nom de la
//! consigne (F2.11).

use std::fmt;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::contexte::CandidatsImputation;
use crate::delimitation::{Delimiteur, MARQUE_FRONTIERE, NatureChamp};
use crate::erreur::{ErreurFournisseur, ErreurRequete};
use crate::prompts::{self, PromptVersionne};
use crate::schema::{Etape, TypeDocument, VERSION_SCHEMA};
use crate::valeurs::Taux;

/// Signature d'un fichier PNG.
const SIGNATURE_PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Page rasterisée par le bac à sable (ADR 0035) : **un PNG**, jamais le fichier d'origine ni la
/// couche texte d'un PDF (ce que voit l'humain est ce que lit le modèle, IA2).
#[derive(Clone, PartialEq, Eq)]
pub struct ImagePng(Vec<u8>);

impl ImagePng {
    /// Enveloppe une image PNG. Le décodage et la revalidation ont eu lieu dans le superviseur ;
    /// on ne vérifie ici que la signature.
    ///
    /// # Errors
    /// [`ErreurRequete::ImageInvalide`] si les octets ne commencent pas par la signature PNG.
    pub fn new(octets: Vec<u8>) -> Result<Self, ErreurRequete> {
        if octets.starts_with(&SIGNATURE_PNG) {
            Ok(Self(octets))
        } else {
            Err(ErreurRequete::ImageInvalide)
        }
    }

    /// Les octets du PNG.
    #[must_use]
    pub fn octets(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for ImagePng {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ImagePng({} octets)", self.0.len())
    }
}

/// Température demandée : toujours la plus basse admise par le fournisseur (ADR 0038 point 1).
/// Un seul état possible : l'adaptateur la traduit en la valeur de son protocole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Temperature {
    /// La plus basse que le fournisseur admet.
    LaPlusBasse,
}

/// Bornes de la requête (réglages d'instance lus par `api` ; aucune valeur par défaut).
/// Le **délai** est obligatoire (Tryton appelle son fournisseur sans délai,
/// `document_incoming_ocr_typless/document.py:145` : contre-exemple ; Bigcapital borne le sien,
/// `packages/server/src/common/config/ai.ts:20-35`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BornesRequete {
    /// Jetons de sortie maximaux.
    pub jetons_sortie_max: u32,
    /// Délai maximal de l'appel.
    pub delai_max: Duration,
    /// Taille maximale de la réponse, en octets.
    pub octets_reponse_max: usize,
    /// Nombre maximal de pages envoyées.
    pub pages_max: usize,
}

impl BornesRequete {
    fn controler(&self) -> Result<(), ErreurRequete> {
        if self.jetons_sortie_max == 0
            || self.delai_max.is_zero()
            || self.octets_reponse_max == 0
            || self.pages_max == 0
        {
            Err(ErreurRequete::BornesInvalides)
        } else {
            Ok(())
        }
    }
}

/// Schéma attendu en sortie (étape, type de document, version).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaSortie {
    /// Étape.
    pub etape: Etape,
    /// Type de document, pour l'extraction.
    pub type_document: Option<TypeDocument>,
    /// Version du schéma.
    pub version: u32,
}

/// Requête au modèle. Construite seulement par les constructeurs ci-dessous.
#[derive(Clone, PartialEq, Eq)]
pub struct RequeteModele {
    schema: SchemaSortie,
    prompt: &'static PromptVersionne,
    consigne: String,
    texte: String,
    images: Vec<ImagePng>,
    bornes: BornesRequete,
    frontiere: String,
}

impl fmt::Debug for RequeteModele {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequeteModele")
            .field("etape", &self.schema.etape)
            .field("prompt", &self.prompt.nom)
            .field("pages", &self.images.len())
            .field("octets_texte", &self.texte.len())
            .finish_non_exhaustive()
    }
}

fn images_valides(images: &[ImagePng], bornes: &BornesRequete) -> Result<(), ErreurRequete> {
    if images.is_empty() || images.len() > bornes.pages_max {
        Err(ErreurRequete::NombreDePages)
    } else {
        Ok(())
    }
}

impl RequeteModele {
    /// Requête de **classification** : images seulement, texte fixe.
    ///
    /// # Errors
    /// [`ErreurRequete`] : bornes nulles, nombre de pages hors bornes.
    pub fn classification(
        images: Vec<ImagePng>,
        delimiteur: &Delimiteur,
        bornes: BornesRequete,
    ) -> Result<Self, ErreurRequete> {
        bornes.controler()?;
        images_valides(&images, &bornes)?;
        Ok(Self {
            schema: SchemaSortie {
                etape: Etape::Classification,
                type_document: None,
                version: VERSION_SCHEMA,
            },
            prompt: &prompts::CLASSIFICATION,
            consigne: prompts::CLASSIFICATION.rendre(delimiteur),
            texte: "Classe le document représenté par les pages jointes.".to_owned(),
            images,
            bornes,
            frontiere: delimiteur.frontiere().as_str().to_owned(),
        })
    }

    /// Requête d'**extraction** pour un type de document : images seulement, texte fixe tiré du
    /// vocabulaire fermé (le modèle ne choisit pas le schéma).
    ///
    /// # Errors
    /// [`ErreurRequete::TypeNonSupporte`] (note de frais, paie : L5) ; bornes ; pages.
    pub fn extraction(
        type_document: TypeDocument,
        images: Vec<ImagePng>,
        delimiteur: &Delimiteur,
        bornes: BornesRequete,
    ) -> Result<Self, ErreurRequete> {
        let prompt =
            prompts::pour_extraction(type_document).ok_or(ErreurRequete::TypeNonSupporte)?;
        bornes.controler()?;
        images_valides(&images, &bornes)?;
        Ok(Self {
            schema: SchemaSortie {
                etape: Etape::Extraction,
                type_document: Some(type_document),
                version: VERSION_SCHEMA,
            },
            prompt,
            consigne: prompt.rendre(delimiteur),
            texte: format!(
                "Type de document demandé : {}. Extrais les champs des pages jointes.",
                type_document.code()
            ),
            images,
            bornes,
            frontiere: delimiteur.frontiere().as_str().to_owned(),
        })
    }

    /// Requête d'**imputation** : le contexte minimal de l'ADR 0038 point 1, **sans image**.
    ///
    /// # Errors
    /// [`ErreurRequete`] : voir [`ContexteImputation::rendre`].
    pub fn imputation(
        contexte: &ContexteImputation,
        parametres: &ParametresContexte,
        delimiteur: &Delimiteur,
        bornes: BornesRequete,
    ) -> Result<Self, ErreurRequete> {
        bornes.controler()?;
        Ok(Self {
            schema: SchemaSortie {
                etape: Etape::Imputation,
                type_document: None,
                version: VERSION_SCHEMA,
            },
            prompt: &prompts::IMPUTATION,
            consigne: prompts::IMPUTATION.rendre(delimiteur),
            texte: contexte.rendre(parametres, delimiteur)?,
            images: Vec::new(),
            bornes,
            frontiere: delimiteur.frontiere().as_str().to_owned(),
        })
    }

    /// Schéma attendu en sortie.
    #[must_use]
    pub const fn schema(&self) -> &SchemaSortie {
        &self.schema
    }

    /// Étape.
    #[must_use]
    pub const fn etape(&self) -> Etape {
        self.schema.etape
    }

    /// Consigne versionnée employée (nom et version, pour `appel_ia` et les cassettes).
    #[must_use]
    pub const fn prompt(&self) -> &'static PromptVersionne {
        self.prompt
    }

    /// Consigne système rendue (frontière incluse).
    #[must_use]
    pub fn consigne_systeme(&self) -> &str {
        &self.consigne
    }

    /// Message de l'utilisateur : texte fixe ou contexte délimité.
    #[must_use]
    pub fn texte(&self) -> &str {
        &self.texte
    }

    /// Pages envoyées.
    #[must_use]
    pub fn images(&self) -> &[ImagePng] {
        &self.images
    }

    /// Bornes de l'appel.
    #[must_use]
    pub const fn bornes(&self) -> &BornesRequete {
        &self.bornes
    }

    /// Température demandée : toujours la plus basse.
    #[must_use]
    pub const fn temperature(&self) -> Temperature {
        Temperature::LaPlusBasse
    }

    /// Empreinte SHA-256 **stable** de la requête, en hexadécimal : étape, schéma, consigne,
    /// texte, pages et bornes. La **frontière aléatoire est neutralisée** (remplacée par
    /// `{{FRONTIERE}}`) : deux requêtes qui ne diffèrent que par elle ont la même empreinte, ce
    /// qui permet de rejouer une cassette (ADR 0043 point 3). Une consigne, un modèle de texte,
    /// une page ou une borne modifiés changent l'empreinte : la cassette est **périmée**.
    #[must_use]
    pub fn empreinte(&self) -> String {
        let neutre = |s: &str| s.replace(self.frontiere.as_str(), MARQUE_FRONTIERE);
        let mut h = Sha256::new();
        let mut champ = |octets: &[u8]| {
            h.update((octets.len() as u64).to_be_bytes());
            h.update(octets);
        };
        champ(self.schema.etape.code().as_bytes());
        champ(
            self.schema
                .type_document
                .map_or("", TypeDocument::code)
                .as_bytes(),
        );
        champ(&self.schema.version.to_be_bytes());
        champ(self.prompt.nom.as_bytes());
        champ(&self.prompt.version.to_be_bytes());
        champ(neutre(&self.consigne).as_bytes());
        champ(neutre(&self.texte).as_bytes());
        champ(&(self.images.len() as u64).to_be_bytes());
        for image in &self.images {
            champ(image.octets());
        }
        champ(&self.bornes.jetons_sortie_max.to_be_bytes());
        champ(&self.bornes.delai_max.as_millis().to_be_bytes());
        champ(&(self.bornes.octets_reponse_max as u64).to_be_bytes());
        hex(&h.finalize())
    }
}

fn hex(octets: &[u8]) -> String {
    const CHIFFRES: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(octets.len() * 2);
    for o in octets {
        s.push(char::from(CHIFFRES[usize::from(o >> 4)]));
        s.push(char::from(CHIFFRES[usize::from(o & 0x0F)]));
    }
    s
}

/// Paramètres du contexte d'imputation (réglages du dossier et de l'instance).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParametresContexte {
    /// Nombre maximal *n* d'exemples d'historique (paramètre du dossier, ADR 0038 point 1).
    pub exemples_max: usize,
    /// Longueur maximale d'un bloc délimité, en caractères.
    pub texte_max: usize,
}

/// Ligne extraite, telle que le modèle d'imputation la voit : libellé et taux, **jamais un
/// montant**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneContexte {
    /// Libellé de la ligne (donnée non fiable).
    pub libelle: Option<String>,
    /// Taux de TVA lu.
    pub taux_tva: Option<Taux>,
}

/// Candidat du plan ou du dossier : code et libellé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidat {
    /// Numéro de compte, code de journal ou code d'étiquette.
    pub code: String,
    /// Libellé.
    pub libelle: String,
}

/// Exemple d'historique du **même tiers** : compte et libellé de ligne, **sans montant ni
/// identifiant bancaire**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExempleHistorique {
    /// Compte utilisé.
    pub compte: String,
    /// Libellé de la ligne.
    pub libelle_ligne: String,
}

/// Contexte d'imputation (ADR 0038 point 1) : ce qui part au modèle, et **rien d'autre**. Le
/// type ne peut pas porter un nom de fichier, un montant, un identifiant bancaire ni la donnée
/// d'un autre dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContexteImputation {
    /// Nom de l'émetteur.
    pub emetteur: Option<String>,
    /// Lignes extraites (au moins une ; un reçu sans ligne en reçoit une synthétique de l'appelant).
    pub lignes: Vec<LigneContexte>,
    /// Comptes candidats du plan du dossier.
    pub comptes: Vec<Candidat>,
    /// Journaux candidats.
    pub journaux: Vec<Candidat>,
    /// Étiquettes de TVA candidates (paquet du pays).
    pub etiquettes_tva: Vec<Candidat>,
    /// Exemples d'historique du même tiers.
    pub historique: Vec<ExempleHistorique>,
}

/// Une ligne de bloc ne contient aucun caractère de contrôle (un saut de ligne fausserait la
/// structure du bloc). Le séparateur `|` reste admis : le bloc entier est une donnée délimitée.
fn propre(texte: &str) -> Result<&str, ErreurRequete> {
    if texte.chars().any(char::is_control) {
        Err(ErreurRequete::ChampInvalide)
    } else {
        Ok(texte)
    }
}

fn bloc_candidats(candidats: &[Candidat]) -> Result<String, ErreurRequete> {
    let mut lignes = Vec::with_capacity(candidats.len());
    for c in candidats {
        lignes.push(format!("{} | {}", propre(&c.code)?, propre(&c.libelle)?));
    }
    Ok(lignes.join("\n"))
}

impl ContexteImputation {
    /// Candidats que le validateur acceptera : **exactement** ce qui est envoyé.
    #[must_use]
    pub fn candidats(&self) -> CandidatsImputation {
        CandidatsImputation::new(
            self.comptes.iter().map(|c| c.code.clone()),
            self.journaux.iter().map(|c| c.code.clone()),
            self.etiquettes_tva.iter().map(|c| c.code.clone()),
            u32::try_from(self.lignes.len()).unwrap_or(u32::MAX),
        )
    }

    /// Texte de la requête : blocs délimités.
    ///
    /// # Errors
    /// [`ErreurRequete::SansLigne`] ; [`ErreurRequete::TropDExemples`] au-delà de
    /// `exemples_max` ; [`ErreurRequete::ChampInvalide`] (caractère de contrôle, saut de ligne compris,
    /// dans un code, un libellé ou un compte) ; [`ErreurRequete::Delimitation`].
    pub fn rendre(
        &self,
        parametres: &ParametresContexte,
        delimiteur: &Delimiteur,
    ) -> Result<String, ErreurRequete> {
        if self.lignes.is_empty() {
            return Err(ErreurRequete::SansLigne);
        }
        if self.historique.len() > parametres.exemples_max {
            return Err(ErreurRequete::TropDExemples);
        }
        let max = parametres.texte_max;
        let mut parties = Vec::new();
        if let Some(e) = &self.emetteur {
            parties.push(delimiteur.enrober(NatureChamp::Emetteur, propre(e)?, max)?);
        }
        let mut lignes = Vec::with_capacity(self.lignes.len());
        for (i, l) in self.lignes.iter().enumerate() {
            let libelle = propre(l.libelle.as_deref().unwrap_or(""))?;
            let taux = l.taux_tva.map_or_else(String::new, |t| t.to_string());
            lignes.push(format!("{i} | {libelle} | {taux}"));
        }
        parties.push(delimiteur.enrober(NatureChamp::LibellesLignes, &lignes.join("\n"), max)?);
        parties.push(delimiteur.enrober(
            NatureChamp::ComptesCandidats,
            &bloc_candidats(&self.comptes)?,
            max,
        )?);
        parties.push(delimiteur.enrober(
            NatureChamp::JournauxCandidats,
            &bloc_candidats(&self.journaux)?,
            max,
        )?);
        parties.push(delimiteur.enrober(
            NatureChamp::EtiquettesTva,
            &bloc_candidats(&self.etiquettes_tva)?,
            max,
        )?);
        let mut exemples = Vec::with_capacity(self.historique.len());
        for h in &self.historique {
            exemples.push(format!(
                "{} | {}",
                propre(&h.compte)?,
                propre(&h.libelle_ligne)?
            ));
        }
        parties.push(delimiteur.enrober(NatureChamp::Historique, &exemples.join("\n"), max)?);
        Ok(parties.join("\n"))
    }
}

/// Réponse **brute** et **bornée** d'un fournisseur : les octets sont encore non fiables.
#[derive(Clone, PartialEq, Eq)]
pub struct ReponseBrute {
    octets: Vec<u8>,
    jetons_entrants: u32,
    jetons_sortants: u32,
    duree: Duration,
}

impl ReponseBrute {
    /// Construit une réponse en refusant toute réponse plus grande que `octets_max` (la borne de
    /// la requête).
    ///
    /// # Errors
    /// [`ErreurFournisseur::ReponseTropGrande`].
    pub fn new(
        octets: Vec<u8>,
        jetons_entrants: u32,
        jetons_sortants: u32,
        duree: Duration,
        octets_max: usize,
    ) -> Result<Self, ErreurFournisseur> {
        if octets.len() > octets_max {
            return Err(ErreurFournisseur::ReponseTropGrande);
        }
        Ok(Self {
            octets,
            jetons_entrants,
            jetons_sortants,
            duree,
        })
    }

    /// Octets de la réponse (non fiables).
    #[must_use]
    pub fn octets(&self) -> &[u8] {
        &self.octets
    }

    /// Jetons consommés en entrée (coût, ADR 0039 point 4).
    #[must_use]
    pub const fn jetons_entrants(&self) -> u32 {
        self.jetons_entrants
    }

    /// Jetons produits.
    #[must_use]
    pub const fn jetons_sortants(&self) -> u32 {
        self.jetons_sortants
    }

    /// Durée de l'appel, mesurée par l'adaptateur (ce crate ne lit aucune horloge).
    #[must_use]
    pub const fn duree(&self) -> Duration {
        self.duree
    }
}

impl fmt::Debug for ReponseBrute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReponseBrute")
            .field("octets", &self.octets.len())
            .field("jetons_entrants", &self.jetons_entrants)
            .field("jetons_sortants", &self.jetons_sortants)
            .finish_non_exhaustive()
    }
}
