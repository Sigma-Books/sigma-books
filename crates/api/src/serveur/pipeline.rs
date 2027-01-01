//! Pipeline d'une requête de l'API (`crates/api/CLAUDE.md` ; ADR 0011 ; L2, « Ordre de
//! traitement d'une requête ») :
//!
//! 0. **connexion** (portée [`Portee::Anonyme`]) : aucune session ; le module
//!    [`super::facteurs`] décide `SeConnecter` (principal anonyme), limite le débit par adresse
//!    et par courriel, vérifie le facteur, puis décide l'ouverture de la session ;
//! 1. **authentification** ([`super::Authentification`]) : 401 sans identité, ou pour une
//!    session restreinte ou d'enrôlement hors des routes de la session elle-même (ADR 0012) ;
//!    pour une mutation, 403 si l'en-tête anti-CSRF n'est pas le jeton lié à la session ; puis
//!    limitation de débit par utilisateur (429). L'activité de la session n'est notée qu'à la
//!    fin d'une requête admise ([`super::Authentification::noter_activite`]). Les routes hors cabinet (portées
//!    [`Portee::Utilisateur`], [`Portee::Session`] et [`Portee::Facteurs`]) passent ensuite au
//!    module [`super::moi`], ou [`super::facteurs`] pour les facteurs ;
//! 2. **contexte** : cabinet et dossier sont lus **dans le chemin** (UUID, 400 sinon), jamais dans
//!    une session ni un corps (F1.14). La transaction s'ouvre aussitôt avec ce contexte
//!    ([`ouvrir_transaction`]) : la RLS borne ainsi dès la première lecture tout ce que le
//!    pipeline lit en base, à savoir l'appartenance de l'utilisateur au cabinet du chemin (rôle,
//!    état), le cabinet, le dossier et son parent, et l'affectation (doc du crate `authz`) ;
//! 3. **décision Cedar** ([`Decideur`]), avant toute requête du cas d'usage. Ressource d'autrui
//!    (non-membre du cabinet ou membre **suspendu**, dossier d'un autre cabinet, inexistant ou
//!    non affecté, refus de `AccederDossier`) : **404**, même corps qu'une ressource absente.
//!    Action refusée sur une ressource visible : **403** ;
//! 4. **cas d'usage**, dans la même transaction, avec ses propres filtres de requête. Ses vues
//!    ne se construisent que depuis ce que fabrique la [`Garde`] après décision
//!    ([`Garde::filtrer`] pour une liste) : aucun élément ne sort sans décision Cedar ;
//! 5. **audit** : le cas d'usage rend ses traces ([`super::audit::Trace`]) ; le pipeline les
//!    inscrit au journal d'audit chaîné **dans la même transaction**, juste avant
//!    [`TransactionTenant::confirmer`] (ADR 0014, « Même transaction ») : si l'audit échoue,
//!    l'action est annulée. Une mutation sans trace est refusée (erreur interne) : aucune action
//!    sans trace, aucune trace sans action.
//!
//! Le corps de la requête est lu (borné par [`super::Reglages::taille_corps_max`]) après
//! l'authentification et avant l'ouverture de la transaction : un client lent ne retient pas de
//! connexion à la base.
//!
//! Une seule transaction couvre les étapes 2 à 5 : la décision porte sur l'état exact que le
//! cas d'usage voit (aucun intervalle entre la vérification et l'usage). Tout refus ou toute
//! erreur l'abandonne, donc l'annule.

use std::sync::Arc;
use std::time::Instant;

use authz::{
    Action, ActionFacteur, ActionUtilisateur, Autorisation, Contexte, ContexteFacteur, Decision,
    Entites, Ressource, RessourceUtilisateur, Role, Session, Verdict,
};
use axum::extract::{FromRequestParts, RawPathParams, Request};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use super::Etat;
use super::audit::inscrire_traces;
use super::csrf::est_mutation;
use super::erreur::{CategorieErreur, ErreurApi};
use super::routes::{ActionRoute, Portee, Requete, Route, executer};
use crate::base::audit::PorteeAudit;
use crate::base::brouillard;
use crate::base::organisation::{
    AccesDossier, Appartenance, Cabinet, Dossier, DossierVisible, lire_acces_dossier,
    lire_appartenance, lire_cabinet, lire_dossier,
};
use crate::base::portail;
use crate::base::validation;
use crate::base::{
    ContexteTenant, IdCabinet, IdDossier, IdSession, IdUtilisateur, TransactionTenant,
    ouvrir_transaction,
};
use crate::contexte_dossier::ContexteDossier;

/// Point de décision d'autorisation. Le binaire utilise [`Autorisation`] (Cedar) ; l'interface
/// existe pour que les tests vérifient que la requête et la RLS tiennent **même si Cedar se
/// trompe** (décision forcée).
pub trait Decideur: Send + Sync + 'static {
    /// Décide si `principal` peut effectuer `action` sur `ressource`, avec les politiques
    /// déterminantes ([`Autorisation::verdict`]), inscrites au journal d'audit (ADR 0014).
    fn verdict(
        &self,
        principal: &authz::Appartenance,
        action: Action,
        ressource: Ressource,
        entites: &Entites,
        contexte: &Contexte,
    ) -> Verdict;

    /// Décide si l'utilisateur `principal` peut effectuer `action` sur lui-même (ses sessions,
    /// ADR 0012), ressource lue en base ([`Autorisation::verdict_utilisateur`]).
    fn verdict_utilisateur(
        &self,
        principal: authz::IdUtilisateur,
        action: ActionUtilisateur,
        ressource: RessourceUtilisateur,
    ) -> Verdict;

    /// Décide la demande de connexion d'un demandeur sans session (`SeConnecter`, principal
    /// anonyme : [`Autorisation::verdict_connexion`]).
    fn verdict_connexion(&self) -> Verdict;

    /// Décide si l'utilisateur `principal` peut effectuer `action` sur les facteurs de
    /// `ressource` (lui-même), dans le contexte de sa session ([`Autorisation::verdict_facteur`]).
    fn verdict_facteur(
        &self,
        principal: authz::IdUtilisateur,
        action: ActionFacteur,
        ressource: authz::IdUtilisateur,
        contexte: ContexteFacteur,
    ) -> Verdict;

    /// Décide la validation par lot (§20) : **seul point d'entrée admis** pour valider plusieurs
    /// brouillons à la fois ([`Autorisation::decider_lot`]). Le défaut applique la même règle à
    /// travers [`Decideur::decider`] : `ValiderParLot` sur le dossier **et** `ValiderEcriture`
    /// sur chaque brouillon (séparation des tâches, délégation), un lot vide étant refusé.
    fn decider_lot(
        &self,
        principal: &authz::Appartenance,
        dossier: authz::IdDossier,
        brouillons: &[authz::IdEcriture],
        entites: &Entites,
        contexte: &Contexte,
    ) -> Decision {
        let lot = self.decider(
            principal,
            Action::ValiderParLot,
            Ressource::Dossier(dossier),
            entites,
            contexte,
        );
        let tous = brouillons.iter().all(|b| {
            self.decider(
                principal,
                Action::ValiderEcriture,
                Ressource::EcritureBrouillon(*b),
                entites,
                contexte,
            ) == Decision::Autorise
        });
        if !brouillons.is_empty() && lot == Decision::Autorise && tous {
            Decision::Autorise
        } else {
            Decision::Refuse
        }
    }

    /// La décision seule.
    fn decider(
        &self,
        principal: &authz::Appartenance,
        action: Action,
        ressource: Ressource,
        entites: &Entites,
        contexte: &Contexte,
    ) -> Decision {
        self.verdict(principal, action, ressource, entites, contexte)
            .decision
    }
}

