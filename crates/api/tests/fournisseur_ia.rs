//! Garde de l'appel au modèle (L4, PR 7 ; ADR 0036 point 2, ADR 0039 point 4) : interrupteur du
//! dossier désactivé par défaut, politique de localisation, plafonds obligatoires, réservation
//! avant l'appel et résultat après, ajout seul, isolation par cabinet et dossier. Fournisseur
//! fictif : **aucun appel réseau**.
//!
//! Le service travaille sous le rôle `sigma_ia` (`SET ROLE` depuis le super-utilisateur de test).
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use api::base::appel_ia::{ParametreIaDossier, ecrire_parametre, lire_parametre};
use api::base::{ContexteTenant, ouvrir_transaction};
use api::ia::config::ConfigurationIa;
use api::ia::declarations::Declarations;
use api::ia::service::{DemandeAppel, RefusIa, ServiceIa, Voie};
use api::serveur::session::{Horloge, HorlogeSysteme};
use commun::{ROLE_IA, code_sql, creer_cabinet, env, pool_sous_role};
use fiscal::{ProtectionDonnees, RegistreProtection};
use ia::{
    BornesRequete, Delimiteur, ErreurFournisseur, Etape, FournisseurFictif, FournisseurModele,
    Frontiere, ImagePng, MotifRefus, NomLogique, Plafond, Plafonds, PlafondsMois, PlafondsPiece,
    Programme, RefusPlafond, ReponseBrute, RequeteModele,
};
use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

/// Variantes d'un banc : pays du dossier, engagement de rétention, région étrangère autorisée et
/// attestée, registre des données de protection.
#[derive(Clone, Copy)]
struct Options {
    pays: &'static str,
    aucune_retention: bool,
    etranger_autorise: bool,
    attestee: bool,
    registre: Registre,
}

#[derive(Clone, Copy)]
enum Registre {
    /// Données embarquées (paquet SN : stockage des factures sur le territoire).
    Officiel,
    /// Pays factice ZZ, mêmes exigences que SN (valeurs inventées).
    ZzFactice,
    /// Aucune donnée pour le pays : aucune exigence de territoire.
    Vide,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            pays: "SN",
            aucune_retention: true,
            etranger_autorise: false,
            attestee: false,
            registre: Registre::Officiel,
        }
    }
}

const ZZ_PROTECTION: &str = r#"
pays = "ZZ"
version = "2026.1"
date_effet = "2000-01-01"
source = "document factice"

[[document]]
id = "loi-zz"
titre = "Loi factice de ZZ"
pages_min = 1
pages_max = 10

[autorite]
texte = "Autorité factice de ZZ."
reference = "art. 1"
page = 1

[loi]
texte = "Loi factice sur les données de ZZ."
reference = "intitulé"
page = 1

[formalites_transfert]
texte = "Formalités factices : déclaration préalable."
reference = "art. 7"
page = 3

[stockage_factures]
territoire_obligatoire = true
reference = "art. 9"
page = 4
"#;

fn registre(r: Registre) -> RegistreProtection {
    match r {
        Registre::Officiel => RegistreProtection::officiel().unwrap(),
        Registre::ZzFactice => RegistreProtection::depuis_versions(vec![
            ProtectionDonnees::depuis_texte(ZZ_PROTECTION).unwrap(),
        ])
        .unwrap(),
        Registre::Vide => RegistreProtection::depuis_versions(Vec::new()).unwrap(),
    }
}

fn fichier(o: &Options) -> String {
    let toutes = r#"["classification", "extraction", "imputation"]"#;
    let mut t = format!(
        r#"
[[fournisseur]]
nom = "modele_ouvert"
protocole = "chat_completions"
modele = "modele_ouvert_v1"
modele_distant = "identifiant"
authentification = "porteur"
etapes = {toutes}
classes = ["images_piece", "champs_extraits", "contexte_imputation"]
[fournisseur.engagements]
aucune_retention = {}
aucun_entrainement = true
reference_contrat = "contrat-essai"
[fournisseur.tarif]
entree_par_million = "1.50"
sortie_par_million = "6.00"
jetons_par_page_max = 1600
[[fournisseur.region]]
nom = "interne"
pays = "{}"
mode = "instance"
hote = "modele.interne.example"
chemin = "/v1/chat"
[[fournisseur.region]]
nom = "etranger"
pays = "ZY"
mode = "tiers"
hote = "api.fournisseur.example"
chemin = "/v1/chat"
[[autorisation]]
pays_dossier = "{}"
fournisseur = "modele_ouvert"
region = "interne"
etapes = {toutes}
"#,
        o.aucune_retention, o.pays, o.pays
    );
    if o.etranger_autorise {
        write!(t,
            "[[autorisation]]\npays_dossier = \"{}\"\nfournisseur = \"modele_ouvert\"\nregion = \"etranger\"\netapes = {toutes}\n",
            o.pays
        )
        .unwrap();
    }
    if o.attestee {
        write!(t,
            "[[attestation]]\npays_dossier = \"{}\"\nfournisseur = \"modele_ouvert\"\nregion = \"etranger\"\nreference = \"recepisse-essai\"\ndate = \"2026-01-15\"\ndeclarant = \"Exploitant d'essai\"\n",
            o.pays
        )
        .unwrap();
    }
    t
}

