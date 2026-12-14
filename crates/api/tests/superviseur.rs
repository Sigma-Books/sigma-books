//! Superviseur du bac à sable contre PostgreSQL (L4 PR 4 ; ADR 0035, 0039 ; menaces F4.x, F2.17,
//! R33) : migrations `0605` à `0608`, RLS et droits des tables, transitions d'état, tâches de la
//! file en acteur système, analyse de bout en bout avec le **vrai** worker confiné, replis manuels,
//! quarantaine, dépôt par la route, isolation entre tenants.
//!
//! Les essais qui lancent le vrai worker se sautent (message) s'il est absent ou si le noyau ne
//! permet pas le confinement, sauf si `SIGMA_BAC_A_SABLE_EXIGE` est définie. Aucune donnée réelle :
//! documents construits à la main. Rien ne dépend du pays (aucun paramètre fiscal ni compte).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod aide_bac;
mod commun;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use aide_bac::{
    DerivesMemoire, bac_reel, bac_script, binaire_worker, drapeau_bascule, limites, pdf_une_page,
};
use api::base::traitement::{
    CodeManuel, EtatTraitement, IssueLiberation, VerdictAntivirus, ajouter_etat, etat_courant,
    liberer_quarantaine, lire_analyse, lister_derives, planifier_analyse, planifier_purge,
    recevoir_piece,
};
use api::base::{ContexteTenant, ouvrir_transaction};
use api::pieces::stockage::Futur;
use api::pieces::{CleObjet, Pieces, ReglagesPieces, Stockage};
use api::serveur::{Application, Reglages as ReglagesServeur, routeur};
use api::superviseur::antivirus::{Antivirus, ErreurAntivirus, Verdict};
use api::superviseur::bac_a_sable::{BacASable, png_de_controle};
use api::superviseur::{Reglages, Superviseur, demarrer};
use authz::Autorisation;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use commun::pieces::StockageMemoire;
use commun::serveur::{
    AuthentificationTest, EN_TETE_ANCIENNETE, EN_TETE_UTILISATEUR, HorlogeTest, ORIGINE, appeler,
    lire,
};
use commun::{CabinetTest, code_sql, creer_cabinet, env};
use integrite::Empreinte;
use sqlx::PgPool;
use uuid::Uuid;

/// Antivirus de test : verdict (ou panne) fixe, appels comptés.
#[derive(Debug)]
struct FauxAntivirus {
    reponse: Result<Verdict, ErreurAntivirus>,
    appels: Arc<AtomicUsize>,
    disponible: Arc<std::sync::atomic::AtomicBool>,
}

impl Antivirus for FauxAntivirus {
    fn analyser<'a>(&'a self, _octets: &'a [u8]) -> Futur<'a, Result<Verdict, ErreurAntivirus>> {
        self.appels.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { self.reponse })
    }
    fn verifier(&self) -> Futur<'_, Result<(), ErreurAntivirus>> {
        Box::pin(async move {
            if self.disponible.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(ErreurAntivirus::Indisponible)
            }
        })
    }
}

fn antivirus(reponse: Result<Verdict, ErreurAntivirus>) -> (Arc<dyn Antivirus>, Arc<AtomicUsize>) {
    let (av, appels, _) = antivirus_commutable(reponse);
    (av, appels)
}

/// Antivirus dont la disponibilité (contrôle de démarrage et de chaque passage) se commute.
fn antivirus_commutable(
    reponse: Result<Verdict, ErreurAntivirus>,
) -> (
    Arc<dyn Antivirus>,
    Arc<AtomicUsize>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let appels = Arc::new(AtomicUsize::new(0));
    let disponible = Arc::new(std::sync::atomic::AtomicBool::new(true));
    (
        Arc::new(FauxAntivirus {
            reponse,
            appels: Arc::clone(&appels),
            disponible: Arc::clone(&disponible),
        }),
        appels,
        disponible,
    )
}

fn reglages(tentatives_max: i32) -> Reglages {
    Reglages {
        periode: Duration::from_secs(1),
        lot: 20,
        tentatives_max,
        bail: time::Duration::minutes(10),
        relance: Duration::from_secs(1),
        delai_externe: Duration::from_secs(30),
        conservation_derives: time::Duration::hours(72),
    }
}

/// Antivirus qui ne répond jamais (service bloqué).
#[derive(Debug)]
struct AntivirusBloque;

impl Antivirus for AntivirusBloque {
    fn analyser<'a>(&'a self, _octets: &'a [u8]) -> Futur<'a, Result<Verdict, ErreurAntivirus>> {
        Box::pin(std::future::pending())
    }
    fn verifier(&self) -> Futur<'_, Result<(), ErreurAntivirus>> {
        Box::pin(async { Ok(()) })
    }
}

/// Stockage dont la lecture ne répond jamais (service bloqué).
struct StockageBloque;

impl Stockage for StockageBloque {
    fn deposer<'a>(
        &'a self,
        _objet: api::pieces::stockage::ObjetADeposer<'a>,
    ) -> Futur<'a, Result<api::pieces::stockage::Depot, api::pieces::ErreurStockage>> {
        Box::pin(std::future::pending())
    }
    fn lire<'a>(
        &'a self,
        _cle: &'a CleObjet,
        _version: &'a str,
        _taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, api::pieces::ErreurStockage>> {
        Box::pin(std::future::pending())
    }
}

/// La file des analyses est **de l'instance** : un superviseur prend la tâche de n'importe quel
/// cabinet. Les essais de ce fichier se déroulent donc l'un après l'autre.
static VERROU: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Monde d'un essai : un cabinet, son stockage, son horloge, un superviseur.
struct Monde {
    _garde: Option<tokio::sync::MutexGuard<'static, ()>>,
    pool: PgPool,
    admin: PgPool,
    stockage: StockageMemoire,
    derives: DerivesMemoire,
    horloge: HorlogeTest,
    cabinet: CabinetTest,
}

/// Retire le déclencheur et la fonction de la panne d'essai (le catalogue refuse une fonction
/// exécutable par PUBLIC : rien ne doit rester).
async fn retirer_panne_d_essai(admin: &PgPool) {
    sqlx::query("DROP TRIGGER IF EXISTS essai_echec ON analyse_piece")
        .execute(admin)
        .await
        .unwrap();
    sqlx::query("DROP TRIGGER IF EXISTS essai_echec ON derive_piece")
        .execute(admin)
        .await
        .unwrap();
    sqlx::query("DROP FUNCTION IF EXISTS essai_echec()")
        .execute(admin)
        .await
        .unwrap();
}

async fn monde() -> Monde {
    let garde = VERROU.lock().await;
    let env = env().await;
    // Restes d'un essai précédent (interrompu) : sans objet pour celui-ci.
    retirer_panne_d_essai(&env.admin).await;
    sqlx::query("DELETE FROM tache WHERE nature IN ('analyse', 'purge')")
        .execute(&env.admin)
        .await
        .unwrap();
    Monde {
        _garde: Some(garde),
        cabinet: creer_cabinet(&env.admin, "Cabinet").await,
        pool: env.application.clone(),
        admin: env.admin.clone(),
        stockage: StockageMemoire::default(),
        derives: DerivesMemoire::default(),
        horloge: HorlogeTest::default(),
    }
}

impl Monde {
    fn contexte(&self) -> ContexteTenant {
        ContexteTenant::dossier(
            self.cabinet.cabinet,
            self.cabinet.dossier,
            self.cabinet.collaborateur,
        )
    }

    /// Dépose une pièce (objet en mémoire, ligne par le super-utilisateur) sans la recevoir dans
    /// le traitement.
    async fn deposer(&self, contenu: &[u8]) -> Uuid {
        self.deposer_typee(contenu, "application/pdf").await
    }

    /// Comme [`Self::deposer`], avec le type de contenu **déclaré** de la ligne de la pièce.
    async fn deposer_typee(&self, contenu: &[u8], type_contenu: &str) -> Uuid {
        let id = Uuid::new_v4();
        let cle = CleObjet::nouvelle(self.cabinet.cabinet, self.cabinet.dossier);
        let version = Uuid::new_v4().to_string();
        self.stockage
            .0
            .lock()
            .unwrap()
            .insert((cle.as_str().to_owned(), version.clone()), contenu.to_vec());
        let maintenant = time::OffsetDateTime::now_utc();
        sqlx::query(
            "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, \
             empreinte, nom_origine, cle_objet, version_objet, retenue_jusqu_au, deposee_par, \
             deposee_le, source) \
             VALUES ($1, $2, $3, 'externe', $11, $4, $5, 'facture-secrete.pdf', \
             $6, $7, $8, $9, $10, 'cabinet')",
        )
        .bind(self.cabinet.cabinet.uuid())
        .bind(self.cabinet.dossier.uuid())
        .bind(id)
        .bind(i64::try_from(contenu.len()).unwrap())
        .bind(Empreinte::calculer(contenu).octets().to_vec())
        .bind(cle.as_str())
        .bind(version)
        .bind(api::pieces::ajouter_annees(maintenant, 11))
        .bind(self.cabinet.collaborateur.uuid())
        .bind(maintenant)
        .bind(type_contenu)
        .execute(&self.admin)
        .await
        .unwrap();
        id
    }