impl Decideur for Autorisation {
    fn verdict(
        &self,
        principal: &authz::Appartenance,
        action: Action,
        ressource: Ressource,
        entites: &Entites,
        contexte: &Contexte,
    ) -> Verdict {
        Autorisation::verdict(self, principal, action, ressource, entites, contexte)
    }

    fn verdict_utilisateur(
        &self,
        principal: authz::IdUtilisateur,
        action: ActionUtilisateur,
        ressource: RessourceUtilisateur,
    ) -> Verdict {
        Autorisation::verdict_utilisateur(self, principal, action, ressource)
    }

    fn verdict_connexion(&self) -> Verdict {
        Autorisation::verdict_connexion(self)
    }

    fn decider_lot(
        &self,
        principal: &authz::Appartenance,
        dossier: authz::IdDossier,
        brouillons: &[authz::IdEcriture],
        entites: &Entites,
        contexte: &Contexte,
    ) -> Decision {
        Autorisation::decider_lot(self, principal, dossier, brouillons, entites, contexte)
    }

    fn verdict_facteur(
        &self,
        principal: authz::IdUtilisateur,
        action: ActionFacteur,
        ressource: authz::IdUtilisateur,
        contexte: ContexteFacteur,
    ) -> Verdict {
        Autorisation::verdict_facteur(self, principal, action, ressource, contexte)
    }
}

/// Ce que le pipeline a établi avant le cas d'usage : principal, cabinet, session, ressource
/// du chemin décidée, et le moyen de décider d'autres ressources (filtrage d'une liste).
///
/// La `Garde` est **la seule** fabrique de [`DossierAutorise`] et de [`CabinetAutorise`], dont
/// les cas d'usage tirent leurs vues : un dossier ne peut sortir dans une réponse sans être
/// passé par une décision Cedar ([`Garde::filtrer`], ou décision du chemin par le pipeline).
pub struct Garde {
    decideur: Arc<dyn Decideur>,
    principal: authz::Appartenance,
    cabinet: authz::Cabinet,
    session: Session,
    action: Action,
    /// Ressource du chemin, une fois l'action autorisée sur elle.
    decidee: Option<RessourceChemin>,
    /// Utilisateur et session authentifiés, inscrits au journal d'audit.
    utilisateur: IdUtilisateur,
    id_session: IdSession,
    /// Verdict de Cedar sur l'action de la route et la ressource du chemin (politiques
    /// déterminantes, ADR 0014). Absent pour une liste, décidée élément par élément.
    verdict: Option<Verdict>,
}

/// Un dossier dont l'action de la route est autorisée. Champs privés : seule la [`Garde`] le
/// construit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DossierAutorise {
    id: IdDossier,
    nom: String,
    contexte: ContexteDossier,
}

impl DossierAutorise {
    /// Identifiant.
    #[must_use]
    pub fn id(&self) -> IdDossier {
        self.id
    }

    /// Nom.
    #[must_use]
    pub fn nom(&self) -> &str {
        &self.nom
    }

    /// Pays, devise de tenue, fuseau et langue du dossier (ADR 0027).
    #[must_use]
    pub fn contexte(&self) -> &ContexteDossier {
        &self.contexte
    }
}

/// Le cabinet du chemin, une fois l'action de la route autorisée sur lui. Champs privés : seule
/// la [`Garde`] le construit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CabinetAutorise(Cabinet);

impl CabinetAutorise {
    /// Le cabinet.
    #[must_use]
    pub fn cabinet(&self) -> &Cabinet {
        &self.0
    }
}

/// Ressource désignée par le chemin d'une route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RessourceChemin {
    Cabinet,
    DossiersDuCabinet,
    Dossier(IdDossier),
    /// Un brouillon du dossier (PR 13a) : décidé sur l'écriture, non sur le dossier.
    Brouillon(IdDossier, Uuid),
    /// Une écriture validée du dossier (PR 13c) : décidée sur l'écriture, non sur le dossier.
    EcritureValidee(IdDossier, Uuid),
    /// Une règle d'imputation du dossier (PR 11b) : décidée sur la règle, non sur le dossier.
    RegleImputation(IdDossier, Uuid),
}

