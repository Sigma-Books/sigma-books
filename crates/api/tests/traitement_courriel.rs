//! Réception du dépôt par courriel : travailleur, dépôt, verdicts, plafonds (L4 PR 14b-2b-1b ;
//! ADR 0044 amendements du 2026-12-23 au 2026-12-26), sous les rôles réels (`sigma_courriel`,
//! `sigma_application` pour la seule résolution de l'utilisateur technique).
//!
//! Les tests partagent la file (table globale) : ils se **sérialisent** par un verrou de binaire
//! et vident la file avant de commencer, pour qu'aucun ne traite le message d'un autre.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

mod aide_bac;
mod commun;

use std::fmt::Write as _;
use std::sync::Arc;

use aide_bac::{bac_reel, pdf_une_page};
use api::base::ErreurBase;
use api::base::reception_courriel::{
    CodeCompteur, Consignation, NouvelleAttente, VerdictRelais, ouvrir_transaction_courriel,
};
use api::pieces::stockage::Futur;
use api::reception_courriel::config::ReglagesReception;
use api::reception_courriel::{Composants, Echec, Purgeur, Traiteur, depuis_base};
use api::superviseur::antivirus::{Antivirus, ErreurAntivirus, Verdict};
use api::superviseur::{Reglages as ReglagesSuperviseur, demarrer};
use authz::Autorisation;
use base64ct::{Base64, Encoding};
use commun::pieces::{StockageMemoire, pieces_memoire};
use commun::serveur::{HorlogeTest, capture_globale, verifier_liste_blanche};
use commun::{CabinetTest, ROLE_COURRIEL, ROLE_IA, code_sql, creer_cabinet, env, pool_sous_role};
use sha2::{Digest, Sha256};
use sqlx::AssertSqlSafe;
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
async fn un_echec_d_authentification_de_l_expediteur_marque_ou_rejette_selon_le_reglage() {
    use VerdictRelais::{Aucun, ErreurTemporaire, Fail, Neutre, Pass};
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel verdicts").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let jointe = |id: &str| {
        message(
            "x@exemple.org",
            id,
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        )
    };
    // (spf, dkim, dmarc, marqué attendu) : DMARC net décide ; sinon ni SPF ni DKIM ne passent.
    let cas = [
        (Pass, Aucun, ErreurTemporaire, false),
        (Fail, Pass, Pass, false),
        // Un transfert légitime : SPF échoue, DKIM et DMARC passent.
        (Fail, Pass, Aucun, false),
        (Fail, Fail, Pass, false),
        (Pass, Pass, Fail, true),
        (Fail, Fail, Aucun, true),
        (Fail, Aucun, Neutre, true),
        (Aucun, Aucun, Aucun, true),
    ];
    for (i, (spf, dkim, dmarc, _)) in cas.iter().enumerate() {
        b.consigner(&a, &jointe(&format!("v{i}")), (*spf, *dkim, *dmarc))
            .await;
    }
    b.traiter().await;
    let lignes: Vec<(String, String, String, bool)> =
        sqlx::query_as("SELECT spf, dkim, dmarc, marque FROM courriel_recu WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_all(&b.admin)
            .await
            .unwrap();
    assert_eq!(lignes.len(), cas.len());
    for (spf, dkim, dmarc, marque) in cas {
        assert!(
            lignes.contains(&(
                spf.nom().to_owned(),
                dkim.nom().to_owned(),
                dmarc.nom().to_owned(),
                marque
            )),
            "{spf:?} {dkim:?} {dmarc:?} marqué={marque}"
        );
    }

    // Réglage « rejeter » : le message est écarté, le verdict reste consigné, aucune pièce.
    let mut r = reglages_de_test();
    r.rejeter_echec_expediteur = true;
    drop(b);
    let b = banc_avec(r, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel verdicts rejet").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.consigner(&a, &jointe("r1"), (Pass, Fail, Fail)).await;
    b.consigner(&a, &jointe("r2"), (Fail, Pass, Pass)).await;
    b.traiter().await;
    let mut recus = b.recus(c.dossier.uuid()).await;
    recus.sort();
    assert_eq!(
        recus,
        vec![
            ("depose".to_owned(), 1, 0, false),
            ("verdict_rejete".to_owned(), 0, 0, false)
        ]
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

// --- Doublons -------------------------------------------------------------------------------

#[tokio::test]
async fn un_fichier_joint_est_toujours_depose_meme_en_double() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel doublons").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let pdf = pdf_neuf();
    // ADR 0015 point 3 et ADR 0040 : un doublon est un avertissement, jamais un blocage. Deux fois
    // le même fichier dans un message : deux pièces.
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
        vec![("depose".to_owned(), 2, 0, false)]
    );
    // Le doublon du même message est **signalé à l'audit** comme au portail
    // (`meme_empreinte_que`, un seul identifiant : la pièce du rang 0), sur la seule pièce du
    // rang 1 ; la pièce du rang 0 n'en porte aucun.
    let audit = b.audit(c.dossier.uuid()).await;
    assert_eq!(audit.matches("meme_empreinte_que").count(), 1, "{audit}");
    // Le même fichier dans un autre message : une pièce de plus (même empreinte, signalée à
    // l'audit avec les deux pièces d'origine), jamais un message `sans_piece`.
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
    assert_eq!(issues, vec!["depose".to_owned(), "depose".to_owned()]);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 3);
    let memes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (SELECT empreinte FROM piece WHERE dossier_id = $1 \
         GROUP BY empreinte HAVING count(*) = 3) t",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(memes, 1);
    let audit = b.audit(c.dossier.uuid()).await;
    assert_eq!(audit.matches("meme_empreinte_que").count(), 2, "{audit}");
    // La trace du troisième dépôt liste les **deux** pièces d'origine ; aucune donnée personnelle.
    let lignes: Vec<&str> = audit.lines().collect();
    let mut nombres: Vec<usize> = lignes
        .windows(2)
        .filter(|w| w[0] == "donnee=meme_empreinte_que")
        .map(|w| w[1].trim_start_matches("valeur=").split(',').count())
        .collect();
    nombres.sort_unstable();
    assert_eq!(nombres, vec![1, 2], "{audit}");
    for personnelle in ["x@exemple.org", "a.pdf", "b.pdf", "c.pdf"] {
        assert!(!audit.contains(personnelle), "donnée personnelle à l'audit");
    }
    let verdicts: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT verdict FROM courriel_recu_piece WHERE dossier_id = $1",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(verdicts, vec!["deposee".to_owned()]);
    assert_eq!(b.stockage.nombre(), 3);
}

