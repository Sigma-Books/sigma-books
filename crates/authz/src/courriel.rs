//! Domaine « dépôt par courriel » (lot L4, PR 14b-2 ; ADR 0044, amendement du 2026-12-23, point 6 ;
//! ADR 0042 point 6 ; règle absolue 6) : le principal du webhook, son unique action et sa décision
//! (`politiques/schema/courriel.cedarschema`, `politiques/depot_courriel.cedar`).
//!
//! # Un principal distinct
//! L'appelant du webhook est authentifié par la **signature** de la requête, non par un compte :
//! [`IdDepotCourriel`] (l'utilisateur technique `depot_courriel`, ADR 0037 point 4) n'est ni une
//! appartenance, ni un utilisateur, ni l'acteur IA ; il n'a aucun rôle ni session. Il n'a que
//! [`ActionCourriel::DeposerPieceParCourriel`], sur **le dossier de l'adresse** qui a reçu le
//! message, dans le cabinet de cette adresse, tant que l'adresse est **vivante**. Chaque dépôt est
//! décidé ici : la dérogation « système sans décision » de l'ADR 0025 ne le couvre pas.
//!
//! # Contrôles au chargement
//! L'action existe au schéma avec le principal `DepotCourriel` et la ressource `Dossier` ; ce
//! principal n'est admis par aucune autre action, sur aucune autre ressource ; aucune autre
//! principal (appartenance, utilisateur, acteur IA…) n'est admis pour cette action. Sinon le
//! serveur refuse de démarrer.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use cedar_policy::{
    Context, Entities, Entity, EntityTypeName, EntityUid, Request, RestrictedExpression, Schema,
};

use crate::{
    Autorisation, ESPACE, ErreurChargement, IdCabinet, IdDepotCourriel, IdDossier, Types, Verdict,
    reference, uid,
};