/// Ressource du chemin selon la portée de la route. Une incohérence (portée de dossier sans
/// dossier, ou l'inverse) est une erreur interne : rien ne passe sans décision.
fn ressource_chemin(
    portee: Portee,
    dossier: Option<IdDossier>,
) -> Result<RessourceChemin, ErreurApi> {
    match (portee, dossier) {
        (Portee::Cabinet, None) => Ok(RessourceChemin::Cabinet),
        (Portee::DossiersDuCabinet, None) => Ok(RessourceChemin::DossiersDuCabinet),
        // Le brouillon du chemin est lu ensuite (étape 3) : il complète la ressource.
        (
            Portee::Dossier
            | Portee::Brouillon
            | Portee::EcritureValidee
            | Portee::RegleImputation
            | Portee::Portail,
            Some(dossier),
        ) => Ok(RessourceChemin::Dossier(dossier)),
        (Portee::Cabinet | Portee::DossiersDuCabinet, Some(_))
        | (
            Portee::Dossier
            | Portee::Brouillon
            | Portee::EcritureValidee
            | Portee::RegleImputation
            | Portee::Portail,
            None,
        )
        | (Portee::Utilisateur | Portee::Session | Portee::Facteurs | Portee::Anonyme, _) => {
            Err(ErreurApi::Interne(CategorieErreur::Donnee))
        }
    }
}

impl Garde {
    /// Garde les seuls dossiers sur lesquels l'action de la route est autorisée, chacun décidé
    /// par Cedar avec son affectation lue en base. Seule voie vers une liste de dossiers.
    ///
    /// # Errors
    /// Erreur interne si la route ne porte pas sur les dossiers du cabinet, ou sur une donnée
    /// incohérente.
    pub fn filtrer(
        &self,
        visibles: Vec<DossierVisible>,
    ) -> Result<Vec<DossierAutorise>, ErreurApi> {
        if self.decidee != Some(RessourceChemin::DossiersDuCabinet) {
            return Err(ErreurApi::Interne(CategorieErreur::Donnee));
        }
        let mut autorises = Vec::new();
        for visible in visibles {
            let id = visible.dossier.id;
            let (ressource, entites, contexte) =
                self.entites_dossier(id, visible.acces.as_ref())?;
            if self.decider(self.action, ressource, &entites, &contexte) {
                autorises.push(DossierAutorise {
                    id,
                    nom: visible.dossier.nom,
                    contexte: visible.dossier.contexte,
                });
            }
        }
        Ok(autorises)
    }

    /// Le dossier du chemin, lu par le cas d'usage, sur lequel le pipeline a déjà autorisé
    /// l'action. Tout autre dossier est absent.
    ///
    /// # Errors
    /// [`ErreurApi::Introuvable`] si ce n'est pas le dossier décidé.
    pub fn dossier_du_chemin(&self, dossier: Dossier) -> Result<DossierAutorise, ErreurApi> {
        match self.decidee {
            Some(
                RessourceChemin::Dossier(id)
                | RessourceChemin::Brouillon(id, _)
                | RessourceChemin::EcritureValidee(id, _)
                | RessourceChemin::RegleImputation(id, _),
            ) if id == dossier.id => Ok(DossierAutorise {
                id,
                nom: dossier.nom,
                contexte: dossier.contexte,
            }),
            _ => Err(ErreurApi::Introuvable),
        }
    }

    /// Le cabinet du chemin, lu par le cas d'usage, sur lequel le pipeline a déjà autorisé
    /// l'action.
    ///
    /// # Errors
    /// [`ErreurApi::Introuvable`] si l'action n'a pas été décidée sur ce cabinet.
    pub fn cabinet_du_chemin(&self, cabinet: Cabinet) -> Result<CabinetAutorise, ErreurApi> {
        if self.decidee == Some(RessourceChemin::Cabinet)
            && cabinet.id.uuid() == self.cabinet.id.uuid()
        {
            Ok(CabinetAutorise(cabinet))
        } else {
            Err(ErreurApi::Introuvable)
        }
    }

    /// Exige que l'action de la route ait été autorisée sur le cabinet du chemin (cas d'usage
    /// d'une action du cabinet, comme la création d'un dossier).
    ///
    /// # Errors
    /// [`ErreurApi::Introuvable`] sinon.
    pub fn exiger_cabinet(&self) -> Result<(), ErreurApi> {
        if self.decidee == Some(RessourceChemin::Cabinet) {
            Ok(())
        } else {
            Err(ErreurApi::Introuvable)
        }
    }

    /// Portée d'audit de la ressource décidée : le cabinet du chemin ou le dossier du chemin.
    /// Seule voie des cas d'usage de l'audit vers une chaîne.
    ///
    /// # Errors
    /// [`ErreurApi::Introuvable`] si aucune ressource unique n'a été décidée.
    pub fn portee_audit(&self) -> Result<PorteeAudit, ErreurApi> {
        match self.decidee {
            Some(RessourceChemin::Cabinet) => Ok(PorteeAudit::Cabinet),
            Some(
                RessourceChemin::Dossier(dossier)
                | RessourceChemin::Brouillon(dossier, _)
                | RessourceChemin::EcritureValidee(dossier, _)
                | RessourceChemin::RegleImputation(dossier, _),
            ) => Ok(PorteeAudit::Dossier(dossier)),
            Some(RessourceChemin::DossiersDuCabinet) | None => Err(ErreurApi::Introuvable),
        }
    }

    /// Le brouillon du chemin, sur lequel l'action de la route a été autorisée (portée
    /// [`Portee::Brouillon`]) ; `None` sinon.
    #[must_use]
    pub fn brouillon_du_chemin(&self) -> Option<Uuid> {
        match self.decidee {
            Some(RessourceChemin::Brouillon(_, id)) => Some(id),
            _ => None,
        }
    }

    /// La règle d'imputation du chemin, sur laquelle l'action de la route a été autorisée (portée
    /// [`Portee::RegleImputation`]) ; `None` sinon.
    #[must_use]
    pub fn regle_imputation_du_chemin(&self) -> Option<Uuid> {
        match self.decidee {
            Some(RessourceChemin::RegleImputation(_, id)) => Some(id),
            _ => None,
        }
    }

    /// L'écriture validée du chemin, sur laquelle l'action de la route a été autorisée (portée
    /// [`Portee::EcritureValidee`]) ; `None` sinon.
    #[must_use]
    pub fn ecriture_validee_du_chemin(&self) -> Option<Uuid> {
        match self.decidee {
            Some(RessourceChemin::EcritureValidee(_, id)) => Some(id),
            _ => None,
        }
    }