/// Message avec un logo **en ligne** (image avec `Content-ID`, sans disposition « attachment »)
/// et des fichiers joints.
fn message_avec_logo(identifiant: &str, jointes: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut m = String::from_utf8(message("x@exemple.org", identifiant, jointes)).unwrap();
    let logo = Base64::encode_string(PNG);
    let partie = format!(
        "--FR\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\n\
         Content-ID: <logo@exemple.org>\r\nContent-Disposition: inline\r\n\r\n{logo}\r\n"
    );
    let fin = m.rfind("--FR--").unwrap();
    m.insert_str(fin, &partie);
    m.into_bytes()
}

/// Seules les images **en ligne** (logos, signatures répétés) ne sont pas redéposées, et seulement
/// contre une pièce **acceptée** : une pièce en quarantaine n'est pas une pièce que le cabinet a.
#[tokio::test]
async fn une_image_en_ligne_repetee_n_est_pas_redeposee_sauf_si_la_premiere_est_refusee() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel logo").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let verdicts = || async {
        sqlx::query_as::<_, (i32, String, Option<Uuid>)>(
            "SELECT rang, verdict, doublon_de FROM courriel_recu_piece WHERE dossier_id = $1 \
             AND en_ligne ORDER BY (SELECT recu_le FROM courriel_recu r WHERE r.id = courriel_id), rang",
        )
        .bind(c.dossier.uuid())
        .fetch_all(&b.admin)
        .await
        .unwrap()
    };
    // Message 1 : le logo est déposé (première occurrence), ainsi que la facture.
    b.envoyer(
        &a,
        &message_avec_logo("l1", &[("application/pdf", "f1.pdf", &pdf_neuf())]),
    )
    .await;
    b.traiter().await;
    let pieces = b.pieces_ids(c.dossier.uuid()).await;
    assert_eq!(pieces.len(), 2);
    // Message 2 : le même logo n'est pas redéposé (verdict `doublon`, renvoi vers la première),
    // la nouvelle facture l'est.
    b.horloge.avancer(time::Duration::seconds(2));
    b.envoyer(
        &a,
        &message_avec_logo("l2", &[("application/pdf", "f2.pdf", &pdf_neuf())]),
    )
    .await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 3);
    let v = verdicts().await;
    assert_eq!(v.len(), 2, "{v:?}");
    assert_eq!(v[0].1, "deposee");
    assert_eq!(v[1].1, "doublon");
    let logo: Uuid = sqlx::query_scalar(
        "SELECT piece_id FROM courriel_recu_piece WHERE dossier_id = $1 AND en_ligne \
         AND verdict = 'deposee'",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(v[1].2, Some(logo));
    // Message avec le seul logo : `sans_piece` (rien d'autre à déposer), jamais perdu en silence.
    b.horloge.avancer(time::Duration::seconds(2));
    b.envoyer(&a, &message_avec_logo("l3", &[])).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 3);
    assert!(
        b.recus(c.dossier.uuid())
            .await
            .iter()
            .any(|r| r.0 == "sans_piece")
    );
    // La première occurrence du logo passe en quarantaine : un nouveau logo est déposé.
    sqlx::query(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
         code, cree_le) VALUES ($1, $2, $3, 2, 1, 'quarantaine', 'infecte', now())",
    )
    .bind(c.cabinet.uuid())
    .bind(c.dossier.uuid())
    .bind(logo)
    .execute(&b.admin)
    .await
    .unwrap();
    b.horloge.avancer(time::Duration::seconds(2));
    b.envoyer(&a, &message_avec_logo("l4", &[])).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 4);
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
    b.vider().await;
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
async fn un_echec_du_stockage_rend_le_message_a_la_file_sans_compter_la_tentative() {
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
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    // Rien n'a été écrit : ni courriel reçu, ni pièce, ni audit.
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    b.vider().await;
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
    let echec = depuis_base(&ErreurBase::Sqlx(e));
    assert_eq!(echec, Echec::Fatale("droit_refuse"));
    let panne = depuis_base(&ErreurBase::Sqlx(sqlx::Error::PoolTimedOut));
    assert_eq!(panne, Echec::Transitoire("base"));
    assert!(matches!(
        depuis_base(&ErreurBase::Audit("x")),
        Echec::Fatale("audit")
    ));
}

