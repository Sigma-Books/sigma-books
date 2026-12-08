//! Démonstration de bout en bout du lot L3 (L3-30, PR 19 de `docs/lots/L3.md`, critère de fin du
//! lot ; spec §24 : « état de rapprochement à écart nul sur jeu de test »).
//!
//! Un dossier **fictif** tenu un mois (novembre 2025) par l'API : tiers (client, fournisseur,
//! doublon, prospect ; identifiants du pays), conditions de règlement et échéances, factures et
//! règlements, lettrage manuel (partiel, total, rupture, relettrage) puis automatique (proposition
//! appliquée), balance âgée à une date (somme des tranches = solde auxiliaire), comptes de
//! trésorerie, relevé CSV synthétique de **30 lignes** en trois extraits (fichier rejoué refusé,
//! extrait qui recouvre le précédent, ligne légitime identique confirmée comme distincte, soldes
//! cohérents), propositions de brouillon validées par un humain, pointage manuel, **partiel** et
//! N-N, état de rapprochement à **écart nul** au dernier jour du mois avec les éléments non pointés
//! des deux côtés, **figement** (pièce interne `etat-rapprochement-v1` hachée), prélèvement sur les
//! paiements reçus et taxe sur les transferts proposés en brouillon puis validés, fusion de deux tiers en doublon, anonymisation en deux étapes d'un
//! tiers archivé, alerte de rapprochement manquant constatée puis résolue, export d'intégrité vérifié
//! par `sigma-verifier`, audit chaîné intègre et sans valeur personnelle.
//!
//! À **chaque étape**, l'administrateur d'un autre cabinet ne voit rien du premier (404 identique à
//! une ressource inexistante, listes de son dossier sans aucun identifiant du premier) et ses
//! mutations sur les ressources du premier n'y changent rien. À la fin, chaque table de L3 qui
//! porte des lignes du scénario est éprouvée avec le **rôle applicatif** : sans contexte, aucune
//! ligne ; dans le contexte de l'autre cabinet, aucune ; une copie d'une ligne insérée depuis
//! l'autre cabinet est refusée (RLS), et sa variante recâblée sur l'autre dossier aussi quand elle
//! cite une ligne d'un dossier (clé étrangère composite).
//!
//! **Multi-pays** : le même scénario tourne pour le Sénégal (paquet officiel `SN`) et pour un pays
//! factice (paquet de test `crates/fiscal/tests/fixtures/zz`, rattaché au code `CD` pour avoir un
//! pays du référentiel ; valeurs inventées, devise à deux décimales ; voir [`registre`]) : seuls
//! changent les paramètres (type d'identifiant légal, taux, plafond et assiette du prélèvement et de
//! la taxe sur les transferts, version des paramètres, durée de rétention, devise, frais à
//! centimes) ; aucun code ni socle.
//!
//! Déterminisme : dossier repris sur 2025, horloge de l'application **figée** au 15 décembre 2025 à
//! midi (UTC), jamais la date du jour (#299) ; identifiants aléatoires, aucune base partagée avec un
//! autre test. Jeux de données **synthétiques** : aucun nom, numéro, IBAN ni identifiant réel.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::many_single_char_names
)]

mod commun;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use api::alertes::{Reglages as ReglagesAlertes, constater};
use api::base::taches::SujetNotification;
use api::base::{ContexteTenant, IdUtilisateur, ouvrir_transaction};
use api::pieces::etat_rapprochement::EtatFige;
use api::serveur::{Application, Horloge, routeur};
use authz::Autorisation;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use commun::audit_valeurs::verifier_sans_valeur_metier;
use commun::banc::Banc;
use commun::brouillard::journal_de_saisie;
use commun::referentiel::{comptes, doter_repris};
use commun::releves::corps_profil;
use commun::serveur::{
    AuthentificationHorlogee, EN_TETE_UTILISATEUR, HorlogeTest, ORIGINE, Reponse, appeler,
    brancher_pieces_memoire, envoyer, lire, reglages_de_test,
};
use commun::{CabinetTest, ajouter_affecte, code_sql, creer_cabinet, env};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use time::{Date, Month};
use uuid::Uuid;

/// Année du dossier fictif (exercice repris) et mois tenu.
const ANNEE: i32 = 2025;
const MOIS: Month = Month::November;

/// Codes génériques du prélèvement sur les paiements reçus (art. 220 ter au Sénégal) et de la taxe
/// sur les transferts d'argent (art. 395 au Sénégal) : socle fiscal, ADR 0030 §7.
const PRELEVEMENT: &str = "PRELEVEMENT_PAIEMENT_RECU";
const TAXE: &str = "TAXE_TRANSFERT_ARGENT";

// --- Paramètres d'un pays -------------------------------------------------------------------------

/// Ce qui change d'un pays à l'autre : rien d'autre que des **paramètres** (paquet du pays, contexte
/// du dossier) ; le scénario est le même.
struct Pays {
    /// Code du pays du dossier.
    code: &'static str,
    /// Devise de tenue et fuseau ; `None` : ceux du dossier créé (Sénégal).
    contexte: Option<(&'static str, &'static str)>,
    /// Type d'identifiant légal propre ou commun, admis dans ce pays (données de `syscohada`).
    identifiant: &'static str,
    /// Type d'identifiant d'un **autre** pays, refusé ici (`None` : aucun à éprouver).
    identifiant_refuse: Option<&'static str>,
    /// Frais de l'opérateur du portefeuille (texte du relevé, avec virgule décimale).
    frais_operateur: &'static str,
    /// Le paquet donne l'assiette du prélèvement sur paiements reçus : le montant attendu se
    /// calcule ; sinon le contrôle est « non calculable » (jamais deviné), la proposition reste.
    assiette_connue: bool,
}

const SENEGAL: Pays = Pays {
    code: "SN",
    contexte: None,
    identifiant: "NINEA",
    identifiant_refuse: None,
    frais_operateur: "150",
    assiette_connue: true,
};

/// Pays factice : le paquet de test (valeurs inventées) est rattaché au code `CD`, tenu en CDF à
/// deux décimales ; le type `NINEA`, propre au Sénégal, y est refusé.
const FACTICE: Pays = Pays {
    code: "CD",
    contexte: Some(("CDF", "Africa/Kinshasa")),
    identifiant: "RCCM",
    identifiant_refuse: Some("NINEA"),
    frais_operateur: "150,25",
    assiette_connue: false,
};

