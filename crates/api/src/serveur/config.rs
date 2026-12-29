//! Configuration du binaire, lue dans l'environnement. Incomplète ou invalide : le serveur
//! refuse de démarrer. Aucun message d'erreur ne recopie une valeur (l'URL de la base contient
//! un mot de passe) : seul le nom de la variable est cité.
//!
//! # Une lecture par module
//! Chaque module qui a des variables d'environnement a sa structure, sa lecture et la table de
//! ses variables dans sa documentation ; [`Configuration`] les compose. Index de toutes les
//! variables : `crates/api/README.md`, « Variables d'environnement ».
//!
//! | Module | Lecture | Variables |
//! |---|---|---|
//! | serveur (ce module) | [`Configuration::depuis`] | `SIGMA_ADRESSE_ECOUTE`, `SIGMA_ORIGINE`, `SIGMA_REPERTOIRE_WEB`, `SIGMA_EN_TETE_ADRESSE_CLIENT` |
//! | base | [`crate::base::config`] | `SIGMA_URL_BASE_APPLICATION`, `SIGMA_URL_BASE_LECTURE_AUDIT` |
//! | horodatage | [`crate::horodatage::config`] | `SIGMA_AUTORITES_HORODATAGE` |
//! | sessions | [`super::session::configurer`] | `SIGMA_CONSERVATION_SESSIONS_JOURS` |
//! | facteurs | [`super::facteurs::configurer`] | `SIGMA_FICHIER_CLE_INSTANCE` ; passkeys : `SIGMA_ORIGINE` (hôte nommé) |
//! | pièces | [`crate::pieces::config`] | `SIGMA_PIECES_*` |
//! | rapprochement | [`super::routes::rapprochement::configurer`] | `SIGMA_RAPPROCHEMENT_*` |
//! | fournisseur IA | [`crate::ia::config::configurer`] | `SIGMA_IA_*` |
//! | alertes de L3 | [`crate::alertes::configurer`] | `SIGMA_ALERTES_*` |
//! | lettrage automatique par événements | [`crate::serveur::routes::lettrage::evenements::configurer`] | `SIGMA_LETTRAGE_EVENEMENTS_*` |
//!
//! Variables du serveur :
//!
//! | Variable | Obligatoire | Contenu |
//! |---|---|---|
//! | `SIGMA_ADRESSE_ECOUTE` | oui | Adresse et port d'écoute (`127.0.0.1:8080`) |
//! | `SIGMA_ORIGINE` | oui | Origine publique (`https://compta.exemple.sn`), contrôlée par l'anti-CSRF |
//! | `SIGMA_REPERTOIRE_WEB` | non | Répertoire de l'interface compilée ; doit exister |
//! | `SIGMA_EN_TETE_ADRESSE_CLIENT` | non | En-tête de confiance du mandataire inverse (L9) ; **absent par défaut** |
//! | `SIGMA_MANDATAIRES_CONFIANCE` | non | Plages CIDR des mandataires (`10.0.0.0/8,2001:db8::/32`) : si présent, l'en-tête ci-dessus n'est cru que d'un pair de la liste. **Absent : l'en-tête est cru de tout pair, l'API ne doit écouter que derrière le mandataire** |

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::http::HeaderName;

use super::Reglages;
use super::reseaux::ListeReseaux;
use crate::base::config::ConfigurationBase;
use crate::horodatage::Autorite;

/// Configuration refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurConfiguration {
    /// Variable obligatoire absente ou vide.
    #[error("variable d'environnement {0} absente ou vide")]
    Manquante(&'static str),
    /// Valeur invalide (la valeur n'est pas recopiée).
    #[error("variable d'environnement {0} invalide")]
    Invalide(&'static str),
}

/// Accès aux variables d'environnement, commun aux lectures de chaque module : une variable vide
/// (ou faite d'espaces) vaut une variable absente.
pub struct Environnement<'a> {
    lire: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Environnement<'a> {
    /// Variables lues par la fonction `lire` (nom de variable → valeur).
    #[must_use]
    pub fn new(lire: &'a dyn Fn(&str) -> Option<String>) -> Self {
        Self { lire }
    }

    /// Variable obligatoire.
    ///
    /// # Errors
    /// [`ErreurConfiguration::Manquante`] si elle est absente ou vide.
    pub fn obligatoire(&self, nom: &'static str) -> Result<String, ErreurConfiguration> {
        self.facultative(nom)
            .ok_or(ErreurConfiguration::Manquante(nom))
    }

    /// Valeur **brute** d'une variable : telle quelle, sans retirer les espaces, vide comprise
    /// (`None` seulement si elle est absente). Pour les réglages à valeur stricte.
    #[must_use]
    pub fn brute(&self, nom: &'static str) -> Option<String> {
        (self.lire)(nom)
    }

    /// Variable facultative : `None` si elle est absente ou vide.
    #[must_use]
    pub fn facultative(&self, nom: &'static str) -> Option<String> {
        (self.lire)(nom).filter(|v| !v.trim().is_empty())
    }

    /// Variable facultative dont le **nom se calcule** (une clé d'API par fournisseur déclaré :
    /// `SIGMA_IA_CLE_<NOM>`, L4 PR 7).
    #[must_use]
    pub fn facultative_nommee(&self, nom: &str) -> Option<String> {
        (self.lire)(nom).filter(|v| !v.trim().is_empty())
    }
}

