//! Alertes de dossier de L3 (L3-25, PR 15 de `docs/lots/L3.md` ; ADR 0022, 0025 amendé le
//! 2026-11-30, 0033, 0034 ; B3, D2) : constat par la surveillance du dossier (file de tâches,
//! acteur « système »), une alerte par dossier et par sujet (tempête évitée, dédoublonnage,
//! rappel), résolution automatique, destinataires selon Cedar (rôle, affectation), isolation des
//! dossiers et des cabinets, RLS de la file.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod commun;

use std::sync::Arc;

use api::alertes::{Reglages, Surveillant, constater};
use api::base::taches::{SujetNotification as S, planifier_surveillance, signaler_alerte_dossier};
use api::base::{ContexteTenant, IdDossier, IdUtilisateur, ouvrir_transaction};
use api::envoi::tache::{Expediteur, Reglages as ReglagesEnvoi};
use commun::banc::{Banc, banc};
use commun::envoi::TransportMemoire;
use commun::serveur::{HorlogeTest, ORIGINE};
use commun::{ajouter_membre, code_sql, creer_utilisateur};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// La file est unique pour l'instance : un test à la fois la manipule (voir `alertes.rs`).
static FILE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Termine les tâches non terminées laissées par d'autres tests : chaque passage ne voit que les
/// siennes.
async fn vider_la_file(admin: &PgPool) {
    sqlx::query(
        "UPDATE tache SET etat = 'terminee', termine_le = now(), reserve_jusqua = NULL, \
                          prise = NULL \
         WHERE etat <> 'terminee'",
    )
    .execute(admin)
    .await
    .unwrap();
}

fn maintenant() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn jour(decalage: i64) -> time::Date {
    commun::brouillard::aujourd_hui() + Duration::days(decalage)
}

/// Alertes non terminées (et toutes) d'un sujet pour un dossier.
async fn alertes(admin: &PgPool, dossier: IdDossier, sujet: S) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*) FILTER (WHERE etat <> 'terminee'), count(*) FROM tache \
         WHERE nature = 'notification' AND dossier_cible = $1 AND sujet = $2",
    )
    .bind(dossier.uuid())
    .bind(sujet.nom())
    .fetch_one(admin)
    .await
    .unwrap()
}

/// `n` lignes de tiers validées non lettrées, d'échéance `echeance`, par écritures de 200 lignes
/// (le plus grand nombre de lignes d'une écriture). Rend la première écriture.
async fn lignes_echues(b: &Banc, dossier: IdDossier, n: i32, echeance: time::Date) -> Uuid {
    let c = commun::referentiel::comptes();
    let mut premiere = None;
    let mut reste = n;
    while reste > 0 {
        let taille = reste.min(200);
        reste -= taille;
        let id = Uuid::new_v4();
        premiere.get_or_insert(id);
        let rang: i64 = sqlx::query_scalar(
            "SELECT COALESCE(max(rang), 0) + 1 FROM ecriture_validee WHERE dossier_id = $1",
        )
        .bind(dossier.uuid())
        .fetch_one(&b.env.admin)
        .await
        .unwrap();
        commun::echeancier::inserer_ecriture_validee(
            &b.env.admin,
            (b.c.cabinet, dossier, b.c.administrateur),
            id,
            &[(c.collectif.as_str(), "debit", Some(b.f.tiers))],
            rang,
        )
        .await;
        sqlx::query(
            "INSERT INTO ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             compte_numero, sens, montant, tiers_id) \
             SELECT $1, $2, $3, p::smallint, $4, 'debit', 1000, $5 FROM generate_series(2, $6) p",
        )
        .bind(b.c.cabinet.uuid())
        .bind(dossier.uuid())
        .bind(id)
        .bind(c.collectif.as_str())
        .bind(b.f.tiers)
        .bind(taille)
        .execute(&b.env.admin)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO echeance_ligne (cabinet_id, dossier_id, ecriture_id, position, \
             date_echeance) SELECT $1, $2, $3, p::smallint, $4 FROM generate_series(1, $5) p",
        )
        .bind(b.c.cabinet.uuid())
        .bind(dossier.uuid())
        .bind(id)
        .bind(echeance)
        .bind(taille)
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
    premiere.expect("au moins une ligne")
}

async fn constat(b: &Banc, dossier: IdDossier) -> api::alertes::Constat {
    constater(
        &b.env.application,
        &Reglages::default(),
        b.c.cabinet.uuid(),
        dossier.uuid(),
        maintenant(),
    )
    .await
    .unwrap()
    .expect("dossier présent")
}

