//! Réception du dépôt par courriel : travailleur, purge, verdicts, plafonds (L4 PR 14b-2b-1 ;
//! ADR 0044 amendements du 2026-12-23 au 2026-12-25), sous les rôles réels (`sigma_courriel`,
//! `sigma_application` pour la seule résolution de l'utilisateur technique).
//!
//! Les tests partagent la file (table globale) : ils se **sérialisent** par un verrou de binaire
//! et vident la file avant de commencer, pour qu'aucun ne traite le message d'un autre.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod commun;

use std::fmt::Write as _;
use std::sync::Arc;

use api::base::reception_courriel::{
    CodeCompteur, Consignation, NouvelleAttente, VerdictRelais, ouvrir_transaction_courriel,
    verifier_role_courriel,
};
use api::reception_courriel::config::ReglagesReception;
use api::reception_courriel::{Composants, Echec, Purgeur, Traiteur, depuis_base};
use authz::Autorisation;
use base64ct::{Base64, Encoding};
use commun::pieces::{StockageMemoire, pieces_memoire};
use commun::serveur::HorlogeTest;
use commun::{CabinetTest, ROLE_COURRIEL, code_sql, creer_cabinet, env, pool_sous_role};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

static VERROU: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const PIECE_TAILLE: usize = 20 * 1024 * 1024;
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0, 1, 2, 3,
];

fn pdf_neuf() -> Vec<u8> {
    format!("%PDF-1.4\n% piece de test {}\n", Uuid::new_v4()).into_bytes()
}

fn jeton_neuf() -> Vec<u8> {
    let mut e = Uuid::new_v4().as_bytes().to_vec();
    e.extend_from_slice(Uuid::new_v4().as_bytes());
    e
}

/// Message de test : (type, nom, octets) par pièce jointe.
fn message(expediteur: &str, identifiant: &str, jointes: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut m = format!(
        "From: Jean <{expediteur}>\r\nMessage-ID: <{identifiant}>\r\nSubject: objet secret {identifiant}\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"FR\"\r\n\r\npreambule\r\n\
         --FR\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nbonjour\r\n"
    );
    for (type_, nom, octets) in jointes {
        let b64 = Base64::encode_string(octets);
        let lignes: Vec<&str> = b64
            .as_bytes()
            .chunks(60)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        let _ = write!(
            m,
            "--FR\r\nContent-Type: {type_}; name=\"{nom}\"\r\nContent-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"{nom}\"\r\n\r\n{}\r\n",
            lignes.join("\r\n")
        );
    }
    m.push_str("--FR--\r\nepilogue\r\n");
    m.into_bytes()
}

struct Adresse {
    id: Uuid,
    jeton: Vec<u8>,
}

/// Adresse de dépôt (super-utilisateur : mise en place seulement).
async fn adresse(admin: &PgPool, c: &CabinetTest, dossier: Uuid, vivante: bool) -> Adresse {
    let id = Uuid::new_v4();
    let jeton = jeton_neuf();
    sqlx::query(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par, \
         revoquee_le, revoquee_par, motif_revocation) \
         VALUES ($1, $2, $3, $4, now(), $5, CASE WHEN $6 THEN NULL ELSE now() END, \
                 CASE WHEN $6 THEN NULL ELSE $5 END, CASE WHEN $6 THEN NULL ELSE 'revoquee' END)",
    )
    .bind(c.cabinet.uuid())
    .bind(dossier)
    .bind(id)
    .bind(&jeton)
    .bind(c.administrateur.uuid())
    .bind(vivante)
    .execute(admin)
    .await
    .unwrap();
    Adresse { id, jeton }
}

struct Banc {
    admin: PgPool,
    pool: PgPool,
    stockage: StockageMemoire,
    horloge: HorlogeTest,
    traiteur: Traiteur,
    reglages: ReglagesReception,
    _verrou: tokio::sync::MutexGuard<'static, ()>,
}

fn reglages_de_test() -> ReglagesReception {
    let mut r = ReglagesReception::pour(PIECE_TAILLE);
    r.lot = 100;
    r
}

