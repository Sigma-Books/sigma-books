//! Paramètres par défaut de l'IA d'imputation (L4-18).
//!
//! `data/parametres-ia.toml` est un socle commun, sans pays : défauts du produit tirés de la spec
//! (§8.4, §8.8) et du plan L4, chacun avec sa source. Un paramètre que les sources ne chiffrent
//! pas n'a pas de valeur (la fonction qu'il règle reste inactive jusqu'à ce que le dossier le
//! pose) : aucun chiffre n'est inventé.

use serde::Deserialize;

use crate::{ErreurReferentiel, Referentiel};

/// Données embarquées : paramètres de l'IA.
const PARAMETRES_IA_TOML: &str = include_str!("../data/parametres-ia.toml");

const TEXTE_MAX: usize = 1024;

/// Un paramètre par défaut de l'IA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParametreIa {
    code: String,
    intitule: String,
    unite: String,
    valeur: Option<u32>,
    motif_absence: Option<String>,
    origine: String,
    source: String,
}

impl ParametreIa {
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

    /// Unité de la valeur.
    #[must_use]
    pub fn unite(&self) -> &str {
        &self.unite
    }

    /// Valeur par défaut ; `None` quand aucune source ne la chiffre.
    #[must_use]
    pub fn valeur(&self) -> Option<u32> {
        self.valeur
    }

    /// Pourquoi il n'y a pas de valeur (présent si et seulement si `valeur` est absente).
    #[must_use]
    pub fn motif_absence(&self) -> Option<&str> {
        self.motif_absence.as_deref()
    }

    /// Origine : `spec`, `plan` ou `choix_sigma`.
    #[must_use]
    pub fn origine(&self) -> &str {
        &self.origine
    }

    /// Source (document, section, décision).
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// Paramètres par défaut validés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParametresIa {
    entrees: Vec<ParametreIa>,
}

impl ParametresIa {
    /// Les paramètres, dans l'ordre des données.
    #[must_use]
    pub fn entrees(&self) -> &[ParametreIa] {
        &self.entrees
    }

    /// Paramètre d'un code.
    #[must_use]
    pub fn parametre(&self, code: &str) -> Option<&ParametreIa> {
        self.entrees.iter().find(|p| p.code == code)
    }

    /// Valeur par défaut d'un paramètre (`None` s'il est inconnu ou sans valeur).
    #[must_use]
    pub fn valeur(&self, code: &str) -> Option<u32> {
        self.parametre(code).and_then(ParametreIa::valeur)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Brut {
    parametre: Vec<ParametreBrut>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParametreBrut {
    code: String,
    intitule: String,
    unite: String,
    valeur: Option<u32>,
    motif_absence: Option<String>,
    origine: String,
    source: String,
}

fn invalide(code: &str, motif: &str) -> ErreurReferentiel {
    ErreurReferentiel::ParametresIa(format!("{code} : {motif}"))
}

fn texte_valide(texte: &str) -> bool {
    !texte.trim().is_empty() && texte.len() <= TEXTE_MAX && !texte.chars().any(char::is_control)
}

fn code_valide(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !code.starts_with('_')
        && !code.ends_with('_')
}

impl Referentiel {
    /// Paramètres par défaut de l'IA, lus de `data/parametres-ia.toml`.
    ///
    /// # Errors
    /// [`ErreurReferentiel`] si les données embarquées sont invalides (garanti par les tests).
    pub fn parametres_ia(&self) -> Result<ParametresIa, ErreurReferentiel> {
        self.parametres_ia_depuis_toml(PARAMETRES_IA_TOML)
    }

    /// Paramètres de l'IA au format de `data/parametres-ia.toml` : codes bien formés et uniques,
    /// textes et source renseignés, origine connue, valeur strictement positive (au plus 100 en
    /// pourcentage), et exactement l'une de `valeur` ou `motif_absence`.
    ///
    /// # Errors
    /// [`ErreurReferentiel::ParametresIa`] décrivant la première anomalie rencontrée.
    pub fn parametres_ia_depuis_toml(
        &self,
        texte_toml: &str,
    ) -> Result<ParametresIa, ErreurReferentiel> {
        let brut: Brut =
            toml::from_str(texte_toml).map_err(|e| ErreurReferentiel::Syntaxe(e.to_string()))?;
        let mut entrees: Vec<ParametreIa> = Vec::new();
        for p in brut.parametre {
            if !code_valide(&p.code) {
                return Err(invalide(&p.code, "code mal formé"));
            }
            if entrees.iter().any(|x| x.code == p.code) {
                return Err(invalide(&p.code, "paramètre défini deux fois"));
            }
            if !texte_valide(&p.intitule) || !texte_valide(&p.unite) || !texte_valide(&p.source) {
                return Err(invalide(&p.code, "intitulé, unité ou source invalide"));
            }
            if !matches!(p.origine.as_str(), "spec" | "plan" | "choix_sigma") {
                return Err(invalide(&p.code, "origine inconnue"));
            }
            match (&p.valeur, &p.motif_absence) {
                (Some(0), _) => return Err(invalide(&p.code, "valeur nulle")),
                (Some(v), None) => {
                    if p.unite == "pourcent" && *v > 100 {
                        return Err(invalide(&p.code, "pourcentage supérieur à 100"));
                    }
                }
                (None, Some(m)) if texte_valide(m) => {}
                _ => {
                    return Err(invalide(
                        &p.code,
                        "exactement une de `valeur` ou `motif_absence` (non vide)",
                    ));
                }
            }
            entrees.push(ParametreIa {
                code: p.code,
                intitule: p.intitule,
                unite: p.unite,
                valeur: p.valeur,
                motif_absence: p.motif_absence,
                origine: p.origine,
                source: p.source,
            });
        }
        if entrees.is_empty() {
            return Err(invalide("fichier", "aucun paramètre"));
        }
        Ok(ParametresIa { entrees })
    }
}
