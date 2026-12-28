//! Réglages du dépôt par courriel côté réception (L4, PR 14b-2b ; ADR 0044 amendements du
//! 2026-12-23 et du 2026-12-24). **Aucune valeur propre à un pays** : tout est un réglage d'instance
//! (variables `SIGMA_COURRIEL_*`), borné à la lecture **et** contre les bornes dures de la base
//! (`0681`, `0682`) : un réglage au-dessus d'une borne dure refuse le démarrage, pour qu'il ne
//! devienne jamais une violation de contrainte en production.
//!
//! | Variable | Défaut (choix Sigma) | Contenu |
//! |---|---|---|
//! | `SIGMA_URL_BASE_COURRIEL` | absente : **réception inactive** | URL du rôle `sigma_courriel` (mot de passe : jamais affichée) |
//! | `SIGMA_COURRIEL_DEPOT_DOMAINE` | — | exigé si la réception est active |
//! | `SIGMA_COURRIEL_TAILLE_MAX` | 40 Mio | taille maximale du message brut, en octets (au plus 64 Mio) |
//! | `SIGMA_COURRIEL_PIECES_TAILLE_MAX` | 28 Mio | taille cumulée des pièces décodées |
//! | `SIGMA_COURRIEL_PIECES_MAX` | 20 | pièces jointes admises par message (au plus 1 000) |
//! | `SIGMA_COURRIEL_PARTIES_MAX` | 200 | parties MIME par message (au plus 1 000) |
//! | `SIGMA_COURRIEL_NOM_LONGUEUR_MAX` | 120 | longueur d'un nom de fichier assaini, en octets (au plus 255) |
//! | `SIGMA_COURRIEL_ATTENTE_VIE_HEURES` | 24 | vie d'un message en file (de 1 à 168 : la base borne à 7 jours) |
//! | `SIGMA_COURRIEL_PLAFOND_ADRESSE_HEURE` | 60 | courriels lus par adresse et par heure (F3.4) |
//! | `SIGMA_COURRIEL_PLAFOND_DOSSIER_JOUR` | 500 | courriels lus par dossier et par 24 heures |
//! | `SIGMA_COURRIEL_PLAFOND_EXPEDITEUR_HEURE` | 20 | courriels lus d'un même expéditeur indiqué, par heure |
//! | `SIGMA_COURRIEL_PLAFOND_TRACES_HEURE` | 10 | lignes de trace (adresse fermée, plafond atteint) par adresse et par heure |
//! | `SIGMA_COURRIEL_REJETER_ECHEC_EXPEDITEUR` | `0` | `1` : un courriel dont l'authentification **de l'expéditeur** échoue (indicatif ; sans rapport avec la signature du relais) n'est pas déposé (verdict stocké) ; `0` : déposé **marqué** |
//! | `SIGMA_COURRIEL_ANALYSE_DELAI_SECONDES` | 30 | délai maximal de l'analyse d'un message (au-delà : abandon) ; strictement inférieur au bail |
//! | `SIGMA_COURRIEL_TENTATIVES_MAX` | 5 | prises d'un message avant son abandon |
//! | `SIGMA_COURRIEL_BAIL_SECONDES` | 600 | bail d'un message pris |
//! | `SIGMA_COURRIEL_LOT` | 20 | messages pris par passage (de 1 à 1 000) |
//! | `SIGMA_COURRIEL_PERIODE_TRAITEMENT_SECONDES` | 5 | délai entre deux passages du travailleur |
//! | `SIGMA_COURRIEL_PERIODE_PURGE_SECONDES` | 60 | délai entre deux passages de la purge |
//! | `SIGMA_COURRIEL_FICHIER_SECRET` | absente : **route du webhook absente (404)** | fichier du secret HMAC du relais, hors dépôt, droits 0600 : **une seule ligne de base64**, la clé HMAC étant les octets **décodés** (32 à 1024), jamais la chaîne ; un fichier illisible, trop ouvert ou trop court refuse le démarrage |
//! | `SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT` | absente | secret précédent, **pendant une rotation** seulement (les deux sont acceptés) ; exige le secret courant et en diffère |
//! | `SIGMA_COURRIEL_FENETRE_HORODATAGE_SECONDES` | 300 | écart admis entre l'horodatage signé et l'horloge du serveur, **passé et futur** (de 1 à 3 600) |
//! | `SIGMA_COURRIEL_DEBIT_REQUETES_MINUTE` | 600 | requêtes du webhook par source (adresse du relais) et par minute, **avant** la lecture du corps ; au-delà : 429 |
//! | `SIGMA_COURRIEL_DEBIT_DEPOT_MINUTE` | 120 | messages signés pris en compte par source et par minute (au plus le débit des requêtes) ; au-delà : **429** après une signature valide (le relais garde le message et réessaie), rien de consigné, compteur `debit_source` |
//! | `SIGMA_COURRIEL_LECTURES_SIMULTANEES` | 8 | corps lus en même temps (borne la mémoire : au plus ce nombre × la taille maximale) ; au-delà : 429 |
//! | `SIGMA_COURRIEL_LECTURES_PAR_SOURCE` | 2 | corps lus en même temps **par source** (au plus le réglage précédent) ; au-delà : 429 |
//! | `SIGMA_COURRIEL_DELAI_CORPS_SECONDES` | 60 | durée maximale de réception du corps |
//! | `SIGMA_COURRIEL_ATTENTE_TRAME_SECONDES` | 5 | silence maximal entre deux morceaux du corps, et délai avant que le débit minimal soit exigé |
//! | `SIGMA_COURRIEL_DEBIT_CORPS_MIN_OCTETS_SECONDE` | 65536 | débit minimal de réception du corps ; un client plus lent est abandonné |
//! | `SIGMA_COURRIEL_ADRESSES_RELAIS` | absente : **route du webhook absente (404)**, sauf abandon ci-dessous | plages CIDR du relais, **obligatoire pour activer la route** : toute autre source reçoit un 403 uniforme dès l'étape 0 |
//! | `SIGMA_COURRIEL_RELAIS_SANS_LISTE` | absente | exactement `oui` (toute autre valeur, espaces ou valeur vide compris, refuse le démarrage) : active la route **sans** liste du relais ; **développement et essais seulement** (la lecture lente d'un corps peut alors occuper toutes les places), avertissement à chaque démarrage |
//!
//! Les bornes de l'analyseur qui ne sont pas listées ci-dessus (taille et nombre des en-têtes,
//! profondeur, images en ligne) sont des constantes de [`ReglagesReception::default`] (choix
//! Sigma, valeurs de départ de l'ADR 0044 point 2) ; la taille d'une pièce est celle de
//! `SIGMA_PIECES_TAILLE_MAX` (une seule source).

