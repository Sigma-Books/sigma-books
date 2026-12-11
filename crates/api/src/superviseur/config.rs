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
use crate::serveur::config::{Environnement, ErreurConfiguration};

/// Configuration du pipeline activé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationAnalyse {
    /// Chemin absolu du binaire du worker.
    pub binaire: PathBuf,
    /// Bornes passées au worker.
    pub limites: Limites,
    /// Réglages du superviseur.
    pub reglages: Reglages,
}

/// Lit la configuration du pipeline ; `None` s'il n'est pas activé. `taille_fichier` : taille
/// maximale d'une pièce (réglage des pièces).
///
/// # Errors
/// [`ErreurConfiguration`] : variable obligatoire manquante ou valeur invalide (jamais citée).
pub fn configurer(
    env: &Environnement<'_>,
    taille_fichier: u64,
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
    let periode = facultatif(env, "SIGMA_ANALYSE_PERIODE_SECONDES", 1, 3600)?.unwrap_or(5);
    let tentatives = facultatif(env, "SIGMA_ANALYSE_TENTATIVES_MAX", 1, 50)?.unwrap_or(5);
    let lot = facultatif(env, "SIGMA_ANALYSE_LOT", 1, 1000)?.unwrap_or(10);
    let relance = facultatif(env, "SIGMA_ANALYSE_RELANCE_SECONDES", 1, 3600)?.unwrap_or(5);
    let externe = facultatif(env, "SIGMA_ANALYSE_DELAI_EXTERNE_SECONDES", 1, 3600)?.unwrap_or(120);
    let marge = facultatif(env, "SIGMA_ANALYSE_BAIL_MARGE_SECONDES", 10, 3600)?.unwrap_or(120);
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
    };
    Ok(Some(ConfigurationAnalyse {
        binaire,
        limites,
        reglages,
    }))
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

    const COMPLETE: [(&str, &str); 10] = [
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
    ];

    fn lire(paires: &[(&str, &str)]) -> Result<Option<ConfigurationAnalyse>, ErreurConfiguration> {
        let table: HashMap<String, String> = paires
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let f = move |nom: &str| table.get(nom).cloned();
        configurer(&Environnement::new(&f), 1_000_000)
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
