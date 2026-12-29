//! Configuration du pipeline d'analyse des pièces (réglages d'instance, jamais propres à un pays).
//!
//! Le pipeline est **optionnel** (ADR 0035 point 3, C13) : sans `SIGMA_ANALYSE_ACTIVE=1`, l'instance
//! dépose les pièces comme en L2 et ne lance aucun processus. Activé, **chaque borne du bac à sable
//! est obligatoire et sans valeur par défaut** : « aucun chiffre n'est fixé » par l'ADR 0035
//! point 7, les valeurs de départ se posent à la mesure (`.env.example` en donne des exemples à
//! mesurer, pas des recommandations). Une variable manquante ou hors plage refuse la configuration.
//!
//! | Variable | Obligatoire | Contenu |
//! |---|---|---|
//! | `SIGMA_ANALYSE_ACTIVE` | non | `1` : active le pipeline ; absente ou `0` : désactivé |
//! | `SIGMA_ANALYSE_BINAIRE` | oui | Chemin **absolu** du binaire `worker-documents` |
//! | `SIGMA_ANALYSE_PAGES_MAX` | oui | Pages maximales d'un document (1 à 10 000) |
//! | `SIGMA_ANALYSE_LARGEUR_MAX`, `SIGMA_ANALYSE_HAUTEUR_MAX` | oui | Dimensions maximales d'une image, en pixels (1 à 100 000) |
//! | `SIGMA_ANALYSE_PIXELS_MAX` | oui | Pixels maximaux d'une image (1 à 1 000 000 000) |
//! | `SIGMA_ANALYSE_TAILLE_SORTIE_MIO` | oui | Taille maximale du message du bac à sable, en Mio (1 à 256) |
//! | `SIGMA_ANALYSE_DELAI_SECONDES` | oui | Durée réelle maximale d'un traitement (1 à 600) |
//! | `SIGMA_ANALYSE_MEMOIRE_MIO` | oui | Mémoire (virtuelle) maximale du worker, en Mio (64 à 65 536) |
//! | `SIGMA_ANALYSE_RESOLUTION_DPI` | oui | Résolution de rasterisation des PDF (1 à 1 200) |
//! | `SIGMA_ANTIVIRUS_ADRESSE` | oui | Adresse `hôte:port` de `clamd` (composant séparé et confiné, [`super::clamav`]) |
//! | `SIGMA_ANTIVIRUS_DELAI_SECONDES` | oui | Délai d'un échange avec `clamd` (1 à 600) |
//! | `SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES` | oui | Âge maximal des signatures avant suspension des analyses (1 à 720) |
//! | `SIGMA_DERIVES_S3_COMPARTIMENT` | oui | Compartiment **sans verrou** des dérivés, distinct de celui des pièces ; mêmes point d'accès, région et style que les pièces |
//! | `SIGMA_DERIVES_S3_CLE`, `SIGMA_DERIVES_S3_SECRET` | non | Identifiants propres aux dérivés (les deux ou aucun) ; à défaut, ceux des pièces |
//! | `SIGMA_DERIVES_S3_LECTURE_CLE`, `SIGMA_DERIVES_S3_LECTURE_SECRET` | non | Identifiants **de lecture seule** (politique limitée à `*/derive/*`) du serveur HTTP qui sert les images à la visionneuse (les deux ou aucun) ; à défaut, ceux des dérivés : un déploiement de production pose ces deux variables |
//! | `SIGMA_DERIVES_PURGE_HEURES` | oui | Conservation des dérivés avant purge (1 à 8 760) |
//! | `SIGMA_ANALYSE_PERIODE_SECONDES` | non | Délai entre deux passages de la boucle : 5 par défaut (1 à 3 600) |
//! | `SIGMA_ANALYSE_TENTATIVES_MAX` | non | Prises d'une même analyse avant de la ranger ou de l'abandonner : 5 par défaut (1 à 50) |
//! | `SIGMA_ANALYSE_LOT` | non | Analyses prises par passage : 10 par défaut (1 à 1 000) |
//! | `SIGMA_ANALYSE_RELANCE_SECONDES` | non | Attente avant de relancer la boucle arrêtée par une panique : 5 par défaut (1 à 3 600) |
//! | `SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES` | non | Délai de chacun des deux appels hors du bac à sable (lecture de l'objet, antivirus) : 120 par défaut (1 à 3 600) |
//! | `SIGMA_ANALYSE_BAIL_MARGE_SECONDES` | non | Marge du bail pour les écritures en base : 120 par défaut (10 à 3 600) |
//!
//! La taille maximale du fichier est celle des pièces (`SIGMA_PIECES_TAILLE_MAX`). Le bail d'une
//! analyse est la somme des délais qu'elle peut consommer : durée maximale du bac à sable, deux
//! fois le délai externe (lecture de l'objet, antivirus) et la marge.