// --- Aides des corrections de la relecture de #376 ---------------------------------------------

fn hex(o: &[u8]) -> String {
    o.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// Un déclencheur qui refuse toute insertion dans `table` pour ce dossier (erreur SQL du code `code`).
async fn casser(admin: &PgPool, table: &str, dossier: Uuid, code: &str) -> String {
    let nom = format!("test_courriel_{table}_{}", dossier.simple());
    sqlx::query(AssertSqlSafe(format!(
        "CREATE FUNCTION {nom}() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'echec du test' USING ERRCODE = '{code}'; END $$"
    )))
    .execute(admin)
    .await
    .unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "CREATE TRIGGER {nom} BEFORE INSERT ON {table} FOR EACH ROW \
         WHEN (NEW.dossier_id = '{dossier}') EXECUTE FUNCTION {nom}()"
    )))
    .execute(admin)
    .await
    .unwrap();
    nom
}

async fn reparer(admin: &PgPool, table: &str, nom: &str) {
    sqlx::query(AssertSqlSafe(format!("DROP TRIGGER {nom} ON {table}")))
        .execute(admin)
        .await
        .unwrap();
    sqlx::query(AssertSqlSafe(format!("DROP FUNCTION {nom}()")))
        .execute(admin)
        .await
        .unwrap();
}

impl Banc {
    /// Un second travailleur sur les mêmes composants (même file, même stockage, même horloge).
    async fn autre_traiteur(&self) -> Traiteur {
        let e = env().await;
        let pieces = Arc::new(pieces_memoire(&self.stockage));
        pieces.activer_analyse();
        Traiteur::nouveau(Composants {
            pool: self.pool.clone(),
            pool_application: e.application.clone(),
            pieces,
            registre: Arc::new(fiscal::Registre::officiel().unwrap()),
            autorisation: Arc::new(Autorisation::charger().unwrap()),
            horloge: Arc::new(self.horloge.clone()),
            reglages: self.reglages,
        })
        .await
        .unwrap()
    }

    /// Fait avancer l'horloge au-delà du délai de reprise et du bail.
    fn reprise(&self) {
        self.horloge.avancer(time::Duration::hours(2));
    }

    async fn abandons(&self, dossier: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT motif_abandon FROM courriel_recu WHERE dossier_id = $1 AND issue = 'abandonne'",
        )
        .bind(dossier)
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }
}

// --- Messages empoisonnés ---------------------------------------------------------------------

#[tokio::test]
async fn une_erreur_propre_au_message_est_comptee_puis_le_message_est_abandonne() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 3;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel empoisonne").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // La base refuse l'écriture du courriel reçu : aucune pièce n'est écrite, aucun objet.
    let declencheur = casser(&b.admin, "courriel_recu", c.dossier.uuid(), "23505").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "poison-1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    let mut erreurs = 0;
    let mut repare = false;
    for _ in 0..8 {
        match b.traiteur.passer().await {
            Err(e) => {
                assert_eq!(e, Echec::Fatale("contrainte"));
                erreurs += 1;
            }
            Ok(bilan) if bilan.prises == 0 && b.file().await == 0 => break,
            Ok(_) => {}
        }
        b.reprise();
        // L'abandon s'écrit dans le même dossier : la base doit l'accepter (réparation après la
        // troisième erreur, une seule fois).
        if erreurs == 3 && !repare {
            reparer(&b.admin, "courriel_recu", &declencheur).await;
            repare = true;
        }
    }
    // Trois prises comptées, puis l'abandon : plus de 288 tours.
    assert_eq!(erreurs, 3);
    assert_eq!(b.file().await, 0);
    assert_eq!(b.abandons(c.dossier.uuid()).await, vec!["tentatives"]);
    assert_eq!(b.stockage.nombre(), 0, "aucun objet avant la décision");
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
}

#[tokio::test]
async fn un_message_dont_la_piece_est_refusee_par_la_base_laisse_un_seul_objet_malgre_les_prises() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel orphelins").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let declencheur = casser(&b.admin, "piece", c.dossier.uuid(), "23505").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "poison-2",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    let mut erreurs = 0;
    for _ in 0..8 {
        if b.traiteur.passer().await.is_err() {
            erreurs += 1;
        }
        if b.file().await == 0 {
            break;
        }
        b.reprise();
    }
    reparer(&b.admin, "piece", &declencheur).await;
    assert_eq!(erreurs, 2);
    assert_eq!(b.file().await, 0);
    // Clé déterministe : les deux prises ont écrit puis **repris** le même objet, un seul orphelin.
    assert_eq!(b.stockage.nombre(), 1);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
}

// --- Concurrence ------------------------------------------------------------------------------

