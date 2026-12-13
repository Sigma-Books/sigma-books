//! Audit de l'agent IA, format `audit v2` (L4 PR 5b ; ADR 0037 point 3 ; `docs/integrite/audit-v2.md`).
//!
//! L'entrée d'une action de l'IA s'écrit sous le rôle `sigma_ia`, dans la transaction de travail ;
//! elle se chaîne à l'entrée précédente (v1), se consulte, se vérifie et s'exporte avec l'en-tête
//! `export-audit v2` ; le vérificateur hors ligne la lit. Un export sans entrée v2 garde l'en-tête
//! v1 (`tests/audit.rs`). Aucun pipeline n'écrit encore cette entrée : ces tests appellent la
//! fonction d'inscription directement.
#![cfg(feature = "tests-postgres")]
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod commun;

use api::base::acteur_ia::{FonctionTechnique, utilisateur_technique};
use api::base::audit::PorteeAudit;
use api::base::{ContexteTenant, IdDossier, IdUtilisateur, ouvrir_transaction};
use api::serveur::audit::{Trace, inscrire_traces_ia};
use api::serveur::{Reglages, routeur};
use authz::{
    ActionIa, Autorisation, IdAgentIa, IdCabinet as IdCabinetAuthz, IdDossier as IdDossierAuthz,
};
use axum::http::StatusCode;
use commun::serveur::{ORIGINE, application_base, envoyer, lire};
use commun::{CabinetTest, ROLE_IA, code_sql, creer_cabinet, env, pool_sous_role};
use integrite::audit::{AttentesAudit, verifier_export_audit};
use time::OffsetDateTime;
use uuid::Uuid;

fn verdict(
    ia: IdUtilisateur,
    action: ActionIa,
    c: &CabinetTest,
    dossier: IdDossier,
) -> authz::Verdict {
    let cabinet = IdCabinetAuthz::new(c.cabinet.uuid()).unwrap();
    Autorisation::charger().unwrap().verdict_agent_ia(
        IdAgentIa::new(ia.uuid()).unwrap(),
        action,
        IdDossierAuthz::new(dossier.uuid()).unwrap(),
        cabinet,
        cabinet,
    )
}