use std::path::PathBuf;
use std::time::Duration;

use worker_documents::Limites;

use super::Reglages;
use super::clamav::ReglagesClamav;
use crate::pieces::s3::ConfigurationS3;
use crate::serveur::config::{Environnement, ErreurConfiguration};
use rusty_s3::Credentials;

/// Configuration du pipeline activé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationAnalyse {
    /// Chemin absolu du binaire du worker.
    pub binaire: PathBuf,
    /// Bornes passées au worker.
    pub limites: Limites,
    /// Réglages du superviseur.
    pub reglages: Reglages,
    /// Client de `clamd`.
    pub antivirus: ReglagesClamav,
    /// Compartiment des dérivés.
    pub derives: ConfigurationS3,
    /// Même compartiment, lu par le serveur HTTP (visionneuse, L4 PR 16a-3) : identifiants de
    /// lecture seule si `SIGMA_DERIVES_S3_LECTURE_*` est posée.
    pub derives_lecture: ConfigurationS3,
    /// `SIGMA_DERIVES_S3_LECTURE_*` est posée : le serveur HTTP lit avec des identifiants distincts
    /// de ceux du superviseur. Faux : il reprend ceux des dérivés (écriture et suppression comprises).
    pub derives_lecture_dediee: bool,
}

/// Lit la configuration du pipeline ; `None` s'il n'est pas activé. `taille_fichier` : taille
/// maximale d'une pièce (réglage des pièces).
///
/// # Errors
/// [`ErreurConfiguration`] : variable obligatoire manquante ou valeur invalide (jamais citée).
pub fn configurer(
    env: &Environnement<'_>,
    taille_fichier: u64,
    pieces: &ConfigurationS3,
) -> Result<Option<ConfigurationAnalyse>, ErreurConfiguration> {
    match env
        .facultative("SIGMA_ANALYSE_ACTIVE")
        .as_deref()
        .map(str::trim)
    {
        None | Some("0") => return Ok(None),
        Some("1") => {}
        Some(_) => return Err(ErreurConfiguration::Invalide("SIGMA_ANALYSE_ACTIVE")),
    }
    let binaire = PathBuf::from(env.obligatoire("SIGMA_ANALYSE_BINAIRE")?.trim());
    if !binaire.is_absolute() {
        return Err(ErreurConfiguration::Invalide("SIGMA_ANALYSE_BINAIRE"));
    }
    let delai = obligatoire(env, "SIGMA_ANALYSE_DELAI_SECONDES", 1, 600)?;
    let limites = Limites {
        taille_fichier,
        pages: u32::try_from(obligatoire(env, "SIGMA_ANALYSE_PAGES_MAX", 1, 10_000)?)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_PAGES_MAX"))?,
        largeur: u32::try_from(obligatoire(env, "SIGMA_ANALYSE_LARGEUR_MAX", 1, 100_000)?)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_LARGEUR_MAX"))?,
        hauteur: u32::try_from(obligatoire(env, "SIGMA_ANALYSE_HAUTEUR_MAX", 1, 100_000)?)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_HAUTEUR_MAX"))?,
        pixels: obligatoire(env, "SIGMA_ANALYSE_PIXELS_MAX", 1, 1_000_000_000)?,
        taille_sortie: u32::try_from(
            obligatoire(env, "SIGMA_ANALYSE_TAILLE_SORTIE_MIO", 1, 256)? * 1024 * 1024,
        )
        .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_TAILLE_SORTIE_MIO"))?,
        delai_ms: u32::try_from(delai * 1000)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_DELAI_SECONDES"))?,
        memoire_octets: obligatoire(env, "SIGMA_ANALYSE_MEMOIRE_MIO", 64, 65_536)? * 1024 * 1024,
        resolution_dpi: u32::try_from(obligatoire(env, "SIGMA_ANALYSE_RESOLUTION_DPI", 1, 1200)?)
            .map_err(|_| {
            ErreurConfiguration::Invalide("SIGMA_ANALYSE_RESOLUTION_DPI")
        })?,
    };
    limites
        .valider()
        .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_*"))?;
    let adresse = env
        .obligatoire("SIGMA_ANTIVIRUS_ADRESSE")?
        .trim()
        .to_owned();
    let adresse_admise = adresse.rsplit_once(':').is_some_and(|(hote, port)| {
        !hote.is_empty()
            && port.parse::<u16>().is_ok_and(|p| p > 0)
            && hote
                .bytes()
                .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'.' | b'-' | b'[' | b']' | b':'))
    });
    if !adresse_admise {
        return Err(ErreurConfiguration::Invalide("SIGMA_ANTIVIRUS_ADRESSE"));
    }
    let delai_av = obligatoire(env, "SIGMA_ANTIVIRUS_DELAI_SECONDES", 1, 600)?;
    let age_max = obligatoire(env, "SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES", 1, 720)?;
    let purge = obligatoire(env, "SIGMA_DERIVES_PURGE_HEURES", 1, 8_760)?;
    let derives = derives_s3(env, pieces)?;
    let derives_lecture = derives_lecture_s3(env, &derives)?;
    let derives_lecture_dediee = env.facultative("SIGMA_DERIVES_S3_LECTURE_CLE").is_some();
    let periode = facultatif(env, "SIGMA_ANALYSE_PERIODE_SECONDES", 1, 3600)?.unwrap_or(5);
    let tentatives = facultatif(env, "SIGMA_ANALYSE_TENTATIVES_MAX", 1, 50)?.unwrap_or(5);
    let lot = facultatif(env, "SIGMA_ANALYSE_LOT", 1, 1000)?.unwrap_or(10);
    let relance = facultatif(env, "SIGMA_ANALYSE_RELANCE_SECONDES", 1, 3600)?.unwrap_or(5);
    let externe = facultatif(env, "SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES", 1, 3600)?.unwrap_or(120);
    let marge = facultatif(env, "SIGMA_ANALYSE_BAIL_MARGE_SECONDES", 10, 3600)?.unwrap_or(120);
    // Le délai externe borne l'appel entier à l'antivirus : il ne peut pas être plus court que le
    // délai du client (sinon l'appel serait coupé avant que le client ne conclue).
    if externe < delai_av {
        return Err(ErreurConfiguration::Invalide(
            "SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES",
        ));
    }
    let secondes = |n: u64, nom: &'static str| {
        i64::try_from(n).map_err(|_| ErreurConfiguration::Invalide(nom))
    };
    let reglages = Reglages {
        periode: Duration::from_secs(periode),
        lot: i64::try_from(lot).map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_LOT"))?,
        tentatives_max: i32::try_from(tentatives)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ANALYSE_TENTATIVES_MAX"))?,
        bail: time::Duration::seconds(
            secondes(delai, "SIGMA_ANALYSE_DELAI_SECONDES")?
                + 2 * secondes(externe, "SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES")?
                + secondes(marge, "SIGMA_ANALYSE_BAIL_MARGE_SECONDES")?,
        ),
        relance: Duration::from_secs(relance),
        delai_externe: Duration::from_secs(externe),
        conservation_derives: time::Duration::hours(i64::try_from(purge).unwrap_or(24)),
    };
    Ok(Some(ConfigurationAnalyse {
        binaire,
        limites,
        reglages,
        antivirus: ReglagesClamav {
            adresse,
            delai: Duration::from_secs(delai_av),
            age_max: time::Duration::hours(i64::try_from(age_max).unwrap_or(24)),
        },
        derives,
        derives_lecture,
        derives_lecture_dediee,
    }))
}