#[tokio::test]
async fn deux_travailleurs_concurrents_traitent_chaque_message_une_seule_fois() {
    const TOURS_MAX: usize = 24;
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel concurrence").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let second = b.autre_traiteur().await;
    for i in 0..12 {
        b.envoyer(
            &a,
            &message(
                "x@exemple.org",
                &format!("c{i}"),
                &[("application/pdf", "f.pdf", &pdf_neuf())],
            ),
        )
        .await;
    }
    // Le verrou de réception d'un dossier est non bloquant (ADR 0044) : le travailleur qui le
    // trouve pris par l'autre reporte son message de quelques secondes, sans erreur. Les 12
    // messages sont du même dossier : à chaque tour, au moins le détenteur du verrou en termine un,
    // mais sous charge l'autre en reporte parfois presque tous (jusqu'à 12 tours au pire, observé :
    // 6 tours ne suffisaient pas sur un exécuteur chargé). On boucle donc jusqu'à une file vide,
    // avec un nombre maximal de tours, et on avance l'horloge de plus que toute pause de reprise
    // (verrou occupé : 5 s ; panne passagère : 1 min) pour que tout message reporté soit échu.
    let mut tours = 0;
    while tours < TOURS_MAX {
        tours += 1;
        let (r1, r2) = tokio::join!(b.traiteur.passer(), second.passer());
        r1.unwrap();
        r2.unwrap();
        if b.file().await == 0 {
            break;
        }
        b.horloge.avancer(time::Duration::minutes(2));
    }
    assert_eq!(
        b.file().await,
        0,
        "la file n'est pas vide après {TOURS_MAX} tours de deux travailleurs concurrents"
    );
    assert_eq!(b.recus(c.dossier.uuid()).await.len(), 12);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 12);
    assert_eq!(b.stockage.nombre(), 12);
}

#[tokio::test]
async fn un_message_en_cours_n_est_purge_qu_apres_son_bail_et_n_est_plus_pris() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel en cours").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "e1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    // Un travailleur a pris le message pour deux jours (bail long) ; le message échoit pendant ce
    // bail : la purge n'y touche pas avant la fin du bail.
    let bail = time::Duration::days(2);
    let mut tx = ouvrir_transaction_courriel(&b.pool).await.unwrap();
    let prises = tx
        .prendre(b.horloge.maintenant_micro(), bail, 1)
        .await
        .unwrap();
    tx.confirmer().await.unwrap();
    assert_eq!(prises.len(), 1);
    let e = env().await;
    let purgeur = Purgeur::nouveau(
        b.pool.clone(),
        &e.application,
        Arc::new(b.horloge.clone()),
        b.reglages,
    )
    .await
    .unwrap();
    b.horloge
        .avancer(b.reglages.vie + time::Duration::seconds(1));
    assert_eq!(purgeur.passer().await.unwrap().purges, 0);
    assert_eq!(b.file().await, 1, "bail courant : le message reste");
    b.horloge.avancer(bail);
    assert_eq!(purgeur.passer().await.unwrap().purges, 1);
    assert_eq!(b.file().await, 0);
    assert_eq!(b.abandons(c.dossier.uuid()).await, vec!["expire"]);
    // Le travailleur ne trouve plus rien et ne dépose rien.
    assert_eq!(b.traiteur.passer().await.unwrap().prises, 0);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 0);
}

// --- Droits et journaux -----------------------------------------------------------------------

#[tokio::test]
async fn un_refus_de_droit_reel_arrete_le_travailleur_sans_perdre_ni_compter_le_message() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel droit travailleur").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "dr1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    // Un rôle sans droit sur la file : le `42501` réel de PostgreSQL est rendu, rien n'est perdu.
    let e = env().await;
    let pieces = Arc::new(pieces_memoire(&b.stockage));
    pieces.activer_analyse();
    let sans_droit = Traiteur::nouveau(Composants {
        pool: pool_sous_role(ROLE_IA).await,
        pool_application: e.application.clone(),
        pieces,
        registre: Arc::new(fiscal::Registre::officiel().unwrap()),
        autorisation: Arc::new(Autorisation::charger().unwrap()),
        horloge: Arc::new(b.horloge.clone()),
        reglages: b.reglages,
    })
    .await
    .unwrap();
    assert_eq!(
        sans_droit.passer().await.unwrap_err(),
        Echec::Fatale("droit_refuse")
    );
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    // Le bon rôle le traite ensuite normalement.
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

#[tokio::test]
async fn les_journaux_du_travailleur_ne_portent_que_des_codes() {
    let capture = capture_globale();
    let mut reglages = reglages_de_test();
    reglages.periode_traitement = std::time::Duration::from_secs(1);
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel journaux travailleur").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let declencheur = casser(&b.admin, "courriel_recu", c.dossier.uuid(), "23505").await;
    let secret_du_corps = "corps-tres-confidentiel-9876";
    let pdf = pdf_neuf();
    let mut corps = message(
        "jean.dupont@exemple.org",
        "id-confidentiel@exemple.org",
        &[("application/pdf", "releve-confidentiel.pdf", &pdf)],
    );
    corps.extend_from_slice(secret_du_corps.as_bytes());
    b.envoyer(&a, &corps).await;
    b.traiteur
        .boucler(tokio::time::sleep(std::time::Duration::from_millis(400)))
        .await;
    reparer(&b.admin, "courriel_recu", &declencheur).await;
    let evenements: Vec<_> = capture.0.lock().unwrap().iter().cloned().collect();
    // **Tous** les événements capturés passent la liste blanche, pas seulement l'erreur attendue.
    assert!(
        evenements.iter().any(|e| e
            .champs
            .iter()
            .any(|(c, v)| c == "erreur" && v == "contrainte")),
        "l'erreur doit être journalisée"
    );
    verifier_liste_blanche(
        &evenements,
        &[
            secret_du_corps.to_owned(),
            "jean.dupont@exemple.org".to_owned(),
            "id-confidentiel".to_owned(),
            "releve-confidentiel".to_owned(),
            "objet secret".to_owned(),
            a.id.to_string(),
            c.cabinet.to_string(),
            c.dossier.to_string(),
            hex(&a.jeton),
        ],
    );
    b.vider().await;
}