    /// Dépose et reçoit dans le traitement (ligne `recue` et tâche, une transaction).
    async fn recevoir(&self, contenu: &[u8]) -> Uuid {
        let id = self.deposer(contenu).await;
        self.recevoir_deposee(id).await
    }

    async fn recevoir_deposee(&self, id: Uuid) -> Uuid {
        let mut tx = ouvrir_transaction(&self.pool, self.contexte())
            .await
            .unwrap();
        assert!(
            recevoir_piece(&mut tx, id, time::OffsetDateTime::now_utc())
                .await
                .unwrap()
        );
        tx.confirmer().await.unwrap();
        id
    }

    async fn superviseur(
        &self,
        bac: BacASable,
        av: Arc<dyn Antivirus>,
        tentatives_max: i32,
    ) -> Superviseur {
        self.superviseur_avec(
            Arc::new(self.stockage.clone()),
            bac,
            av,
            reglages(tentatives_max),
        )
        .await
    }

    async fn superviseur_avec(
        &self,
        stockage: Arc<dyn Stockage>,
        bac: BacASable,
        av: Arc<dyn Antivirus>,
        reglages: Reglages,
    ) -> Superviseur {
        demarrer(
            self.pool.clone(),
            stockage,
            Some(Arc::new(self.derives.clone())),
            bac,
            Some(av),
            Arc::new(self.horloge.clone()),
            reglages,
        )
        .await
        .expect("le pipeline démarre")
    }

    async fn etat(&self, piece: Uuid) -> (EtatTraitement, Option<String>, i32) {
        let mut tx = ouvrir_transaction(&self.pool, self.contexte())
            .await
            .unwrap();
        let e = etat_courant(&mut tx, piece).await.unwrap().expect("état");
        tx.annuler().await.unwrap();
        (e.etat, e.code, e.tentative)
    }

    async fn analyse(&self, piece: Uuid, tentative: i32) -> Option<api::base::traitement::Analyse> {
        let mut tx = ouvrir_transaction(&self.pool, self.contexte())
            .await
            .unwrap();
        let a = lire_analyse(&mut tx, piece, tentative).await.unwrap();
        tx.annuler().await.unwrap();
        a
    }

    async fn tache(&self, piece: Uuid) -> (String, Option<String>, i32) {
        sqlx::query_as(
            "SELECT etat, derniere_issue, tentatives FROM tache \
             WHERE nature = 'analyse' AND objet = $1",
        )
        .bind(piece)
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }

    async fn audit(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT contenu FROM audit_dossier WHERE cabinet_id = $1 AND dossier_id = $2 \
             ORDER BY rang",
        )
        .bind(self.cabinet.cabinet.uuid())
        .bind(self.cabinet.dossier.uuid())
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }
}

// --- Flux nominal et quarantaine ---------------------------------------------------------------

#[tokio::test]
async fn une_piece_saine_est_analysee_par_le_systeme_sans_rien_ecrire_d_autre() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let pdf = pdf_une_page();
    let piece = m.recevoir(&pdf).await;
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;

    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.analysees, bilan.erreurs), (1, 1, 0));
    assert_eq!(m.etat(piece).await, (EtatTraitement::Analysee, None, 1));
    let a = m.analyse(piece, 1).await.expect("analyse inscrite");
    assert_eq!(a.bac_issue, "admis");
    assert_eq!(a.type_reel.as_deref(), Some("application/pdf"));
    assert_eq!(
        (a.pages, a.antivirus),
        (Some(1), Some(VerdictAntivirus::Sain))
    );
    assert_eq!(appels.load(Ordering::SeqCst), 1);
    assert_eq!(
        m.tache(piece).await,
        ("terminee".to_owned(), Some("analysee".to_owned()), 1)
    );
    // Audit : acteur système, code d'état seulement, ni nom de fichier ni contenu (F2.11).
    let audit = m.audit().await;
    let entree = audit.iter().find(|c| c.contains("AnalyserPiece")).unwrap();
    assert!(entree.contains("analysee"), "{entree}");
    assert!(!entree.contains("facture-secrete"), "{entree}");
    // Idempotence : un second passage ne reprend rien, n'interroge plus l'antivirus.
    let bilan = sup.passer().await.unwrap();
    assert_eq!(bilan.prises, 0);
    assert_eq!(appels.load(Ordering::SeqCst), 1);
    // La pièce n'a pas bougé (aucune écriture sur la pièce).
    let (empreinte,): (Vec<u8>,) = sqlx::query_as("SELECT empreinte FROM piece WHERE id = $1")
        .bind(piece)
        .fetch_one(&m.admin)
        .await
        .unwrap();
    assert_eq!(empreinte, Empreinte::calculer(&pdf).octets().to_vec());
}

/// Natures des tâches d'étape de l'IA (hors analyse et purge) d'une pièce.
async fn etapes_ia(admin: &PgPool, piece: Uuid) -> Vec<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT nature FROM tache WHERE objet = $1 AND nature <> 'analyse' AND nature <> 'purge'",
    )
    .bind(piece)
    .fetch_all(admin)
    .await
    .unwrap()
}

#[tokio::test]
async fn la_suite_du_pipeline_planifie_la_classification_dans_la_meme_transaction() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    // Suite inactive (défaut) : aucune tâche d'étape.
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac.clone(), av, 3).await;
    assert_eq!(sup.passer().await.unwrap().analysees, 1);
    assert_eq!(etapes_ia(&m.admin, piece).await, Vec::<String>::new());
    // Suite active : la pièce `analysee` porte sa tâche `classification`, une seule.
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac.clone(), av, 3).await.avec_suite_ia(true);
    assert_eq!(sup.passer().await.unwrap().analysees, 1);
    assert_eq!(
        etapes_ia(&m.admin, piece).await,
        vec!["classification".to_owned()]
    );
    // Une pièce en quarantaine ou en traitement manuel n'entre pas dans le pipeline d'IA.
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Infecte));
    let sup = m.superviseur(bac, av, 3).await.avec_suite_ia(true);
    sup.passer().await.unwrap();
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Quarantaine);
    assert_eq!(etapes_ia(&m.admin, piece).await, Vec::<String>::new());
}

#[tokio::test]
async fn un_verdict_infecte_ou_indetermine_met_la_piece_en_quarantaine() {
    let Some(bac) = bac_reel().await else { return };
    for (verdict, code) in [
        (Verdict::Infecte, "infecte"),
        (Verdict::Indetermine, "indetermine"),
    ] {
        let m = monde().await;
        let piece = m.recevoir(&pdf_une_page()).await;
        let (av, _) = antivirus(Ok(verdict));
        let sup = m.superviseur(bac.clone(), av, 3).await;
        let bilan = sup.passer().await.unwrap();
        assert_eq!((bilan.quarantaines, bilan.analysees), (1, 0));
        assert_eq!(
            m.etat(piece).await,
            (EtatTraitement::Quarantaine, Some(code.to_owned()), 1)
        );
        let a = m.analyse(piece, 1).await.unwrap();
        assert_eq!(a.bac_issue, "admis");
        assert_eq!(a.antivirus.map(VerdictAntivirus::nom), Some(code));
        // Aucune sortie de la quarantaine (ADR 0039 point 3).
        let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
        for vers in EtatTraitement::TOUS {
            assert!(
                ajouter_etat(
                    &mut tx,
                    piece,
                    vers,
                    Some("x"),
                    time::OffsetDateTime::now_utc()
                )
                .await
                .is_err(),
                "quarantaine vers {}",
                vers.nom()
            );
        }
        tx.annuler().await.unwrap();
    }
}

#[tokio::test]
async fn la_quarantaine_alerte_l_administrateur_une_seule_fois_par_dossier_sans_donnee_de_piece() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    // Deux pièces en quarantaine dans le même dossier : une seule alerte non terminée.
    for _ in 0..2 {
        let piece = m.recevoir(&pdf_une_page()).await;
        let (av, _) = antivirus(Ok(Verdict::Infecte));
        let sup = m.superviseur(bac.clone(), av, 3).await;
        assert_eq!(sup.passer().await.unwrap().quarantaines, 1);
        assert_eq!(m.etat(piece).await.0, EtatTraitement::Quarantaine);
    }
    let alertes: Vec<(String, Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT sujet, dossier_cible, objet, etat FROM tache \
         WHERE nature = 'notification' AND sujet = 'piece_en_quarantaine' AND cabinet_cible = $1",
    )
    .bind(m.cabinet.cabinet.uuid())
    .fetch_all(&m.admin)
    .await
    .unwrap();
    assert_eq!(alertes.len(), 1, "{alertes:?}");
    // Le dossier de la pièce, aucun objet : l'alerte ne désigne jamais la pièce ni son contenu.
    assert_eq!(alertes[0].1, Some(m.cabinet.dossier.uuid()));
    assert_eq!(alertes[0].2, None);
    // Une pièce saine ne lève aucune alerte (autre dossier).
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tache WHERE sujet = 'piece_en_quarantaine' AND dossier_cible <> $1 \
           AND cabinet_cible = $2",
    )
    .bind(m.cabinet.dossier.uuid())
    .bind(m.cabinet.cabinet.uuid())
    .fetch_one(&m.admin)
    .await
    .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn une_panne_de_l_antivirus_est_rejouee_puis_la_piece_est_en_quarantaine() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, appels) = antivirus(Err(ErreurAntivirus::Indisponible));
    let sup = m.superviseur(bac, av, 2).await;
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.reportees, bilan.quarantaines), (1, 0));
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    assert_eq!(m.tache(piece).await.0, "en_attente");
    // Pas de nouvelle prise avant l'échéance (délai exponentiel de l'ADR 0022).
    assert_eq!(sup.passer().await.unwrap().prises, 0);
    m.horloge.avancer(time::Duration::minutes(2));
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.quarantaines, bilan.reportees), (1, 0));
    assert_eq!(
        m.etat(piece).await,
        (
            EtatTraitement::Quarantaine,
            Some("indetermine".to_owned()),
            1
        )
    );
    assert_eq!(appels.load(Ordering::SeqCst), 2);
}

