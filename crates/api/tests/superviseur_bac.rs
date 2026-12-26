//! Bac à sable lancé par le superviseur (L4 PR 4 ; ADR 0035 ; menaces F4.1 à F4.8), **sans base**.
//!
//! Deux familles :
//! - **faux workers** (scripts, toujours exécutés) : ce que le superviseur décide **lui-même** de
//!   la sortie d'un processus (délai, signal, code, sortie incohérente ou sans fin, échec fermé
//!   du code 78) et les conditions de lancement (environnement vide, répertoire `/`, descripteurs) ;
//! - **vrai worker** (si présent : `cargo test --all`, ou `SIGMA_WORKER_DOCUMENTS`) : auto-test,
//!   pages rasterisées, fichiers refusés, **échec fermé** quand le noyau refuse Landlock, et
//!   confinement de la sonde lancée par la **même** commande que le superviseur : aucun réseau, aucune
//!   base, aucune socket Unix. Sans worker ou sans confinement, ces essais se sautent avec un message,
//!   sauf si `SIGMA_BAC_A_SABLE_EXIGE` est définie (alors ils échouent).
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod aide_bac;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aide_bac::{
    DerivesMemoire, bac_reel, bac_script, binaire_sonde, binaire_worker, exige, limites,
    pdf_une_page, traiter_script,
};
use api::superviseur::antivirus::{Antivirus, ErreurAntivirus, Verdict};
use api::superviseur::bac_a_sable::{BacASable, ErreurBac, Issue, commande, png_de_controle};
use api::superviseur::{RefusDemarrage, Reglages, demarrer};
use sqlx::postgres::PgPoolOptions;
use tokio::io::AsyncReadExt;
use worker_documents::{CodeErreur, TypeReel};

fn echec(issue: &Issue) -> Option<CodeErreur> {
    match issue {
        Issue::Echec(c) => Some(*c),
        _ => None,
    }
}

// --- Faux workers : ce que décide le superviseur -----------------------------------------------

#[tokio::test]
async fn un_worker_qui_sort_78_est_un_bac_a_sable_indisponible_jamais_un_fichier_refuse() {
    let bac = bac_script("confinement_refuse", 5_000);
    assert_eq!(
        traiter_script(&bac, &png_de_controle()).await.unwrap_err(),
        ErreurBac::ConfinementIndisponible
    );
    // L'auto-test échoue de même : le pipeline ne démarre pas.
    assert_eq!(
        bac.auto_test().await.unwrap_err(),
        ErreurBac::ConfinementIndisponible
    );
}

#[tokio::test]
async fn un_binaire_absent_ou_non_executable_est_un_lancement_impossible() {
    let bac = BacASable::new(PathBuf::from("/nonexistent/worker-documents"), limites()).unwrap();
    assert_eq!(
        bac.traiter(b"%PDF-1.7").await.unwrap_err(),
        ErreurBac::Lancement
    );
    // Un fichier qui n'est pas exécutable.
    let bac = BacASable::new(PathBuf::from("/etc/hostname"), limites()).unwrap();
    assert_eq!(
        bac.traiter(b"%PDF-1.7").await.unwrap_err(),
        ErreurBac::Lancement
    );
}

#[tokio::test]
async fn le_delai_reel_tue_le_processus() {
    let bac = bac_script("lent", 1_000);
    let debut = Instant::now();
    let t = traiter_script(&bac, &png_de_controle()).await.unwrap();
    assert_eq!(echec(&t.issue), Some(CodeErreur::DelaiDepasse));
    assert!(
        debut.elapsed() < Duration::from_secs(10),
        "tué à l'échéance"
    );
}

#[tokio::test]
async fn un_signal_est_une_memoire_depassee() {
    let bac = bac_script("signal", 5_000);
    let t = traiter_script(&bac, &png_de_controle()).await.unwrap();
    assert_eq!(echec(&t.issue), Some(CodeErreur::MemoireDepassee));
}