// --- Pays, types refusés, pièces refusées -------------------------------------------------------

#[tokio::test]
async fn le_depot_suit_le_pays_du_dossier_sn_comme_zz() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel pays").await;
    // Un dossier du paquet fictif ZZ (le pays d'un dossier est figé : on le crée tel quel).
    let zz = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO dossier (cabinet_id, id, nom, pays, devise_tenue, decimales_tenue, fuseau, \
                              langue) \
         VALUES ($1, $2, 'Dossier ZZ', 'ZZ', 'ZZD', 0, 'Africa/Douala', 'fr')",
    )
    .bind(c.cabinet.uuid())
    .bind(zz)
    .execute(&b.admin)
    .await
    .unwrap();
    let registre = fiscal::Registre::officiel().unwrap();
    for (dossier, pays) in [(c.dossier.uuid(), "SN"), (zz, "ZZ")] {
        let a = adresse(&b.admin, &c, dossier, true).await;
        b.envoyer(
            &a,
            &message(
                "x@exemple.org",
                &format!("pays-{pays}"),
                &[("application/pdf", "f.pdf", &pdf_neuf())],
            ),
        )
        .await;
        b.traiter().await;
        assert_eq!(b.pieces(dossier).await.len(), 1, "{pays}");
        // La rétention est celle du paquet du pays, lue à la date du jour du dossier (son fuseau).
        let (deposee, retenue, fuseau): (OffsetDateTime, OffsetDateTime, String) = sqlx::query_as(
            "SELECT p.deposee_le, p.retenue_jusqu_au, d.fuseau FROM piece p \
             JOIN dossier d ON d.cabinet_id = p.cabinet_id AND d.id = p.dossier_id \
             WHERE p.dossier_id = $1",
        )
        .bind(dossier)
        .fetch_one(&b.admin)
        .await
        .unwrap();
        let jour = deposee
            .to_offset(api::contexte_dossier::decalage_du_fuseau(&fuseau).unwrap())
            .date();
        let annees = api::parametres_fiscaux::ParametresDuDossier::nouveau(&registre, pays, &[])
            .retention_des_pieces(jour);
        let attendue = pieces_memoire(&b.stockage).fin_de_retention(deposee, annees);
        assert_eq!(retenue, attendue, "{pays}");
    }
}

#[tokio::test]
async fn un_fichier_au_type_refuse_est_ecarte_de_bout_en_bout() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel type refuse").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Un exécutable annoncé « application/pdf » : le type est relu par signature, jamais cru.
    let exe: &[u8] = b"MZ\x90\x00\x03\x00\x00\x00 programme";
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "m1",
            &[("application/pdf", "facture.pdf", exe)],
        ),
    )
    .await;
    // Un type MIME refusé par l'analyseur (ni PDF ni image).
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "m2",
            &[("application/x-msdownload", "setup.exe", exe)],
        ),
    )
    .await;
    b.traiter().await;
    let mut recus = b.recus(c.dossier.uuid()).await;
    recus.sort();
    assert_eq!(
        recus,
        vec![
            ("sans_piece".to_owned(), 0, 1, false),
            ("sans_piece".to_owned(), 0, 1, false)
        ]
    );
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 0);
    let verdicts: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT verdict, motif FROM courriel_recu_piece WHERE dossier_id = $1 ORDER BY motif",
    )
    .bind(c.dossier.uuid())
    .fetch_all(&b.admin)
    .await
    .unwrap();
    assert_eq!(verdicts.len(), 2);
    assert!(verdicts.iter().all(|(v, m)| v == "ecartee" && m.is_some()));
}

impl Banc {
    async fn pieces_ids(&self, dossier: Uuid) -> Vec<Uuid> {
        sqlx::query_scalar("SELECT id FROM piece WHERE dossier_id = $1 ORDER BY deposee_le, id")
            .bind(dossier)
            .fetch_all(&self.admin)
            .await
            .unwrap()
    }
}

// --- Rôle, traces -----------------------------------------------------------------------------

#[tokio::test]
async fn le_classement_des_erreurs_du_travailleur_distingue_message_et_instance() {
    assert!(Echec::Fatale("contrainte").propre_au_message());
    for non in [
        "donnee",
        "dossier",
        "base_inattendue",
        "droit_refuse",
        "audit",
        "role",
        "cedar_refuse",
    ] {
        assert!(!Echec::Fatale(non).propre_au_message(), "{non}");
    }
    assert!(!Echec::Transitoire("base").propre_au_message());
    assert_eq!(depuis_base(&ErreurBase::Audit("x")), Echec::Fatale("audit"));
}