fn nom(t: &str) -> NomLogique {
    NomLogique::new(t).unwrap()
}

fn plafonds_larges() -> Plafonds {
    Plafonds {
        piece: PlafondsPiece {
            pages_max: 4,
            appels_max: 3,
            cout_max: Decimal::ONE,
        },
        cabinet: PlafondsMois {
            cout_max: Decimal::from(100),
            pieces_max: 100,
        },
        dossier: PlafondsMois {
            cout_max: Decimal::from(10),
            pieces_max: 10,
        },
    }
}

fn config(plafonds: Option<Plafonds>, o: &Options) -> Arc<ConfigurationIa> {
    let d = Declarations::depuis_texte(&fichier(o)).unwrap();
    let mut politique = d.politique;
    politique.activee = true;
    Arc::new(ConfigurationIa {
        politique,
        fournisseurs: d
            .fournisseurs
            .into_iter()
            .map(|(n, technique)| {
                (
                    n,
                    api::ia::config::FournisseurConfigure {
                        technique,
                        cle: None,
                    },
                )
            })
            .collect(),
        attestations: d.attestations,
        plafonds,
        devise: "ZZD".to_owned(),
        fuseau: "Etc/UTC".to_owned(),
        jetons_sortie_max: 2_000,
        delai: Duration::from_secs(30),
        reponse_max: 65_536,
        tentatives_max: 2,
        attente_reprise: Duration::ZERO,
    })
}

/// Fournisseur fictif partagé : le test garde un lien pour compter les appels reçus.
struct Partage(Arc<FournisseurFictif>);

impl FournisseurModele for Partage {
    fn appeler(
        &self,
        requete: &RequeteModele,
    ) -> impl std::future::Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send {
        self.0.appeler(requete)
    }
}

struct Banc {
    env: commun::Env,
    cabinet: commun::CabinetTest,
    piece: Uuid,
    fictif: Arc<FournisseurFictif>,
    service: ServiceIa<Partage>,
    contexte: ContexteTenant,
}

fn reponse(entrants: u32, sortants: u32) -> Programme {
    Programme::Reponse {
        octets: b"{}".to_vec(),
        jetons_entrants: entrants,
        jetons_sortants: sortants,
    }
}

async fn banc(plafonds: Option<Plafonds>, fictif: FournisseurFictif, actif: bool) -> Banc {
    banc_avec(plafonds, fictif, actif, Options::default()).await
}

