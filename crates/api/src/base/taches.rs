//! File de tâches de l'instance (L2-30, PR 15a ; migration `0400_horodatage.sql` ; ADR 0010).
//!
//! Deux accès, sous deux contextes de RLS distincts :
//! - **tenant** ([`planifier_horodatage`], [`notifier`]) : dans la transaction d'une action d'un
//!   cabinet ou d'un dossier. La ligne est créée avec elle : elle n'existe que si l'action est
//!   validée (une alerte d'export ne part jamais pour un export refusé) ;
//! - **travailleur** ([`TransactionTravailleur`]) : sans cabinet en contexte, avec le réglage
//!   `sigma.travail = 'file'`, que seule cette transaction pose. Il prend les tâches échues, les
//!   termine, signale les retards et purge. Le travail lui-même (lecture de la chaîne, appel à
//!   l'autorité) se fait dans une transaction de tenant ordinaire, jamais sous ce contexte.
//!
//! Les instants des tâches créées par un tenant sont ceux de l'horloge de la base (`now()`), ceux
//! du travailleur viennent de l'horloge de l'application (injectable en test).
//!
//! Alertes de L3 (PR 15, migration `0590`) : nature `surveillance` (une par dossier,
//! [`planifier_surveillance`], [`TransactionTravailleur::planifier_surveillances`]) et alertes de
//! dossier ([`signaler_alerte_dossier`], [`TransactionTravailleur::resoudre_alertes`]), traitées
//! par [`crate::alertes`].

use sqlx::postgres::PgConnection;
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, TransactionTenant};

/// Déclencheur d'une tâche d'horodatage (sujet de la tâche).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SujetHorodatage {
    /// Passage quotidien : planifié par une validation, pour le début du jour suivant (UTC).
    Quotidien,
    /// Verrouillage d'une période : le jour même.
    Verrouillage,
    /// Clôture : le jour même.
    Cloture,
}

impl SujetHorodatage {
    /// Nom stocké.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Quotidien => "quotidien",
            Self::Verrouillage => "verrouillage",
            Self::Cloture => "cloture",
        }
    }

    /// Relit un nom stocké.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        [Self::Quotidien, Self::Verrouillage, Self::Cloture]
            .into_iter()
            .find(|s| s.nom() == nom)
    }
}

/// Sujet d'une notification à l'administrateur (envoyée par le courriel de la PR 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SujetNotification {
    /// Export de l'audit du cabinet (#157).
    ExportAuditCabinet,
    /// Export de l'audit d'un dossier (#157).
    ExportAuditDossier,
    /// Export d'intégrité d'un dossier.
    ExportIntegrite,
    /// Aucun jeton depuis plus de 24 h pour une chaîne qui a changé (F6.2).
    RetardHorodatage,
    /// Témoin à remettre au cabinet après un verrouillage ou une clôture (question 9b).
    Temoin,
    /// Réinitialisation de l'accès d'un membre demandée (ADR 0012) ; objet : le membre.
    ReinitialisationDemandee,
    /// Réinitialisation annulée par un administrateur ou par le membre ; objet : le membre.
    ReinitialisationAnnulee,
    /// Lien de réinitialisation utilisé : facteurs retirés ; objet : le membre.
    ReinitialisationAboutie,
    /// Droits modifiés ou membre arrivé dans le cabinet (question 10a) ; objet : le membre.
    DroitsModifies,
    /// Séparation des tâches désactivée (Q5.3).
    SeparationDesactivee,
    /// Connexion par la méthode de secours (ADR 0012) ; objet : l'utilisateur.
    ConnexionSecours,
    /// Code de récupération utilisé (ADR 0012, F1.12) ; objet : l'utilisateur.
    CodeRecuperationUtilise,
    /// Coordonnée bancaire d'un tiers ajoutée, modifiée ou retirée (ADR 0031 point 3, F1.26) ;
    /// dossier : celui du tiers. Aucune donnée du tiers.
    CoordonneesBancairesTiers,
    // Alertes de dossier de L3 (PR 15, migration `0590`, ADR 0025 amendé le 2026-11-30) :
    // constatées par la surveillance du dossier ([`crate::alertes`]), une seule non terminée par
    // dossier et par sujet, destinataires établis par Cedar à l'envoi.
    /// Ligne de tiers non soldée dont l'échéance effective est dépassée (ADR 0033).
    EcheanceEnRetard,
    /// Compte de trésorerie sans état de rapprochement figé pour un mois échu (B3).
    EtatRapprochementAbsent,
    /// Caisse ou portefeuille au solde créditeur (D2).
    TresorerieSoldeCrediteur,
    /// Caisse au-delà du plafond fixé par le dossier (D2).
    CaissePlafondDepasse,
    /// Compte de virements internes (585) au solde non nul (spec §9.3).
    VirementInterneNonSolde,
    /// Relevé importé aux soldes ambigus, non couvert par un état figé (ADR 0034 point 7).
    ReleveSoldesAmbigus,
    /// Lignes de relevé d'un mois échu non entièrement pointées.
    ReleveLignesEnAttente,
    /// Pointage pris dans un état figé puis rompu, sans nouvel état à la même date (ADR 0034).
    PointageFigeRompu,
    /// Pièce déposée mise en quarantaine par l'analyse (antivirus, F4.7, B'5) ; dossier : celui de
    /// la pièce. Aucune donnée de la pièce : l'administrateur la consulte dans l'application. Une
    /// seule non terminée par dossier (index unique de `0692`).
    PieceEnQuarantaine,
    /// Règle d'imputation suspendue automatiquement (corrigée au-delà du seuil du dossier, spec §8.8,
    /// ADR 0041 point 4) ; dossier : celui de la règle. Aucune donnée de la règle (le critère peut
    /// porter un nom de tiers). Une seule non terminée par dossier (index unique de `0695`).
    RegleSuspendue,
}