use std::time::Duration;

use formats::courriel::Limites;

use super::signature::{SecretRelais, SecretsRelais};
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::reseaux::ListeReseaux;

/// Taille maximale du corps d'une ligne de la file (contrainte de colonne de `0682`).
pub const BORNE_BASE_TAILLE_MESSAGE: usize = 67_108_864;
/// Parties et pièces par message (contraintes de `0681` : `rang`, `pieces_deposees`).
pub const BORNE_BASE_PARTIES: usize = 1_000;
/// Longueur d'un nom de pièce, en octets (contrainte de `0681`, comme `piece.nom_origine`).
pub const BORNE_BASE_NOM: usize = 255;
/// Vie maximale d'un message en file (contrainte de `0682`).
pub const BORNE_BASE_VIE: time::Duration = time::Duration::days(7);
/// Marge du corps texte et des en-têtes dans le calcul de la taille minimale du message
/// (ADR 0044 point 4).
const MARGE_CORPS: usize = 64 * 1024;

/// Réglages de la réception. `Debug` n'affiche rien de sensible (aucun secret n'y figure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReglagesReception {
    /// Bornes de l'analyseur MIME (la même taille de message pour le refus 413 du webhook et
    /// pour l'analyseur : une seule source).
    pub limites: Limites,
    /// Vie d'un message en file.
    pub vie: time::Duration,
    /// Courriels lus par adresse et par heure.
    pub plafond_adresse_heure: i64,
    /// Courriels lus par dossier et par 24 heures.
    pub plafond_dossier_jour: i64,
    /// Courriels lus d'un même expéditeur indiqué, par heure.
    pub plafond_expediteur_heure: i64,
    /// Lignes de trace (adresse fermée, plafond atteint) par adresse et par heure.
    pub plafond_traces_heure: i64,
    /// Rejeter (au lieu de marquer) un courriel dont l'authentification de l'**expéditeur** échoue
    /// (verdicts SPF, DKIM, DMARC du relais ; indicatif). Sans rapport avec l'échec de signature
    /// HMAC du webhook (14b-2b-2).
    pub rejeter_echec_expediteur: bool,
    /// Prises d'un message avant son abandon (traitement) ou, pour la purge, avant sa suppression
    /// forcée quand son abandon ne peut pas être consigné.
    pub tentatives_max: i32,
    /// Bail d'un message pris.
    pub bail: time::Duration,
    /// Délai entre deux passages du travailleur.
    pub periode_traitement: Duration,
    /// Délai entre deux passages de la purge.
    pub periode_purge: Duration,
    /// Délai maximal de l'analyse d'un message (au-delà : abandon `illisible`).
    pub delai_analyse: Duration,
    /// Messages pris par passage.
    pub lot: i64,
    /// Attente avant de relancer une boucle arrêtée (panique).
    pub relance: Duration,
}

/// Réglages **propres au webhook** (route publique, PR 14b-2b-2) : fenêtre d'horodatage, débits par
/// source, lectures simultanées. Séparés de [`ReglagesReception`], que partagent la purge et le
/// traitement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReglagesWebhook {
    /// Écart admis entre l'horodatage signé et l'horloge du serveur (passé **et** futur).
    pub fenetre_horodatage: time::Duration,
    /// Requêtes par source et par minute, avant la lecture du corps.
    pub debit_requetes_minute: u32,
    /// Messages signés pris en compte par source et par minute (au-delà : 429 après une signature valide).
    pub debit_depot_minute: u32,
    /// Corps lus simultanément, toutes sources confondues.
    pub lectures_simultanees: usize,
    /// Corps lus simultanément **par source** (au plus [`Self::lectures_simultanees`]) : une
    /// source qui lit lentement ne peut pas occuper toutes les places.
    pub lectures_par_source: usize,
    /// Durée maximale de réception d'un corps.
    pub delai_corps: Duration,
    /// Silence maximal entre deux morceaux du corps ; au-delà, la connexion est abandonnée.
    pub attente_trame: Duration,
    /// Débit minimal de réception du corps, en octets par seconde, exigé une fois
    /// [`Self::attente_trame`] écoulée : un client plus lent est abandonné (corps « au
    /// goutte-à-goutte »).
    pub debit_corps_min: u64,
}

impl Default for ReglagesWebhook {
    /// Valeurs de départ (choix Sigma).
    fn default() -> Self {
        Self {
            fenetre_horodatage: time::Duration::seconds(300),
            debit_requetes_minute: 600,
            debit_depot_minute: 120,
            lectures_simultanees: 8,
            lectures_par_source: 2,
            delai_corps: Duration::from_secs(60),
            attente_trame: Duration::from_secs(5),
            debit_corps_min: 64 * 1024,
        }
    }
}