async fn banc_avec(reglages: ReglagesReception, analyse: bool) -> Banc {
    let verrou = VERROU.lock().await;
    let e = env().await;
    let pool = pool_sous_role(ROLE_COURRIEL).await;
    let stockage = StockageMemoire::default();
    let horloge = HorlogeTest::default();
    let pieces = Arc::new(pieces_memoire(&stockage));
    if analyse {
        pieces.activer_analyse();
    }
    let traiteur = Traiteur::nouveau(Composants {
        pool: pool.clone(),
        pool_application: e.application.clone(),
        pieces,
        registre: Arc::new(fiscal::Registre::officiel().unwrap()),
        autorisation: Arc::new(Autorisation::charger().unwrap()),
        horloge: Arc::new(horloge.clone()),
        reglages,
    })
    .await
    .unwrap();
    let banc = Banc {
        admin: e.admin,
        pool,
        stockage,
        horloge,
        traiteur,
        reglages,
        _verrou: verrou,
    };
    banc.vider().await;
    banc
}

async fn banc() -> Banc {
    banc_avec(reglages_de_test(), true).await
}

impl Banc {
    /// Vide la file (restes d'autres tests) : plus aucun message ne reste à traiter.
    async fn vider(&self) {
        sqlx::query("DELETE FROM courriel_attente")
            .execute(&self.admin)
            .await
            .unwrap();
    }

    async fn consigner(
        &self,
        a: &Adresse,
        corps: &[u8],
        verdicts: (VerdictRelais, VerdictRelais, VerdictRelais),
    ) -> Consignation {
        let recu_le = self.horloge.maintenant_micro();
        let empreinte = Sha256::digest(corps);
        let mut tx = ouvrir_transaction_courriel(&self.pool).await.unwrap();
        let r = tx
            .consigner(&NouvelleAttente {
                recu_le,
                expire_le: recu_le + self.reglages.vie,
                jeton_hache: &a.jeton,
                spf: verdicts.0,
                dkim: verdicts.1,
                dmarc: verdicts.2,
                empreinte: &empreinte,
                corps,
            })
            .await
            .unwrap();
        tx.confirmer().await.unwrap();
        r
    }

    async fn envoyer(&self, a: &Adresse, corps: &[u8]) -> Consignation {
        self.consigner(
            a,
            corps,
            (
                VerdictRelais::Pass,
                VerdictRelais::Pass,
                VerdictRelais::Pass,
            ),
        )
        .await
    }

    /// Passages jusqu'à ce que plus rien ne soit pris.
    async fn traiter(&self) {
        for _ in 0..5 {
            let bilan = self.traiteur.passer().await.unwrap();
            if bilan.prises == 0 {
                return;
            }
        }
    }

    async fn file(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM courriel_attente")
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }

    async fn compteur(&self, code: CodeCompteur) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(nombre), 0)::bigint FROM courriel_compteur WHERE code = $1",
        )
        .bind(code.nom())
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }

    async fn technique(&self) -> Uuid {
        sqlx::query_scalar("SELECT id FROM utilisateur WHERE technique = 'depot_courriel'")
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }

    async fn recus(&self, dossier: Uuid) -> Vec<(String, i32, i32, bool)> {
        sqlx::query_as(
            "SELECT issue, pieces_deposees, pieces_ecartees, marque FROM courriel_recu \
             WHERE dossier_id = $1 ORDER BY recu_le, id",
        )
        .bind(dossier)
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }

    async fn pieces(&self, dossier: Uuid) -> Vec<(Uuid, Option<String>, String, String)> {
        sqlx::query_as(
            "SELECT deposee_par, source, nature, type_contenu FROM piece WHERE dossier_id = $1 \
             ORDER BY deposee_le, id",
        )
        .bind(dossier)
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }

    async fn audit(&self, dossier: Uuid) -> String {
        sqlx::query_scalar::<_, String>(
            "SELECT COALESCE(string_agg(contenu, E'\\n' ORDER BY rang), '') FROM audit_dossier \
             WHERE dossier_id = $1",
        )
        .bind(dossier)
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }
}

trait HorlogeMicro {
    fn maintenant_micro(&self) -> OffsetDateTime;
}