impl SujetNotification {
    /// Nom stocké.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::ExportAuditCabinet => "export_audit_cabinet",
            Self::ExportAuditDossier => "export_audit_dossier",
            Self::ExportIntegrite => "export_integrite",
            Self::RetardHorodatage => "retard_horodatage",
            Self::Temoin => "temoin",
            Self::ReinitialisationDemandee => "reinitialisation_demandee",
            Self::ReinitialisationAnnulee => "reinitialisation_annulee",
            Self::ReinitialisationAboutie => "reinitialisation_aboutie",
            Self::DroitsModifies => "droits_modifies",
            Self::SeparationDesactivee => "separation_desactivee",
            Self::ConnexionSecours => "connexion_secours",
            Self::CodeRecuperationUtilise => "code_recuperation_utilise",
            Self::CoordonneesBancairesTiers => "coordonnees_bancaires_tiers",
            Self::EcheanceEnRetard => "echeance_en_retard",
            Self::EtatRapprochementAbsent => "etat_rapprochement_absent",
            Self::TresorerieSoldeCrediteur => "tresorerie_solde_crediteur",
            Self::CaissePlafondDepasse => "caisse_plafond_depasse",
            Self::VirementInterneNonSolde => "virement_interne_non_solde",
            Self::ReleveSoldesAmbigus => "releve_soldes_ambigus",
            Self::ReleveLignesEnAttente => "releve_lignes_en_attente",
            Self::PointageFigeRompu => "pointage_fige_rompu",
            Self::PieceEnQuarantaine => "piece_en_quarantaine",
            Self::RegleSuspendue => "regle_suspendue",
        }
    }

    /// Alertes de dossier de L3, constatées par la surveillance (ordre de constat).
    pub const DOSSIER_L3: [Self; 8] = [
        Self::EcheanceEnRetard,
        Self::EtatRapprochementAbsent,
        Self::TresorerieSoldeCrediteur,
        Self::CaissePlafondDepasse,
        Self::VirementInterneNonSolde,
        Self::ReleveSoldesAmbigus,
        Self::ReleveLignesEnAttente,
        Self::PointageFigeRompu,
    ];

    /// Vrai pour une alerte de dossier de L3 : destinataires par Cedar, plafond par dossier.
    #[must_use]
    pub fn est_alerte_de_dossier_l3(self) -> bool {
        Self::DOSSIER_L3.contains(&self)
    }

    /// Tous les sujets.
    pub const TOUS: [Self; 23] = [
        Self::ExportAuditCabinet,
        Self::ExportAuditDossier,
        Self::ExportIntegrite,
        Self::RetardHorodatage,
        Self::Temoin,
        Self::ReinitialisationDemandee,
        Self::ReinitialisationAnnulee,
        Self::ReinitialisationAboutie,
        Self::DroitsModifies,
        Self::SeparationDesactivee,
        Self::ConnexionSecours,
        Self::CodeRecuperationUtilise,
        Self::CoordonneesBancairesTiers,
        Self::EcheanceEnRetard,
        Self::EtatRapprochementAbsent,
        Self::TresorerieSoldeCrediteur,
        Self::CaissePlafondDepasse,
        Self::VirementInterneNonSolde,
        Self::ReleveSoldesAmbigus,
        Self::ReleveLignesEnAttente,
        Self::PointageFigeRompu,
        Self::PieceEnQuarantaine,
        Self::RegleSuspendue,
    ];

    /// Relit un nom stocké.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        Self::TOUS.into_iter().find(|s| s.nom() == nom)
    }
}

/// Planifie une tâche d'horodatage du dossier du contexte, dans la transaction de l'appelant.
/// Une tâche non terminée du même sujet existe déjà : rien n'est ajouté (`false`).
///
/// Quotidien : échéance au début du jour suivant (UTC) ; verrouillage et clôture : tout de suite.
/// Les échéances se calculent sur `maintenant`, l'horloge **de l'application** (injectable), la
/// même que celle avec laquelle le travailleur prend les tâches échues
/// ([`TransactionTravailleur::prendre_echues`]) : l'horloge de la base (`now()`) donnerait des
/// échéances sur un autre axe du temps (un test à horloge figée voyait le jeton quotidien échu
/// dès que l'horloge de l'application dépassait minuit UTC avant celle de la base).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn planifier_horodatage(
    tx: &mut TransactionTenant,
    sujet: SujetHorodatage,
    maintenant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("tâche d'horodatage hors d'un dossier"))?;
    let cabinet = tx.contexte().id_cabinet();
    let echeance = if sujet == SujetHorodatage::Quotidien {
        maintenant
            .to_offset(time::UtcOffset::UTC)
            .date()
            .next_day()
            .ok_or(ErreurBase::Donnee("échéance quotidienne hors plage"))?
            .midnight()
            .assume_utc()
    } else {
        maintenant
    };
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'horodatage', $2, $3, $4, 'en_attente', now(), $5) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        sujet.nom(),
        cabinet.uuid(),
        dossier.uuid(),
        echeance,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Crée une notification pour l'administrateur du cabinet du contexte, dans la transaction de
/// l'action qui la motive. Le dossier est celui du contexte, s'il y en a un. Elle attend le
/// courriel de la PR 9 (`en_attente`).
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn notifier(
    tx: &mut TransactionTenant,
    sujet: SujetNotification,
    acteur: Option<Uuid>,
) -> Result<(), ErreurBase> {
    alerter(tx, sujet, acteur, None).await
}

/// Comme [`notifier`], avec l'utilisateur **concerné** par l'alerte (`objet`) : le membre dont
/// les droits changent, dont l'accès est réinitialisé, qui se connecte par le secours. Aucune
/// autre donnée : le courriel est composé à l'envoi, par le travailleur.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn alerter(
    tx: &mut TransactionTenant,
    sujet: SujetNotification,
    acteur: Option<Uuid>,
    concerne: Option<Uuid>,
) -> Result<(), ErreurBase> {
    let cabinet = tx.contexte().id_cabinet().uuid();
    let dossier = tx.contexte().id_dossier().map(super::IdDossier::uuid);
    sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, acteur_cible, objet, \
                            etat, cree_le, prochaine_tentative) \
         VALUES ($1, 'notification', $2, $3, $4, $5, $6, 'en_attente', now(), now()) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        sujet.nom(),
        cabinet,
        dossier,
        acteur,
        concerne,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Planifie la **surveillance** du dossier du contexte (alertes de L3, [`crate::alertes`]), due