    /// Décide la validation par lot du dossier du chemin (§20) : `ValiderParLot` sur le dossier
    /// **et** `ValiderEcriture` sur chaque brouillon, avec ses contributeurs lus en base
    /// (séparation des tâches), par [`Decideur::decider_lot`]. Seule voie du cas d'usage vers
    /// une validation de plusieurs écritures : décider `ValiderParLot` seul laisserait passer la
    /// séparation des tâches. Un brouillon absent du dossier : 404, le même qu'un brouillon
    /// d'autrui.
    ///
    /// # Errors
    /// 404 (brouillon absent du dossier, dossier non décidé), 403 (refus), 500 (donnée
    /// incohérente).
    pub async fn decider_lot(
        &self,
        tx: &mut TransactionTenant,
        dossier: IdDossier,
        brouillons: &[Uuid],
    ) -> Result<(), ErreurApi> {
        if !matches!(self.decidee, Some(RessourceChemin::Dossier(d)) if d == dossier) {
            return Err(ErreurApi::Introuvable);
        }
        let acces = lire_acces_dossier(tx, dossier).await?;
        let (_, mut entites, contexte) = self.entites_dossier(dossier, acces.as_ref())?;
        let id_dossier = id_authz(dossier.uuid(), authz::IdDossier::new)?;
        let mut ids = Vec::with_capacity(brouillons.len());
        for id in brouillons {
            let Some((createur, autres)) = brouillard::contributeurs(tx, *id).await? else {
                return Err(ErreurApi::Introuvable);
            };
            let id_ecriture = id_authz(*id, authz::IdEcriture::new)?;
            entites.ajouter(authz::EcritureBrouillon {
                id: id_ecriture,
                dossier: id_dossier,
                createur: id_authz(createur, authz::IdUtilisateur::new)?,
                correcteurs: autres
                    .into_iter()
                    .map(|u| id_authz(u, authz::IdUtilisateur::new))
                    .collect::<Result<Vec<_>, _>>()?,
            });
            ids.push(id_ecriture);
        }
        if self
            .decideur
            .decider_lot(&self.principal, id_dossier, &ids, &entites, &contexte)
            == Decision::Autorise
        {
            Ok(())
        } else {
            Err(ErreurApi::Interdit)
        }
    }

    /// Action de la route.
    #[must_use]
    pub fn action(&self) -> Action {
        self.action
    }

    /// Utilisateur authentifié.
    #[must_use]
    pub fn utilisateur(&self) -> IdUtilisateur {
        self.utilisateur
    }

    /// Identifiant public de la session.
    #[must_use]
    pub fn id_session(&self) -> IdSession {
        self.id_session
    }

    /// Rôle du principal dans le cabinet.
    #[must_use]
    pub fn role(&self) -> Role {
        self.principal.role
    }

    /// Vrai si la session est « fraîche » (ré-authentification, ADR 0012).
    #[must_use]
    pub fn session_fraiche(&self) -> bool {
        self.session.est_fraiche()
    }

    /// Verdict de Cedar sur l'action de la route et la ressource du chemin.
    #[must_use]
    pub fn verdict(&self) -> Option<&Verdict> {
        self.verdict.as_ref()
    }

    fn decider(
        &self,
        action: Action,
        ressource: Ressource,
        entites: &Entites,
        contexte: &Contexte,
    ) -> bool {
        self.decideur
            .decider(&self.principal, action, ressource, entites, contexte)
            == Decision::Autorise
    }

    /// Décide l'action de la route sur la ressource du chemin et garde le verdict.
    fn decider_route(
        &mut self,
        ressource: Ressource,
        entites: &Entites,
        contexte: &Contexte,
    ) -> bool {
        let verdict =
            self.decideur
                .verdict(&self.principal, self.action, ressource, entites, contexte);
        let autorise = verdict.decision == Decision::Autorise;
        self.verdict = Some(verdict);
        autorise
    }

    fn entites_dossier(
        &self,
        dossier: IdDossier,
        acces: Option<&AccesDossier>,
    ) -> Result<(Ressource, Entites, Contexte), ErreurApi> {
        let id = id_authz(dossier.uuid(), authz::IdDossier::new)?;
        let mut entites = Entites::new()
            .avec(self.cabinet.clone())
            .avec(authz::Dossier {
                id,
                cabinet: self.cabinet.id,
            });
        let mut contexte = Contexte::new(self.session);
        if let Some(acces) = acces {
            let id_acces = id_authz(acces.id.uuid(), authz::IdAccesDossier::new)?;
            entites.ajouter(authz::AccesDossier {
                id: id_acces,
                appartenance: self.principal.id,
                dossier: id_authz(acces.dossier.uuid(), authz::IdDossier::new)?,
                delegation_validation: acces.validation_deleguee,
            });
            contexte = contexte.avec_acces(id_acces);
        }
        Ok((Ressource::Dossier(id), entites, contexte))
    }
}

/// Convertit un identifiant lu en base en identifiant de `authz` (qui refuse l'UUID nul).
pub(crate) fn id_authz<T>(
    uuid: Uuid,
    nouveau: fn(Uuid) -> Result<T, authz::ErreurIdentifiant>,
) -> Result<T, ErreurApi> {
    nouveau(uuid).map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))
}

pub(crate) fn role(texte: &str) -> Result<Role, ErreurApi> {
    Role::TOUS
        .into_iter()
        .find(|r| r.nom() == texte)
        .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))
}

/// Identifiant lu dans le chemin : 400 s'il n'est pas un UUID (sans écho), 404 pour l'UUID nul
/// ou maximal, jamais attribués (même réponse qu'un identifiant inexistant).
pub(crate) fn id_chemin(parametres: &RawPathParams, nom: &str) -> Result<Uuid, ErreurApi> {
    let texte = parametres
        .iter()
        .find_map(|(cle, valeur)| (cle == nom).then_some(valeur))
        .ok_or(ErreurApi::Introuvable)?;
    let uuid = Uuid::try_parse(texte).map_err(|_| ErreurApi::RequeteInvalide)?;
    if uuid.is_nil() || uuid.is_max() {
        return Err(ErreurApi::Introuvable);
    }
    Ok(uuid)
}