async fn banc_avec(
    plafonds: Option<Plafonds>,
    fictif: FournisseurFictif,
    actif: bool,
    options: Options,
) -> Banc {
    let env = env().await;
    let cabinet = creer_cabinet(&env.admin, "Cabinet fournisseur IA").await;
    // Le pays d'un dossier ne change plus dès qu'une pièce existe : avant le dépôt.
    // (le déclencheur exige le dossier en contexte pour changer le pays)
    let mut tx = env.admin.begin().await.unwrap();
    sqlx::query("SELECT set_config('sigma.dossier', $1, true)")
        .bind(cabinet.dossier.uuid().to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE dossier SET pays = $3 WHERE cabinet_id = $1 AND id = $2")
        .bind(cabinet.cabinet.uuid())
        .bind(cabinet.dossier.uuid())
        .bind(options.pays)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let piece = commun::pieces::doter(
        &env.admin,
        cabinet.cabinet,
        cabinet.dossier,
        cabinet.administrateur,
    )
    .await;
    let contexte =
        ContexteTenant::dossier(cabinet.cabinet, cabinet.dossier, cabinet.administrateur);
    if actif {
        activer(&env.application, contexte, true).await;
    }
    let config = config(plafonds, &options);
    let fictif = Arc::new(fictif);
    let mut voies = BTreeMap::new();
    for region in ["interne", "etranger"] {
        let f = &config.fournisseurs[&nom("modele_ouvert")];
        voies.insert(
            (nom("modele_ouvert"), nom(region)),
            Voie {
                fournisseur: Partage(Arc::clone(&fictif)),
                modele: f.technique.modele.clone(),
                tarif: f.technique.tarif,
            },
        );
    }
    let service = ServiceIa::new(
        config,
        pool_sous_role(ROLE_IA).await,
        Arc::new(registre(options.registre)),
        Arc::new(HorlogeSysteme) as Arc<dyn Horloge>,
        voies,
    );
    Banc {
        env,
        cabinet,
        piece,
        fictif,
        service,
        contexte,
    }
}

async fn activer(pool: &PgPool, contexte: ContexteTenant, actif: bool) {
    let mut tx = ouvrir_transaction(pool, contexte).await.unwrap();
    ecrire_parametre(
        &mut tx,
        &ParametreIaDossier {
            ia_active: actif,
            ..ParametreIaDossier::default()
        },
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
}

fn requete() -> RequeteModele {
    let mut octets = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    octets.push(7);
    RequeteModele::classification(
        vec![ImagePng::new(octets).unwrap()],
        &Delimiteur::new(Frontiere::new("Zx81Qw93LmPo02TyUi45AsDf67GhJk10").unwrap()),
        BornesRequete {
            jetons_sortie_max: 2_000,
            delai_max: Duration::from_secs(30),
            octets_reponse_max: 65_536,
            pages_max: 4,
        },
    )
    .unwrap()
}

impl Banc {
    async fn appeler(&self, region: &str, piece: Uuid) -> Result<ReponseBrute, RefusIa> {
        let r = requete();
        let f = nom("modele_ouvert");
        let region = nom(region);
        self.service
            .appeler(&DemandeAppel {
                contexte: self.contexte,
                piece,
                tentative: 1,
                fournisseur: &f,
                region: &region,
                requete: &r,
            })
            .await
    }

    async fn lignes(&self) -> Vec<(String, Option<String>, String)> {
        sqlx::query_as(
            "SELECT genre, issue, cout::text FROM appel_ia WHERE cabinet_id = $1 \
             ORDER BY cree_le, genre DESC",
        )
        .bind(self.cabinet.cabinet.uuid())
        .fetch_all(&self.env.admin)
        .await
        .unwrap()
    }

    async fn cumul_cabinet(&self) -> (Decimal, i32) {
        let (c, p): (String, i32) = sqlx::query_as(
            "SELECT cout::text, pieces FROM consommation_ia_cabinet WHERE cabinet_id = $1",
        )
        .bind(self.cabinet.cabinet.uuid())
        .fetch_one(&self.env.admin)
        .await
        .unwrap();
        (c.parse().unwrap(), p)
    }

    async fn nouvelle_piece(&self) -> Uuid {
        commun::pieces::doter(
            &self.env.admin,
            self.cabinet.cabinet,
            self.cabinet.dossier,
            self.cabinet.administrateur,
        )
        .await
    }
}

#[tokio::test]
async fn l_ia_est_desactivee_par_defaut_et_rien_n_est_envoye() {
    // Aucune ligne `parametre_ia_dossier` : désactivé.
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(10, 10)),
        false,
    )
    .await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(r, RefusIa::Politique(MotifRefus::IaDesactivee));
    assert_eq!(r.code(), "ia_desactivee");
    assert_eq!(r.code_manuel(), "ia_desactivee");
    assert_eq!(b.fictif.nombre_appels(), 0);
    assert_eq!(b.lignes().await.len(), 0);

    // Désactivé explicitement : de même.
    activer(&b.env.application, b.contexte, false).await;
    assert!(b.appeler("interne", b.piece).await.is_err());
    assert_eq!(b.fictif.nombre_appels(), 0);
}

#[tokio::test]
async fn un_appel_nominal_reserve_puis_solde_au_cout_reel() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1_000, 500)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    assert_eq!(b.fictif.nombre_appels(), 1);
    let lignes = b.lignes().await;
    assert_eq!(lignes.len(), 2);
    assert_eq!(lignes[0].0, "reservation");
    assert_eq!(lignes[1].0, "resultat");
    assert_eq!(lignes[1].1.as_deref(), Some("ok"));
    // 1000 jetons × 1,50 / 1e6 + 500 × 6,00 / 1e6 = 0,0045.
    let reel: Decimal = lignes[1].2.parse().unwrap();
    assert_eq!(reel, "0.0045".parse::<Decimal>().unwrap());
    let reserve: Decimal = lignes[0].2.parse().unwrap();
    assert!(reserve >= reel, "le coût réservé majore le coût réel");
    // Le cumul du cabinet porte le coût réel et une pièce.
    assert_eq!(b.cumul_cabinet().await, (reel, 1));
    // La requête envoyée est celle de l'étape, sans outil ni nom de fichier (ADR 0038).
    let recue = b.fictif.requetes_recues();
    assert_eq!(recue.len(), 1);
    assert_eq!(recue[0].etape(), Etape::Classification);
    assert!(!recue[0].texte().contains("piece.pdf"));
}

#[tokio::test]
async fn sans_plafond_configure_aucun_appel_n_a_lieu() {
    let b = banc(None, FournisseurFictif::new().avec(reponse(1, 1)), true).await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(r, RefusIa::Plafond(RefusPlafond::NonConfigure));
    assert_eq!(r.code(), "plafond_non_configure");
    assert_eq!(b.fictif.nombre_appels(), 0);
    assert_eq!(b.lignes().await.len(), 0);
}