#[tokio::test]
async fn dix_mille_echeances_en_retard_donnent_une_seule_alerte() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 10_000, jour(-10)).await;
    let c = constat(&b, b.c.dossier).await;
    assert!(c.presents.contains(&S::EcheanceEnRetard));
    assert_eq!(
        c.creees.len(),
        c.presents.len(),
        "une alerte par sujet présent"
    );
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    // Dédoublonnage : un second constat ne crée rien.
    let c = constat(&b, b.c.dossier).await;
    assert!(c.presents.contains(&S::EcheanceEnRetard) && c.creees.is_empty());
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    // Toutes alertes confondues, le nombre est borné par le nombre de sujets.
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tache WHERE nature = 'notification' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert!(total <= i64::try_from(S::DOSSIER_L3.len()).unwrap());
    // Audit du dossier : acteur « système », code du sujet, aucune valeur.
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT contenu FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%SignalerAlerte%'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(audit.len(), c.presents.len());
    assert!(audit.iter().any(|a| a.contains("echeance_en_retard")));
    assert!(audit.iter().all(|a| !a.contains("1000")));
}

#[tokio::test]
async fn une_echeance_non_echue_ou_dans_le_delai_de_grace_n_alerte_pas() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 3, jour(0)).await;
    assert!(
        !constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::EcheanceEnRetard)
    );
    lignes_echues(&b, b.c.dossier, 3, jour(-5)).await;
    // Délai de grâce paramétrable (réglage d'instance) : 10 jours tolérés.
    let reglages = Reglages {
        grace_echeances_jours: 10,
        ..Reglages::default()
    };
    let c = constater(
        &b.env.application,
        &reglages,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        maintenant(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!c.presents.contains(&S::EcheanceEnRetard));
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::EcheanceEnRetard)
    );
}

/// Une ligne de tiers validée et non lettrée sur `compte`, au `sens` donné, d'échéance `echeance`.
async fn ligne_echue(b: &Banc, compte: &str, sens: &str, echeance: time::Date) {
    let id = Uuid::new_v4();
    let rang: i64 = sqlx::query_scalar(
        "SELECT COALESCE(max(rang), 0) + 1 FROM ecriture_validee WHERE dossier_id = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    commun::echeancier::inserer_ecriture_validee(
        &b.env.admin,
        (b.c.cabinet, b.c.dossier, b.c.administrateur),
        id,
        &[(compte, sens, Some(b.f.tiers))],
        rang,
    )
    .await;
    sqlx::query(
        "INSERT INTO echeance_ligne (cabinet_id, dossier_id, ecriture_id, position, \
         date_echeance) VALUES ($1, $2, $3, 1, $4)",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(id)
    .bind(echeance)
    .execute(&b.env.admin)
    .await
    .unwrap();
}

/// Écart N5 du tableau `docs/lots/L3-decisions-sources.md` : un règlement non lettré (crédit
/// d'un compte client, débit d'un compte fournisseur) n'est pas une échéance en retard ; seule
/// une ligne au sens normal de son compte (créance au débit, dette au crédit) l'est. Tryton ne
/// relance que `debit > 0` ou `credit < 0` (`account_dunning/dunning.py:229-233`) ; Odoo ne
/// classe que les échéances d'une facture (`display_type == 'payment_term'`,
/// `account/models/account_move_line.py:3395`).
#[tokio::test]
async fn un_reglement_non_lettre_n_est_pas_une_echeance_en_retard() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let c = commun::referentiel::comptes();
    let sens = |numero: &str| {
        let numero = numero.to_owned();
        let admin = b.env.admin.clone();
        let dossier = b.c.dossier.uuid();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT sens FROM compte WHERE dossier_id = $1 AND numero = $2",
            )
            .bind(dossier)
            .bind(numero)
            .fetch_one(&admin)
            .await
            .unwrap()
        }
    };
    assert_eq!(sens(c.collectif.as_str()).await, "debiteur");
    assert_eq!(sens(c.fournisseur.as_str()).await, "crediteur");
    ligne_echue(&b, c.collectif.as_str(), "credit", jour(-10)).await;
    ligne_echue(&b, c.fournisseur.as_str(), "debit", jour(-10)).await;
    assert!(
        !constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::EcheanceEnRetard),
        "un règlement non lettré n'est pas une échéance en retard"
    );
    // Dette échue envers un fournisseur (crédit de son compte) : en retard.
    ligne_echue(&b, c.fournisseur.as_str(), "credit", jour(-10)).await;
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::EcheanceEnRetard)
    );
}