// --- Fichiers hostiles et replis manuels --------------------------------------------------------

#[tokio::test]
async fn un_fichier_refuse_par_le_bac_a_sable_n_atteint_pas_l_antivirus() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    // Un « PDF » tronqué et un exécutable stockés sous le type PDF (le dépôt les aurait refusés :
    // ici la défense en profondeur est éprouvée).
    for (contenu, code) in [
        (pdf_une_page()[..60].to_vec(), None),
        (
            b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff".to_vec(),
            Some("type_non_admis"),
        ),
    ] {
        let piece = m.recevoir(&contenu).await;
        let (av, appels) = antivirus(Ok(Verdict::Sain));
        let sup = m.superviseur(bac.clone(), av, 3).await;
        let bilan = sup.passer().await.unwrap();
        assert_eq!(bilan.manuelles, 1);
        assert_eq!(
            m.etat(piece).await,
            (EtatTraitement::Manuelle, Some("bac_a_sable".to_owned()), 1)
        );
        let a = m.analyse(piece, 1).await.unwrap();
        assert_eq!(a.bac_issue, "refuse");
        if let Some(code) = code {
            assert_eq!(a.code_erreur.as_deref(), Some(code));
        }
        assert_eq!(a.antivirus, None, "l'antivirus n'est pas interrogé");
        assert_eq!(appels.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn un_objet_altere_ou_absent_range_la_piece_en_traitement_manuel() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    // Objet altéré : l'empreinte recalculée ne correspond plus (F3.1).
    let altere = m.recevoir(&pdf_une_page()).await;
    let cle: String = sqlx::query_scalar("SELECT cle_objet FROM piece WHERE id = $1")
        .bind(altere)
        .fetch_one(&m.admin)
        .await
        .unwrap();
    assert_eq!(m.stockage.alterer(&cle, b"%PDF-1.7 autre contenu"), 1);
    // Objet absent : après les tentatives permises (une seule ici).
    let absent = m.recevoir(&pdf_une_page()).await;
    let cle: String = sqlx::query_scalar("SELECT cle_objet FROM piece WHERE id = $1")
        .bind(absent)
        .fetch_one(&m.admin)
        .await
        .unwrap();
    m.stockage.supprimer(&cle);
    let sup = m.superviseur(bac, av, 1).await;
    let bilan = sup.passer().await.unwrap();
    assert_eq!(bilan.manuelles, 2);
    assert_eq!(
        m.etat(altere).await,
        (EtatTraitement::Manuelle, Some("empreinte".to_owned()), 1)
    );
    assert_eq!(
        m.etat(absent).await,
        (EtatTraitement::Manuelle, Some("stockage".to_owned()), 1)
    );
    assert!(m.analyse(altere, 1).await.is_none());
    assert_eq!(appels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn un_bac_a_sable_qui_ne_se_confine_plus_est_rejoue_puis_la_piece_passe_en_manuel() {
    // Le faux worker se comporte comme le vrai tant que le drapeau existe (auto-test passé), puis
    // sort 78 : c'est un noyau ou un hôte qui a changé après le démarrage.
    let (Some(_), Some(_)) = (binaire_worker(), bac_reel().await) else {
        return;
    };
    let drapeau = drapeau_bascule();
    std::fs::write(&drapeau, b"").unwrap();
    let bac = bac_script("bascule", 20_000);
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 2).await;
    std::fs::remove_file(&drapeau).unwrap();

    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.reportees, bilan.manuelles), (1, 0));
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    m.horloge.avancer(time::Duration::minutes(2));
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.reportees, bilan.manuelles), (0, 1));
    assert_eq!(
        m.etat(piece).await,
        (EtatTraitement::Manuelle, Some("bac_a_sable".to_owned()), 1)
    );
    let a = m.analyse(piece, 1).await.unwrap();
    assert_eq!(a.bac_issue, "echec");
    assert_eq!(
        appels.load(Ordering::SeqCst),
        0,
        "rien n'est analysé sans bac à sable"
    );
    // Reprise : un traitement manuel peut être relancé (tentative suivante), jamais deux à la fois.
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(
        recevoir_piece(&mut tx, piece, time::OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
    assert!(
        !recevoir_piece(&mut tx, piece, time::OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
    tx.confirmer().await.unwrap();
    assert_eq!(m.etat(piece).await, (EtatTraitement::Recue, None, 2));
}

#[tokio::test]
async fn un_stockage_ou_un_antivirus_qui_ne_repond_pas_ne_bloque_pas_la_boucle() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let court = Reglages {
        delai_externe: Duration::from_millis(300),
        ..reglages(2)
    };
    // Stockage bloqué : le délai coupe l'appel, la tâche est rejouée puis la pièce est rangée.
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m
        .superviseur_avec(Arc::new(StockageBloque), bac.clone(), av, court)
        .await;
    let borne = Duration::from_secs(20);
    let bilan = tokio::time::timeout(borne, sup.passer())
        .await
        .expect("la boucle ne reste pas bloquée")
        .unwrap();
    assert_eq!((bilan.reportees, bilan.manuelles), (1, 0));
    m.horloge.avancer(time::Duration::minutes(2));
    let bilan = tokio::time::timeout(borne, sup.passer())
        .await
        .expect("la boucle ne reste pas bloquée")
        .unwrap();
    assert_eq!((bilan.reportees, bilan.manuelles), (0, 1));
    assert_eq!(
        m.etat(piece).await,
        (EtatTraitement::Manuelle, Some("stockage".to_owned()), 1)
    );
    // Antivirus bloqué : rejeu, puis quarantaine `indetermine` (jamais servi ni envoyé au modèle).
    let piece = m.recevoir(&pdf_une_page()).await;
    let sup = m
        .superviseur_avec(
            Arc::new(m.stockage.clone()),
            bac,
            Arc::new(AntivirusBloque),
            court,
        )
        .await;
    let bilan = tokio::time::timeout(borne, sup.passer())
        .await
        .expect("la boucle ne reste pas bloquée")
        .unwrap();
    assert_eq!((bilan.reportees, bilan.quarantaines), (1, 0));
    m.horloge.avancer(time::Duration::minutes(2));
    let bilan = tokio::time::timeout(borne, sup.passer())
        .await
        .expect("la boucle ne reste pas bloquée")
        .unwrap();
    assert_eq!((bilan.reportees, bilan.quarantaines), (0, 1));
    assert_eq!(
        m.etat(piece).await,
        (
            EtatTraitement::Quarantaine,
            Some("indetermine".to_owned()),
            1
        )
    );
}

#[tokio::test]
async fn un_type_reel_incoherent_avec_la_piece_est_refuse_sans_antivirus() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    // Un vrai PDF déposé sous le type `image/png` : le bac à sable voit un PDF, la pièce dit PNG
    // (ADR 0035 point 4 : message incohérent avec la pièce).
    let id = m.deposer_typee(&pdf_une_page(), "image/png").await;
    let piece = m.recevoir_deposee(id).await;
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.manuelles, bilan.analysees), (1, 0));
    assert_eq!(
        m.etat(piece).await,
        (EtatTraitement::Manuelle, Some("bac_a_sable".to_owned()), 1)
    );
    let a = m.analyse(piece, 1).await.unwrap();
    assert_eq!(a.bac_issue, "echec");
    assert_eq!(a.code_erreur.as_deref(), Some("sortie_invalide"));
    assert_eq!(a.antivirus, None);
    assert_eq!(appels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn un_plantage_apres_l_etat_et_avant_la_fin_de_la_tache_ne_refait_rien() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    // Un superviseur a pris la tâche et inscrit l'état `analysee`, puis s'est arrêté avant
    // `terminer` : la tâche reste `en_cours`, son bail échu.
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    ajouter_etat(
        &mut tx,
        piece,
        EtatTraitement::Analysee,
        None,
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    sqlx::query(
        "UPDATE tache SET etat = 'en_cours', prise = gen_random_uuid(), \
         reserve_jusqua = '2000-01-01T00:00:00Z', tentatives = 1 \
         WHERE nature = 'analyse' AND objet = $1",
    )
    .bind(piece)
    .execute(&m.admin)
    .await
    .unwrap();
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.sans_objet, bilan.erreurs), (1, 1, 0));
    assert_eq!(appels.load(Ordering::SeqCst), 0, "rien n'est refait");
    assert_eq!(m.etat(piece).await, (EtatTraitement::Analysee, None, 1));
    assert!(m.analyse(piece, 1).await.is_none());
    assert_eq!(
        m.tache(piece).await,
        ("terminee".to_owned(), Some("sans_objet".to_owned()), 2)
    );
}