/// Traite une requête d'une route de la table.
pub(crate) async fn traiter(etat: Etat, route: &'static Route, requete: Request) -> Response {
    match traiter_requete(&etat, route, requete).await {
        Ok(reponse) => reponse,
        Err(erreur) => erreur.into_response(),
    }
}

#[allow(clippy::too_many_lines)]
async fn traiter_requete(
    etat: &Etat,
    route: &'static Route,
    requete: Request,
) -> Result<Response, ErreurApi> {
    let (mut parts, corps) = requete.into_parts();

    // 0. Connexion : sans session, décidée et limitée par le module des facteurs.
    if route.portee == Portee::Anonyme {
        let corps = axum::body::to_bytes(corps, etat.reglages.taille_corps_max)
            .await
            .map_err(|_| ErreurApi::CorpsTropGrand)?;
        return super::facteurs::connecter(etat, route, &parts, &corps).await;
    }

    // 1. Authentification, puis débit par utilisateur.
    let identite = etat
        .authentification
        .authentifier(&parts)
        .await
        .map_err(|_| ErreurApi::Interne(CategorieErreur::Authentification))?
        .ok_or(ErreurApi::NonAuthentifie)?;
    // Session restreinte ou d'enrôlement : seulement la session elle-même (ADR 0012, F1.12).
    if !route.portee.admet(identite.nature) {
        return Err(ErreurApi::NonAuthentifie);
    }
    // Mutation : jeton anti-CSRF lié à la session, comparé en temps constant (F1.4).
    if est_mutation(&route.methode.methode()) && !identite.csrf_lie {
        return Err(ErreurApi::Interdit);
    }
    etat.limiteur_utilisateur
        .verifier(identite.utilisateur, Instant::now())
        .map_err(|reessayer_dans| ErreurApi::TropDeRequetes { reessayer_dans })?;
    let utilisateur = id_authz(identite.utilisateur.uuid(), authz::IdUtilisateur::new)?;
    // Corps lu avant d'ouvrir la transaction, borné à la limite de la route (413 au-delà).
    let (taille_corps_max, _) = etat.limites(route);
    let corps = axum::body::to_bytes(corps, taille_corps_max)
        .await
        .map_err(|_| ErreurApi::CorpsTropGrand)?;

    // Hors cabinet : session courante, ressources propres de l'utilisateur, ses facteurs.
    if !route.portee.du_cabinet() {
        let reponse = if route.cas_usage.est_facteur() {
            super::facteurs::executer(etat, route, &parts, &identite, &corps).await?
        } else {
            super::moi::executer(etat, route, &mut parts, &identite).await?
        };
        etat.authentification.noter_activite(&identite).await;
        return Ok(reponse);
    }

    // 2. Contexte : chemin, puis transaction au contexte du chemin.
    let parametres = RawPathParams::from_request_parts(&mut parts, &())
        .await
        .map_err(|_| ErreurApi::RequeteInvalide)?;
    let cabinet = IdCabinet::depuis_uuid(id_chemin(&parametres, "cabinet")?);
    let dossier = match route.portee {
        Portee::Cabinet
        | Portee::DossiersDuCabinet
        | Portee::Utilisateur
        | Portee::Session
        | Portee::Facteurs
        | Portee::Anonyme => None,
        Portee::Dossier
        | Portee::Brouillon
        | Portee::EcritureValidee
        | Portee::RegleImputation
        | Portee::Portail => Some(IdDossier::depuis_uuid(id_chemin(&parametres, "dossier")?)),
    };
    let ressource_chemin = ressource_chemin(route.portee, dossier)?;
    let ActionRoute::Cabinet(action) = route.action else {
        return Err(ErreurApi::Interne(CategorieErreur::Donnee));
    };
    let contexte = match dossier {
        None => ContexteTenant::cabinet(cabinet, identite.utilisateur),
        Some(d) => ContexteTenant::dossier(cabinet, d, identite.utilisateur),
    };
    // Transaction au contexte du tenant : jusqu'à la décision, lectures seules sous RLS. Une
    // route du portail s'ouvre sur le pool du rôle `sigma_portail` (ADR 0042 point 1) ; sans lui
    // (portail non configuré), la route n'existe pas : 404.
    let pool = if route.portee == Portee::Portail {
        etat.pool_portail().ok_or(ErreurApi::Introuvable)?
    } else {
        &etat.pool
    };
    let mut tx = ouvrir_transaction(pool, contexte).await?;

    let mut garde = etablir(etat, action, &mut tx, &identite, utilisateur).await?;
    // Un client ne relève que des routes du portail (ADR 0042) : défense en profondeur, même si
    // Cedar se trompait, il n'atteint aucune autre route d'un cabinet (404 uniforme).
    if route.portee != Portee::Portail && garde.principal.role == Role::Client {
        return Err(ErreurApi::Introuvable);
    }

    // 3. Décision Cedar sur la ressource du chemin.
    let mut sous_ressource = None;
    match ressource_chemin {
        // Client du portail : dossier et affectation relus à chaque requête, refus uniforme.
        RessourceChemin::Dossier(dossier) if route.portee == Portee::Portail => {
            decider_portail(&mut garde, &mut tx, dossier).await?;
        }
        RessourceChemin::Cabinet => {
            let entites = Entites::new().avec(garde.cabinet.clone());
            let ressource = Ressource::Cabinet(garde.cabinet.id);
            let contexte = Contexte::new(garde.session);
            if !garde.decider_route(ressource, &entites, &contexte) {
                return Err(ErreurApi::Interdit);
            }
        }
        RessourceChemin::Dossier(dossier) => {
            sous_ressource =
                decider_dossier(&mut garde, &mut tx, route, &parametres, dossier).await?;
        }
        // Liste : chaque élément est décidé par [`Garde::filtrer`], seule voie vers une vue.
        RessourceChemin::DossiersDuCabinet => {}
        // Le brouillon ou l'écriture validée n'est lu qu'à l'étape 3, sous la ressource « dossier ».
        RessourceChemin::Brouillon(..)
        | RessourceChemin::EcritureValidee(..)
        | RessourceChemin::RegleImputation(..) => {
            return Err(ErreurApi::Interne(CategorieErreur::Donnee));
        }
    }
    garde.decidee = Some(sous_ressource.unwrap_or(ressource_chemin));

    // 4. Cas d'usage, dans la transaction.
    let requete = Requete {
        parametres: parts.uri.query(),
        corps: &corps,
        maintenant: etat.horloge.maintenant(),
        horloge: etat.horloge.as_ref(),
        lecture_audit: &etat.pool_lecture_audit,
        pool: &etat.pool_lectures,
        editions_max: etat.reglages.editions_ecritures_max,
        lot_eleves_max: etat.reglages.lot_eleves_max,
        chemin: &parametres,
        pieces: etat.pieces(),
        fiscal: etat.registre_fiscal(),
        releves: &etat.reglages.releves,
        lettrage: &etat.reglages.lettrage,
        rapprochement: &etat.reglages.rapprochement,
        portail: &etat.reglages.portail,
        depot_courriel: &etat.reglages.depot_courriel,
    };
    let resultat = executer(route.cas_usage, &mut tx, &garde, &requete).await?;
    // Une réponse d'erreur du cas d'usage (409 d'un lot refusé, par exemple) n'écrit rien : la
    // transaction est annulée, sans trace exigée ni inscrite (tout refus annule, ADR 0011).
    if resultat.reponse.status().is_client_error() {
        tx.annuler().await?;
        return Ok(resultat.reponse);
    }

    // 5. Audit, dans la même transaction : un échec annule l'action. Une mutation sans trace
    // est une erreur du cas d'usage.
    exiger_traces(route, &resultat.traces)?;
    inscrire_traces(&mut tx, &garde, resultat.traces).await?;
    tx.confirmer().await?;
    // Requête admise et traitée : seule une telle requête prolonge la session.
    etat.authentification.noter_activite(&identite).await;
    Ok(resultat.reponse)
}