#[tokio::test]
async fn le_constat_d_un_dossier_ignore_les_autres_dossiers_et_cabinets() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    let autre = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 5, jour(-3)).await;
    lignes_echues(&autre, autre.c.dossier, 5, jour(-3)).await;
    // Autre dossier du même cabinet : rien.
    let c = constat(&b, b.c.autre_dossier).await;
    assert!(c.presents.is_empty() && c.creees.is_empty());
    // Le dossier d'un autre cabinet, demandé sous le cabinet de `b` : absent (RLS du dossier).
    let etranger = constater(
        &b.env.application,
        &Reglages::default(),
        b.c.cabinet.uuid(),
        autre.c.dossier.uuid(),
        maintenant(),
    )
    .await
    .unwrap();
    assert!(etranger.is_none());
    assert_eq!(
        alertes(&b.env.admin, autre.c.dossier, S::EcheanceEnRetard).await,
        (0, 0)
    );
    // Chaque dossier n'a que sa propre alerte, à sa propre cible.
    constat(&b, b.c.dossier).await;
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    assert_eq!(
        alertes(&b.env.admin, b.c.autre_dossier, S::EcheanceEnRetard).await,
        (0, 0)
    );
    let cible: Uuid = sqlx::query_scalar(
        "SELECT cabinet_cible FROM tache WHERE nature = 'notification' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(cible, b.c.cabinet.uuid());
}

#[tokio::test]
async fn la_file_reste_sous_rls_un_tenant_ne_voit_ni_ne_cree_l_alerte_d_un_autre_dossier() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 2, jour(-3)).await;
    constat(&b, b.c.dossier).await;
    // Contexte de l'autre dossier : l'alerte du premier est invisible.
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    let vues: Vec<Uuid> = sqlx::query_scalar(
        "SELECT dossier_cible FROM tache WHERE nature = 'notification' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_all(tx.connexion())
    .await
    .unwrap();
    assert_eq!(vues, Vec::<Uuid>::new());
    // Une alerte créée sous ce contexte vise ce dossier seulement.
    let id = signaler_alerte_dossier(
        &mut tx,
        S::PointageFigeRompu,
        maintenant(),
        Duration::days(7),
    )
    .await
    .unwrap();
    assert!(id.is_some());
    // Écrire pour un autre dossier : refusé par la RLS (42501).
    let refus = sqlx::query(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'notification', 'echeance_en_retard', $2, $3, 'en_attente', now(), now())",
    )
    .bind(Uuid::new_v4())
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(tx.connexion())
    .await
    .unwrap_err();
    assert_eq!(code_sql(&refus).as_deref(), Some("42501"));
    tx.annuler().await.unwrap();
    // Un sujet qui n'est pas une alerte de dossier de L3 est refusé avant toute écriture.
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    assert!(
        signaler_alerte_dossier(&mut tx, S::Temoin, maintenant(), Duration::days(7))
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();
}

#[tokio::test]
async fn le_rappel_n_envoie_pas_d_alerte_nouvelle_avant_son_delai() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 2, jour(-3)).await;
    constat(&b, b.c.dossier).await;
    // L'alerte part (terminée) : la situation dure, aucune nouvelle avant le rappel.
    vider_la_file(&b.env.admin).await;
    assert_eq!(constat(&b, b.c.dossier).await.creees, Vec::<Uuid>::new());
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (0, 1)
    );
    // Le rappel écoulé, une nouvelle alerte.
    sqlx::query(
        "UPDATE tache SET cree_le = cree_le - interval '8 days' \
         WHERE nature = 'notification' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(constat(&b, b.c.dossier).await.creees.len(), 1);
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 2)
    );
}

/// Surveillance due tout de suite pour le dossier (comme la création d'un compte de trésorerie).
async fn planifier(b: &Banc, dossier: IdDossier) {
    let contexte = ContexteTenant::dossier(b.c.cabinet, dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    planifier_surveillance(&mut tx).await.unwrap();
    // Une seule surveillance non terminée par dossier.
    assert!(!planifier_surveillance(&mut tx).await.unwrap());
    tx.confirmer().await.unwrap();
}

fn surveillant(b: &Banc) -> Surveillant {
    Surveillant::new(
        b.env.application.clone(),
        Arc::new(HorlogeTest::default()),
        Reglages::default(),
    )
}

#[tokio::test]
async fn la_surveillance_resout_l_alerte_quand_la_cause_disparait_et_se_replanifie() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let ecriture = lignes_echues(&b, b.c.dossier, 1, jour(-3)).await;
    planifier(&b, b.c.dossier).await;
    let s = surveillant(&b);
    let bilan = s.passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.erreurs), (1, 0));
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    // Replanifiée au lendemain (fréquence par défaut), non terminée.
    let (etat, issue): (String, Option<String>) = sqlx::query_as(
        "SELECT etat, derniere_issue FROM tache \
         WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        (etat.as_str(), issue.as_deref()),
        ("en_attente", Some("surveillee"))
    );
    // Rien n'est dû avant la fréquence : un passage ne reprend rien.
    assert_eq!(s.passer().await.unwrap().prises, 0);
    // L'échéance est reportée (révision en ajout seul) : la cause disparaît.
    sqlx::query(
        "INSERT INTO echeance_report (cabinet_id, dossier_id, ecriture_id, position, rang, \
         nouvelle_echeance, date_operation, motif, auteur, cree_le) \
         VALUES ($1, $2, $3, 1, 1, $4, $5, 'Report accordé', $6, now())",
    )
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .bind(ecriture)
    .bind(jour(30))
    .bind(jour(0))
    .bind(b.c.administrateur.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tache SET prochaine_tentative = now() - interval '1 second' \
         WHERE nature = 'surveillance' AND dossier_cible = $1 AND etat = 'en_attente'",
    )
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let bilan = s.passer().await.unwrap();
    assert_eq!((bilan.prises, bilan.resolues), (1, 1));
    let issue: Option<String> = sqlx::query_scalar(
        "SELECT derniere_issue FROM tache WHERE nature = 'notification' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(issue.as_deref(), Some("resolue"));
}

