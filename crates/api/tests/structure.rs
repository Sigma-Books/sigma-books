//! Aucune route hors de la table `routes::ROUTES` (L2, « Tests exigés », « chaque route »),
//! elle-même assemblée des seules tranches des modules de routes (`routes::MODULES`, test
//! `la_table_est_l_assemblage_des_tranches`).
//!
//! `axum` n'expose pas la liste des routes d'un `Router` : le test « chaque route »
//! (`isolation/`) ne peut énumérer que la table. Ce test garantit donc que **la table est le
//! routeur** :
//! 1. **structure** : dans les sources du crate (hors modules de test), le seul `Router::new`,
//!    les seuls `.route(` et les seuls repli (`fallback`) sont ceux de `serveur::routeur`, qui
//!    monte chaque entrée de la table et deux routes « introuvable » sous `/api` ; aucun
//!    `.nest`, `.merge` ni `.route_service`. Toute route ajoutée ailleurs fait échouer ce test ;
//! 2. **exécution** : chaque entrée de la table est bien montée sur le pipeline (une requête
//!    sans authentification y reçoit 401, que seul le pipeline produit), et une route voisine
//!    hors table reçoit le 404 uniforme.
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use std::path::{Path, PathBuf};

use api::serveur::routes::ROUTES;
use api::serveur::routeur;
use axum::http::StatusCode;
use commun::serveur::{appeler_route, application_du_binaire, lire, pool_sans_base};
use uuid::Uuid;

/// Sources du crate, hors modules de test. Un module de test est toujours en fin de fichier :
/// le lint `clippy::items_after_test_module`, bloquant en CI, l'impose ; rien n'échappe donc
/// au contrôle en se plaçant après lui.
fn sources() -> Vec<(PathBuf, String)> {
    fn parcourir(repertoire: &Path, sortie: &mut Vec<(PathBuf, String)>) {
        for entree in std::fs::read_dir(repertoire).unwrap() {
            let chemin = entree.unwrap().path();
            if chemin.is_dir() {
                parcourir(&chemin, sortie);
            } else if chemin.extension().is_some_and(|e| e == "rs") {
                let texte = std::fs::read_to_string(&chemin).unwrap();
                let texte = match texte.find("#[cfg(test)]\nmod tests") {
                    Some(fin) => texte[..fin].to_owned(),
                    None => texte,
                };
                sortie.push((chemin, texte));
            }
        }
    }
    let mut sortie = Vec::new();
    parcourir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut sortie,
    );
    assert!(sortie.len() > 5, "sources introuvables");
    sortie
}

/// Occurrences de `motif`, avec le texte qui suit (espaces compactés), par fichier.
fn occurrences<'a>(sources: &'a [(PathBuf, String)], motif: &str) -> Vec<(&'a Path, String)> {
    let mut trouvees = Vec::new();
    for (chemin, texte) in sources {
        for (i, _) in texte.match_indices(motif) {
            let suite: String = texte[i + motif.len()..]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            trouvees.push((chemin.as_path(), suite.chars().take(40).collect()));
        }
    }
    trouvees
}