/// Configuration du binaire : la composition des configurations des modules. `Debug` ne montre
/// aucun secret (chaque module masque les siens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
    /// Adresse d'écoute.
    pub adresse_ecoute: SocketAddr,
    /// Accès à la base ([`crate::base::config`]).
    pub base: ConfigurationBase,
    /// Réglages du serveur, durées des sessions comprises ([`super::session::configurer`]).
    pub reglages: Reglages,
    /// Autorités d'horodatage, dans l'ordre d'essai : les seules destinations du client
    /// d'horodatage (ADR 0010 ; [`crate::horodatage::config`]).
    pub autorites_horodatage: Vec<Autorite>,
    // Voie authentification (PR 8b, 8c, 9) : configuration de ses modules.
    /// Relais SMTP des courriels (PR 9b, [`crate::envoi::config`]) ; `None` : aucun envoi.
    pub smtp: Option<crate::envoi::config::ConfigurationSmtp>,
    //
    // Voie comptabilité (PR 11, 13, 14) : configuration de ses modules.
    //
    // Voie pièces (PR 12) : configuration de ses modules.
    /// Pièces justificatives : stockage objet et réglages ([`crate::pieces::config`]).
    pub pieces: crate::pieces::config::ConfigurationPieces,
    // Voie intégrité et horodatage (PR 15) : configuration de ses modules.
    //
    // Voie L3, alertes (PR 15 de L3).
    /// Surveillance des dossiers et alertes de L3 ([`crate::alertes::configurer`]).
    pub alertes: crate::alertes::Reglages,
    /// Application automatique du lettrage par événements
    /// ([`crate::serveur::routes::lettrage::evenements::configurer`]).
    pub lettrage_evenements: crate::serveur::routes::lettrage::evenements::ReglagesEvenements,
    // Voie L4, traitement des pièces (PR 4).
    /// Analyse des pièces par le bac à sable ([`crate::superviseur::config`]) ; `None` : pipeline
    /// désactivé, dépôt de L2 inchangé.
    pub analyse: Option<crate::superviseur::config::ConfigurationAnalyse>,
    // Voie L4, fournisseur sortant (PR 7).
    /// Fournisseur de modèle, politique de localisation et plafonds ([`crate::ia::config`]) ;
    /// `None` : IA désactivée au niveau de l'instance (défaut), aucun appel sortant.
    pub ia: Option<crate::ia::config::ConfigurationIa>,
    /// Pipeline d'extraction (PR 8) : URL du rôle `sigma_ia`, bornes de la sortie du modèle ;
    /// `None` tant que l'IA est inactive ou que `SIGMA_URL_BASE_IA` manque.
    pub extraction: Option<crate::extraction::config::ConfigurationExtraction>,
    // Voie L4, portail client (PR 13a).
    /// URL du rôle `sigma_portail` (`SIGMA_URL_BASE_PORTAIL`) ; `None` : portail inactif, ses
    /// routes répondent 404.
    pub url_portail: Option<super::routes::portail::UrlBasePortail>,
    /// Réception du dépôt par courriel (PR 14b-2b) : présente seulement si `SIGMA_URL_BASE_COURRIEL`
    /// est donnée ; sinon la réception est **inactive** (ni purge, ni travailleur, ni route).
    pub reception_courriel: Option<crate::reception_courriel::config::ConfigurationReception>,
}

impl Configuration {
    /// Lit la configuration dans l'environnement du processus.
    ///
    /// # Errors
    /// [`ErreurConfiguration`] si une variable obligatoire manque ou si une valeur est invalide.
    pub fn depuis_environnement() -> Result<Self, ErreurConfiguration> {
        Self::depuis(|nom| std::env::var(nom).ok())
    }

