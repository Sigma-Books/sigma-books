//! Domaine « IA » (lot L4, ADR 0037 points 1 et 2 ; règle absolue 6) : l'acteur IA, ses deux
//! actions et leur décision (`politiques/schema/ia.cedarschema`, `politiques/agent_ia.cedar`).
//!
//! # Un principal distinct
//! L'acteur IA ([`IdAgentIa`], l'utilisateur technique `ia`) n'est ni une appartenance ni un
//! utilisateur : il n'a aucun cabinet, aucun rôle, aucune session. Il agit pour **la tâche d'un
//! dossier** et n'a que [`ActionIa::LireContexteImputation`] (lecture seule) et
//! [`ActionIa::ProposerAuBrouillard`] (seule écriture, sans effet comptable avant la validation
//! humaine). Chaque accès, lecture comprise, est décidé ici : la dérogation « système sans
//! décision » de l'ADR 0025 ne le couvre pas (C17).
//!
//! # Contrôles au chargement
//! Les deux actions existent au schéma avec le principal `AgentIA` et la ressource `Dossier` ; ce
//! principal n'est admis par aucune autre action ; aucune action d'appartenance ni d'utilisateur
//! n'admet ce principal et aucune des deux actions de l'IA n'admet un autre principal. Sinon le
//! serveur refuse de démarrer.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use cedar_policy::{
    Context, Entities, Entity, EntityTypeName, EntityUid, Request, RestrictedExpression, Schema,
};

use crate::{
    Autorisation, ESPACE, ErreurChargement, IdAgentIa, IdCabinet, IdDossier, Types, Verdict,
    reference, uid,
};