/// tout de suite, dans la transaction de l'action qui la motive (création d'un compte de
/// trésorerie). Une surveillance non terminée existe déjà : rien n'est ajouté (`false`).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn planifier_surveillance(tx: &mut TransactionTenant) -> Result<bool, ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("surveillance hors d'un dossier"))?;
    let cabinet = tx.contexte().id_cabinet();
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'surveillance', 'dossier', $2, $3, 'en_attente', now(), now()) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Planifie le passage de l'**application automatique du lettrage** sur le dossier du contexte
/// (ADR 0034, amendement du 2026-12-08), due tout de suite, dans la transaction de l'événement
/// qui la motive (fin d'un import de relevé, validation d'une écriture touchant un compte
/// lettrable). Rien n'est ajouté (`false`) si le paramètre du dossier n'autorise pas
/// l'application automatique (dernière version de `regle_lettrage`, désactivé par défaut) ou si
/// une tâche est déjà **en attente** pour ce dossier (index unique de `0596` ; une tâche en cours
/// n'empêche pas d'en planifier une autre). Aucun parcours des dossiers (ADR 0022 point 3).
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn planifier_lettrage_automatique(
    tx: &mut TransactionTenant,
) -> Result<bool, ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("lettrage automatique hors d'un dossier"))?;
    let cabinet = tx.contexte().id_cabinet();
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         SELECT $1, 'lettrage', 'evenement', $2::uuid, $3::uuid, 'en_attente', now(), now() \
         WHERE COALESCE((SELECT r.application_automatique FROM regle_lettrage r \
                          WHERE r.cabinet_id = $2 AND r.dossier_id = $3 \
                          ORDER BY r.version DESC LIMIT 1), false) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// **Amorçage** de la surveillance du dossier du contexte, à la lecture du dossier par un membre
/// autorisé : planifiée tout de suite si aucune surveillance n'est en cours et si aucune n'a été
/// créée ni terminée depuis `intervalle`. Couvre les dossiers existants sans validation récente,
/// **sans** énumérer les dossiers (le seul dossier de la requête, sous sa RLS). Deux lectures
/// concurrentes ne planifient qu'une surveillance (index unique de `0590`). Rend vrai si une
/// surveillance a été planifiée.
///
/// # Errors
/// Contexte sans dossier, erreur de PostgreSQL.
pub async fn amorcer_surveillance(
    tx: &mut TransactionTenant,
    intervalle: time::Duration,
) -> Result<bool, ErreurBase> {
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("surveillance hors d'un dossier"))?;
    let cabinet = tx.contexte().id_cabinet();
    #[allow(clippy::cast_precision_loss)] // Secondes d'un intervalle de quelques jours au plus.
    let secondes = intervalle.whole_seconds() as f64;
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         SELECT $1, 'surveillance', 'dossier', $2, $3, 'en_attente', now(), now() \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM tache s \
             WHERE s.nature = 'surveillance' AND s.cabinet_cible = $2 AND s.dossier_cible = $3 \
               AND (s.etat <> 'terminee' \
                    OR GREATEST(s.cree_le, s.termine_le) > now() - make_interval(secs => $4))) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
        secondes,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Crée l'alerte de dossier de L3 `sujet` pour le dossier du contexte, dans la transaction de la
/// surveillance qui l'a constatée, **sauf** si une alerte du même sujet n'est pas terminée
/// (index unique de `0590`) ou a été créée depuis moins de `rappel` (ADR 0025 amendé : une alerte
/// par dossier et par sujet et par période de rappel, quel que soit l'état de la précédente).
/// Rend l'identifiant de l'alerte créée.
///
/// # Errors
/// Contexte sans dossier, sujet qui n'est pas une alerte de dossier de L3, erreur de PostgreSQL.
pub async fn signaler_alerte_dossier(
    tx: &mut TransactionTenant,
    sujet: SujetNotification,
    instant: OffsetDateTime,
    rappel: time::Duration,
) -> Result<Option<Uuid>, ErreurBase> {
    if !sujet.est_alerte_de_dossier_l3() {
        return Err(ErreurBase::Donnee("sujet d'alerte de dossier inconnu"));
    }
    let dossier = tx
        .contexte()
        .id_dossier()
        .ok_or(ErreurBase::Donnee("alerte de dossier hors d'un dossier"))?;
    let cabinet = tx.contexte().id_cabinet();
    Ok(sqlx::query_scalar!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                            prochaine_tentative) \
         SELECT $1, 'notification', $2, $3, $4, 'en_attente', $5, $5 \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM tache t \
             WHERE t.nature = 'notification' AND t.sujet = $2 \
               AND t.cabinet_cible = $3 AND t.dossier_cible = $4 AND t.cree_le > $6) \
         ON CONFLICT DO NOTHING \
         RETURNING id",
        Uuid::new_v4(),
        sujet.nom(),
        cabinet.uuid(),
        dossier.uuid(),
        instant,
        instant - rappel,
    )
    .fetch_optional(tx.connexion())
    .await?)
}

/// Sujet d'un courriel de la file : le lien à remettre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SujetCourriel {
    /// Lien d'invitation (24 h).
    Invitation,
    /// Lien de réinitialisation d'accès (1 h), émis au terme du délai de 24 h.
    Reinitialisation,
}

impl SujetCourriel {
    /// Nom stocké.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Invitation => "invitation",
            Self::Reinitialisation => "reinitialisation",
        }
    }

    /// Relit un nom stocké.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        [Self::Invitation, Self::Reinitialisation]
            .into_iter()
            .find(|s| s.nom() == nom)
    }
}

