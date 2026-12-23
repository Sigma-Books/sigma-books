//! Cassettes versionnées (ADR 0043 point 3) : enveloppe autour de la cassette de `ia`
//! (réponses indexées par l'empreinte de la requête), avec ce qu'il faut pour **détecter une
//! dérive** et **refuser une donnée non synthétique**.
//!
//! - `format` : version de l'enveloppe ; `generateur` : version du générateur ; `graine`,
//!   `documents`, `pays`, `fournisseur` : de quoi rejouer la même évaluation ;
//! - `empreinte_prompts` : SHA-256 des consignes (nom, version, texte) au moment de
//!   l'enregistrement ; un prompt modifié depuis rend la cassette périmée **avec un message
//!   explicite** (la requête, elle, change déjà d'empreinte : c'est la seconde ceinture) ;
//! - `empreinte_contenu` : SHA-256 de la cassette ; une réponse modifiée à la main ou un fichier
//!   tronqué est refusé ;
//! - contrôle IA16 : toute réponse ne contient que des noms (`…SYNTH`) et des identifiants
//!   (`SYNTH-nnnnnn`) factices, aucune adresse de courriel ni URL.
//!
//! Aucune clé d'API, aucun en-tête, aucune requête n'est enregistré : seulement l'étape,
//! l'empreinte de la requête et la réponse du fournisseur.

use ia::{Cassette, Enregistreur, Rejoueur, prompts::PROMPTS};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::{VERSION_GENERATEUR, generer_jeu};
use crate::harnais::Harnais;
use crate::mesure::NatureFournisseur;
use crate::oracle::Oracle;

/// Version de l'enveloppe.
pub const FORMAT: u32 = 1;
/// Graine du jeu de rejeu versionné (choix Sigma : date de la PR, sans signification).
pub const GRAINE_DE_REFERENCE: u64 = 20_261_223;
/// Documents du jeu de rejeu par pays (choix Sigma : assez pour couvrir les quatre types de
/// pièce trois fois ; le jeu de mise en production est bien plus grand, ADR 0043 point 2).
pub const DOCUMENTS_DE_REFERENCE: u64 = 12;
/// Plafond de lecture d'un fichier de cassette.
pub const OCTETS_MAX: usize = 4 * 1024 * 1024;
/// Fournisseur de la cassette du jeu de rejeu.
pub const ORACLE: &str = "oracle-fictif";

/// Fichier de cassette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FichierCassette {
    /// Version de l'enveloppe.
    pub format: u32,
    /// Version du générateur.
    pub generateur: u32,
    /// Graine du jeu.
    pub graine: u64,
    /// Nombre de documents.
    pub documents: u64,
    /// Pays du dossier.
    pub pays: String,
    /// Identifiant du fournisseur enregistré (modèle et version pour un vrai modèle).
    pub fournisseur: String,
    /// Nature du fournisseur enregistré (oracle ou modèle réel).
    pub nature: NatureFournisseur,
    /// Empreinte des consignes à l'enregistrement.
    pub empreinte_prompts: String,
    /// Empreinte de la cassette.
    pub empreinte_contenu: String,
    /// Réponses enregistrées.
    pub cassette: Cassette,
}

fn hex(octets: &[u8]) -> String {
    octets.iter().fold(String::new(), |mut sortie, o| {
        use std::fmt::Write;
        let _ = write!(sortie, "{o:02x}");
        sortie
    })
}

/// Empreinte des consignes publiques du dépôt (nom, version et texte de chacune).
#[must_use]
pub fn empreinte_prompts() -> String {
    let mut h = Sha256::new();
    for p in PROMPTS {
        for champ in [
            p.nom.as_bytes(),
            &p.version.to_be_bytes(),
            p.modele.as_bytes(),
        ] {
            h.update((champ.len() as u64).to_be_bytes());
            h.update(champ);
        }
    }
    hex(&h.finalize())
}

fn empreinte_cassette(c: &Cassette) -> Result<String, ErreurEvals> {
    let octets = c
        .en_octets()
        .map_err(|e| ErreurEvals::Cassette(e.to_string()))?;
    Ok(hex(&Sha256::digest(octets)))
}

fn controler_texte(texte: &str) -> Result<(), ErreurEvals> {
    let refus = |quoi: &str| ErreurEvals::Cassette(format!("donnée non synthétique ({quoi})"));
    if texte.contains('@') || texte.contains("://") {
        return Err(refus("adresse"));
    }
    Ok(())
}

fn controler_valeur(v: &Value, cle: Option<&str>) -> Result<(), ErreurEvals> {
    match v {
        Value::String(s) => {
            controler_texte(s)?;
            let attendu = match cle {
                Some("identifiant_fiscal") => s
                    .strip_prefix("SYNTH-")
                    .is_some_and(|n| n.len() == 6 && n.bytes().all(|b| b.is_ascii_digit())),
                Some("nom") => s.ends_with("SYNTH") || s.contains("SYNTH"),
                _ => true,
            };
            if attendu {
                Ok(())
            } else {
                Err(ErreurEvals::Cassette(format!(
                    "donnée non synthétique (champ {})",
                    cle.unwrap_or("?")
                )))
            }
        }
        Value::Array(a) => a.iter().try_for_each(|x| controler_valeur(x, cle)),
        Value::Object(o) => o
            .iter()
            .try_for_each(|(k, x)| controler_valeur(x, Some(k.as_str()))),
        _ => Ok(()),
    }
}