macro_rules! actions_courriel {
    ($( $(#[$doc:meta])* $variante:ident ),+ $(,)?) => {
        /// Les seules actions du dépôt par courriel (ADR 0044 point 6), sur le dossier de l'adresse.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ActionCourriel {
            $( $(#[$doc])* $variante, )+
        }

        impl ActionCourriel {
            /// Toutes les actions du dépôt par courriel.
            pub const TOUTES: &'static [ActionCourriel] = &[ $( ActionCourriel::$variante, )+ ];

            /// Identifiant de l'action dans le schéma (`Sigma::Action::"…"`), repris par le
            /// journal d'audit (clé `action=`).
            #[must_use]
            pub const fn nom(self) -> &'static str {
                match self { $( ActionCourriel::$variante => stringify!($variante), )+ }
            }
        }
    };
}

actions_courriel! {
    /// Dépose une pièce jointe d'un courriel reçu : pièce de source `courriel`, première ligne de
    /// traitement, tâche d'analyse, registre et audit ; aucune lecture ni écriture du comptable.
    DeposerPieceParCourriel,
}

/// Actions du dépôt par courriel, vérifiées contre le schéma au chargement.
#[derive(Debug, Clone)]
pub(crate) struct ActionsCourriel {
    actions: HashMap<ActionCourriel, EntityUid>,
    depot: EntityTypeName,
}

/// Nombre d'actions du dépôt par courriel au schéma.
pub(crate) const NOMBRE_ACTIONS: usize = ActionCourriel::TOUTES.len();

impl ActionsCourriel {
    /// Vérifie les actions du dépôt par courriel et le cloisonnement de son principal.
    pub(crate) fn verifier(schema: &Schema, types: &Types) -> Result<Self, ErreurChargement> {
        let t = |nom: &str| {
            EntityTypeName::from_str(&format!("{ESPACE}::{nom}"))
                .map_err(|e| ErreurChargement::Schema(e.to_string()))
        };
        let depot = t("DepotCourriel")?;
        let type_action = t("Action")?;
        let applicables = |principal: &EntityTypeName, ressource: &EntityTypeName| {
            schema
                .actions_for_principal_and_resource(principal, ressource)
                .cloned()
                .collect::<HashSet<EntityUid>>()
        };
        let mut actions = HashMap::new();
        for action in ActionCourriel::TOUTES {
            let id = uid(&type_action, action.nom());
            if !applicables(&depot, &types.dossier).contains(&id) {
                return Err(ErreurChargement::Actions(format!(
                    "{} : absente du schéma ou mauvais type de principal ou de ressource",
                    action.nom()
                )));
            }
            actions.insert(*action, id);
        }
        // Le principal n'agit que par ces actions, sur le seul dossier ; aucun autre principal
        // n'agit par elles (tous les types d'entités du schéma).
        let attendues: HashSet<EntityUid> = actions.values().cloned().collect();
        for cible in schema.entity_types() {
            if let Some(action) = applicables(&depot, cible)
                .into_iter()
                .find(|a| cible != &types.dossier || !attendues.contains(a))
            {
                return Err(ErreurChargement::Actions(format!(
                    "{action} : principal {depot} admis sur {cible}"
                )));
            }
            for principal in schema.entity_types().filter(|p| *p != &depot) {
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
        Ok(Self { actions, depot })
    }
}

impl Autorisation {
    /// Décide si l'utilisateur technique `depot` peut effectuer `action` sur le dossier `dossier`
    /// de l'adresse de dépôt. `cabinet_du_dossier` est le cabinet du dossier lu en base sous RLS ;
    /// `dossier_de_l_adresse` et `cabinet_de_l_adresse` ceux de l'adresse trouvée par l'empreinte de
    /// son jeton : le dossier visé doit être **ce dossier** et descendre de ce cabinet. `adresse_vivante` : l'adresse n'est ni révoquée ni régénérée (lue en
    /// base). Toute anomalie donne un refus.
    #[allow(clippy::too_many_arguments)]
    pub fn verdict_depot_courriel(
        &self,
        depot: IdDepotCourriel,
        action: ActionCourriel,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        dossier_de_l_adresse: IdDossier,
        cabinet_de_l_adresse: IdCabinet,
        adresse_vivante: bool,
    ) -> Verdict {
        self.evaluer_depot_courriel(
            depot,
            action,
            dossier,
            cabinet_du_dossier,
            dossier_de_l_adresse,
            cabinet_de_l_adresse,
            adresse_vivante,
        )
        .unwrap_or_else(|()| Verdict::refus())
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluer_depot_courriel(
        &self,
        depot: IdDepotCourriel,
        action: ActionCourriel,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        dossier_de_l_adresse: IdDossier,
        cabinet_de_l_adresse: IdCabinet,
        adresse_vivante: bool,
    ) -> Result<Verdict, ()> {
        let action = self.courriel.actions.get(&action).ok_or(())?.clone();
        let (requete, entites) = self.requete_depot_courriel(
            depot,
            action,
            dossier,
            cabinet_du_dossier,
            dossier_de_l_adresse,
            cabinet_de_l_adresse,
            adresse_vivante,
            true,
        )?;
        self.repondre(&requete, &entites)
    }

    /// La requête et ses entités ; `valider` : contre le schéma (chemin de production). Sans
    /// schéma, la requête peut nommer une action que le schéma n'admet pas pour ce principal :
    /// c'est ce que le test d'invariant utilise pour faire parler les `forbid`.
    #[allow(clippy::too_many_arguments)]
    fn requete_depot_courriel(
        &self,
        depot: IdDepotCourriel,
        action: EntityUid,
        dossier: IdDossier,
        cabinet_du_dossier: IdCabinet,
        dossier_de_l_adresse: IdDossier,
        cabinet_de_l_adresse: IdCabinet,
        adresse_vivante: bool,
        valider: bool,
    ) -> Result<(Request, Entities), ()> {
        let t = &self.types;
        let schema = valider.then_some(&self.schema);
        let id_depot = uid(&self.courriel.depot, depot);
        let id_dossier = uid(&t.dossier, dossier);
        let contexte = Context::from_pairs([
            (
                "cabinet".to_string(),
                reference(&t.cabinet, cabinet_de_l_adresse),
            ),
            (
                "dossier".to_string(),
                reference(&t.dossier, dossier_de_l_adresse),
            ),
            (
                "adresse_vivante".to_string(),
                RestrictedExpression::new_bool(adresse_vivante),
            ),
        ])
        .map_err(|_| ())?;
        let requete = Request::new(
            id_depot.clone(),
            action,
            id_dossier.clone(),
            contexte,
            schema,
        )
        .map_err(|_| ())?;
        let entites = Entities::from_entities(
            [
                Entity::new_no_attrs(id_depot, HashSet::new()),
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
    use crate::{Action, ActionIa, ActionUtilisateur, Decision, uid};

    fn id(n: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(n)
    }

    fn depot() -> IdDepotCourriel {
        IdDepotCourriel::new(id(1)).unwrap()
    }
    fn dossier() -> IdDossier {
        IdDossier::new(id(2)).unwrap()
    }
    fn cabinet(n: u128) -> IdCabinet {
        IdCabinet::new(id(n)).unwrap()
    }

    #[test]
    fn l_action_est_autorisee_au_cabinet_de_l_adresse_vivante() {
        let a = Autorisation::charger().unwrap();
        for action in ActionCourriel::TOUTES {
            let v = a.verdict_depot_courriel(
                depot(),
                *action,
                dossier(),
                cabinet(10),
                dossier(),
                cabinet(10),
                true,
            );
            assert_eq!(v.decision, Decision::Autorise, "{action:?}");
            assert_eq!(v.politiques, ["adr0044-depot-courriel-une-action"]);
        }
    }

    #[test]
    fn un_dossier_d_un_autre_cabinet_que_celui_de_l_adresse_est_refuse() {
        let a = Autorisation::charger().unwrap();
        for action in ActionCourriel::TOUTES {
            let v = a.verdict_depot_courriel(
                depot(),
                *action,
                dossier(),
                cabinet(10),
                dossier(),
                cabinet(11),
                true,
            );
            assert_eq!(v.decision, Decision::Refuse, "{action:?}");
            assert_eq!(
                v.politiques,
                ["adr0044-depot-courriel-une-action-du-cabinet-de-l-adresse"]
            );
        }
    }

    #[test]
    fn un_dossier_autre_que_celui_de_l_adresse_est_refuse_meme_dans_son_cabinet() {
        let a = Autorisation::charger().unwrap();
        let autre = IdDossier::new(id(3)).unwrap();
        for action in ActionCourriel::TOUTES {
            // Même cabinet, adresse vivante : seul le dossier diffère.
            let v = a.verdict_depot_courriel(
                depot(),
                *action,
                dossier(),
                cabinet(10),
                autre,
                cabinet(10),
                true,
            );
            assert_eq!(v.decision, Decision::Refuse, "{action:?}");
            assert_eq!(
                v.politiques,
                ["adr0044-depot-courriel-une-action-du-cabinet-de-l-adresse"]
            );
        }
    }

    #[test]
    fn une_adresse_revoquee_ou_regeneree_ne_depose_rien() {
        let a = Autorisation::charger().unwrap();
        for action in ActionCourriel::TOUTES {
            let v = a.verdict_depot_courriel(
                depot(),
                *action,
                dossier(),
                cabinet(10),
                dossier(),
                cabinet(10),
                false,
            );
            assert_eq!(v.decision, Decision::Refuse, "{action:?}");
            assert_eq!(
                v.politiques,
                ["adr0044-depot-courriel-une-action-du-cabinet-de-l-adresse"]
            );
        }
    }

    /// Règle absolue 6, niveau Cedar : toute action du schéma hors celle du dépôt est refusée à
    /// ce principal **par une interdiction**, même si le schéma l'admettait. La requête n'est pas
    /// validée par le schéma (sinon le refus viendrait de lui) : seules les politiques décident.
    /// Le test parcourt toutes les actions des autres domaines (`Action::TOUTES`,
    /// `ActionUtilisateur::TOUTES`, facteurs, acteur IA) : une action future est couverte sans
    /// qu'on le réécrive.
    #[test]
    fn toute_autre_action_est_refusee_au_depot_par_une_interdiction() {
        let a = Autorisation::charger().unwrap();
        let type_action = EntityTypeName::from_str("Sigma::Action").unwrap();
        let autres: Vec<&str> = Action::TOUTES
            .iter()
            .map(|a| a.nom())
            .chain(ActionUtilisateur::TOUTES.iter().map(|a| a.nom()))
            .chain(ActionIa::TOUTES.iter().map(|a| a.nom()))
            .chain(crate::facteurs::noms_actions())
            .collect();
        assert!(autres.len() > 60);
        for nom in autres {
            let action: EntityUid = uid(&type_action, nom);
            let (requete, entites) = a
                .requete_depot_courriel(
                    depot(),
                    action,
                    dossier(),
                    cabinet(10),
                    dossier(),
                    cabinet(10),
                    true,
                    false,
                )
                .unwrap();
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
                ["adr0044-depot-courriel-une-action-du-cabinet-de-l-adresse"],
                "{nom}"
            );
        }
    }

    /// Même par le chemin validé : aucune autre action n'est même formulable pour ce principal.
    #[test]
    fn le_schema_n_admet_qu_une_action_pour_le_depot() {
        let a = Autorisation::charger().unwrap();
        let dossier_type = EntityTypeName::from_str("Sigma::Dossier").unwrap();
        let admises: HashSet<String> = a
            .schema
            .actions_for_principal_and_resource(&a.courriel.depot, &dossier_type)
            .map(ToString::to_string)
            .collect();
        let attendues: HashSet<String> = ActionCourriel::TOUTES
            .iter()
            .map(|x| format!("Sigma::Action::\"{}\"", x.nom()))
            .collect();
        assert_eq!(admises, attendues);
    }

    /// Les acteurs des autres domaines ne peuvent pas déposer par courriel : une action de
    /// l'acteur IA ou d'une appartenance n'est jamais accordée au principal du dépôt, et
    /// réciproquement (symétrie vérifiée au chargement).
    #[test]
    fn un_schema_qui_ouvre_une_autre_action_au_depot_empeche_le_chargement() {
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
            // Le dépôt obtient une action d'appartenance (écriture validée comprise).
            (
                "action ValiderEcriture appliesTo { principal: Appartenance,",
                "action ValiderEcriture appliesTo { principal: [Appartenance, DepotCourriel],",
            ),
            // Le dépôt obtient une action de l'acteur IA.
            (
                "action ProposerAuBrouillard appliesTo { principal: AgentIA,",
                "action ProposerAuBrouillard appliesTo { principal: [AgentIA, DepotCourriel],",
            ),
            // L'acteur IA obtient l'action du dépôt.
            (
                "action DeposerPieceParCourriel appliesTo {\n    principal: DepotCourriel,",
                "action DeposerPieceParCourriel appliesTo {\n    principal: [DepotCourriel, AgentIA],",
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