#[tokio::test]
async fn deux_superviseurs_concurrents_n_analysent_jamais_deux_fois_la_meme_piece() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let mut pieces = Vec::new();
    for _ in 0..6 {
        pieces.push(m.recevoir(&pdf_une_page()).await);
    }
    let (av, appels) = antivirus(Ok(Verdict::Sain));
    let a = m.superviseur(bac.clone(), Arc::clone(&av), 3).await;
    let b = m.superviseur(bac, av, 3).await;
    let (ra, rb) = tokio::join!(a.passer(), b.passer());
    let (ra, rb) = (ra.unwrap(), rb.unwrap());
    assert_eq!(ra.analysees + rb.analysees, 6, "{ra:?} {rb:?}");
    assert_eq!((ra.erreurs, rb.erreurs), (0, 0));
    assert_eq!(appels.load(Ordering::SeqCst), 6, "une analyse par pièce");
    for piece in pieces {
        assert_eq!(m.etat(piece).await, (EtatTraitement::Analysee, None, 1));
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM analyse_piece WHERE piece_id = $1")
            .bind(piece)
            .fetch_one(&m.admin)
            .await
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(m.tache(piece).await.0, "terminee");
    }
}

#[tokio::test]
async fn une_tache_qui_echoue_toujours_est_abandonnee_au_plafond_des_prises() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    // Une panne persistante de l'écriture du verdict : un déclencheur d'essai (posé par
    // l'administrateur, retiré en fin d'essai et au début de chaque essai de ce fichier) refuse
    // toute ligne `analyse_piece`.
    sqlx::query(
        "CREATE OR REPLACE FUNCTION essai_echec() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'essai : panne persistante'; END $$",
    )
    .execute(&m.admin)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER essai_echec BEFORE INSERT ON analyse_piece \
         FOR EACH ROW EXECUTE FUNCTION essai_echec()",
    )
    .execute(&m.admin)
    .await
    .unwrap();
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 2).await;
    let issue = async {
        // Première prise : erreur, la tâche reste prise (reprise au bail).
        let bilan = sup.passer().await.unwrap();
        assert_eq!((bilan.erreurs, bilan.abandonnees), (1, 0));
        assert_eq!(m.tache(piece).await.0, "en_cours");
        // Bail échu : seconde prise, plafond atteint, la tâche est abandonnée.
        m.horloge.avancer(time::Duration::minutes(11));
        let bilan = sup.passer().await.unwrap();
        assert_eq!((bilan.erreurs, bilan.abandonnees), (1, 1));
        assert_eq!(
            m.tache(piece).await,
            ("terminee".to_owned(), Some("abandon".to_owned()), 2)
        );
        // Plus aucune reprise ; la pièce reste sans verdict.
        m.horloge.avancer(time::Duration::minutes(11));
        assert_eq!(sup.passer().await.unwrap().prises, 0);
        assert_eq!(m.etat(piece).await, (EtatTraitement::Recue, None, 1));
    };
    issue.await;
    retirer_panne_d_essai(&m.admin).await;
}

// --- États, tâches, droits ----------------------------------------------------------------------

#[tokio::test]
async fn les_transitions_suivent_l_adr_0039_en_rust_comme_en_base() {
    let m = monde().await;
    let piece = m.deposer(b"%PDF-1.7\n").await;
    let maintenant = time::OffsetDateTime::now_utc();
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    // Le premier état est `recue` ; rien d'autre.
    assert!(
        ajouter_etat(&mut tx, piece, EtatTraitement::Analysee, None, maintenant)
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();

    // Le déclencheur refuse de lui-même ce que le Rust refuserait, même par du SQL direct.
    let cas: [(&str, Option<&str>, i32, i32); 3] = [
        ("analysee", None, 1, 1),
        ("proposee", None, 1, 1),
        ("recue", None, 2, 1),
    ];
    for (etat, code, rang, tentative) in cas {
        let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
        let e = sqlx::query(
            "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
             etat, code, cree_le) VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
        )
        .bind(m.cabinet.cabinet.uuid())
        .bind(m.cabinet.dossier.uuid())
        .bind(piece)
        .bind(rang)
        .bind(tentative)
        .bind(etat)
        .bind(code)
        .execute(tx.connexion())
        .await;
        assert!(e.is_err(), "première ligne `{etat}` rang {rang} admise");
        tx.annuler().await.unwrap();
    }

    // Chemin nominal jusqu'à `proposee`, puis plus aucune sortie.
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    for (etat, code) in [
        (EtatTraitement::Recue, None),
        (EtatTraitement::Analysee, None),
        (EtatTraitement::Classee, None),
        (EtatTraitement::Extraite, None),
        (EtatTraitement::Proposee, None),
    ] {
        ajouter_etat(&mut tx, piece, etat, code, maintenant)
            .await
            .unwrap();
    }
    for vers in EtatTraitement::TOUS {
        assert!(
            ajouter_etat(&mut tx, piece, vers, Some("x"), maintenant)
                .await
                .is_err(),
            "proposee vers {}",
            vers.nom()
        );
    }
    tx.confirmer().await.unwrap();
    assert_eq!(m.etat(piece).await, (EtatTraitement::Proposee, None, 1));
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(!recevoir_piece(&mut tx, piece, maintenant).await.unwrap());
    tx.annuler().await.unwrap();

    // `manuelle` exige un code ; `manuelle` puis `recue` ouvre la tentative suivante.
    let autre = m.deposer(b"%PDF-1.7\n").await;
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    ajouter_etat(&mut tx, autre, EtatTraitement::Recue, None, maintenant)
        .await
        .unwrap();
    assert!(
        ajouter_etat(&mut tx, autre, EtatTraitement::Manuelle, None, maintenant)
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();
    // Codes stables (ADR 0039 point 3, plus `stockage` et `empreinte` de l'amendement de la PR 4).
    for (code, nom) in [
        (CodeManuel::BacASable, "bac_a_sable"),
        (CodeManuel::Antivirus, "antivirus"),
        (CodeManuel::Stockage, "stockage"),
        (CodeManuel::Empreinte, "empreinte"),
        (CodeManuel::Liberee, "liberee"),
    ] {
        assert_eq!(code.nom(), nom);
    }
}

/// Insère une ligne de traitement par du SQL direct (le rôle applicatif, sous RLS) : seules les
/// contraintes et le déclencheur de la base s'appliquent.
async fn inserer_brut(
    m: &Monde,
    piece: Uuid,
    rang: i32,
    etat: &str,
    code: Option<&str>,
) -> Result<(), sqlx::Error> {
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    let r = sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
         etat, code, cree_le) VALUES ($1, $2, $3, $4, 1, $5, $6, now())",
    )
    .bind(m.cabinet.cabinet.uuid())
    .bind(m.cabinet.dossier.uuid())
    .bind(piece)
    .bind(rang)
    .bind(etat)
    .bind(code)
    .execute(tx.connexion())
    .await
    .map(|_| ());
    if r.is_ok() {
        tx.confirmer().await.unwrap();
    } else {
        tx.annuler().await.unwrap();
    }
    r
}