#[tokio::test]
async fn un_code_de_sortie_inattendu_est_une_erreur_interne() {
    let t = traiter_script(&bac_script("code_3", 5_000), &png_de_controle())
        .await
        .unwrap();
    assert_eq!(echec(&t.issue), Some(CodeErreur::ErreurInterne));
}

#[tokio::test]
async fn une_sortie_vide_ou_incoherente_est_refusee_sans_etre_decodee() {
    for nom in ["sortie_vide", "sortie_incoherente"] {
        let t = traiter_script(&bac_script(nom, 5_000), &png_de_controle())
            .await
            .unwrap();
        let code = echec(&t.issue).unwrap_or_else(|| panic!("{nom} : {:?}", t.issue));
        assert!(
            matches!(
                code,
                CodeErreur::SortieInvalide | CodeErreur::SortieTropGrande
            ),
            "{nom} : {code:?}"
        );
    }
}

#[tokio::test]
async fn une_sortie_sans_fin_est_bornee_et_le_processus_tue() {
    let debut = Instant::now();
    let t = traiter_script(&bac_script("sortie_infinie", 15_000), &png_de_controle())
        .await
        .unwrap();
    assert_eq!(echec(&t.issue), Some(CodeErreur::SortieTropGrande));
    assert!(
        debut.elapsed() < Duration::from_secs(14),
        "sans attendre le délai"
    );
}

#[tokio::test]
async fn un_fichier_hors_bornes_n_est_pas_lance() {
    // Le binaire n'existe pas : si le superviseur le lançait, ce serait `Lancement`.
    let mut l = limites();
    l.taille_fichier = 10;
    let bac = BacASable::new(PathBuf::from("/nonexistent/worker"), l).unwrap();
    let t = bac.traiter(&[0u8; 11]).await.unwrap();
    assert_eq!(echec(&t.issue), Some(CodeErreur::FichierTropGros));
}

#[tokio::test]
async fn le_worker_est_lance_sans_environnement_en_racine_sans_descripteur_herite() {
    // Le script sort 78 seulement si : répertoire `/`, aucune variable (HOME, PATH, DATABASE_URL,
    // SIGMA_*, AWS_*), aucun descripteur hérité autre que les tubes, `/dev/null` et le script. Tout autre code
    // serait une `Issue::Echec(ErreurInterne)`. Le processus de test, lui, a un environnement.
    assert!(std::env::var_os("PATH").is_some());
    let r = traiter_script(&bac_script("conditions", 5_000), &png_de_controle()).await;
    assert_eq!(
        r.unwrap_err(),
        ErreurBac::ConfinementIndisponible,
        "conditions de lancement non respectées (code 7 : descripteurs, 8 : répertoire, 9 : environnement)"
    );
}

#[test]
fn le_chemin_du_worker_doit_etre_absolu_et_les_bornes_valides() {
    assert!(BacASable::new(PathBuf::from("worker-documents"), limites()).is_err());
    let mut l = limites();
    l.pages = 0;
    assert!(BacASable::new(PathBuf::from("/usr/bin/worker"), l).is_err());
}

// --- Contrôles de démarrage (échec fermé) -------------------------------------------------------

#[derive(Debug)]
struct AntivirusDeTest(Result<Verdict, ErreurAntivirus>, bool);

impl Antivirus for AntivirusDeTest {
    fn analyser<'a>(
        &'a self,
        _octets: &'a [u8],
    ) -> api::pieces::stockage::Futur<'a, Result<Verdict, ErreurAntivirus>> {
        Box::pin(async move { self.0 })
    }
    fn verifier(&self) -> api::pieces::stockage::Futur<'_, Result<(), ErreurAntivirus>> {
        Box::pin(async move {
            if self.1 {
                Ok(())
            } else {
                Err(ErreurAntivirus::Indisponible)
            }
        })
    }
}

fn reglages() -> Reglages {
    Reglages {
        periode: Duration::from_secs(1),
        lot: 1,
        tentatives_max: 3,
        bail: time::Duration::minutes(5),
        relance: Duration::from_secs(1),
        delai_externe: Duration::from_secs(30),
        conservation_derives: time::Duration::hours(72),
    }
}

