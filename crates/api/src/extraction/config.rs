//! Configuration du pipeline d'extraction (réglages d'instance, jamais propres à un pays).
//!
//! Le pipeline tourne **seulement si** l'IA est activée au niveau de l'instance
//! (`SIGMA_IA_ACTIVEE=1`, [`crate::ia::config`]) **et** que `SIGMA_URL_BASE_IA` (URL du rôle
//! `sigma_ia`, ADR 0037 point 2) est fournie : sans elle, l'IA reste inactive et aucune tâche
//! d'étape n'est planifiée. Activé, **les bornes de validation de la sortie du modèle sont
//! obligatoires et sans valeur par défaut** (ADR 0038 point 2 : « reçues de l'appelant ») ; une
//! variable manquante ou hors plage refuse la configuration. Aucun message ne recopie une valeur.
//!
//! | Variable | Obligatoire | Contenu |
//! |---|---|---|
//! | `SIGMA_URL_BASE_IA` | non (sans elle : pipeline inactif) | URL PostgreSQL du rôle `sigma_ia` |
//! | `SIGMA_IA_SORTIE_TAILLE_MAX_OCTETS` | oui | Taille maximale d'une sortie du modèle (1 à 8 388 608) |
//! | `SIGMA_IA_SORTIE_PROFONDEUR_MAX` | oui | Profondeur JSON maximale (1 à 64) |
//! | `SIGMA_IA_SORTIE_LIGNES_MAX`, `_MOUVEMENTS_MAX`, `_LIGNES_TVA_MAX`, `_RETENUES_MAX`, `_COORDONNEES_MAX`, `_ALERTES_MAX` | oui | Bornes des listes (1 à 100 000) |
//! | `SIGMA_IA_SORTIE_TEXTE_MAX`, `_JUSTIFICATION_MAX` | oui | Longueur d'un texte court et de la justification, en caractères (1 à 10 000) |
//! | `SIGMA_EXTRACTION_PERIODE_SECONDES` | non | Délai entre deux passages : 5 par défaut (1 à 3 600) |
//! | `SIGMA_EXTRACTION_TENTATIVES_MAX` | non | Prises d'une même étape avant de l'abandonner : 5 par défaut (1 à 50) |
//! | `SIGMA_EXTRACTION_LOT` | non | Tâches prises par passage et par étape : 10 par défaut (1 à 1 000) |
//! | `SIGMA_EXTRACTION_RELANCE_SECONDES` | non | Attente avant de relancer la boucle après une panique : 5 par défaut (1 à 3 600) |
//! | `SIGMA_EXTRACTION_DELAI_PAGE_SECONDES` | non | Délai de lecture d'une page dans le compartiment des dérivés : 60 par défaut (1 à 3 600) |
//! | `SIGMA_EXTRACTION_BAIL_MARGE_SECONDES` | non | Marge du bail pour les écritures en base : 120 par défaut (10 à 3 600) |
//! | `SIGMA_QUALITE_IMAGE_RESOLUTION_BASSE`, `_RESOLUTION_SUFFISANTE` | non | Côté court des pages, en pixels : 500 et 1 000 par défaut |
//! | `SIGMA_QUALITE_IMAGE_NETTETE_BASSE`, `_NETTETE_SUFFISANTE` | non | Netteté (variance du laplacien) : 100 et 500 par défaut |
//! | `SIGMA_QUALITE_IMAGE_CONTRASTE_BAS`, `_CONTRASTE_SUFFISANT` | non | Contraste (0 à 255) : 40 et 100 par défaut |
//! | `SIGMA_QUALITE_IMAGE_ROGNAGE_SUFFISANT_MAX`, `_ROGNAGE_BAS_MIN` | non | Rognage, en pour-mille : 20 et 150 par défaut |
//!
//! Les seuils de qualité d'image (ADR 0039, amendement de la PR 4d-2) sont des **valeurs de départ
//! « choix Sigma »**, jamais propres à un pays ; l'ensemble est validé au chargement (paires
//! ordonnées, aucun seuil « suffisant » que satisfait une page vide) et une valeur invalide refuse
//! la configuration sans la recopier.
//!
//! Le bail d'une étape est la somme de ce qu'elle peut consommer : les essais de l'appel au modèle
//! (délai et attente de [`crate::ia::config`]), la lecture des pages et la marge.