/// Décision d'une route du **portail** (ADR 0042) : le principal est un client actif, affecté au
/// dossier du chemin (`acces_client` relue à chaque requête, F1.29), et Cedar autorise l'action de
/// la route. **Tout refus est un 404 uniforme** : le client ne distingue pas un dossier d'autrui,
/// un dossier non affecté, une affectation retirée ou une action qu'il n'a pas (F1.28, R28). Le
/// client n'a pas `AccederDossier` (liste blanche de `roles/portail.cedar`) : la visibilité n'est
/// pas décidée comme pour le cabinet.
async fn decider_portail(
    garde: &mut Garde,
    tx: &mut TransactionTenant,
    dossier: IdDossier,
) -> Result<(), ErreurApi> {
    if garde.principal.role != Role::Client {
        return Err(ErreurApi::Introuvable);
    }
    // Une seule lecture, quel que soit le cas (dossier inexistant, d'autrui ou non affecté) : la
    // ligne d'affectation porte le dossier (clé étrangère) ; durée comparable, réponse identique.
    let Some(acces) = portail::lire_acces_client(tx, dossier).await? else {
        return Err(ErreurApi::Introuvable);
    };
    let (ressource, entites, contexte) = garde.entites_dossier(dossier, Some(&acces))?;
    if garde.decider_route(ressource, &entites, &contexte) {
        Ok(())
    } else {
        Err(ErreurApi::Introuvable)
    }
}

/// Décision Cedar d'une route de dossier : visibilité du dossier (`AccederDossier`, 404 sinon),
/// puis l'action de la route, sur le dossier ou, pour la portée [`Portee::Brouillon`], sur
/// l'**écriture** du chemin (créateur et contributeurs lus en base sous RLS ; absente : 404).
/// Rend la ressource affinée (brouillon ou écriture validée du chemin) quand la route en vise une.
async fn decider_dossier(
    garde: &mut Garde,
    tx: &mut TransactionTenant,
    route: &Route,
    parametres: &RawPathParams,
    dossier: IdDossier,
) -> Result<Option<RessourceChemin>, ErreurApi> {
    // Dossier lu dans le contexte du cabinet du chemin : absent s'il est d'autrui.
    if lire_dossier(tx, dossier).await?.is_none() {
        return Err(ErreurApi::Introuvable);
    }
    let acces = lire_acces_dossier(tx, dossier).await?;
    let (ressource, mut entites, contexte) = garde.entites_dossier(dossier, acces.as_ref())?;
    // Visibilité d'abord : un dossier non visible est une ressource d'autrui (404).
    if !garde.decider(Action::AccederDossier, ressource, &entites, &contexte) {
        return Err(ErreurApi::Introuvable);
    }
    if route.portee == Portee::EcritureValidee {
        // Écriture validée du chemin, lue sous RLS : absente si elle est d'un autre dossier (404).
        let id = id_chemin(parametres, "ecriture")?;
        if !validation::existe(tx, id).await? {
            return Err(ErreurApi::Introuvable);
        }
        let id_ecriture = id_authz(id, authz::IdEcriture::new)?;
        entites.ajouter(authz::EcritureValidee {
            id: id_ecriture,
            dossier: id_authz(dossier.uuid(), authz::IdDossier::new)?,
        });
        let ressource = Ressource::EcritureValidee(id_ecriture);
        return if garde.decider_route(ressource, &entites, &contexte) {
            Ok(Some(RessourceChemin::EcritureValidee(dossier, id)))
        } else {
            Err(ErreurApi::Interdit)
        };
    }
    if route.portee == Portee::RegleImputation {
        // Règle du chemin, lue sous RLS : absente si elle est d'un autre dossier (404). Les auteurs
        // de ses corrections d'origine fondent la séparation des tâches (ADR 0041 point 3).
        let id = id_chemin(parametres, "regle_imputation")?;
        let Some(auteurs) = crate::base::regles::auteurs_des_corrections(tx, id).await? else {
            return Err(ErreurApi::Introuvable);
        };
        let id_regle = id_authz(id, authz::IdRegle::new)?;
        entites.ajouter(authz::RegleImputation {
            id: id_regle,
            dossier: id_authz(dossier.uuid(), authz::IdDossier::new)?,
            auteurs: auteurs
                .into_iter()
                .map(|u| id_authz(u, authz::IdUtilisateur::new))
                .collect::<Result<Vec<_>, _>>()?,
        });
        let ressource = Ressource::RegleImputation(id_regle);
        return if garde.decider_route(ressource, &entites, &contexte) {
            Ok(Some(RessourceChemin::RegleImputation(dossier, id)))
        } else {
            Err(ErreurApi::Interdit)
        };
    }
    if route.portee != Portee::Brouillon {
        return if garde.decider_route(ressource, &entites, &contexte) {
            Ok(None)
        } else {
            Err(ErreurApi::Interdit)
        };
    }
    // Brouillon du chemin, lu sous RLS : absent s'il est d'un autre dossier (404).
    let id = id_chemin(parametres, "brouillon")?;
    let Some((createur, autres)) = brouillard::contributeurs(tx, id).await? else {
        return Err(ErreurApi::Introuvable);
    };
    let id_ecriture = id_authz(id, authz::IdEcriture::new)?;
    entites.ajouter(authz::EcritureBrouillon {
        id: id_ecriture,
        dossier: id_authz(dossier.uuid(), authz::IdDossier::new)?,
        createur: id_authz(createur, authz::IdUtilisateur::new)?,
        correcteurs: autres
            .into_iter()
            .map(|u| id_authz(u, authz::IdUtilisateur::new))
            .collect::<Result<Vec<_>, _>>()?,
    });
    let ressource = Ressource::EcritureBrouillon(id_ecriture);
    if garde.decider_route(ressource, &entites, &contexte) {
        Ok(Some(RessourceChemin::Brouillon(dossier, id)))
    } else {
        Err(ErreurApi::Interdit)
    }
}