/// Pool **paresseux** : aucune connexion n'est ouverte, les contrôles de démarrage n'en ont pas
/// besoin.
fn pool_paresseux() -> sqlx::PgPool {
    PgPoolOptions::new()
        .connect_lazy("postgres://inutile@127.0.0.1:1/inutile")
        .unwrap()
}

fn stockage() -> Arc<dyn api::pieces::Stockage> {
    #[derive(Debug)]
    struct Vide;
    impl api::pieces::Stockage for Vide {
        fn deposer<'a>(
            &'a self,
            _o: api::pieces::ObjetADeposer<'a>,
        ) -> api::pieces::stockage::Futur<'a, Result<api::pieces::Depot, api::pieces::ErreurStockage>>
        {
            Box::pin(async { Err(api::pieces::ErreurStockage::Refus(500)) })
        }
        fn lire<'a>(
            &'a self,
            _c: &'a api::pieces::CleObjet,
            _v: &'a str,
            _t: usize,
        ) -> api::pieces::stockage::Futur<'a, Result<Vec<u8>, api::pieces::ErreurStockage>>
        {
            Box::pin(async { Err(api::pieces::ErreurStockage::Absent) })
        }
    }
    Arc::new(Vide)
}

async fn essai_demarrage(
    bac: BacASable,
    antivirus: Option<Arc<dyn Antivirus>>,
) -> Result<(), RefusDemarrage> {
    essai_demarrage_derives(bac, antivirus, Some(Arc::new(DerivesMemoire::default()))).await
}

async fn essai_demarrage_derives(
    bac: BacASable,
    antivirus: Option<Arc<dyn Antivirus>>,
    derives: Option<Arc<dyn api::pieces::StockageDerives>>,
) -> Result<(), RefusDemarrage> {
    demarrer(
        pool_paresseux(),
        stockage(),
        derives,
        bac,
        antivirus,
        Arc::new(api::serveur::HorlogeSysteme),
        reglages(),
    )
    .await
    .map(|_| ())
}

#[tokio::test]
async fn le_pipeline_refuse_de_demarrer_sans_bac_a_sable_qui_se_confine() {
    let sain: Arc<dyn Antivirus> = Arc::new(AntivirusDeTest(Ok(Verdict::Sain), true));
    // Le worker ne se confine pas (code 78) : refus, même avec un antivirus sain.
    assert_eq!(
        essai_demarrage(bac_script("confinement_refuse", 5_000), Some(sain.clone()))
            .await
            .unwrap_err(),
        RefusDemarrage::BacASable
    );
    // Binaire absent.
    let absent = BacASable::new(PathBuf::from("/nonexistent/worker"), limites()).unwrap();
    assert_eq!(
        essai_demarrage(absent, Some(sain)).await.unwrap_err(),
        RefusDemarrage::BacASable
    );
}

#[tokio::test]
async fn le_pipeline_refuse_de_demarrer_sans_antivirus_ou_avec_un_antivirus_en_panne() {
    let Some(bac) = bac_reel().await else { return };
    assert_eq!(
        essai_demarrage(bac.clone(), None).await.unwrap_err(),
        RefusDemarrage::AntivirusAbsent
    );
    let en_panne: Arc<dyn Antivirus> =
        Arc::new(AntivirusDeTest(Err(ErreurAntivirus::Indisponible), false));
    assert_eq!(
        essai_demarrage(bac.clone(), Some(en_panne))
            .await
            .unwrap_err(),
        RefusDemarrage::AntivirusIndisponible
    );
    let sain: Arc<dyn Antivirus> = Arc::new(AntivirusDeTest(Ok(Verdict::Sain), true));
    essai_demarrage(bac, Some(sain)).await.unwrap();
}

