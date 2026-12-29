//! Serveur applicatif de Sigma Books.
//!
//! Minimal : configuration lue dans l'environnement (refus de démarrer si elle est incomplète),
//! politiques Cedar chargées et validées, pools du rôle applicatif et du rôle de lecture
//! d'audit (refus d'un rôle trop privilégié), puis service HTTP jusqu'à `Ctrl-C`.
//! Authentification : sessions lues dans PostgreSQL ([`AuthentificationSession`], ADR 0012) ;
//! aucune autre n'est sélectionnable.

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::sync::Arc;

use api::base::{ReglagesPool, ouvrir_pool_application, ouvrir_pool_lecture_audit};
use api::horodatage::ClientHorodatage;
use api::horodatage::tache::Travailleur;
use api::pieces::Pieces;
use api::pieces::s3::StockageS3;
use api::serveur::config::Configuration;
use api::serveur::{
    Application, AuthentificationSession, HorlogeSysteme, journal, routeur, servir,
};
use authz::Autorisation;
use tokio::net::TcpListener;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[tokio::main]
async fn main() -> ExitCode {
    // Une panique (capturée par le serveur : 500 uniforme) ne recopie pas son message, qui
    // pourrait citer des données (F2.11) : seul son emplacement dans le code est écrit.
    std::panic::set_hook(Box::new(|info| {
        let lieu = info
            .location()
            .map_or_else(String::new, |l| format!(" ({}:{})", l.file(), l.line()));
        eprintln!("api : panique{lieu}");
    }));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_target(false))
        .with(journal::filtre())
        .init();
    match demarrer().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("api : {message}");
            ExitCode::FAILURE
        }
    }
}

/// Commande d'administration de l'instance (`api creer-cabinet`, `api reinitialiser-acces`) :
/// elle ne lit que la base et l'origine publique, puis rend la main sans démarrer le serveur.
async fn commande(commande: api::instance::Commande) -> Result<(), String> {
    let env = |nom: &str| std::env::var(nom).ok().filter(|v| !v.trim().is_empty());
    let url = env("SIGMA_URL_BASE_APPLICATION").ok_or("SIGMA_URL_BASE_APPLICATION absente")?;
    let origine = env("SIGMA_ORIGINE").ok_or("SIGMA_ORIGINE absente")?;
    let pool = ouvrir_pool_application(&url, ReglagesPool::default())
        .await
        .map_err(|e| format!("base de données : {e}"))?;
    let par_courriel = env("SIGMA_SMTP_HOTE").is_some();
    let sortie = api::instance::executer(
        &pool,
        &commande,
        &origine,
        time::OffsetDateTime::now_utc(),
        par_courriel,
    )
    .await
    .map_err(|e| e.to_string())?;
    for ligne in sortie.lignes {
        println!("{ligne}");
    }
    Ok(())
}

/// Lettrage automatique par événements (L3) : application des règles du dossier par la file de
/// tâches, acteur « système » ; sans effet si l'instance le désactive.
fn lancer_lettrage(
    pool: sqlx::PgPool,
    reglages: api::serveur::routes::lettrage::evenements::ReglagesEvenements,
) -> Option<tokio::task::JoinHandle<()>> {
    if reglages.actif {
        let applicateur = api::serveur::routes::lettrage::evenements::Applicateur::new(
            pool,
            Arc::new(HorlogeSysteme),
            reglages,
        );
        Some(tokio::spawn(async move { applicateur.superviser().await }))
    } else {
        tracing::warn!(
            target: journal::CIBLE,
            "lettrage automatique par événements désactivé (SIGMA_LETTRAGE_EVENEMENTS_ACTIF=false)"
        );
        None
    }
}