/// Compartiment des dérivés vu par le serveur HTTP : mêmes point d'accès, nom, région et style ;
/// identifiants de lecture seule facultatifs (par paire), sinon ceux des dérivés.
fn derives_lecture_s3(
    env: &Environnement<'_>,
    derives: &ConfigurationS3,
) -> Result<ConfigurationS3, ErreurConfiguration> {
    let identifiants = match (
        env.facultative("SIGMA_DERIVES_S3_LECTURE_CLE"),
        env.facultative("SIGMA_DERIVES_S3_LECTURE_SECRET"),
    ) {
        (Some(cle), Some(secret)) => Credentials::new(cle.trim(), secret.trim()),
        (None, None) => derives.identifiants.clone(),
        (Some(_), None) => {
            return Err(ErreurConfiguration::Manquante(
                "SIGMA_DERIVES_S3_LECTURE_SECRET",
            ));
        }
        (None, Some(_)) => {
            return Err(ErreurConfiguration::Manquante(
                "SIGMA_DERIVES_S3_LECTURE_CLE",
            ));
        }
    };
    Ok(ConfigurationS3 {
        identifiants,
        ..derives.clone()
    })
}

/// Compartiment des dérivés : celui de `SIGMA_DERIVES_S3_COMPARTIMENT` (distinct de celui des
/// pièces), avec le point d'accès, la région et le style des pièces ; identifiants propres
/// facultatifs (par paire), sinon ceux des pièces.
fn derives_s3(
    env: &Environnement<'_>,
    pieces: &ConfigurationS3,
) -> Result<ConfigurationS3, ErreurConfiguration> {
    let compartiment = env
        .obligatoire("SIGMA_DERIVES_S3_COMPARTIMENT")?
        .trim()
        .to_owned();
    let nom_admis = (3..=63).contains(&compartiment.len())
        && compartiment
            .bytes()
            .all(|o| o.is_ascii_lowercase() || o.is_ascii_digit() || o == b'.' || o == b'-');
    // Un seul compartiment pour les pièces (verrouillé) et les dérivés (purgés) est refusé.
    if !nom_admis || compartiment == pieces.compartiment {
        return Err(ErreurConfiguration::Invalide(
            "SIGMA_DERIVES_S3_COMPARTIMENT",
        ));
    }
    let identifiants = match (
        env.facultative("SIGMA_DERIVES_S3_CLE"),
        env.facultative("SIGMA_DERIVES_S3_SECRET"),
    ) {
        (Some(cle), Some(secret)) => Credentials::new(cle.trim(), secret.trim()),
        (None, None) => pieces.identifiants.clone(),
        (Some(_), None) => return Err(ErreurConfiguration::Manquante("SIGMA_DERIVES_S3_SECRET")),
        (None, Some(_)) => return Err(ErreurConfiguration::Manquante("SIGMA_DERIVES_S3_CLE")),
    };
    Ok(ConfigurationS3 {
        compartiment,
        identifiants,
        ..pieces.clone()
    })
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const COMPLETE: [(&str, &str); 15] = [
        ("SIGMA_ANALYSE_ACTIVE", "1"),
        ("SIGMA_ANALYSE_BINAIRE", "/opt/sigma/worker-documents"),
        ("SIGMA_ANALYSE_PAGES_MAX", "20"),
        ("SIGMA_ANALYSE_LARGEUR_MAX", "5000"),
        ("SIGMA_ANALYSE_HAUTEUR_MAX", "5000"),
        ("SIGMA_ANALYSE_PIXELS_MAX", "20000000"),
        ("SIGMA_ANALYSE_TAILLE_SORTIE_MIO", "64"),
        ("SIGMA_ANALYSE_DELAI_SECONDES", "60"),
        ("SIGMA_ANALYSE_MEMOIRE_MIO", "1024"),
        ("SIGMA_ANALYSE_RESOLUTION_DPI", "150"),
        ("SIGMA_ANTIVIRUS_ADRESSE", "127.0.0.1:3310"),
        ("SIGMA_ANTIVIRUS_DELAI_SECONDES", "30"),
        ("SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES", "48"),
        ("SIGMA_DERIVES_S3_COMPARTIMENT", "sigma-derives"),
        ("SIGMA_DERIVES_PURGE_HEURES", "72"),
    ];

    fn s3_pieces() -> ConfigurationS3 {
        ConfigurationS3 {
            point_acces: "http://127.0.0.1:9100".parse().unwrap(),
            compartiment: "sigma-pieces".to_owned(),
            region: "us-east-1".to_owned(),
            style_chemin: true,
            identifiants: Credentials::new("cle-pieces", "secret-pieces"),
        }
    }

    fn lire(paires: &[(&str, &str)]) -> Result<Option<ConfigurationAnalyse>, ErreurConfiguration> {
        let table: HashMap<String, String> = paires
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let f = move |nom: &str| table.get(nom).cloned();
        configurer(&Environnement::new(&f), 1_000_000, &s3_pieces())
    }

    #[test]
    fn desactive_par_defaut() {
        assert_eq!(lire(&[]), Ok(None));
        assert_eq!(lire(&[("SIGMA_ANALYSE_ACTIVE", "0")]), Ok(None));
        assert_eq!(
            lire(&[("SIGMA_ANALYSE_ACTIVE", "oui")]),
            Err(ErreurConfiguration::Invalide("SIGMA_ANALYSE_ACTIVE"))
        );
    }

    #[test]
    fn active_exige_chaque_borne_sans_valeur_par_defaut() {
        let c = lire(&COMPLETE).unwrap().unwrap();
        assert_eq!(c.limites.taille_fichier, 1_000_000);
        assert_eq!(c.limites.taille_sortie, 64 * 1024 * 1024);
        assert_eq!(c.limites.delai_ms, 60_000);
        assert_eq!(c.reglages.periode, Duration::from_secs(5));
        assert_eq!(c.reglages.bail, time::Duration::seconds(60 + 240 + 120));
        assert_eq!(c.reglages.lot, 10);
        assert_eq!(c.reglages.relance, Duration::from_secs(5));
        assert_eq!(c.reglages.delai_externe, Duration::from_secs(120));
        assert_eq!(c.reglages.conservation_derives, time::Duration::hours(72));
        assert_eq!(c.antivirus.adresse, "127.0.0.1:3310");
        assert_eq!(c.antivirus.age_max, time::Duration::hours(48));
        // Les dérivés : autre compartiment, mêmes point d'accès et identifiants que les pièces.
        assert_eq!(c.derives.compartiment, "sigma-derives");
        assert_eq!(c.derives.point_acces, s3_pieces().point_acces);
        assert!(!format!("{c:?}").contains("secret-pieces"));
        for i in 1..COMPLETE.len() {
            let mut paires = COMPLETE.to_vec();
            let (nom, _) = paires.remove(i);
            assert_eq!(lire(&paires), Err(ErreurConfiguration::Manquante(nom)));
        }
    }

    #[test]
    fn les_reglages_facultatifs_se_posent() {
        let mut paires = COMPLETE.to_vec();
        paires.extend([
            ("SIGMA_ANALYSE_LOT", "3"),
            ("SIGMA_ANALYSE_RELANCE_SECONDES", "7"),
            ("SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES", "30"),
            ("SIGMA_ANALYSE_BAIL_MARGE_SECONDES", "20"),
        ]);
        let c = lire(&paires).unwrap().unwrap();
        assert_eq!(c.reglages.lot, 3);
        assert_eq!(c.reglages.relance, Duration::from_secs(7));
        assert_eq!(c.reglages.delai_externe, Duration::from_secs(30));
        assert_eq!(c.reglages.bail, time::Duration::seconds(60 + 60 + 20));
    }

    #[test]
    fn valeurs_invalides_refusees_sans_etre_citees() {
        for (nom, valeur) in [
            ("SIGMA_ANALYSE_BINAIRE", "worker-documents"),
            ("SIGMA_ANALYSE_PAGES_MAX", "0"),
            ("SIGMA_ANALYSE_PAGES_MAX", "beaucoup"),
            ("SIGMA_ANALYSE_TAILLE_SORTIE_MIO", "257"),
            ("SIGMA_ANALYSE_DELAI_SECONDES", "601"),
            ("SIGMA_ANALYSE_MEMOIRE_MIO", "8"),
            ("SIGMA_ANALYSE_RESOLUTION_DPI", "1201"),
            ("SIGMA_ANALYSE_LOT", "0"),
            ("SIGMA_ANALYSE_RELANCE_SECONDES", "3601"),
            ("SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES", "0"),
            ("SIGMA_ANALYSE_BAIL_MARGE_SECONDES", "9"),
            ("SIGMA_ANTIVIRUS_ADRESSE", "clamd"),
            ("SIGMA_ANTIVIRUS_ADRESSE", "hote:0"),
            ("SIGMA_ANTIVIRUS_ADRESSE", "hote/chemin:3310"),
            ("SIGMA_ANTIVIRUS_DELAI_SECONDES", "0"),
            ("SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES", "721"),
            ("SIGMA_DERIVES_PURGE_HEURES", "0"),
            ("SIGMA_DERIVES_S3_COMPARTIMENT", "Majuscules"),
            // Le même compartiment que les pièces (verrouillé) est refusé.
            ("SIGMA_DERIVES_S3_COMPARTIMENT", "sigma-pieces"),
        ] {
            let mut paires = COMPLETE.to_vec();
            paires.retain(|(n, _)| *n != nom);
            paires.push((nom, valeur));
            let erreur = lire(&paires).unwrap_err();
            assert_eq!(erreur, ErreurConfiguration::Invalide(nom), "{nom}={valeur}");
            assert!(!erreur.to_string().contains(valeur));
        }
    }
}