impl ReglagesWebhook {
    /// Contrôle les réglages et leur cohérence mutuelle.
    ///
    /// # Errors
    /// [`ErreurConfiguration::Invalide`] avec le nom du réglage fautif.
    pub fn valider(&self) -> Result<(), ErreurConfiguration> {
        let ok = |condition: bool, nom: &'static str| {
            condition
                .then_some(())
                .ok_or(ErreurConfiguration::Invalide(nom))
        };
        ok(
            self.fenetre_horodatage >= time::Duration::SECOND
                && self.fenetre_horodatage <= time::Duration::HOUR,
            "SIGMA_COURRIEL_FENETRE_HORODATAGE_SECONDES",
        )?;
        ok(
            self.debit_requetes_minute >= 1,
            "SIGMA_COURRIEL_DEBIT_REQUETES_MINUTE",
        )?;
        // Le débit des messages ne dépasse pas celui des requêtes : sinon il ne limiterait rien.
        ok(
            self.debit_depot_minute >= 1 && self.debit_depot_minute <= self.debit_requetes_minute,
            "SIGMA_COURRIEL_DEBIT_DEPOT_MINUTE",
        )?;
        ok(
            (1..=64).contains(&self.lectures_simultanees),
            "SIGMA_COURRIEL_LECTURES_SIMULTANEES",
        )?;
        ok(
            self.lectures_par_source >= 1 && self.lectures_par_source <= self.lectures_simultanees,
            "SIGMA_COURRIEL_LECTURES_PAR_SOURCE",
        )?;
        ok(
            self.delai_corps >= Duration::from_secs(1),
            "SIGMA_COURRIEL_DELAI_CORPS_SECONDES",
        )?;
        ok(
            self.attente_trame >= Duration::from_secs(1) && self.attente_trame <= self.delai_corps,
            "SIGMA_COURRIEL_ATTENTE_TRAME_SECONDES",
        )?;
        ok(
            self.debit_corps_min >= 1,
            "SIGMA_COURRIEL_DEBIT_CORPS_MIN_OCTETS_SECONDE",
        )?;
        Ok(())
    }
}

impl ReglagesReception {
    /// Valeurs de départ, pour une taille de pièce donnée (`SIGMA_PIECES_TAILLE_MAX`).
    #[must_use]
    pub const fn pour(taille_piece: usize) -> Self {
        Self {
            limites: Limites {
                taille_message: 40 * 1024 * 1024,
                taille_entetes_message: 64 * 1024,
                nombre_entetes_message: 500,
                profondeur: 8,
                parties: 200,
                taille_entetes: 4 * 1024,
                nombre_entetes: 50,
                pieces: 20,
                pieces_en_ligne: 10,
                taille_piece,
                taille_pieces: 28 * 1024 * 1024,
                longueur_nom: 120,
            },
            vie: time::Duration::hours(24),
            plafond_adresse_heure: 60,
            plafond_dossier_jour: 500,
            plafond_expediteur_heure: 20,
            plafond_traces_heure: 10,
            rejeter_echec_expediteur: false,
            tentatives_max: 5,
            bail: time::Duration::minutes(10),
            periode_traitement: Duration::from_secs(5),
            periode_purge: Duration::from_secs(60),
            delai_analyse: Duration::from_secs(30),
            lot: 20,
            relance: Duration::from_secs(30),
        }
    }

    /// Contrôle les réglages contre les bornes dures de la base et leur cohérence mutuelle.
    ///
    /// # Errors
    /// [`ErreurConfiguration::Invalide`] avec le nom du réglage fautif.
    pub fn valider(&self) -> Result<(), ErreurConfiguration> {
        let l = &self.limites;
        let ok = |condition: bool, nom: &'static str| {
            condition
                .then_some(())
                .ok_or(ErreurConfiguration::Invalide(nom))
        };
        ok(
            (1..=BORNE_BASE_TAILLE_MESSAGE).contains(&l.taille_message),
            "SIGMA_COURRIEL_TAILLE_MAX",
        )?;
        ok(
            (1..=BORNE_BASE_PARTIES).contains(&l.parties),
            "SIGMA_COURRIEL_PARTIES_MAX",
        )?;
        ok(
            (1..=BORNE_BASE_PARTIES).contains(&l.pieces) && l.pieces_en_ligne <= BORNE_BASE_PARTIES,
            "SIGMA_COURRIEL_PIECES_MAX",
        )?;
        ok(
            (1..=BORNE_BASE_NOM).contains(&l.longueur_nom),
            "SIGMA_COURRIEL_NOM_LONGUEUR_MAX",
        )?;
        ok(
            l.taille_piece >= 1 && l.taille_pieces >= l.taille_piece,
            "SIGMA_COURRIEL_PIECES_TAILLE_MAX",
        )?;
        // Un message dont les pièces tiennent dans leurs bornes n'est jamais refusé pour sa seule
        // taille : base64 en lignes de 76 caractères (78/57), en-têtes et corps texte (ADR 0044
        // point 4).
        let minimum = l
            .taille_pieces
            .div_ceil(57)
            .checked_mul(78)
            .and_then(|n| n.checked_add(l.taille_entetes_message))
            .and_then(|n| n.checked_add(MARGE_CORPS))
            .ok_or(ErreurConfiguration::Invalide("SIGMA_COURRIEL_TAILLE_MAX"))?;
        ok(l.taille_message >= minimum, "SIGMA_COURRIEL_TAILLE_MAX")?;
        ok(
            self.vie >= time::Duration::HOUR && self.vie <= BORNE_BASE_VIE,
            "SIGMA_COURRIEL_ATTENTE_VIE_HEURES",
        )?;
        ok(
            self.plafond_adresse_heure >= 1,
            "SIGMA_COURRIEL_PLAFOND_ADRESSE_HEURE",
        )?;
        ok(
            self.plafond_dossier_jour >= 1,
            "SIGMA_COURRIEL_PLAFOND_DOSSIER_JOUR",
        )?;
        ok(
            self.plafond_expediteur_heure >= 1,
            "SIGMA_COURRIEL_PLAFOND_EXPEDITEUR_HEURE",
        )?;
        ok(
            self.plafond_traces_heure >= 1,
            "SIGMA_COURRIEL_PLAFOND_TRACES_HEURE",
        )?;
        ok(self.tentatives_max >= 1, "SIGMA_COURRIEL_TENTATIVES_MAX")?;
        ok(self.bail.is_positive(), "SIGMA_COURRIEL_BAIL_SECONDES")?;
        ok(self.lot >= 1, "SIGMA_COURRIEL_LOT")?;
        // Le délai d'analyse tient **dans** le bail : sinon un autre travailleur reprendrait le
        // message pendant qu'il s'analyse encore.
        ok(
            self.delai_analyse >= Duration::from_secs(1)
                && time::Duration::try_from(self.delai_analyse).is_ok_and(|d| d < self.bail),
            "SIGMA_COURRIEL_ANALYSE_DELAI_SECONDES",
        )?;
        Ok(())
    }
}