    /// Lit la configuration par la fonction `lire` (nom de variable → valeur), module par
    /// module.
    ///
    /// # Errors
    /// [`ErreurConfiguration`] si une variable obligatoire manque ou si une valeur est invalide.
    pub fn depuis(lire: impl Fn(&str) -> Option<String>) -> Result<Self, ErreurConfiguration> {
        let env = Environnement::new(&lire);
        let adresse_ecoute = adresse_ecoute(&env)?;
        let base = ConfigurationBase::depuis(&env)?;
        let mut reglages = reglages(&env)?;
        let autorites_horodatage = crate::horodatage::config::autorites(&env)?;
        super::session::configurer(&env, &mut reglages.sessions)?;
        // Voie authentification (PR 8b, 8c, 9).
        super::facteurs::configurer(&env, &mut reglages.facteurs)?;
        // Rapprochement bancaire (L3-23) : critères des suggestions et bornes.
        super::routes::rapprochement::configurer(&env, &mut reglages.rapprochement)?;
        let smtp = crate::envoi::config::depuis(&env)?;
        // Passkeys (PR 8c) : l'hôte de l'origine est la partie de confiance WebAuthn ; une origine
        // qui n'en est pas une (adresse IP) interdit toute connexion par passkey : refus de démarrer.
        crate::facteurs::passkey::Passkeys::depuis_origine(&reglages.origine)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ORIGINE"))?;
        //
        // Voie comptabilité (PR 11, 13, 14).
        //
        // Voie pièces (PR 12).
        let pieces = crate::pieces::config::configuration(&env)?;
        // Voie intégrité et horodatage (PR 15).
        //
        // Voie L3, alertes (PR 15 de L3).
        let alertes = crate::alertes::configurer(&env)?;
        // Voie L4, traitement des pièces (PR 4) : bornes du bac à sable, jamais de défaut.
        let analyse = crate::superviseur::config::configurer(
            &env,
            u64::try_from(pieces.reglages.taille_max)
                .map_err(|_| ErreurConfiguration::Invalide("SIGMA_PIECES_TAILLE_MAX"))?,
            &pieces.s3,
        )?;
        // Voie L4, fournisseur sortant (PR 7) : désactivé par défaut, aucun plafond ni délai par défaut.
        let ia = crate::ia::config::configurer(&env)?;
        // Voie L4, pipeline d'extraction (PR 8) : bornes de la sortie du modèle, jamais de défaut.
        let extraction = crate::extraction::config::configurer(&env, ia.as_ref())?;
        // Voie L4, lot des « élevés » (PR 16a-2) : plafond d'un lot, de 1 à la borne du lot L2.
        if let Some(v) = env.facultative("SIGMA_LOT_ELEVES_MAX") {
            reglages.lot_eleves_max = v
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=super::routes::brouillard::LOT_MAX).contains(n))
                .ok_or(ErreurConfiguration::Invalide("SIGMA_LOT_ELEVES_MAX"))?;
        }
        // Voie L4, portail client (PR 13a) : limites des dépôts et URL du rôle `sigma_portail`.
        let url_portail = super::routes::portail::configurer(&env, &mut reglages.portail)?;
        // Voie L4, dépôt par courriel (PR 14b-1) : domaine des adresses de dépôt.
        super::routes::depot_courriel::configurer(&env, &mut reglages.depot_courriel)?;
        // Voie L4, réception du courriel (PR 14b-2b) : bornes des messages, purge et plafonds.
        let reception_courriel = crate::reception_courriel::config::configurer(
            &env,
            pieces.reglages.taille_max,
            reglages.depot_courriel.domaine.as_deref(),
        )?;
        let mut lettrage_evenements =
            crate::serveur::routes::lettrage::evenements::configurer(&env)?;
        lettrage_evenements.calcul = reglages.lettrage;
        Ok(Self {
            adresse_ecoute,
            base,
            reglages,
            autorites_horodatage,
            smtp,
            pieces,
            alertes,
            lettrage_evenements,
            analyse,
            ia,
            extraction,
            url_portail,
            reception_courriel,
        })
    }
}

/// Adresse d'écoute du serveur.
fn adresse_ecoute(env: &Environnement<'_>) -> Result<SocketAddr, ErreurConfiguration> {
    env.obligatoire("SIGMA_ADRESSE_ECOUTE")?
        .trim()
        .parse()
        .map_err(|_| ErreurConfiguration::Invalide("SIGMA_ADRESSE_ECOUTE"))
}