impl HorlogeMicro for HorlogeTest {
    fn maintenant_micro(&self) -> OffsetDateTime {
        use api::serveur::session::Horloge;
        let i = self.maintenant();
        i.replace_nanosecond(i.nanosecond() / 1000 * 1000).unwrap()
    }
}

// --- Dépôt nominal --------------------------------------------------------------------------

#[tokio::test]
async fn un_message_depose_ses_pieces_au_nom_de_l_utilisateur_technique() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel dépôt").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let pdf = pdf_neuf();
    let corps = message(
        "secret.expediteur@exemple.org",
        "id-secret-1@exemple.org",
        &[
            ("application/pdf", "facture-secrete.pdf", &pdf),
            ("image/png", "scan.png", PNG),
        ],
    );
    assert!(matches!(
        b.envoyer(&a, &corps).await,
        Consignation::Consignee(_)
    ));
    b.traiter().await;
    assert_eq!(b.file().await, 0);
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("depose".to_owned(), 2, 0, false)]
    );
    // Conditions (d) : seul l'utilisateur technique dépose, jamais un autre identifiant.
    let technique = b.technique().await;
    assert_eq!(b.traiteur.deposant().uuid(), technique);
    let pieces = b.pieces(c.dossier.uuid()).await;
    assert_eq!(pieces.len(), 2);
    for (par, source, nature, _) in &pieces {
        assert_eq!(*par, technique);
        assert_eq!(source.as_deref(), Some("courriel"));
        assert_eq!(nature, "externe");
    }
    assert_ne!(technique, c.administrateur.uuid());
    assert_ne!(technique, c.collaborateur.uuid());
    // Même chemin que tout dépôt : traitement `recue` et tâche `analyse` par pièce, objet stocké.
    let (recues, taches): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM traitement_piece WHERE dossier_id = $1 AND etat = 'recue'), \
                (SELECT count(*) FROM tache WHERE dossier_cible = $1 AND nature = 'analyse')",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!((recues, taches), (2, 2));
    assert_eq!(b.stockage.nombre(), 2);
    // Registre : un verdict par pièce, avec rang et nom assaini.
    let registre: Vec<(i32, String, Option<String>)> = sqlx::query_as(
        "SELECT rang, verdict, nom FROM courriel_recu_piece WHERE dossier_id = $1 ORDER BY rang",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(
        registre,
        vec![
            (
                3,
                "deposee".to_owned(),
                Some("facture-secrete.pdf".to_owned())
            ),
            (4, "deposee".to_owned(), Some("scan.png".to_owned())),
        ]
    );
    // Aucune donnée personnelle à l'audit : ni expéditeur, ni identifiant, ni objet, ni nom.
    let audit = b.audit(c.dossier.uuid()).await;
    assert!(audit.contains("depot_courriel"), "{audit}");
    for personnelle in [
        "secret.expediteur",
        "id-secret",
        "objet secret",
        "facture-secrete",
        "scan.png",
    ] {
        assert!(!audit.contains(personnelle), "donnée personnelle à l'audit");
    }
}

#[tokio::test]
async fn deux_dossiers_d_un_meme_cabinet_et_deux_cabinets_restent_isoles() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel isolation A").await;
    let autre = creer_cabinet(&b.admin, "Cabinet courriel isolation B").await;
    let a1 = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let a2 = adresse(&b.admin, &c, c.autre_dossier.uuid(), true).await;
    let a3 = adresse(&b.admin, &autre, autre.dossier.uuid(), true).await;
    let pdf = pdf_neuf();
    // La même pièce arrive aux trois adresses : le doublon se juge **par dossier**.
    for (adr, id) in [(&a1, "m1"), (&a2, "m2"), (&a3, "m3")] {
        let corps = message("x@exemple.org", id, &[("application/pdf", "f.pdf", &pdf)]);
        b.envoyer(adr, &corps).await;
    }
    b.traiter().await;
    for d in [
        c.dossier.uuid(),
        c.autre_dossier.uuid(),
        autre.dossier.uuid(),
    ] {
        assert_eq!(b.recus(d).await, vec![("depose".to_owned(), 1, 0, false)]);
        assert_eq!(b.pieces(d).await.len(), 1);
    }
    let _ = (a1.id, a2.id, a3.id);
}

// --- Adresses inconnue et révoquée ----------------------------------------------------------