/// URL de la base du rôle `sigma_courriel` : contient un mot de passe, jamais affichée.
#[derive(Clone, PartialEq, Eq)]
pub struct UrlBaseCourriel(String);

impl UrlBaseCourriel {
    /// L'URL, pour ouvrir le pool.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for UrlBaseCourriel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UrlBaseCourriel(..)")
    }
}

/// Configuration de la réception : pool du rôle et réglages. Présente seulement si l'exploitant
/// a donné `SIGMA_URL_BASE_COURRIEL` (et le domaine des adresses).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationReception {
    /// URL du rôle `sigma_courriel`.
    pub url: UrlBaseCourriel,
    /// Réglages.
    pub reglages: ReglagesReception,
    /// Réglages du webhook (fenêtre d'horodatage, débits par source).
    pub webhook: ReglagesWebhook,
    /// Secrets HMAC du relais, lus dans des fichiers hors du dépôt. `None` : **la route du
    /// webhook n'existe pas** (404) ; la purge et le traitement tournent quand même (ils vident
    /// la file). `Debug` ne montre rien.
    pub secrets: Option<std::sync::Arc<SecretsRelais>>,
    /// Adresses du relais (plages CIDR, `SIGMA_COURRIEL_ADRESSES_RELAIS`), **obligatoire
    /// pour activer la route** (voir [`ConfigurationReception::route_active`]) : toute requête
    /// d'une autre source reçoit un refus uniforme avant même le débit et la lecture du corps.
    /// Vide : non configurée.
    pub adresses_relais: ListeReseaux,
    /// Abandon explicite de la liste du relais (`SIGMA_COURRIEL_RELAIS_SANS_LISTE=oui`) :
    /// développement et essais seulement.
    pub relais_sans_liste: bool,
}

impl ConfigurationReception {
    /// Refuse une liste du relais qui **recoupe** celle des mandataires de confiance : un en-tête
    /// d'adresse que la source du relais aurait pu emprunter au mandataire passerait alors la
    /// liste. Sans effet quand l'une des deux est vide.
    ///
    /// # Errors
    /// [`ErreurConfiguration::Invalide`] (`SIGMA_COURRIEL_ADRESSES_RELAIS`).
    pub fn verifier_mandataires(
        &self,
        mandataires: &ListeReseaux,
    ) -> Result<(), ErreurConfiguration> {
        if self.adresses_relais.recoupe(mandataires) {
            return Err(ErreurConfiguration::Invalide(
                "SIGMA_COURRIEL_ADRESSES_RELAIS (recoupe SIGMA_MANDATAIRES_CONFIANCE)",
            ));
        }
        Ok(())
    }

    /// La route du webhook est-elle montée ? Il faut le secret du relais **et** la liste de ses
    /// adresses (échec fermé : sans liste, une lecture lente de corps par quelques sources
    /// occuperait toutes les places), sauf abandon explicite. Le domaine des adresses est vérifié
    /// à la lecture de la configuration (réception active).
    #[must_use]
    pub fn route_active(&self) -> bool {
        self.secrets.is_some() && (!self.adresses_relais.est_vide() || self.relais_sans_liste)
    }
}

fn entier(
    env: &Environnement<'_>,
    nom: &'static str,
    bornes: std::ops::RangeInclusive<i64>,
) -> Result<Option<i64>, ErreurConfiguration> {
    env.facultative(nom)
        .map(|v| {
            v.trim()
                .parse::<i64>()
                .ok()
                .filter(|n| bornes.contains(n))
                .ok_or(ErreurConfiguration::Invalide(nom))
        })
        .transpose()
}

fn taille(
    env: &Environnement<'_>,
    nom: &'static str,
    bornes: std::ops::RangeInclusive<i64>,
) -> Result<Option<usize>, ErreurConfiguration> {
    entier(env, nom, bornes)?
        .map(|n| usize::try_from(n).map_err(|_| ErreurConfiguration::Invalide(nom)))
        .transpose()
}

