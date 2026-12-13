//! Données de protection des données personnelles d'un pays (ADR 0036 point 3, amendement de
//! l'ADR 0030) : autorité, loi, formalités de transfert hors du territoire, règle de stockage des
//! factures, durée de rétention des données de traitement.
//!
//! Série **indépendante** des paquets fiscaux : `data/protection/<xx>/<version>/protection-donnees.toml`.
//! Une loi de protection des données change à son propre rythme, et un paquet fiscal ne doit pas
//! être recopié pour porter un seul fichier (les versions fiscales sont immuables, ADR 0030
//! point 3). Chaque version est figée par `data/protection/EMPREINTES` (test), comme les paquets.
//!
//! **Chaque entrée cite sa source** (document déclaré, référence, page dans la plage du document) ;
//! une valeur non sourcée reste **absente** (`None`) : le code n'en déduit rien. Le code
//! **n'interprète aucun texte de loi** : `ia` n'en tire que l'indicateur
//! [`ProtectionDonnees::stockage_territoire`] ; le reste est affiché à l'administrateur avec sa
//! source et sa version.

use serde::Deserialize;
use time::Date;

use crate::date;
use crate::erreur::ErreurFiscale;
use crate::version::{pays_valide, version_valide};

/// Longueur maximale d'un texte de donnée (octets).
const TEXTE_MAX: usize = 2000;

/// Paquets embarqués : (pays en minuscules, version, texte). Une ligne par version publiée.
pub(crate) const PROTECTIONS: &[(&str, &str, &str)] = &[(
    "sn",
    "2026.1",
    include_str!("../data/protection/sn/2026.1/protection-donnees.toml"),
)];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentBrut {
    id: String,
    titre: String,
    pages_min: u16,
    pages_max: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceBrute {
    document: Option<String>,
    reference: String,
    page: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TexteSource {
    texte: String,
    #[serde(flatten)]
    source: SourceBrute,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StockageBrut {
    territoire_obligatoire: bool,
    #[serde(flatten)]
    source: SourceBrute,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetentionBrute {
    jours: u32,
    #[serde(flatten)]
    source: SourceBrute,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Brut {
    pays: String,
    version: String,
    date_effet: String,
    source: String,
    #[serde(default)]
    document: Vec<DocumentBrut>,
    autorite: Option<TexteSource>,
    loi: Option<TexteSource>,
    formalites_transfert: Option<TexteSource>,
    stockage_factures: Option<StockageBrut>,
    retention_traitement: Option<RetentionBrute>,
}

/// Source d'une donnée : document déclaré, référence (article…) et page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLegale {
    /// Identifiant du document dans la version.
    pub document: String,
    /// Référence dans le document (article, alinéa).
    pub reference: String,
    /// Page (PDF) du document.
    pub page: u16,
}

/// Texte accompagné de sa source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DonneeTexte {
    /// Texte de la donnée (un fait, jamais une copie du texte de loi).
    pub texte: String,
    /// Source.
    pub source: SourceLegale,
}

/// Règle de stockage des factures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockageFactures {
    /// Les factures doivent être stockées sur le territoire.
    pub territoire_obligatoire: bool,
    /// Source.
    pub source: SourceLegale,
}

/// Durée de rétention des données de traitement (en jours).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionTraitement {
    /// Durée en jours.
    pub jours: u32,
    /// Source.
    pub source: SourceLegale,
}

/// Données de protection d'un pays, version chargée et validée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectionDonnees {
    pays: String,
    version: String,
    date_effet: Date,
    source: String,
    /// Autorité de protection des données.
    pub autorite: Option<DonneeTexte>,
    /// Loi de protection des données personnelles.
    pub loi: Option<DonneeTexte>,
    /// Formalités de transfert hors du territoire.
    pub formalites_transfert: Option<DonneeTexte>,
    /// Règle de stockage des factures.
    pub stockage_factures: Option<StockageFactures>,
    /// Rétention des données de traitement.
    pub retention_traitement: Option<RetentionTraitement>,
}