/// Planifie l'envoi du lien d'une invitation ou d'une réinitialisation du cabinet du contexte,
/// dans la transaction de l'action : le courriel n'existe que si l'action est validée. `echeance` :
/// instant de l'envoi (`None` : tout de suite). Un envoi non terminé du même objet existe déjà :
/// rien n'est ajouté (`false`). Aucun courriel, aucun nom, aucun lien n'est écrit ici.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn planifier_courriel(
    tx: &mut TransactionTenant,
    sujet: SujetCourriel,
    objet: Uuid,
    echeance: Option<OffsetDateTime>,
) -> Result<bool, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet().uuid();
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, objet, etat, cree_le, \
                            prochaine_tentative) \
         VALUES ($1, 'courriel', $2, $3, $4, 'en_attente', now(), COALESCE($5, now())) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        sujet.nom(),
        cabinet,
        objet,
        echeance,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Plafond d'envois de lien d'invitation par adresse et par cabinet sur 24 heures (création et
/// renvois) : un administrateur, ou un compte détourné, ne fait pas de la messagerie de
/// l'instance un relais de harcèlement (ADR 0024, §7).
pub const INVITATIONS_MAX_PAR_ADRESSE_24H: i64 = 3;
/// Plafond d'envois de lien d'invitation par cabinet sur 24 heures.
pub const INVITATIONS_MAX_PAR_CABINET_24H: i64 = 100;

/// Plafonds atteints pour une invitation : par adresse, ou par cabinet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlafondInvitation {
    /// Trop d'envois vers cette adresse.
    Adresse,
    /// Trop d'envois depuis ce cabinet.
    Cabinet,
}

/// Vérifie les plafonds d'envoi de lien d'invitation du cabinet du contexte sur 24 heures, pour
/// l'adresse (déjà normalisée) donnée. Compte les tâches d'envoi, quel que soit leur état.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn plafond_invitation(
    tx: &mut TransactionTenant,
    courriel: &str,
) -> Result<Option<PlafondInvitation>, ErreurBase> {
    let cabinet = tx.contexte().id_cabinet().uuid();
    let par_cabinet = sqlx::query_scalar!(
        "SELECT count(*) AS \"n!\" FROM tache \
         WHERE cabinet_cible = $1 AND nature = 'courriel' AND sujet = 'invitation' \
           AND cree_le > now() - interval '24 hours'",
        cabinet,
    )
    .fetch_one(tx.connexion())
    .await?;
    if par_cabinet >= INVITATIONS_MAX_PAR_CABINET_24H {
        return Ok(Some(PlafondInvitation::Cabinet));
    }
    let par_adresse = sqlx::query_scalar!(
        "SELECT count(*) AS \"n!\" FROM tache t \
         JOIN invitation i ON i.cabinet_id = t.cabinet_cible AND i.id = t.objet \
         WHERE t.cabinet_cible = $1 AND t.nature = 'courriel' AND t.sujet = 'invitation' \
           AND lower(i.courriel) = $2 AND t.cree_le > now() - interval '24 hours'",
        cabinet,
        courriel,
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok((par_adresse >= INVITATIONS_MAX_PAR_ADRESSE_24H).then_some(PlafondInvitation::Adresse))
}

/// Envoi de courriel pris par le travailleur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CourrielPris {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet.
    pub cabinet: Uuid,
    /// Sujet.
    pub sujet: SujetCourriel,
    /// Invitation ou réinitialisation visée.
    pub objet: Uuid,
    /// Tentatives déjà faites (celle-ci non comprise).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
}

/// Notification prise par le travailleur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationPrise {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet.
    pub cabinet: Uuid,
    /// Dossier concerné, s'il y en a un.
    pub dossier: Option<Uuid>,
    /// Sujet.
    pub sujet: SujetNotification,
    /// Utilisateur concerné par l'alerte, s'il y en a un.
    pub concerne: Option<Uuid>,
    /// Tentatives déjà faites (celle-ci non comprise).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
}

/// Tâche d'horodatage prise par le travailleur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TachePrise {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet visé.
    pub cabinet: Uuid,
    /// Dossier visé.
    pub dossier: Uuid,
    /// Déclencheur.
    pub sujet: SujetHorodatage,
    /// Tentatives déjà faites (celle-ci non comprise).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
}

/// Surveillance d'un dossier, ou passage de lettrage automatique d'un dossier, pris par le
/// travailleur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurveillancePrise {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet visé.
    pub cabinet: Uuid,
    /// Dossier visé.
    pub dossier: Uuid,
    /// Échecs consécutifs déjà subis (cette prise non comprise) : remis à zéro par une
    /// surveillance aboutie ([`TransactionTravailleur::replanifier`]).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
}

/// Analyse d'une pièce prise par le superviseur du bac à sable (L4, ADR 0039 point 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnalysePrise {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet visé.
    pub cabinet: Uuid,
    /// Dossier visé.
    pub dossier: Uuid,
    /// Pièce à analyser.
    pub piece: Uuid,
    /// Échecs déjà subis (cette prise non comprise).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
}

/// Étape du pipeline d'extraction d'une pièce analysée (L4, PR 8 ; ADR 0039 point 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NatureEtape {
    /// Type de document et qualité de lecture.
    Classification,
    /// Champs structurés et contrôles déterministes.
    Extraction,
    /// Proposition au brouillard.
    Proposition,
}

impl NatureEtape {
    /// Valeur de la colonne `nature`.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Classification => "classification",
            Self::Extraction => "extraction",
            Self::Proposition => "proposition",
        }
    }
}

/// Crée la tâche d'étape de la pièce, due tout de suite, dans la transaction de l'appelant : elle
/// n'existe que si la transition qui la précède est validée. Une tâche non terminée de la même
/// étape et de la même pièce existe déjà : rien n'est ajouté (`false`, index unique de `0620`). La
/// tâche ne porte que des identifiants.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn planifier_etape(
    tx: &mut TransactionTenant,
    nature: NatureEtape,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "tâche d'étape hors du contexte d'un dossier",
    ))?;
    let cabinet = c.id_cabinet();
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, \
                            cree_le, prochaine_tentative) \
         VALUES ($1, $2, 'piece', $3, $4, $5, 'en_attente', now(), now()) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        nature.nom(),
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Passage de lettrage automatique d'un dossier pris par le travailleur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LettragePris {
    /// Identifiant de la tâche.
    pub id: Uuid,
    /// Cabinet visé.
    pub cabinet: Uuid,
    /// Dossier visé.
    pub dossier: Uuid,
    /// Échecs consécutifs déjà subis (cette prise non comprise).
    pub tentatives: i32,
    /// Jeton de cette prise : lui seul termine ou reporte la tâche.
    pub prise: Uuid,
    /// Reprise d'un passage arrêté (sinon : passage depuis le début, déclenché par un événement).
    pub reprise: bool,
    /// Curseur d'une reprise : compte et, s'il y en a un, groupe après lequel reprendre.
    pub curseur: Option<(Uuid, Option<String>)>,
}