#[tokio::test]
async fn les_contraintes_du_code_et_les_etats_terminaux_tiennent_par_sql_direct() {
    let m = monde().await;
    let piece = m.deposer(b"%PDF-1.7\n").await;
    inserer_brut(&m, piece, 1, "recue", None).await.unwrap();
    // `code` : jamais un texte libre (casse, espace, accent, longueur, vide).
    let long = "a".repeat(41);
    for code in [
        "Bac_A_Sable",
        "bac a sable",
        "bac-à-sable",
        long.as_str(),
        "",
    ] {
        assert!(
            inserer_brut(&m, piece, 2, "manuelle", Some(code))
                .await
                .is_err(),
            "code `{code}` admis"
        );
    }
    // `manuelle` exige un code ; `analysee` n'en admet pas.
    assert!(inserer_brut(&m, piece, 2, "manuelle", None).await.is_err());
    assert!(
        inserer_brut(&m, piece, 2, "analysee", Some("x"))
            .await
            .is_err()
    );
    // Les états terminaux n'ont aucune sortie : `quarantaine` ...
    inserer_brut(&m, piece, 2, "quarantaine", Some("infecte"))
        .await
        .unwrap();
    for vers in EtatTraitement::TOUS {
        let code = matches!(vers.nom(), "manuelle" | "quarantaine" | "refusee").then_some("x");
        assert!(
            inserer_brut(&m, piece, 3, vers.nom(), code).await.is_err(),
            "quarantaine vers {}",
            vers.nom()
        );
    }
    // ... et `refusee`.
    let autre = m.deposer(b"%PDF-1.7\n").await;
    for (rang, etat) in [
        (1, "recue"),
        (2, "analysee"),
        (3, "classee"),
        (4, "refusee"),
    ] {
        inserer_brut(&m, autre, rang, etat, None).await.unwrap();
    }
    for vers in EtatTraitement::TOUS {
        let code = matches!(vers.nom(), "manuelle" | "quarantaine" | "refusee").then_some("x");
        assert!(
            inserer_brut(&m, autre, 5, vers.nom(), code).await.is_err(),
            "refusee vers {}",
            vers.nom()
        );
    }
    // Ajout seul : ni UPDATE ni DELETE, même sous le contexte du dossier.
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(
        sqlx::query("UPDATE traitement_piece SET etat = 'recue'")
            .execute(tx.connexion())
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(
        sqlx::query("DELETE FROM traitement_piece")
            .execute(tx.connexion())
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();
}

#[tokio::test]
async fn la_planification_est_unique_par_piece_et_la_tache_ne_porte_que_des_identifiants() {
    let m = monde().await;
    let piece = m.recevoir(b"%PDF-1.7\n").await;
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(
        !planifier_analyse(&mut tx, piece).await.unwrap(),
        "déjà planifiée"
    );
    tx.annuler().await.unwrap();
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM tache WHERE nature = 'analyse' AND objet = $1")
            .bind(piece)
            .fetch_one(&m.admin)
            .await
            .unwrap();
    assert_eq!(n, 1);
    let (sujet, cab, dos): (String, Uuid, Uuid) = sqlx::query_as(
        "SELECT sujet, cabinet_cible, dossier_cible FROM tache WHERE nature = 'analyse' AND objet = $1",
    )
    .bind(piece)
    .fetch_one(&m.admin)
    .await
    .unwrap();
    assert_eq!(sujet, "piece");
    assert_eq!(
        (cab, dos),
        (m.cabinet.cabinet.uuid(), m.cabinet.dossier.uuid())
    );
}

#[tokio::test]
async fn les_tables_sont_sous_rls_forcee_en_ajout_seul_pour_le_role_applicatif() {
    let m = monde().await;
    for table in ["traitement_piece", "analyse_piece"] {
        let (rls, force): (bool, bool) = sqlx::query_as(
            "SELECT relrowsecurity, relforcerowsecurity FROM pg_class WHERE relname = $1",
        )
        .bind(table)
        .fetch_one(&m.admin)
        .await
        .unwrap();
        assert!(rls && force, "{table} : RLS activée et forcée");
        for (droit, attendu) in [
            ("SELECT", true),
            ("INSERT", true),
            ("UPDATE", false),
            ("DELETE", false),
            ("TRUNCATE", false),
        ] {
            let (a,): (bool,) =
                sqlx::query_as("SELECT has_table_privilege('sigma_application', $1, $2)")
                    .bind(table)
                    .bind(droit)
                    .fetch_one(&m.admin)
                    .await
                    .unwrap();
            assert_eq!(a, attendu, "{table} {droit}");
        }
    }
    // Aucune fonction SECURITY DEFINER dans les migrations de la PR.
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM pg_proc WHERE proname = 'traitement_piece_transition' AND prosecdef",
    )
    .fetch_one(&m.admin)
    .await
    .unwrap();
    assert_eq!(n, 0);
}

// --- Isolation entre tenants ---------------------------------------------------------------------

#[tokio::test]
async fn deux_cabinets_ne_voient_ni_ne_touchent_les_traitements_l_un_de_l_autre() {
    let Some(bac) = bac_reel().await else { return };
    let a = monde().await;
    let env = env().await;
    let b_cab = creer_cabinet(&env.admin, "Autre cabinet").await;
    let b = Monde {
        _garde: None,
        cabinet: b_cab,
        pool: a.pool.clone(),
        admin: a.admin.clone(),
        stockage: a.stockage.clone(),
        derives: a.derives.clone(),
        horloge: a.horloge.clone(),
    };
    let piece_a = a.recevoir(&pdf_une_page()).await;
    let piece_b = b.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    // Un seul superviseur traite les deux : chaque tâche s'exécute dans le contexte de SON dossier.
    let sup = a.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().analysees, 2);

    // Lecture : le contexte de B ne voit rien de A (et inversement), ni état ni analyse.
    for (courant, autre, piece_autre) in [(&b, &a, piece_a), (&a, &b, piece_b)] {
        let mut tx = ouvrir_transaction(&courant.pool, courant.contexte())
            .await
            .unwrap();
        assert!(etat_courant(&mut tx, piece_autre).await.unwrap().is_none());
        assert!(
            lire_analyse(&mut tx, piece_autre, 1)
                .await
                .unwrap()
                .is_none()
        );
        // Écriture : ni dans l'autre cabinet, ni dans un autre dossier du même cabinet (WITH CHECK).
        for (cab, dos) in [
            (autre.cabinet.cabinet.uuid(), autre.cabinet.dossier.uuid()),
            (
                courant.cabinet.cabinet.uuid(),
                courant.cabinet.autre_dossier.uuid(),
            ),
        ] {
            let e = sqlx::query(
                "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, \
                 etat, cree_le) VALUES ($1, $2, $3, 1, 1, 'recue', now())",
            )
            .bind(cab)
            .bind(dos)
            .bind(piece_autre)
            .execute(tx.connexion())
            .await
            .unwrap_err();
            assert_eq!(code_sql(&e).as_deref(), Some("42501"));
            tx = ouvrir_transaction(&courant.pool, courant.contexte())
                .await
                .unwrap();
        }
        // Le rôle applicatif ne modifie ni ne supprime (ajout seul).
        for sql in [
            "UPDATE traitement_piece SET etat = 'recue'",
            "DELETE FROM traitement_piece",
            "UPDATE analyse_piece SET pages = 1",
            "DELETE FROM analyse_piece",
        ] {
            let e = sqlx::query(sql).execute(tx.connexion()).await.unwrap_err();
            assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
            tx = ouvrir_transaction(&courant.pool, courant.contexte())
                .await
                .unwrap();
        }
        tx.annuler().await.unwrap();
    }
    // Chaque chaîne d'audit ne porte que ses propres entrées (acteur système, dossier du tenant).
    for (m, piece) in [(&a, piece_a), (&b, piece_b)] {
        let audit = m.audit().await;
        let propres = audit.iter().filter(|c| c.contains("AnalyserPiece")).count();
        assert_eq!(propres, 1);
        assert!(
            audit
                .iter()
                .all(|c| !c.contains(&piece.to_string()) || c.contains("AnalyserPiece"))
        );
    }
    assert!(
        a.audit()
            .await
            .iter()
            .all(|c| !c.contains(&piece_b.to_string()))
    );
    assert!(
        b.audit()
            .await
            .iter()
            .all(|c| !c.contains(&piece_a.to_string()))
    );
}

// --- Dépôt par la route ----------------------------------------------------------------------------

async fn deposer_par_la_route(
    analyse_active: bool,
    octets: &[u8],
) -> (Monde, String, axum::Router) {
    let m = monde().await;
    let env = env().await;
    let etat = Application::new(
        env.application.clone(),
        env.lecture_audit.clone(),
        Arc::new(Autorisation::charger().unwrap()),
        Arc::new(AuthentificationTest::default()),
        ReglagesServeur::new(ORIGINE.to_owned()),
    );
    let pieces = Pieces::new(Arc::new(m.stockage.clone()), ReglagesPieces::default());
    if analyse_active {
        pieces.activer_analyse();
    }
    etat.brancher_pieces(pieces).unwrap();
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/pieces",
        m.cabinet.cabinet, m.cabinet.dossier
    );
    let requete = Request::post(chemin)
        .header("origin", ORIGINE)
        .header("sec-fetch-site", "same-origin")
        .header("x-sigma-csrf", "1")
        .header("content-type", "application/octet-stream")
        .header(EN_TETE_UTILISATEUR, m.cabinet.collaborateur.to_string())
        .body(Body::from(octets.to_vec()))
        .unwrap();
    let routeur = routeur(&etat);
    let r = appeler(&routeur, requete).await;
    assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
    let id = r.json()["id"].as_str().unwrap().to_owned();
    (m, id, routeur)
}

#[tokio::test]
async fn le_depot_ne_planifie_l_analyse_que_si_le_pipeline_a_demarre() {
    for (active, octets) in [
        (false, pdf_une_page()),
        (true, pdf_une_page()),
        (true, png_de_controle()),
        (true, b"\xFF\xD8\xFF\xE0\0\x10JFIF\0".to_vec()),
    ] {
        let (m, id, _) = deposer_par_la_route(active, &octets).await;
        let id: Uuid = id.parse().unwrap();
        let (taches,): (i64,) =
            sqlx::query_as("SELECT count(*) FROM tache WHERE nature = 'analyse' AND objet = $1")
                .bind(id)
                .fetch_one(&m.admin)
                .await
                .unwrap();
        let (etats,): (i64,) =
            sqlx::query_as("SELECT count(*) FROM traitement_piece WHERE piece_id = $1")
                .bind(id)
                .fetch_one(&m.admin)
                .await
                .unwrap();
        let (source,): (Option<String>,) = sqlx::query_as("SELECT source FROM piece WHERE id = $1")
            .bind(id)
            .fetch_one(&m.admin)
            .await
            .unwrap();
        assert_eq!(source.as_deref(), Some("cabinet"));
        assert_eq!(
            (taches, etats),
            if active { (1, 1) } else { (0, 0) },
            "pipeline actif : {active}"
        );
    }
}