/// Pipeline d'analyse des pièces (L4 PR 4) : contrôles de démarrage, puis boucle du superviseur.
/// Désactivé, ou refusé (journal d'erreur, code stable) : aucune boucle, aucune analyse planifiée.
async fn demarrer_analyse(
    config: &Configuration,
    pool: &sqlx::PgPool,
    stockage: &Arc<dyn api::pieces::Stockage>,
    derives: Option<Arc<dyn api::pieces::StockageDerives>>,
    pieces: &Pieces,
    suite_ia: bool,
) -> Option<tokio::task::JoinHandle<()>> {
    let Some(analyse) = &config.analyse else {
        tracing::info!(
            target: journal::CIBLE,
            "analyse des pièces désactivée (SIGMA_ANALYSE_ACTIVE) : traitement manuel"
        );
        return None;
    };
    let Ok(bac) =
        api::superviseur::bac_a_sable::BacASable::new(analyse.binaire.clone(), analyse.limites)
    else {
        tracing::error!(
            target: journal::CIBLE,
            erreur = "bac_a_sable",
            "analyse des pièces : configuration du bac à sable refusée, pipeline arrêté"
        );
        return None;
    };
    // Antivirus `clamd` (composant séparé et confiné) et compartiment des dérivés : le pipeline ne
    // démarre pas sans eux, comme sans bac à sable (ADR 0035 point 3).
    let horloge = Arc::new(HorlogeSysteme);
    let antivirus: Arc<dyn api::superviseur::antivirus::Antivirus> = Arc::new(
        api::superviseur::clamav::Clamav::new(analyse.antivirus.clone(), horloge.clone()),
    );
    match api::superviseur::demarrer(
        pool.clone(),
        Arc::clone(stockage),
        derives,
        bac,
        Some(antivirus),
        horloge,
        analyse.reglages,
    )
    .await
    {
        Ok(superviseur) => {
            let superviseur = superviseur.avec_suite_ia(suite_ia);
            pieces.activer_analyse();
            tracing::info!(target: journal::CIBLE, "analyse des pièces démarrée");
            Some(tokio::spawn(async move { superviseur.superviser().await }))
        }
        Err(refus) => {
            tracing::error!(
                target: journal::CIBLE,
                erreur = "analyse_refusee",
                "{refus}"
            );
            None
        }
    }
}

/// Démarre la réception du courriel : la purge, puis le traitement si l'analyse des pièces tourne.
/// Le traitement a **sa propre** instance de [`Pieces`], dont l'analyse n'est déclarée active que
/// si le pipeline d'analyse tourne : sans bac à sable, aucun message n'est traité (ils attendent,
/// puis la purge les abandonne à l'échéance).
async fn demarrer_reception_courriel(
    reception: &api::reception_courriel::config::ConfigurationReception,
    pool_application: &sqlx::PgPool,
    stockage: &Arc<dyn api::pieces::Stockage>,
    config: &Configuration,
    autorisation: &Arc<Autorisation>,
    analyse_active: bool,
) -> Result<(Vec<tokio::task::JoinHandle<()>>, sqlx::PgPool), String> {
    use api::reception_courriel::{Composants, Purgeur, Traiteur};
    let pool = api::base::reception_courriel::ouvrir_pool_courriel(
        reception.url.as_str(),
        ReglagesPool::default(),
    )
    .await
    .map_err(|e| format!("base de données (courriel) : {e}"))?;
    let horloge: Arc<dyn api::serveur::session::Horloge> = Arc::new(HorlogeSysteme);
    let purgeur = Purgeur::nouveau(
        pool.clone(),
        pool_application,
        Arc::clone(&horloge),
        reception.reglages,
    )
    .await
    .map_err(|e| format!("courriel : {e}"))?;
    let pool_webhook = pool.clone();
    let mut boucles = vec![tokio::spawn(async move { purgeur.superviser().await })];
    if analyse_active {
        let pieces = Pieces::new(Arc::clone(stockage), config.pieces.reglages);
        pieces.activer_analyse();
        let traiteur = Traiteur::nouveau(Composants {
            pool,
            pool_application: pool_application.clone(),
            pieces: Arc::new(pieces),
            registre: Arc::new(fiscal::Registre::officiel().map_err(|e| e.to_string())?),
            autorisation: Arc::clone(autorisation),
            horloge,
            reglages: reception.reglages,
        })
        .await
        .map_err(|e| format!("courriel : {e}"))?;
        boucles.push(tokio::spawn(async move { traiteur.superviser().await }));
    } else {
        tracing::warn!(
            target: journal::CIBLE,
            "réception du courriel : analyse des pièces inactive, aucun message n'est traité"
        );
    }
    Ok((boucles, pool_webhook))
}

/// Compartiment des dérivés de l'analyse (partagé par le superviseur et le pipeline d'extraction).
fn derives_de_l_analyse(config: &Configuration) -> Option<Arc<dyn api::pieces::StockageDerives>> {
    let analyse = config.analyse.as_ref()?;
    api::pieces::derives::StockageDerivesS3::new(analyse.derives.clone())
        .ok()
        .map(|d| Arc::new(d) as Arc<dyn api::pieces::StockageDerives>)
}