/// Transaction du travailleur de la file : contexte `sigma.travail = 'file'`, aucun cabinet.
/// Sous RLS, elle ne voit que la table `tache`.
#[derive(Debug)]
pub struct TransactionTravailleur {
    tx: Transaction<'static, Postgres>,
}

/// Ouvre la transaction du travailleur.
///
/// # Errors
/// Connexion indisponible ou erreur de PostgreSQL.
pub(crate) async fn ouvrir_transaction_travailleur(
    pool: &sqlx::PgPool,
) -> Result<TransactionTravailleur, ErreurBase> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "SELECT set_config('sigma.cabinet', '', true) AS cabinet, \
                set_config('sigma.dossier', '', true) AS dossier, \
                set_config('sigma.utilisateur', '', true) AS utilisateur, \
                set_config('sigma.travail', 'file', true) AS travail",
    )
    .fetch_one(&mut *tx)
    .await?;
    Ok(TransactionTravailleur { tx })
}

impl TransactionTravailleur {
    fn connexion(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// Valide la transaction.
    ///
    /// # Errors
    /// Erreur de PostgreSQL à la validation.
    pub async fn confirmer(self) -> Result<(), ErreurBase> {
        self.tx.commit().await?;
        Ok(())
    }

    /// Prend au plus `limite` tâches d'horodatage échues (en attente à l'échéance, ou en cours
    /// dont le bail est passé), les marque en cours jusqu'à `maintenant + bail` avec un jeton de
    /// prise neuf. `SKIP LOCKED` : deux travailleurs ne prennent jamais la même tâche. Le
    /// travailleur en prend **une à la fois** : le bail ne couvre que la tâche en cours.
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre_echues(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<TachePrise>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = 'horodatage' \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= $1) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.dossier_cible AS \"dossier_cible!\", tache.sujet, \
                       tache.tentatives - 1 AS \"avant!\"",
            maintenant,
            jusqua,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        lignes
            .into_iter()
            .map(|l| {
                Ok(TachePrise {
                    id: l.id,
                    cabinet: l.cabinet_cible,
                    dossier: l.dossier_cible,
                    sujet: SujetHorodatage::depuis_nom(&l.sujet)
                        .ok_or(ErreurBase::Donnee("sujet de tâche inconnu"))?,
                    tentatives: l.avant,
                    prise,
                })
            })
            .collect()
    }