#[test]
fn le_routeur_ne_se_construit_que_depuis_la_table() {
    let sources = sources();
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let routeur_rs = racine.join("serveur/mod.rs");
    // **Seule exception** à « toute route passe par `routes::ROUTES` » : le webhook du dépôt par
    // courriel (L4 PR 14b-2b-2, ADR 0044), route publique **sans session ni cabinet** que la table
    // du pipeline (authentification, Cedar d'utilisateur, anti-CSRF) ne sait pas décrire. Une
    // seule route, dans un seul fichier, montée par `routeur` seulement si le secret du relais
    // est configuré ; ce test fige son chemin et ses intergiciels.
    let webhook_rs = racine.join("reception_courriel/webhook.rs");
    let seul_dans_le_routeur = |motif: &str, autorises: &[(&Path, &str)]| {
        let trouvees = occurrences(&sources, motif);
        assert_eq!(
            trouvees.len(),
            autorises.len(),
            "`{motif}` : {trouvees:?} ; toute route passe par `routes::ROUTES`"
        );
        for (chemin, suite) in &trouvees {
            assert!(
                autorises
                    .iter()
                    .any(|(c, d)| *chemin == *c && suite.starts_with(d)),
                "`{motif}{suite}` dans {chemin:?} : route hors de la table"
            );
        }
    };
    let r = routeur_rs.as_path();
    let w = webhook_rs.as_path();
    seul_dans_le_routeur("Router::new(", &[(r, ")"), (w, ")")]);
    seul_dans_le_routeur(
        ".route(",
        &[
            (r, "route.chemin,"),
            (r, "entetes::PREFIXE_API, any(introuvable)"),
            (r, "\"/api/{*reste}\", any(introuvable)"),
            (w, "CHEMIN, post(recevoir))"),
        ],
    );
    seul_dans_le_routeur(".fallback(", &[(r, "introuvable)")]);
    seul_dans_le_routeur(".fallback_service(", &[(r, "statique::service(")]);
    // Le seul assemblage de routeurs : le webhook, avec ses propres intergiciels.
    seul_dans_le_routeur(".merge(", &[(r, "envelopper_webhook(")]);
    for interdit in [
        ".nest(",
        ".nest_service(",
        ".route_service(",
        "Router::from",
    ] {
        assert_eq!(occurrences(&sources, interdit), Vec::new(), "{interdit}");
    }
    // La boucle monte la table, et elle seule.
    let texte = &sources.iter().find(|(c, _)| *c == routeur_rs).unwrap().1;
    assert!(texte.contains("for route in routes::ROUTES {"));
    // Le webhook n'est monté que s'il est branché (secret du relais configuré), jamais sans.
    assert!(texte.contains("match etat.webhook_courriel.get() {"));
}

#[test]
fn le_binaire_n_authentifie_que_par_les_sessions_de_postgresql() {
    // Une seule implémentation de l'authentification dans les sources du crate : celle des
    // sessions. Celle des tests vit dans `tests/` et n'est pas compilée dans le binaire.
    let sources = sources();
    let implementations = occurrences(&sources, "impl Authentification for ");
    assert_eq!(implementations.len(), 1, "{implementations:?}");
    assert!(
        implementations[0]
            .1
            .starts_with("AuthentificationSession {"),
        "{implementations:?}"
    );
    assert!(implementations[0].0.ends_with("src/serveur/session.rs"));
    // Le binaire l'assemble, avec l'horloge du système.
    let main = &sources
        .iter()
        .find(|(c, _)| c.ends_with("src/main.rs"))
        .expect("main.rs")
        .1;
    assert!(main.contains("AuthentificationSession::new("));
    assert!(main.contains("Arc::new(HorlogeSysteme)"));
    assert!(!main.contains("avec_horloge"));
}

/// `sigma.utilisateur` ouvre tout ce qui appartient à cet utilisateur (sessions comprises) :
/// la transaction qui ne pose que lui est réservée au crate, et ses seuls appelants sont ceux
/// d'un utilisateur authentifié (pipeline, activité) ou dont un facteur vient d'être vérifié
/// (ouverture d'une session). Tout nouvel appelant doit être revu, et ajouté ici.
#[test]
fn la_transaction_utilisateur_est_reservee_aux_utilisateurs_authentifies() {
    let sources = sources();
    let definitions = occurrences(&sources, "async fn ouvrir_transaction_utilisateur(");
    assert_eq!(definitions.len(), 1, "{definitions:?}");
    let base = &sources
        .iter()
        .find(|(c, _)| c.ends_with("src/base/mod.rs"))
        .expect("base/mod.rs")
        .1;
    assert!(base.contains("pub(crate) async fn ouvrir_transaction_utilisateur("));
    let mut appelants: Vec<String> = occurrences(&sources, "ouvrir_transaction_utilisateur(")
        .into_iter()
        .filter(|(_, suite)| !suite.starts_with("pool: &PgPool"))
        .map(|(chemin, _)| {
            chemin
                .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                .unwrap()
                .display()
                .to_string()
        })
        .collect();
    appelants.sort();
    assert_eq!(
        appelants,
        vec![
            // Cas d'usage hors cabinet : l'utilisateur de la session authentifiée (ses facteurs,
            // ses sessions et ses cabinets).
            "src/serveur/facteurs.rs",
            "src/serveur/moi.rs",
            // Ouverture d'une session (après vérification d'un facteur), puis notation de
            // l'activité d'une requête admise.
            "src/serveur/session.rs",
            "src/serveur/session.rs",
        ]
    );
}