#[tokio::test]
async fn une_adresse_inconnue_n_est_jamais_lue_et_une_adresse_revoquee_laisse_une_trace_plafonnee()
{
    let mut r = reglages_de_test();
    r.plafond_traces_heure = 2;
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel adresses").await;
    let inconnue = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    let fermee = adresse(&b.admin, &c, c.dossier.uuid(), false).await;
    let avant = b.compteur(CodeCompteur::AdresseInconnue).await;
    b.envoyer(
        &inconnue,
        &message(
            "x@exemple.org",
            "i1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    b.traiter().await;
    assert_eq!(b.compteur(CodeCompteur::AdresseInconnue).await, avant + 1);
    assert_eq!(b.file().await, 0);
    // Adresse fermée : trois messages, deux lignes (plafond), un compteur ; rien n'est lu.
    let plafonnee = b.compteur(CodeCompteur::TracePlafonnee).await;
    for i in 0..3 {
        let corps = message(
            "x@exemple.org",
            &format!("r{i}"),
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        );
        b.envoyer(&fermee, &corps).await;
    }
    b.traiter().await;
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![
            ("adresse_revoquee".to_owned(), 0, 0, false),
            ("adresse_revoquee".to_owned(), 0, 0, false)
        ]
    );
    assert_eq!(
        b.compteur(CodeCompteur::TracePlafonnee).await,
        plafonnee + 1
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 0);
    let sans_expediteur: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM courriel_recu WHERE dossier_id = $1 \
         AND (expediteur IS NOT NULL OR empreinte IS NOT NULL OR identifiant_hache IS NOT NULL)",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(sans_expediteur, 0);
}

// --- Rejeu, quotas, refus -------------------------------------------------------------------

#[tokio::test]
async fn un_message_deja_recu_n_ajoute_rien() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel rejeu").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let corps = message(
        "x@exemple.org",
        "rejeu-1",
        &[("application/pdf", "f.pdf", &pdf_neuf())],
    );
    // Dans la file : même jeton, même corps = un seul message.
    assert!(matches!(
        b.envoyer(&a, &corps).await,
        Consignation::Consignee(_)
    ));
    assert_eq!(b.envoyer(&a, &corps).await, Consignation::Rejeu);
    b.traiter().await;
    // Après le traitement : une nouvelle livraison du même message est un rejeu.
    let avant = b.compteur(CodeCompteur::Rejeu).await;
    assert!(matches!(
        b.envoyer(&a, &corps).await,
        Consignation::Consignee(_)
    ));
    b.traiter().await;
    assert_eq!(b.compteur(CodeCompteur::Rejeu).await, avant + 1);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 1);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

#[tokio::test]
async fn sans_piece_admissible_le_refus_est_trace_et_les_ecarts_sont_au_registre() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel sans pièce").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Texte seul, puis un exécutable déguisé en PDF (signature fausse) et un type non admis.
    b.envoyer(&a, &message("x@exemple.org", "s1", &[])).await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "s2",
            &[
                ("application/pdf", "faux.pdf", b"MZ\x90\x00 un executable"),
                ("application/zip", "x.zip", b"PK\x03\x04zip"),
            ],
        ),
    )
    .await;
    b.traiter().await;
    let recus = b.recus(c.dossier.uuid()).await;
    assert_eq!(recus.len(), 2);
    assert!(
        recus
            .iter()
            .all(|(i, d, _, _)| i == "sans_piece" && *d == 0)
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    let motifs: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT verdict, motif FROM courriel_recu_piece WHERE dossier_id = $1 ORDER BY motif",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(motifs.len(), 2);
    assert!(
        motifs
            .iter()
            .all(|(v, m)| v == "ecartee" && m.as_deref() == Some("type_non_admis"))
    );
}

#[tokio::test]
async fn un_message_hors_bornes_est_refuse_par_l_analyseur() {
    let mut r = reglages_de_test();
    r.limites.pieces = 1;
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel bornes").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let corps = message(
        "x@exemple.org",
        "b1",
        &[
            ("application/pdf", "a.pdf", &pdf_neuf()),
            ("application/pdf", "b.pdf", &pdf_neuf()),
        ],
    );
    b.envoyer(&a, &corps).await;
    b.traiter().await;
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("refus_analyseur".to_owned(), 0, 0, false)]
    );
    let (refus, exp): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT refus, expediteur FROM courriel_recu WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!(refus.as_deref(), Some("trop_de_pieces"));
    assert_eq!(exp, None);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
}