#[test]
fn les_bornes_de_test_sont_valides() {
    limites().valider().unwrap();
}

// --- Dérivés (L4 PR 4b) -------------------------------------------------------------------------

impl Monde {
    async fn derives_de(&self, piece: Uuid) -> Vec<api::base::traitement::Derive> {
        let mut tx = ouvrir_transaction(&self.pool, self.contexte())
            .await
            .unwrap();
        let d = lister_derives(&mut tx, piece).await.unwrap();
        tx.annuler().await.unwrap();
        d
    }

    async fn taches_de_purge(&self, piece: Uuid) -> Vec<String> {
        sqlx::query_scalar("SELECT etat FROM tache WHERE nature = 'purge' AND objet = $1")
            .bind(piece)
            .fetch_all(&self.admin)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn les_pages_ne_sont_ecrites_qu_apres_un_verdict_sain_puis_purgees() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().analysees, 1);

    // Une page, un objet PNG sous `<cabinet>/<dossier>/derive/<uuid>`, une ligne, une purge due.
    let derives = m.derives_de(piece).await;
    assert_eq!(derives.len(), 1);
    let d = &derives[0];
    assert!(d.cle.starts_with(&format!(
        "{}/{}/derive/",
        m.cabinet.cabinet, m.cabinet.dossier
    )));
    let png = m.derives.contenu(&d.cle).expect("objet écrit");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(i32::try_from(png.len()).unwrap(), d.taille);
    assert_eq!((d.tentative, d.page, d.purgee_le), (1, 1, None));
    assert_eq!(
        m.taches_de_purge(piece).await,
        vec!["en_attente".to_owned()]
    );
    assert!(
        m.audit()
            .await
            .iter()
            .any(|c| c.contains("AnalyserPiece") && c.contains("derives"))
    );

    // Avant l'échéance : rien n'est purgé.
    assert_eq!(sup.passer().await.unwrap().purgees, 0);
    assert!(m.derives.contient(&d.cle));
    // À l'échéance (72 h) : objet supprimé, ligne marquée, audit, tâche terminée ; une fois.
    m.horloge.avancer(time::Duration::hours(73));
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.purgees, bilan.erreurs), (1, 0));
    assert!(!m.derives.contient(&d.cle));
    assert!(m.derives_de(piece).await[0].purgee_le.is_some());
    assert_eq!(m.taches_de_purge(piece).await, vec!["terminee".to_owned()]);
    assert!(
        m.audit()
            .await
            .iter()
            .any(|c| c.contains("PurgerDerivesPiece"))
    );
    assert_eq!(sup.passer().await.unwrap().purgees, 0);
}

#[tokio::test]
async fn aucun_derive_pour_une_piece_infectee_indeterminee_ou_refusee() {
    let Some(bac) = bac_reel().await else { return };
    for contenu in [pdf_une_page(), pdf_une_page()[..60].to_vec()] {
        for verdict in [Verdict::Infecte, Verdict::Indetermine] {
            let m = monde().await;
            let piece = m.recevoir(&contenu).await;
            let (av, _) = antivirus(Ok(verdict));
            let sup = m.superviseur(bac.clone(), av, 3).await;
            sup.passer().await.unwrap();
            assert_eq!(m.derives.nombre(), 0);
            assert_eq!(m.derives_de(piece).await.len(), 0);
            assert_eq!(m.taches_de_purge(piece).await.len(), 0);
        }
    }
}

#[tokio::test]
async fn un_compartiment_de_derives_en_panne_est_rejoue_puis_la_piece_passe_en_manuel() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 2).await;
    m.derives.panne_ecriture.store(true, Ordering::SeqCst);
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.reportees, bilan.analysees), (1, 0));
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    // Rétabli : la reprise aboutit, rien d'orphelin.
    m.derives.panne_ecriture.store(false, Ordering::SeqCst);
    m.horloge.avancer(time::Duration::minutes(2));
    assert_eq!(sup.passer().await.unwrap().analysees, 1);
    assert_eq!(m.derives.nombre(), 1);

    // Panne persistante : à la dernière tentative, repli manuel `stockage`.
    let autre = m.recevoir(&pdf_une_page()).await;
    m.derives.panne_ecriture.store(true, Ordering::SeqCst);
    sup.passer().await.unwrap();
    m.horloge.avancer(time::Duration::minutes(2));
    let bilan = sup.passer().await.unwrap();
    assert_eq!(bilan.manuelles, 1);
    assert_eq!(
        m.etat(autre).await,
        (EtatTraitement::Manuelle, Some("stockage".to_owned()), 1)
    );
    assert_eq!(m.derives.nombre(), 1, "aucune page orpheline");
}

#[tokio::test]
async fn une_purge_impossible_est_reportee_sans_rien_marquer() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    sup.passer().await.unwrap();
    m.horloge.avancer(time::Duration::hours(73));
    m.derives.panne_suppression.store(true, Ordering::SeqCst);
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.purgees, bilan.purges_reportees), (0, 1));
    assert!(m.derives_de(piece).await[0].purgee_le.is_none());
    assert_eq!(m.derives.nombre(), 1);
    m.derives.panne_suppression.store(false, Ordering::SeqCst);
    m.horloge.avancer(time::Duration::minutes(5));
    assert_eq!(sup.passer().await.unwrap().purgees, 1);
    assert_eq!(m.derives.nombre(), 0);
}

#[tokio::test]
async fn des_pages_ecrites_dont_l_inscription_echoue_sont_retirees() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    // L'inscription des dérivés échoue après l'écriture des objets (déclencheur d'essai).
    for requete in [
        "CREATE OR REPLACE FUNCTION essai_echec() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'essai : panne persistante'; END $$",
        "CREATE TRIGGER essai_echec BEFORE INSERT ON derive_piece \
         FOR EACH ROW EXECUTE FUNCTION essai_echec()",
    ] {
        sqlx::query(requete).execute(&m.admin).await.unwrap();
    }
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.erreurs, bilan.analysees), (1, 0));
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    assert_eq!(m.derives.nombre(), 0, "aucune page orpheline");
    assert_eq!(m.derives_de(piece).await.len(), 0);
    retirer_panne_d_essai(&m.admin).await;
    // Panne levée : la reprise au bail aboutit et conserve ses pages.
    m.horloge.avancer(time::Duration::minutes(11));
    assert_eq!(sup.passer().await.unwrap().analysees, 1);
    assert_eq!(m.derives.nombre(), 1);
}

#[tokio::test]
async fn des_signatures_perimees_suspendent_les_analyses_sans_perdre_les_taches() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, appels, disponible) = antivirus_commutable(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    disponible.store(false, Ordering::SeqCst);
    let bilan = sup.passer().await.unwrap();
    assert!(bilan.suspendu);
    assert_eq!(bilan.prises, 0);
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    assert_eq!(m.tache(piece).await.0, "en_attente");
    assert_eq!(appels.load(Ordering::SeqCst), 0);
    disponible.store(true, Ordering::SeqCst);
    let bilan = sup.passer().await.unwrap();
    assert!(!bilan.suspendu);
    assert_eq!(bilan.analysees, 1);
}

#[tokio::test]
async fn les_derives_sont_sous_rls_forcee_et_seule_la_purge_est_modifiable() {
    let Some(bac) = bac_reel().await else { return };
    let a = monde().await;
    let piece = a.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = a.superviseur(bac, av, 3).await;
    sup.passer().await.unwrap();
    let env = env().await;
    let b = Monde {
        _garde: None,
        cabinet: creer_cabinet(&env.admin, "Autre cabinet").await,
        pool: a.pool.clone(),
        admin: a.admin.clone(),
        stockage: a.stockage.clone(),
        derives: a.derives.clone(),
        horloge: a.horloge.clone(),
    };
    // Un autre cabinet ne voit aucun dérivé de A, et ne peut ni en écrire ni en toucher.
    assert_eq!(b.derives_de(piece).await.len(), 0);
    let mut tx = ouvrir_transaction(&b.pool, b.contexte()).await.unwrap();
    for sql in [
        "UPDATE derive_piece SET purgee_le = now()",
        "DELETE FROM derive_piece",
    ] {
        let n = sqlx::query(sql).execute(tx.connexion()).await;
        match n {
            Ok(r) => assert_eq!(r.rows_affected(), 0, "{sql}"),
            Err(e) => assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}"),
        }
        tx = ouvrir_transaction(&b.pool, b.contexte()).await.unwrap();
    }
    tx.annuler().await.unwrap();
    // Dans son propre contexte : DELETE refusé, UPDATE d'une autre colonne refusé (droit), la
    // purge se fait une fois seulement (déclencheur).
    let mut tx = ouvrir_transaction(&a.pool, a.contexte()).await.unwrap();
    let e = sqlx::query("DELETE FROM derive_piece")
        .execute(tx.connexion())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    let mut tx = ouvrir_transaction(&a.pool, a.contexte()).await.unwrap();
    let e = sqlx::query("UPDATE derive_piece SET page = 2")
        .execute(tx.connexion())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    let mut tx = ouvrir_transaction(&a.pool, a.contexte()).await.unwrap();
    sqlx::query("UPDATE derive_piece SET purgee_le = now()")
        .execute(tx.connexion())
        .await
        .unwrap();
    let e = sqlx::query("UPDATE derive_piece SET purgee_le = now()")
        .execute(tx.connexion())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("23514"));
}