#[derive(Debug)]
struct Muet;
impl api::pieces::StockageDerives for Muet {
    fn deposer<'a>(
        &'a self,
        _c: &'a api::pieces::CleDerive,
        _p: &'a [u8],
    ) -> api::pieces::stockage::Futur<'a, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async { Err(api::pieces::ErreurStockage::Injoignable) })
    }
    fn lire<'a>(
        &'a self,
        _c: &'a api::pieces::CleDerive,
        _t: usize,
    ) -> api::pieces::stockage::Futur<'a, Result<Vec<u8>, api::pieces::ErreurStockage>> {
        Box::pin(async { Err(api::pieces::ErreurStockage::Injoignable) })
    }
    fn supprimer<'a>(
        &'a self,
        _c: &'a api::pieces::CleDerive,
    ) -> api::pieces::stockage::Futur<'a, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async { Err(api::pieces::ErreurStockage::Injoignable) })
    }
    fn verifier(
        &self,
    ) -> api::pieces::stockage::Futur<'_, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async { Err(api::pieces::ErreurStockage::Injoignable) })
    }
}

#[tokio::test]
async fn le_pipeline_refuse_de_demarrer_sans_compartiment_de_derives_utilisable() {
    let Some(bac) = bac_reel().await else { return };
    let sain: Arc<dyn Antivirus> = Arc::new(AntivirusDeTest(Ok(Verdict::Sain), true));
    assert_eq!(
        essai_demarrage_derives(bac.clone(), Some(sain.clone()), None)
            .await
            .unwrap_err(),
        RefusDemarrage::DerivesAbsents
    );
    assert_eq!(
        essai_demarrage_derives(bac, Some(sain), Some(Arc::new(Muet)))
            .await
            .unwrap_err(),
        RefusDemarrage::DerivesIndisponibles
    );
}

// --- Vrai worker --------------------------------------------------------------------------------

#[tokio::test]
async fn le_vrai_worker_rasterise_un_pdf_et_un_png_et_refuse_le_reste() {
    let Some(bac) = bac_reel().await else { return };
    let t = bac.traiter(&pdf_une_page()).await.unwrap();
    let Issue::Pages(p) = t.issue else {
        panic!("{:?}", t.issue)
    };
    assert_eq!((p.type_reel, p.pages), (TypeReel::Pdf, 1));
    assert_eq!(p.images.len(), 1);
    // Les indicateurs de qualité mesurés par le worker (protocole 3, ADR 0035 section M) arrivent
    // au superviseur, qui les a revalidés : une page de PDF est mesurée.
    let i = p.indicateurs();
    assert_eq!(i.pages, 1);
    assert!(i.cote_court > 0 && i.mesure.is_some(), "{i:?}");
    let t = bac.traiter(&png_de_controle()).await.unwrap();
    let Issue::Pages(p) = t.issue else {
        panic!("{:?}", t.issue)
    };
    assert_eq!(p.type_reel, TypeReel::Png);
    // Une image de 1 × 1 pixel est admise mais trop petite pour être mesurée : « non mesurée »,
    // jamais une qualité par défaut.
    assert_eq!(p.indicateurs().mesure, None);
    assert_eq!(p.indicateurs().cote_court, 1);
    // Un exécutable nommé comme on veut, un PDF tronqué, un fichier vide.
    for (octets, attendu) in [
        (
            &b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff"[..],
            CodeErreur::TypeNonAdmis,
        ),
        (&b""[..], CodeErreur::TypeNonAdmis),
    ] {
        let t = bac.traiter(octets).await.unwrap();
        assert_eq!(t.issue, Issue::Refus(attendu));
    }
    let tronque = &pdf_une_page()[..40];
    let t = bac.traiter(tronque).await.unwrap();
    assert!(
        matches!(
            t.issue,
            Issue::Refus(CodeErreur::DocumentInvalide) | Issue::Echec(_)
        ),
        "{:?}",
        t.issue
    );
}