#[tokio::test]
async fn les_plafonds_par_adresse_et_par_expediteur_limitent_les_depots() {
    let mut r = reglages_de_test();
    r.plafond_adresse_heure = 1;
    r.plafond_traces_heure = 1;
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel plafonds").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    for i in 0..3 {
        let corps = message(
            "x@exemple.org",
            &format!("q{i}"),
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        );
        b.envoyer(&a, &corps).await;
        b.traiter().await;
    }
    // Un dépôt, une ligne `quota` (plafond de traces = 1), le troisième seulement compté.
    let mut issues: Vec<String> = b
        .recus(c.dossier.uuid())
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    issues.sort();
    assert_eq!(issues, vec!["depose".to_owned(), "quota".to_owned()]);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);

    // Par expéditeur indiqué : sur une autre adresse, un plafond d'un message par heure.
    let autre = creer_cabinet(&b.admin, "Cabinet courriel plafond expéditeur").await;
    let a2 = adresse(&b.admin, &autre, autre.dossier.uuid(), true).await;
    let mut reglages = b.reglages;
    reglages.plafond_expediteur_heure = 1;
    drop(b);
    let b = banc_avec(reglages, true).await;
    for i in 0..2 {
        let corps = message(
            "meme@exemple.org",
            &format!("e{i}"),
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        );
        b.envoyer(&a2, &corps).await;
        b.traiter().await;
    }
    let mut issues: Vec<String> = b
        .recus(autre.dossier.uuid())
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    issues.sort();
    assert_eq!(issues, vec!["depose".to_owned(), "quota".to_owned()]);
}

// --- Verdicts du relais ---------------------------------------------------------------------

#[tokio::test]
async fn un_echec_d_authentification_marque_ou_rejette_selon_le_reglage() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel verdicts").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // `temperror` et `none` ne sont pas des échecs ; `fail` marque.
    let jointe = |id: &str| {
        message(
            "x@exemple.org",
            id,
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        )
    };
    b.consigner(
        &a,
        &jointe("v1"),
        (
            VerdictRelais::Pass,
            VerdictRelais::Aucun,
            VerdictRelais::ErreurTemporaire,
        ),
    )
    .await;
    b.consigner(
        &a,
        &jointe("v2"),
        (
            VerdictRelais::Fail,
            VerdictRelais::Pass,
            VerdictRelais::Pass,
        ),
    )
    .await;
    b.traiter().await;
    let mut recus = b.recus(c.dossier.uuid()).await;
    recus.sort_by_key(|r| r.3);
    assert_eq!(
        recus,
        vec![
            ("depose".to_owned(), 1, 0, false),
            ("depose".to_owned(), 1, 0, true)
        ]
    );
    let verdicts: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT spf, dkim, dmarc FROM courriel_recu WHERE dossier_id = $1 AND marque",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(
        verdicts,
        vec![("fail".to_owned(), "pass".to_owned(), "pass".to_owned())]
    );

    // Réglage « rejeter » : le message est écarté, le verdict reste consigné, aucune pièce.
    let mut r = reglages_de_test();
    r.rejeter_echec_auth = true;
    drop(b);
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel verdicts rejet").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.consigner(
        &a,
        &jointe("v3"),
        (
            VerdictRelais::Pass,
            VerdictRelais::Fail,
            VerdictRelais::Pass,
        ),
    )
    .await;
    b.traiter().await;
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("verdict_rejete".to_owned(), 0, 0, false)]
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
}

// --- Doublons -------------------------------------------------------------------------------