#[tokio::test]
async fn une_validation_planifie_la_surveillance_sans_parcourir_les_dossiers() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 1, jour(-3)).await;
    // La validation crée une tâche d'horodatage (ADR 0022) : simulée ici.
    sqlx::query(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'horodatage', 'quotidien', $2, $3, 'en_attente', now(), now() + interval '1 day')",
    )
    .bind(Uuid::new_v4())
    .bind(b.c.cabinet.uuid())
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let s = surveillant(&b);
    let bilan = s.passer().await.unwrap();
    assert_eq!((bilan.planifiees, bilan.prises), (1, 1));
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    // La même tâche d'horodatage ne replanifie pas.
    assert_eq!(s.passer().await.unwrap().planifiees, 0);
    // L'autre dossier, sans validation, n'a aucune surveillance.
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tache WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(b.c.autre_dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn un_dossier_sans_rien_a_surveiller_termine_sa_surveillance() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    planifier(&b, b.c.autre_dossier).await;
    surveillant(&b).passer().await.unwrap();
    let (etat, issue): (String, Option<String>) = sqlx::query_as(
        "SELECT etat, derniere_issue FROM tache \
         WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(b.c.autre_dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(
        (etat.as_str(), issue.as_deref()),
        ("terminee", Some("sans_objet"))
    );
}

/// Caisse du dossier (journal de caisse par défaut), créée il y a `mois` mois.
async fn caisse(b: &Banc, mois: i64) -> Uuid {
    let id =
        commun::tresorerie::doter(&b.env.admin, b.c.cabinet, b.c.dossier, b.c.administrateur).await;
    sqlx::query(
        "UPDATE compte_tresorerie SET cree_le = now() - make_interval(months => $2::int) \
         WHERE id = $1",
    )
    .bind(id)
    .bind(i32::try_from(mois).unwrap())
    .execute(&b.env.admin)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn tresorerie_etat_absent_solde_crediteur_et_plafond() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    // Caisse créée ce mois-ci : aucun mois échu, aucun solde.
    let id = caisse(&b, 0).await;
    let c = constat(&b, b.c.dossier).await;
    for s in [
        S::EtatRapprochementAbsent,
        S::TresorerieSoldeCrediteur,
        S::CaissePlafondDepasse,
    ] {
        assert!(c.absents.contains(&s), "{}", s.nom());
    }
    assert!(c.a_surveiller, "une caisse se surveille");
    // Créée il y a deux mois : un mois échu sans état figé (B3, alerte et non refus).
    sqlx::query("UPDATE compte_tresorerie SET cree_le = now() - interval '2 months' WHERE id = $1")
        .bind(id)
        .execute(&b.env.admin)
        .await
        .unwrap();
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::EtatRapprochementAbsent)
    );
    // Délai après la fin du mois paramétrable : avec 366 jours, aucun mois n'est encore échu.
    let reglages = Reglages {
        delai_fin_de_mois_jours: 366,
        ..Reglages::default()
    };
    let c = constater(
        &b.env.application,
        &reglages,
        b.c.cabinet.uuid(),
        b.c.dossier.uuid(),
        maintenant(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(c.absents.contains(&S::EtatRapprochementAbsent));
    // Sortie de caisse sans entrée : solde créditeur (D2, avertissement).
    commun::rapprochement::ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        -500,
        jour(0),
        "Sortie",
    )
    .await;
    let c = constat(&b, b.c.dossier).await;
    assert!(c.presents.contains(&S::TresorerieSoldeCrediteur));
    assert!(c.absents.contains(&S::CaissePlafondDepasse));
    // Plafond fixé par le dossier, dépassé.
    commun::rapprochement::ecriture_de_caisse(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        3000,
        jour(0),
        "Entrée",
    )
    .await;
    sqlx::query("UPDATE compte_tresorerie SET plafond = 1000 WHERE id = $1")
        .bind(id)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let c = constat(&b, b.c.dossier).await;
    assert!(c.presents.contains(&S::CaissePlafondDepasse));
    assert!(c.absents.contains(&S::TresorerieSoldeCrediteur));
    // Archivée : plus surveillée.
    sqlx::query("UPDATE compte_tresorerie SET archive = true WHERE id = $1")
        .bind(id)
        .execute(&b.env.admin)
        .await
        .unwrap();
    let c = constat(&b, b.c.dossier).await;
    for s in [S::EtatRapprochementAbsent, S::CaissePlafondDepasse] {
        assert!(c.absents.contains(&s), "{}", s.nom());
    }
}

