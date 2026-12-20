//! Aides de test du module de routes `releves` (lot L3, PR 12a) : corps d'exemple des mutations,
//! profil et dépôt fixes d'un dossier de test (sous-ressources `{profil}` et `{depot}`).
//!
//! Fichiers **synthétiques** (banque, libellés et montants inventés ; aucun identifiant bancaire).

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    dead_code
)]

use api::base::{IdCabinet, IdDossier, IdUtilisateur};
use api::pieces::CleObjet;
use formats::releve::{ProfilBrut, ProfilReleve};
use integrite::Empreinte;
use sqlx::PgPool;
use uuid::Uuid;

use super::pieces::StockageMemoire;

/// Profil des fichiers de test : UTF-8, point-virgule, une ligne de titres, date `JJ/MM/AAAA`,
/// virgule décimale, montant signé et solde.
pub const PROFIL: &str = r#"{"encodage":"utf-8","delimiteur":";","lignes_entete":1,
"format_date":"%d/%m/%Y","separateur_decimal":",",
"colonnes":{"date":"Date","libelle":"Libellé","montant":"Montant","solde":"Solde"}}"#;

/// Corps de création d'un profil (nom et [`PROFIL`]).
pub fn corps_profil(nom: &str) -> String {
    format!(r#"{{"nom":"{nom}","profil":{PROFIL}}}"#)
}

/// Relevé de test lisible par [`PROFIL`], propre à `marque` (deux marques, deux fichiers).
pub fn releve(marque: &str) -> String {
    format!(
        "Date;Libellé;Montant;Solde\r\n\
         02/01/2026;Versement espèces {marque};150000,00;150000,00\r\n\
         03/01/2026;=FRAIS TENUE;-2500,00;147500,00\r\n\
         05/01/2026;Virement reçu;12345,50;159845,50\r\n"
    )
}

/// Relevé de test comme [`releve`], daté de décembre de l'année en cours : ses lignes tombent
/// dans la dernière période de l'exercice des dossiers de test (repris sur l'année en cours), qui
/// ne se clôture qu'avec l'exercice : elles se proposent en brouillon même après la clôture d'une
/// période par un autre test.
pub fn releve_annee(marque: &str) -> String {
    let annee = time::OffsetDateTime::now_utc().year();
    releve(marque).replace("/01/2026;", &format!("/12/{annee};"))
}

/// Numéro du compte de contrepartie des tests (sous-compte fixe du référentiel de test : ni
/// collectif ni de trésorerie ; aucun numéro écrit en dur).
pub fn compte_contrepartie() -> String {
    super::referentiel::sous_compte_fixe().to_string()
}

/// Corps de règle : libellé qui contient `contient` (sans critère si `None`), contrepartie sur
/// [`compte_contrepartie`].
pub fn corps_regle(nom: &str, rang: u32, contient: Option<&str>) -> String {
    let libelle = contient.map_or("null".to_owned(), |c| {
        format!(r#"{{"mode":"contient","valeur":"{c}"}}"#)
    });
    format!(
        r#"{{"nom":"{nom}","rang":{rang},"regle":{{"libelle":{libelle},"effet":{{"compte":"{}"}}}}}}"#,
        compte_contrepartie()
    )
}

/// Corps de désignation du compte d'attente ([`compte_contrepartie`]).
pub fn corps_compte_attente() -> String {
    format!(r#"{{"compte":"{}"}}"#, compte_contrepartie())
}

/// Corps d'exemple des mutations du module `releves` (`commun::serveur::corps_de`). Le dépôt
/// est un relevé fixe de l'année : le premier dépôt d'un dossier le crée, les suivants le
/// signalent en doublon (200) ; il diffère du dépôt fixe de [`doter`]. L'import et les
/// propositions n'ont pas de corps (soldes lus, lignes sans proposition).
pub fn corps(cas: api::serveur::routes::releves::Cas) -> &'static str {
    use api::serveur::routes::releves::Cas;
    use std::sync::OnceLock;
    static PROFIL_CORPS: OnceLock<String> = OnceLock::new();
    static DEPOT: OnceLock<String> = OnceLock::new();
    static REGLE: OnceLock<String> = OnceLock::new();
    static ATTENTE: OnceLock<String> = OnceLock::new();
    match cas {
        Cas::CreerProfil | Cas::VersionnerProfil => {
            PROFIL_CORPS.get_or_init(|| corps_profil("Banque de test"))
        }
        Cas::Deposer => DEPOT.get_or_init(|| releve_annee("corps d'exemple")),
        Cas::CreerRegle | Cas::VersionnerRegle => {
            REGLE.get_or_init(|| corps_regle("Versements", 10, Some("versement")))
        }
        Cas::DesignerCompteAttente => ATTENTE.get_or_init(corps_compte_attente),
        Cas::CorrigerExtrait => "{}",
        // Version relue : celle du relevé semé ; les corrections de la table l'ont avancée (409).
        Cas::ImporterExtrait => r#"{"version":1}"#,
        Cas::ListerProfils
        | Cas::LireProfil
        | Cas::ListerDepots
        | Cas::LireDepot
        | Cas::Analyser
        | Cas::Importer
        | Cas::ListerImports
        | Cas::LireImport
        | Cas::LignesImport
        | Cas::Proposer
        | Cas::ListerRegles
        | Cas::ListerExtraits
        | Cas::LireExtrait
        | Cas::LireCompteAttente => "",
    }
}

/// Forme canonique stockée du profil [`PROFIL`] (celle que produit l'API).
pub fn definition() -> String {
    let brut: ProfilBrut = serde_json::from_str(PROFIL).unwrap();
    serde_json::to_string(&ProfilBrut::from(ProfilReleve::try_from(brut).unwrap())).unwrap()
}

/// Dote un dossier de test d'un profil (version 1) et d'un dépôt de relevé sur le compte de
/// trésorerie `compte` : objet dans le stockage partagé, lignes insérées par le
/// super-utilisateur. Rend (profil, dépôt).
pub async fn doter(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    compte: Uuid,
) -> (Uuid, Uuid) {
    let profil = Uuid::new_v4();
    let definition = definition();
    sqlx::query(
        "INSERT INTO profil_releve (cabinet_id, dossier_id, id, version, nom, definition, \
         empreinte, cree_par, cree_le) VALUES ($1, $2, $3, 1, 'Profil fixe', $4, $5, $6, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(profil)
    .bind(&definition)
    .bind(Empreinte::calculer(definition.as_bytes()).octets().to_vec())
    .bind(auteur.uuid())
    .execute(admin)
    .await
    .expect("profil de test");

    let piece = piece_texte(admin, cabinet, dossier, auteur).await;
    let maintenant = time::OffsetDateTime::now_utc();
    let depot = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO depot_releve (cabinet_id, dossier_id, id, compte_tresorerie_id, piece_id, \
         depose_par, depose_le) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(depot)
    .bind(compte)
    .bind(piece)
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("dépôt de test");
    (profil, depot)
}

/// Pièce externe `text/csv` réelle (relevé propre à la pièce), sans dépôt : objet dans le
/// stockage partagé, ligne insérée par le super-utilisateur. Rend son identifiant.
pub async fn piece_texte(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
) -> Uuid {
    let piece = Uuid::new_v4();
    let contenu = releve(&piece.to_string()).into_bytes();
    let cle = CleObjet::nouvelle(cabinet, dossier);
    let version = Uuid::new_v4().to_string();
    StockageMemoire::partage()
        .0
        .lock()
        .expect("objets")
        .insert((cle.as_str().to_owned(), version.clone()), contenu.clone());
    let maintenant = time::OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, empreinte, \
         nom_origine, cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le) \
         VALUES ($1, $2, $3, 'externe', 'text/csv', $4, $5, 'releve.csv', $6, $7, $8, $9, $10)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(i64::try_from(contenu.len()).expect("taille"))
    .bind(Empreinte::calculer(&contenu).octets().to_vec())
    .bind(cle.as_str())
    .bind(version)
    .bind(api::pieces::ajouter_annees(maintenant, 11))
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("pièce de relevé de test");
    piece
}

/// Dote un dossier de test (déjà doté par [`doter`] sur la caisse `compte`) d'un **import** réel
/// d'un relevé de l'année (pièce, dépôt, import, lignes lues par `formats` avec [`PROFIL`]) et
/// d'une **règle** sans critère vers [`compte_contrepartie`] : ses lignes se proposent sans
/// compte d'attente. Lignes insérées par le super-utilisateur. Rend (import, règle).
pub async fn doter_import(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
    compte: Uuid,
    profil: Uuid,
) -> (Uuid, Uuid) {
    let piece = Uuid::new_v4();
    let contenu = releve_annee(&format!("import {piece}")).into_bytes();
    let cle = CleObjet::nouvelle(cabinet, dossier);
    let version = Uuid::new_v4().to_string();
    StockageMemoire::partage()
        .0
        .lock()
        .expect("objets")
        .insert((cle.as_str().to_owned(), version.clone()), contenu.clone());
    let maintenant = time::OffsetDateTime::now_utc();
    let empreinte = Empreinte::calculer(&contenu).octets().to_vec();
    sqlx::query(
        "INSERT INTO piece (cabinet_id, dossier_id, id, nature, type_contenu, taille, empreinte, \
         nom_origine, cle_objet, version_objet, retenue_jusqu_au, deposee_par, deposee_le) \
         VALUES ($1, $2, $3, 'externe', 'text/csv', $4, $5, 'releve.csv', $6, $7, $8, $9, $10)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(i64::try_from(contenu.len()).expect("taille"))
    .bind(&empreinte)
    .bind(cle.as_str())
    .bind(version)
    .bind(api::pieces::ajouter_annees(maintenant, 11))
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("pièce de l'import de test");
    let depot = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO depot_releve (cabinet_id, dossier_id, id, compte_tresorerie_id, piece_id, \
         depose_par, depose_le) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(depot)
    .bind(compte)
    .bind(piece)
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("dépôt de l'import de test");

    let profil_lu =
        ProfilReleve::try_from(serde_json::from_str::<ProfilBrut>(PROFIL).unwrap()).unwrap();
    let limites = api::serveur::routes::releves::ReglagesReleves::default().limites;
    let lu = formats::releve::analyser(&contenu, &profil_lu, &limites).unwrap();
    let import = Uuid::new_v4();
    let n = i32::try_from(lu.lignes().len()).unwrap();
    sqlx::query(
        "INSERT INTO releve_import (cabinet_id, dossier_id, id, compte_tresorerie_id, depot_id, \
         profil_id, profil_version, empreinte_fichier, rang, lignes_lues, lignes_importees, \
         lignes_ignorees, lignes_confirmees, importe_par, importe_le) \
         VALUES ($1, $2, $3, $4, $5, $6, 1, $7, 1, $8, $8, 0, 0, $9, $10)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(import)
    .bind(compte)
    .bind(depot)
    .bind(profil)
    .bind(&empreinte)
    .bind(n)
    .bind(auteur.uuid())
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("import de test");
    sqlx::query(
        "INSERT INTO compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id, imports) \
         VALUES ($1, $2, $3, 1)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(compte)
    .execute(admin)
    .await
    .expect("compteur de test");
    let empreintes = lu.empreintes_rangees(&compte.to_string());
    for (l, e) in lu.lignes().iter().zip(empreintes) {
        let m = l.mouvement();
        sqlx::query(
            "INSERT INTO ligne_releve (cabinet_id, dossier_id, id, import_id, \
             compte_tresorerie_id, ligne, date, libelle, montant, solde, brut, empreinte, rang, \
             confirmee) VALUES ($1, $2, gen_random_uuid(), $3, $4, $5, $6, $7, $8::numeric, \
             $9::numeric, $10, $11, $12, false)",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(import)
        .bind(compte)
        .bind(i32::try_from(l.ligne()).unwrap())
        .bind(m.date)
        .bind(&m.libelle)
        .bind(m.montant.to_string())
        .bind(m.solde.map(|s| s.to_string()))
        .bind(l.brut())
        .bind(e.empreinte.octets().to_vec())
        .bind(i32::try_from(e.rang).unwrap())
        .execute(admin)
        .await
        .expect("ligne de test");
    }

    let regle = Uuid::new_v4();
    let definition = format!(
        r#"{{"compte_tresorerie":null,"sens":null,"montant_min":null,"montant_max":null,"libelle":null,"effet":{{"compte":"{}","tiers":null,"libelle":null}}}}"#,
        compte_contrepartie()
    );
    sqlx::query(
        "INSERT INTO regle_releve (cabinet_id, dossier_id, id, version, rang, actif, nom, \
         definition, empreinte, cree_par, cree_le) \
         VALUES ($1, $2, $3, 1, 1, true, 'Règle fixe', $4, $5, $6, now())",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(regle)
    .bind(&definition)
    .bind(Empreinte::calculer(definition.as_bytes()).octets().to_vec())
    .bind(auteur.uuid())
    .execute(admin)
    .await
    .expect("règle de test");
    (import, regle)
}

/// Dote un dossier d'un relevé PDF lu par l'IA, **déjà relu**, équilibré, de deux lignes
/// complètes (L4, PR 12a-2) : pièce PDF, extraction, `releve_extrait` et lignes, insérés par le
/// super-utilisateur. Rend l'identifiant du relevé (celui de sa pièce).
pub async fn doter_extrait(
    admin: &PgPool,
    cabinet: IdCabinet,
    dossier: IdDossier,
    auteur: IdUtilisateur,
) -> Uuid {
    let piece = super::pieces::doter(admin, cabinet, dossier, auteur).await;
    let maintenant = time::OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO extraction (cabinet_id, dossier_id, piece_id, tentative, etape, \
         type_document, donnees, fournisseur, modele, prompt_nom, prompt_version, \
         schema_version, cree_le) VALUES ($1, $2, $3, 1, 'extraction', 'releve_bancaire', '{}', \
         'test', 'test', 'test', 1, 1, $4)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("extraction de test");
    sqlx::query(
        "INSERT INTO releve_extrait (cabinet_id, dossier_id, piece_id, tentative, type_document, \
         solde_initial, solde_final, devise, controle_solde, nombre_lignes, cree_le) \
         VALUES ($1, $2, $3, 1, 'releve_bancaire', 1000, 1150, \
         (SELECT devise_tenue FROM dossier WHERE cabinet_id = $1 AND id = $2), 'reussi', 2, $4)",
    )
    .bind(cabinet.uuid())
    .bind(dossier.uuid())
    .bind(piece)
    .bind(maintenant)
    .execute(admin)
    .await
    .expect("relevé extrait de test");
    for (rang, jour, libelle, montant) in [
        (1, "2026-02-03", "extrait un", 200),
        (2, "2026-02-04", "extrait deux", -50),
    ] {
        sqlx::query(
            "INSERT INTO releve_extrait_ligne (cabinet_id, dossier_id, piece_id, tentative, rang, \
             date, libelle, montant) VALUES ($1, $2, $3, 1, $4, $5::date, $6, $7::text::numeric)",
        )
        .bind(cabinet.uuid())
        .bind(dossier.uuid())
        .bind(piece)
        .bind(rang)
        .bind(jour)
        .bind(libelle)
        .bind(montant.to_string())
        .execute(admin)
        .await
        .expect("ligne extraite de test");
    }
    // Relu (la revue ne s'inscrit qu'après les lignes : un relevé neuf n'est pas revu).
    sqlx::query("UPDATE releve_extrait SET revu_par = $2, revu_le = $3 WHERE piece_id = $1")
        .bind(piece)
        .bind(auteur.uuid())
        .bind(maintenant)
        .execute(admin)
        .await
        .expect("revue de test");
    piece
}