#[tokio::test]
async fn une_piece_deja_recue_n_est_pas_redeposee() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel doublons").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let pdf = pdf_neuf();
    // Deux fois la même pièce dans un message : une pièce, un doublon.
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "d1",
            &[
                ("application/pdf", "a.pdf", &pdf),
                ("application/pdf", "b.pdf", &pdf),
            ],
        ),
    )
    .await;
    b.traiter().await;
    assert_eq!(
        b.recus(c.dossier.uuid()).await,
        vec![("depose".to_owned(), 1, 1, false)]
    );
    // Même pièce dans un autre message : plus rien de déposé.
    b.envoyer(
        &a,
        &message("x@exemple.org", "d2", &[("application/pdf", "c.pdf", &pdf)]),
    )
    .await;
    b.traiter().await;
    let mut issues: Vec<String> = b
        .recus(c.dossier.uuid())
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    issues.sort();
    assert_eq!(issues, vec!["depose".to_owned(), "sans_piece".to_owned()]);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
    let doublons: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM courriel_recu_piece WHERE dossier_id = $1 AND verdict = 'doublon' \
         AND doublon_de IS NOT NULL AND piece_id IS NULL",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(doublons, 2);
    assert_eq!(b.stockage.nombre(), 1);
}

// --- Travailleur : échecs, abandons ---------------------------------------------------------

#[tokio::test]
async fn sans_analyse_active_rien_n_est_pris() {
    let b = banc_avec(reglages_de_test(), false).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel sans analyse").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "n1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    let bilan = b.traiteur.passer().await.unwrap();
    assert_eq!(bilan.prises, 0);
    assert_eq!(b.file().await, 1);
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 0);
}

#[tokio::test]
async fn un_message_trop_repris_ou_altere_est_abandonne_sans_donnee_personnelle() {
    let mut r = reglages_de_test();
    r.tentatives_max = 1;
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel abandons").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Trop de prises : la ligne est déjà à son maximum quand le travailleur la prend.
    let corps = message(
        "x@exemple.org",
        "t1",
        &[("application/pdf", "f.pdf", &pdf_neuf())],
    );
    b.envoyer(&a, &corps).await;
    sqlx::query("UPDATE courriel_attente SET tentatives = 1")
        .execute(&b.admin)
        .await
        .unwrap();
    // Corps altéré depuis la réception : l'empreinte ne correspond plus.
    let altere = message(
        "x@exemple.org",
        "t2",
        &[("application/pdf", "f.pdf", &pdf_neuf())],
    );
    let mut tx = ouvrir_transaction_courriel(&b.pool).await.unwrap();
    let maintenant = b.horloge.maintenant_micro();
    tx.consigner(&NouvelleAttente {
        recu_le: maintenant,
        expire_le: maintenant + time::Duration::HOUR,
        jeton_hache: &a.jeton,
        spf: VerdictRelais::Pass,
        dkim: VerdictRelais::Pass,
        dmarc: VerdictRelais::Pass,
        empreinte: &Sha256::digest(b"autre corps"),
        corps: &altere,
    })
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    b.traiter().await;
    assert_eq!(b.file().await, 0);
    let mut motifs: Vec<String> = sqlx::query_scalar(
        "SELECT motif_abandon FROM courriel_recu WHERE dossier_id = $1 AND issue = 'abandonne'",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    motifs.sort();
    assert_eq!(
        motifs,
        vec!["illisible".to_owned(), "tentatives".to_owned()]
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    let audit = b.audit(c.dossier.uuid()).await;
    for personnelle in ["x@exemple.org", "t1", "t2", "f.pdf", "objet secret"] {
        assert!(!audit.contains(personnelle), "donnée personnelle à l'audit");
    }
}

#[tokio::test]
async fn un_echec_du_stockage_rend_le_message_a_la_file_avec_sa_tentative() {
    use api::pieces::stockage::Futur;
    use api::pieces::{
        CleObjet, Depot, ErreurStockage, ObjetADeposer, Pieces, ReglagesPieces, Stockage,
    };
    struct Panne;
    impl Stockage for Panne {
        fn deposer<'a>(&'a self, _: ObjetADeposer<'a>) -> Futur<'a, Result<Depot, ErreurStockage>> {
            Box::pin(async { Err(ErreurStockage::Refus(503)) })
        }
        fn lire<'a>(
            &'a self,
            _: &'a CleObjet,
            _: &'a str,
            _: usize,
        ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>> {
            Box::pin(async { Err(ErreurStockage::Absent) })
        }
    }
    let b = banc().await;
    let e = env().await;
    let pieces = Arc::new(Pieces::new(Arc::new(Panne), ReglagesPieces::default()));
    pieces.activer_analyse();
    let traiteur = Traiteur::nouveau(Composants {
        pool: b.pool.clone(),
        pool_application: e.application.clone(),
        pieces,
        registre: Arc::new(fiscal::Registre::officiel().unwrap()),
        autorisation: Arc::new(Autorisation::charger().unwrap()),
        horloge: Arc::new(b.horloge.clone()),
        reglages: b.reglages,
    })
    .await
    .unwrap();
    let c = creer_cabinet(&b.admin, "Cabinet courriel panne").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "p1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    let bilan = traiteur.passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.traites, bilan.reportes), (1, 0, 1));
    assert_eq!(b.file().await, 1);
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 1));
    // Rien n'a été écrit : ni courriel reçu, ni pièce, ni audit.
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
}