/// Registre fiscal de la démonstration : les versions officielles du Sénégal et la version 2026.1
/// du **paquet de test factice** déclaré dans `crates/fiscal/tests/fixtures/zz` (pays `ZZ`, valeurs
/// inventées, jamais publiées dans `data/`).
///
/// Ce que le test change à ce paquet, et seulement cela, par remplacement de texte (comme
/// `tests/prelevements.rs`, `registre_factice_cd`) : le champ `pays` (`ZZ` devient `CD`) et les
/// dates de validité (rendues applicables à l'année du dossier). Raison : un dossier ne peut être
/// tenu que dans un pays du référentiel de `syscohada` (`crates/syscohada/data/pays.toml`, qui donne
/// la devise CDF à deux décimales, le fuseau et les types d'identifiants communs RCCM et AUTRE) ;
/// `ZZ` n'en est pas un. Les valeurs fiscales (taux, plafonds, assiettes, rétention) restent celles
/// du paquet factice : elles ne sont pas celles de la RDC.
fn registre() -> fiscal::Registre {
    let lire = |f: &str| {
        std::fs::read_to_string(format!(
            "{}/../fiscal/tests/fixtures/zz/2026.1/{f}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let texte = [
        "version.toml",
        "regimes-tva.toml",
        "motifs-exoneration.toml",
        "prelevements.toml",
    ]
    .map(lire)
    .join("\n")
    .replace("pays = \"ZZ\"", "pays = \"CD\"")
    .replace(
        "date_effet = \"2026-07-01\"",
        &format!("date_effet = \"{ANNEE}-01-01\""),
    )
    .replace("fin = \"2026-12-31\"", &format!("fin = \"{ANNEE}-12-31\""));
    let socle = fiscal::Socle::officiel().unwrap();
    let mut versions = fiscal::Registre::officiel()
        .unwrap()
        .versions_du_pays("SN")
        .to_vec();
    versions.push(
        fiscal::ParametresFiscaux::depuis_texte(&socle, fiscal::Portee::Pack, &texte).unwrap(),
    );
    fiscal::Registre::depuis_versions(socle, versions).unwrap()
}

/// Paramètres du pays applicables au `jour`, lus dans le registre (jamais écrits ici).
struct ParametresPays {
    version: String,
    /// Durée de rétention, en années (anonymisation complète, ADR 0031 point 7).
    retention: u16,
}

fn parametres_du_pays(registre: &fiscal::Registre, pays: &str, jour: Date) -> ParametresPays {
    let version = registre
        .versions_du_pays(pays)
        .iter()
        .rev()
        .find(|v| v.couvre(jour))
        .expect("version applicable");
    ParametresPays {
        version: version.identifiant().to_owned(),
        retention: version.retention().annees_min,
    }
}

/// Taux et plafond d'un prélèvement du paquet du pays applicable au `jour`.
fn prelevement_du_pays(
    registre: &fiscal::Registre,
    pays: &str,
    jour: Date,
    code: &str,
) -> (Decimal, Option<Decimal>) {
    let version = registre
        .versions_du_pays(pays)
        .iter()
        .rev()
        .find(|v| v.couvre(jour))
        .expect("version applicable");
    let p = version.prelevement(code).expect("prélèvement du paquet");
    (
        p.taux().valeur(),
        p.plafond().map(compta_core::Montant::valeur),
    )
}

// --- Décor ----------------------------------------------------------------------------------------

fn jour(j: u8) -> Date {
    Date::from_calendar_date(ANNEE, MOIS, j).unwrap()
}

fn texte_date(d: Date) -> String {
    commun::brouillard::texte_date(d)
}

fn date_csv(j: u8) -> String {
    format!("{j:02}/{:02}/{ANNEE}", u8::from(MOIS))
}

/// Montant décimal au format du profil de test (virgule décimale, deux décimales).
fn csv(m: Decimal) -> String {
    format!("{m:.2}").replace('.', ",")
}

/// Montant décimal canonique de l'API (sans zéros inutiles).
fn api(m: Decimal) -> String {
    m.normalize().to_string()
}

fn dec(m: i64) -> Decimal {
    Decimal::from(m)
}

/// La démonstration : application à l'horloge figée, cabinet A (le dossier tenu) et cabinet B (un
/// autre tenant), banc du dossier de A.
struct Demo {
    b: Banc,
    horloge: HorlogeTest,
    /// Cabinet témoin : son administrateur ne doit rien voir de A.
    autre: CabinetTest,
    registre: fiscal::Registre,
    /// Chemins des ressources de A connues à l'étape (relatifs à la racine du dossier).
    chemins: Vec<String>,
    /// Identifiants des ressources de A connus à l'étape.
    ids: BTreeSet<String>,
    /// Mutations que B tente sur les ressources de A (chemin relatif, corps).
    mutations: Vec<(String, String)>,
}

impl Demo {
    async fn nouvelle() -> Self {
        let env = env().await;
        let reference = Date::from_calendar_date(ANNEE, Month::December, 15).unwrap();
        let c = creer_cabinet(&env.admin, "Cabinet de démonstration").await;
        let f = doter_repris(
            &env.application,
            c.cabinet,
            c.dossier,
            c.administrateur,
            reference,
        )
        .await;
        let valideur = ajouter_affecte(&env.admin, &c, "valideur").await;
        let auditeur = ajouter_affecte(&env.admin, &c, "auditeur").await;
        let autre = creer_cabinet(&env.admin, "Cabinet témoin").await;
        doter_repris(
            &env.application,
            autre.cabinet,
            autre.dossier,
            autre.administrateur,
            reference,
        )
        .await;
        // Horloge figée : 15 décembre de l'année du dossier, midi UTC (novembre est échu).
        let horloge = HorlogeTest::default();
        horloge.fixer(reference.with_hms(12, 0, 0).unwrap().assume_utc());
        let mut reglages = reglages_de_test();
        // Débits larges : la démonstration enchaîne plus d'appels qu'un utilisateur réel.
        reglages.debit_adresse.capacite = 100_000;
        reglages.debit_utilisateur.capacite = 100_000;
        let etat = Application::avec_horloge(
            env.application.clone(),
            env.lecture_audit.clone(),
            Arc::new(Autorisation::charger().unwrap()),
            Arc::new(AuthentificationHorlogee {
                horloge: horloge.clone(),
            }),
            reglages,
            Arc::new(horloge.clone()),
        );
        brancher_pieces_memoire(&etat);
        let registre = registre();
        assert!(etat.remplacer_registre_fiscal(registre.clone()).is_ok());
        let b = Banc {
            routeur: routeur(&etat),
            env,
            c,
            f,
            valideur,
            auditeur,
        };
        Self {
            b,
            horloge,
            autre,
            registre,
            chemins: Vec::new(),
            ids: BTreeSet::new(),
            mutations: Vec::new(),
        }
    }

    fn racine(&self) -> String {
        format!(
            "/api/cabinets/{}/dossiers/{}",
            self.b.c.cabinet, self.b.c.dossier
        )
    }

    async fn poster_par(&self, u: IdUtilisateur, chemin: &str, corps: &str) -> Reponse {
        envoyer(
            &self.b.routeur,
            &format!("{}{chemin}", self.racine()),
            Some(u),
            corps,
            None,
        )
        .await
    }

    /// Mutation en session fraîche (fusion, anonymisation, export d'intégrité, contexte) : la
    /// vérification de facteur est lue sur l'horloge de test (`AuthentificationHorlogee`).
    async fn poster_frais(&self, u: IdUtilisateur, chemin: &str, corps: &str) -> Reponse {
        envoyer(
            &self.b.routeur,
            &format!("{}{chemin}", self.racine()),
            Some(u),
            corps,
            None,
        )
        .await
    }

    /// Mutation attendue avec le statut donné ; rend son JSON.
    async fn ok(&self, u: IdUtilisateur, chemin: &str, corps: &Value, statut: StatusCode) -> Value {
        // `Value::Null` : sans corps.
        let texte = if corps.is_null() {
            String::new()
        } else {
            corps.to_string()
        };
        let r = self.poster_par(u, chemin, &texte).await;
        assert_eq!(r.statut, statut, "{chemin} : {}", r.texte());
        if r.corps.is_empty() {
            Value::Null
        } else {
            r.json()
        }
    }

    async fn lu(&self, u: IdUtilisateur, chemin: &str) -> Value {
        let r = lire(
            &self.b.routeur,
            &format!("{}{chemin}", self.racine()),
            Some(u),
        )
        .await;
        assert_eq!(r.statut, StatusCode::OK, "{chemin} : {}", r.texte());
        r.json()
    }

    /// Note une ressource de A : son chemin de lecture et son identifiant.
    fn temoin(&mut self, chemin: impl Into<String>, id: &str) {
        self.chemins.push(chemin.into());
        self.ids.insert(id.to_owned());
    }

    fn id(&mut self, v: &Value) -> String {
        let id = v["id"].as_str().unwrap().to_owned();
        self.ids.insert(id.clone());
        id
    }

    /// Saisit (collaborateur), justifie et valide (valideur) une écriture ; rend son identifiant.
    async fn valider(&mut self, journal: &str, date: Date, libelle: &str, lignes: Value) -> Uuid {
        let corps = json!({
            "journal": journal,
            "date": texte_date(date),
            "libelle": libelle,
            "lignes": lignes,
        })
        .to_string();
        let (id, version) = self.b.pret_avec(&corps).await;
        let r = self.b.valider(id, version).await;
        assert_eq!(r.statut, StatusCode::OK, "{libelle} : {}", r.texte());
        self.ids.insert(id.to_string());
        id
    }

    /// Valide (valideur) un brouillon proposé : version relue, aucune modification.
    async fn valider_brouillon(&mut self, id: &str) {
        let lu = lire(
            &self.b.routeur,
            &format!("{}/{id}", self.b.base()),
            Some(self.b.valideur),
        )
        .await;
        assert_eq!(lu.statut, StatusCode::OK, "{}", lu.texte());
        let version = i32::try_from(lu.json()["version"].as_i64().unwrap()).unwrap();
        let r = self.b.valider(id.parse().unwrap(), version).await;
        assert_eq!(r.statut, StatusCode::OK, "{}", r.texte());
        self.ids.insert(id.to_owned());
    }

    /// Dépose un relevé (collaborateur, `text/csv`) sur un compte de trésorerie ; rend le dépôt.
    async fn deposer(&mut self, compte: &str, contenu: &str) -> String {
        let requete = Request::post(format!("{}/releves/comptes/{compte}/depots", self.racine()))
            .header("origin", ORIGINE)
            .header("sec-fetch-site", "same-origin")
            .header("x-sigma-csrf", "1")
            .header("content-type", "text/csv")
            .header(EN_TETE_UTILISATEUR, self.b.c.collaborateur.to_string())
            .body(Body::from(contenu.as_bytes().to_vec()))
            .unwrap();
        let r = appeler(&self.b.routeur, requete).await;
        assert_eq!(r.statut, StatusCode::CREATED, "{}", r.texte());
        let depot = r.json()["id"].as_str().unwrap().to_owned();
        self.temoin(format!("/releves/depots/{depot}"), &depot);
        depot
    }

    async fn importer(&self, depot: &str, profil: &str, corps: &str) -> Reponse {
        self.poster_par(
            self.b.c.collaborateur,
            &format!("/releves/depots/{depot}/imports/{profil}"),
            corps,
        )
        .await
    }

    /// Lignes d'un import, dans l'ordre du fichier.
    async fn lignes(&mut self, import: &str) -> Vec<Value> {
        let v = self
            .lu(
                self.b.auditeur,
                &format!("/releves/imports/{import}/lignes"),
            )
            .await;
        let lignes = v["lignes"].as_array().unwrap().clone();
        for l in &lignes {
            self.ids.insert(l["id"].as_str().unwrap().to_owned());
        }
        lignes
    }

    /// Nombre de lignes du dossier de A dans chaque table de L3, les écritures validées et l'audit.
    async fn etat_de_a(&self) -> Vec<(String, i64)> {
        let mut v = Vec::new();
        for table in commun::tables_l3()
            .into_iter()
            .chain(["ecriture_validee".to_owned(), "audit_dossier".to_owned()])
        {
            if !a_colonne(&self.b.env.admin, &table, "dossier_id").await {
                continue;
            }
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table} WHERE dossier_id = $1"
            )))
            .bind(self.b.c.dossier.uuid())
            .fetch_one(&self.b.env.admin)
            .await
            .unwrap();
            v.push((table, n));
        }
        v
    }
}

async fn a_colonne(admin: &sqlx::PgPool, table: &str, colonne: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns \
         WHERE table_schema = 'public' AND table_name = $1 AND column_name = $2)",
    )
    .bind(table)
    .bind(colonne)
    .fetch_one(admin)
    .await
    .unwrap()
}

// --- Isolation à chaque étape --------------------------------------------------------------------

/// L'administrateur du cabinet B ne voit rien de A : chaque chemin connu de A donne, chez A, un 404
/// **identique** à celui d'un cabinet inexistant ; transposé dans le dossier de B, il ne rend aucun
/// identifiant de A. Ses mutations sur les ressources de A (chez A ou dans son dossier) échouent sans
/// rien changer chez A.
async fn isoler(d: &Demo, etape: &str) {
    let b = &d.autre;
    let racine_a = d.racine();
    let racine_b = format!("/api/cabinets/{}/dossiers/{}", b.cabinet, b.dossier);
    let inexistant = format!(
        "/api/cabinets/{}/dossiers/{}",
        Uuid::new_v4(),
        Uuid::new_v4()
    );
    let avant = d.etat_de_a().await;
    for chemin in &d.chemins {
        let reference = lire(
            &d.b.routeur,
            &format!("{inexistant}{chemin}"),
            Some(b.administrateur),
        )
        .await;
        assert_eq!(reference.statut, StatusCode::NOT_FOUND, "{etape} {chemin}");
        let r = lire(
            &d.b.routeur,
            &format!("{racine_a}{chemin}"),
            Some(b.administrateur),
        )
        .await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{etape} : {chemin}");
        assert_eq!(r.corps, reference.corps, "{etape} : {chemin}");
        let r = lire(
            &d.b.routeur,
            &format!("{racine_b}{chemin}"),
            Some(b.administrateur),
        )
        .await;
        assert!(
            r.statut == StatusCode::NOT_FOUND || r.statut == StatusCode::OK,
            "{etape} : {chemin} chez B : {}",
            r.statut
        );
        let texte = r.texte();
        for id in &d.ids {
            assert!(
                !texte.contains(id.as_str()),
                "{etape} : {chemin} chez B révèle une ressource de A"
            );
        }
    }
    for (chemin, corps) in &d.mutations {
        let reference = envoyer(
            &d.b.routeur,
            &format!("{inexistant}{chemin}"),
            Some(b.administrateur),
            corps,
            None,
        )
        .await;
        let r = envoyer(
            &d.b.routeur,
            &format!("{racine_a}{chemin}"),
            Some(b.administrateur),
            corps,
            None,
        )
        .await;
        assert_eq!(r.statut, StatusCode::NOT_FOUND, "{etape} : {chemin}");
        assert_eq!(r.corps, reference.corps, "{etape} : {chemin}");
        let r = envoyer(
            &d.b.routeur,
            &format!("{racine_b}{chemin}"),
            Some(b.administrateur),
            corps,
            None,
        )
        .await;
        assert!(
            r.statut.is_client_error(),
            "{etape} : {chemin} chez B : {} {}",
            r.statut,
            r.texte()
        );
    }
    assert_eq!(d.etat_de_a().await, avant, "{etape} : A a changé");
}