/// Pipeline d'extraction (L4 PR 8) : classification, extraction, repli manuel. **Échoue fermé** :
/// sans IA activée, sans URL du rôle `sigma_ia`, sans dérivés, sans utilisateur technique ou avec
/// un rôle trop privilégié, aucune boucle ne démarre et aucune tâche d'étape n'est planifiée (la
/// pièce reste `analysee`). Rend le pipeline prêt ; le binaire lance sa boucle après avoir branché
/// la planification dans le superviseur.
async fn preparer_extraction(
    config: &Configuration,
    pool: &sqlx::PgPool,
    autorisation: &Arc<Autorisation>,
    derives: Option<&Arc<dyn api::pieces::StockageDerives>>,
) -> Option<api::extraction::Pipeline<api::ia::fournisseur::FournisseurHttp>> {
    use api::base::acteur_ia::{FonctionTechnique, ouvrir_pool_ia, utilisateur_technique};
    let (Some(ia), Some(extraction)) = (&config.ia, &config.extraction) else {
        tracing::info!(
            target: journal::CIBLE,
            "extraction des pièces par l'IA désactivée (SIGMA_IA_ACTIVEE, SIGMA_URL_BASE_IA)"
        );
        return None;
    };
    // Seuils de qualité d'image plus permissifs que les valeurs de départ (ADR 0039, amendement de
    // la PR 4d-2) : acceptés (au-dessus des planchers), jamais silencieux. Code constant, aucune
    // valeur journalisée.
    if extraction.seuils_qualite.plus_permissifs_que_de_depart() {
        tracing::warn!(
            target: journal::CIBLE,
            code = "seuils_qualite_image_permissifs",
            "qualité d'image : au moins un seuil SIGMA_QUALITE_IMAGE_* est plus permissif que la valeur de départ, « élevé » devient plus facile"
        );
    }
    let refus = |code: &'static str| {
        tracing::error!(
            target: journal::CIBLE,
            erreur = code,
            "extraction des pièces : démarrage refusé, pipeline arrêté"
        );
    };
    let Some(derives) = derives else {
        refus("derives_absents");
        return None;
    };
    let Ok(pool_ia) =
        ouvrir_pool_ia(extraction.url_base_ia.as_str(), ReglagesPool::default()).await
    else {
        refus("role_ia");
        return None;
    };
    let Ok(Some(agent)) = utilisateur_technique(pool, FonctionTechnique::Ia).await else {
        refus("utilisateur_technique");
        return None;
    };
    let (Ok(registre), Ok(protection), Ok(client), Ok(referentiel), Ok(donnees)) = (
        fiscal::Registre::officiel(),
        fiscal::RegistreProtection::officiel(),
        api::ia::http::ClientHttps::avec_certificats_systeme(),
        syscohada::Referentiel::officiel(),
        api::imputation::Donnees::officielles(),
    ) else {
        refus("donnees_embarquees");
        return None;
    };
    let tolerance = referentiel
        .parametres_ia()
        .map_or(compta_core::controles_piece::Tolerance::NULLE, |p| {
            api::extraction::tolerance_du_pack(&p)
        });
    let horloge: Arc<dyn api::serveur::session::Horloge> = Arc::new(HorlogeSysteme);
    let config_ia = Arc::new(ia.clone());
    let service = api::ia::service::ServiceIa::http(
        Arc::clone(&config_ia),
        pool.clone(),
        Arc::new(protection),
        Arc::clone(&horloge),
        &client,
    );
    tracing::info!(target: journal::CIBLE, "extraction des pièces par l'IA démarrée");
    Some(api::extraction::Pipeline::new(
        api::extraction::Composants {
            pool: pool.clone(),
            pool_ia,
            autorisation: Arc::clone(autorisation),
            agent,
            service,
            config_ia,
            derives: Arc::clone(derives),
            registre: Arc::new(registre),
            donnees: Arc::new(donnees),
            tolerance,
            limites: extraction.limites,
            horloge,
            reglages: extraction.reglages,
            seuils_qualite: extraction.seuils_qualite,
            bornes_motif: api::serveur::routes::releves::ReglagesReleves::default().bornes_motif,
        },
    ))
}

