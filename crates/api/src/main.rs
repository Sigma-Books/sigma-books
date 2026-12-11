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
    pieces: &Pieces,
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
    let derives: Option<Arc<dyn api::pieces::StockageDerives>> =
        api::pieces::derives::StockageDerivesS3::new(analyse.derives.clone())
            .ok()
            .map(|d| Arc::new(d) as Arc<dyn api::pieces::StockageDerives>);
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

#[allow(clippy::too_many_lines)] // Composition du binaire : une ligne par module démarré.
async fn demarrer() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(c) = api::instance::lire_commande(&arguments).map_err(|e| e.to_string())? {
        return commande(c).await;
    }
    let config = Configuration::depuis_environnement().map_err(|e| e.to_string())?;
    let autorisation = Autorisation::charger().map_err(|e| e.to_string())?;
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
        Arc::new(autorisation),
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
    // Voie L4, traitement des pièces (PR 4) : le pipeline est optionnel et **échoue fermé**
    // (ADR 0035 point 3). Sans bac à sable qui se confine, sans antivirus, il ne démarre pas :
    // aucune analyse n'est planifiée, les pièces restent en traitement manuel, l'instance démarre.
    let boucle_analyse = demarrer_analyse(&config, &pool_analyse, &stockage, &pieces).await;
    if application.brancher_pieces(pieces).is_err() {
        return Err("pièces : service déjà branché".to_owned());
    }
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
    if let Some(b) = boucle_analyse {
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