/// Une mutation doit laisser au moins une trace au journal d'audit (ADR 0014 : aucune action
/// sans trace) ; sinon, erreur interne, et la transaction est annulée.
fn exiger_traces(route: &Route, traces: &[super::audit::Trace]) -> Result<(), ErreurApi> {
    if est_mutation(&route.methode.methode()) && traces.is_empty() {
        Err(ErreurApi::Interne(CategorieErreur::Audit))
    } else {
        Ok(())
    }
}

/// Lit le principal et le cabinet du chemin. Non-membre, ou membre suspendu (ADR 0014) : 404,
/// le cabinet est d'autrui (la politique `invariant-appartenance-active` le refuserait aussi).
async fn etablir(
    etat: &Etat,
    action: Action,
    tx: &mut TransactionTenant,
    identite: &super::Identite,
    utilisateur: authz::IdUtilisateur,
) -> Result<Garde, ErreurApi> {
    let id_utilisateur = identite.utilisateur;
    let Some(Appartenance {
        id,
        cabinet,
        utilisateur: membre,
        role: texte_role,
        actif,
    }) = lire_appartenance(tx).await?
    else {
        return Err(ErreurApi::Introuvable);
    };
    if !actif {
        return Err(ErreurApi::Introuvable);
    }
    if membre != id_utilisateur || cabinet != tx.contexte().id_cabinet() {
        return Err(ErreurApi::Interne(CategorieErreur::Donnee));
    }
    let Some(cabinet_lu) = lire_cabinet(tx).await? else {
        return Err(ErreurApi::Introuvable);
    };
    let id_cabinet = id_authz(cabinet_lu.id.uuid(), authz::IdCabinet::new)?;
    Ok(Garde {
        decideur: Arc::clone(&etat.decideur),
        principal: authz::Appartenance {
            id: id_authz(id.uuid(), authz::IdAppartenance::new)?,
            utilisateur,
            cabinet: id_cabinet,
            role: role(&texte_role)?,
            actif,
        },
        cabinet: authz::Cabinet {
            id: id_cabinet,
            separation_des_taches: cabinet_lu.separation_taches,
        },
        session: Session::depuis(identite.derniere_verification, etat.horloge.maintenant()),
        action,
        decidee: None,
        utilisateur: id_utilisateur,
        id_session: identite.session,
        verdict: None,
    })
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;

    /// Refuse un seul dossier, autorise le reste.
    struct RefuseUn(authz::IdDossier);

    impl Decideur for RefuseUn {
        fn verdict(
            &self,
            _: &authz::Appartenance,
            _: Action,
            ressource: Ressource,
            _: &Entites,
            _: &Contexte,
        ) -> Verdict {
            Verdict {
                decision: if ressource == Ressource::Dossier(self.0) {
                    Decision::Refuse
                } else {
                    Decision::Autorise
                },
                politiques: Vec::new(),
            }
        }

        fn verdict_utilisateur(
            &self,
            _: authz::IdUtilisateur,
            _: ActionUtilisateur,
            _: RessourceUtilisateur,
        ) -> Verdict {
            Verdict {
                decision: Decision::Refuse,
                politiques: Vec::new(),
            }
        }

        fn verdict_connexion(&self) -> Verdict {
            Verdict {
                decision: Decision::Refuse,
                politiques: Vec::new(),
            }
        }

        fn verdict_facteur(
            &self,
            _: authz::IdUtilisateur,
            _: ActionFacteur,
            _: authz::IdUtilisateur,
            _: ContexteFacteur,
        ) -> Verdict {
            Verdict {
                decision: Decision::Refuse,
                politiques: Vec::new(),
            }
        }
    }

    fn garde(decideur: Arc<dyn Decideur>, decidee: Option<RessourceChemin>) -> Garde {
        let cabinet = authz::IdCabinet::new(Uuid::new_v4()).unwrap();
        Garde {
            decideur,
            principal: authz::Appartenance {
                id: authz::IdAppartenance::new(Uuid::new_v4()).unwrap(),
                utilisateur: authz::IdUtilisateur::new(Uuid::new_v4()).unwrap(),
                cabinet,
                role: Role::Collaborateur,
                actif: true,
            },
            cabinet: authz::Cabinet {
                id: cabinet,
                separation_des_taches: true,
            },
            session: Session::depuis(OffsetDateTime::UNIX_EPOCH, OffsetDateTime::UNIX_EPOCH),
            action: Action::AccederDossier,
            decidee,
            utilisateur: IdUtilisateur::nouveau(),
            id_session: IdSession::nouveau(),
            verdict: None,
        }
    }

    fn visible(id: IdDossier) -> DossierVisible {
        DossierVisible {
            dossier: Dossier {
                id,
                cabinet: IdCabinet::nouveau(),
                nom: "nom".to_owned(),
                contexte: ContexteDossier {
                    pays: "SN".to_owned(),
                    devise: "XOF".to_owned(),
                    decimales: 0,
                    fuseau: "Africa/Dakar".to_owned(),
                    langue: "fr".to_owned(),
                    forme_juridique: None,
                },
                cree_le: OffsetDateTime::UNIX_EPOCH,
            },
            acces: None,
        }
    }

    #[test]
    fn filtrer_ne_garde_que_les_dossiers_autorises_par_la_decision() {
        let (refuse, admis) = (IdDossier::nouveau(), IdDossier::nouveau());
        let decideur = Arc::new(RefuseUn(authz::IdDossier::new(refuse.uuid()).unwrap()));
        let g = garde(decideur, Some(RessourceChemin::DossiersDuCabinet));
        let autorises = g.filtrer(vec![visible(refuse), visible(admis)]).unwrap();
        assert_eq!(
            autorises
                .iter()
                .map(DossierAutorise::id)
                .collect::<Vec<_>>(),
            vec![admis]
        );
    }

    #[test]
    fn la_garde_ne_fabrique_rien_hors_de_la_ressource_decidee() {
        let decideur: Arc<dyn Decideur> =
            Arc::new(RefuseUn(authz::IdDossier::new(Uuid::new_v4()).unwrap()));
        let d = IdDossier::nouveau();
        // Liste demandée alors que la route ne porte pas sur les dossiers du cabinet.
        for decidee in [
            None,
            Some(RessourceChemin::Cabinet),
            Some(RessourceChemin::Dossier(d)),
        ] {
            assert_eq!(
                garde(Arc::clone(&decideur), decidee).filtrer(vec![visible(d)]),
                Err(ErreurApi::Interne(CategorieErreur::Donnee))
            );
        }
        // Dossier du chemin : seulement celui qui a été décidé.
        let g = garde(Arc::clone(&decideur), Some(RessourceChemin::Dossier(d)));
        assert!(g.dossier_du_chemin(visible(d).dossier).is_ok());
        assert_eq!(
            g.dossier_du_chemin(visible(IdDossier::nouveau()).dossier),
            Err(ErreurApi::Introuvable)
        );
        let g = garde(decideur, None);
        assert_eq!(
            g.dossier_du_chemin(visible(d).dossier),
            Err(ErreurApi::Introuvable)
        );
    }

    #[test]
    fn une_mutation_sans_trace_est_refusee() {
        use super::super::audit::Trace;
        use super::super::routes::{Methode, ROUTES};
        let trace = Trace::new(PorteeAudit::Cabinet, "cabinet", Uuid::new_v4());
        // Toute méthode qui n'est ni `GET`, `HEAD` ni `OPTIONS` (`csrf::est_mutation`, la définition
        // du pipeline) : les `POST` et les `DELETE`.
        let mutations: Vec<_> = ROUTES
            .iter()
            .filter(|r| r.methode != Methode::Get && r.portee.du_cabinet())
            .collect();
        let (posts, suppressions) = (
            mutations
                .iter()
                .filter(|r| r.methode == Methode::Post)
                .count(),
            mutations
                .iter()
                .filter(|r| r.methode == Methode::Delete)
                .count(),
        );
        // 38 en L2 et à la PR 6 de L3, plus celles de L3 (trésorerie, tiers, relevés, échéancier,
        // lettrage, fusion et anonymisation des tiers, import des relevés, prélèvements, pointage,
        // figement d'un état de rapprochement, libération de la quarantaine d'une pièce,
        // retraitement d'une pièce), et celles du portail (L4 PR 13a : invitation d'un client,
        // affectation d'un client, dépôt du client), et la revue et l'import d'un relevé PDF ou
        // image (L4 PR 12a-2 : correction, import), et les règles d'imputation (L4 PR 11a :
        // création, désactivation ; PR 11b : activation), et la décision sur un doublon (L4 PR
        // 10b), et l'émission d'une adresse de dépôt par courriel (L4 PR 14b-1), et les demandes au client (L4 PR 13b-1 : création, annulation ; PR 13b-2 : clôture, réponse du client ; PR 13b-2b-1 : matérialisation de la réponse), et la validation par lot des « élevés » (L4 PR 16a-2), et le rejet d'une proposition de l'IA (L4 PR 16a-4), et le rejet d'une règle apprise proposée (L4 PR 17-1), et l'écriture des paramètres IA du dossier (L4 PR 17-2) : 90 `POST`.
        assert_eq!(posts, 90);
        // `DELETE` : sept retraits ou annulations du module d'administration (L2, PR 9 ; L4 PR
        // 13a : retrait d'un client) et la révocation de l'adresse de dépôt (L4 PR 14b-1).
        assert_eq!(suppressions, 8);
        for route in mutations {
            assert_eq!(
                exiger_traces(route, &[]),
                Err(ErreurApi::Interne(CategorieErreur::Audit)),
                "{}",
                route.chemin
            );
            assert_eq!(exiger_traces(route, std::slice::from_ref(&trace)), Ok(()));
        }
        // Une lecture n'en exige pas.
        for route in ROUTES.iter().filter(|r| r.methode == Methode::Get) {
            assert_eq!(exiger_traces(route, &[]), Ok(()));
        }
    }

    #[test]
    fn une_portee_incoherente_est_une_erreur_interne() {
        let interne = Err(ErreurApi::Interne(CategorieErreur::Donnee));
        assert_eq!(ressource_chemin(Portee::Dossier, None), interne);
        assert_eq!(
            ressource_chemin(Portee::Cabinet, Some(IdDossier::nouveau())),
            interne
        );
        assert_eq!(
            ressource_chemin(Portee::DossiersDuCabinet, Some(IdDossier::nouveau())),
            interne
        );
        assert_eq!(
            ressource_chemin(Portee::Cabinet, None),
            Ok(RessourceChemin::Cabinet)
        );
    }
}