/// Seuls la classe 22 (donnée) et `23505`/`23502` imputent l'erreur au message ; une panne
/// passagère ne compte jamais ; une garde de configuration (`23514`, `0683`) non plus.
#[tokio::test]
async fn le_classement_par_sqlstate_n_impute_au_message_que_la_donnee_et_l_unicite() {
    let b = banc().await;
    for (code, attendu) in [
        ("22001", Echec::Fatale("contrainte")),
        ("22021", Echec::Fatale("contrainte")),
        ("23505", Echec::Fatale("contrainte")),
        ("23502", Echec::Fatale("contrainte")),
        // Gardes de configuration (`0683`) et clé étrangère : l'instance, pas le message.
        ("23514", Echec::Fatale("base_inattendue")),
        ("23503", Echec::Fatale("base_inattendue")),
        ("42P01", Echec::Fatale("base_inattendue")),
        ("42703", Echec::Fatale("base_inattendue")),
        ("0A000", Echec::Fatale("base_inattendue")),
        ("55000", Echec::Fatale("base_inattendue")),
        ("XX000", Echec::Fatale("base_inattendue")),
        ("42501", Echec::Fatale("droit_refuse")),
        // Pannes passagères : jamais comptées.
        ("08006", Echec::Transitoire("base")),
        ("40001", Echec::Transitoire("base")),
        ("40P01", Echec::Transitoire("base")),
        ("53300", Echec::Transitoire("base")),
        ("57014", Echec::Transitoire("base")),
    ] {
        let erreur = sqlx::query(AssertSqlSafe(format!(
            "DO $$ BEGIN RAISE EXCEPTION 'test' USING ERRCODE = '{code}'; END $$"
        )))
        .execute(&b.admin)
        .await
        .expect_err(code);
        assert_eq!(code_sql(&erreur).as_deref(), Some(code));
        assert_eq!(depuis_base(&ErreurBase::Sqlx(erreur)), attendu, "{code}");
    }
    // Erreurs de `sqlx` sans SQLSTATE : délai du pool = panne passagère ; colonne illisible ou
    // absente (schéma décalé) = instance.
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(sqlx::Error::PoolTimedOut)),
        Echec::Transitoire("base")
    );
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(sqlx::Error::PoolClosed)),
        Echec::Transitoire("base")
    );
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(sqlx::Error::ColumnNotFound("x".into()))),
        Echec::Fatale("base_inattendue")
    );
    assert_eq!(
        depuis_base(&ErreurBase::Sqlx(sqlx::Error::ColumnDecode {
            index: "x".into(),
            source: "illisible".into(),
        })),
        Echec::Fatale("base_inattendue")
    );
}

/// Une vraie garde de configuration de `0683` (adresse invisible : `23514` levé par le
/// déclencheur de `courriel_recu`) n'est jamais comptée contre le message, ni n'abandonne.
#[tokio::test]
async fn une_garde_de_configuration_n_abandonne_jamais_un_message() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel garde").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let declencheur = casser(&b.admin, "courriel_recu", c.dossier.uuid(), "23514").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "garde-1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    for _ in 0..6 {
        assert_eq!(
            b.traiteur.passer().await.unwrap_err(),
            Echec::Fatale("base_inattendue")
        );
        b.reprise();
    }
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    assert_eq!(b.abandons(c.dossier.uuid()).await.len(), 0);
    reparer(&b.admin, "courriel_recu", &declencheur).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

/// Une panne passagère réelle (sérialisation, `40001`) levée par la base n'est jamais comptée.
#[tokio::test]
async fn une_panne_passagere_de_la_base_n_abandonne_jamais_un_message() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel panne base").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let declencheur = casser(&b.admin, "courriel_recu", c.dossier.uuid(), "40001").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "panne-1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    for _ in 0..6 {
        let bilan = b.traiteur.passer().await.unwrap();
        assert_eq!((bilan.prises, bilan.reportes), (1, 1));
        b.reprise();
    }
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    assert_eq!(b.abandons(c.dossier.uuid()).await.len(), 0);
    reparer(&b.admin, "courriel_recu", &declencheur).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

// --- Pièce infectée, de bout en bout -----------------------------------------------------------

/// Antivirus de test : verdict fixe.
#[derive(Debug)]
struct FauxAntivirus(Verdict);

impl Antivirus for FauxAntivirus {
    fn analyser<'a>(&'a self, _octets: &'a [u8]) -> Futur<'a, Result<Verdict, ErreurAntivirus>> {
        let verdict = self.0;
        Box::pin(async move { Ok(verdict) })
    }
    fn verifier(&self) -> Futur<'_, Result<(), ErreurAntivirus>> {
        Box::pin(async { Ok(()) })
    }
}