#[tokio::test]
async fn un_noyau_qui_refuse_landlock_donne_un_bac_a_sable_indisponible_sans_lecture() {
    // Le « worker » est un script qui pose un filtre refusant `landlock_create_ruleset` (sonde
    // d'essai) puis exécute le vrai worker : il doit sortir 78 sans avoir lu le fichier.
    let (Some(_), Some(_)) = (binaire_worker(), binaire_sonde()) else {
        assert!(
            !exige(),
            "worker ou sonde introuvable alors que SIGMA_BAC_A_SABLE_EXIGE est définie"
        );
        eprintln!("SAUT : worker ou sonde introuvable (fonctionnalité `sonde`)");
        return;
    };
    if bac_reel().await.is_none() {
        return;
    }
    let bac = bac_script("sans_landlock", 15_000);
    assert_eq!(
        traiter_script(&bac, &pdf_une_page()).await.unwrap_err(),
        ErreurBac::ConfinementIndisponible
    );
}

/// Lance la sonde **par la commande du superviseur** (environnement vide, tubes, `/`) et rend sa
/// sortie standard.
async fn sonde(couches: &str, scenario: &str, argument: &str) -> String {
    let binaire = binaire_sonde().expect("sonde");
    let mut enfant = commande(&binaire)
        .args([couches, scenario, argument])
        .spawn()
        .expect("sonde lancée");
    drop(enfant.stdin.take());
    let mut sortie = String::new();
    enfant
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut sortie)
        .await
        .unwrap();
    let _ = enfant.wait().await;
    sortie
}

#[tokio::test]
async fn depuis_le_bac_a_sable_aucun_reseau_ni_base_ni_socket_unix() {
    if binaire_sonde().is_none() || bac_reel().await.is_none() {
        assert!(
            !exige(),
            "sonde introuvable alors que SIGMA_BAC_A_SABLE_EXIGE est définie"
        );
        eprintln!("SAUT : sonde de confinement absente");
        return;
    }
    // Un service TCP local qui compte les connexions reçues : celui de la base si
    // `SIGMA_TEST_ADMIN_URL` en désigne un, plus un écouteur propre à l'essai.
    let ecouteur = TcpListener::bind("127.0.0.1:0").unwrap();
    ecouteur.set_nonblocking(true).unwrap();
    let port = ecouteur.local_addr().unwrap().port();
    let mut ports = vec![port];
    if let Some(p) = std::env::var("SIGMA_TEST_ADMIN_URL")
        .ok()
        .and_then(|u| u.rsplit_once('@').map(|(_, h)| h.to_owned()))
        .and_then(|h| h.split('/').next().map(str::to_owned))
        .and_then(|h| h.rsplit_once(':').map(|(_, p)| p.to_owned()))
        .and_then(|p| p.parse::<u16>().ok())
    {
        ports.push(p);
    }
    for p in ports {
        // Toutes les couches : refusée ou tuée avant d'aboutir (jamais `ACCES`).
        let confine = sonde("toutes", "reseau", &p.to_string()).await;
        assert!(confine.contains("CONFINE"), "{confine}");
        assert!(
            !confine.contains("ACCES"),
            "connexion TCP aboutie : {confine}"
        );
        if p == port {
            // Côté service : aucune connexion n'est arrivée.
            assert!(
                ecouteur.accept().is_err(),
                "le service a reçu une connexion"
            );
        }
        // Témoin : sans confinement, la connexion aboutit (l'essai éprouve bien le réseau).
        let libre = sonde("aucune", "reseau", &p.to_string()).await;
        assert!(
            libre.contains("ACCES reseau"),
            "témoin sans confinement : {libre}"
        );
        if p == port {
            assert!(
                ecouteur.accept().is_ok(),
                "le témoin devait atteindre le service"
            );
        }
    }
    // Aucune socket Unix (le démon de la base, le stockage local).
    let dossier = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let chemin = dossier.join(format!("sock-{}", std::process::id()));
    let _ = std::fs::remove_file(&chemin);
    let _unix = std::os::unix::net::UnixListener::bind(&chemin).unwrap();
    let confine = sonde("toutes", "socket_unix", chemin.to_str().unwrap()).await;
    let _ = std::fs::remove_file(&chemin);
    assert!(
        !confine.contains("ACCES"),
        "socket Unix atteinte : {confine}"
    );
}
