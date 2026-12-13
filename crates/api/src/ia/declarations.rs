//! Fichier de **déclarations** de l'exploitant : fournisseurs, régions de traitement, étapes,
//! classes de données, engagements contractuels, tarifs, triplets autorisés par pays de dossier et
//! attestations de formalités (ADR 0036 point 2).
//!
//! Le fichier est un **réglage d'instance** (`SIGMA_IA_POLITIQUE`, chemin absolu), pas une table de
//! la base : une compromission de l'application ne peut ni ajouter un hôte à la liste blanche, ni
//! élargir une région, ni fabriquer une attestation (écart assumé à la liste des migrations de
//! l'ADR 0036 : l'ajout d'une table d'attestation attend l'existence d'un administrateur
//! d'instance, absent en L4 ; menaces F5.6, F5.7). Aucun fournisseur, aucun modèle, aucune URL,
//! aucun prix n'est codé en dur : tout est ici.
//!
//! Format : `crates/api/ia-politique.example.toml`. Aucune clé d'API dans ce fichier : elle vient
//! d'une variable d'environnement (`SIGMA_IA_CLE_<NOM>`, secrets d'exécution, F5.4).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::str::FromStr;

use ia::plafonds::Tarif;
use ia::schema::Etape;
use ia::{
    Attestation, AutorisationPays, ClasseDonnees, CodePays, Engagements, FournisseurDeclare,
    ModeHebergement, NomLogique, PolitiqueInstance, Region,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use time::Date;

use super::http::Terminaison;

/// Taille maximale du fichier de déclarations (octets).
pub const TAILLE_MAX: usize = 256 * 1024;

/// Déclaration refusée (aucune valeur n'est recopiée).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurDeclarations {
    /// Fichier trop grand, illisible ou non conforme au format.
    #[error("fichier de déclarations illisible")]
    Syntaxe,
    /// Valeur hors bornes ou incohérente (nom, étape, classe, hôte, tarif, engagement…).
    #[error("déclaration invalide : {0}")]
    Invalide(&'static str),
}

/// Famille de protocole d'un fournisseur (un adaptateur par famille, ADR 0036 point 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocole {
    /// Interface « chat completions » (images en URL de données), implémentée par de nombreux
    /// serveurs, dont des modèles à poids ouverts auto-hébergés.
    ChatCompletions,
}

/// Authentification auprès du fournisseur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authentification {
    /// Jeton porteur : la clé est lue de `SIGMA_IA_CLE_<NOM>`.
    Porteur,
    /// Aucune (admise seulement si toutes les régions du fournisseur sont en mode `instance`).
    Aucune,
}

/// Fournisseur tel que `api` l'emploie (la partie pure est dans [`PolitiqueInstance`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FournisseurTechnique {
    /// Protocole.
    pub protocole: Protocole,
    /// Nom logique du modèle (écrit dans `appel_ia`).
    pub modele: NomLogique,
    /// Identifiant du modèle chez le fournisseur (envoyé dans la requête).
    pub modele_distant: String,
    /// Authentification.
    pub authentification: Authentification,
    /// Tarif déclaré.
    pub tarif: Tarif,
    /// Référence du contrat (déclaration vérifiée par un humain avant la première pièce réelle).
    pub reference_contrat: String,
    /// Sous-traitants ultérieurs déclarés.
    pub sous_traitants: Vec<String>,
    /// Destination de chaque région.
    pub regions: BTreeMap<NomLogique, Terminaison>,
}

/// Attestation consignée par l'exploitant (la référence n'est lue que par un humain).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttestationDeclaree {
    /// Pays du dossier concerné.
    pub pays_dossier: CodePays,
    /// Fournisseur.
    pub fournisseur: NomLogique,
    /// Région.
    pub region: NomLogique,
    /// Référence libre (numéro de récépissé, de décision…).
    pub reference: String,
    /// Date de l'attestation.
    pub date: Date,
    /// Qui déclare.
    pub declarant: String,
}