impl FichierCassette {
    /// Enveloppe une cassette fraîchement enregistrée.
    ///
    /// # Errors
    /// [`ErreurEvals::Cassette`] si la cassette ne se sérialise pas ou contient une donnée non
    /// synthétique : on n'écrit jamais un fichier que [`Self::verifier`] refuserait.
    pub fn nouveau(
        cassette: Cassette,
        graine: u64,
        documents: u64,
        pays: &str,
        fournisseur: &str,
        nature: NatureFournisseur,
    ) -> Result<Self, ErreurEvals> {
        let f = Self {
            format: FORMAT,
            generateur: VERSION_GENERATEUR,
            graine,
            documents,
            pays: pays.to_owned(),
            fournisseur: fournisseur.to_owned(),
            nature,
            empreinte_prompts: empreinte_prompts(),
            empreinte_contenu: empreinte_cassette(&cassette)?,
            cassette,
        };
        f.verifier()?;
        Ok(f)
    }

    /// Lit un fichier (taille bornée **avant** l'analyse) et le vérifie.
    ///
    /// # Errors
    /// [`ErreurEvals::Cassette`] : trop grand, illisible, format inconnu, contenu altéré,
    /// consignes ou générateur modifiés depuis l'enregistrement, donnée non synthétique.
    pub fn lire(octets: &[u8]) -> Result<Self, ErreurEvals> {
        if octets.len() > OCTETS_MAX {
            return Err(ErreurEvals::Cassette("fichier trop grand".to_owned()));
        }
        let f: Self = serde_json::from_slice(octets)
            .map_err(|_| ErreurEvals::Cassette("fichier illisible".to_owned()))?;
        f.verifier()?;
        Ok(f)
    }

    /// Octets à écrire (JSON indenté, ordre des champs fixe : diff lisible).
    ///
    /// # Errors
    /// [`ErreurEvals::Cassette`] si la sérialisation échoue (ne se produit pas).
    pub fn en_octets(&self) -> Result<Vec<u8>, ErreurEvals> {
        let mut o = serde_json::to_vec_pretty(self)
            .map_err(|_| ErreurEvals::Cassette("sérialisation".to_owned()))?;
        o.push(b'\n');
        Ok(o)
    }

    /// Contrôles d'intégrité et de dérive.
    ///
    /// # Errors
    /// [`ErreurEvals::Cassette`] avec la cause.
    pub fn verifier(&self) -> Result<(), ErreurEvals> {
        let erreur = |m: &str| Err(ErreurEvals::Cassette(m.to_owned()));
        if self.format != FORMAT {
            return erreur("format inconnu");
        }
        if self.generateur != VERSION_GENERATEUR {
            return erreur("générateur modifié depuis l'enregistrement : cassette périmée");
        }
        if self.empreinte_prompts != empreinte_prompts() {
            return erreur(
                "consignes (prompts) modifiées depuis l'enregistrement : cassette périmée",
            );
        }
        if self.empreinte_contenu != empreinte_cassette(&self.cassette)? {
            return erreur("contenu altéré (empreinte différente)");
        }
        for entree in &self.cassette.entrees {
            let v: Value = serde_json::from_str(&entree.reponse)
                .map_err(|_| ErreurEvals::Cassette("réponse enregistrée illisible".to_owned()))?;
            controler_valeur(&v, None)?;
        }
        Ok(())
    }

    /// Nom à porter par le rapport d'un rejeu : un rejeu d'oracle n'est pas une mesure de modèle.
    #[must_use]
    pub fn nom_de_mesure(&self) -> String {
        format!("rejeu:{}", self.fournisseur)
    }

    /// Nature à porter par le rapport d'un rejeu : celle du fournisseur enregistré.
    #[must_use]
    pub const fn nature_de_mesure(&self) -> NatureFournisseur {
        self.nature
    }

    /// Fournisseur qui rejoue ce fichier.
    #[must_use]
    pub fn rejoueur(&self) -> Rejoueur {
        Rejoueur::new(self.cassette.clone())
    }
}

/// Enregistre l'**oracle** (sans défaut) sur le jeu de rejeu d'un dossier : c'est ainsi que sont
/// produits les fichiers versionnés. Un vrai modèle s'enregistre de la même façon avec
/// `Enregistreur` autour de son fournisseur.
///
/// # Errors
/// Voir [`ErreurEvals`].
pub async fn enregistrer_le_jeu_de_reference(
    dossier: &Dossier,
) -> Result<FichierCassette, ErreurEvals> {
    let documents = generer_jeu(dossier, GRAINE_DE_REFERENCE, DOCUMENTS_DE_REFERENCE)?;
    let enregistreur = Enregistreur::new(Oracle::new(dossier, &documents, Vec::new())?);
    Harnais::new(dossier)
        .executer(&enregistreur, ORACLE, NatureFournisseur::Oracle, &documents)
        .await?;
    FichierCassette::nouveau(
        enregistreur.cassette(),
        GRAINE_DE_REFERENCE,
        DOCUMENTS_DE_REFERENCE,
        dossier.pays.code(),
        ORACLE,
        NatureFournisseur::Oracle,
    )
}