#[tokio::test]
async fn releve_soldes_ambigus_et_lignes_d_un_mois_echu_non_pointees() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let compte = caisse(&b, 0).await;
    let (profil, _) = commun::releves::doter(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        compte,
    )
    .await;
    let (import, _) = commun::releves::doter_import(
        &b.env.admin,
        b.c.cabinet,
        b.c.dossier,
        b.c.administrateur,
        compte,
        profil,
    )
    .await;
    // Lignes du mois en cours : pas encore « en attente ».
    sqlx::query("UPDATE ligne_releve SET date = $2 WHERE import_id = $1")
        .bind(import)
        .bind(jour(0))
        .execute(&b.env.admin)
        .await
        .unwrap();
    let c = constat(&b, b.c.dossier).await;
    assert!(c.absents.contains(&S::ReleveLignesEnAttente));
    assert!(c.absents.contains(&S::ReleveSoldesAmbigus));
    // Datées d'un mois échu et non pointées.
    sqlx::query("UPDATE ligne_releve SET date = $2 WHERE import_id = $1")
        .bind(import)
        .bind(jour(-62))
        .execute(&b.env.admin)
        .await
        .unwrap();
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::ReleveLignesEnAttente)
    );
    // Import aux soldes ambigus (conservé par `0590`), non couvert par un état figé.
    sqlx::query("UPDATE releve_import SET soldes_ambigus = true WHERE id = $1")
        .bind(import)
        .execute(&b.env.admin)
        .await
        .unwrap();
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::ReleveSoldesAmbigus)
    );
    // La contrainte de `0590` : des soldes retenus lèvent l'ambiguïté.
    let refus = sqlx::query(
        "UPDATE releve_import SET source_soldes = 'declares', solde_debut = 0, solde_fin = 0 \
         WHERE id = $1",
    )
    .bind(import)
    .execute(&b.env.admin)
    .await
    .unwrap_err();
    assert_eq!(code_sql(&refus).as_deref(), Some("23514"));
}

/// Membre actif ajouté au cabinet **sans** affectation.
async fn membre_non_affecte(b: &Banc, role: &str) -> IdUtilisateur {
    let u = IdUtilisateur::nouveau();
    let mut tx = b.env.admin.begin().await.unwrap();
    creer_utilisateur(&mut tx, u, &format!("{role} non affecté")).await;
    ajouter_membre(&mut tx, b.c.cabinet, u, role).await;
    tx.commit().await.unwrap();
    u
}

/// Passe l'expéditeur et rend les destinataires des messages remis du sujet, triés.
async fn destinataires(b: &Banc, sujet: &str) -> Vec<String> {
    let transport = TransportMemoire::default();
    let expediteur = Expediteur::new(
        b.env.application.clone(),
        Arc::new(transport.clone()),
        Arc::new(HorlogeTest::default()),
        ORIGINE.to_owned(),
        ReglagesEnvoi::default(),
    );
    expediteur.passer().await.unwrap();
    let mut d: Vec<String> = transport
        .remis()
        .into_iter()
        .filter(|m| m.sujet == sujet)
        .map(|m| {
            assert!(m.texte.contains(&b.c.dossier.to_string()));
            assert!(!m.texte.contains("1000") && !m.texte.contains("XOF"));
            m.destinataire
        })
        .collect();
    d.sort();
    d
}

fn courriels(us: &[IdUtilisateur]) -> Vec<String> {
    let mut v: Vec<String> = us.iter().map(|u| commun::facteurs::courriel(*u)).collect();
    v.sort();
    v
}