/// Réglages du serveur : origine, interface compilée, en-tête du mandataire.
fn reglages(env: &Environnement<'_>) -> Result<Reglages, ErreurConfiguration> {
    let origine = origine(&env.obligatoire("SIGMA_ORIGINE")?)
        .ok_or(ErreurConfiguration::Invalide("SIGMA_ORIGINE"))?;
    let mut reglages = Reglages::new(origine);
    if let Some(repertoire) = env.facultative("SIGMA_REPERTOIRE_WEB") {
        let repertoire = PathBuf::from(repertoire);
        if !repertoire.is_dir() {
            return Err(ErreurConfiguration::Invalide("SIGMA_REPERTOIRE_WEB"));
        }
        reglages.repertoire_web = Some(repertoire);
    }
    if let Some(nom) = env.facultative("SIGMA_EN_TETE_ADRESSE_CLIENT") {
        reglages.en_tete_adresse_client = Some(
            HeaderName::try_from(nom.trim())
                .map_err(|_| ErreurConfiguration::Invalide("SIGMA_EN_TETE_ADRESSE_CLIENT"))?,
        );
    }
    if let Some(liste) = env.facultative("SIGMA_MANDATAIRES_CONFIANCE") {
        reglages.mandataires_confiance = ListeReseaux::lire(&liste)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_MANDATAIRES_CONFIANCE"))?;
    }
    Ok(reglages)
}