// --- Relevé bancaire synthétique -------------------------------------------------------------------

/// Les 30 opérations du mois à la banque (jour, libellé, montant signé). Les numéros sont ceux des
/// lignes du relevé (1 à 30). Libellés et montants inventés.
const OPERATIONS: [(u8, &str, i64); 30] = [
    (3, "VIREMENT RECU APPORT ASSOCIES DEMO", 5_000_000),
    (4, "VIR RECU CLIENT ALPHA FA-DEMO-001", 500_000),
    (5, "CHEQUE 0000101", -350_000),
    (6, "FRAIS TENUE DE COMPTE", -2_500),
    (6, "COMMISSION SMS", -500),
    // Doublon légitime le même jour, dans le même extrait : rang d'occurrence 2.
    (6, "COMMISSION SMS", -500),
    (7, "REMISE CHEQUES 2", 450_000),
    (10, "PAIEMENT CARTE STATION DEMO", -45_000),
    (11, "VIR RECU GAMMA", 150_000),
    (12, "PAIEMENT CARTE FOURNITURES DEMO", -12_500),
    (13, "FRAIS VIREMENT", -1_000),
    (13, "PAIEMENT CARTE RESTAURANT DEMO", -18_000),
    (14, "PAIEMENT CARTE STATION DEMO", -40_000),
    (14, "COMMISSION SMS", -500),
    (17, "PAIEMENT CARTE PAPETERIE DEMO", -7_500),
    (17, "FRAIS CHEQUIER", -3_000),
    (18, "PAIEMENT CARTE STATION DEMO", -42_000),
    (18, "COMMISSION SMS", -500),
    (18, "PAIEMENT CARTE TRAITEUR DEMO", -25_000),
    (18, "FRAIS DOSSIER", -5_000),
    (19, "PAIEMENT CARTE STATION DEMO", -38_000),
    (20, "VIR RECU CLIENT ALPHA FA-DEMO-001", 700_000),
    (21, "PAIEMENT CARTE FOURNITURES DEMO", -9_000),
    (24, "COMMISSION SMS", -500),
    (25, "PAIEMENT CARTE STATION DEMO", -41_000),
    (26, "FRAIS TENUE DE COMPTE", -2_500),
    // Encaissement non comptabilisé : reste en suspens du relevé.
    (27, "VIR RECU NON IDENTIFIE", 75_000),
    (28, "PAIEMENT CARTE STATION DEMO", -39_500),
    (28, "COMMISSION SMS", -500),
    // Omise par l'extrait 2, livrée seule par un extrait correctif : identique à la 29.
    (28, "COMMISSION SMS", -500),
];

/// Lignes (numéros 1 à 30) que les règles de suggestion reconnaissent.
fn par_regle(n: usize) -> bool {
    let libelle = OPERATIONS[n - 1].1;
    ["FRAIS", "COMMISSION", "CARTE"]
        .iter()
        .any(|m| libelle.contains(m))
}

/// Solde après l'opération `n` (1 à 30), le relevé partant de zéro.
fn solde_apres(n: usize) -> i64 {
    OPERATIONS[..n].iter().map(|o| o.2).sum()
}

/// Extrait du relevé : lignes `de` à `a` (numéros 1 à 30), soldes lus.
fn extrait(de: usize, a: usize) -> String {
    let mut texte = "Date;Libellé;Montant;Solde\r\n".to_owned();
    for n in de..=a {
        let (j, libelle, montant) = OPERATIONS[n - 1];
        write!(
            texte,
            "{};{libelle};{};{}\r\n",
            date_csv(j),
            csv(dec(montant)),
            csv(dec(solde_apres(n)))
        )
        .unwrap();
    }
    texte
}

// --- Scénario --------------------------------------------------------------------------------------

#[tokio::test]
async fn demonstration_de_bout_en_bout_du_lot_l3_au_senegal() {
    scenario(&SENEGAL).await;
}

#[tokio::test]
async fn demonstration_de_bout_en_bout_du_lot_l3_dans_un_pays_factice() {
    scenario(&FACTICE).await;
}