#[tokio::test]
async fn les_destinataires_sont_ceux_que_cedar_autorise_a_agir_sur_le_dossier() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    // Membres : administrateur (non affecté, voit tout), collaborateur affecté, valideur
    // affecté, auditeur affecté (lecture seule), collaborateur non affecté, valideur suspendu.
    let collaborateur_ailleurs = membre_non_affecte(&b, "collaborateur").await;
    let suspendu = commun::ajouter_affecte(&b.env.admin, &b.c, "valideur").await;
    sqlx::query("UPDATE appartenance SET actif = false WHERE utilisateur_id = $1")
        .bind(suspendu.uuid())
        .execute(&b.env.admin)
        .await
        .unwrap();
    // Un autre cabinet, avec son administrateur : il ne reçoit rien.
    let autre = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 2, jour(-3)).await;
    constat(&b, b.c.dossier).await;
    // Échéances : « réviser une échéance » (administrateur, valideur, collaborateur affectés).
    let d = destinataires(&b, "Sigma Books : échéances dépassées").await;
    assert_eq!(
        d,
        courriels(&[b.c.administrateur, b.c.collaborateur, b.valideur])
    );
    for absent in [
        b.auditeur,
        collaborateur_ailleurs,
        suspendu,
        autre.c.administrateur,
    ] {
        assert!(!d.contains(&commun::facteurs::courriel(absent)));
    }
    // État de rapprochement absent : « figer » (administrateur et valideur seulement).
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    signaler_alerte_dossier(
        &mut tx,
        S::EtatRapprochementAbsent,
        maintenant(),
        Duration::days(7),
    )
    .await
    .unwrap()
    .unwrap();
    tx.confirmer().await.unwrap();
    let d = destinataires(&b, "Sigma Books : état de rapprochement à figer").await;
    assert_eq!(d, courriels(&[b.c.administrateur, b.valideur]));
}

#[tokio::test]
async fn le_plafond_d_envoi_vaut_par_dossier_pour_les_alertes_de_l3() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    // Dix alertes déjà envoyées pour le **premier** dossier du cabinet.
    for _ in 0..10 {
        sqlx::query(
            "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                                prochaine_tentative, termine_le, derniere_issue) \
             VALUES ($1, 'notification', 'echeance_en_retard', $2, $3, 'terminee', now(), \
                     now(), now(), 'envoye')",
        )
        .bind(Uuid::new_v4())
        .bind(b.c.cabinet.uuid())
        .bind(b.c.dossier.uuid())
        .execute(&b.env.admin)
        .await
        .unwrap();
    }
    // L'autre dossier du cabinet a son alerte : elle part quand même.
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.autre_dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    signaler_alerte_dossier(
        &mut tx,
        S::EcheanceEnRetard,
        maintenant(),
        Duration::days(7),
    )
    .await
    .unwrap()
    .unwrap();
    tx.confirmer().await.unwrap();
    let transport = TransportMemoire::default();
    Expediteur::new(
        b.env.application.clone(),
        Arc::new(transport.clone()),
        Arc::new(HorlogeTest::default()),
        ORIGINE.to_owned(),
        ReglagesEnvoi::default(),
    )
    .passer()
    .await
    .unwrap();
    assert!(
        transport
            .remis()
            .iter()
            .any(|m| m.texte.contains(&b.c.autre_dossier.to_string()))
    );
    // Une onzième alerte du premier dossier, elle, est ignorée (`plafond`).
    let contexte = ContexteTenant::dossier(b.c.cabinet, b.c.dossier, b.c.administrateur);
    let mut tx = ouvrir_transaction(&b.env.application, contexte)
        .await
        .unwrap();
    let id = signaler_alerte_dossier(&mut tx, S::EcheanceEnRetard, maintenant(), Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    tx.confirmer().await.unwrap();
    Expediteur::new(
        b.env.application.clone(),
        Arc::new(TransportMemoire::default()),
        Arc::new(HorlogeTest::default()),
        ORIGINE.to_owned(),
        ReglagesEnvoi::default(),
    )
    .passer()
    .await
    .unwrap();
    let issue: Option<String> =
        sqlx::query_scalar("SELECT derniere_issue FROM tache WHERE id = $1")
            .bind(id)
            .fetch_one(&b.env.admin)
            .await
            .unwrap();
    assert_eq!(issue.as_deref(), Some("plafond"));
}

/// Le compte de virements internes de la liste officielle (585, marque `virement_interne`) :
/// aucun numéro écrit en dur.
fn virement_interne() -> String {
    let r = syscohada::Referentiel::officiel().unwrap();
    r.comptes()
        .find(|c| c.marque_virement_interne().is_some())
        .unwrap()
        .numero()
        .to_string()
}

