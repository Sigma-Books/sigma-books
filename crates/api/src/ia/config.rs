//! Configuration du fournisseur sortant (réglages d'instance, jamais propres à un pays).
//!
//! L'IA est **désactivée par défaut** (ADR 0036 point 2, B'9) : sans `SIGMA_IA_ACTIVEE=1`,
//! `configurer` rend `None` et rien n'est lu, aucun appel sortant n'existe. Activée, **les bornes
//! sont obligatoires et sans valeur par défaut** (délai, jetons de sortie, taille de réponse,
//! devise, fuseau) : « aucun chiffre n'est fixé » (ADR 0039 point 4, B3). **Les plafonds** de coût
//! sont obligatoires pour qu'un appel ait lieu : aucun plafond configuré ne fait **échouer le
//! démarrage**, il **refuse tout appel** (`plafond_non_configure`) ; un plafond configuré à moitié
//! refuse la configuration. Aucun message d'erreur ne recopie une valeur.
//!
//! | Variable | Obligatoire | Contenu |
//! |---|---|---|
//! | `SIGMA_IA_ACTIVEE` | non | `1` : lit le reste ; absente ou `0` : IA désactivée |
//! | `SIGMA_IA_POLITIQUE` | oui | Chemin **absolu** du fichier de déclarations ([`super::declarations`]) |
//! | `SIGMA_IA_CLE_<NOM>` | selon le fournisseur | Clé d'API du fournisseur logique `<nom>` en majuscules ; secret d'exécution, rotation ≤ 90 jours (F5.4) |
//! | `SIGMA_IA_DELAI_SECONDES` | oui | Délai total d'un appel (1 à 600) |
//! | `SIGMA_IA_JETONS_SORTIE_MAX` | oui | Jetons de sortie maximaux d'un appel (1 à 100 000) |
//! | `SIGMA_IA_REPONSE_MAX_OCTETS` | oui | Taille maximale de la réponse (1 024 à 16 777 216) |
//! | `SIGMA_IA_DEVISE` | oui | Devise des coûts de l'instance (trois lettres majuscules) |
//! | `SIGMA_IA_FUSEAU` | oui | Fuseau (IANA) qui délimite le mois civil des plafonds |
//! | `SIGMA_IA_PLAFOND_PIECE_PAGES`, `_PIECE_APPELS`, `_PIECE_COUT` | ensemble | Plafonds par pièce |
//! | `SIGMA_IA_PLAFOND_CABINET_MOIS_COUT`, `_CABINET_MOIS_PIECES` | ensemble | Plafonds mensuels par cabinet |
//! | `SIGMA_IA_PLAFOND_DOSSIER_MOIS_COUT`, `_DOSSIER_MOIS_PIECES` | ensemble | Plafonds mensuels par dossier |
//! | `SIGMA_IA_TENTATIVES_MAX` | non | Essais d'un appel en cas d'erreur de transport : 2 par défaut (1 à 5) ; chaque essai est un appel compté |
//! | `SIGMA_IA_ATTENTE_REPRISE_SECONDES` | non | Attente entre deux essais : 1 par défaut (0 à 60) |

use std::collections::BTreeMap;
use std::str::FromStr;
use std::time::Duration;

use ia::plafonds::{ECHELLE_COUT, Plafonds, PlafondsMois, PlafondsPiece};
use ia::{BornesRequete, NomLogique, PolitiqueInstance};
use rust_decimal::Decimal;

use super::declarations::{
    AttestationDeclaree, Authentification, Declarations, FournisseurTechnique, TAILLE_MAX,
};
use super::http::Secret;
use crate::serveur::config::{Environnement, ErreurConfiguration};

/// Fournisseur prêt à servir : déclaration et clé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FournisseurConfigure {
    /// Déclaration technique (destinations, tarif, modèle).
    pub technique: FournisseurTechnique,
    /// Clé d'API (absente si l'authentification est `aucune`).
    pub cle: Option<Secret>,
}