#[tokio::test]
async fn une_region_non_autorisee_pour_le_pays_est_refusee() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1, 1)),
        true,
    )
    .await;
    // « etranger » est déclarée mais aucune autorisation n'existe pour le pays SN.
    let r = b.appeler("etranger", b.piece).await.unwrap_err();
    assert_eq!(r, RefusIa::Politique(MotifRefus::LocalisationRefusee));
    assert_eq!(b.fictif.nombre_appels(), 0);
    // Une voie inconnue est refusée de la même façon.
    let r = b.appeler("inconnue", b.piece).await.unwrap_err();
    assert_eq!(r.code(), "localisation_refusee");
    assert_eq!(b.lignes().await.len(), 0);
}

#[tokio::test]
async fn la_restriction_du_dossier_ne_peut_que_resserrer() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1, 1)),
        true,
    )
    .await;
    let mut tx = ouvrir_transaction(&b.env.application, b.contexte)
        .await
        .unwrap();
    ecrire_parametre(
        &mut tx,
        &ParametreIaDossier {
            ia_active: true,
            etapes: Some(vec!["extraction".to_owned()]),
            ..ParametreIaDossier::default()
        },
        time::OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.confirmer().await.unwrap();
    // La classification n'est plus permise par le dossier.
    assert!(b.appeler("interne", b.piece).await.is_err());
    assert_eq!(b.fictif.nombre_appels(), 0);
    // Valeurs hors format refusées par la base.
    let mut tx = ouvrir_transaction(&b.env.application, b.contexte)
        .await
        .unwrap();
    let e = ecrire_parametre(
        &mut tx,
        &ParametreIaDossier {
            ia_active: true,
            fournisseurs: Some(vec!["Pas Valide".to_owned()]),
            ..ParametreIaDossier::default()
        },
        time::OffsetDateTime::now_utc(),
    )
    .await;
    assert!(e.is_err());
}