impl ProtectionDonnees {
    /// Charge et valide un fichier `protection-donnees.toml`.
    ///
    /// # Errors
    /// [`ErreurFiscale`] : syntaxe, pays, version, date, document inconnu, page hors plage,
    /// texte vide ou trop long.
    pub fn depuis_texte(texte: &str) -> Result<Self, ErreurFiscale> {
        let brut: Brut =
            toml::from_str(texte).map_err(|e| ErreurFiscale::Syntaxe(e.to_string()))?;
        if !pays_valide(&brut.pays) {
            return Err(ErreurFiscale::Pays(brut.pays));
        }
        if !version_valide(&brut.version) {
            return Err(ErreurFiscale::Version(brut.version));
        }
        let date_effet =
            date::lire(&brut.date_effet).ok_or_else(|| ErreurFiscale::Date("date_effet".into()))?;
        if brut.source.trim().is_empty() || brut.source.len() > TEXTE_MAX {
            return Err(ErreurFiscale::SansSource("source".into()));
        }
        for d in &brut.document {
            if d.id.trim().is_empty()
                || d.titre.trim().is_empty()
                || d.pages_min == 0
                || d.pages_min > d.pages_max
            {
                return Err(ErreurFiscale::Document(d.id.clone()));
            }
        }
        let source = |code: &str, s: SourceBrute| -> Result<SourceLegale, ErreurFiscale> {
            // Une seule `[[document]]` : le nom du document peut être omis ; sinon il est exigé.
            let document = match (s.document, brut.document.as_slice()) {
                (Some(id), docs) if docs.iter().any(|d| d.id == id) => id,
                (None, [seul]) => seul.id.clone(),
                _ => return Err(ErreurFiscale::Document(code.into())),
            };
            let doc = brut
                .document
                .iter()
                .find(|d| d.id == document)
                .ok_or_else(|| ErreurFiscale::Document(code.into()))?;
            if s.reference.trim().is_empty() || s.reference.len() > 200 {
                return Err(ErreurFiscale::SansSource(code.into()));
            }
            if s.page < doc.pages_min || s.page > doc.pages_max {
                return Err(ErreurFiscale::Page {
                    code: code.into(),
                    page: s.page,
                });
            }
            Ok(SourceLegale {
                document,
                reference: s.reference,
                page: s.page,
            })
        };
        let texte_source = |code: &str, t: Option<TexteSource>| {
            t.map(|t| {
                if t.texte.trim().is_empty() || t.texte.len() > TEXTE_MAX {
                    return Err(ErreurFiscale::SansLibelle(code.into()));
                }
                Ok(DonneeTexte {
                    texte: t.texte,
                    source: source(code, t.source)?,
                })
            })
            .transpose()
        };
        let autorite = texte_source("autorite", brut.autorite)?;
        let loi = texte_source("loi", brut.loi)?;
        let formalites_transfert = texte_source("formalites_transfert", brut.formalites_transfert)?;
        let stockage_factures = brut
            .stockage_factures
            .map(|s| {
                Ok::<_, ErreurFiscale>(StockageFactures {
                    territoire_obligatoire: s.territoire_obligatoire,
                    source: source("stockage_factures", s.source)?,
                })
            })
            .transpose()?;
        let retention_traitement = brut
            .retention_traitement
            .map(|r| {
                if r.jours == 0 {
                    return Err(ErreurFiscale::Incoherente {
                        code: "retention_traitement".into(),
                        motif: "durée nulle",
                    });
                }
                Ok(RetentionTraitement {
                    jours: r.jours,
                    source: source("retention_traitement", r.source)?,
                })
            })
            .transpose()?;
        Ok(Self {
            pays: brut.pays,
            version: brut.version,
            date_effet,
            source: brut.source,
            autorite,
            loi,
            formalites_transfert,
            stockage_factures,
            retention_traitement,
        })
    }

    /// Pays (code en majuscules).
    #[must_use]
    pub fn pays(&self) -> &str {
        &self.pays
    }

    /// Identifiant de version (`AAAA.N`).
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Identifiant complet, `sn-protection-2026.1` (pays en minuscules).
    #[must_use]
    pub fn identifiant(&self) -> String {
        format!(
            "{}-protection-{}",
            self.pays.to_ascii_lowercase(),
            self.version
        )
    }

    /// Date d'effet de la version de données.
    #[must_use]
    pub const fn date_effet(&self) -> Date {
        self.date_effet
    }

    /// Sources de la version, en une phrase.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Le paquet exige-t-il le stockage des factures sur le territoire ? `false` si la donnée est
    /// absente (aucune base légale connue : le hors-territoire reste refusé sans attestation).
    #[must_use]
    pub fn stockage_territoire(&self) -> bool {
        self.stockage_factures
            .as_ref()
            .is_some_and(|s| s.territoire_obligatoire)
    }
}

/// Registre des données de protection : pays, versions, sélection par date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistreProtection {
    versions: Vec<ProtectionDonnees>,
}

impl RegistreProtection {
    /// Les données officielles embarquées.
    ///
    /// # Errors
    /// [`ErreurFiscale`] si une version embarquée est invalide (ne doit jamais arriver : testé).
    pub fn officiel() -> Result<Self, ErreurFiscale> {
        let mut versions = Vec::new();
        for (pays, version, texte) in PROTECTIONS {
            let p = ProtectionDonnees::depuis_texte(texte)?;
            if !p.pays.eq_ignore_ascii_case(pays) || p.version != *version {
                return Err(ErreurFiscale::Version(format!("{pays}/{version}")));
            }
            versions.push(p);
        }
        Self::depuis_versions(versions)
    }

    /// Registre de versions déjà chargées (paquets factices des tests).
    ///
    /// # Errors
    /// [`ErreurFiscale::VersionEnDouble`] ou [`ErreurFiscale::DateEffetEnDouble`].
    pub fn depuis_versions(mut versions: Vec<ProtectionDonnees>) -> Result<Self, ErreurFiscale> {
        versions.sort_by(|a, b| {
            (a.pays.as_str(), a.date_effet, a.version.as_str()).cmp(&(
                b.pays.as_str(),
                b.date_effet,
                b.version.as_str(),
            ))
        });
        for paire in versions.windows(2) {
            if paire[0].pays == paire[1].pays {
                if paire[0].version == paire[1].version {
                    return Err(ErreurFiscale::VersionEnDouble(paire[0].identifiant()));
                }
                if paire[0].date_effet == paire[1].date_effet {
                    return Err(ErreurFiscale::DateEffetEnDouble {
                        pays: paire[0].pays.clone(),
                    });
                }
            }
        }
        Ok(Self { versions })
    }

    /// Versions d'un pays, de la plus ancienne à la plus récente.
    pub fn versions_du_pays<'a>(
        &'a self,
        pays: &'a str,
    ) -> impl Iterator<Item = &'a ProtectionDonnees> {
        self.versions.iter().filter(move |v| v.pays == pays)
    }

    /// Version applicable à un jour (la plus récente dont la date d'effet est atteinte) ; `None`
    /// si le pays n'a aucune donnée : « aucune base légale connue » (ADR 0036 point 3).
    #[must_use]
    pub fn applicable(&self, pays: &str, jour: Date) -> Option<&ProtectionDonnees> {
        self.versions
            .iter()
            .filter(|v| v.pays == pays && v.date_effet <= jour)
            .next_back()
    }
}