/// Lit la configuration de la réception. `None` : `SIGMA_URL_BASE_COURRIEL` absente, **réception
/// inactive** (le dépôt par courriel n'a ni travailleur, ni purge, ni route). Active sans le domaine
/// des adresses (`depot_domaine`), ou avec un réglage hors bornes : refus de démarrer.
///
/// # Errors
/// [`ErreurConfiguration`] : réglage illisible, hors bornes ou incohérent.
pub fn configurer(
    env: &Environnement<'_>,
    taille_piece: usize,
    depot_domaine: Option<&str>,
) -> Result<Option<ConfigurationReception>, ErreurConfiguration> {
    // Chaque réglage est lu (donc validé) même quand la réception est inactive : une faute de
    // frappe ne dort pas jusqu'à l'activation.
    let mut r = ReglagesReception::pour(taille_piece);
    let borne = i64::try_from(BORNE_BASE_TAILLE_MESSAGE).unwrap_or(i64::MAX);
    if let Some(n) = taille(env, "SIGMA_COURRIEL_TAILLE_MAX", 1..=borne)? {
        r.limites.taille_message = n;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_PIECES_TAILLE_MAX", 1..=borne)? {
        r.limites.taille_pieces = n;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_PIECES_MAX", 1..=1_000)? {
        r.limites.pieces = n;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_PARTIES_MAX", 1..=1_000)? {
        r.limites.parties = n;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_NOM_LONGUEUR_MAX", 1..=255)? {
        r.limites.longueur_nom = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_ATTENTE_VIE_HEURES", 1..=168)? {
        r.vie = time::Duration::hours(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PLAFOND_ADRESSE_HEURE", 1..=100_000)? {
        r.plafond_adresse_heure = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PLAFOND_DOSSIER_JOUR", 1..=1_000_000)? {
        r.plafond_dossier_jour = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PLAFOND_EXPEDITEUR_HEURE", 1..=100_000)? {
        r.plafond_expediteur_heure = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PLAFOND_TRACES_HEURE", 1..=10_000)? {
        r.plafond_traces_heure = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_REJETER_ECHEC_EXPEDITEUR", 0..=1)? {
        r.rejeter_echec_expediteur = n == 1;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_TENTATIVES_MAX", 1..=50)? {
        r.tentatives_max = i32::try_from(n)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_COURRIEL_TENTATIVES_MAX"))?;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_BAIL_SECONDES", 30..=3_600)? {
        r.bail = time::Duration::seconds(n);
    }
    let secondes = |n: i64| Duration::from_secs(u64::try_from(n).unwrap_or(1));
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PERIODE_TRAITEMENT_SECONDES", 1..=3_600)? {
        r.periode_traitement = secondes(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_PERIODE_PURGE_SECONDES", 1..=3_600)? {
        r.periode_purge = secondes(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_ANALYSE_DELAI_SECONDES", 1..=600)? {
        r.delai_analyse = secondes(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_LOT", 1..=1_000)? {
        r.lot = n;
    }
    r.valider()?;
    let webhook = reglages_webhook(env)?;
    let adresses_relais = match env.facultative("SIGMA_COURRIEL_ADRESSES_RELAIS") {
        Some(liste) => ListeReseaux::lire(&liste)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_COURRIEL_ADRESSES_RELAIS"))?,
        None => ListeReseaux::default(),
    };
    // Valeur **stricte** : exactement `oui` (ni espaces, ni majuscules, ni valeur vide).
    let relais_sans_liste = match env.brute("SIGMA_COURRIEL_RELAIS_SANS_LISTE") {
        None => false,
        Some(v) if v == "oui" => true,
        Some(_) => {
            return Err(ErreurConfiguration::Invalide(
                "SIGMA_COURRIEL_RELAIS_SANS_LISTE",
            ));
        }
    };
    let secrets = secrets_du_relais(env)?;
    let Some(url) = env.facultative("SIGMA_URL_BASE_COURRIEL") else {
        // Un secret sans réception : le secret serait lu puis ignoré, la route absente sans
        // que l'exploitant le sache. Échec fermé, comme pour le secret précédent seul.
        if secrets.is_some() {
            return Err(ErreurConfiguration::Manquante("SIGMA_URL_BASE_COURRIEL"));
        }
        return Ok(None);
    };
    if depot_domaine.is_none() {
        // Réception sans adresse émissible : incohérent, échec fermé.
        return Err(ErreurConfiguration::Manquante(
            "SIGMA_COURRIEL_DEPOT_DOMAINE",
        ));
    }
    Ok(Some(ConfigurationReception {
        url: UrlBaseCourriel(url.trim().to_owned()),
        reglages: r,
        webhook,
        secrets,
        adresses_relais,
        relais_sans_liste,
    }))
}

/// Lit les réglages du webhook (valeurs de départ, bornes, cohérence).
fn reglages_webhook(env: &Environnement<'_>) -> Result<ReglagesWebhook, ErreurConfiguration> {
    let secondes = |n: i64| Duration::from_secs(u64::try_from(n).unwrap_or(1));
    let mut webhook = ReglagesWebhook::default();
    if let Some(n) = entier(env, "SIGMA_COURRIEL_FENETRE_HORODATAGE_SECONDES", 1..=3_600)? {
        webhook.fenetre_horodatage = time::Duration::seconds(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_DEBIT_REQUETES_MINUTE", 1..=1_000_000)? {
        webhook.debit_requetes_minute = u32::try_from(n)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_COURRIEL_DEBIT_REQUETES_MINUTE"))?;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_DEBIT_DEPOT_MINUTE", 1..=1_000_000)? {
        webhook.debit_depot_minute = u32::try_from(n)
            .map_err(|_| ErreurConfiguration::Invalide("SIGMA_COURRIEL_DEBIT_DEPOT_MINUTE"))?;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_LECTURES_SIMULTANEES", 1..=64)? {
        webhook.lectures_simultanees = n;
    }
    if let Some(n) = taille(env, "SIGMA_COURRIEL_LECTURES_PAR_SOURCE", 1..=64)? {
        webhook.lectures_par_source = n;
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_DELAI_CORPS_SECONDES", 1..=600)? {
        webhook.delai_corps = secondes(n);
    }
    if let Some(n) = entier(env, "SIGMA_COURRIEL_ATTENTE_TRAME_SECONDES", 1..=600)? {
        webhook.attente_trame = secondes(n);
    }
    if let Some(n) = entier(
        env,
        "SIGMA_COURRIEL_DEBIT_CORPS_MIN_OCTETS_SECONDE",
        1..=1_000_000_000,
    )? {
        webhook.debit_corps_min = u64::try_from(n).map_err(|_| {
            ErreurConfiguration::Invalide("SIGMA_COURRIEL_DEBIT_CORPS_MIN_OCTETS_SECONDE")
        })?;
    }
    webhook.valider()?;
    Ok(webhook)
}

/// Lit les fichiers des secrets du relais. Aucun : `None` (route absente). Le secret précédent
/// sans le courant, un fichier refusé ou deux secrets identiques : refus de démarrer (échec
/// fermé : jamais une route ouverte avec un secret douteux).
fn secrets_du_relais(
    env: &Environnement<'_>,
) -> Result<Option<std::sync::Arc<SecretsRelais>>, ErreurConfiguration> {
    const COURANT: &str = "SIGMA_COURRIEL_FICHIER_SECRET";
    const PRECEDENT: &str = "SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT";
    let lire = |nom: &'static str| {
        env.facultative(nom)
            .map(|chemin| {
                SecretRelais::lire_fichier(std::path::Path::new(chemin.trim()))
                    .map_err(|_| ErreurConfiguration::Invalide(nom))
            })
            .transpose()
    };
    let courant = lire(COURANT)?;
    let precedent = lire(PRECEDENT)?;
    match (courant, precedent) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(ErreurConfiguration::Manquante(COURANT)),
        (Some(c), p) => SecretsRelais::new(c, p)
            .map(|s| Some(std::sync::Arc::new(s)))
            .map_err(|_| ErreurConfiguration::Invalide(PRECEDENT)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIECE: usize = 20 * 1024 * 1024;

    fn lire(
        paires: &'static [(&'static str, &'static str)],
        domaine: Option<&str>,
    ) -> Result<Option<ConfigurationReception>, ErreurConfiguration> {
        let f = move |nom: &str| {
            paires
                .iter()
                .find(|(n, _)| *n == nom)
                .map(|(_, v)| (*v).to_owned())
        };
        configurer(&Environnement::new(&f), PIECE, domaine)
    }

    #[test]
    fn les_valeurs_de_depart_respectent_les_bornes_de_la_base() {
        assert_eq!(ReglagesReception::pour(PIECE).valider(), Ok(()));
    }

    #[test]
    fn sans_url_la_reception_est_inactive() {
        assert_eq!(lire(&[], Some("depot.exemple.invalid")), Ok(None));
    }

    #[test]
    fn avec_url_le_domaine_est_exige() {
        const URL: &[(&str, &str)] = &[("SIGMA_URL_BASE_COURRIEL", "postgres://x")];
        assert_eq!(
            lire(URL, None),
            Err(ErreurConfiguration::Manquante(
                "SIGMA_COURRIEL_DEPOT_DOMAINE"
            ))
        );
        let c = lire(URL, Some("depot.exemple.invalid")).unwrap().unwrap();
        assert_eq!(c.reglages, ReglagesReception::pour(PIECE));
        // Le mot de passe de l'URL ne sort pas dans `Debug`.
        assert!(!format!("{c:?}").contains("postgres"));
    }

    #[test]
    fn un_reglage_au_dessus_d_une_borne_dure_refuse_le_demarrage() {
        for (nom, valeur) in [
            ("SIGMA_COURRIEL_TAILLE_MAX", "67108865"),
            ("SIGMA_COURRIEL_PARTIES_MAX", "1001"),
            ("SIGMA_COURRIEL_PIECES_MAX", "1001"),
            ("SIGMA_COURRIEL_NOM_LONGUEUR_MAX", "256"),
            ("SIGMA_COURRIEL_ATTENTE_VIE_HEURES", "169"),
            ("SIGMA_COURRIEL_ATTENTE_VIE_HEURES", "0"),
            ("SIGMA_COURRIEL_REJETER_ECHEC_EXPEDITEUR", "oui"),
            ("SIGMA_COURRIEL_TENTATIVES_MAX", "x"),
        ] {
            let paires: &'static [(&str, &str)] = Box::leak(Box::new([(nom, valeur)]));
            assert_eq!(
                lire(paires, Some("d.exemple.invalid")),
                Err(ErreurConfiguration::Invalide(nom)),
                "{nom}={valeur}"
            );
        }
    }

    #[test]
    fn la_taille_du_message_couvre_les_pieces_en_base64() {
        // 28 Mio de pièces : 40 Mio ne suffisent plus quand le cumul passe à 40 Mio.
        let paires: &'static [(&str, &str)] = &[("SIGMA_COURRIEL_PIECES_TAILLE_MAX", "41943040")];
        assert_eq!(
            lire(paires, None),
            Err(ErreurConfiguration::Invalide("SIGMA_COURRIEL_TAILLE_MAX"))
        );
        // Un cumul inférieur à une pièce est incohérent.
        let paires: &'static [(&str, &str)] = &[("SIGMA_COURRIEL_PIECES_TAILLE_MAX", "1024")];
        assert_eq!(
            lire(paires, None),
            Err(ErreurConfiguration::Invalide(
                "SIGMA_COURRIEL_PIECES_TAILLE_MAX"
            ))
        );
    }

    #[test]
    fn la_formule_de_taille_minimale_est_exacte() {
        let mut r = ReglagesReception::pour(PIECE);
        let l = &mut r.limites;
        l.taille_pieces = 57 * 1000;
        l.taille_piece = 57 * 1000;
        let minimum = 78 * 1000 + l.taille_entetes_message + MARGE_CORPS;
        l.taille_message = minimum;
        assert_eq!(r.valider(), Ok(()));
        r.limites.taille_message = minimum - 1;
        assert!(r.valider().is_err());
    }

    #[test]
    fn chaque_reglage_invalide_porte_son_propre_nom() {
        type Regle = fn(&mut ReglagesReception);
        let cas: [(&str, Regle); 8] = [
            ("SIGMA_COURRIEL_PLAFOND_ADRESSE_HEURE", |r| {
                r.plafond_adresse_heure = 0;
            }),
            ("SIGMA_COURRIEL_PLAFOND_DOSSIER_JOUR", |r| {
                r.plafond_dossier_jour = 0;
            }),
            ("SIGMA_COURRIEL_PLAFOND_EXPEDITEUR_HEURE", |r| {
                r.plafond_expediteur_heure = 0;
            }),
            ("SIGMA_COURRIEL_PLAFOND_TRACES_HEURE", |r| {
                r.plafond_traces_heure = 0;
            }),
            ("SIGMA_COURRIEL_LOT", |r| r.lot = 0),
            ("SIGMA_COURRIEL_BAIL_SECONDES", |r| {
                r.bail = time::Duration::ZERO;
            }),
            // Un délai d'analyse qui ne tient pas dans le bail.
            ("SIGMA_COURRIEL_ANALYSE_DELAI_SECONDES", |r| {
                r.delai_analyse = Duration::from_secs(600);
                r.bail = time::Duration::seconds(30);
            }),
            ("SIGMA_COURRIEL_ANALYSE_DELAI_SECONDES", |r| {
                r.delai_analyse = Duration::ZERO;
            }),
        ];
        for (nom, regle) in cas {
            let mut r = ReglagesReception::pour(PIECE);
            regle(&mut r);
            assert_eq!(
                r.valider(),
                Err(ErreurConfiguration::Invalide(nom)),
                "{nom}"
            );
        }
    }

    #[cfg(unix)]
    mod secrets {
        use super::*;
        use base64ct::{Base64, Encoding};
        use std::os::unix::fs::PermissionsExt;

        /// Fichiers de secret tirés au vol, dans un répertoire temporaire supprimé à la fin.
        struct Fichiers(std::path::PathBuf);

        impl Fichiers {
            fn nouveau() -> Self {
                let d = std::env::temp_dir().join(format!("sigma-cfg-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir(&d).unwrap();
                Self(d)
            }

            fn ecrire(&self, nom: &str, octets: &[u8], mode: u32) -> String {
                let c = self.0.join(nom);
                std::fs::write(&c, Base64::encode_string(octets)).unwrap();
                std::fs::set_permissions(&c, std::fs::Permissions::from_mode(mode)).unwrap();
                c.to_str().unwrap().to_owned()
            }
        }

        impl Drop for Fichiers {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn lire_avec(
            variables: Vec<(&'static str, String)>,
        ) -> Result<Option<ConfigurationReception>, ErreurConfiguration> {
            let f = move |nom: &str| {
                variables
                    .iter()
                    .find(|(n, _)| *n == nom)
                    .map(|(_, v)| v.clone())
            };
            configurer(&Environnement::new(&f), PIECE, Some("d.exemple.invalid"))
        }

        const URL: (&str, &str) = ("SIGMA_URL_BASE_COURRIEL", "postgres://x");

        #[test]
        fn sans_fichier_de_secret_la_route_est_absente() {
            let c = lire_avec(vec![(URL.0, URL.1.to_owned())]).unwrap().unwrap();
            assert!(c.secrets.is_none());
        }

        #[test]
        fn le_secret_courant_et_le_precedent_sont_lus_sans_fuite() {
            let f = Fichiers::nouveau();
            let courant = f.ecrire("c", &[0x41; 32], 0o600);
            let ancien = f.ecrire("p", &[0x42; 32], 0o400);
            let c = lire_avec(vec![
                (URL.0, URL.1.to_owned()),
                ("SIGMA_COURRIEL_FICHIER_SECRET", courant),
                ("SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT", ancien),
            ])
            .unwrap()
            .unwrap();
            assert!(c.secrets.is_some());
            let t = format!("{c:?} {c:#?}");
            assert!(!t.contains("QUFB") && !t.contains("[65"), "{t}");
        }

        #[test]
        fn un_secret_sans_reception_refuse_le_demarrage() {
            let f = Fichiers::nouveau();
            let bon = f.ecrire("bon", &[1; 32], 0o600);
            // Le secret serait lu puis ignoré (route absente à l'insu de l'exploitant).
            assert_eq!(
                lire_avec(vec![("SIGMA_COURRIEL_FICHIER_SECRET", bon)]),
                Err(ErreurConfiguration::Manquante("SIGMA_URL_BASE_COURRIEL"))
            );
            // Ni secret ni réception : inactive, sans erreur.
            assert_eq!(lire_avec(vec![]).unwrap().map(|_| ()), None);
        }

        #[test]
        fn la_route_exige_la_liste_du_relais_sauf_abandon_explicite() {
            let f = Fichiers::nouveau();
            let secret = f.ecrire("s", &[7; 32], 0o600);
            let base = || {
                vec![
                    (URL.0, URL.1.to_owned()),
                    ("SIGMA_COURRIEL_FICHIER_SECRET", secret.clone()),
                ]
            };
            let avec = |nom: &'static str, v: &str| {
                let mut p = base();
                p.push((nom, v.to_owned()));
                lire_avec(p).unwrap().unwrap()
            };
            // Secret seul : la route est absente (échec fermé).
            let sans = lire_avec(base()).unwrap().unwrap();
            assert!(sans.secrets.is_some());
            assert!(!sans.route_active());
            // Avec la liste : active.
            assert!(avec("SIGMA_COURRIEL_ADRESSES_RELAIS", "192.0.2.0/24").route_active());
            // Abandon explicite, valeur stricte : active sans liste.
            let abandon = avec("SIGMA_COURRIEL_RELAIS_SANS_LISTE", "oui");
            assert!(abandon.relais_sans_liste && abandon.route_active());
            // Toute autre valeur refuse le démarrage (pas de « 1 », « true », « OUI », « non »).
            for v in ["1", "true", "OUI", "non", "oui oui", " oui ", "oui\n", ""] {
                let mut p = base();
                p.push(("SIGMA_COURRIEL_RELAIS_SANS_LISTE", v.to_owned()));
                assert_eq!(
                    lire_avec(p).map(|_| ()),
                    Err(ErreurConfiguration::Invalide(
                        "SIGMA_COURRIEL_RELAIS_SANS_LISTE"
                    )),
                    "{v:?}"
                );
            }
            // Mandataires de confiance recoupant la liste du relais : refus.
            let c = avec("SIGMA_COURRIEL_ADRESSES_RELAIS", "10.0.0.0/8");
            let mandataires = |t: &str| ListeReseaux::lire(t).unwrap();
            assert!(c.verifier_mandataires(&ListeReseaux::default()).is_ok());
            assert!(c.verifier_mandataires(&mandataires("192.0.2.0/24")).is_ok());
            assert!(c.verifier_mandataires(&mandataires("10.1.0.0/16")).is_err());
            // Sans secret, l'abandon n'active rien.
            let c = lire_avec(vec![
                (URL.0, URL.1.to_owned()),
                ("SIGMA_COURRIEL_RELAIS_SANS_LISTE", "oui".to_owned()),
            ])
            .unwrap()
            .unwrap();
            assert!(!c.route_active());
        }

        #[test]
        fn les_adresses_du_relais_sont_validees() {
            let c = lire_avec(vec![(URL.0, URL.1.to_owned())]).unwrap().unwrap();
            assert!(c.adresses_relais.est_vide());
            let c = lire_avec(vec![
                (URL.0, URL.1.to_owned()),
                (
                    "SIGMA_COURRIEL_ADRESSES_RELAIS",
                    "192.0.2.0/24, 2001:db8::/32".to_owned(),
                ),
            ])
            .unwrap()
            .unwrap();
            assert!(c.adresses_relais.contient("192.0.2.5".parse().unwrap()));
            assert_eq!(
                lire_avec(vec![
                    (URL.0, URL.1.to_owned()),
                    ("SIGMA_COURRIEL_ADRESSES_RELAIS", "pas-une-plage".to_owned()),
                ])
                .map(|_| ()),
                Err(ErreurConfiguration::Invalide(
                    "SIGMA_COURRIEL_ADRESSES_RELAIS"
                ))
            );
        }

        #[test]
        fn un_secret_sur_plusieurs_lignes_ou_trop_long_est_refuse() {
            let f = Fichiers::nouveau();
            let var = |chemin: String| {
                vec![
                    (URL.0, URL.1.to_owned()),
                    ("SIGMA_COURRIEL_FICHIER_SECRET", chemin),
                ]
            };
            let attendu = Err(ErreurConfiguration::Invalide(
                "SIGMA_COURRIEL_FICHIER_SECRET",
            ));
            // Base64 coupé en lignes (`openssl rand -base64 96`) : refusé, jamais tronqué.
            let coupe = f.0.join("coupe");
            std::fs::write(
                &coupe,
                format!("{}\n{}\n", "QUJD".repeat(16), "QUJD".repeat(16)),
            )
            .unwrap();
            std::fs::set_permissions(&coupe, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(
                lire_avec(var(coupe.to_str().unwrap().to_owned())).map(|_| ()),
                attendu
            );
            // Fichier démesuré : lu au plus 2 049 octets, refusé.
            let long = f.0.join("long");
            std::fs::write(&long, "A".repeat(10_000_000)).unwrap();
            std::fs::set_permissions(&long, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(
                lire_avec(var(long.to_str().unwrap().to_owned())).map(|_| ()),
                attendu
            );
            // Une seule ligne, avec retour à la ligne final : accepté.
            let une = f.0.join("une");
            std::fs::write(&une, format!("{}\n", "QUJD".repeat(16))).unwrap();
            std::fs::set_permissions(&une, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert!(lire_avec(var(une.to_str().unwrap().to_owned())).is_ok());
        }

        #[test]
        fn un_secret_douteux_refuse_le_demarrage_sans_citer_sa_valeur() {
            let f = Fichiers::nouveau();
            let bon = f.ecrire("bon", &[1; 32], 0o600);
            let ouvert = f.ecrire("ouvert", &[2; 32], 0o644);
            let court = f.ecrire("court", &[3; 16], 0o600);
            let var = |nom: &'static str, v: String| vec![(URL.0, URL.1.to_owned()), (nom, v)];
            assert_eq!(
                lire_avec(var("SIGMA_COURRIEL_FICHIER_SECRET", ouvert)),
                Err(ErreurConfiguration::Invalide(
                    "SIGMA_COURRIEL_FICHIER_SECRET"
                ))
            );
            assert_eq!(
                lire_avec(var("SIGMA_COURRIEL_FICHIER_SECRET", court)),
                Err(ErreurConfiguration::Invalide(
                    "SIGMA_COURRIEL_FICHIER_SECRET"
                ))
            );
            assert_eq!(
                lire_avec(var(
                    "SIGMA_COURRIEL_FICHIER_SECRET",
                    "/inexistant/x".to_owned()
                )),
                Err(ErreurConfiguration::Invalide(
                    "SIGMA_COURRIEL_FICHIER_SECRET"
                ))
            );
            // Le secret précédent seul : incohérent (rien à faire tourner), refusé.
            assert_eq!(
                lire_avec(var("SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT", bon.clone())),
                Err(ErreurConfiguration::Manquante(
                    "SIGMA_COURRIEL_FICHIER_SECRET"
                ))
            );
            // Deux secrets identiques : la rotation ne se vérifierait plus.
            assert_eq!(
                lire_avec(vec![
                    (URL.0, URL.1.to_owned()),
                    ("SIGMA_COURRIEL_FICHIER_SECRET", bon.clone()),
                    ("SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT", bon),
                ]),
                Err(ErreurConfiguration::Invalide(
                    "SIGMA_COURRIEL_FICHIER_SECRET_PRECEDENT"
                ))
            );
        }
    }

    #[test]
    fn les_reglages_du_webhook_ont_chacun_leur_nom_d_erreur() {
        type Regle = fn(&mut ReglagesWebhook);
        let cas: [(&str, Regle); 8] = [
            ("SIGMA_COURRIEL_FENETRE_HORODATAGE_SECONDES", |r| {
                r.fenetre_horodatage = time::Duration::ZERO;
            }),
            ("SIGMA_COURRIEL_DEBIT_REQUETES_MINUTE", |r| {
                r.debit_requetes_minute = 0;
            }),
            // Un débit de messages au-dessus de celui des requêtes ne limiterait rien.
            ("SIGMA_COURRIEL_DEBIT_DEPOT_MINUTE", |r| {
                r.debit_depot_minute = r.debit_requetes_minute + 1;
            }),
            ("SIGMA_COURRIEL_LECTURES_SIMULTANEES", |r| {
                r.lectures_simultanees = 0;
            }),
            ("SIGMA_COURRIEL_DELAI_CORPS_SECONDES", |r| {
                r.delai_corps = Duration::ZERO;
            }),
            // Par source : au moins une, au plus le total.
            ("SIGMA_COURRIEL_LECTURES_PAR_SOURCE", |r| {
                r.lectures_par_source = r.lectures_simultanees + 1;
            }),
            ("SIGMA_COURRIEL_ATTENTE_TRAME_SECONDES", |r| {
                r.attente_trame = r.delai_corps + Duration::from_secs(1);
            }),
            ("SIGMA_COURRIEL_DEBIT_CORPS_MIN_OCTETS_SECONDE", |r| {
                r.debit_corps_min = 0;
            }),
        ];
        for (nom, regle) in cas {
            let mut r = ReglagesWebhook::default();
            regle(&mut r);
            assert_eq!(
                r.valider(),
                Err(ErreurConfiguration::Invalide(nom)),
                "{nom}"
            );
        }
    }
}