/// Configuration de l'IA activée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationIa {
    /// Politique de localisation de l'instance (`activee` vrai : premier interrupteur).
    pub politique: PolitiqueInstance,
    /// Fournisseurs déclarés.
    pub fournisseurs: BTreeMap<NomLogique, FournisseurConfigure>,
    /// Attestations de formalités, avec leur référence (affichage à l'administrateur).
    pub attestations: Vec<AttestationDeclaree>,
    /// Plafonds ; `None` : tout appel est refusé (`plafond_non_configure`).
    pub plafonds: Option<Plafonds>,
    /// Devise des coûts.
    pub devise: String,
    /// Fuseau qui délimite le mois civil.
    pub fuseau: String,
    /// Jetons de sortie maximaux.
    pub jetons_sortie_max: u32,
    /// Délai total d'un appel.
    pub delai: Duration,
    /// Taille maximale de la réponse.
    pub reponse_max: usize,
    /// Essais d'un appel (erreur de transport).
    pub tentatives_max: u32,
    /// Attente entre deux essais.
    pub attente_reprise: Duration,
}

impl ConfigurationIa {
    /// Bornes d'une requête : les pages viennent du plafond par pièce (1 si aucun plafond : aucun
    /// appel n'a lieu).
    #[must_use]
    pub fn bornes(&self) -> BornesRequete {
        BornesRequete {
            jetons_sortie_max: self.jetons_sortie_max,
            delai_max: self.delai,
            octets_reponse_max: self.reponse_max,
            pages_max: self
                .plafonds
                .map_or(1, |p| usize::try_from(p.piece.pages_max).unwrap_or(1)),
        }
    }
}

fn entier(
    env: &Environnement<'_>,
    nom: &'static str,
    min: u64,
    max: u64,
) -> Result<Option<u64>, ErreurConfiguration> {
    env.facultative(nom)
        .map(|v| {
            let v = v.trim();
            if v.is_empty() || !v.bytes().all(|o| o.is_ascii_digit()) {
                return Err(ErreurConfiguration::Invalide(nom));
            }
            v.parse::<u64>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or(ErreurConfiguration::Invalide(nom))
        })
        .transpose()
}

fn obligatoire(
    env: &Environnement<'_>,
    nom: &'static str,
    min: u64,
    max: u64,
) -> Result<u64, ErreurConfiguration> {
    entier(env, nom, min, max)?.ok_or(ErreurConfiguration::Manquante(nom))
}

fn cout(
    env: &Environnement<'_>,
    nom: &'static str,
) -> Result<Option<Decimal>, ErreurConfiguration> {
    env.facultative(nom)
        .map(|v| {
            Decimal::from_str(v.trim())
                .ok()
                .filter(|d| d.is_sign_positive() && !d.is_zero() && d.scale() <= ECHELLE_COUT)
                .ok_or(ErreurConfiguration::Invalide(nom))
        })
        .transpose()
}

fn u32_de(n: u64, nom: &'static str) -> Result<u32, ErreurConfiguration> {
    u32::try_from(n).map_err(|_| ErreurConfiguration::Invalide(nom))
}

/// Plafonds : aucun configuré → `None` ; tous → `Some` ; à moitié → refus.
fn plafonds(env: &Environnement<'_>) -> Result<Option<Plafonds>, ErreurConfiguration> {
    const PAGES: &str = "SIGMA_IA_PLAFOND_PIECE_PAGES";
    const APPELS: &str = "SIGMA_IA_PLAFOND_PIECE_APPELS";
    const COUT_P: &str = "SIGMA_IA_PLAFOND_PIECE_COUT";
    const COUT_C: &str = "SIGMA_IA_PLAFOND_CABINET_MOIS_COUT";
    const PIECES_C: &str = "SIGMA_IA_PLAFOND_CABINET_MOIS_PIECES";
    const COUT_D: &str = "SIGMA_IA_PLAFOND_DOSSIER_MOIS_COUT";
    const PIECES_D: &str = "SIGMA_IA_PLAFOND_DOSSIER_MOIS_PIECES";
    let pages = entier(env, PAGES, 1, 10_000)?;
    let appels = entier(env, APPELS, 1, 100)?;
    let cout_piece = cout(env, COUT_P)?;
    let cout_cabinet = cout(env, COUT_C)?;
    let pieces_cabinet = entier(env, PIECES_C, 1, 10_000_000)?;
    let cout_dossier = cout(env, COUT_D)?;
    let pieces_dossier = entier(env, PIECES_D, 1, 10_000_000)?;
    if pages.is_none()
        && appels.is_none()
        && cout_piece.is_none()
        && cout_cabinet.is_none()
        && pieces_cabinet.is_none()
        && cout_dossier.is_none()
        && pieces_dossier.is_none()
    {
        return Ok(None);
    }
    let manque = |nom| ErreurConfiguration::Manquante(nom);
    Ok(Some(Plafonds {
        piece: PlafondsPiece {
            pages_max: u32_de(pages.ok_or(manque(PAGES))?, PAGES)?,
            appels_max: u32_de(appels.ok_or(manque(APPELS))?, APPELS)?,
            cout_max: cout_piece.ok_or(manque(COUT_P))?,
        },
        cabinet: PlafondsMois {
            cout_max: cout_cabinet.ok_or(manque(COUT_C))?,
            pieces_max: u32_de(pieces_cabinet.ok_or(manque(PIECES_C))?, PIECES_C)?,
        },
        dossier: PlafondsMois {
            cout_max: cout_dossier.ok_or(manque(COUT_D))?,
            pieces_max: u32_de(pieces_dossier.ok_or(manque(PIECES_D))?, PIECES_D)?,
        },
    }))
}