async fn scenario(pays: &'static Pays) {
    let mut d = Demo::nouvelle().await;
    let (admin, collab) = (d.b.c.administrateur, d.b.c.collaborateur);
    let (valideur, auditeur) = (d.b.valideur, d.b.auditeur);
    let cree = StatusCode::CREATED;
    let ok = StatusCode::OK;

    // Étape 0 : contexte du pays (administrateur, session fraîche) ; paramètres seulement.
    if let Some((devise, fuseau)) = pays.contexte {
        let r = d
            .poster_frais(
                admin,
                "/contexte",
                &json!({"pays": pays.code, "devise": devise, "fuseau": fuseau}).to_string(),
            )
            .await;
        assert_eq!(r.statut, ok, "{}", r.texte());
    }
    isoler(&d, "0 contexte").await;

    // Étape 1 : tiers et conditions de règlement.
    let cond_client = d
        .ok(
            valideur,
            "/conditions-reglement",
            &json!({"code": "DEMO-50-30FDM", "libelle": "Moitié à 15 jours, solde 30 jours fin de mois",
                    "termes": [
                        {"valeur": "pourcentage", "montant": "50", "delai": "jours", "jours": 15},
                        {"valeur": "solde", "delai": "fin_de_mois", "jours": 30}]}),
            cree,
        )
        .await;
    let cond_client = d.id(&cond_client);
    d.temoin(format!("/conditions-reglement/{cond_client}"), &cond_client);
    let cond_fournisseur = d
        .ok(
            valideur,
            "/conditions-reglement",
            &json!({"code": "DEMO-10J", "libelle": "10 jours",
                    "termes": [{"valeur": "solde", "delai": "jours", "jours": 10}]}),
            cree,
        )
        .await;
    let cond_fournisseur = d.id(&cond_fournisseur);
    let collectif_client = comptes().collectif.to_string();
    let collectif_fournisseur = comptes().fournisseur.to_string();
    let creer_tiers = |nom: &str, genre: &str, compte: &str| json!({"nom": nom, "type": genre, "compte_collectif": compte});
    let alpha = d
        .ok(
            collab,
            "/tiers",
            &creer_tiers("Client Démo Alpha", "client", &collectif_client),
            cree,
        )
        .await;
    let alpha = d.id(&alpha);
    let fiche = |identifiant: &str, condition: &str| {
        json!({
            "identifiants": [{"type": pays.identifiant, "valeur": identifiant}],
            "adresses": [{"libelle": "Siège", "rue": "1 rue de la Démonstration",
                          "ville": "Ville Démo", "pays": pays.code}],
            "contacts": [{"type": "courriel", "valeur": "contact@exemple.invalid",
                          "nom": "Contact Démo"}],
            "condition_reglement": condition,
        })
    };
    d.ok(
        collab,
        &format!("/tiers/{alpha}/modification"),
        &fiche("DEMO-ID-0001", &cond_client),
        ok,
    )
    .await;
    if let Some(refuse) = pays.identifiant_refuse {
        // Un type d'identifiant d'un autre pays : refusé (paquet du pays du dossier).
        let r = d
            .poster_par(
                collab,
                &format!("/tiers/{alpha}/modification"),
                &json!({"identifiants": [{"type": refuse, "valeur": "DEMO-ID-0009"}]}).to_string(),
            )
            .await;
        assert_eq!(r.statut, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.texte());
    }
    d.temoin(format!("/tiers/{alpha}"), &alpha);
    let beta = d
        .ok(
            collab,
            "/tiers",
            &creer_tiers(
                "Fournisseur Démo Beta",
                "fournisseur",
                &collectif_fournisseur,
            ),
            cree,
        )
        .await;
    let beta = d.id(&beta);
    d.ok(
        collab,
        &format!("/tiers/{beta}/modification"),
        &fiche("DEMO-ID-0002", &cond_fournisseur),
        ok,
    )
    .await;
    // Coordonnée bancaire synthétique : journalisée, alerte aux administrateurs, masquée à
    // l'auditeur.
    d.ok(
        collab,
        &format!("/tiers/{beta}/comptes-bancaires"),
        &json!({"comptes": [{"type": "AUTRE", "numero": "DEMO-BANQUE-0002"}]}),
        ok,
    )
    .await;
    let r = lire(
        &d.b.routeur,
        &format!("{}/tiers/{beta}/comptes-bancaires", d.racine()),
        Some(auditeur),
    )
    .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    d.temoin(format!("/tiers/{beta}"), &beta);
    // Doublon d'Alpha saisi par erreur : même identifiant, signalé, jamais refusé.
    let doublon = d
        .ok(
            collab,
            "/tiers",
            &creer_tiers("Client Demo Alpha (doublon)", "client", &collectif_client),
            cree,
        )
        .await;
    let doublon = d.id(&doublon);
    let v = d
        .ok(
            collab,
            &format!("/tiers/{doublon}/modification"),
            &json!({"identifiants": [{"type": pays.identifiant, "valeur": "demo-id-0001"}]}),
            ok,
        )
        .await;
    assert_eq!(v["avertissements"][0]["code"], "identifiant_doublon", "{v}");
    assert_eq!(v["avertissements"][0]["tiers"], json!([alpha.clone()]));
    // Prospect sans suite (sera anonymisé).
    let delta = d
        .ok(
            collab,
            "/tiers",
            &creer_tiers("Prospect Démo Delta", "client", &collectif_client),
            cree,
        )
        .await;
    let delta = d.id(&delta);
    d.ok(
        collab,
        &format!("/tiers/{delta}/modification"),
        &fiche("DEMO-ID-0004", &cond_client),
        ok,
    )
    .await;
    d.temoin("/tiers", &delta);
    d.temoin("/conditions-reglement", &cond_fournisseur);
    d.mutations.push((
        format!("/tiers/{alpha}/modification"),
        json!({"nom": "Renommé par B"}).to_string(),
    ));
    d.mutations.push((
        format!("/tiers/{doublon}/fusion"),
        json!({"cible": alpha, "motif": "Fusion par B"}).to_string(),
    ));
    isoler(&d, "1 tiers").await;

    // Étape 2 : comptes de trésorerie (création assistée du sous-compte et du journal) et
    // sous-comptes de contrepartie (aucun numéro écrit en dur : suffixes du compte de base).
    let banque = d
        .ok(
            valideur,
            "/tresorerie/comptes",
            &json!({"type": "banque", "nom": "Banque démo"}),
            cree,
        )
        .await;
    let banque_id = d.id(&banque);
    let banque_compte = banque["compte"]["numero"].as_str().unwrap().to_owned();
    let banque_journal = banque["journal"]["code"].as_str().unwrap().to_owned();
    d.temoin(format!("/tresorerie/comptes/{banque_id}"), &banque_id);
    let portefeuille = d
        .ok(
            valideur,
            "/tresorerie/comptes",
            &json!({"type": "portefeuille", "nom": "Portefeuille démo", "segment": "DEMO",
                    "code_journal": "MMD"}),
            cree,
        )
        .await;
    let portefeuille_id = d.id(&portefeuille);
    let portefeuille_compte = portefeuille["compte"]["numero"]
        .as_str()
        .unwrap()
        .to_owned();
    d.temoin("/tresorerie/comptes", &portefeuille_id);
    let mut sous = BTreeMap::new();
    for suffixe in ["VTE", "ACH", "CHG", "APP", "PRL", "FRA", "ATT"] {
        let numero = format!("{}-{suffixe}", comptes().base);
        d.ok(
            admin,
            "/comptes",
            &json!({"numero": numero, "intitule": format!("Démo {suffixe}"), "genre": "sous_compte"}),
            cree,
        )
        .await;
        sous.insert(suffixe, numero);
    }
    d.mutations.push((
        format!("/tresorerie/comptes/{banque_id}/modification"),
        json!({"nom": "Renommé par B"}).to_string(),
    ));
    isoler(&d, "2 trésorerie").await;

    // Étape 3 : factures, une ligne de tiers par terme ; échéances de l'assistant, copiées à la
    // validation, hors du contenu haché.
    let assistant = d
        .lu(
            collab,
            &format!(
                "/conditions-reglement/{cond_client}/echeances?date={}&montant=1200000",
                texte_date(jour(3))
            ),
        )
        .await;
    let termes: Vec<(String, String)> = assistant["termes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["date"].as_str().unwrap().to_owned(),
                t["montant"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        termes,
        [
            (texte_date(jour(18)), "600000".to_owned()),
            // Fin du mois de la facture, puis 30 jours (condition « fin_de_mois », ADR 0033).
            (format!("{ANNEE}-12-30"), "600000".to_owned()),
        ],
        "{assistant}"
    );
    let ligne = |compte: &str, sens: &str, montant: &str| json!({"compte": compte, "sens": sens, "montant": montant});
    let ligne_tiers =
        |compte: &str, sens: &str, montant: &str, tiers: &str, echeance: Option<&str>| {
            let mut l = json!({"compte": compte, "sens": sens, "montant": montant, "tiers": tiers});
            if let Some(e) = echeance {
                l["date_echeance"] = json!(e);
            }
            l
        };
    let journal = journal_de_saisie();
    let fa = d
        .valider(
            &journal,
            jour(3),
            "Facture FA-DEMO-001",
            json!([
                ligne_tiers(
                    &collectif_client,
                    "debit",
                    &termes[0].1,
                    &alpha,
                    Some(&termes[0].0)
                ),
                ligne_tiers(
                    &collectif_client,
                    "debit",
                    &termes[1].1,
                    &alpha,
                    Some(&termes[1].0)
                ),
                ligne(&sous["VTE"], "credit", "1200000"),
            ]),
        )
        .await;
    let echeances = d.lu(auditeur, &format!("/echeances/{fa}")).await;
    let initiales: Vec<&str> = echeances["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["echeance_initiale"].as_str().unwrap())
        .collect();
    assert_eq!(initiales, [termes[0].0.as_str(), termes[1].0.as_str()]);
    d.temoin(format!("/echeances/{fa}"), &fa.to_string());
    let echeance_ff = d
        .lu(
            collab,
            &format!(
                "/conditions-reglement/{cond_fournisseur}/echeances?date={}&montant=470000",
                texte_date(jour(4))
            ),
        )
        .await["termes"][0]["date"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(echeance_ff, texte_date(jour(14)));
    let ff = d
        .valider(
            &journal,
            jour(4),
            "Facture fournisseur FF-DEMO-001",
            json!([
                ligne(&sous["ACH"], "debit", "470000"),
                ligne_tiers(
                    &collectif_fournisseur,
                    "credit",
                    "470000",
                    &beta,
                    Some(&echeance_ff)
                ),
            ]),
        )
        .await;
    for (rang, texte, ..) in d.b.chaine().await {
        assert!(!texte.contains("echeance"), "écriture {rang}");
    }
    assert!(d.b.chaine_valide().await);
    d.temoin(format!("/echeances/tiers/{alpha}"), &ff.to_string());
    isoler(&d, "3 factures et échéances").await;

    // Étape 4 : opérations de banque saisies à la main (journal de la banque) ; la ligne de la
    // banque est notée (écriture, position) pour le pointage.
    let encaissement = |montant: &str, contrepartie: Value| {
        json!([ligne(&banque_compte, "debit", montant), contrepartie])
    };
    let decaissement = |montant: &str, contrepartie: Value| {
        json!([contrepartie, ligne(&banque_compte, "credit", montant)])
    };
    let e1 = d
        .valider(
            &banque_journal,
            jour(3),
            "Apport des associés",
            encaissement("5000000", ligne(&sous["APP"], "credit", "5000000")),
        )
        .await;
    let e2 = d
        .valider(
            &banque_journal,
            jour(4),
            "Règlement partiel FA-DEMO-001",
            encaissement(
                "500000",
                ligne_tiers(&collectif_client, "credit", "500000", &alpha, None),
            ),
        )
        .await;
    let e3 = d
        .valider(
            &banque_journal,
            jour(5),
            "Chèque 0000101 FF-DEMO-001",
            decaissement(
                "350000",
                ligne_tiers(&collectif_fournisseur, "debit", "350000", &beta, None),
            ),
        )
        .await;
    let mut ventes = Vec::new();
    for (j, montant, libelle) in [
        (7, "300000", "Vente comptant, chèque 1"),
        (7, "150000", "Vente comptant, chèque 2"),
        (11, "100000", "Vente comptant Gamma 1"),
        (11, "50000", "Vente comptant Gamma 2"),
    ] {
        ventes.push(
            d.valider(
                &banque_journal,
                jour(j),
                libelle,
                encaissement(montant, ligne(&sous["VTE"], "credit", montant)),
            )
            .await,
        );
    }
    let [e4, e5, e6, e7] = ventes[..] else {
        unreachable!()
    };
    // Le solde d'Alpha est payé… mais saisi sur le doublon (erreur que la fusion corrigera).
    let e8 = d
        .valider(
            &banque_journal,
            jour(20),
            "Règlement du solde FA-DEMO-001",
            encaissement(
                "700000",
                ligne_tiers(&collectif_client, "credit", "700000", &doublon, None),
            ),
        )
        .await;
    // Chèque émis le 27, non encore encaissé : suspens comptable.
    let e9 = d
        .valider(
            &banque_journal,
            jour(27),
            "Chèque 0000102 FF-DEMO-001",
            decaissement(
                "120000",
                ligne_tiers(&collectif_fournisseur, "debit", "120000", &beta, None),
            ),
        )
        .await;
    let validees_avant_l3 = instantane_valide(&d).await;
    let balance_avant = d.lu(auditeur, "/editions/balance").await;
    let grand_livre_avant = d.lu(auditeur, "/editions/grand-livre").await;
    isoler(&d, "4 opérations de banque").await;

    // Étape 5 : lettrage manuel partiel ; fusion du doublon ; lettrage total ; rupture tracée puis
    // relettrage.
    let lettrer = |lignes: &[(Uuid, u16)]| {
        json!({"lignes": lignes.iter()
            .map(|(e, p)| json!({"ecriture": e.to_string(), "position": p}))
            .collect::<Vec<_>>()})
    };
    let a = d
        .ok(
            collab,
            "/lettrage/lettrages",
            &lettrer(&[(e2, 2), (fa, 1)]),
            cree,
        )
        .await;
    assert_eq!(
        (&a["lettre"], &a["total"]),
        (&json!("A"), &json!(false)),
        "{a}"
    );
    let id_a = d.id(&a);
    // Avant la fusion, le règlement du doublon ne se lettre pas avec la facture d'Alpha.
    let r = d
        .poster_par(
            collab,
            "/lettrage/lettrages",
            &lettrer(&[(fa, 1), (fa, 2), (e8, 2)]).to_string(),
        )
        .await;
    assert!(r.statut.is_client_error(), "{}", r.texte());
    let apercu = d
        .lu(
            admin,
            &format!("/tiers/{doublon}/fusion/apercu?cible={alpha}"),
        )
        .await;
    assert!(apercu.is_object(), "{apercu}");
    let r = d
        .poster_frais(
            admin,
            &format!("/tiers/{doublon}/fusion"),
            &json!({"cible": alpha, "motif": "Doublon de saisie"}).to_string(),
        )
        .await;
    assert_eq!(r.statut, ok, "{}", r.texte());
    let bb = d
        .ok(
            collab,
            "/lettrage/lettrages",
            &lettrer(&[(fa, 1), (fa, 2), (e8, 2)]),
            cree,
        )
        .await;
    assert_eq!(
        (&bb["lettre"], &bb["total"]),
        (&json!("B"), &json!(true)),
        "{bb}"
    );
    let id_b = d.id(&bb);
    let r = d
        .poster_par(
            valideur,
            &format!("/lettrage/lettrages/{id_b}/rupture"),
            &json!({"motif": "Règlement imputé trop tôt"}).to_string(),
        )
        .await;
    assert!(r.statut.is_success(), "{}", r.texte());
    let c = d
        .ok(
            collab,
            "/lettrage/lettrages",
            &lettrer(&[(fa, 1), (fa, 2), (e8, 2)]),
            cree,
        )
        .await;
    assert_eq!(
        (&c["lettre"], &c["total"]),
        (&json!("C"), &json!(true)),
        "{c}"
    );
    d.id(&c);
    d.temoin(format!("/lettrage/tiers/{alpha}"), &id_a);
    // Le lettrage, la rupture et la fusion ne changent ni la balance, ni le grand livre, ni aucune
    // écriture validée.
    assert_eq!(d.lu(auditeur, "/editions/balance").await, balance_avant);
    assert_eq!(
        d.lu(auditeur, "/editions/grand-livre").await,
        grand_livre_avant
    );
    assert_eq!(instantane_valide(&d).await, validees_avant_l3);
    d.mutations.push((
        "/lettrage/lettrages".to_owned(),
        lettrer(&[(fa, 1), (e2, 2)]).to_string(),
    ));
    d.mutations.push((
        format!("/lettrage/lettrages/{id_a}/rupture"),
        json!({"motif": "Rupture par B"}).to_string(),
    ));
    isoler(&d, "5 lettrage manuel et fusion").await;

    // Étape 6 : lettrage automatique du fournisseur (combinaison), proposé puis appliqué sous le
    // paramètre du dossier.
    let compte_fournisseur = id_compte(&d, &collectif_fournisseur).await;
    d.ok(
        valideur,
        "/lettrage/regles",
        &json!({"combinaison": true, "lignes_max": 6, "budget": 100_000,
                "application_automatique": true}),
        cree,
    )
    .await;
    let propositions = d
        .lu(
            collab,
            &format!("/lettrage/comptes/{compte_fournisseur}/propositions"),
        )
        .await;
    assert_eq!(
        propositions["propositions"].as_array().unwrap().len(),
        1,
        "{propositions}"
    );
    let v = d
        .ok(
            collab,
            &format!("/lettrage/comptes/{compte_fournisseur}/application"),
            &json!({}),
            ok,
        )
        .await;
    let appliques = v["lettrages"].as_array().unwrap();
    assert_eq!(appliques.len(), 1, "{v}");
    assert_eq!(v["origine"], "automatique");
    assert_eq!(appliques[0]["regle"], "combinaison");
    assert_eq!(instantane_valide(&d).await, validees_avant_l3);
    d.temoin(
        format!("/lettrage/comptes/{compte_fournisseur}"),
        &e3.to_string(),
    );
    isoler(&d, "6 lettrage automatique").await;

    // Étape 7 : balance âgée, reconstituée à deux dates (les lettrages faits après n'y comptent que
    // si leurs deux lignes sont datées au plus tard ce jour ; ADR 0032).
    let au_15 = d
        .lu(
            auditeur,
            &format!("/editions-tiers/balance-agee?date={}", texte_date(jour(15))),
        )
        .await;
    let ta = tiers_de(&au_15, &alpha);
    assert_eq!(ta["solde"], "700000", "{au_15}");
    assert_eq!(colonnes(&ta["colonnes"])[0], ("700000".into(), "0".into()));
    let tb = tiers_de(&au_15, &beta);
    assert_eq!(tb["solde"], "-120000", "{au_15}");
    assert_eq!(colonnes(&tb["colonnes"])[1], ("0".into(), "120000".into()));
    // Le tiers résolu d'Alpha comprend la source de sa fusion (le doublon).
    let alpha_resolu = [&alpha, &doublon];
    let beta_seul = [&beta];
    for (tiers, vue) in [(&alpha_resolu[..], ta), (&beta_seul[..], tb)] {
        let oracle = solde_auxiliaire(&d, tiers, jour(15)).await;
        assert_eq!(somme_colonnes(&colonnes(&vue["colonnes"])), oracle);
        assert_eq!(
            vue["solde"].as_str().unwrap().parse::<Decimal>().unwrap(),
            oracle
        );
    }
    let fin = texte_date(jour(30));
    let au_30 = d
        .lu(
            auditeur,
            &format!("/editions-tiers/balance-agee?date={fin}"),
        )
        .await;
    // Au 30, tout est lettré : soldes auxiliaires nuls (oracle), aucun tiers ouvert dans la
    // balance âgée, totaux nuls.
    for tiers in [&alpha_resolu[..], &beta_seul[..]] {
        let oracle = solde_auxiliaire(&d, tiers, jour(30)).await;
        assert_eq!(oracle, Decimal::ZERO);
        assert!(
            au_30["tiers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["tiers"] != tiers[0].as_str()),
            "{au_30}"
        );
    }
    assert_eq!(au_30["totaux"]["soldes_debiteurs"], "0", "{au_30}");
    assert_eq!(au_30["totaux"]["soldes_crediteurs"], "0", "{au_30}");
    d.chemins.push(format!(
        "/editions-tiers/releves/{alpha}?contenu=ouvertes&date={fin}"
    ));
    isoler(&d, "7 balance âgée").await;

    // Étape 8 : relevé CSV en trois extraits ; profil, règles de suggestion, compte d'attente.
    let profil = d
        .ok(
            valideur,
            "/releves/profils",
            &serde_json::from_str::<Value>(&corps_profil("Banque démo")).unwrap(),
            cree,
        )
        .await;
    let profil = d.id(&profil);
    d.temoin(format!("/releves/profils/{profil}"), &profil);
    for (rang, (nom, motif, compte)) in [
        ("Frais bancaires", "FRAIS", "CHG"),
        ("Commissions", "COMMISSION", "CHG"),
        ("Cartes", "CARTE", "ACH"),
    ]
    .into_iter()
    .enumerate()
    {
        let regle = d
            .ok(
                valideur,
                "/releves/regles",
                &json!({"nom": nom, "rang": rang + 1, "regle": {
                    "libelle": {"mode": "contient", "valeur": motif},
                    "effet": {"compte": sous[compte]}}}),
                cree,
            )
            .await;
        d.id(&regle);
    }
    d.ok(
        valideur,
        "/releves/compte-attente",
        &json!({"compte": sous["ATT"]}),
        cree,
    )
    .await;
    // Extrait 1 : lignes 1 à 20 (le doublon légitime du 6 est importé : rang 2).
    let depot1 = d.deposer(&banque_id, &extrait(1, 20)).await;
    let r = d.importer(&depot1, &profil, "").await;
    assert_eq!(r.statut, cree, "{}", r.texte());
    let i1 = r.json();
    assert_eq!(i1["import"]["lignes_importees"], 20, "{i1}");
    assert_eq!(i1["import"]["source_soldes"], "lus");
    assert_eq!(i1["import"]["solde_debut"], "0");
    assert_eq!(i1["import"]["solde_fin"], api(dec(solde_apres(20))));
    let import1 = d.id(&i1["import"]);
    d.temoin(format!("/releves/imports/{import1}"), &import1);
    // Le même fichier, rejoué : refusé en bloc, rien n'est ajouté.
    let r = d.importer(&depot1, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["erreur"], "releve_deja_importe");
    // Extrait 2 : lignes 18 à 29, qui recouvre le premier : 3 ignorées, 9 importées.
    let depot2 = d.deposer(&banque_id, &extrait(18, 29)).await;
    let r = d.importer(&depot2, &profil, "").await;
    assert_eq!(r.statut, cree, "{}", r.texte());
    let i2 = r.json();
    assert_eq!(
        (
            &i2["import"]["lignes_importees"],
            &i2["import"]["lignes_ignorees"]
        ),
        (&json!(9), &json!(3)),
        "{i2}"
    );
    // Les lignes déjà importées sont signalées. (Sur `main` avant #301, le solde de début de
    // l'extrait, antérieur à la fin du précédent qu'il recouvre, donnait aussi à tort
    // `releve_rupture_solde` ; #301 le corrige : seul le premier avertissement est asserté.)
    assert_eq!(
        i2["avertissements"][0],
        json!({"code": "lignes_deja_importees", "nombre": 3})
    );
    let import2 = d.id(&i2["import"]);
    // Extrait correctif : la ligne 30, identique à la 29 ; ignorée d'abord (toutes connues), puis
    // confirmée comme distincte (rang suivant, confirmation journalisée).
    let depot3 = d.deposer(&banque_id, &extrait(30, 30)).await;
    let r = d.importer(&depot3, &profil, "").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    let r = d.importer(&depot3, &profil, r#"{"confirmer":[2]}"#).await;
    assert_eq!(r.statut, cree, "{}", r.texte());
    let i3 = r.json();
    assert_eq!(i3["import"]["lignes_confirmees"], 1, "{i3}");
    assert_eq!(i3["confirmees"][0]["rang"], 2);
    let import3 = d.id(&i3["import"]);
    let mut lignes: Vec<Value> = Vec::new();
    for import in [&import1, &import2, &import3] {
        lignes.extend(d.lignes(import).await);
    }
    assert_eq!(lignes.len(), 30, "relevé de 30 lignes");
    // Numéro d'opération (1 à 30) → identifiant de la ligne de relevé.
    let numeros: Vec<usize> = (1..=20).chain(21..=29).chain([30]).collect();
    let ligne_releve: BTreeMap<usize, String> = numeros
        .iter()
        .zip(&lignes)
        .map(|(n, l)| {
            assert_eq!(
                l["montant"].as_str().unwrap().parse::<Decimal>().unwrap(),
                dec(OPERATIONS[n - 1].2),
                "ligne {n}"
            );
            (*n, l["id"].as_str().unwrap().to_owned())
        })
        .collect();
    d.chemins.push("/releves/imports".to_owned());
    d.chemins.push("/releves/depots".to_owned());
    isoler(&d, "8 relevé importé").await;

    // Étape 9 : propositions de brouillon (règles, compte d'attente), validées par un humain ;
    // l'encaissement non identifié reste « à justifier ».
    let mut proposes = 0;
    for (import, de, a) in [(&import1, 1, 20), (&import2, 21, 29), (&import3, 30, 30)] {
        let choisies: Vec<&String> = (de..=a)
            .filter(|n| par_regle(*n) || *n == 27)
            .map(|n| &ligne_releve[&n])
            .collect();
        let v = d
            .ok(
                collab,
                &format!("/releves/imports/{import}/propositions"),
                &json!({"lignes": choisies}),
                cree,
            )
            .await;
        for p in v["propositions"].as_array().unwrap() {
            let brouillon = p["brouillon"].as_str().unwrap().to_owned();
            if p["nature"] == "regle" {
                d.valider_brouillon(&brouillon).await;
                proposes += 1;
            } else {
                assert_eq!(p["nature"], "attente", "{p}");
                assert_eq!(p["ligne_releve"], ligne_releve[&27].as_str());
            }
        }
    }
    assert_eq!(proposes, (1..=30).filter(|n| par_regle(*n)).count());
    let vue = d
        .lu(auditeur, &format!("/releves/imports/{import2}/lignes"))
        .await;
    let attente = vue["lignes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == ligne_releve[&27].as_str())
        .unwrap();
    assert_eq!(attente["statut"], "a_justifier");
    isoler(&d, "9 propositions validées").await;

    // Étape 10 : pointage manuel (1-1, N-N, partiel) puis des propositions validées.
    let pointer = |releve: &[(&str, Option<&str>)], ecritures: &[(Uuid, u16)]| {
        json!({
            "releve": releve.iter().map(|(l, m)| match m {
                Some(m) => json!({"ligne": l, "montant": m}),
                None => json!({"ligne": l}),
            }).collect::<Vec<_>>(),
            "ecritures": ecritures.iter()
                .map(|(e, p)| json!({"ecriture": e.to_string(), "position": p}))
                .collect::<Vec<_>>(),
        })
    };
    let chemin_pointage = format!("/rapprochement/comptes/{banque_id}/pointages");
    let l = |n: usize| ligne_releve[&n].as_str();
    for (releve, ecritures) in [
        (vec![(l(1), None)], vec![(e1, 1)]),
        (vec![(l(2), None)], vec![(e2, 1)]),
        (vec![(l(3), None)], vec![(e3, 2)]),
        // Remise de deux chèques : une ligne du relevé, deux écritures.
        (vec![(l(7), None)], vec![(e4, 1), (e5, 1)]),
        (vec![(l(22), None)], vec![(e8, 1)]),
    ] {
        let p = d
            .ok(
                collab,
                &chemin_pointage,
                &pointer(&releve, &ecritures),
                cree,
            )
            .await;
        d.id(&p);
    }
    // Pointage partiel : 100 000 des 150 000 de la ligne 9, puis le reste.
    let p = d
        .ok(
            collab,
            &chemin_pointage,
            &pointer(&[(l(9), Some("100000"))], &[(e6, 1)]),
            cree,
        )
        .await;
    assert_eq!(p["partiel"], true, "{p}");
    let partiel = d.id(&p);
    let p = d
        .ok(
            collab,
            &chemin_pointage,
            &pointer(&[(l(9), None)], &[(e7, 1)]),
            cree,
        )
        .await;
    assert_eq!(p["montant"], "50000", "{p}");
    d.id(&p);
    let v = d
        .ok(
            collab,
            &format!("{chemin_pointage}/propositions"),
            &Value::Null,
            cree,
        )
        .await;
    assert_eq!(
        v["pointages"].as_array().unwrap().len(),
        (1..=30).filter(|n| par_regle(*n)).count(),
        "{v}"
    );
    d.temoin(chemin_pointage.clone(), &partiel);
    d.mutations.push((
        chemin_pointage.clone(),
        pointer(&[(l(27), None)], &[(e9, 2)]).to_string(),
    ));
    d.mutations.push((
        format!("/rapprochement/pointages/{partiel}/rupture"),
        json!({"motif": "Rupture par B"}).to_string(),
    ));
    isoler(&d, "10 pointage").await;

    // Étape 11 : état de rapprochement au dernier jour du mois : écart nul, non pointés des deux
    // côtés (encaissement non comptabilisé au relevé, chèque émis non encaissé en comptabilité).
    let etat = d
        .lu(
            auditeur,
            &format!("/rapprochement/comptes/{banque_id}/etat?date={fin}"),
        )
        .await;
    let solde_releve = dec(solde_apres(30));
    let solde_comptable = solde_releve - dec(75_000) - dec(120_000);
    assert_eq!(etat["solde_releve"], api(solde_releve), "{etat}");
    assert_eq!(etat["solde_comptable"], api(solde_comptable), "{etat}");
    assert_eq!(etat["non_pointe_releve"], "75000");
    assert_eq!(etat["non_pointe_comptable"], "-120000");
    assert_eq!(etat["ecart"], "0", "{etat}");
    assert_eq!(etat["ecart_nul"], true);
    assert_eq!(etat["ouverture"]["releve"], "0");
    assert_eq!(etat["ouverture"]["comptable"], "0");
    let suspens = |cote: &str, cle: &str| -> Vec<String> {
        etat[cote]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s[cle].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        suspens("suspens_releve", "ligne"),
        [ligne_releve[&27].clone()]
    );
    assert_eq!(suspens("suspens_comptable", "ecriture"), [e9.to_string()]);
    d.chemins.push(format!(
        "/rapprochement/comptes/{banque_id}/etat?date={fin}"
    ));
    isoler(&d, "11 état à écart nul").await;

    // Étape 12 : portefeuille de monnaie électronique ; prélèvement sur paiements reçus et taxe
    // sur un transfert envoyé, reconnus, contrôlés avec les paramètres du pays à la date (taux et
    // plafond lus dans le paquet), proposés en brouillon, validés par un humain.
    let version = parametres_du_pays(&d.registre, pays.code, jour(12)).version;
    let (taux, _) = prelevement_du_pays(&d.registre, pays.code, jour(12), PRELEVEMENT);
    let (taux_taxe, plafond_taxe) = prelevement_du_pays(&d.registre, pays.code, jour(20), TAXE);
    let decimales = if pays.contexte.is_some() { 2 } else { 0 };
    let calcule = |assiette: i64, taux: Decimal| {
        (dec(assiette) * taux / dec(100))
            .round_dp_with_strategy(decimales, RoundingStrategy::MidpointAwayFromZero)
    };
    let frais: Decimal = pays.frais_operateur.replace(',', ".").parse().unwrap();
    let (p1, p2) = (calcule(20_000, taux), calcule(36_000, taux));
    let taxe = plafond_taxe.map_or(calcule(30_000, taux_taxe), |p| {
        calcule(30_000, taux_taxe).min(p)
    });
    let mouvements = [
        (12, "PAIEMENT MARCHAND CLIENT DEMO 1", dec(20_000)),
        (12, "PRELEVEMENT CLIENT DEMO 1", -p1),
        (12, "OPERATEUR COUT DE SERVICE", -frais),
        (19, "PAIEMENT MARCHAND CLIENT DEMO 2", dec(36_000)),
        (19, "PRELEVEMENT CLIENT DEMO 2", -p2),
        (20, "TRANSFERT ENVOYE DEMO", dec(-30_000)),
        (20, "TAXE TRANSFERT DEMO", -taxe),
    ];
    let mut texte = "Date;Libellé;Montant;Solde\r\n".to_owned();
    let mut solde = Decimal::ZERO;
    for (j, libelle, m) in mouvements {
        solde += m;
        write!(
            texte,
            "{};{libelle};{};{}\r\n",
            date_csv(j),
            csv(m),
            csv(solde)
        )
        .unwrap();
    }
    let depot = d.deposer(&portefeuille_id, &texte).await;
    let r = d.importer(&depot, &profil, "").await;
    assert_eq!(r.statut, cree, "{}", r.texte());
    let import_mm = d.id(&r.json()["import"]);
    let lm: Vec<String> = d
        .lignes(&import_mm)
        .await
        .iter()
        .map(|l| l["id"].as_str().unwrap().to_owned())
        .collect();
    let regle = d
        .ok(
            valideur,
            "/releves/regles",
            &json!({"nom": "Paiements marchands", "rang": 4, "regle": {"sens": "entree",
                    "libelle": {"mode": "contient", "valeur": "paiement marchand"},
                    "effet": {"compte": sous["VTE"], "libelle": "Encaissement marchand"}}}),
            cree,
        )
        .await;
    let regle = d.id(&regle);
    d.ok(
        valideur,
        &format!("/prelevements/regles/{regle}"),
        &json!({"prelevements": [{"code": PRELEVEMENT, "role": "charge_prelevement"}],
                "compte_frais": sous["FRA"]}),
        cree,
    )
    .await;
    let regle_transferts = d
        .ok(
            valideur,
            "/releves/regles",
            &json!({"nom": "Transferts envoyés", "rang": 5, "regle": {"sens": "sortie",
                    "libelle": {"mode": "contient", "valeur": "transfert envoye"},
                    "effet": {"compte": sous["ACH"], "libelle": "Transfert envoyé"}}}),
            cree,
        )
        .await;
    let regle_transferts = d.id(&regle_transferts);
    d.ok(
        valideur,
        &format!("/prelevements/regles/{regle_transferts}"),
        &json!({"prelevements": [{"code": TAXE, "role": "charge_prelevement"}]}),
        cree,
    )
    .await;
    d.ok(
        valideur,
        "/prelevements/comptes",
        &json!({"role": "charge_prelevement", "compte": sous["PRL"]}),
        cree,
    )
    .await;
    let apercu = d
        .lu(
            auditeur,
            &format!("/prelevements/imports/{import_mm}/reconnaissance"),
        )
        .await;
    let controle = &apercu["lignes"][0]["controles"][0];
    assert_eq!(controle["code"], PRELEVEMENT, "{apercu}");
    assert_eq!(controle["version_parametres"], version.as_str());
    assert_eq!(controle["taux"], api(taux));
    if pays.assiette_connue {
        assert_eq!(controle["statut"], "calcule", "{apercu}");
        assert_eq!(controle["attendu"], api(p1), "{apercu}");
    } else {
        assert_eq!(
            (
                &controle["statut"],
                &controle["motif"],
                &controle["attendu"]
            ),
            (
                &json!("non_calculable"),
                &json!("assiette_non_trouvee"),
                &Value::Null
            ),
            "{apercu}"
        );
    }
    let v = d
        .ok(
            collab,
            &format!("/prelevements/imports/{import_mm}/propositions"),
            &json!({"operations": [
                {"paiement": lm[0], "prelevements": [{"code": PRELEVEMENT, "ligne": lm[1]}],
                 "frais": [lm[2]]},
                {"paiement": lm[3], "prelevements": [{"code": PRELEVEMENT, "ligne": lm[4]}]},
                {"paiement": lm[5], "prelevements": [{"code": TAXE, "ligne": lm[6]}]},
            ]}),
            cree,
        )
        .await;
    let props = v["propositions"].as_array().unwrap().clone();
    assert_eq!(props.len(), 3, "{v}");
    let mut brouillons = Vec::new();
    for (i, p) in props.iter().enumerate() {
        assert_eq!(p["version_parametres"], version.as_str());
        // La taxe (dernière opération) a son assiette dans les deux paquets : calculée,
        // conforme au relevé ; le prélèvement du paquet factice n'en a pas : non calculable.
        let attendu = if pays.assiette_connue || i == 2 {
            "conforme"
        } else {
            "non_calculable"
        };
        assert_eq!(p["controles"][0]["statut"], attendu, "{p}");
        brouillons.push(p["brouillon"].as_str().unwrap().to_owned());
    }
    // Au brouillard seulement : rien n'est validé tant qu'un humain ne l'a pas fait.
    for brouillon in &brouillons {
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM ecriture_validee WHERE id = $1::uuid")
                .bind(brouillon)
                .fetch_one(&d.b.env.admin)
                .await
                .unwrap();
        assert_eq!(n, 0);
        d.valider_brouillon(brouillon).await;
    }
    assert_eq!(props[2]["controles"][0]["code"], TAXE);
    assert_eq!(props[2]["controles"][0]["taux"], api(taux_taxe));
    assert_eq!(props[2]["controles"][0]["attendu"], api(taxe));
    for (releve, brouillon) in [
        (&lm[0..3], &brouillons[0]),
        (&lm[3..5], &brouillons[1]),
        (&lm[5..7], &brouillons[2]),
    ] {
        let ecriture: Uuid = brouillon.parse().unwrap();
        let position = position_du_compte(&d, ecriture, &portefeuille_compte).await;
        let corps = pointer(
            &releve
                .iter()
                .map(|l| (l.as_str(), None))
                .collect::<Vec<_>>(),
            &[(ecriture, position)],
        );
        let p = d
            .ok(
                collab,
                &format!("/rapprochement/comptes/{portefeuille_id}/pointages"),
                &corps,
                cree,
            )
            .await;
        d.id(&p);
    }
    let etat_mm = d
        .lu(
            auditeur,
            &format!("/rapprochement/comptes/{portefeuille_id}/etat?date={fin}"),
        )
        .await;
    assert_eq!(etat_mm["ecart"], "0", "{etat_mm}");
    assert_eq!(etat_mm["solde_releve"], api(solde));
    assert_eq!(etat_mm["suspens_releve"], json!([]));
    d.temoin("/prelevements/propositions", &brouillons[0]);
    isoler(&d, "12 prélèvement").await;

    // Étape 13 : alerte « état de rapprochement absent » pour novembre, échu (B3 : alerte, jamais
    // refus) ; figement des deux comptes ; l'alerte disparaît.
    let maintenant = d.horloge.maintenant();
    let constat = |d: &Demo| {
        let pool = d.b.env.application.clone();
        let (cabinet, dossier) = (d.b.c.cabinet.uuid(), d.b.c.dossier.uuid());
        async move {
            constater(
                &pool,
                &ReglagesAlertes::default(),
                cabinet,
                dossier,
                maintenant,
            )
            .await
            .unwrap()
            .expect("dossier présent")
        }
    };
    assert!(
        constat(&d)
            .await
            .presents
            .contains(&SujetNotification::EtatRapprochementAbsent)
    );
    // Le collaborateur ne fige pas ; le valideur, si.
    let r = d
        .poster_par(
            collab,
            &format!("/rapprochement/comptes/{banque_id}/etats"),
            &json!({"date": fin}).to_string(),
        )
        .await;
    assert_eq!(r.statut, StatusCode::FORBIDDEN);
    let fige = d
        .ok(
            valideur,
            &format!("/rapprochement/comptes/{banque_id}/etats"),
            &json!({"date": fin}),
            cree,
        )
        .await;
    for cle in [
        "solde_releve",
        "solde_comptable",
        "ecart",
        "suspens_releve",
        "suspens_comptable",
    ] {
        assert_eq!(fige[cle], etat[cle], "{cle}");
    }
    let piece = fige["piece"].as_str().unwrap().to_owned();
    let id_fige = d.id(&fige);
    d.ids.insert(piece.clone());
    let texte_piece = lire(
        &d.b.routeur,
        &format!("{}/pieces/{piece}/contenu", d.racine()),
        Some(auditeur),
    )
    .await;
    assert_eq!(texte_piece.statut, ok);
    let texte_piece = texte_piece.texte();
    assert!(texte_piece.starts_with("sigma-books etat-rapprochement v1\n"));
    assert_eq!(
        integrite::Empreinte::calculer(texte_piece.as_bytes()).to_string(),
        fige["empreinte"].as_str().unwrap()
    );
    let relu = EtatFige::lire(&texte_piece).unwrap();
    assert_eq!(relu.contenu().ecart, Decimal::ZERO);
    assert_eq!(relu.contenu().releves.len(), 3);
    assert_eq!(relu.contenu().suspens_releve.len(), 1);
    assert_eq!(relu.contenu().suspens_comptable.len(), 1);
    d.ok(
        valideur,
        &format!("/rapprochement/comptes/{portefeuille_id}/etats"),
        &json!({"date": fin}),
        cree,
    )
    .await;
    let apres = constat(&d).await;
    assert!(
        apres
            .absents
            .contains(&SujetNotification::EtatRapprochementAbsent),
        "{apres:?}"
    );
    d.temoin(format!("/pieces/{piece}"), &id_fige);
    d.chemins
        .push(format!("/rapprochement/comptes/{banque_id}/etats"));
    d.mutations.push((
        format!("/rapprochement/comptes/{banque_id}/etats"),
        json!({"date": fin}).to_string(),
    ));
    isoler(&d, "13 figement et alerte").await;

    // Chaque table de L3 éprouvée avec le rôle applicatif, sur les lignes du scénario (avant
    // l'anonymisation, qui efface les contacts, adresses et coordonnées bancaires).
    rls_des_tables_de_l3(&d, |t| t != "tiers_anonymisation").await;

    // Étape 14 : anonymisation en deux étapes d'un tiers archivé (administrateur, session
    // fraîche) ; le fournisseur, qui a des écritures, attend la fin de la rétention du pays.
    let anonymiser = |tiers: &str, etape: &str| {
        let d = &d;
        let chemin = format!("/tiers/{tiers}/anonymisation");
        let corps = json!({"etape": etape}).to_string();
        async move { d.poster_frais(admin, &chemin, &corps).await }
    };
    let r = anonymiser(&delta, "contact").await;
    assert_eq!(r.statut, StatusCode::CONFLICT);
    assert_eq!(r.json()["erreur"], "tiers_non_archive");
    for tiers in [&delta, &beta] {
        d.ok(
            collab,
            &format!("/tiers/{tiers}/archivage"),
            &json!({"motif": "Relation terminée"}),
            ok,
        )
        .await;
    }
    let r = anonymiser(&delta, "contact").await;
    assert_eq!(r.statut, ok, "{}", r.texte());
    assert_eq!(r.json()["etape"], "contact");
    let r = anonymiser(&delta, "complete").await;
    assert_eq!(r.statut, ok, "{}", r.texte());
    let fiche_delta = d.lu(admin, &format!("/tiers/{delta}")).await;
    assert!(!fiche_delta.to_string().contains("Delta"), "{fiche_delta}");
    let r = anonymiser(&beta, "contact").await;
    assert_eq!(r.statut, ok, "{}", r.texte());
    let r = anonymiser(&beta, "complete").await;
    assert_eq!(r.statut, StatusCode::CONFLICT, "{}", r.texte());
    assert_eq!(r.json()["erreur"], "anonymisation_delai_non_ecoule");
    // La durée est un paramètre du paquet du pays (10 ans au Sénégal, autre valeur dans le paquet
    // factice), comptée depuis la dernière écriture du fournisseur (le 27) : refusée la veille de
    // son terme, admise le jour du terme (horloge de test avancée).
    let retention = parametres_du_pays(&d.registre, pays.code, jour(27)).retention;
    let derniere: Date = sqlx::query_scalar(
        "SELECT max(e.date_comptable) FROM ecriture_validee e \
         JOIN ecriture_validee_ligne l ON l.dossier_id = e.dossier_id AND l.ecriture_id = e.id \
         WHERE e.dossier_id = $1 AND l.tiers_id = $2::uuid",
    )
    .bind(d.b.c.dossier.uuid())
    .bind(&beta)
    .fetch_one(&d.b.env.admin)
    .await
    .unwrap();
    assert_eq!(derniere, jour(27));
    let terme = Date::from_calendar_date(ANNEE + i32::from(retention), MOIS, 27).unwrap();
    let midi_du = |j: Date| j.with_hms(12, 0, 0).unwrap().assume_utc();
    d.horloge.fixer(midi_du(terme - time::Duration::days(1)));
    let r = anonymiser(&beta, "complete").await;
    assert_eq!(
        r.json()["erreur"],
        "anonymisation_delai_non_ecoule",
        "{retention} ans"
    );
    d.horloge.fixer(midi_du(terme));
    let r = anonymiser(&beta, "complete").await;
    assert_eq!(r.statut, ok, "{retention} ans : {}", r.texte());
    let fiche_beta = d.lu(admin, &format!("/tiers/{beta}")).await;
    assert!(!fiche_beta.to_string().contains("Beta"), "{fiche_beta}");
    d.mutations.push((
        format!("/tiers/{delta}/anonymisation"),
        json!({"etape": "contact"}).to_string(),
    ));
    rls_des_tables_de_l3(&d, |t| t == "tiers_anonymisation").await;
    isoler(&d, "14 anonymisation").await;

    // Étape 15 : intégrité. Aucune écriture validée touchée par le lettrage, la fusion, le
    // pointage, le figement ni l'anonymisation ; export vérifié par `sigma-verifier` ; audit chaîné
    // intègre, sans valeur personnelle ni montant.
    assert_eq!(
        instantane_valide_de(&d, &validees_avant_l3.0).await,
        validees_avant_l3
    );
    assert!(d.b.chaine_valide().await);
    let r = d.poster_frais(auditeur, "/integrite/export", "").await;
    assert_eq!(r.statut, ok, "{}", r.texte());
    let export = r.texte();
    let rapport = integrite::verifier(export.as_bytes(), &integrite::Options::default()).unwrap();
    assert!(rapport.anomalies.is_empty(), "{:?}", rapport.anomalies);
    let n_validees: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ecriture_validee WHERE dossier_id = $1")
            .bind(d.b.c.dossier.uuid())
            .fetch_one(&d.b.env.admin)
            .await
            .unwrap();
    assert_eq!(i64::try_from(rapport.nombre).unwrap(), n_validees);
    verifier_par_le_binaire(&export);
    let v = d.lu(admin, "/audit/verification").await;
    assert_eq!(v["integre"], true, "{v}");
    let entrees: Vec<String> =
        sqlx::query_scalar("SELECT contenu FROM audit_dossier WHERE dossier_id = $1 ORDER BY rang")
            .bind(d.b.c.dossier.uuid())
            .fetch_all(&d.b.env.admin)
            .await
            .unwrap();
    for ressource in [
        "tiers",
        "tiers_fusion",
        "condition_reglement",
        "lettrage",
        "compte_tresorerie",
        "releve_import",
        "pointage",
        "etat_rapprochement",
        "proposition_prelevement",
    ] {
        assert!(
            entrees
                .iter()
                .any(|e| e.contains(&format!("ressource={ressource}:"))),
            "aucune trace d'audit pour {ressource}"
        );
    }
    let libelles = [
        "Alpha",
        "Beta",
        "Delta",
        "DEMO-ID",
        "DEMO-BANQUE",
        "exemple.invalid",
        "Démonstration",
        "Ville Démo",
        "COMMISSION",
        "CARTE",
        "PAIEMENT MARCHAND",
        "NON IDENTIFIE",
        // Autres textes du relevé bancaire et du relevé du portefeuille.
        "VIREMENT RECU",
        "VIR RECU",
        "FRAIS ",
        "PRELEVEMENT CLIENT",
        "OPERATEUR COUT",
        "TRANSFERT ENVOYE",
        "TAXE TRANSFERT",
        "REMISE CHEQUES",
    ];
    // **Toutes** les entrées du dossier, brouillard compris : depuis #301 (R23), le libellé d'un
    // brouillon issu d'un relevé ou d'un prélèvement n'entre jamais dans l'audit (référence
    // `ligne_releve:<id>`) ; les brouillons saisis à la main gardent leur avant et après (spec
    // §6.1), sans nom de tiers ni texte de relevé. Aucune entrée ne porte un nom, un identifiant
    // légal, une coordonnée, un texte de relevé ni un montant seul.
    for e in &entrees {
        verifier_sans_valeur_metier(e, &libelles, &["5000000", "1200000", "470000", "75000"]);
    }

    isoler(&d, "15 intégrité et audit").await;
}

// --- Aides du scénario ---------------------------------------------------------------------------

/// Identifiant d'un compte du dossier de A (super-utilisateur, lecture seule).
async fn id_compte(d: &Demo, numero: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM compte WHERE dossier_id = $1 AND numero = $2")
        .bind(d.b.c.dossier.uuid())
        .bind(numero)
        .fetch_one(&d.b.env.admin)
        .await
        .unwrap()
}

/// Position de la ligne d'une écriture validée sur le compte `numero`.
async fn position_du_compte(d: &Demo, ecriture: Uuid, numero: &str) -> u16 {
    let p: i16 = sqlx::query_scalar(
        "SELECT position FROM ecriture_validee_ligne WHERE ecriture_id = $1 AND compte_numero = $2",
    )
    .bind(ecriture)
    .bind(numero)
    .fetch_one(&d.b.env.admin)
    .await
    .unwrap();
    u16::try_from(p).unwrap()
}

/// Empreinte de toutes les écritures validées du dossier et de leurs lignes (tous les champs), et
/// leurs identifiants.
async fn instantane_valide(d: &Demo) -> (Vec<Uuid>, String) {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM ecriture_validee WHERE dossier_id = $1 ORDER BY id")
            .bind(d.b.c.dossier.uuid())
            .fetch_all(&d.b.env.admin)
            .await
            .unwrap();
    instantane_valide_de(d, &ids).await
}

/// Même empreinte, restreinte aux écritures `ids`.
async fn instantane_valide_de(d: &Demo, ids: &[Uuid]) -> (Vec<Uuid>, String) {
    let empreinte: String = sqlx::query_scalar(
        "SELECT md5(COALESCE(string_agg(t, '|' ORDER BY t), '')) FROM ( \
           SELECT e::text AS t FROM ecriture_validee e WHERE dossier_id = $1 AND id = ANY($2) \
           UNION ALL SELECT l::text FROM ecriture_validee_ligne l \
                     WHERE dossier_id = $1 AND ecriture_id = ANY($2)) x",
    )
    .bind(d.b.c.dossier.uuid())
    .bind(ids)
    .fetch_one(&d.b.env.admin)
    .await
    .unwrap();
    (ids.to_vec(), empreinte)
}

/// Oracle indépendant : solde (débit − crédit) des lignes validées des tiers donnés (un tiers et
/// les sources de sa fusion) datées au plus tard `au`, sommé par PostgreSQL.
async fn solde_auxiliaire(d: &Demo, tiers: &[&String], au: Date) -> Decimal {
    let ids: Vec<Uuid> = tiers.iter().map(|t| t.parse().unwrap()).collect();
    let s: String = sqlx::query_scalar(
        "SELECT COALESCE(sum(CASE l.sens WHEN 'debit' THEN l.montant ELSE -l.montant END), 0)::text \
         FROM ecriture_validee_ligne l \
         JOIN ecriture_validee e ON e.dossier_id = l.dossier_id AND e.id = l.ecriture_id \
         WHERE l.dossier_id = $1 AND l.tiers_id = ANY($2) AND e.date_comptable <= $3",
    )
    .bind(d.b.c.dossier.uuid())
    .bind(&ids)
    .bind(au)
    .fetch_one(&d.b.env.admin)
    .await
    .unwrap();
    s.parse().unwrap()
}

fn tiers_de<'a>(balance: &'a Value, tiers: &str) -> &'a Value {
    balance["tiers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tiers"] == tiers)
        .unwrap_or_else(|| panic!("tiers {tiers} absent : {balance}"))
}

fn colonnes(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["debit"].as_str().unwrap().to_owned(),
                c["credit"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn somme_colonnes(colonnes: &[(String, String)]) -> Decimal {
    colonnes
        .iter()
        .map(|(d, c)| d.parse::<Decimal>().unwrap() - c.parse::<Decimal>().unwrap())
        .sum()
}

/// `sigma-verifier` (binaire du dépôt) répond « intègre » (code 0) sur l'export.
fn verifier_par_le_binaire(export: &str) {
    let chemin = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("demonstration-l3-{}.txt", Uuid::new_v4()));
    std::fs::write(&chemin, export).unwrap();
    let sortie = std::process::Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "--locked",
            "-p",
            "integrite",
            "--bin",
            "sigma-verifier",
            "--",
        ])
        .arg(&chemin)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&chemin);
    assert_eq!(
        sortie.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&sortie.stdout),
        String::from_utf8_lossy(&sortie.stderr)
    );
}