/// Le chemin complet, sans simuler l'état : dépôt par courriel, **vrai** bac à sable (se saute si
/// le worker est absent, comme les essais du superviseur, sauf `SIGMA_BAC_A_SABLE_EXIGE`), antivirus
/// de test qui rend « infecté », quarantaine ; le même fichier renvoyé est de nouveau déposé, puis
/// encore (jamais avalé comme doublon).
/// Limite : le verdict de l'antivirus est celui d'un faux (le client réel de `ClamAV` a ses propres
/// essais contre un vrai `clamd`, `tests/clamav.rs`).
#[tokio::test]
async fn une_piece_infectee_par_courriel_est_mise_en_quarantaine_puis_un_renvoi_est_redepose() {
    let Some(bac) = bac_reel().await else { return };
    let b = banc().await;
    sqlx::query("DELETE FROM tache WHERE nature IN ('analyse', 'purge')")
        .execute(&b.admin)
        .await
        .unwrap();
    let c = creer_cabinet(&b.admin, "Cabinet courriel infecte").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let pdf = pdf_une_page();
    let envoi =
        |id: &'static str| message("x@exemple.org", id, &[("application/pdf", "f.pdf", &pdf)]);
    let e = env().await;
    let superviseur = |verdict: Verdict| {
        let pool = e.application.clone();
        let stockage = Arc::new(b.stockage.clone());
        let bac = bac.clone();
        let horloge = Arc::new(b.horloge.clone());
        async move {
            demarrer(
                pool,
                stockage,
                Some(Arc::new(aide_bac::DerivesMemoire::default())),
                bac,
                Some(Arc::new(FauxAntivirus(verdict))),
                horloge,
                ReglagesSuperviseur {
                    periode: std::time::Duration::from_secs(1),
                    lot: 20,
                    tentatives_max: 3,
                    bail: time::Duration::minutes(10),
                    relance: std::time::Duration::from_secs(1),
                    delai_externe: std::time::Duration::from_secs(30),
                    conservation_derives: time::Duration::hours(72),
                },
            )
            .await
            .expect("le pipeline démarre")
        }
    };
    // 1. Dépôt, puis analyse : infecté, donc quarantaine.
    b.envoyer(&a, &envoi("i1")).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
    let bilan = superviseur(Verdict::Infecte).await.passer().await.unwrap();
    assert_eq!((bilan.quarantaines, bilan.analysees), (1, 0));
    assert_eq!(
        b.etat_courant(c.dossier.uuid(), 0).await,
        ("quarantaine".to_owned(), Some("infecte".to_owned()))
    );
    // 2. Le même fichier, renvoyé : déposé de nouveau ; cette fois il est sain.
    b.envoyer(&a, &envoi("i2")).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 2);
    let bilan = superviseur(Verdict::Sain).await.passer().await.unwrap();
    assert_eq!((bilan.quarantaines, bilan.analysees), (0, 1));
    assert_eq!(b.etat_courant(c.dossier.uuid(), 1).await.0, "analysee");
    // 3. Renvoyé encore : toujours déposé (un doublon n'est qu'un avertissement, ADR 0015) ; la
    //    pièce infectée n'y change rien.
    b.envoyer(&a, &envoi("i3")).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 3);
    sqlx::query("DELETE FROM tache WHERE nature IN ('analyse', 'purge')")
        .execute(&b.admin)
        .await
        .unwrap();
}

impl Banc {
    /// État courant (dernière ligne de traitement) et code de la pièce de rang `n` du dossier.
    async fn etat_courant(&self, dossier: Uuid, n: usize) -> (String, Option<String>) {
        let piece = self.pieces_ids(dossier).await[n];
        sqlx::query_as(
            "SELECT etat, code FROM traitement_piece WHERE piece_id = $1 ORDER BY rang DESC LIMIT 1",
        )
        .bind(piece)
        .fetch_one(&self.admin)
        .await
        .unwrap()
    }
}

/// Nom de fichier hostile (U+2028, U+2029, U+202E, U+0085) : l'analyseur et `nom_stockable`
/// l'assainissent, la base **réelle** accepte la pièce et le registre (`CHECK` de `0300` et `0681`).
#[tokio::test]
async fn un_nom_hostile_est_assaini_et_la_base_l_accepte() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel nom hostile").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let hostile = "a\u{2028}b\u{2029}c\u{202E}d\u{85}e.pdf";
    let encode = format!("=?UTF-8?B?{}?=", Base64::encode_string(hostile.as_bytes()));
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "nom-hostile",
            &[("application/pdf", &encode, &pdf_neuf())],
        ),
    )
    .await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
    let noms: Vec<Option<String>> =
        sqlx::query_scalar("SELECT nom_origine FROM piece WHERE dossier_id = $1")
            .bind(c.dossier.uuid())
            .fetch_all(&b.admin)
            .await
            .unwrap();
    for nom in noms.into_iter().chain(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT nom FROM courriel_recu_piece WHERE dossier_id = $1",
        )
        .bind(c.dossier.uuid())
        .fetch_all(&b.admin)
        .await
        .unwrap(),
    ) {
        let nom = nom.expect("un nom");
        assert!(
            !nom.chars()
                .any(|c| matches!(c, '\u{2028}' | '\u{2029}' | '\u{202E}' | '\u{85}')),
            "{nom:?}"
        );
    }
    // La base a vérifié ses propres contraintes à l'écriture ; relecture explicite.
    let hors_regle: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM piece WHERE dossier_id = $1 \
           AND NOT (octet_length(nom_origine) BETWEEN 1 AND 255 AND nom_origine !~ '[[:cntrl:]]')",
    )
    .bind(c.dossier.uuid())
    .fetch_one(&b.admin)
    .await
    .unwrap();
    assert_eq!(hors_regle, 0);
}