/// Fuseau IANA : forme seule (PostgreSQL le valide à l'usage, et refuse un fuseau inconnu).
fn fuseau_valide(t: &str) -> bool {
    t.len() <= 64
        && t.contains('/')
        && t.split('/').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'_' | b'+' | b'-'))
        })
}

/// Lit la configuration ; `None` si l'IA n'est pas activée au niveau de l'instance.
///
/// # Errors
/// [`ErreurConfiguration`] : variable obligatoire manquante ou invalide, fichier de déclarations
/// illisible ou invalide, clé d'API manquante pour un fournisseur qui en exige une.
pub fn configurer(env: &Environnement<'_>) -> Result<Option<ConfigurationIa>, ErreurConfiguration> {
    match env
        .facultative("SIGMA_IA_ACTIVEE")
        .as_deref()
        .map(str::trim)
    {
        None | Some("0") => return Ok(None),
        Some("1") => {}
        Some(_) => return Err(ErreurConfiguration::Invalide("SIGMA_IA_ACTIVEE")),
    }
    let chemin = std::path::PathBuf::from(env.obligatoire("SIGMA_IA_POLITIQUE")?.trim());
    if !chemin.is_absolute() {
        return Err(ErreurConfiguration::Invalide("SIGMA_IA_POLITIQUE"));
    }
    let invalide = ErreurConfiguration::Invalide("SIGMA_IA_POLITIQUE");
    let taille = std::fs::metadata(&chemin).map_err(|_| invalide)?.len();
    if taille > TAILLE_MAX as u64 {
        return Err(invalide);
    }
    let texte = std::fs::read_to_string(&chemin).map_err(|_| invalide)?;
    let Declarations {
        mut politique,
        fournisseurs,
        attestations,
    } = Declarations::depuis_texte(&texte).map_err(|_| invalide)?;
    politique.activee = true;

    let mut configures = BTreeMap::new();
    for (nom, technique) in fournisseurs {
        let cle = match technique.authentification {
            Authentification::Aucune => None,
            Authentification::Porteur => {
                let variable = format!("SIGMA_IA_CLE_{}", nom.as_str().to_ascii_uppercase());
                Some(
                    env.facultative_nommee(&variable)
                        .and_then(|v| Secret::new(&v))
                        .ok_or(ErreurConfiguration::Manquante("SIGMA_IA_CLE_<NOM>"))?,
                )
            }
        };
        configures.insert(nom, FournisseurConfigure { technique, cle });
    }

    let devise = env.obligatoire("SIGMA_IA_DEVISE")?.trim().to_owned();
    if devise.len() != 3 || !devise.bytes().all(|o| o.is_ascii_uppercase()) {
        return Err(ErreurConfiguration::Invalide("SIGMA_IA_DEVISE"));
    }
    let fuseau = env.obligatoire("SIGMA_IA_FUSEAU")?.trim().to_owned();
    if !fuseau_valide(&fuseau) {
        return Err(ErreurConfiguration::Invalide("SIGMA_IA_FUSEAU"));
    }
    let delai = obligatoire(env, "SIGMA_IA_DELAI_SECONDES", 1, 600)?;
    let jetons = obligatoire(env, "SIGMA_IA_JETONS_SORTIE_MAX", 1, 100_000)?;
    let reponse = obligatoire(env, "SIGMA_IA_REPONSE_MAX_OCTETS", 1024, 16 * 1024 * 1024)?;
    let tentatives = entier(env, "SIGMA_IA_TENTATIVES_MAX", 1, 5)?.unwrap_or(2);
    let attente = entier(env, "SIGMA_IA_ATTENTE_REPRISE_SECONDES", 0, 60)?.unwrap_or(1);
    Ok(Some(ConfigurationIa {
        politique,
        fournisseurs: configures,
        attestations,
        plafonds: plafonds(env)?,
        devise,
        fuseau,
        jetons_sortie_max: u32_de(jetons, "SIGMA_IA_JETONS_SORTIE_MAX")?,
        delai: Duration::from_secs(delai),
        reponse_max: usize::try_from(reponse)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_IA_REPONSE_MAX_OCTETS"))?,
        tentatives_max: u32_de(tentatives, "SIGMA_IA_TENTATIVES_MAX")?,
        attente_reprise: Duration::from_secs(attente),
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const EXEMPLE: &str = include_str!("../../ia-politique.toml.example");

    fn fichier() -> String {
        static CHEMIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        CHEMIN
            .get_or_init(|| {
                let repertoire =
                    std::env::temp_dir().join(format!("sigma-ia-config-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&repertoire).unwrap();
                let chemin = repertoire.join("politique.toml");
                std::fs::write(&chemin, EXEMPLE).unwrap();
                chemin.display().to_string()
            })
            .clone()
    }

    fn base() -> Vec<(&'static str, String)> {
        vec![
            ("SIGMA_IA_ACTIVEE", "1".to_owned()),
            ("SIGMA_IA_POLITIQUE", fichier()),
            (
                "SIGMA_IA_CLE_MODELE_OUVERT",
                "cle-factice-de-test".to_owned(),
            ),
            ("SIGMA_IA_DELAI_SECONDES", "30".to_owned()),
            ("SIGMA_IA_JETONS_SORTIE_MAX", "2000".to_owned()),
            ("SIGMA_IA_REPONSE_MAX_OCTETS", "65536".to_owned()),
            ("SIGMA_IA_DEVISE", "ZZD".to_owned()),
            ("SIGMA_IA_FUSEAU", "Etc/UTC".to_owned()),
        ]
    }

    fn plafonds_complets() -> Vec<(&'static str, String)> {
        [
            ("SIGMA_IA_PLAFOND_PIECE_PAGES", "5"),
            ("SIGMA_IA_PLAFOND_PIECE_APPELS", "4"),
            ("SIGMA_IA_PLAFOND_PIECE_COUT", "0.5"),
            ("SIGMA_IA_PLAFOND_CABINET_MOIS_COUT", "100"),
            ("SIGMA_IA_PLAFOND_CABINET_MOIS_PIECES", "1000"),
            ("SIGMA_IA_PLAFOND_DOSSIER_MOIS_COUT", "20"),
            ("SIGMA_IA_PLAFOND_DOSSIER_MOIS_PIECES", "200"),
        ]
        .map(|(k, v)| (k, v.to_owned()))
        .to_vec()
    }

    fn lire(
        paires: &[(&'static str, String)],
    ) -> Result<Option<ConfigurationIa>, ErreurConfiguration> {
        let table: HashMap<String, String> = paires
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        let f = move |nom: &str| table.get(nom).cloned();
        configurer(&Environnement::new(&f))
    }

    fn sans(mut v: Vec<(&'static str, String)>, nom: &str) -> Vec<(&'static str, String)> {
        v.retain(|(k, _)| *k != nom);
        v
    }

    #[test]
    fn desactivee_par_defaut_sans_rien_lire() {
        assert_eq!(lire(&[]).unwrap(), None);
        assert_eq!(lire(&[("SIGMA_IA_ACTIVEE", "0".into())]).unwrap(), None);
        // Même un fichier absent ou des variables invalides ne gênent pas une IA désactivée.
        assert_eq!(
            lire(&[("SIGMA_IA_POLITIQUE", "/introuvable".into())]).unwrap(),
            None
        );
        assert_eq!(
            lire(&[("SIGMA_IA_ACTIVEE", "oui".into())]),
            Err(ErreurConfiguration::Invalide("SIGMA_IA_ACTIVEE"))
        );
    }

    #[test]
    fn active_sans_plafond_refuse_tout_appel_mais_demarre() {
        let c = lire(&base()).unwrap().unwrap();
        assert!(c.politique.activee);
        assert_eq!(c.plafonds, None);
        assert_eq!(
            (c.tentatives_max, c.attente_reprise),
            (2, Duration::from_secs(1))
        );
        assert_eq!(c.bornes().pages_max, 1);
        assert_eq!(c.delai, Duration::from_secs(30));
        assert!(c.fournisseurs.values().all(|f| f.cle.is_some()));
        // La clé n'apparaît dans aucun affichage de la configuration.
        assert!(!format!("{c:?}").contains("cle-factice-de-test"));
    }

    #[test]
    fn plafonds_tous_ou_aucun() {
        let mut v = base();
        v.extend(plafonds_complets());
        let c = lire(&v).unwrap().unwrap();
        let p = c.plafonds.unwrap();
        assert_eq!((p.piece.pages_max, p.piece.appels_max), (5, 4));
        assert_eq!(p.cabinet.pieces_max, 1000);
        assert_eq!(c.bornes().pages_max, 5);
        for (nom, _) in plafonds_complets() {
            let r = lire(&sans(v.clone(), nom));
            assert_eq!(r, Err(ErreurConfiguration::Manquante(nom)), "{nom}");
        }
    }

    #[test]
    fn les_valeurs_invalides_sont_refusees_sans_etre_recopiees() {
        for (nom, valeur) in [
            ("SIGMA_IA_DELAI_SECONDES", "0"),
            ("SIGMA_IA_DELAI_SECONDES", "601"),
            ("SIGMA_IA_DELAI_SECONDES", "-1"),
            ("SIGMA_IA_JETONS_SORTIE_MAX", "x"),
            ("SIGMA_IA_REPONSE_MAX_OCTETS", "10"),
            ("SIGMA_IA_DEVISE", "zzd"),
            ("SIGMA_IA_DEVISE", "ZZ"),
            ("SIGMA_IA_FUSEAU", "UTC"),
            ("SIGMA_IA_FUSEAU", "Etc/../UTC"),
            ("SIGMA_IA_TENTATIVES_MAX", "6"),
            ("SIGMA_IA_POLITIQUE", "relatif.toml"),
            ("SIGMA_IA_POLITIQUE", "/introuvable.toml"),
        ] {
            let mut v = sans(base(), nom);
            v.push((nom, valeur.to_owned()));
            assert!(lire(&v).is_err(), "{nom}={valeur}");
        }
        for (nom, valeur) in [
            ("SIGMA_IA_PLAFOND_PIECE_COUT", "0"),
            ("SIGMA_IA_PLAFOND_PIECE_COUT", "1.000000001"),
            ("SIGMA_IA_PLAFOND_PIECE_COUT", "-3"),
            ("SIGMA_IA_PLAFOND_PIECE_PAGES", "0"),
            ("SIGMA_IA_PLAFOND_CABINET_MOIS_PIECES", "x"),
        ] {
            let mut v = base();
            v.extend(plafonds_complets());
            v = sans(v, nom);
            v.push((nom, valeur.to_owned()));
            assert_eq!(
                lire(&v),
                Err(ErreurConfiguration::Invalide(nom)),
                "{nom}={valeur}"
            );
        }
    }

    #[test]
    fn obligatoires_et_cle_d_api() {
        for nom in [
            "SIGMA_IA_POLITIQUE",
            "SIGMA_IA_DELAI_SECONDES",
            "SIGMA_IA_JETONS_SORTIE_MAX",
            "SIGMA_IA_REPONSE_MAX_OCTETS",
            "SIGMA_IA_DEVISE",
            "SIGMA_IA_FUSEAU",
        ] {
            assert!(lire(&sans(base(), nom)).is_err(), "{nom}");
        }
        // Un fournisseur à jeton porteur sans clé refuse la configuration.
        assert!(lire(&sans(base(), "SIGMA_IA_CLE_MODELE_OUVERT")).is_err());
    }
}