macro_rules! actions_ia {
    ($( $(#[$doc:meta])* $variante:ident ),+ $(,)?) => {
        /// Les seules actions de l'acteur IA (ADR 0037 point 1), sur le dossier de la tâche.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ActionIa {
            $( $(#[$doc])* $variante, )+
        }

        impl ActionIa {
            /// Toutes les actions de l'acteur IA.
            pub const TOUTES: &'static [ActionIa] = &[ $( ActionIa::$variante, )+ ];

            /// Identifiant de l'action dans le schéma (`Sigma::Action::"…"`), repris par le
            /// journal d'audit (clé `action=`).
            #[must_use]
            pub const fn nom(self) -> &'static str {
                match self { $( ActionIa::$variante => stringify!($variante), )+ }
            }
        }
    };
}

actions_ia! {
    /// Lecture seule du contexte d'imputation : historique validé du tiers, plan des comptes,
    /// tiers et coordonnées bancaires, journaux, paramètres, pièces, règles.
    LireContexteImputation,
    /// Seule écriture de l'IA : brouillon et lignes, données dérivées, propositions, coûts.
    ProposerAuBrouillard,
}

/// Actions de l'acteur IA, vérifiées contre le schéma au chargement.
#[derive(Debug, Clone)]
pub(crate) struct ActionsIa {
    actions: HashMap<ActionIa, EntityUid>,
    agent: EntityTypeName,
}

/// Nombre d'actions de l'acteur IA au schéma.
pub(crate) const NOMBRE_ACTIONS: usize = ActionIa::TOUTES.len();

impl ActionsIa {
    /// Vérifie les actions de l'acteur IA et le cloisonnement de son principal.
    pub(crate) fn verifier(schema: &Schema, types: &Types) -> Result<Self, ErreurChargement> {
        let t = |nom: &str| {
            EntityTypeName::from_str(&format!("{ESPACE}::{nom}"))
                .map_err(|e| ErreurChargement::Schema(e.to_string()))
        };
        let agent = t("AgentIA")?;
        let type_action = t("Action")?;
        let applicables = |principal: &EntityTypeName, ressource: &EntityTypeName| {
            schema
                .actions_for_principal_and_resource(principal, ressource)
                .cloned()
                .collect::<HashSet<EntityUid>>()
        };
        let mut actions = HashMap::new();
        for action in ActionIa::TOUTES {
            let id = uid(&type_action, action.nom());
            if !applicables(&agent, &types.dossier).contains(&id) {
                return Err(ErreurChargement::Actions(format!(
                    "{} : absente du schéma ou mauvais type de principal ou de ressource",
                    action.nom()
                )));
            }
            actions.insert(*action, id);
        }
        // Le principal n'agit que par ces deux actions, sur aucune autre ressource ; aucun autre
        // principal n'agit par elles (tous les types d'entités du schéma).
        let attendues: HashSet<EntityUid> = actions.values().cloned().collect();
        for cible in schema.entity_types() {
            if let Some(action) = applicables(&agent, cible)
                .into_iter()
                .find(|a| cible != &types.dossier || !attendues.contains(a))
            {
                return Err(ErreurChargement::Actions(format!(
                    "{action} : principal {agent} admis sur {cible}"
                )));
            }
            for principal in schema.entity_types().filter(|p| *p != &agent) {
                if let Some(action) = applicables(principal, cible)
                    .into_iter()
                    .find(|a| attendues.contains(a))
                {
                    return Err(ErreurChargement::Actions(format!(
                        "{action} : principal {principal} admis sur {cible}"
                    )));
                }
            }
        }
        Ok(Self { actions, agent })
    }
}

impl Autorisation {
    /// Décide si l'acteur IA `agent` peut effectuer `action` sur le dossier `dossier` de la
    /// tâche. `cabinet_du_dossier` est le cabinet du dossier lu en base sous RLS ;
    /// `cabinet_de_la_tache` celui de la tâche de la file : le dossier doit en descendre. Toute
    /// anomalie donne un refus.
    pub fn verdict_agent_ia(
        &self,
        agent: IdAgentIa,
        action: ActionIa,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        cabinet_de_la_tache: IdCabinet,
    ) -> Verdict {
        self.evaluer_agent_ia(
            agent,
            action,
            dossier,
            cabinet_du_dossier,
            cabinet_de_la_tache,
        )
        .unwrap_or_else(|()| Verdict::refus())
    }

    fn evaluer_agent_ia(
        &self,
        agent: IdAgentIa,
        action: ActionIa,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        cabinet_de_la_tache: IdCabinet,
    ) -> Result<Verdict, ()> {
        let action = self.ia.actions.get(&action).ok_or(())?.clone();
        let (requete, entites) = self.requete_agent_ia(
            agent,
            action,
            dossier,
            cabinet_du_dossier,
            cabinet_de_la_tache,
            true,
        )?;
        self.repondre(&requete, &entites)
    }

    /// La requête et ses entités ; `valider` : contre le schéma (chemin de production). Sans
    /// schéma, la requête peut nommer une action que le schéma n'admet pas pour ce principal :
    /// c'est ce que le test d'invariant utilise pour faire parler les `forbid`.
    fn requete_agent_ia(
        &self,
        agent: IdAgentIa,
        action: EntityUid,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        cabinet_de_la_tache: IdCabinet,
        valider: bool,
    ) -> Result<(Request, Entities), ()> {
        let t = &self.types;
        let schema = valider.then_some(&self.schema);
        let id_agent = uid(&self.ia.agent, agent);
        let id_dossier = uid(&t.dossier, dossier);
        let contexte = Context::from_pairs([(
            "cabinet".to_string(),
            reference(&t.cabinet, cabinet_de_la_tache),
        )])
        .map_err(|_| ())?;
        let requete = Request::new(
            id_agent.clone(),
            action,
            id_dossier.clone(),
            contexte,
            schema,
        )
        .map_err(|_| ())?;
        let entites = Entities::from_entities(
            [
                Entity::new_no_attrs(id_agent, HashSet::new()),
                Entity::new(
                    id_dossier,
                    HashMap::new(),
                    HashSet::from([uid(&t.cabinet, cabinet_du_dossier)]),
                )
                .map_err(|_| ())?,
                Entity::new(
                    uid(&t.cabinet, cabinet_du_dossier),
                    [(
                        "separation_des_taches".to_string(),
                        RestrictedExpression::new_bool(true),
                    )]
                    .into_iter()
                    .collect(),
                    HashSet::new(),
                )
                .map_err(|_| ())?,
            ],
            schema,
        )
        .map_err(|_| ())?;
        Ok((requete, entites))
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use cedar_policy::{EntityTypeName, EntityUid};

    use super::*;
    use crate::{Action, ActionUtilisateur, Decision, uid};

    fn id(n: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(n)
    }

    fn agent() -> IdAgentIa {
        IdAgentIa::new(id(1)).unwrap()
    }
    fn dossier() -> IdDossier {
        IdDossier::new(id(2)).unwrap()
    }
    fn cabinet(n: u128) -> IdCabinet {
        IdCabinet::new(id(n)).unwrap()
    }

    #[test]
    fn les_deux_actions_de_l_ia_sont_autorisees_au_cabinet_de_la_tache() {
        let a = Autorisation::charger().unwrap();
        for action in ActionIa::TOUTES {
            let v = a.verdict_agent_ia(agent(), *action, dossier(), cabinet(10), cabinet(10));
            assert_eq!(v.decision, Decision::Autorise, "{action:?}");
            assert_eq!(v.politiques, ["adr0037-agent-ia-deux-actions"]);
        }
    }

    #[test]
    fn un_dossier_d_un_autre_cabinet_que_celui_de_la_tache_est_refuse() {
        let a = Autorisation::charger().unwrap();
        for action in ActionIa::TOUTES {
            let v = a.verdict_agent_ia(agent(), *action, dossier(), cabinet(10), cabinet(11));
            assert_eq!(v.decision, Decision::Refuse, "{action:?}");
            assert_eq!(
                v.politiques,
                ["adr0037-agent-ia-deux-actions-du-cabinet-de-la-tache"]
            );
        }
    }

    /// Règle absolue 6, niveau Cedar : toute action du schéma hors les deux de l'IA est refusée
    /// à l'acteur IA **par une interdiction**, même si le schéma l'admettait. La requête n'est
    /// pas validée par le schéma (sinon le refus viendrait de lui) : seules les politiques
    /// décident. Le test parcourt `Action::TOUTES` et `ActionUtilisateur::TOUTES` : une action
    /// future est couverte sans qu'on le réécrive.
    #[test]
    fn toute_autre_action_est_refusee_a_l_ia_par_une_interdiction() {
        let a = Autorisation::charger().unwrap();
        let type_action = EntityTypeName::from_str("Sigma::Action").unwrap();
        let autres: Vec<&str> = Action::TOUTES
            .iter()
            .map(|a| a.nom())
            .chain(ActionUtilisateur::TOUTES.iter().map(|a| a.nom()))
            .chain(crate::facteurs::noms_actions())
            .collect();
        assert!(autres.len() > 60);
        for nom in autres {
            let action: EntityUid = uid(&type_action, nom);
            let (requete, entites) = a
                .requete_agent_ia(agent(), action, dossier(), cabinet(10), cabinet(10), false)
                .unwrap();
            // Sans le schéma, une politique de rôle (`principal.role`) échoue sur ce principal
            // sans attribut : on lit donc la réponse brute, où l'interdiction reste déterminante.
            let reponse = a
                .autorisateur
                .is_authorized(&requete, &a.politiques, &entites);
            assert_eq!(reponse.decision(), cedar_policy::Decision::Deny, "{nom}");
            let raisons: Vec<String> = reponse
                .diagnostics()
                .reason()
                .map(ToString::to_string)
                .collect();
            assert_eq!(
                raisons,
                ["adr0037-agent-ia-deux-actions-du-cabinet-de-la-tache"],
                "{nom}"
            );
        }
    }

    /// Même par le chemin validé : aucune autre action n'est même formulable pour ce principal.
    #[test]
    fn le_schema_n_admet_que_deux_actions_pour_l_ia() {
        let a = Autorisation::charger().unwrap();
        let dossier_type = EntityTypeName::from_str("Sigma::Dossier").unwrap();
        let admises: HashSet<String> = a
            .schema
            .actions_for_principal_and_resource(&a.ia.agent, &dossier_type)
            .map(ToString::to_string)
            .collect();
        let attendues: HashSet<String> = ActionIa::TOUTES
            .iter()
            .map(|x| format!("Sigma::Action::\"{}\"", x.nom()))
            .collect();
        assert_eq!(admises, attendues);
    }

    #[test]
    fn un_schema_qui_ouvre_une_autre_action_a_l_ia_empeche_le_chargement() {
        let ouvert = |de: &str, vers: &str| {
            let schema: Vec<(&str, String)> = crate::SCHEMA
                .iter()
                .map(|(n, t)| (*n, t.replacen(de, vers, 1)))
                .collect();
            let fragments: Vec<(&str, &str)> =
                schema.iter().map(|(n, t)| (*n, t.as_str())).collect();
            Autorisation::charger_depuis(&fragments, &[])
        };
        assert!(ouvert("", "").is_ok());
        for (de, vers) in [
            // L'IA obtient une action d'appartenance (écriture validée comprise).
            (
                "action ValiderEcriture appliesTo { principal: Appartenance,",
                "action ValiderEcriture appliesTo { principal: [Appartenance, AgentIA],",
            ),
            // Une appartenance obtient une action de l'IA.
            (
                "action ProposerAuBrouillard appliesTo { principal: AgentIA,",
                "action ProposerAuBrouillard appliesTo { principal: [AgentIA, Appartenance],",
            ),
        ] {
            let fragment_ok = crate::SCHEMA.iter().any(|(_, t)| t.contains(de));
            assert!(fragment_ok, "{de}");
            assert!(
                matches!(ouvert(de, vers), Err(ErreurChargement::Actions(_))),
                "{vers}"
            );
        }
    }
}