#[tokio::test]
async fn un_refus_de_droit_n_est_jamais_absorbe() {
    let b = banc().await;
    // Un vrai `42501` : le rôle du courriel ne lit pas `piece`.
    let e = sqlx::query("SELECT count(*) FROM piece")
        .execute(&b.pool)
        .await
        .expect_err("42501");
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    let echec = depuis_base(&api::base::ErreurBase::Sqlx(e));
    assert_eq!(echec, Echec::Fatale("droit_refuse"));
    let panne = depuis_base(&api::base::ErreurBase::Sqlx(sqlx::Error::PoolTimedOut));
    assert_eq!(panne, Echec::Transitoire("base"));
    assert!(matches!(
        depuis_base(&api::base::ErreurBase::Audit("x")),
        Echec::Fatale("audit")
    ));
}

// --- Purge ----------------------------------------------------------------------------------

async fn consigner_a(
    b: &Banc,
    a: &Adresse,
    corps: &[u8],
    recu_le: OffsetDateTime,
    vie: time::Duration,
) {
    let mut tx = ouvrir_transaction_courriel(&b.pool).await.unwrap();
    tx.consigner(&NouvelleAttente {
        recu_le,
        expire_le: recu_le + vie,
        jeton_hache: &a.jeton,
        spf: VerdictRelais::Pass,
        dkim: VerdictRelais::Aucun,
        dmarc: VerdictRelais::Pass,
        empreinte: &Sha256::digest(corps),
        corps,
    })
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
}

#[tokio::test]
async fn la_purge_supprime_les_messages_expires_et_garde_les_autres() {
    let b = banc_avec(reglages_de_test(), false).await; // sans analyse : la purge est indépendante
    let e = env().await;
    let purgeur = Purgeur::nouveau(
        b.pool.clone(),
        &e.application,
        Arc::new(b.horloge.clone()),
        b.reglages,
    )
    .await
    .unwrap();
    let c = creer_cabinet(&b.admin, "Cabinet courriel purge").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let inconnue = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    let maintenant = b.horloge.maintenant_micro();
    let ancien = maintenant - time::Duration::hours(3);
    let expire = message(
        "secret.expediteur@exemple.org",
        "purge-1",
        &[("application/pdf", "f.pdf", &pdf_neuf())],
    );
    consigner_a(&b, &a, &expire, ancien, time::Duration::hours(1)).await;
    consigner_a(
        &b,
        &inconnue,
        &message("y@exemple.org", "purge-2", &[]),
        ancien,
        time::Duration::hours(1),
    )
    .await;
    let vivant = message("x@exemple.org", "purge-3", &[]);
    consigner_a(&b, &a, &vivant, maintenant, time::Duration::hours(24)).await;
    assert_eq!(b.file().await, 3);
    let abandons = b.compteur(CodeCompteur::Abandon).await;
    let bilan = purgeur.passer().await.unwrap();
    assert_eq!(bilan.purges, 2);
    assert_eq!(b.file().await, 1);
    let reste: Vec<u8> = sqlx::query_scalar("SELECT empreinte FROM courriel_attente")
        .fetch_one(&b.admin)
        .await
        .unwrap();
    assert_eq!(reste, Sha256::digest(&vivant).to_vec());
    // Adresse connue : une ligne `abandonne` / `expire` (empreinte seule) ; inconnue : compteur.
    let lignes: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT issue, motif_abandon, expediteur FROM courriel_recu WHERE dossier_id = $1",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(
        lignes,
        vec![("abandonne".to_owned(), Some("expire".to_owned()), None)]
    );
    assert_eq!(b.compteur(CodeCompteur::Abandon).await, abandons + 1);
    let audit = b.audit(c.dossier.uuid()).await;
    for personnelle in ["secret.expediteur", "purge-1", "f.pdf", "objet secret"] {
        assert!(!audit.contains(personnelle), "donnée personnelle à l'audit");
    }
    // Un second passage ne trouve plus rien (idempotent), et le travailleur, inactif, ne prend rien.
    assert_eq!(purgeur.passer().await.unwrap().purges, 0);
    assert_eq!(b.traiteur.passer().await.unwrap().prises, 0);
}