/// Forme sérialisée d'une origine (`schéma://hôte[:port]`, en minuscules, sans chemin), telle
/// qu'un navigateur l'envoie dans `Origin`. `None` si le texte n'en est pas une.
fn origine(texte: &str) -> Option<String> {
    let texte = texte.trim().to_ascii_lowercase();
    let reste = texte
        .strip_prefix("https://")
        .or_else(|| texte.strip_prefix("http://"))?;
    let valide = !reste.is_empty()
        && reste
            .bytes()
            .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'.' | b'-' | b':' | b'[' | b']'));
    valide.then_some(texte)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lire(paires: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let table: HashMap<String, String> = paires
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |nom| table.get(nom).cloned()
    }

    /// Fichier de clé de l'instance de ces tests (droits 0600), écrit une fois dans le
    /// répertoire temporaire, et un fichier aux droits trop larges.
    fn fichiers_de_cle() -> &'static (String, String) {
        use std::os::unix::fs::PermissionsExt;
        static FICHIERS: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
        FICHIERS.get_or_init(|| {
            let repertoire =
                std::env::temp_dir().join(format!("sigma-config-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&repertoire).unwrap();
            let ecrire = |nom: &str, mode: u32| {
                let chemin = repertoire.join(nom);
                std::fs::write(&chemin, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
                std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(mode)).unwrap();
                chemin.display().to_string()
            };
            (ecrire("cle", 0o600), ecrire("cle-ouverte", 0o644))
        })
    }

    fn complete() -> Vec<(&'static str, &'static str)> {
        vec![
            ("SIGMA_ADRESSE_ECOUTE", "127.0.0.1:8080"),
            (
                "SIGMA_URL_BASE_APPLICATION",
                "postgres://sigma_application@localhost/sigma_books",
            ),
            (
                "SIGMA_URL_BASE_LECTURE_AUDIT",
                "postgres://sigma_lecture_audit@localhost/sigma_books",
            ),
            ("SIGMA_ORIGINE", "https://Compta.Exemple.invalid"),
            ("SIGMA_FICHIER_CLE_INSTANCE", fichiers_de_cle().0.as_str()),
            // Voie pièces (PR 12) : stockage objet obligatoire.
            ("SIGMA_PIECES_S3_POINT_ACCES", "http://127.0.0.1:9100"),
            ("SIGMA_PIECES_S3_COMPARTIMENT", "sigma-pieces"),
            ("SIGMA_PIECES_S3_CLE", "cle-exemple"),
            ("SIGMA_PIECES_S3_SECRET", "valeur-exemple"),
            ("SIGMA_PIECES_S3_HTTP_ASSUME", "1"),
        ]
    }

    #[test]
    fn une_configuration_complete_est_acceptee() {
        let config = Configuration::depuis(lire(&complete())).unwrap();
        assert_eq!(config.reglages.origine, "https://compta.exemple.invalid");
        assert_eq!(config.reglages.en_tete_adresse_client, None);
        assert_eq!(config.reglages.repertoire_web, None);
        assert_eq!(config.autorites_horodatage, Autorite::par_defaut());
        assert_eq!(
            config.reglages.sessions.conservation,
            time::Duration::days(30)
        );
        assert!(!format!("{config:?}").contains("sigma_application@"));
        assert!(!format!("{config:?}").contains("sigma_lecture_audit@"));
        // La clé de l'instance est lue ; `Debug` n'en montre que l'identifiant.
        assert!(config.reglages.facteurs.cle_instance.is_some());
        assert!(!format!("{config:?}").contains("AAAAAAAA"));
    }

    #[test]
    fn le_plafond_du_lot_des_eleves_est_valide_au_chargement() {
        let avec = |v: &'static str| {
            let mut paires = complete();
            paires.push(("SIGMA_LOT_ELEVES_MAX", v));
            Configuration::depuis(lire(&paires))
        };
        assert_eq!(avec("20").unwrap().reglages.lot_eleves_max, 20);
        assert_eq!(
            Configuration::depuis(lire(&complete()))
                .unwrap()
                .reglages
                .lot_eleves_max,
            50
        );
        for refuse in ["0", "101", "abc", "-1"] {
            assert!(avec(refuse).is_err(), "{refuse}");
        }
    }

    #[test]
    fn la_conservation_des_sessions_est_configurable() {
        let mut paires = complete();
        paires.push(("SIGMA_CONSERVATION_SESSIONS_JOURS", " 90 "));
        let config = Configuration::depuis(lire(&paires)).unwrap();
        assert_eq!(
            config.reglages.sessions.conservation,
            time::Duration::days(90)
        );
    }

    #[test]
    fn chaque_variable_obligatoire_manquante_empeche_le_demarrage() {
        for i in 0..complete().len() {
            let mut paires = complete();
            let (nom, _) = paires.remove(i);
            assert_eq!(
                Configuration::depuis(lire(&paires)),
                Err(ErreurConfiguration::Manquante(nom))
            );
        }
    }

    #[test]
    fn les_valeurs_invalides_sont_refusees_sans_etre_recopiees() {
        for (nom, valeur) in [
            ("SIGMA_ORIGINE", "https://exemple.invalid/chemin"),
            ("SIGMA_ORIGINE", "exemple.invalid"),
            ("SIGMA_ADRESSE_ECOUTE", "pas-une-adresse"),
            ("SIGMA_URL_BASE_APPLICATION", "mysql://secret@hote"),
            ("SIGMA_URL_BASE_LECTURE_AUDIT", "mysql://secret@hote"),
            ("SIGMA_REPERTOIRE_WEB", "/repertoire/inexistant/sigma"),
            ("SIGMA_EN_TETE_ADRESSE_CLIENT", "en tête invalide"),
            ("SIGMA_AUTORITES_HORODATAGE", "ftp://tsa.invalid"),
            ("SIGMA_AUTORITES_HORODATAGE", "https://tsa.invalid"),
            (
                "SIGMA_AUTORITES_HORODATAGE",
                "http://cle-secrete:x@tsa.invalid",
            ),
            ("SIGMA_AUTORITES_HORODATAGE", ","),
            ("SIGMA_AUTORITES_HORODATAGE", "http://169.254.169.254"),
            ("SIGMA_AUTORITES_HORODATAGE", "http://tsa.invalid:99999"),
            ("SIGMA_CONSERVATION_SESSIONS_JOURS", "0"),
            ("SIGMA_CONSERVATION_SESSIONS_JOURS", "3651"),
            ("SIGMA_CONSERVATION_SESSIONS_JOURS", "trente"),
            ("SIGMA_FICHIER_CLE_INSTANCE", "/fichier/inexistant/sigma"),
            ("SIGMA_FICHIER_CLE_INSTANCE", fichiers_de_cle().1.as_str()),
        ] {
            let mut paires = complete();
            paires.retain(|(n, _)| *n != nom);
            paires.push((nom, valeur));
            let erreur = Configuration::depuis(lire(&paires)).unwrap_err();
            assert!(!erreur.to_string().contains(valeur), "{erreur}");
            assert!(matches!(erreur, ErreurConfiguration::Invalide(_)), "{nom}");
        }
    }

    #[test]
    fn la_liste_des_autorites_d_horodatage_est_configurable() {
        let mut paires = complete();
        paires.push((
            "SIGMA_AUTORITES_HORODATAGE",
            "http://tsa-b.exemple.invalid:3161/cle-secrete, http://tsa-a.exemple.invalid",
        ));
        let config = Configuration::depuis(lire(&paires)).unwrap();
        assert_eq!(
            config
                .autorites_horodatage
                .iter()
                .map(Autorite::nom)
                .collect::<Vec<_>>(),
            ["tsa-b.exemple.invalid:3161", "tsa-a.exemple.invalid"]
        );
        // `Debug` de la configuration : le nom des autorités, jamais leur chemin.
        let debug = format!("{config:?}");
        assert!(debug.contains("tsa-b.exemple.invalid:3161"), "{debug}");
        assert!(!debug.contains("cle-secrete"), "{debug}");
    }
}