use std::fmt;
use std::time::Duration;

use compta_core::SeuilsQualiteImage;
use ia::LimitesSortie;

use super::Reglages;
use crate::ia::config::ConfigurationIa;
use crate::serveur::config::{Environnement, ErreurConfiguration};

/// URL de la base du rôle `sigma_ia` : contient un mot de passe, jamais affichée.
#[derive(Clone, PartialEq, Eq)]
pub struct UrlBaseIa(String);

impl UrlBaseIa {
    /// L'URL, pour ouvrir le pool.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for UrlBaseIa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UrlBaseIa(..)")
    }
}

/// Configuration du pipeline activé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationExtraction {
    /// URL du rôle `sigma_ia`.
    pub url_base_ia: UrlBaseIa,
    /// Bornes de validation d'une sortie du modèle.
    pub limites: LimitesSortie,
    /// Réglages de la boucle.
    pub reglages: Reglages,
    /// Seuils de qualité d'image (réglages d'instance).
    pub seuils_qualite: SeuilsQualiteImage,
}

fn facultatif(
    env: &Environnement<'_>,
    nom: &'static str,
    min: u64,
    max: u64,
) -> Result<Option<u64>, ErreurConfiguration> {
    env.facultative(nom)
        .map(|texte| {
            texte
                .trim()
                .parse::<u64>()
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
    env.obligatoire(nom)?;
    facultatif(env, nom, min, max)?.ok_or(ErreurConfiguration::Manquante(nom))
}

fn taille(
    env: &Environnement<'_>,
    nom: &'static str,
    max: usize,
) -> Result<usize, ErreurConfiguration> {
    let plafond = u64::try_from(max).map_err(|_| ErreurConfiguration::Invalide(nom))?;
    usize::try_from(obligatoire(env, nom, 1, plafond)?)
        .map_err(|_| ErreurConfiguration::Invalide(nom))
}

/// Seuils de qualité d'image : valeurs de départ, remplacées par les variables présentes, puis
/// validés ensemble.
fn seuils_de_qualite(env: &Environnement<'_>) -> Result<SeuilsQualiteImage, ErreurConfiguration> {
    const INVALIDE: ErreurConfiguration = ErreurConfiguration::Invalide("SIGMA_QUALITE_IMAGE_*");
    let depart = SeuilsQualiteImage::DE_DEPART;
    let max_nettete = u64::from(compta_core::qualite_image::NETTETE_MAX);
    // Un réglage : sa variable, son plafond et sa valeur de départ.
    let lire = |nom: &'static str, plafond: u64, defaut: u64| -> Result<u64, ErreurConfiguration> {
        Ok(facultatif(env, nom, 0, plafond)?.unwrap_or(defaut))
    };
    let (r0, r1) = depart.resolution();
    let (n0, n1) = depart.nettete();
    let (c0, c1) = depart.contraste();
    let (g0, g1) = depart.rognage();
    SeuilsQualiteImage::nouveaux(
        u32::try_from(lire(
            "SIGMA_QUALITE_IMAGE_RESOLUTION_BASSE",
            100_000,
            r0.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u32::try_from(lire(
            "SIGMA_QUALITE_IMAGE_RESOLUTION_SUFFISANTE",
            100_000,
            r1.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u32::try_from(lire(
            "SIGMA_QUALITE_IMAGE_NETTETE_BASSE",
            max_nettete,
            n0.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u32::try_from(lire(
            "SIGMA_QUALITE_IMAGE_NETTETE_SUFFISANTE",
            max_nettete,
            n1.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u8::try_from(lire("SIGMA_QUALITE_IMAGE_CONTRASTE_BAS", 255, c0.into())?)
            .map_err(|_| INVALIDE)?,
        u8::try_from(lire(
            "SIGMA_QUALITE_IMAGE_CONTRASTE_SUFFISANT",
            255,
            c1.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u16::try_from(lire(
            "SIGMA_QUALITE_IMAGE_ROGNAGE_SUFFISANT_MAX",
            1_000,
            g0.into(),
        )?)
        .map_err(|_| INVALIDE)?,
        u16::try_from(lire(
            "SIGMA_QUALITE_IMAGE_ROGNAGE_BAS_MIN",
            1_000,
            g1.into(),
        )?)
        .map_err(|_| INVALIDE)?,
    )
    .map_err(|_| INVALIDE)
}

/// Lit la configuration. `Ok(None)` : IA désactivée au niveau de l'instance, ou pas d'URL du rôle
/// `sigma_ia` (pipeline inactif).
///
/// # Errors
/// [`ErreurConfiguration`] si une borne manque ou est hors plage alors que le pipeline est actif.
pub fn configurer(
    env: &Environnement<'_>,
    ia: Option<&ConfigurationIa>,
) -> Result<Option<ConfigurationExtraction>, ErreurConfiguration> {
    let Some(ia) = ia else {
        return Ok(None);
    };
    let Some(url) = env.facultative("SIGMA_URL_BASE_IA") else {
        return Ok(None);
    };
    let limites = LimitesSortie {
        taille_max_octets: taille(
            env,
            "SIGMA_IA_SORTIE_TAILLE_MAX_OCTETS",
            ia::limites::TAILLE_PLAFOND,
        )?,
        profondeur_max: taille(
            env,
            "SIGMA_IA_SORTIE_PROFONDEUR_MAX",
            ia::limites::PROFONDEUR_PLAFOND,
        )?,
        lignes_max: taille(
            env,
            "SIGMA_IA_SORTIE_LIGNES_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        mouvements_max: taille(
            env,
            "SIGMA_IA_SORTIE_MOUVEMENTS_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        lignes_tva_max: taille(
            env,
            "SIGMA_IA_SORTIE_LIGNES_TVA_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        retenues_max: taille(
            env,
            "SIGMA_IA_SORTIE_RETENUES_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        coordonnees_max: taille(
            env,
            "SIGMA_IA_SORTIE_COORDONNEES_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        alertes_max: taille(
            env,
            "SIGMA_IA_SORTIE_ALERTES_MAX",
            ia::limites::LISTE_PLAFOND,
        )?,
        texte_max: taille(env, "SIGMA_IA_SORTIE_TEXTE_MAX", ia::limites::TEXTE_PLAFOND)?,
        justification_max: taille(
            env,
            "SIGMA_IA_SORTIE_JUSTIFICATION_MAX",
            ia::limites::TEXTE_PLAFOND,
        )?,
    };
    limites
        .controler()
        .map_err(|_| ErreurConfiguration::Invalide("SIGMA_IA_SORTIE_*"))?;
    let periode = facultatif(env, "SIGMA_EXTRACTION_PERIODE_SECONDES", 1, 3600)?.unwrap_or(5);
    let tentatives = facultatif(env, "SIGMA_EXTRACTION_TENTATIVES_MAX", 1, 50)?.unwrap_or(5);
    let lot = facultatif(env, "SIGMA_EXTRACTION_LOT", 1, 1000)?.unwrap_or(10);
    let relance = facultatif(env, "SIGMA_EXTRACTION_RELANCE_SECONDES", 1, 3600)?.unwrap_or(5);
    let delai_page =
        facultatif(env, "SIGMA_EXTRACTION_DELAI_PAGE_SECONDES", 1, 3600)?.unwrap_or(60);
    let marge = facultatif(env, "SIGMA_EXTRACTION_BAIL_MARGE_SECONDES", 10, 3600)?.unwrap_or(120);
    let reglages = Reglages {
        periode: Duration::from_secs(periode),
        lot: i64::try_from(lot)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_EXTRACTION_LOT"))?,
        tentatives_max: i32::try_from(tentatives)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_EXTRACTION_TENTATIVES_MAX"))?,
        bail: bail(
            ia,
            Duration::from_secs(delai_page),
            Duration::from_secs(marge),
        )
        .ok_or(ErreurConfiguration::Invalide("SIGMA_EXTRACTION_*"))?,
        relance: Duration::from_secs(relance),
        delai_page: Duration::from_secs(delai_page),
    };
    let seuils_qualite = seuils_de_qualite(env)?;
    Ok(Some(ConfigurationExtraction {
        url_base_ia: UrlBaseIa(url.trim().to_owned()),
        limites,
        reglages,
        seuils_qualite,
    }))
}

/// Bail d'une étape : tous les essais de l'appel au modèle (délai et attente), la lecture des
/// pages (au plus `pages_max` du plafond par pièce, 1 à défaut de plafond) et la marge.
fn bail(ia: &ConfigurationIa, delai_page: Duration, marge: Duration) -> Option<time::Duration> {
    let pages = ia.plafonds.map_or(1, |p| p.piece.pages_max);
    let essais = ia.tentatives_max.max(1);
    let appel = (ia.delai.checked_add(ia.attente_reprise)?).checked_mul(essais)?;
    let lecture = delai_page.checked_mul(pages)?;
    let total = appel.checked_add(lecture)?.checked_add(marge)?;
    time::Duration::try_from(total).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::ia::declarations::Declarations;

    fn ia(delai: u64) -> ConfigurationIa {
        let d = Declarations::depuis_texte("").unwrap();
        ConfigurationIa {
            politique: d.politique,
            fournisseurs: std::collections::BTreeMap::new(),
            attestations: Vec::new(),
            plafonds: None,
            devise: "ZZD".to_owned(),
            fuseau: "Etc/UTC".to_owned(),
            jetons_sortie_max: 2_000,
            delai: Duration::from_secs(delai),
            reponse_max: 65_536,
            tentatives_max: 2,
            attente_reprise: Duration::from_secs(1),
        }
    }

    fn bornes() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "SIGMA_URL_BASE_IA",
                "postgres://sigma_ia:secret-factice@hote/base",
            ),
            ("SIGMA_IA_SORTIE_TAILLE_MAX_OCTETS", "65536"),
            ("SIGMA_IA_SORTIE_PROFONDEUR_MAX", "8"),
            ("SIGMA_IA_SORTIE_LIGNES_MAX", "20"),
            ("SIGMA_IA_SORTIE_MOUVEMENTS_MAX", "50"),
            ("SIGMA_IA_SORTIE_LIGNES_TVA_MAX", "5"),
            ("SIGMA_IA_SORTIE_RETENUES_MAX", "5"),
            ("SIGMA_IA_SORTIE_COORDONNEES_MAX", "3"),
            ("SIGMA_IA_SORTIE_ALERTES_MAX", "7"),
            ("SIGMA_IA_SORTIE_TEXTE_MAX", "80"),
            ("SIGMA_IA_SORTIE_JUSTIFICATION_MAX", "200"),
        ]
    }

    fn lire(
        variables: &[(&'static str, &'static str)],
        ia: Option<&ConfigurationIa>,
    ) -> Result<Option<ConfigurationExtraction>, ErreurConfiguration> {
        let table: HashMap<&str, &str> = variables.iter().copied().collect();
        let f = move |nom: &str| table.get(nom).map(|v| (*v).to_owned());
        configurer(&Environnement::new(&f), ia)
    }

    #[test]
    fn sans_ia_ou_sans_url_le_pipeline_est_inactif() {
        assert!(lire(&bornes(), None).unwrap().is_none());
        let sans_url: Vec<_> = bornes()
            .into_iter()
            .filter(|(n, _)| *n != "SIGMA_URL_BASE_IA")
            .collect();
        assert!(lire(&sans_url, Some(&ia(30))).unwrap().is_none());
    }

    #[test]
    fn actif_les_bornes_sont_obligatoires_et_bornees() {
        let c = lire(&bornes(), Some(&ia(30))).unwrap().unwrap();
        assert_eq!(c.limites.lignes_max, 20);
        assert_eq!(c.reglages.tentatives_max, 5);
        // Bail : (30 + 1) s × 2 essais + 60 s × 1 page (sans plafond) + 120 s de marge.
        assert_eq!(c.reglages.bail, time::Duration::seconds(62 + 60 + 120));
        for (nom, _) in bornes()
            .into_iter()
            .filter(|(n, _)| n.starts_with("SIGMA_IA_SORTIE_"))
        {
            let sans: Vec<_> = bornes().into_iter().filter(|(n, _)| *n != nom).collect();
            assert!(
                matches!(lire(&sans, Some(&ia(30))), Err(ErreurConfiguration::Manquante(n)) if n == nom),
                "{nom}"
            );
            let mut hors = bornes();
            hors.push((nom, "0"));
            // La dernière valeur d'une clé répétée l'emporte (table) : hors plage.
            let r = lire(&hors, Some(&ia(30)));
            assert!(matches!(r, Err(ErreurConfiguration::Invalide(_))), "{nom}");
        }
    }

    #[test]
    fn les_seuils_de_qualite_ont_des_valeurs_de_depart_et_se_surchargent() {
        let c = lire(&bornes(), Some(&ia(30))).unwrap().unwrap();
        assert_eq!(c.seuils_qualite, SeuilsQualiteImage::DE_DEPART);
        let mut v = bornes();
        v.push(("SIGMA_QUALITE_IMAGE_NETTETE_SUFFISANTE", "800"));
        let c = lire(&v, Some(&ia(30))).unwrap().unwrap();
        assert_eq!(c.seuils_qualite.nettete(), (100, 800));
        assert!(!c.seuils_qualite.plus_permissifs_que_de_depart());
        // Plus permissif que la valeur de départ, mais au-dessus du plancher : accepté, signalé.
        let mut v = bornes();
        v.push(("SIGMA_QUALITE_IMAGE_NETTETE_SUFFISANTE", "300"));
        let c = lire(&v, Some(&ia(30))).unwrap().unwrap();
        assert_eq!(c.seuils_qualite.nettete(), (100, 300));
        assert!(c.seuils_qualite.plus_permissifs_que_de_depart());
    }

    #[test]
    fn les_seuils_de_qualite_invalides_refusent_la_configuration() {
        for (nom, valeur) in [
            // Hors plage ou illisible.
            ("SIGMA_QUALITE_IMAGE_CONTRASTE_BAS", "256"),
            ("SIGMA_QUALITE_IMAGE_ROGNAGE_BAS_MIN", "1001"),
            ("SIGMA_QUALITE_IMAGE_NETTETE_BASSE", "-1"),
            ("SIGMA_QUALITE_IMAGE_RESOLUTION_BASSE", "abc"),
            // Incohérents : bas au-dessus de suffisant, ou suffisant satisfait par une page vide.
            ("SIGMA_QUALITE_IMAGE_NETTETE_BASSE", "501"),
            ("SIGMA_QUALITE_IMAGE_CONTRASTE_SUFFISANT", "0"),
            ("SIGMA_QUALITE_IMAGE_ROGNAGE_SUFFISANT_MAX", "151"),
            // Neutralisants : sous un plancher ou au-dessus d'un plafond (ADR 0039, PR 4d-2).
            ("SIGMA_QUALITE_IMAGE_NETTETE_SUFFISANTE", "1"),
            ("SIGMA_QUALITE_IMAGE_CONTRASTE_SUFFISANT", "1"),
            ("SIGMA_QUALITE_IMAGE_RESOLUTION_SUFFISANTE", "1"),
            ("SIGMA_QUALITE_IMAGE_ROGNAGE_BAS_MIN", "1000"),
        ] {
            let mut v = bornes();
            v.push((nom, valeur));
            let r = lire(&v, Some(&ia(30)));
            let Err(ErreurConfiguration::Invalide(n)) = r else {
                panic!("{nom}={valeur} accepté");
            };
            assert!(n.starts_with("SIGMA_QUALITE_IMAGE_"), "{n}");
        }
        // Sans le pipeline actif, rien n'est lu (inactif).
        let mut v = bornes();
        v.push(("SIGMA_QUALITE_IMAGE_CONTRASTE_BAS", "256"));
        assert!(lire(&v, None).unwrap().is_none());
    }

    #[test]
    fn l_url_du_role_n_apparait_dans_aucun_affichage() {
        let c = lire(&bornes(), Some(&ia(30))).unwrap().unwrap();
        assert!(!format!("{c:?}").contains("secret-factice"));
        assert_eq!(
            c.url_base_ia.as_str(),
            "postgres://sigma_ia:secret-factice@hote/base"
        );
    }

    #[test]
    fn les_reglages_facultatifs_sont_bornes() {
        let mut v = bornes();
        v.push(("SIGMA_EXTRACTION_LOT", "0"));
        assert!(matches!(
            lire(&v, Some(&ia(30))),
            Err(ErreurConfiguration::Invalide("SIGMA_EXTRACTION_LOT"))
        ));
        let mut v = bornes();
        v.push(("SIGMA_EXTRACTION_TENTATIVES_MAX", "3"));
        assert_eq!(
            lire(&v, Some(&ia(30)))
                .unwrap()
                .unwrap()
                .reglages
                .tentatives_max,
            3
        );
    }
}