// --- RLS des tables de L3, éprouvée sur les données du scénario ------------------------------------

/// Tables de L3 qu'aucune étape du scénario ne remplit (le scénario ne les exerce pas ; leurs
/// tests propres le font) : la liste est vérifiée, une table nouvelle ne s'y glisse pas en
/// silence.
const NON_EXERCEES: &[&str] = &[
    "arrete_caisse",
    "echeance_report",
    "pointage_rupture",
    "tiers_fusion_rupture",
];

/// Pour chaque table de L3 qui porte `cabinet_id` et `dossier_id` (toutes) et des lignes du
/// scénario, avec le **rôle applicatif** :
/// - sans contexte : aucune ligne visible ;
/// - dans le contexte du dossier de B : aucune ligne de A ;
/// - dans celui de A : les lignes du scénario sont visibles (le test n'est pas vacueux) ;
/// - une copie d'une ligne de A insérée dans le contexte de B : refusée ;
/// - la même copie **recâblée** sur le dossier de B (cabinet et dossier de B) : refusée si la table
///   cite une ligne d'un dossier (clé étrangère composite : la ligne citée n'existe pas chez B).
async fn rls_des_tables_de_l3(d: &Demo, retenue: fn(&str) -> bool) {
    let (a, b) = (&d.b.c, &d.autre);
    let admin = &d.b.env.admin;
    let app = &d.b.env.application;
    let mut exercees = Vec::new();
    for table in commun::tables_l3().into_iter().filter(|t| retenue(t)) {
        assert!(a_colonne(admin, &table, "cabinet_id").await, "{table}");
        assert!(a_colonne(admin, &table, "dossier_id").await, "{table}");
        let lignes_a: Vec<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT to_jsonb(t) FROM {table} t WHERE dossier_id = $1"
        )))
        .bind(a.dossier.uuid())
        .fetch_all(admin)
        .await
        .unwrap();
        if lignes_a.is_empty() {
            assert!(
                NON_EXERCEES.contains(&table.as_str()),
                "{table} : aucune ligne du scénario"
            );
            continue;
        }
        exercees.push(table.clone());
        let compter = format!("SELECT count(*) FROM {table}");
        // Sans contexte.
        let mut c = app.acquire().await.unwrap();
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(compter.clone()))
            .fetch_one(&mut *c)
            .await
            .unwrap();
        assert_eq!(n, 0, "{table} : visible sans contexte");
        drop(c);
        // Dans le contexte de A : visible.
        let mut tx = ouvrir_transaction(
            app,
            ContexteTenant::dossier(a.cabinet, a.dossier, a.administrateur),
        )
        .await
        .unwrap();
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(compter.clone()))
            .fetch_one(tx.connexion())
            .await
            .unwrap();
        assert_eq!(
            n,
            i64::try_from(lignes_a.len()).unwrap(),
            "{table} : lignes de A"
        );
        drop(tx);
        // Dans le contexte de B : rien de A ; insertions croisées refusées.
        let echappe = |v: &Value, cle: &str, valeur: Uuid| {
            let mut v = v.clone();
            v[cle] = json!(valeur.to_string());
            v
        };
        let copie = lignes_a[0].clone();
        let recablee = echappe(
            &echappe(&copie, "cabinet_id", b.cabinet.uuid()),
            "dossier_id",
            b.dossier.uuid(),
        );
        // La copie recâblée cite-t-elle une ligne d'une autre table d'un dossier (clé étrangère
        // dont les colonnes propres sont renseignées) ? Les clés vers la table elle-même (chaîne
        // des versions) et les colonnes facultatives vides ne citent rien.
        let cite_un_dossier = cles_vers_un_dossier(admin, &table)
            .await
            .iter()
            .any(|colonnes| {
                colonnes
                    .iter()
                    .filter(|c| *c != "cabinet_id" && *c != "dossier_id")
                    .all(|c| !copie[c.as_str()].is_null())
            });
        // Colonnes insérables (les colonnes générées sont calculées par PostgreSQL), noms lus dans
        // le catalogue.
        let colonnes: Vec<String> = sqlx::query_scalar(
            "SELECT attname::text FROM pg_attribute WHERE attrelid = $1::regclass \
             AND attnum > 0 AND NOT attisdropped AND attgenerated = '' ORDER BY attnum",
        )
        .bind(&table)
        .fetch_all(admin)
        .await
        .unwrap();
        let colonnes = colonnes.join(", ");
        for (variante, ligne, attendu) in [
            ("copie de A", copie, true),
            ("recâblée sur B", recablee, cite_un_dossier),
        ] {
            let mut tx = ouvrir_transaction(
                app,
                ContexteTenant::dossier(b.cabinet, b.dossier, b.administrateur),
            )
            .await
            .unwrap();
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "{compter} WHERE dossier_id = $1"
            )))
            .bind(a.dossier.uuid())
            .fetch_one(tx.connexion())
            .await
            .unwrap();
            assert_eq!(n, 0, "{table} : A visible depuis B");
            let resultat = sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {table} ({colonnes}) SELECT {colonnes} \
                 FROM jsonb_populate_record(NULL::{table}, $1)"
            )))
            .bind(&ligne)
            .execute(tx.connexion())
            .await;
            if attendu {
                let erreur = resultat.expect_err(&format!("{table} : {variante} acceptée"));
                let code = code_sql(&erreur).unwrap_or_default();
                // 42501 : politique de RLS (`WITH CHECK`) ; 23503 : clé étrangère composite ;
                // 23514 ou P0001 : seconde barrière d'un déclencheur ordinaire, sous RLS, qui ne
                // voit pas les lignes citées (refus avant même la politique).
                assert!(
                    ["42501", "23503", "23514", "P0001"].contains(&code.as_str()),
                    "{table} : {variante} refusée pour une autre cause : {erreur}"
                );
            }
            drop(tx);
        }
    }
    // La liste des tables non exercées reste exacte : aucune ne l'est en réalité.
    assert!(
        exercees.iter().all(|t| !NON_EXERCEES.contains(&t.as_str())),
        "{exercees:?}"
    );
}