#[tokio::test]
async fn une_piece_en_quarantaine_n_est_jamais_servie_une_piece_analysee_l_est() {
    let Some(bac) = bac_reel().await else { return };
    for (verdict, statut) in [
        (Verdict::Infecte, StatusCode::CONFLICT),
        (Verdict::Indetermine, StatusCode::CONFLICT),
        (Verdict::Sain, StatusCode::OK),
    ] {
        let (m, id, routeur) = deposer_par_la_route(true, &pdf_une_page()).await;
        let (av, _) = antivirus(Ok(verdict));
        let sup = m.superviseur(bac.clone(), av, 3).await;
        assert_eq!(sup.passer().await.unwrap().prises, 1);
        let chemin = format!(
            "/api/cabinets/{}/dossiers/{}/pieces/{id}/contenu",
            m.cabinet.cabinet, m.cabinet.dossier
        );
        let r = lire(&routeur, &chemin, Some(m.cabinet.collaborateur)).await;
        assert_eq!(r.statut, statut, "{verdict:?} : {}", r.texte());
        if statut == StatusCode::CONFLICT {
            assert_eq!(r.texte(), r#"{"erreur":"piece_en_quarantaine"}"#);
            assert!(
                r.corps.is_empty() || r.texte().len() < 100,
                "aucun contenu servi"
            );
        }
    }
}

/// Poste un motif sur la route de libération.
async fn liberer_par_la_route(
    routeur: &axum::Router,
    m: &Monde,
    piece: &str,
    utilisateur: Uuid,
    corps: &str,
    anciennete: Option<i64>,
) -> commun::serveur::Reponse {
    let mut requete = Request::post(format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{piece}/liberation",
        m.cabinet.cabinet, m.cabinet.dossier
    ))
    .header("origin", ORIGINE)
    .header("sec-fetch-site", "same-origin")
    .header("x-sigma-csrf", "1")
    .header("content-type", "application/json")
    .header(EN_TETE_UTILISATEUR, utilisateur.to_string());
    if let Some(secondes) = anciennete {
        requete = requete.header(EN_TETE_ANCIENNETE, secondes.to_string());
    }
    appeler(routeur, requete.body(Body::from(corps.to_owned())).unwrap()).await
}

#[tokio::test]
async fn la_liberation_est_un_acte_d_administrateur_motive_et_journalise() {
    let Some(bac) = bac_reel().await else { return };
    let (m, id, routeur) = deposer_par_la_route(true, &pdf_une_page()).await;
    let piece: Uuid = id.parse().unwrap();
    let (av, _) = antivirus(Ok(Verdict::Infecte));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().quarantaines, 1);
    let contenu = format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{id}/contenu",
        m.cabinet.cabinet, m.cabinet.dossier
    );
    assert_eq!(
        lire(&routeur, &contenu, Some(m.cabinet.collaborateur))
            .await
            .statut,
        StatusCode::CONFLICT
    );
    let admin = m.cabinet.administrateur.uuid();
    // Le collaborateur, déposant, ne libère pas (Cedar : administrateur seul).
    let r = liberer_par_la_route(
        &routeur,
        &m,
        &id,
        m.cabinet.collaborateur.uuid(),
        r#"{"motif":"Faux positif"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN, "{}", r.texte());
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Quarantaine);
    // Motif absent, vide ou champ inconnu : 400, rien ne change.
    for corps in [r"{}", r#"{"motif":"  "}"#, r#"{"motif":"x","autre":1}"#] {
        let r = liberer_par_la_route(&routeur, &m, &id, admin, corps, None).await;
        assert_eq!(r.statut, StatusCode::BAD_REQUEST, "{corps} : {}", r.texte());
    }
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Quarantaine);
    // L'administrateur ré-authentifié (il y a deux minutes) libère : manuelle / liberee, même
    // tentative, la pièce est servie.
    let r = liberer_par_la_route(
        &routeur,
        &m,
        &id,
        admin,
        r#"{"motif":"Faux positif confirmé"}"#,
        Some(120),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(r.json()["traitement"]["etat"], "manuelle");
    assert_eq!(r.json()["traitement"]["code"], "liberee");
    assert_eq!(
        m.etat(piece).await,
        (EtatTraitement::Manuelle, Some("liberee".to_owned()), 1)
    );
    assert_eq!(
        lire(&routeur, &contenu, Some(m.cabinet.collaborateur))
            .await
            .statut,
        StatusCode::OK
    );
    // Une seconde libération : plus en quarantaine, 409 sans effet.
    let r = liberer_par_la_route(&routeur, &m, &id, admin, r#"{"motif":"Encore"}"#, None).await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(r.texte(), r#"{"erreur":"piece_hors_quarantaine"}"#);
    // Jamais remise dans le pipeline : le superviseur n'a rien à reprendre.
    assert_eq!(sup.passer().await.unwrap().prises, 0);
    // Audit chaîné : action, motif, états avant et après ; ni nom de fichier ni contenu.
    let audit = m.audit().await;
    let entree = audit
        .iter()
        .find(|c| c.contains("LibererQuarantaine"))
        .expect("entrée d'audit");
    assert!(entree.contains("Faux positif confirmé"), "{entree}");
    assert!(
        entree.contains("quarantaine") && entree.contains("liberee"),
        "{entree}"
    );
    assert!(!entree.contains("facture"), "{entree}");
    // La décision d'audit consigne la ré-authentification (session fraîche).
    assert!(entree.contains("reauthentification=oui"), "{entree}");
    assert_eq!(
        audit
            .iter()
            .filter(|c| c.contains("LibererQuarantaine"))
            .count(),
        1,
        "le refus et les erreurs n'écrivent rien"
    );
    // La liste expose l'état de traitement (codes seulement).
    let liste = lire(
        &routeur,
        &format!(
            "/api/cabinets/{}/dossiers/{}/pieces",
            m.cabinet.cabinet, m.cabinet.dossier
        ),
        Some(m.cabinet.administrateur),
    )
    .await;
    assert_eq!(liste.json()["pieces"][0]["traitement"]["code"], "liberee");
}

#[tokio::test]
async fn la_liberation_exige_une_reauthentification_recente() {
    let Some(bac) = bac_reel().await else { return };
    let (m, id, routeur) = deposer_par_la_route(true, &pdf_une_page()).await;
    let piece: Uuid = id.parse().unwrap();
    let (av, _) = antivirus(Ok(Verdict::Infecte));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().quarantaines, 1);
    let contenu = format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{id}/contenu",
        m.cabinet.cabinet, m.cabinet.dossier
    );
    let admin = m.cabinet.administrateur.uuid();
    // Ré-authentification (spec §21, ADR 0012) : l'administrateur dont la dernière vérification
    // date de plus de cinq minutes (ou est datée du futur) est refusé, sans aucun effet : la
    // pièce reste en quarantaine et n'est pas servie, aucune entrée d'audit n'est écrite.
    let avant = m.audit().await.len();
    let etat_avant = m.etat(piece).await;
    for age in [300, 301, 600, 3600, -60] {
        let r = liberer_par_la_route(
            &routeur,
            &m,
            &id,
            admin,
            r#"{"motif":"Faux positif confirmé"}"#,
            Some(age),
        )
        .await;
        assert_eq!(r.statut, StatusCode::FORBIDDEN, "âge {age} : {}", r.texte());
    }
    assert_eq!(m.etat(piece).await, etat_avant);
    assert_eq!(etat_avant.0, EtatTraitement::Quarantaine);
    assert_eq!(m.audit().await.len(), avant);
    assert_eq!(
        lire(&routeur, &contenu, Some(m.cabinet.administrateur))
            .await
            .statut,
        StatusCode::CONFLICT
    );
    // Vérifiée il y a quatre minutes : encore fraîche, la libération passe.
    let r = liberer_par_la_route(
        &routeur,
        &m,
        &id,
        admin,
        r#"{"motif":"Faux positif confirmé"}"#,
        Some(299),
    )
    .await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Manuelle);
    let audit = m.audit().await;
    assert_eq!(audit.len(), avant + 1);
}