/// Contenu validé du fichier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declarations {
    /// Politique d'instance (`activee` n'est posé que par la configuration).
    pub politique: PolitiqueInstance,
    /// Détails techniques des fournisseurs.
    pub fournisseurs: BTreeMap<NomLogique, FournisseurTechnique>,
    /// Attestations, avec leur référence.
    pub attestations: Vec<AttestationDeclaree>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Brut {
    #[serde(default)]
    fournisseur: Vec<FournisseurBrut>,
    #[serde(default)]
    autorisation: Vec<AutorisationBrute>,
    #[serde(default)]
    attestation: Vec<AttestationBrute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FournisseurBrut {
    nom: String,
    protocole: String,
    modele: String,
    modele_distant: String,
    authentification: Option<String>,
    etapes: Vec<String>,
    classes: Vec<String>,
    engagements: EngagementsBrut,
    tarif: TarifBrut,
    region: Vec<RegionBrute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EngagementsBrut {
    aucune_retention: bool,
    aucun_entrainement: bool,
    #[serde(default)]
    sous_traitants: Vec<String>,
    reference_contrat: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TarifBrut {
    entree_par_million: String,
    sortie_par_million: String,
    jetons_par_page_max: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionBrute {
    nom: String,
    pays: String,
    mode: String,
    hote: String,
    port: Option<u16>,
    chemin: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutorisationBrute {
    pays_dossier: String,
    fournisseur: String,
    region: String,
    etapes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttestationBrute {
    pays_dossier: String,
    fournisseur: String,
    region: String,
    reference: String,
    date: String,
    declarant: String,
}

fn invalide<T>(quoi: &'static str) -> Result<T, ErreurDeclarations> {
    Err(ErreurDeclarations::Invalide(quoi))
}

fn nom(texte: &str) -> Result<NomLogique, ErreurDeclarations> {
    NomLogique::new(texte).map_err(|_| ErreurDeclarations::Invalide("nom logique"))
}

fn pays(texte: &str) -> Result<CodePays, ErreurDeclarations> {
    CodePays::new(texte).map_err(|_| ErreurDeclarations::Invalide("code de pays"))
}

fn etape(texte: &str) -> Result<Etape, ErreurDeclarations> {
    [Etape::Classification, Etape::Extraction, Etape::Imputation]
        .into_iter()
        .find(|e| e.code() == texte)
        .ok_or(ErreurDeclarations::Invalide("étape"))
}

fn texte_borne(texte: &str, max: usize, quoi: &'static str) -> Result<String, ErreurDeclarations> {
    let t = texte.trim();
    if t.is_empty() || t.len() > max || t.chars().any(char::is_control) {
        return invalide(quoi);
    }
    Ok(t.to_owned())
}

fn prix(texte: &str) -> Result<Decimal, ErreurDeclarations> {
    let d = Decimal::from_str(texte.trim()).map_err(|_| ErreurDeclarations::Invalide("prix"))?;
    if d.is_sign_negative() || d.scale() > 8 {
        return invalide("prix");
    }
    Ok(d)
}

impl Declarations {
    /// Lit et valide le texte du fichier.
    ///
    /// # Errors
    /// [`ErreurDeclarations`].
    pub fn depuis_texte(texte: &str) -> Result<Self, ErreurDeclarations> {
        if texte.len() > TAILLE_MAX {
            return Err(ErreurDeclarations::Syntaxe);
        }
        let brut: Brut = toml::from_str(texte).map_err(|_| ErreurDeclarations::Syntaxe)?;
        let mut politique = PolitiqueInstance::default();
        let mut fournisseurs = BTreeMap::new();
        for f in brut.fournisseur {
            let (declare, technique) = fournisseur(f)?;
            if fournisseurs
                .insert(declare.nom.clone(), technique)
                .is_some()
            {
                return invalide("fournisseur en double");
            }
            politique.fournisseurs.push(declare);
        }
        for a in brut.autorisation {
            politique.autorisations.push(AutorisationPays {
                pays_dossier: pays(&a.pays_dossier)?,
                fournisseur: nom(&a.fournisseur)?,
                region: nom(&a.region)?,
                etapes: a
                    .etapes
                    .iter()
                    .map(|e| etape(e))
                    .collect::<Result<_, _>>()?,
            });
        }
        let mut attestations = Vec::new();
        for t in brut.attestation {
            let a = AttestationDeclaree {
                pays_dossier: pays(&t.pays_dossier)?,
                fournisseur: nom(&t.fournisseur)?,
                region: nom(&t.region)?,
                reference: texte_borne(&t.reference, 200, "référence d'attestation")?,
                date: date_iso(&t.date)?,
                declarant: texte_borne(&t.declarant, 100, "déclarant")?,
            };
            politique.attestations.push(Attestation {
                pays_dossier: a.pays_dossier.clone(),
                fournisseur: a.fournisseur.clone(),
                region: a.region.clone(),
            });
            attestations.push(a);
        }
        politique
            .controler()
            .map_err(|_| ErreurDeclarations::Invalide("politique incohérente"))?;
        Ok(Self {
            politique,
            fournisseurs,
            attestations,
        })
    }
}

fn date_iso(texte: &str) -> Result<Date, ErreurDeclarations> {
    let mal = || ErreurDeclarations::Invalide("date");
    let mut parties = texte.split('-');
    let (Some(a), Some(m), Some(j), None) = (
        parties.next(),
        parties.next(),
        parties.next(),
        parties.next(),
    ) else {
        return Err(mal());
    };
    if a.len() != 4 || m.len() != 2 || j.len() != 2 {
        return Err(mal());
    }
    let annee = a.parse::<i32>().map_err(|_| mal())?;
    let mois = m
        .parse::<u8>()
        .ok()
        .and_then(|m| time::Month::try_from(m).ok())
        .ok_or_else(mal)?;
    let jour = j.parse::<u8>().map_err(|_| mal())?;
    Date::from_calendar_date(annee, mois, jour).map_err(|_| mal())
}

fn fournisseur(
    f: FournisseurBrut,
) -> Result<(FournisseurDeclare, FournisseurTechnique), ErreurDeclarations> {
    let nom_f = nom(&f.nom)?;
    let protocole = match f.protocole.as_str() {
        "chat_completions" => Protocole::ChatCompletions,
        _ => return invalide("protocole"),
    };
    let authentification = match f.authentification.as_deref() {
        None | Some("porteur") => Authentification::Porteur,
        Some("aucune") => Authentification::Aucune,
        Some(_) => return invalide("authentification"),
    };
    let modele_distant = texte_borne(&f.modele_distant, 200, "identifiant de modèle")?;
    if f.etapes.is_empty() || f.classes.is_empty() || f.region.is_empty() {
        return invalide("fournisseur sans étape, classe ou région");
    }
    let etapes: BTreeSet<Etape> = f
        .etapes
        .iter()
        .map(|e| etape(e))
        .collect::<Result<_, _>>()?;
    let classes: BTreeSet<ClasseDonnees> = f
        .classes
        .iter()
        .map(|c| ClasseDonnees::depuis_code(c).ok_or(ErreurDeclarations::Invalide("classe")))
        .collect::<Result<_, _>>()?;
    if f.tarif.jetons_par_page_max == 0 {
        return invalide("jetons par page");
    }
    let tarif = Tarif {
        entree_par_million: prix(&f.tarif.entree_par_million)?,
        sortie_par_million: prix(&f.tarif.sortie_par_million)?,
        jetons_par_page_max: f.tarif.jetons_par_page_max,
    };
    let reference_contrat = texte_borne(
        &f.engagements.reference_contrat,
        200,
        "référence de contrat",
    )?;
    let mut sous_traitants = Vec::new();
    for s in &f.engagements.sous_traitants {
        sous_traitants.push(texte_borne(s, 100, "sous-traitant")?);
    }
    let mut regions = Vec::new();
    let mut destinations = BTreeMap::new();
    for r in f.region {
        let mode = match r.mode.as_str() {
            "instance" => ModeHebergement::Instance,
            "tiers" => ModeHebergement::Tiers,
            _ => return invalide("mode d'hébergement"),
        };
        let region = Region {
            nom: nom(&r.nom)?,
            pays: pays(&r.pays)?,
            mode,
        };
        let terminaison = Terminaison::new(
            &r.hote,
            r.port.unwrap_or(443),
            &r.chemin,
            mode == ModeHebergement::Instance,
        )
        .map_err(|_| ErreurDeclarations::Invalide("destination"))?;
        if destinations
            .insert(region.nom.clone(), terminaison)
            .is_some()
        {
            return invalide("région en double");
        }
        regions.push(region);
    }
    if authentification == Authentification::Aucune
        && regions.iter().any(|r| r.mode != ModeHebergement::Instance)
    {
        return invalide("authentification absente hors du mode instance");
    }
    Ok((
        FournisseurDeclare {
            nom: nom_f,
            regions,
            etapes,
            classes,
            engagements: Engagements {
                aucune_retention: f.engagements.aucune_retention,
                aucun_entrainement: f.engagements.aucun_entrainement,
            },
        },
        FournisseurTechnique {
            protocole,
            modele: nom(&f.modele)?,
            modele_distant,
            authentification,
            tarif,
            reference_contrat,
            sous_traitants,
            regions: destinations,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXEMPLE: &str = include_str!("../../ia-politique.toml.example");

    fn nom(t: &str) -> NomLogique {
        NomLogique::new(t).unwrap()
    }

    #[test]
    fn l_exemple_est_valide_et_complet() {
        let d = Declarations::depuis_texte(EXEMPLE).unwrap();
        assert!(
            !d.politique.activee,
            "l'activation vient de la configuration"
        );
        assert_eq!(d.politique.fournisseurs.len(), 1);
        assert_eq!(d.politique.autorisations.len(), 2);
        assert_eq!(d.attestations.len(), 1);
        let f = &d.fournisseurs[&nom("modele_ouvert")];
        assert_eq!(f.modele.as_str(), "modele_ouvert_v1");
        assert_eq!(f.regions[&nom("interne")].port(), 8443);
        assert!(f.regions[&nom("interne")].autorise_prive());
        assert_eq!(f.regions[&nom("etranger")].port(), 443);
        assert!(!f.regions[&nom("etranger")].autorise_prive());
        assert_eq!(f.tarif.jetons_par_page_max, 1600);
        assert!(d.politique.fournisseurs[0].engagements.aucune_retention);
    }

    #[test]
    fn un_fichier_vide_est_une_politique_vide() {
        let d = Declarations::depuis_texte("").unwrap();
        assert!(d.politique.fournisseurs.is_empty() && d.fournisseurs.is_empty());
    }

    fn refuse(modif: impl Fn(&str) -> String) {
        assert!(Declarations::depuis_texte(&modif(EXEMPLE)).is_err());
    }

    #[test]
    fn les_declarations_invalides_sont_refusees() {
        // Champ inconnu, protocole, authentification, mode, étape, classe, pays, nom.
        refuse(|t| t.replacen("[[fournisseur]]", "[[fournisseur]]\ninconnu = 1", 1));
        refuse(|t| t.replace("chat_completions", "autre"));
        refuse(|t| t.replace("\"porteur\"", "\"mystere\""));
        refuse(|t| t.replace("mode = \"instance\"", "mode = \"ailleurs\""));
        refuse(|t| t.replacen("\"classification\"", "\"magie\"", 1));
        refuse(|t| t.replacen("\"images_piece\"", "\"tout\"", 1));
        refuse(|t| t.replacen("pays = \"ZY\"", "pays = \"zy\"", 1));
        refuse(|t| t.replacen("nom = \"modele_ouvert\"", "nom = \"Modele Ouvert\"", 1));
        // Prix négatif, trop de décimales, jetons par page nuls.
        refuse(|t| t.replace("\"1.50\"", "\"-1\""));
        refuse(|t| t.replace("\"6.00\"", "\"0.000000001\""));
        refuse(|t| t.replace("jetons_par_page_max = 1600", "jetons_par_page_max = 0"));
        // Hôte avec schéma, chemin sans barre, port nul, référence vide, date invalide.
        refuse(|t| t.replace("api.fournisseur.example", "https://api.fournisseur.example"));
        refuse(|t| t.replacen("chemin = \"/v1/chat/completions\"", "chemin = \"v1\"", 1));
        refuse(|t| t.replace("port = 8443", "port = 0"));
        refuse(|t| t.replace("contrat-exemple-001", " "));
        refuse(|t| t.replace("2026-01-15", "2026-13-15"));
        // Autorisation qui désigne un fournisseur, une région ou une étape non déclarés.
        refuse(|t| {
            t.replacen(
                "fournisseur = \"modele_ouvert\"\nregion = \"interne\"",
                "fournisseur = \"fantome\"\nregion = \"interne\"",
                1,
            )
        });
        refuse(|t| {
            t.replacen(
                "region = \"interne\"\netapes",
                "region = \"fantome\"\netapes",
                1,
            )
        });
        // Doublon de fournisseur, de région.
        refuse(|t| {
            format!(
                "{t}\n{}",
                &t[t.find("[[fournisseur]]").unwrap()..t.find("# Triplets").unwrap()]
            )
        });
        refuse(|t| t.replacen("nom = \"etranger\"", "nom = \"interne\"", 1));
    }

    #[test]
    fn un_hote_local_n_est_admis_qu_en_mode_instance() {
        assert!(Terminaison::new("localhost", 443, "/x", false).is_err());
        assert!(Terminaison::new("localhost", 443, "/x", true).is_ok());
        assert!(Terminaison::new("a.localhost", 443, "/x", false).is_err());
        // Authentification absente refusée hors du mode instance.
        refuse(|t| t.replace("\"porteur\"", "\"aucune\""));
        let ok = EXEMPLE.replace("\"porteur\"", "\"aucune\"").replacen(
            "mode = \"tiers\"",
            "mode = \"instance\"",
            1,
        );
        assert!(Declarations::depuis_texte(&ok).is_ok());
    }

    #[test]
    fn un_fichier_trop_grand_est_refuse() {
        let enorme = "#".repeat(TAILLE_MAX + 1);
        assert_eq!(
            Declarations::depuis_texte(&enorme),
            Err(ErreurDeclarations::Syntaxe)
        );
    }
}