/// Colonnes des clés étrangères de la table vers une **autre** table qui porte `dossier_id` (une
/// ligne d'un dossier). Toute clé vers une table d'un dossier, la table elle-même comprise, doit
/// inclure `dossier_id` (clé composite), sinon le test échoue.
async fn cles_vers_un_dossier(admin: &sqlx::PgPool, table: &str) -> Vec<Vec<String>> {
    let cles: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT r.relname::text, array_agg(a.attname::text ORDER BY a.attname) \
         FROM pg_constraint k \
         JOIN pg_class t ON t.oid = k.conrelid \
         JOIN pg_class r ON r.oid = k.confrelid \
         JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = ANY(k.conkey) \
         WHERE k.contype = 'f' AND t.relname = $1 AND r.relname NOT IN ('dossier', 'cabinet') \
           AND EXISTS (SELECT 1 FROM information_schema.columns c \
                       WHERE c.table_schema = 'public' AND c.table_name = r.relname \
                         AND c.column_name = 'dossier_id') \
         GROUP BY k.oid, r.relname",
    )
    .bind(table)
    .fetch_all(admin)
    .await
    .unwrap();
    for (cible, colonnes) in &cles {
        assert!(
            colonnes.iter().any(|c| c == "dossier_id"),
            "{table} → {cible} : clé étrangère sans dossier_id ({colonnes:?})"
        );
    }
    cles.into_iter()
        .filter(|(cible, _)| cible != table)
        .map(|(_, colonnes)| colonnes)
        .collect()
}