#[tokio::test]
async fn les_plafonds_par_piece_s_appliquent_avant_l_appel() {
    let mut p = plafonds_larges();
    p.piece.appels_max = 2;
    let b = banc(
        Some(p),
        FournisseurFictif::new()
            .avec(reponse(1, 1))
            .avec(reponse(1, 1))
            .avec(reponse(1, 1)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    b.appeler("interne", b.piece).await.unwrap();
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(
        r,
        RefusIa::Plafond(RefusPlafond::Depasse(Plafond::AppelsPiece))
    );
    assert_eq!(b.fictif.nombre_appels(), 2);
    // Le refus n'a laissé aucune ligne ni aucun cumul.
    assert_eq!(b.lignes().await.len(), 4);
    assert_eq!(
        b.cumul_cabinet().await.1,
        1,
        "la même pièce ne compte qu'une fois"
    );
}

#[tokio::test]
async fn les_plafonds_de_pieces_du_mois_comptent_les_pieces_distinctes() {
    let mut p = plafonds_larges();
    p.dossier.pieces_max = 1;
    let b = banc(
        Some(p),
        FournisseurFictif::new()
            .avec(reponse(1, 1))
            .avec(reponse(1, 1)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    // Une seconde pièce dépasse le plafond du dossier ; la première y reste admise.
    let autre = b.nouvelle_piece().await;
    let r = b.appeler("interne", autre).await.unwrap_err();
    assert_eq!(
        r,
        RefusIa::Plafond(RefusPlafond::Depasse(Plafond::PiecesMoisDossier))
    );
    b.appeler("interne", b.piece).await.unwrap();
    assert_eq!(b.fictif.nombre_appels(), 2);
}

#[tokio::test]
async fn le_plafond_de_cout_du_cabinet_tient_sous_concurrence() {
    // Le coût maximal estimé d'un appel (1 page) est de l'ordre de 0,0145 : un plafond de 0,02 n'en
    // admet qu'un. Dix appels simultanés sur dix pièces (coût réel 0,0105 chacun) : exactement un passe.
    let mut p = plafonds_larges();
    p.cabinet.cout_max = "0.02".parse().unwrap();
    let mut fictif = FournisseurFictif::new();
    for _ in 0..10 {
        fictif = fictif.avec(reponse(1_000, 1_500));
    }
    let b = Arc::new(banc(Some(p), fictif, true).await);
    let mut pieces = Vec::new();
    for _ in 0..10 {
        pieces.push(b.nouvelle_piece().await);
    }
    let mut taches = Vec::new();
    for piece in pieces {
        let b = Arc::clone(&b);
        taches.push(tokio::spawn(async move {
            b.appeler("interne", piece).await.is_ok()
        }));
    }
    let mut reussis = 0;
    for t in taches {
        if t.await.unwrap() {
            reussis += 1;
        }
    }
    assert_eq!(reussis, 1);
    assert_eq!(b.fictif.nombre_appels(), 1);
    let (cout, pieces) = b.cumul_cabinet().await;
    assert_eq!(pieces, 1);
    assert!(cout <= "0.02".parse::<Decimal>().unwrap());
}

#[tokio::test]
async fn seule_une_erreur_de_transport_est_rejouee_de_facon_bornee() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new()
            .avec(Programme::Erreur(ErreurFournisseur::Transport))
            .avec(reponse(100, 100)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    assert_eq!(b.fictif.nombre_appels(), 2);
    let lignes = b.lignes().await;
    assert_eq!(
        lignes.len(),
        4,
        "chaque essai a sa réservation et son résultat"
    );
    // L'essai en échec garde le coût RÉSERVÉ (le fournisseur a pu facturer), pas zéro.
    let echec = lignes
        .iter()
        .find(|l| l.1.as_deref() == Some("transport"))
        .expect("résultat en échec");
    assert_ne!(echec.2, "0.00000000");
    assert_eq!(echec.2, lignes[0].2, "même coût que sa réservation");
    // Tentatives épuisées : deux essais au plus (réglage), puis l'échec est rendu.
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new()
            .avec(Programme::Erreur(ErreurFournisseur::Transport))
            .avec(Programme::Erreur(ErreurFournisseur::Transport))
            .avec(reponse(1, 1)),
        true,
    )
    .await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(r, RefusIa::Fournisseur(ErreurFournisseur::Transport));
    assert_eq!(b.fictif.nombre_appels(), 2);
    // Un refus du fournisseur n'est jamais rejoué ; il garde le coût réservé (réponse reçue, donc
    // peut-être facturée).
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new()
            .avec(Programme::Erreur(ErreurFournisseur::Refus))
            .avec(reponse(1, 1)),
        true,
    )
    .await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(r, RefusIa::Fournisseur(ErreurFournisseur::Refus));
    assert_eq!(b.fictif.nombre_appels(), 1);
    assert_eq!(r.code_manuel(), "indisponible");
    assert!(b.cumul_cabinet().await.0 > Decimal::ZERO);
}

#[tokio::test]
async fn un_delai_depasse_garde_le_cout_reserve() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new()
            .avec(Programme::Erreur(ErreurFournisseur::Delai))
            .avec(Programme::Erreur(ErreurFournisseur::Delai)),
        true,
    )
    .await;
    assert!(b.appeler("interne", b.piece).await.is_err());
    let lignes = b.lignes().await;
    // Deux essais ; le résultat de chacun garde le coût de sa réservation.
    assert_eq!(lignes.len(), 4);
    assert_eq!(lignes[0].2, lignes[1].2);
    assert_ne!(lignes[0].2, "0.00000000");
    assert!(b.cumul_cabinet().await.0 > Decimal::ZERO);
}

#[tokio::test]
async fn la_desactivation_arrete_aussi_les_essais_suivants() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1, 1)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    activer(&b.env.application, b.contexte, false).await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(r.code(), "ia_desactivee");
    assert_eq!(b.fictif.nombre_appels(), 1);
}

// --- Base : ajout seul, trigger, isolation, droits ---------------------------------------------

async fn une_reservation(b: &Banc) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO appel_ia (cabinet_id, dossier_id, id, piece_id, tentative, etape, genre, \
                               fournisseur, modele, mois, cout, devise, cree_le) \
         VALUES ($1, $2, $3, $4, 1, 'classification', 'reservation', 'modele_ouvert', \
                 'modele_ouvert_v1', date '2026-01-01', 0.01, 'ZZD', now())",
    )
    .bind(b.cabinet.cabinet.uuid())
    .bind(b.cabinet.dossier.uuid())
    .bind(id)
    .bind(b.piece)
    .execute(&b.env.admin)
    .await
    .unwrap();
    id
}

async fn resultat(
    pool: &PgPool,
    b: &Banc,
    reservation: Uuid,
    etape: &str,
    modele: &str,
) -> Result<(), sqlx::Error> {
    let mut tx = ouvrir_transaction(pool, b.contexte).await.unwrap();
    let r = sqlx::query(
        "INSERT INTO appel_ia (cabinet_id, dossier_id, id, piece_id, tentative, etape, genre, \
                               reservation_id, fournisseur, modele, mois, cout, devise, \
                               jetons_entrants, jetons_sortants, duree_ms, issue, cree_le) \
         VALUES ($1, $2, gen_random_uuid(), $3, 1, $4, 'resultat', $5, 'modele_ouvert', $6, \
                 date '2026-01-01', 0.001, 'ZZD', 1, 1, 1, 'ok', now())",
    )
    .bind(b.cabinet.cabinet.uuid())
    .bind(b.cabinet.dossier.uuid())
    .bind(b.piece)
    .bind(etape)
    .bind(reservation)
    .bind(modele)
    .execute(tx.connexion())
    .await;
    let _ = tx.annuler().await;
    r.map(|_| ())
}