#[allow(clippy::too_many_lines)] // Composition du binaire : une ligne par module démarré.
async fn demarrer() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(c) = api::instance::lire_commande(&arguments).map_err(|e| e.to_string())? {
        return commande(c).await;
    }
    let config = Configuration::depuis_environnement().map_err(|e| e.to_string())?;
    let autorisation = Arc::new(Autorisation::charger().map_err(|e| e.to_string())?);
    // Référentiel officiel copié dans chaque nouveau dossier (voie comptabilité, PR 11) :
    // invalide, le serveur ne démarre pas.
    api::base::referentiel::Modele::officiel().map_err(|e| e.to_string())?;
    // Socle et paquets de pays des paramètres fiscaux (ADR 0030) : invalides, le serveur ne
    // démarre pas.
    fiscal::Registre::officiel().map_err(|e| e.to_string())?;
    // Le message d'une erreur de connexion ne cite pas l'URL (ni son mot de passe).
    let pool = ouvrir_pool_application(&config.base.url_application, ReglagesPool::default())
        .await
        .map_err(|e| format!("base de données : {e}"))?;
    let pool_lecture_audit =
        ouvrir_pool_lecture_audit(&config.base.url_lecture_audit, ReglagesPool::default())
            .await
            .map_err(|e| format!("base de données (lecture d'audit) : {e}"))?;
    // Voie intégrité et horodatage (PR 15) : tâche quotidienne de la file, dans ce processus
    // (ADR 0010). Les ancres de confiance sont intégrées ; refus de démarrer si elles sont
    // illisibles ou si aucune autorité n'est configurée.
    let ancres = integrite::horodatage::ancres_par_defaut().map_err(|e| e.to_string())?;
    let client = ClientHorodatage::new(
        config.autorites_horodatage.clone(),
        ancres,
        api::horodatage::Limites::default(),
    )
    .map_err(|e| e.to_string())?;
    let pool_expediteur = pool.clone();
    let pool_surveillant = pool.clone();
    let pool_lettrage = pool.clone();
    let pool_analyse = pool.clone();
    let pool_courriel = pool.clone();
    let travailleur = Travailleur::new(
        pool.clone(),
        Arc::new(client),
        Arc::new(HorlogeSysteme),
        api::horodatage::tache::Reglages::default(),
    );
    let authentification = AuthentificationSession::new(
        pool.clone(),
        Arc::new(HorlogeSysteme),
        config.reglages.sessions,
    );
    let application = Application::new(
        pool,
        pool_lecture_audit,
        autorisation.clone(),
        Arc::new(authentification),
        config.reglages.clone(),
    );
    // Voie pièces (PR 12) : stockage objet WORM obligatoire, vérifié avant de servir
    // (ADR 0015). Le binaire ne connaît que le stockage S3.
    let stockage = StockageS3::new(config.pieces.s3.clone()).map_err(|e| e.to_string())?;
    stockage
        .verifier_worm()
        .await
        .map_err(|e| format!("pièces : {e} ; le serveur refuse de démarrer (ADR 0015)"))?;
    let stockage: Arc<dyn api::pieces::Stockage> = Arc::new(stockage);
    let pieces = Pieces::new(Arc::clone(&stockage), config.pieces.reglages);
    // Visionneuse (L4 PR 16a-3) : le serveur HTTP ne reçoit que la **lecture** des dérivés, avec
    // les identifiants de lecture seule s'ils sont configurés (jamais le dépôt ni la purge).
    if let Some(analyse) = &config.analyse {
        if let Ok(lecture) =
            api::pieces::derives::StockageDerivesS3::new(analyse.derives_lecture.clone())
        {
            // Taille maximale d'une page : celle du message du bac à sable (validée au chargement).
            let taille_max = usize::try_from(analyse.limites.taille_sortie).unwrap_or(usize::MAX);
            // Une seule fois, avant de servir : le rejeu est impossible, le résultat est sans objet.
            let _ = pieces.brancher_derives(Arc::new(lecture), taille_max);
            if !analyse.derives_lecture_dediee {
                tracing::warn!(
                    target: journal::CIBLE,
                    code = "derives_lecture_non_dediee",
                    "visionneuse : SIGMA_DERIVES_S3_LECTURE_CLE absente, le serveur HTTP lit les dérivés avec les identifiants du superviseur (écriture et suppression comprises) ; en production, poser des identifiants en lecture seule"
                );
            }
        } else {
            tracing::error!(
                target: journal::CIBLE,
                erreur = "derives_lecture",
                "visionneuse : lecture des dérivés refusée, aucune image ne sera servie"
            );
        }
    }
    // Voie L4, traitement des pièces (PR 4) : le pipeline est optionnel et **échoue fermé**
    // (ADR 0035 point 3). Sans bac à sable qui se confine, sans antivirus, il ne démarre pas :
    // aucune analyse n'est planifiée, les pièces restent en traitement manuel, l'instance démarre.
    let derives = derives_de_l_analyse(&config);
    let extraction =
        preparer_extraction(&config, &pool_analyse, &autorisation, derives.as_ref()).await;
    let boucle_analyse = demarrer_analyse(
        &config,
        &pool_analyse,
        &stockage,
        derives,
        &pieces,
        extraction.is_some(),
    )
    .await;
    // Sans analyse (refusée, désactivée), aucune pièce n'atteint `analysee` : pas de boucle
    // d'extraction non plus.
    let boucle_extraction = match (&boucle_analyse, extraction) {
        (Some(_), Some(pipeline)) => Some(tokio::spawn(async move { pipeline.superviser().await })),
        _ => None,
    };
    if application.brancher_pieces(pieces).is_err() {
        return Err("pièces : service déjà branché".to_owned());
    }
    // Portail client (L4 PR 13a, ADR 0042) : pool du rôle `sigma_portail`, distinct, contrôlé à
    // l'ouverture. Configuré mais refusé : le serveur ne démarre pas (échec fermé). Non
    // configuré : portail inactif.
    if let Some(url) = &config.url_portail {
        let pool_portail =
            api::base::portail::ouvrir_pool_portail(url.as_str(), ReglagesPool::default())
                .await
                .map_err(|e| format!("base de données (portail) : {e}"))?;
        if application.brancher_portail(pool_portail).is_err() {
            return Err("portail : pool déjà branché".to_owned());
        }
    } else {
        tracing::warn!(
            target: journal::CIBLE,
            "portail client désactivé (SIGMA_URL_BASE_PORTAIL absente)"
        );
    }
    // Réception du courriel (L4 PR 14b-2b) : pool du rôle `sigma_courriel`, contrôlé à l'ouverture
    // (échec fermé). La purge démarre **toujours** avec la réception, indépendante du traitement
    // (qui, lui, n'a de sens qu'avec le pipeline d'analyse). Non configurée : réception inactive.
    let boucles_courriel = if let Some(reception) = config.reception_courriel.clone() {
        let (boucles, pool) = demarrer_reception_courriel(
            &reception,
            &pool_courriel,
            &stockage,
            &config,
            &autorisation,
            boucle_analyse.is_some(),
        )
        .await?;
        // Un mandataire de confiance ne doit pas pouvoir se faire passer pour le relais.
        reception
            .verifier_mandataires(&config.reglages.mandataires_confiance)
            .map_err(|e| format!("configuration du courriel : {e}"))?;
        // La route du webhook n'existe que si TOUTE la configuration est présente : la réception
        // (donc la purge, déjà démarrée), le domaine des adresses, le secret du relais **et la
        // liste de ses adresses** (ou son abandon explicite : développement et essais). Sinon : 404.
        if let (true, Some(secrets), Some(domaine)) = (
            reception.route_active(),
            &reception.secrets,
            &config.reglages.depot_courriel.domaine,
        ) {
            let webhook = api::reception_courriel::webhook::Webhook::nouveau(
                api::reception_courriel::webhook::Composants {
                    pool,
                    horloge: Arc::new(HorlogeSysteme),
                    reglages: reception.reglages,
                    webhook: reception.webhook,
                    secrets: Arc::clone(secrets),
                    domaine: domaine.clone(),
                    en_tete_adresse_client: config.reglages.en_tete_adresse_client.clone(),
                    mandataires_confiance: config.reglages.mandataires_confiance.clone(),
                    adresses_relais: reception.adresses_relais.clone(),
                },
            );
            if application.brancher_webhook_courriel(webhook).is_err() {
                return Err("webhook du courriel : déjà branché".to_owned());
            }
            tracing::info!(
                target: journal::CIBLE,
                rotation = reception.secrets.as_ref().is_some_and(|s| s.a_un_precedent()),
                liste_du_relais = !reception.adresses_relais.est_vide(),
                "webhook du courriel actif"
            );
            if reception.adresses_relais.est_vide() {
                tracing::warn!(
                    target: journal::CIBLE,
                    "webhook du courriel actif SANS liste des adresses du relais (SIGMA_COURRIEL_RELAIS_SANS_LISTE=oui) : développement et essais seulement, une lecture lente de corps peut occuper toutes les places"
                );
            }
            if config.reglages.en_tete_adresse_client.is_some()
                && config.reglages.mandataires_confiance.est_vide()
            {
                tracing::warn!(
                    target: journal::CIBLE,
                    "en-tête d'adresse du client cru de tout pair : SIGMA_MANDATAIRES_CONFIANCE absente (l'API ne doit écouter que derrière le mandataire)"
                );
            }
            if boucle_analyse.is_none() {
                tracing::warn!(
                    target: journal::CIBLE,
                    "webhook du courriel actif sans analyse des pièces : les messages reçus seront abandonnés à l'échéance"
                );
            }
        } else if reception.secrets.is_some() {
            // Secret présent, liste du relais absente : échec fermé, et l'exploitant le sait.
            tracing::warn!(
                target: journal::CIBLE,
                "webhook du courriel désactivé : SIGMA_COURRIEL_ADRESSES_RELAIS absente (liste des adresses du relais obligatoire ; abandon explicite : SIGMA_COURRIEL_RELAIS_SANS_LISTE=oui, développement et essais seulement) : route absente"
            );
        } else {
            tracing::warn!(
                target: journal::CIBLE,
                "webhook du courriel désactivé (SIGMA_COURRIEL_FICHIER_SECRET absente) : route absente"
            );
        }
        Some(boucles)
    } else {
        tracing::warn!(
            target: journal::CIBLE,
            "réception du courriel désactivée (SIGMA_URL_BASE_COURRIEL absente)"
        );
        None
    };
    let routeur = routeur(&application);
    let ecouteur = TcpListener::bind(config.adresse_ecoute)
        .await
        .map_err(|e| format!("écoute impossible : {e}"))?;
    tracing::info!(
        target: journal::CIBLE,
        adresse_ecoute = %config.adresse_ecoute,
        "serveur démarré"
    );
    let boucle = tokio::spawn(async move { travailleur.superviser().await });
    // Alertes de L3 (PR 15 de L3) : surveillance des dossiers par la file de tâches.
    let surveillant =
        api::alertes::Surveillant::new(pool_surveillant, Arc::new(HorlogeSysteme), config.alertes);
    let boucle_alertes = tokio::spawn(async move { surveillant.superviser().await });
    let boucle_lettrage = lancer_lettrage(pool_lettrage, config.lettrage_evenements);
    // Voie authentification (PR 9b) : envoi des liens par courriel, si un relais SMTP est
    // configuré (TLS obligatoire). Sans relais, les envois attendent : avertissement.
    let boucle_courriels = if let Some(smtp) = &config.smtp {
        let transport = api::envoi::transport::TransportSmtp::new(smtp)
            .map_err(|_| "relais SMTP : configuration inutilisable".to_owned())?;
        let expediteur = api::envoi::tache::Expediteur::new(
            pool_expediteur,
            Arc::new(transport),
            Arc::new(HorlogeSysteme),
            config.reglages.origine.clone(),
            api::envoi::tache::Reglages::default(),
        );
        Some(tokio::spawn(async move { expediteur.superviser().await }))
    } else {
        tracing::warn!(
            target: journal::CIBLE,
            "aucun relais SMTP (SIGMA_SMTP_HOTE) : les invitations et liens de réinitialisation ne partent pas"
        );
        None
    };
    let service = servir(ecouteur, routeur, &config.reglages, async {
        // Sans gestionnaire de signal, on ne s'arrête que sur fermeture du processus.
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    })
    .await;
    boucle.abort();
    boucle_alertes.abort();
    if let Some(boucles) = boucles_courriel {
        boucles.iter().for_each(tokio::task::JoinHandle::abort);
    }
    if let Some(b) = boucle_analyse {
        b.abort();
    }
    if let Some(b) = boucle_extraction {
        b.abort();
    }
    boucle_lettrage
        .iter()
        .for_each(tokio::task::JoinHandle::abort);
    if let Some(b) = boucle_courriels {
        b.abort();
    }
    service.map_err(|e| format!("service interrompu : {e}"))
}