#[tokio::test]
async fn une_piece_ecartee_ne_se_libere_pas() {
    let Some(bac) = bac_reel().await else { return };
    let (m, id, routeur) = deposer_par_la_route(true, &pdf_une_page()).await;
    let piece: Uuid = id.parse().unwrap();
    let (av, _) = antivirus(Ok(Verdict::Infecte));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().quarantaines, 1);
    // L'écart de L2 fonctionne sur une pièce en quarantaine ; la libération la voit absente.
    let ecart = Request::post(format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{id}/ecart",
        m.cabinet.cabinet, m.cabinet.dossier
    ))
    .header("origin", ORIGINE)
    .header("sec-fetch-site", "same-origin")
    .header("x-sigma-csrf", "1")
    .header("content-type", "application/json")
    .header(
        EN_TETE_UTILISATEUR,
        m.cabinet.administrateur.uuid().to_string(),
    )
    .body(Body::from(r#"{"motif":"Fichier infecté"}"#))
    .unwrap();
    assert_eq!(appeler(&routeur, ecart).await.statut, StatusCode::OK);
    let r = liberer_par_la_route(
        &routeur,
        &m,
        &id,
        m.cabinet.administrateur.uuid(),
        r#"{"motif":"Faux positif"}"#,
        None,
    )
    .await;
    assert_eq!(r.statut, StatusCode::NOT_FOUND, "{}", r.texte());
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Quarantaine);
}

#[tokio::test]
async fn la_liberation_ne_sort_de_la_quarantaine_que_par_le_code_liberee_en_base_aussi() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    // Hors quarantaine : ni la fonction, ni le code réservé, ni le SQL direct.
    let maintenant = time::OffsetDateTime::now_utc();
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert_eq!(
        liberer_quarantaine(&mut tx, piece, maintenant)
            .await
            .unwrap(),
        IssueLiberation::NonEnQuarantaine
    );
    assert!(
        ajouter_etat(
            &mut tx,
            piece,
            EtatTraitement::Manuelle,
            Some("liberee"),
            maintenant
        )
        .await
        .is_err()
    );
    tx.annuler().await.unwrap();
    assert!(
        inserer_brut(&m, piece, 2, "manuelle", Some("liberee"))
            .await
            .is_err()
    );
    // En quarantaine : SQL direct, seul `manuelle` + `liberee` sort, dans la même tentative.
    let (av, _) = antivirus(Ok(Verdict::Indetermine));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().quarantaines, 1);
    for (etat, code) in [
        ("manuelle", Some("autre")),
        ("manuelle", None),
        ("analysee", None),
        ("recue", None),
        ("quarantaine", Some("liberee")),
    ] {
        assert!(
            inserer_brut(&m, piece, 3, etat, code).await.is_err(),
            "{etat} {code:?}"
        );
    }
    inserer_brut(&m, piece, 3, "manuelle", Some("liberee"))
        .await
        .unwrap();
    assert_eq!(
        m.etat(piece).await,
        (EtatTraitement::Manuelle, Some("liberee".to_owned()), 1)
    );
    // Un retraitement humain (`manuelle -> recue`) ouvre une nouvelle tentative, jamais plus.
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    assert!(recevoir_piece(&mut tx, piece, maintenant).await.unwrap());
    tx.confirmer().await.unwrap();
    assert_eq!(m.etat(piece).await, (EtatTraitement::Recue, None, 2));
}

/// Choix Sigma, justifié dans l'ADR 0035 §K : seules les pièces **en quarantaine** (verdict
/// `infecte` ou `indetermine`, L4.md ligne « Antivirus ») ne sont jamais servies. Une pièce `recue`
/// (analyse en attente) ou `manuelle` (refusée par le bac à sable, jamais vue par l'antivirus) reste
/// téléchargeable comme en L2 : Odoo (`ir_binary.py:98`) et Tryton (`ir/attachment.py:39`) servent
/// tout attachement sans analyse, et la réponse est toujours une pièce jointe (`nosniff`, CSP
/// `sandbox`). Bloquer rendrait illisible une pièce légitime refusée pour une borne (nombre de pages)
/// sans voie de libération avant la plage `0690`–`0699`.
#[tokio::test]
async fn une_piece_recue_ou_manuelle_reste_servie_comme_en_l2() {
    let (m, id, routeur) = deposer_par_la_route(true, &pdf_une_page()).await;
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}/pieces/{id}/contenu",
        m.cabinet.cabinet, m.cabinet.dossier
    );
    // Reçue, pas encore analysée.
    let piece: Uuid = id.parse().unwrap();
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Recue);
    let r = lire(&routeur, &chemin, Some(m.cabinet.collaborateur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
    // Manuelle : le bac à sable a refusé le fichier (ici par un repli `bac_a_sable`).
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    ajouter_etat(
        &mut tx,
        piece,
        EtatTraitement::Manuelle,
        Some(CodeManuel::BacASable.nom()),
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    let r = lire(&routeur, &chemin, Some(m.cabinet.collaborateur)).await;
    assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
}

async fn planifier(m: &Monde, piece: Uuid, echeance: time::OffsetDateTime) -> bool {
    let mut tx = ouvrir_transaction(&m.pool, m.contexte()).await.unwrap();
    let ajoutee = planifier_purge(&mut tx, piece, echeance).await.unwrap();
    tx.confirmer().await.unwrap();
    ajoutee
}

#[tokio::test]
async fn une_nouvelle_analyse_pendant_une_purge_en_cours_a_sa_propre_purge() {
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let (av, _) = antivirus(Ok(Verdict::Sain));
    let sup = m.superviseur(bac, av, 3).await;
    assert_eq!(sup.passer().await.unwrap().analysees, 1);
    assert_eq!(
        m.taches_de_purge(piece).await,
        vec!["en_attente".to_owned()]
    );
    let plus_tard = time::OffsetDateTime::now_utc() + time::Duration::days(10);
    // Une purge attend déjà : elle couvrira aussi les nouveaux dérivés, rien n'est ajouté.
    assert!(!planifier(&m, piece, plus_tard).await);
    // La purge est prise (en cours) : ses dérivés ont pu être listés avant ceux d'une nouvelle
    // analyse, qui planifie donc la sienne ; une troisième ne s'ajoute pas.
    sqlx::query(
        "UPDATE tache SET etat = 'en_cours', prise = gen_random_uuid(), \
         reserve_jusqua = '2000-01-01T00:00:00Z' WHERE nature = 'purge' AND objet = $1",
    )
    .bind(piece)
    .execute(&m.admin)
    .await
    .unwrap();
    assert!(planifier(&m, piece, plus_tard).await);
    assert!(!planifier(&m, piece, plus_tard).await);
    // La purge en cours échoue (compartiment injoignable) : elle se **fusionne** dans celle qui
    // attend au lieu de se heurter à l'unicité, et rien n'est marqué purgé.
    m.horloge.avancer(time::Duration::hours(73));
    m.derives.panne_suppression.store(true, Ordering::SeqCst);
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.purgees, bilan.erreurs), (0, 0));
    let mut etats = m.taches_de_purge(piece).await;
    etats.sort();
    assert_eq!(etats, vec!["en_attente".to_owned(), "terminee".to_owned()]);
    let (issue,): (Option<String>,) = sqlx::query_as(
        "SELECT derniere_issue FROM tache WHERE nature = 'purge' AND objet = $1 \
         AND etat = 'terminee'",
    )
    .bind(piece)
    .fetch_one(&m.admin)
    .await
    .unwrap();
    assert_eq!(issue.as_deref(), Some("fusionnee"));
    assert!(m.derives_de(piece).await[0].purgee_le.is_none());
    // La purge restante aboutit à son échéance.
    m.derives.panne_suppression.store(false, Ordering::SeqCst);
    m.horloge.avancer(time::Duration::days(11));
    assert_eq!(sup.passer().await.unwrap().purgees, 1);
    assert_eq!(m.derives.nombre(), 0);
}

#[tokio::test]
async fn le_pipeline_complet_avec_le_vrai_clamd() {
    let Ok(adresse) = std::env::var("SIGMA_TEST_CLAMAV_ADRESSE") else {
        assert!(
            std::env::var_os("SIGMA_TEST_CLAMAV_EXIGE").is_none(),
            "SIGMA_TEST_CLAMAV_ADRESSE absente alors que SIGMA_TEST_CLAMAV_EXIGE est définie"
        );
        eprintln!("SAUT : aucun service clamd");
        return;
    };
    let Some(bac) = bac_reel().await else { return };
    let m = monde().await;
    let piece = m.recevoir(&pdf_une_page()).await;
    let clamav: Arc<dyn Antivirus> = Arc::new(api::superviseur::clamav::Clamav::new(
        api::superviseur::clamav::ReglagesClamav {
            adresse,
            delai: Duration::from_secs(60),
            age_max: time::Duration::hours(24 * 14),
        },
        Arc::new(api::serveur::HorlogeSysteme),
    ));
    // Horloge du système : les signatures du service sont datées de l'heure réelle.
    let sup = demarrer(
        m.pool.clone(),
        Arc::new(m.stockage.clone()),
        Some(Arc::new(m.derives.clone())),
        bac,
        Some(clamav),
        Arc::new(api::serveur::HorlogeSysteme),
        reglages(3),
    )
    .await
    .expect("le pipeline démarre avec le vrai clamd");
    let bilan = sup.passer().await.unwrap();
    assert_eq!((bilan.analysees, bilan.quarantaines), (1, 0), "{bilan:?}");
    assert_eq!(m.etat(piece).await.0, EtatTraitement::Analysee);
    assert_eq!(m.derives.nombre(), 1);
}