/// À la connexion, `sigma.utilisateur` n'est posé que sur présentation d'un facteur vérifié :
/// une `TransactionUtilisateur` ne se fabrique que par `ouvrir_transaction_utilisateur`
/// (`base/mod.rs`) ou par `TransactionConnexion::authentifier` (`base/facteurs.rs`, qui la rend
/// aussi après l'audit des cabinets), et la preuve `FacteurVerifie` n'est fabriquée que par la
/// consommation d'un pas TOTP ou d'un code de récupération, dans `base/facteurs.rs`.
#[test]
fn la_transaction_utilisateur_de_la_connexion_exige_un_facteur_verifie() {
    let sources = sources();
    let fichiers = |motif: &str| {
        let mut trouves: Vec<String> = occurrences(&sources, motif)
            .into_iter()
            .filter(|(_, suite)| suite.starts_with("tx") && !suite.starts_with("tx: Transaction<"))
            .map(|(chemin, _)| {
                chemin
                    .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect();
        trouves.sort();
        trouves
    };
    assert_eq!(
        fichiers("TransactionUtilisateur {"),
        vec![
            "src/base/facteurs.rs",
            "src/base/facteurs.rs",
            // Usage d'un lien (PR 9a) : preuve de possession, voir le test suivant.
            "src/base/liens.rs",
            "src/base/liens.rs",
            "src/base/mod.rs"
        ]
    );
    let constructions: Vec<_> = occurrences(&sources, "FacteurVerifie {")
        .into_iter()
        .filter(|(_, suite)| suite.starts_with("utilisateur,"))
        .collect();
    assert_eq!(constructions.len(), 2, "{constructions:?}");
    assert!(
        constructions
            .iter()
            .all(|(chemin, _)| chemin.ends_with("src/base/facteurs.rs"))
    );
    // Le passage de la connexion à l'utilisateur, et lui seul, pose `sigma.utilisateur` à
    // partir d'une preuve.
    let base = &sources
        .iter()
        .find(|(c, _)| c.ends_with("src/base/facteurs.rs"))
        .expect("base/facteurs.rs")
        .1;
    assert_eq!(
        base.matches("set_config('sigma.utilisateur', $1").count(),
        1
    );
    assert!(base.contains("preuve: FacteurVerifie,"));
}

/// Usage d'un lien (PR 9a, ADR 0023) : `sigma.utilisateur` n'est posé, hors connexion, que dans
/// `base/liens.rs`, après la **consommation** du lien (preuve de possession, ou utilisateur d'une
/// session authentifiée pour l'invitation d'un compte existant). La transaction du porteur n'est
/// ouverte que par la route d'usage et par l'acceptation connectée.
#[test]
fn le_lien_est_consomme_avant_de_poser_un_utilisateur() {
    let sources = sources();
    let liens = &sources
        .iter()
        .find(|(c, _)| c.ends_with("src/base/liens.rs"))
        .expect("base/liens.rs")
        .1;
    assert_eq!(
        liens.matches("set_config('sigma.utilisateur', $1").count(),
        1
    );
    // Les deux usages consomment avant de poser un utilisateur.
    for entree in [
        "pub async fn utiliser(",
        "pub(crate) async fn utiliser_connecte(",
    ] {
        let debut = liens.find(entree).expect(entree);
        let corps = &liens[debut..];
        let consomme = corps.find("self.consommer(").expect("consommer");
        let pose = corps.find("self.poser_utilisateur(").expect("poser");
        assert!(consomme < pose, "{entree}");
    }
    let appelants: Vec<String> = occurrences(&sources, "ouvrir_transaction_lien(")
        .into_iter()
        .filter(|(_, suite)| !suite.starts_with("pool: &sqlx::PgPool"))
        .map(|(chemin, _)| {
            chemin
                .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                .unwrap()
                .display()
                .to_string()
        })
        .collect();
    assert_eq!(
        appelants,
        vec!["src/serveur/liens.rs", "src/serveur/liens.rs"],
        "{appelants:?}"
    );
}

/// Voie courriels (PR 9b, ADR 0024) : le binaire n'a qu'un transport, le relais SMTP, et aucun
/// moyen d'envoyer sans TLS : ni `builder_dangerous` (connexion sans TLS de `lettre`), ni
/// `Tls::None`, ni transport en mémoire dans les sources du crate.
#[test]
fn le_seul_transport_de_courriels_du_binaire_est_le_relais_smtp_en_tls() {
    let sources = sources();
    let implementations = occurrences(&sources, "impl Transport for");
    assert_eq!(
        implementations
            .iter()
            .map(|(_, suite)| suite.split_whitespace().next().unwrap_or(""))
            .collect::<Vec<_>>(),
        vec!["TransportSmtp"],
        "{implementations:?}"
    );
    for interdit in [
        "builder_dangerous",
        "Tls::None",
        "Tls::Opportunistic",
        "dangerous_accept",
        "accept_invalid",
        "TransportMemoire",
        "FileTransport",
        "SendmailTransport",
    ] {
        assert!(
            occurrences(&sources, interdit).is_empty(),
            "{interdit} dans les sources du crate"
        );
    }
    let transport = &sources
        .iter()
        .find(|(c, _)| c.ends_with("src/envoi/transport.rs"))
        .expect("envoi/transport.rs")
        .1;
    assert!(transport.contains("starttls_relay("));
    assert!(transport.contains("::relay("));
    let main =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
    assert!(main.contains("TransportSmtp::new("));
}

#[tokio::test]
async fn chaque_entree_de_la_table_est_montee_sur_le_pipeline() {
    let routeur = routeur(&application_du_binaire(pool_sans_base()));
    for route in ROUTES {
        let chemin = route
            .chemin
            .replace("{cabinet}", &Uuid::new_v4().to_string())
            .replace("{dossier}", &Uuid::new_v4().to_string())
            .replace("{session}", &Uuid::new_v4().to_string())
            .replace("{membre}", &Uuid::new_v4().to_string())
            .replace("{acces}", &Uuid::new_v4().to_string())
            .replace("{invitation}", &Uuid::new_v4().to_string())
            .replace("{reinitialisation}", &Uuid::new_v4().to_string());
        assert_eq!(
            appeler_route(&routeur, route, &chemin, None).await.statut,
            StatusCode::UNAUTHORIZED,
            "{chemin}"
        );
        // Deux segments de plus, qu'aucun modèle n'accepte : 404 uniforme, jamais le pipeline.
        let voisin = format!("{chemin}/inconnu/inconnu");
        assert_eq!(
            lire(&routeur, &voisin, None).await.statut,
            StatusCode::NOT_FOUND,
            "{voisin}"
        );
    }
}

/// Voie pièces (PR 12, ADR 0015) : le binaire ne connaît qu'un stockage des pièces, compatible
/// S3, obligatoire et vérifié au démarrage. Le stockage en mémoire des tests
/// (`tests/commun/pieces.rs`) n'existe pas dans les sources du crate : il ne peut pas être
/// sélectionné, ni par la configuration ni par une fonctionnalité.
#[test]
fn le_seul_stockage_des_pieces_du_binaire_est_s3() {
    let sources = sources();
    let implementations = occurrences(&sources, "impl Stockage for");
    assert_eq!(
        implementations
            .iter()
            .map(|(_, suite)| suite.split_whitespace().next().unwrap_or(""))
            .collect::<Vec<_>>(),
        vec!["StockageS3"],
        "{implementations:?}"
    );
    for motif in ["Memoire", "memoire", "mémoire"] {
        assert!(
            occurrences(&sources, &format!("Stockage{motif}")).is_empty(),
            "stockage {motif} dans les sources du crate"
        );
    }
    let main =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
    assert!(main.contains("StockageS3::new(config.pieces.s3"));
    assert!(main.contains(".verifier_worm()"));
    assert_eq!(main.matches("brancher_pieces").count(), 1);
}