#[tokio::test]
async fn un_virement_interne_non_solde_est_constate_puis_resolu_quand_il_revient_a_zero() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let compte = virement_interne();
    let present: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM compte WHERE dossier_id = $1 AND numero = $2)",
    )
    .bind(b.c.dossier.uuid())
    .bind(&compte)
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert!(present, "585 est au plan du dossier");
    assert!(
        constat(&b, b.c.dossier)
            .await
            .absents
            .contains(&S::VirementInterneNonSolde)
    );
    let rang = |b: &Banc| {
        let admin = b.env.admin.clone();
        let dossier = b.c.dossier;
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COALESCE(max(rang), 0) + 1 FROM ecriture_validee WHERE dossier_id = $1",
            )
            .bind(dossier.uuid())
            .fetch_one(&admin)
            .await
            .unwrap()
        }
    };
    // Sortie de la banque vers 585 : le virement est en transit.
    commun::echeancier::inserer_ecriture_validee(
        &b.env.admin,
        (b.c.cabinet, b.c.dossier, b.c.administrateur),
        Uuid::new_v4(),
        &[(compte.as_str(), "debit", None)],
        rang(&b).await,
    )
    .await;
    assert!(
        constat(&b, b.c.dossier)
            .await
            .presents
            .contains(&S::VirementInterneNonSolde)
    );
    // Arrivée dans le portefeuille : 585 revient à zéro.
    commun::echeancier::inserer_ecriture_validee(
        &b.env.admin,
        (b.c.cabinet, b.c.dossier, b.c.administrateur),
        Uuid::new_v4(),
        &[(compte.as_str(), "credit", None)],
        rang(&b).await,
    )
    .await;
    assert!(
        constat(&b, b.c.dossier)
            .await
            .absents
            .contains(&S::VirementInterneNonSolde)
    );
}

/// État, issue, tentatives et échéance (en secondes depuis maintenant) de la surveillance.
async fn surveillance(b: &Banc, dossier: IdDossier) -> (String, Option<String>, i32, f64) {
    sqlx::query_as(
        "SELECT etat, derniere_issue, tentatives, \
                extract(epoch FROM prochaine_tentative - now())::float8 \
         FROM tache WHERE nature = 'surveillance' AND dossier_cible = $1 \
         ORDER BY cree_le DESC LIMIT 1",
    )
    .bind(dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

async fn echoir(b: &Banc, dossier: IdDossier) {
    sqlx::query(
        "UPDATE tache SET prochaine_tentative = now() - interval '1 second' \
         WHERE nature = 'surveillance' AND dossier_cible = $1 AND etat = 'en_attente'",
    )
    .bind(dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
}

#[tokio::test]
async fn une_surveillance_en_echec_repete_est_reportee_puis_abandonnee() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 1, jour(-3)).await;
    // Fuseau absent du pack : le constat échoue (code `donnee`), à chaque passage.
    sqlx::query("UPDATE dossier SET fuseau = 'Zz/Inconnu' WHERE id = $1")
        .bind(b.c.dossier.uuid())
        .execute(&b.env.admin)
        .await
        .unwrap();
    planifier(&b, b.c.dossier).await;
    let s = Surveillant::new(
        b.env.application.clone(),
        Arc::new(HorlogeTest::default()),
        Reglages {
            tentatives_max: 3,
            ..Reglages::default()
        },
    );
    // Premier échec : reporté d'une minute ; second : de deux (délai doublé).
    for (attendu, delai) in [(1, 60.0), (2, 120.0)] {
        let bilan = s.passer().await.unwrap();
        assert_eq!((bilan.prises, bilan.erreurs), (1, 1));
        let (etat, issue, tentatives, dans) = surveillance(&b, b.c.dossier).await;
        assert_eq!(
            (etat.as_str(), issue.as_deref()),
            ("en_attente", Some("donnee"))
        );
        assert_eq!(tentatives, attendu);
        assert!(dans > delai - 30.0 && dans <= delai + 1.0, "{dans}");
        // Rien n'est repris avant le délai.
        assert_eq!(s.passer().await.unwrap().prises, 0);
        echoir(&b, b.c.dossier).await;
    }
    // Troisième échec : abandon, plus aucune reprise.
    assert_eq!(s.passer().await.unwrap().erreurs, 1);
    let (etat, issue, _, _) = surveillance(&b, b.c.dossier).await;
    assert_eq!(
        (etat.as_str(), issue.as_deref()),
        ("terminee", Some("abandon"))
    );
    assert_eq!(s.passer().await.unwrap().prises, 0);
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (0, 0)
    );
}

#[tokio::test]
async fn une_surveillance_aboutie_remet_ses_echecs_a_zero() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 1, jour(-3)).await;
    planifier(&b, b.c.dossier).await;
    sqlx::query(
        "UPDATE tache SET tentatives = 5 WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    surveillant(&b).passer().await.unwrap();
    let (etat, issue, tentatives, _) = surveillance(&b, b.c.dossier).await;
    assert_eq!(
        (etat.as_str(), issue.as_deref(), tentatives),
        ("en_attente", Some("surveillee"), 0)
    );
}