#[cfg(test)]
mod tests_identifiants {
    use super::*;

    #[test]
    fn les_identifiants_des_derives_vont_par_paire() {
        let table = |extra: &[(&str, &str)]| {
            let mut t: std::collections::HashMap<String, String> = [
                ("SIGMA_ANALYSE_ACTIVE", "1"),
                ("SIGMA_ANALYSE_BINAIRE", "/opt/w"),
                ("SIGMA_ANALYSE_PAGES_MAX", "20"),
                ("SIGMA_ANALYSE_LARGEUR_MAX", "5000"),
                ("SIGMA_ANALYSE_HAUTEUR_MAX", "5000"),
                ("SIGMA_ANALYSE_PIXELS_MAX", "20000000"),
                ("SIGMA_ANALYSE_TAILLE_SORTIE_MIO", "64"),
                ("SIGMA_ANALYSE_DELAI_SECONDES", "60"),
                ("SIGMA_ANALYSE_MEMOIRE_MIO", "1024"),
                ("SIGMA_ANALYSE_RESOLUTION_DPI", "150"),
                ("SIGMA_ANTIVIRUS_ADRESSE", "127.0.0.1:3310"),
                ("SIGMA_ANTIVIRUS_DELAI_SECONDES", "30"),
                ("SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES", "48"),
                ("SIGMA_DERIVES_S3_COMPARTIMENT", "sigma-derives"),
                ("SIGMA_DERIVES_PURGE_HEURES", "72"),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
            t.extend(
                extra
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
            );
            t
        };
        let pieces = ConfigurationS3 {
            point_acces: "http://127.0.0.1:9100".parse().unwrap(),
            compartiment: "sigma-pieces".to_owned(),
            region: "us-east-1".to_owned(),
            style_chemin: true,
            identifiants: Credentials::new("cle-pieces", "secret-pieces"),
        };
        let lire = |extra: &[(&str, &str)]| {
            let t = table(extra);
            let f = move |n: &str| t.get(n).cloned();
            configurer(&Environnement::new(&f), 1_000, &pieces)
        };
        assert_eq!(
            lire(&[("SIGMA_DERIVES_S3_CLE", "x")]),
            Err(ErreurConfiguration::Manquante("SIGMA_DERIVES_S3_SECRET"))
        );
        assert_eq!(
            lire(&[("SIGMA_DERIVES_S3_SECRET", "x")]),
            Err(ErreurConfiguration::Manquante("SIGMA_DERIVES_S3_CLE"))
        );
        let c = lire(&[
            ("SIGMA_DERIVES_S3_CLE", "cle-d"),
            ("SIGMA_DERIVES_S3_SECRET", "sec-d"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(c.derives.identifiants.key(), "cle-d");
        // Sans identifiants de lecture : ceux des dérivés ; avec : ceux de lecture, jamais une moitié.
        assert_eq!(c.derives_lecture.identifiants.key(), "cle-d");
        assert!(!c.derives_lecture_dediee);
        assert_eq!(
            lire(&[("SIGMA_DERIVES_S3_LECTURE_CLE", "x")]),
            Err(ErreurConfiguration::Manquante(
                "SIGMA_DERIVES_S3_LECTURE_SECRET"
            ))
        );
        assert_eq!(
            lire(&[("SIGMA_DERIVES_S3_LECTURE_SECRET", "x")]),
            Err(ErreurConfiguration::Manquante(
                "SIGMA_DERIVES_S3_LECTURE_CLE"
            ))
        );
        let c = lire(&[
            ("SIGMA_DERIVES_S3_LECTURE_CLE", "cle-l"),
            ("SIGMA_DERIVES_S3_LECTURE_SECRET", "sec-l"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(c.derives_lecture.identifiants.key(), "cle-l");
        assert!(c.derives_lecture_dediee);
        assert_eq!(c.derives_lecture.compartiment, c.derives.compartiment);
    }
}