#[tokio::test]
async fn le_journal_des_appels_est_en_ajout_seul_et_le_resultat_doit_solder_sa_reservation() {
    let b = banc(Some(plafonds_larges()), FournisseurFictif::new(), true).await;
    let id = une_reservation(&b).await;
    // Un résultat qui ne correspond pas à sa réservation est refusé (déclencheur).
    assert!(
        resultat(&b.env.application, &b, id, "extraction", "modele_ouvert_v1")
            .await
            .is_err()
    );
    assert!(
        resultat(&b.env.application, &b, id, "classification", "autre_modele")
            .await
            .is_err()
    );
    assert!(
        resultat(
            &b.env.application,
            &b,
            id,
            "classification",
            "modele_ouvert_v1"
        )
        .await
        .is_ok()
    );
    // Un résultat qui désigne un résultat, ou une réservation inexistante, est refusé.
    assert!(
        resultat(
            &b.env.application,
            &b,
            Uuid::new_v4(),
            "classification",
            "modele_ouvert_v1"
        )
        .await
        .is_err()
    );
    // Ni UPDATE ni DELETE, pour aucun rôle applicatif ni pour `sigma_ia`.
    let ia = pool_sous_role(ROLE_IA).await;
    for pool in [&b.env.application, &ia] {
        for sql in [
            "UPDATE appel_ia SET cout = 0",
            "DELETE FROM appel_ia",
            "TRUNCATE appel_ia",
        ] {
            let mut tx = ouvrir_transaction(pool, b.contexte).await.unwrap();
            let e = sqlx::query(sql).execute(tx.connexion()).await.unwrap_err();
            assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
            let _ = tx.annuler().await;
        }
    }
}

#[tokio::test]
async fn les_tables_ia_sont_isolees_par_cabinet_et_par_dossier() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1, 1)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    let autre = creer_cabinet(&b.env.admin, "Autre cabinet IA").await;
    let ia = pool_sous_role(ROLE_IA).await;
    for pool in [&b.env.application, &ia] {
        // Autre cabinet : rien de visible.
        let c = ContexteTenant::dossier(autre.cabinet, autre.dossier, autre.administrateur);
        let mut tx = ouvrir_transaction(pool, c).await.unwrap();
        for table in [
            "appel_ia",
            "parametre_ia_dossier",
            "consommation_ia_cabinet",
        ] {
            let n: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                    .fetch_one(tx.connexion())
                    .await
                    .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        // Un appel qui désigne un autre cabinet est refusé par la RLS.
        let e = sqlx::query(
            "INSERT INTO consommation_ia_cabinet (cabinet_id, mois) VALUES ($1, date '2026-01-01')",
        )
        .bind(b.cabinet.cabinet.uuid())
        .execute(tx.connexion())
        .await
        .unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"));
        let _ = tx.annuler().await;
        // Autre dossier du même cabinet : rien non plus des appels et du réglage.
        let c = ContexteTenant::dossier(
            b.cabinet.cabinet,
            b.cabinet.autre_dossier,
            b.cabinet.administrateur,
        );
        let mut tx = ouvrir_transaction(pool, c).await.unwrap();
        for table in ["appel_ia", "parametre_ia_dossier"] {
            let n: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                    .fetch_one(tx.connexion())
                    .await
                    .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        let _ = tx.annuler().await;
    }
}

#[tokio::test]
async fn sigma_ia_lit_le_reglage_sans_pouvoir_le_modifier() {
    let b = banc(Some(plafonds_larges()), FournisseurFictif::new(), true).await;
    let ia = pool_sous_role(ROLE_IA).await;
    let mut tx = ouvrir_transaction(&ia, b.contexte).await.unwrap();
    let p = lire_parametre(&mut tx).await.unwrap().unwrap();
    assert!(p.ia_active);
    for sql in [
        "UPDATE parametre_ia_dossier SET ia_active = true",
        "INSERT INTO parametre_ia_dossier (cabinet_id, dossier_id) \
         SELECT cabinet_id, dossier_id FROM parametre_ia_dossier",
        "DELETE FROM parametre_ia_dossier",
    ] {
        let mut t = ouvrir_transaction(&ia, b.contexte).await.unwrap();
        let e = sqlx::query(sql).execute(t.connexion()).await.unwrap_err();
        assert_eq!(code_sql(&e).as_deref(), Some("42501"), "{sql}");
        let _ = t.annuler().await;
    }
    let _ = tx.annuler().await;
    // Le rôle applicatif ne supprime pas non plus le réglage ; il ne modifie que ses colonnes.
    let mut t = ouvrir_transaction(&b.env.application, b.contexte)
        .await
        .unwrap();
    let e = sqlx::query("DELETE FROM parametre_ia_dossier")
        .execute(t.connexion())
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
    let _ = t.annuler().await;
}

#[tokio::test]
async fn sigma_ia_ne_corrige_du_cumul_que_cout_et_pieces() {
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(reponse(1, 1)),
        true,
    )
    .await;
    b.appeler("interne", b.piece).await.unwrap();
    let ia = pool_sous_role(ROLE_IA).await;
    for (sql, ok) in [
        ("UPDATE consommation_ia_cabinet SET cout = cout + 1", true),
        (
            "UPDATE consommation_ia_cabinet SET mois = date '2030-01-01'",
            false,
        ),
        (
            "UPDATE consommation_ia_cabinet SET cabinet_id = gen_random_uuid()",
            false,
        ),
        ("DELETE FROM consommation_ia_cabinet", false),
    ] {
        let mut t = ouvrir_transaction(&ia, b.contexte).await.unwrap();
        let r = sqlx::query(sql).execute(t.connexion()).await;
        assert_eq!(r.is_ok(), ok, "{sql}");
        let _ = t.annuler().await;
    }
}