#[tokio::test]
async fn la_surveillance_continue_tant_qu_un_horodatage_attend() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    // Rien à surveiller, mais une validation attend son horodatage : une ligne de tiers validée
    // ensuite ne créerait pas d'autre tâche d'horodatage, donc ne replanifierait rien.
    sqlx::query(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'horodatage', 'quotidien', $2, $3, 'en_attente', now(), now() + interval '1 day')",
    )
    .bind(Uuid::new_v4())
    .bind(b.c.cabinet.uuid())
    .bind(b.c.autre_dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    let s = surveillant(&b);
    assert_eq!(s.passer().await.unwrap().prises, 1);
    let (etat, issue, _, _) = surveillance(&b, b.c.autre_dossier).await;
    assert_eq!(
        (etat.as_str(), issue.as_deref()),
        ("en_attente", Some("surveillee"))
    );
    // L'horodatage fait, plus rien n'attend : la surveillance se termine.
    sqlx::query(
        "UPDATE tache SET etat = 'terminee', termine_le = now() \
         WHERE nature = 'horodatage' AND dossier_cible = $1",
    )
    .bind(b.c.autre_dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    echoir(&b, b.c.autre_dossier).await;
    s.passer().await.unwrap();
    let (etat, issue, _, _) = surveillance(&b, b.c.autre_dossier).await;
    assert_eq!(
        (etat.as_str(), issue.as_deref()),
        ("terminee", Some("sans_objet"))
    );
}

async fn surveillances(b: &Banc, dossier: IdDossier) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*) FILTER (WHERE etat <> 'terminee'), count(*) FROM tache \
         WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap()
}

#[tokio::test]
async fn ouvrir_un_dossier_existant_amorce_sa_surveillance_une_seule_fois() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    let chemin = format!("/api/cabinets/{}/dossiers/{}", b.c.cabinet, b.c.dossier);
    // Deux lectures concurrentes par des membres autorisés : une seule surveillance.
    let (r1, r2) = tokio::join!(
        commun::serveur::lire(&b.routeur, &chemin, Some(b.c.administrateur)),
        commun::serveur::lire(&b.routeur, &chemin, Some(b.c.collaborateur)),
    );
    assert_eq!(
        (r1.statut.as_u16(), r2.statut.as_u16()),
        (200, 200),
        "{}",
        r2.texte()
    );
    assert_eq!(surveillances(&b, b.c.dossier).await, (1, 1));
    // L'autre dossier, non lu, n'est pas planifié (aucune énumération).
    assert_eq!(surveillances(&b, b.c.autre_dossier).await, (0, 0));
    // Terminée récemment : une nouvelle lecture ne replanifie pas avant l'intervalle.
    vider_la_file(&b.env.admin).await;
    commun::serveur::lire(&b.routeur, &chemin, Some(b.c.administrateur)).await;
    assert_eq!(surveillances(&b, b.c.dossier).await, (0, 1));
    sqlx::query(
        "UPDATE tache SET cree_le = cree_le - interval '25 hours', \
                          termine_le = termine_le - interval '25 hours' \
         WHERE nature = 'surveillance' AND dossier_cible = $1",
    )
    .bind(b.c.dossier.uuid())
    .execute(&b.env.admin)
    .await
    .unwrap();
    commun::serveur::lire(&b.routeur, &chemin, Some(b.c.administrateur)).await;
    assert_eq!(surveillances(&b, b.c.dossier).await, (1, 2));
    // Un membre d'un autre cabinet : 404, rien de planifié.
    let autre = banc().await;
    let chemin = format!(
        "/api/cabinets/{}/dossiers/{}",
        b.c.cabinet, b.c.autre_dossier
    );
    let r = commun::serveur::lire(&b.routeur, &chemin, Some(autre.c.administrateur)).await;
    assert_eq!(r.statut.as_u16(), 404);
    assert_eq!(surveillances(&b, b.c.autre_dossier).await, (0, 0));
}

#[tokio::test]
async fn deux_constats_concurrents_ne_creent_qu_une_alerte() {
    let _verrou = FILE.lock().await;
    let b = banc().await;
    vider_la_file(&b.env.admin).await;
    lignes_echues(&b, b.c.dossier, 50, jour(-3)).await;
    let (premier, second) = tokio::join!(constat(&b, b.c.dossier), constat(&b, b.c.dossier));
    assert_eq!(premier.creees.len() + second.creees.len(), 1);
    assert_eq!(
        alertes(&b.env.admin, b.c.dossier, S::EcheanceEnRetard).await,
        (1, 1)
    );
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_dossier WHERE dossier_id = $1 \
         AND contenu LIKE '%SignalerAlerte%'",
    )
    .bind(b.c.dossier.uuid())
    .fetch_one(&b.env.admin)
    .await
    .unwrap();
    assert_eq!(audit, 1);
    // Deux surveillants : la surveillance n'est prise qu'une fois (`SKIP LOCKED`).
    vider_la_file(&b.env.admin).await;
    planifier(&b, b.c.dossier).await;
    let (s1, s2) = (surveillant(&b), surveillant(&b));
    let (un, deux) = tokio::join!(s1.passer(), s2.passer());
    assert_eq!(un.unwrap().prises + deux.unwrap().prises, 1);
}