/// Le même message reçu deux fois **après un abandon** (la ligne de file est supprimée, l'objet de
/// la première réception reste orphelin) : la clé dérive de l'identifiant de la ligne de file, la
/// seconde réception écrit son propre objet au lieu de reprendre un objet dont la rétention
/// (calculée depuis l'ancienne date de réception) serait plus courte que celle qu'elle exige.
#[tokio::test]
async fn un_meme_message_recu_deux_fois_apres_un_abandon_ecrit_un_nouvel_objet() {
    let b = banc().await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel renvoi apres abandon").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    let declencheur = casser(&b.admin, "piece", c.dossier.uuid(), "42501").await;
    let corps = message(
        "x@exemple.org",
        "renvoi-1",
        &[("application/pdf", "f.pdf", &pdf_neuf())],
    );
    b.envoyer(&a, &corps).await;
    assert!(b.traiteur.passer().await.is_err());
    assert_eq!(b.stockage.nombre(), 1, "l'objet de la première réception");
    // Abandon (purge à `expire_le`) : la ligne de file disparaît, l'objet reste.
    b.vider().await;
    reparer(&b.admin, "piece", &declencheur).await;
    b.reprise();
    b.envoyer(&a, &corps).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
    assert_eq!(
        b.stockage.nombre(),
        2,
        "un objet neuf, l'orphelin n'est pas repris"
    );
}

// --- Erreurs d'instance : jamais d'abandon ; objets orphelins bornés ------------------------------

#[tokio::test]
async fn un_schema_decale_n_abandonne_jamais_un_message() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel schema").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Table absente (42P01) : une erreur de configuration, pas celle du message.
    let declencheur = casser(&b.admin, "courriel_recu", c.dossier.uuid(), "42P01").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "schema-1",
            &[("application/pdf", "f.pdf", &pdf_neuf())],
        ),
    )
    .await;
    // Bien plus de passages que `tentatives_max` : le message reste, intact, sans tentative comptée.
    for _ in 0..6 {
        assert_eq!(
            b.traiteur.passer().await.unwrap_err(),
            Echec::Fatale("base_inattendue")
        );
        b.reprise();
    }
    assert_eq!(b.file().await, 1);
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    assert_eq!(b.abandons(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 0);
    // La migration est faite : le message est traité normalement, rien n'a été perdu.
    reparer(&b.admin, "courriel_recu", &declencheur).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 1);
}

/// Le cas le plus probable d'une erreur de configuration : le droit manque **après** l'écriture
/// d'un objet. La clé de l'objet étant déterministe, chaque reprise le **reprend** : un seul objet
/// par pièce, la tentative n'est jamais comptée, le message n'est jamais abandonné.
#[tokio::test]
async fn un_droit_refuse_apres_l_ecriture_d_un_objet_ne_perd_ni_ne_duplique_rien() {
    let mut reglages = reglages_de_test();
    reglages.tentatives_max = 2;
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel orphelins droit").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Un `42501` levé par l'écriture de la pièce, donc **après** l'objet sous rétention.
    let declencheur = casser(&b.admin, "piece", c.dossier.uuid(), "42501").await;
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "orphelin-1",
            &[
                ("application/pdf", "f.pdf", &pdf_neuf()),
                ("application/pdf", "g.pdf", &pdf_neuf()),
            ],
        ),
    )
    .await;
    for _ in 0..8 {
        assert_eq!(
            b.traiteur.passer().await.unwrap_err(),
            Echec::Fatale("droit_refuse")
        );
        b.reprise();
    }
    // Huit reprises (bien plus que `tentatives_max`) : le message est intact, un seul objet.
    assert_eq!(b.file().await, 1);
    let (etat, tentatives): (String, i32) =
        sqlx::query_as("SELECT etat, tentatives FROM courriel_attente")
            .fetch_one(&b.admin)
            .await
            .unwrap();
    assert_eq!((etat.as_str(), tentatives), ("en_attente", 0));
    assert_eq!(b.abandons(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 1, "un seul objet malgré huit reprises");
    // Le droit est rendu : les deux pièces sont déposées, l'objet orphelin repris (pas de 3e).
    reparer(&b.admin, "piece", &declencheur).await;
    b.traiter().await;
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 2);
    assert_eq!(b.stockage.nombre(), 2);
}

#[tokio::test]
async fn une_analyse_trop_longue_abandonne_le_message_sans_rien_deposer() {
    let mut reglages = reglages_de_test();
    reglages.delai_analyse = std::time::Duration::from_nanos(1);
    let b = banc_avec(reglages, true).await;
    let c = creer_cabinet(&b.admin, "Cabinet courriel delai").await;
    let a = adresse(&b.admin, &c, c.dossier.uuid(), true).await;
    // Une pièce de 8 Mio : l'analyse (décodage, signature) dépasse largement une nanoseconde.
    let mut gros = b"%PDF-1.4\n".to_vec();
    gros.resize(8 * 1024 * 1024, b'x');
    b.envoyer(
        &a,
        &message(
            "x@exemple.org",
            "lent-1",
            &[("application/pdf", "f.pdf", &gros)],
        ),
    )
    .await;
    b.traiter().await;
    assert_eq!(b.file().await, 0);
    assert_eq!(b.abandons(c.dossier.uuid()).await, vec!["illisible"]);
    assert_eq!(b.pieces(c.dossier.uuid()).await.len(), 0);
    assert_eq!(b.stockage.nombre(), 0);
}