#[tokio::test]
async fn une_destination_refusee_ne_coute_rien() {
    // Hôte, adresse ou redirection refusés : aucun contenu traité, coût nul (la réservation est
    // quand même soldée).
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new().avec(Programme::Erreur(ErreurFournisseur::DestinationRefusee)),
        true,
    )
    .await;
    let r = b.appeler("interne", b.piece).await.unwrap_err();
    assert_eq!(
        r,
        RefusIa::Fournisseur(ErreurFournisseur::DestinationRefusee)
    );
    assert_eq!(b.fictif.nombre_appels(), 1, "jamais rejouée");
    let lignes = b.lignes().await;
    assert_eq!(lignes.len(), 2);
    assert_eq!(lignes[1].1.as_deref(), Some("destination_refusee"));
    assert_eq!(lignes[1].2, "0.00000000");
    assert_eq!(b.cumul_cabinet().await.0, Decimal::ZERO);
}

#[tokio::test]
async fn un_usage_annonce_hors_borne_est_plafonne_au_cout_reserve_et_refuse() {
    // Plus de jetons sortants que la borne de la requête (2 000), puis un nombre absurde de jetons
    // entrants : coût retenu = coût réservé, issue explicite, réponse refusée, aucun débordement.
    for (entrants, sortants) in [(10, 2_001), (4_000_000_000, 10), (u32::MAX, u32::MAX)] {
        let b = banc(
            Some(plafonds_larges()),
            FournisseurFictif::new().avec(reponse(entrants, sortants)),
            true,
        )
        .await;
        let r = b.appeler("interne", b.piece).await.unwrap_err();
        assert_eq!(
            r,
            RefusIa::Interne("usage_hors_borne"),
            "{entrants} {sortants}"
        );
        assert_eq!(b.fictif.nombre_appels(), 1, "jamais rejouée");
        let lignes = b.lignes().await;
        assert_eq!(lignes.len(), 2, "réservation soldée");
        assert_eq!(lignes[1].1.as_deref(), Some("usage_hors_borne"));
        assert_eq!(lignes[1].2, lignes[0].2, "plafonné au coût réservé");
        let (cumul, _) = b.cumul_cabinet().await;
        assert_eq!(cumul, lignes[0].2.parse::<Decimal>().unwrap());
        // Le cabinet n'est pas bloqué : un appel normal passe ensuite.
    }
    let b = banc(
        Some(plafonds_larges()),
        FournisseurFictif::new()
            .avec(reponse(10, 2_001))
            .avec(reponse(10, 10)),
        true,
    )
    .await;
    assert!(b.appeler("interne", b.piece).await.is_err());
    b.appeler("interne", b.piece).await.unwrap();
}

/// Fournisseur qui ne répond jamais (l'appelant est abandonné pendant l'appel).
struct Muet;

impl FournisseurModele for Muet {
    fn appeler(
        &self,
        _requete: &RequeteModele,
    ) -> impl std::future::Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send {
        std::future::pending()
    }
}