    /// Prend au plus `limite` envois de courriel échus, comme [`Self::prendre_echues`] : bail,
    /// jeton de prise, `SKIP LOCKED`. L'échéance (`prochaine_tentative`) est posée par l'horloge de
    /// **la base** (`now()`) ; elle est comparée à la plus avancée des deux horloges, celle de
    /// l'application (`maintenant`, injectable) et celle de la base : un écart entre elles ne
    /// retarde jamais une tâche déjà échue.
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre_courriels(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<CourrielPris>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = 'courriel' \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= GREATEST($1::timestamptz, now())) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.sujet, tache.objet AS \"objet!\", \
                       tache.tentatives - 1 AS \"avant!\"",
            maintenant,
            jusqua,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        lignes
            .into_iter()
            .map(|l| {
                Ok(CourrielPris {
                    id: l.id,
                    cabinet: l.cabinet_cible,
                    sujet: SujetCourriel::depuis_nom(&l.sujet)
                        .ok_or(ErreurBase::Donnee("sujet de courriel inconnu"))?,
                    objet: l.objet,
                    tentatives: l.avant,
                    prise,
                })
            })
            .collect()
    }

    /// Prend au plus `limite` notifications échues, comme [`Self::prendre_echues`].
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre_notifications(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<NotificationPrise>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = 'notification' \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= GREATEST($1::timestamptz, now())) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.dossier_cible, tache.sujet, tache.objet, \
                       tache.tentatives - 1 AS \"avant!\"",
            maintenant,
            jusqua,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        lignes
            .into_iter()
            .map(|l| {
                Ok(NotificationPrise {
                    id: l.id,
                    cabinet: l.cabinet_cible,
                    dossier: l.dossier_cible,
                    sujet: SujetNotification::depuis_nom(&l.sujet)
                        .ok_or(ErreurBase::Donnee("sujet de notification inconnu"))?,
                    concerne: l.objet,
                    tentatives: l.avant,
                    prise,
                })
            })
            .collect()
    }

    /// Planifie la surveillance (alertes de L3) de chaque dossier qui a une tâche d'horodatage
    /// non terminée, donc une validation depuis le dernier jeton (ADR 0022 point 3 : la
    /// validation planifie, sans parcours des dossiers ; seule la table `tache` est lue), si
    /// aucune surveillance n'a été créée pour lui depuis cette tâche. Rend le nombre de
    /// surveillances planifiées.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn planifier_surveillances(
        &mut self,
        maintenant: OffsetDateTime,
    ) -> Result<u64, ErreurBase> {
        Ok(sqlx::query!(
            "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                                prochaine_tentative) \
             SELECT gen_random_uuid(), 'surveillance', 'dossier', h.cabinet_cible, \
                    h.dossier_cible, 'en_attente', GREATEST($1::timestamptz, now()), $1 \
             FROM tache h \
             WHERE h.nature = 'horodatage' AND h.etat <> 'terminee' \
               AND NOT EXISTS ( \
                   SELECT 1 FROM tache s \
                   WHERE s.nature = 'surveillance' AND s.cabinet_cible = h.cabinet_cible \
                     AND s.dossier_cible = h.dossier_cible \
                     AND (s.etat <> 'terminee' OR s.cree_le >= h.cree_le)) \
             GROUP BY h.cabinet_cible, h.dossier_cible \
             ON CONFLICT DO NOTHING",
            maintenant,
        )
        .execute(self.connexion())
        .await?
        .rows_affected())
    }

    /// Prend au plus `limite` surveillances échues, comme [`Self::prendre_notifications`].
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre_surveillances(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<SurveillancePrise>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = 'surveillance' \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= GREATEST($1::timestamptz, now())) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.dossier_cible AS \"dossier_cible!\", \
                       tache.tentatives - 1 AS \"avant!\"",
            maintenant,
            jusqua,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        Ok(lignes
            .into_iter()
            .map(|l| SurveillancePrise {
                id: l.id,
                cabinet: l.cabinet_cible,
                dossier: l.dossier_cible,
                tentatives: l.avant,
                prise,
            })
            .collect())
    }

    /// Prend au plus `limite` analyses de pièces échues (nature `analyse`), comme
    /// [`Self::prendre_surveillances`] : bail, jeton de prise, `SKIP LOCKED`.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn prendre_analyses(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<AnalysePrise>, ErreurBase> {
        self.prendre_pieces("analyse", maintenant, bail, limite)
            .await
    }

    /// Prend au plus `limite` tâches d'étape du pipeline d'extraction échues (L4, PR 8) : même
    /// mécanique (bail, jeton de prise, `SKIP LOCKED`).
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn prendre_etapes(
        &mut self,
        nature: NatureEtape,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<AnalysePrise>, ErreurBase> {
        self.prendre_pieces(nature.nom(), maintenant, bail, limite)
            .await
    }

    /// Prend au plus `limite` purges de dérivés échues (nature `purge`) : même mécanique.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn prendre_purges(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<AnalysePrise>, ErreurBase> {
        self.prendre_pieces("purge", maintenant, bail, limite).await
    }

    async fn prendre_pieces(
        &mut self,
        nature: &str,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<AnalysePrise>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = $5 \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= GREATEST($1::timestamptz, now())) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.dossier_cible AS \"dossier_cible!\", \
                       tache.objet AS \"objet!\", tache.tentatives - 1 AS \"avant!\"",
            maintenant,
            jusqua,
            limite,
            prise,
            nature,
        )
        .fetch_all(self.connexion())
        .await?;
        Ok(lignes
            .into_iter()
            .map(|l| AnalysePrise {
                id: l.id,
                cabinet: l.cabinet_cible,
                dossier: l.dossier_cible,
                piece: l.objet,
                tentatives: l.avant,
                prise,
            })
            .collect())
    }

    /// Prend au plus `limite` passages d'**application automatique du lettrage** échus (nature
    /// `lettrage`, ADR 0034 amendé le 2026-12-08), comme [`Self::prendre_surveillances`] : bail,
    /// jeton de prise, `SKIP LOCKED`, une tâche par dossier ; avec le sujet et le curseur d'une
    /// reprise.
    ///
    /// # Errors
    /// Erreur de PostgreSQL ou ligne incohérente.
    pub async fn prendre_lettrages(
        &mut self,
        maintenant: OffsetDateTime,
        bail: time::Duration,
        limite: i64,
    ) -> Result<Vec<LettragePris>, ErreurBase> {
        let jusqua = maintenant + bail;
        let prise = Uuid::new_v4();
        let lignes = sqlx::query!(
            "WITH choisies AS MATERIALIZED ( \
                 SELECT id FROM tache \
                 WHERE nature = 'lettrage' \
                   AND ((etat = 'en_attente' AND prochaine_tentative <= GREATEST($1::timestamptz, now())) \
                        OR (etat = 'en_cours' AND reserve_jusqua <= $1)) \
                 ORDER BY prochaine_tentative, id LIMIT $3 FOR UPDATE SKIP LOCKED) \
             UPDATE tache SET etat = 'en_cours', reserve_jusqua = $2, prise = $4, \
                              tentatives = tache.tentatives + 1 \
             FROM choisies WHERE tache.id = choisies.id \
             RETURNING tache.id, tache.cabinet_cible, tache.dossier_cible AS \"dossier_cible!\", \
                       tache.tentatives - 1 AS \"avant!\", tache.sujet, \
                       tache.curseur_compte, tache.curseur_apres",
            maintenant,
            jusqua,
            limite,
            prise,
        )
        .fetch_all(self.connexion())
        .await?;
        Ok(lignes
            .into_iter()
            .map(|l| LettragePris {
                id: l.id,
                cabinet: l.cabinet_cible,
                dossier: l.dossier_cible,
                tentatives: l.avant,
                prise,
                reprise: l.sujet == "reprise",
                curseur: l.curseur_compte.map(|c| (c, l.curseur_apres)),
            })
            .collect())
    }

    /// Termine un passage de lettrage **arrêté faute de pages** et planifie sa **reprise** à
    /// partir de `curseur` (compte, groupe), dans la même transaction. Sans effet (`false`) si la
    /// prise n'est plus celle de l'appelant. Si une reprise existe déjà pour ce dossier, **en
    /// attente ou en cours**, elle est gardée et aucune n'est ajoutée : une reprise en cours est
    /// plus avancée que ce passage (qui part du début), et une seconde, au curseur plus en arrière,
    /// ferait repartir la première en arrière à sa fusion (la queue n'avancerait jamais).
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn terminer_et_reprendre(
        &mut self,
        pris: &LettragePris,
        curseur: (Uuid, Option<&str>),
        maintenant: OffsetDateTime,
    ) -> Result<bool, ErreurBase> {
        if !self
            .terminer(pris.id, pris.prise, "partielle", maintenant)
            .await?
        {
            return Ok(false);
        }
        sqlx::query!(
            "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                                prochaine_tentative, curseur_compte, curseur_apres) \
             SELECT $1, 'lettrage', 'reprise', $2::uuid, $3::uuid, 'en_attente', $4, $4, $5, $6 \
             WHERE NOT EXISTS ( \
                 SELECT 1 FROM tache r \
                 WHERE r.nature = 'lettrage' AND r.sujet = 'reprise' AND r.etat <> 'terminee' \
                   AND r.cabinet_cible = $2 AND r.dossier_cible = $3) \
             ON CONFLICT DO NOTHING",
            Uuid::new_v4(),
            pris.cabinet,
            pris.dossier,
            maintenant,
            curseur.0,
            curseur.1,
        )
        .execute(self.connexion())
        .await?;
        Ok(true)
    }

    /// Remet une **reprise** de lettrage arrêtée faute de pages en attente, au `curseur` suivant,
    /// compteur d'échecs remis à zéro. Si une reprise attend déjà pour ce dossier (planifiée par
    /// un passage d'événement pendant celui-ci), les deux se **fusionnent** : celle-ci se termine
    /// (`fusionnee`) et l'autre, qui reprend le parcours, suffit. Sans effet (`false`) si la prise
    /// n'est plus celle de l'appelant.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn replanifier_reprise(
        &mut self,
        pris: &LettragePris,
        curseur: (Uuid, Option<&str>),
        maintenant: OffsetDateTime,
    ) -> Result<bool, ErreurBase> {
        let existe = sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM tache a \
                            WHERE a.nature = 'lettrage' AND a.sujet = 'reprise' \
                              AND a.etat = 'en_attente' AND a.cabinet_cible = $1 \
                              AND a.dossier_cible = $2) AS \"existe!\"",
            pris.cabinet,
            pris.dossier,
        )
        .fetch_one(self.connexion())
        .await?;
        if existe {
            return self
                .terminer(pris.id, pris.prise, "fusionnee", maintenant)
                .await;
        }
        Ok(sqlx::query!(
            "UPDATE tache SET etat = 'en_attente', prochaine_tentative = $3, tentatives = 0, \
                              reserve_jusqua = NULL, prise = NULL, derniere_issue = 'partielle', \
                              curseur_compte = $4, curseur_apres = $5 \
             WHERE id = $1 AND nature = 'lettrage' AND etat = 'en_cours' AND prise = $2",
            pris.id,
            pris.prise,
            maintenant,
            curseur.0,
            curseur.1,
        )
        .execute(self.connexion())
        .await?
        .rows_affected()
            == 1)
    }

    /// Remet une surveillance **aboutie** en attente jusqu'à `prochaine`, compteur d'échecs remis
    /// à zéro (les tentatives d'une surveillance comptent ses échecs consécutifs). Sans effet
    /// (`false`) si la prise n'est plus celle de l'appelant.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn replanifier(
        &mut self,
        id: Uuid,
        prise: Uuid,
        issue: &str,
        prochaine: OffsetDateTime,
    ) -> Result<bool, ErreurBase> {
        Ok(sqlx::query!(
            "UPDATE tache SET etat = 'en_attente', prochaine_tentative = $4, tentatives = 0, \
                              reserve_jusqua = NULL, prise = NULL, derniere_issue = $3 \
             WHERE id = $1 AND nature = 'surveillance' AND etat = 'en_cours' AND prise = $2",
            id,
            prise,
            issue,
            prochaine,
        )
        .execute(self.connexion())
        .await?
        .rows_affected()
            == 1)
    }

    /// Vrai si le dossier a une tâche d'horodatage non terminée, donc une validation que la
    /// planification par l'horodatage ([`Self::planifier_surveillances`]) ne reverrait pas : sa
    /// surveillance ne se termine pas tant qu'elle existe.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn horodatage_en_cours(
        &mut self,
        cabinet: Uuid,
        dossier: Uuid,
    ) -> Result<bool, ErreurBase> {
        Ok(sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM tache \
                            WHERE nature = 'horodatage' AND etat <> 'terminee' \
                              AND cabinet_cible = $1 AND dossier_cible = $2) AS \"oui!\"",
            cabinet,
            dossier,
        )
        .fetch_one(self.connexion())
        .await?)
    }

    /// **Résolution automatique** : termine (`resolue`) les alertes de dossier de L3 des sujets
    /// `sujets` encore **en attente** pour ce dossier, la surveillance ayant constaté que leur
    /// cause a disparu. Une alerte en cours d'envoi n'est pas touchée. Rend leur nombre.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn resoudre_alertes(
        &mut self,
        cabinet: Uuid,
        dossier: Uuid,
        sujets: &[SujetNotification],
        maintenant: OffsetDateTime,
    ) -> Result<u64, ErreurBase> {
        let noms: Vec<String> = sujets
            .iter()
            .filter(|s| s.est_alerte_de_dossier_l3())
            .map(|s| s.nom().to_owned())
            .collect();
        Ok(sqlx::query!(
            "UPDATE tache SET etat = 'terminee', termine_le = $4, derniere_issue = 'resolue' \
             WHERE nature = 'notification' AND etat = 'en_attente' \
               AND cabinet_cible = $1 AND dossier_cible = $2 AND sujet = ANY($3::text[])",
            cabinet,
            dossier,
            &noms,
            maintenant,
        )
        .execute(self.connexion())
        .await?
        .rows_affected())
    }

    /// Nombre d'alertes du sujet déjà **envoyées** pour ce dossier depuis `depuis` : base du
    /// plafond d'envoi des alertes de dossier de L3, **par dossier** (ADR 0025 amendé : un
    /// plafond par cabinet tairait les dossiers au-delà du dixième).
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn compter_alertes_envoyees_dossier(
        &mut self,
        cabinet: Uuid,
        dossier: Uuid,
        sujet: SujetNotification,
        depuis: OffsetDateTime,
    ) -> Result<i64, ErreurBase> {
        Ok(sqlx::query_scalar!(
            "SELECT count(*) AS \"n!\" FROM tache \
             WHERE nature = 'notification' AND cabinet_cible = $1 AND dossier_cible = $2 \
               AND sujet = $3 AND etat = 'terminee' AND derniere_issue = 'envoye' \
               AND termine_le > $4",
            cabinet,
            dossier,
            sujet.nom(),
            depuis,
        )
        .fetch_one(self.connexion())
        .await?)
    }

    /// Termine une tâche prise, avec le code de son issue. Sans effet (`false`) si la prise n'est
    /// plus celle de l'appelant : son bail a expiré et un autre travailleur a repris la tâche.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn terminer(
        &mut self,
        id: Uuid,
        prise: Uuid,
        issue: &str,
        maintenant: OffsetDateTime,
    ) -> Result<bool, ErreurBase> {
        Ok(sqlx::query!(
            "UPDATE tache SET etat = 'terminee', termine_le = $4, reserve_jusqua = NULL, \
                              prise = NULL, derniere_issue = $3 \
             WHERE id = $1 AND etat = 'en_cours' AND prise = $2",
            id,
            prise,
            issue,
            maintenant,
        )
        .execute(self.connexion())
        .await?
        .rows_affected()
            == 1)
    }

    /// Remet une tâche prise en attente, à rejouer à `prochaine`, avec le code de l'issue
    /// (rejeu différé : échec de toutes les autorités, ou rappel du lendemain). Sans effet
    /// (`false`) si la prise n'est plus celle de l'appelant.
    ///
    /// Si une tâche du même sujet attend déjà pour ce dossier (planifiée pendant l'appel ; pour une
    /// `purge`, pour la même pièce), les deux sont fusionnées : celle-ci se termine (`fusionnee`) et l'autre reprend la plus
    /// ancienne date de création, qui sert au retard.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn reporter(
        &mut self,
        id: Uuid,
        prise: Uuid,
        issue: &str,
        prochaine: OffsetDateTime,
        maintenant: OffsetDateTime,
    ) -> Result<bool, ErreurBase> {
        let fusion = sqlx::query!(
            "UPDATE tache a SET cree_le = LEAST(a.cree_le, t.cree_le) \
             FROM tache t \
             WHERE t.id = $1 AND t.etat = 'en_cours' AND t.prise = $2 \
               AND a.nature = t.nature AND a.nature IN ('horodatage', 'lettrage', 'purge') \
               AND a.etat = 'en_attente' \
               AND a.cabinet_cible = t.cabinet_cible AND a.dossier_cible = t.dossier_cible \
               AND a.sujet = t.sujet \
               AND (a.nature <> 'purge' OR a.objet = t.objet)",
            id,
            prise,
        )
        .execute(self.connexion())
        .await?
        .rows_affected();
        if fusion > 0 {
            return self.terminer(id, prise, "fusionnee", maintenant).await;
        }
        Ok(sqlx::query!(
            "UPDATE tache SET etat = 'en_attente', prochaine_tentative = $4, \
                              reserve_jusqua = NULL, prise = NULL, derniere_issue = $3 \
             WHERE id = $1 AND etat = 'en_cours' AND prise = $2",
            id,
            prise,
            issue,
            prochaine,
        )
        .execute(self.connexion())
        .await?
        .rows_affected()
            == 1)
    }

    /// **Une alerte par dossier et par période de `delai`**, quel que soit l'état de la précédente :
    /// une alerte envoyée puis terminée n'en appelle pas une nouvelle à chaque passage (un courriel
    /// par minute pendant une panne de l'autorité).
    ///
    /// Crée l'alerte de retard (F6.2) de chaque dossier dont une tâche d'horodatage non
    /// terminée date de plus de `delai` : toute écriture non couverte a une tâche, créée à la
    /// première validation qui a suivi le dernier jeton. Une seule alerte non traitée par dossier.
    /// Rend les dossiers nouvellement alertés.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn signaler_retards(
        &mut self,
        maintenant: OffsetDateTime,
        delai: time::Duration,
    ) -> Result<Vec<(Uuid, Uuid)>, ErreurBase> {
        let seuil = maintenant - delai;
        let lignes = sqlx::query!(
            "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, etat, cree_le, \
                                prochaine_tentative) \
             SELECT gen_random_uuid(), 'notification', 'retard_horodatage', t.cabinet_cible, \
                    t.dossier_cible, 'en_attente', $2, $2 \
             FROM tache t \
             WHERE t.nature = 'horodatage' AND t.etat <> 'terminee' AND t.cree_le <= $1 \
               AND NOT EXISTS ( \
                   SELECT 1 FROM tache n \
                   WHERE n.sujet = 'retard_horodatage' \
                     AND n.cabinet_cible = t.cabinet_cible AND n.dossier_cible = t.dossier_cible \
                     AND n.cree_le > $1) \
             GROUP BY t.cabinet_cible, t.dossier_cible \
             ON CONFLICT DO NOTHING \
             RETURNING cabinet_cible, dossier_cible AS \"dossier_cible!\"",
            seuil,
            maintenant,
        )
        .fetch_all(self.connexion())
        .await?;
        Ok(lignes
            .into_iter()
            .map(|l| (l.cabinet_cible, l.dossier_cible))
            .collect())
    }

    /// Nombre d'alertes du sujet déjà **envoyées** pour ce cabinet depuis `depuis` : base du
    /// plafond d'envoi par cabinet et par sujet (ADR 0025, §6).
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn compter_alertes_envoyees(
        &mut self,
        cabinet: Uuid,
        sujet: SujetNotification,
        depuis: OffsetDateTime,
    ) -> Result<i64, ErreurBase> {
        Ok(sqlx::query_scalar!(
            "SELECT count(*) AS \"n!\" FROM tache \
             WHERE nature = 'notification' AND cabinet_cible = $1 AND sujet = $2 \
               AND etat = 'terminee' AND derniere_issue = 'envoye' AND termine_le > $3",
            cabinet,
            sujet.nom(),
            depuis,
        )
        .fetch_one(self.connexion())
        .await?)
    }

    /// Supprime les tâches d'horodatage, d'envoi de courriel, de notification, de surveillance, de
    /// lettrage et d'analyse de pièce terminées avant `avant`. Rend leur nombre.
    ///
    /// # Errors
    /// Erreur de PostgreSQL.
    pub async fn purger(&mut self, avant: OffsetDateTime) -> Result<u64, ErreurBase> {
        Ok(sqlx::query!(
            "DELETE FROM tache WHERE nature IN ('horodatage', 'courriel', 'notification', \
                                                'surveillance', 'lettrage', 'analyse', 'purge') \
                                 AND etat = 'terminee' AND termine_le < $1",
            avant,
        )
        .execute(self.connexion())
        .await?
        .rows_affected())
    }
}