// --- File : plafonds ------------------------------------------------------------------------

#[tokio::test]
async fn la_file_refuse_au_dela_de_ses_plafonds_et_compte() {
    let b = banc().await;
    let jeton = Adresse {
        id: Uuid::new_v4(),
        jeton: jeton_neuf(),
    };
    // Un même jeton : 20 lignes, la 21e est refusée (SB012) et comptée.
    let avant = b.compteur(CodeCompteur::AttenteJetonPlein).await;
    for i in 0..20 {
        let r = b.envoyer(&jeton, format!("corps {i}").as_bytes()).await;
        assert!(matches!(r, Consignation::Consignee(_)), "{i}");
    }
    assert_eq!(
        b.envoyer(&jeton, b"corps 21").await,
        Consignation::JetonPlein
    );
    assert_eq!(b.compteur(CodeCompteur::AttenteJetonPlein).await, avant + 1);
    // Cent un jetons inventés atteignent le plafond global de 2 000 lignes (à documenter) :
    // transaction jamais validée, aucune ligne ne survit à ce test.
    b.vider().await;
    let mut tx = ouvrir_transaction_courriel(&b.pool).await.unwrap();
    let recu_le = b.horloge.maintenant_micro();
    let mut dernier = None;
    'tout: for _ in 0..101 {
        let jeton = jeton_neuf();
        for i in 0..20 {
            let corps = format!("c{i}");
            let r = tx
                .consigner(&NouvelleAttente {
                    recu_le,
                    expire_le: recu_le + time::Duration::HOUR,
                    jeton_hache: &jeton,
                    spf: VerdictRelais::Aucun,
                    dkim: VerdictRelais::Aucun,
                    dmarc: VerdictRelais::Aucun,
                    empreinte: &Sha256::digest(corps.as_bytes()),
                    corps: corps.as_bytes(),
                })
                .await
                .unwrap();
            if r == Consignation::FilePleine {
                dernier = Some(r);
                break 'tout;
            }
        }
    }
    assert_eq!(dernier, Some(Consignation::FilePleine));
    drop(tx);
    assert_eq!(b.file().await, 0);
}

// --- Rôle, traces -----------------------------------------------------------------------------

#[tokio::test]
async fn le_role_du_courriel_passe_le_controle_et_les_debug_ne_montrent_rien() {
    let b = banc().await;
    verifier_role_courriel(&b.pool).await.unwrap();
    let corps = b"corps secret du message".to_vec();
    let jeton = jeton_neuf();
    let attente = NouvelleAttente {
        recu_le: b.horloge.maintenant_micro(),
        expire_le: b.horloge.maintenant_micro() + time::Duration::HOUR,
        jeton_hache: &jeton,
        spf: VerdictRelais::Pass,
        dkim: VerdictRelais::Pass,
        dmarc: VerdictRelais::Pass,
        empreinte: &Sha256::digest(&corps),
        corps: &corps,
    };
    let texte = format!("{attente:?} {:?} {:?}", b.traiter_debug(), b.reglages);
    assert!(!texte.contains("secret"), "{texte}");
    assert!(!texte.contains(&format!("{jeton:?}")), "{texte}");
}

impl Banc {
    fn traiter_debug(&self) -> String {
        format!("{:?}", self.traiteur)
    }
}