#[tokio::test]
async fn une_reservation_est_soldee_meme_si_l_appelant_est_abandonne() {
    let b = banc(Some(plafonds_larges()), FournisseurFictif::new(), true).await;
    let config = config(Some(plafonds_larges()), &Options::default());
    let f = &config.fournisseurs[&nom("modele_ouvert")];
    let mut voies = BTreeMap::new();
    voies.insert(
        (nom("modele_ouvert"), nom("interne")),
        Voie {
            fournisseur: Muet,
            modele: f.technique.modele.clone(),
            tarif: f.technique.tarif,
        },
    );
    let service = ServiceIa::new(
        config,
        pool_sous_role(ROLE_IA).await,
        Arc::new(registre(Registre::Officiel)),
        Arc::new(HorlogeSysteme) as Arc<dyn Horloge>,
        voies,
    );
    let r = requete();
    let (f, region) = (nom("modele_ouvert"), nom("interne"));
    let demande = DemandeAppel {
        contexte: b.contexte,
        piece: b.piece,
        tentative: 1,
        fournisseur: &f,
        region: &region,
        requete: &r,
    };
    let attente = tokio::time::timeout(Duration::from_millis(300), service.appeler(&demande)).await;
    assert!(
        attente.is_err(),
        "l'appel est abandonné par le délai de l'appelant"
    );
    // Le solde se fait en tâche détachée : on attend la ligne de résultat.
    let mut lignes = Vec::new();
    for _ in 0..50 {
        lignes = b.lignes().await;
        if lignes.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(lignes.len(), 2, "la réservation a été soldée");
    assert_eq!(lignes[1].1.as_deref(), Some("annule"));
    assert_eq!(lignes[1].2, lignes[0].2, "coût réservé conservé");
    assert_eq!(
        b.cumul_cabinet().await.0,
        lignes[0].2.parse::<Decimal>().unwrap()
    );
}

// --- Hors territoire : attestation, rétention, pays factice -------------------------------------

async fn appel_etranger(
    options: Options,
    fictif: FournisseurFictif,
) -> (Banc, Result<ReponseBrute, RefusIa>) {
    let b = banc_avec(Some(plafonds_larges()), fictif, true, options).await;
    let r = b.appeler("etranger", b.piece).await;
    (b, r)
}

#[tokio::test]
async fn hors_territoire_exige_attestation_et_absence_de_retention_quand_le_pays_impose_le_territoire()
 {
    // Pays du dossier : SN (données embarquées, stockage des factures sur le territoire) puis ZZ
    // (pays factice, mêmes exigences).
    for (pays, registre) in [("SN", Registre::Officiel), ("ZZ", Registre::ZzFactice)] {
        let base = Options {
            pays,
            registre,
            etranger_autorise: true,
            ..Options::default()
        };
        // Sans attestation : formalités absentes.
        let (b, r) = appel_etranger(base, FournisseurFictif::new().avec(reponse(10, 10))).await;
        assert_eq!(
            r.unwrap_err(),
            RefusIa::Politique(MotifRefus::FormalitesAbsentes),
            "{pays}"
        );
        assert_eq!(b.fictif.nombre_appels(), 0);
        // Attestée mais le fournisseur ne s'engage pas à ne rien retenir : refusé.
        let (b, r) = appel_etranger(
            Options {
                attestee: true,
                aucune_retention: false,
                ..base
            },
            FournisseurFictif::new().avec(reponse(10, 10)),
        )
        .await;
        let e = r.unwrap_err();
        assert_eq!(
            e,
            RefusIa::Politique(MotifRefus::RetentionDeclaree),
            "{pays}"
        );
        assert_eq!(e.code(), "retention_declaree");
        assert_eq!(b.fictif.nombre_appels(), 0);
        assert_eq!(b.lignes().await.len(), 0);
        // Attestée et « aucune rétention » : autorisé, l'appel part.
        let (b, r) = appel_etranger(
            Options {
                attestee: true,
                ..base
            },
            FournisseurFictif::new().avec(reponse(10, 10)),
        )
        .await;
        r.unwrap();
        assert_eq!(b.fictif.nombre_appels(), 1, "{pays}");
        // Attestation donnée mais région non autorisée pour le pays : refusée.
        let (b, r) = appel_etranger(
            Options {
                attestee: true,
                etranger_autorise: false,
                ..base
            },
            FournisseurFictif::new().avec(reponse(10, 10)),
        )
        .await;
        assert_eq!(
            r.unwrap_err(),
            RefusIa::Politique(MotifRefus::LocalisationRefusee)
        );
        assert_eq!(b.fictif.nombre_appels(), 0);
    }
}

#[tokio::test]
async fn sans_donnee_de_protection_pour_le_pays_la_retention_n_est_pas_exigee() {
    // Pays ZZ sans aucune donnée : pas d'exigence de territoire, donc la rétention déclarée ne
    // bloque pas (l'attestation, elle, reste exigée hors territoire).
    let base = Options {
        pays: "ZZ",
        registre: Registre::Vide,
        etranger_autorise: true,
        aucune_retention: false,
        ..Options::default()
    };
    let (_, r) = appel_etranger(base, FournisseurFictif::new().avec(reponse(10, 10))).await;
    assert_eq!(
        r.unwrap_err(),
        RefusIa::Politique(MotifRefus::FormalitesAbsentes)
    );
    let (b, r) = appel_etranger(
        Options {
            attestee: true,
            ..base
        },
        FournisseurFictif::new().avec(reponse(10, 10)),
    )
    .await;
    r.unwrap();
    assert_eq!(b.fictif.nombre_appels(), 1);
}