#[tokio::test]
async fn l_ia_ecrit_une_entree_v2_qui_se_consulte_se_verifie_et_s_exporte() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet audit IA").await;
    let routeur = routeur(&application_base(&env, Reglages::new(ORIGINE.to_owned())));
    // Une première entrée (v1) : la création du dossier, par l'administrateur.
    let reponse = envoyer(
        &routeur,
        &format!("/api/cabinets/{}/dossiers", c.cabinet),
        Some(c.administrateur),
        &commun::referentiel::corps_creation("Dossier IA"),
        None,
    )
    .await;
    assert_eq!(reponse.statut, StatusCode::CREATED, "{}", reponse.texte());
    let dossier =
        IdDossier::depuis_uuid(Uuid::parse_str(reponse.json()["id"].as_str().unwrap()).unwrap());

    // L'IA inscrit deux actions, sous son rôle, dans une seule transaction.
    let ia = utilisateur_technique(&env.application, FonctionTechnique::Ia)
        .await
        .unwrap()
        .unwrap();
    let tache = Uuid::new_v4();
    let brouillon = Uuid::new_v4();
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let mut tx = ouvrir_transaction(&pool_ia, ContexteTenant::dossier(c.cabinet, dossier, ia))
        .await
        .unwrap();
    let mut lecture = Trace::new(PorteeAudit::Dossier(dossier), "dossier", dossier.uuid());
    lecture.donnees.push(("pieces", "3".to_owned()));
    let mut ecriture = Trace::new(PorteeAudit::Dossier(dossier), "brouillon", brouillon);
    ecriture.donnees.push(("confiance", "moyen".to_owned()));
    for (action, trace) in [
        (ActionIa::LireContexteImputation, lecture),
        (ActionIa::ProposerAuBrouillard, ecriture),
    ] {
        let v = verdict(ia, action, &c, dossier);
        inscrire_traces_ia(
            &mut tx,
            ia,
            tache,
            action,
            &v,
            OffsetDateTime::now_utc(),
            vec![trace],
        )
        .await
        .unwrap();
    }
    tx.confirmer().await.unwrap();

    // Consultation : l'acteur est l'utilisateur technique, avec sa tâche, sans rôle.
    let chemin = format!("/api/cabinets/{}/dossiers/{dossier}/audit", c.cabinet);
    let reponse = lire(
        &routeur,
        &format!("{chemin}?limite=100"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(reponse.statut, StatusCode::OK, "{}", reponse.texte());
    let entrees = reponse.json()["entrees"].as_array().unwrap().clone();
    assert_eq!(entrees.len(), 3, "création, lecture, écriture");
    assert_eq!(entrees[0]["role"].as_str(), Some("administrateur"));
    for e in &entrees[1..] {
        assert_eq!(e["acteur"].as_str(), Some(ia.to_string().as_str()));
        assert_eq!(e["acteur_nom"].as_str(), Some("Assistant IA"));
        assert_eq!(e["tache"].as_str(), Some(tache.to_string().as_str()));
        assert!(e["role"].is_null() && e["reauthentification"].is_null());
    }
    assert_eq!(
        entrees[1]["action"].as_str(),
        Some("LireContexteImputation")
    );
    assert_eq!(entrees[2]["action"].as_str(), Some("ProposerAuBrouillard"));

    // Vérification de la chaîne mêlant v1 et v2.
    let reponse = lire(
        &routeur,
        &format!("{chemin}/verification"),
        Some(c.administrateur),
    )
    .await;
    assert_eq!(reponse.json()["integre"], true, "{}", reponse.texte());
    assert_eq!(reponse.json()["nombre"], 3);

    // Export : l'en-tête v2 apparaît parce qu'une entrée est au format v2 ; l'annexe nomme l'IA ;
    // le vérificateur hors ligne le lit.
    let reponse = envoyer(
        &routeur,
        &format!("{chemin}/export"),
        Some(c.administrateur),
        "",
        None,
    )
    .await;
    assert_eq!(reponse.statut, StatusCode::OK, "{}", reponse.texte());
    let texte = reponse.texte();
    assert!(
        texte.starts_with("sigma-books export-audit v2\n"),
        "{texte}"
    );
    assert!(texte.contains("audit v2\n"), "{texte}");
    assert!(
        texte.contains(&format!("acteur={ia}\nnom=Assistant IA\n")),
        "{texte}"
    );
    let rapport = verifier_export_audit(texte.as_bytes(), &AttentesAudit::default()).unwrap();
    assert!(rapport.est_integre(), "{rapport}");
    assert_eq!(rapport.chaine.nombre, 3);
}

async fn ecrire(
    tx: &mut api::base::TransactionTenant,
    ia: IdUtilisateur,
    tache: Uuid,
    verdict: &authz::Verdict,
    traces: Vec<Trace>,
) -> Result<(), api::serveur::erreur::ErreurApi> {
    inscrire_traces_ia(
        tx,
        ia,
        tache,
        ActionIa::ProposerAuBrouillard,
        verdict,
        OffsetDateTime::now_utc(),
        traces,
    )
    .await
}

#[tokio::test]
async fn l_ia_n_inscrit_ni_decision_refusee_ni_trace_du_cabinet() {
    let env = env().await;
    let c = creer_cabinet(&env.admin, "Cabinet audit IA refus").await;
    let ia = utilisateur_technique(&env.application, FonctionTechnique::Ia)
        .await
        .unwrap()
        .unwrap();
    let pool_ia = pool_sous_role(ROLE_IA).await;
    let tache = Uuid::new_v4();
    // Décision refusée : le dossier est d'un autre cabinet que celui de la tâche.
    let autre = creer_cabinet(&env.admin, "Autre cabinet").await;
    let refuse = Autorisation::charger().unwrap().verdict_agent_ia(
        IdAgentIa::new(ia.uuid()).unwrap(),
        ActionIa::ProposerAuBrouillard,
        IdDossierAuthz::new(c.dossier.uuid()).unwrap(),
        IdCabinetAuthz::new(c.cabinet.uuid()).unwrap(),
        IdCabinetAuthz::new(autre.cabinet.uuid()).unwrap(),
    );
    let accepte = verdict(ia, ActionIa::ProposerAuBrouillard, &c, c.dossier);
    let trace = || Trace::new(PorteeAudit::Dossier(c.dossier), "dossier", c.dossier.uuid());
    let mut tx = ouvrir_transaction(&pool_ia, ContexteTenant::dossier(c.cabinet, c.dossier, ia))
        .await
        .unwrap();
    assert!(
        ecrire(&mut tx, ia, tache, &refuse, vec![trace()])
            .await
            .is_err()
    );
    // Trace du cabinet : refusée par le code (et le rôle n'a aucun droit sur l'audit du cabinet).
    let du_cabinet = Trace::new(PorteeAudit::Cabinet, "cabinet", c.cabinet.uuid());
    assert!(
        ecrire(&mut tx, ia, tache, &accepte, vec![du_cabinet])
            .await
            .is_err()
    );
    tx.annuler().await.unwrap();
    let mut conn = pool_ia.begin().await.unwrap();
    sqlx::query("SELECT set_config('sigma.cabinet', $1, true)")
        .bind(c.cabinet.to_string())
        .execute(&mut *conn)
        .await
        .unwrap();
    let e = sqlx::query("INSERT INTO audit_cabinet (cabinet_id, rang, contenu, empreinte) VALUES ($1, 1, 'x', decode(repeat('00', 32), 'hex'))")
        .bind(c.cabinet.uuid())
        .execute(&mut *conn)
        .await
        .unwrap_err();
    assert_eq!(code_sql(&e).as_deref(), Some("42501"));
}
