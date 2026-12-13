// Acteur IA (lot L4, ADR 0037 points 1 et 2 ; règle absolue 6 : l'IA propose, l'humain valide).
//
// Le principal `AgentIA` est distinct de l'appartenance et de l'utilisateur : les invariants de
// cabinet (`invariants.cedar`) ne le visent pas, ses interdictions sont ici. Il n'a que deux
// actions, sur le dossier de la tâche ; une interdiction l'emporte sur toute autorisation ajoutée
// plus tard.

// Lire le contexte d'imputation (lecture seule) et proposer au brouillard (seule écriture) : sur
// un dossier, rien d'autre. Le schéma n'admet déjà aucune autre action pour ce principal ;
// l'interdiction ci-dessous le redit sans dépendre du schéma.
@id("adr0037-agent-ia-deux-actions")
permit (
  principal is Sigma::AgentIA,
  action in [
    Sigma::Action::"LireContexteImputation",
    Sigma::Action::"ProposerAuBrouillard"
  ],
  resource is Sigma::Dossier
);

// Interdiction de tout le reste, en une seule politique : toute autre action est refusée à
// l'acteur IA (y compris une action ajoutée plus tard : le test de `crates/authz/src/ia.rs`
// parcourt `Action::TOUTES` et `ActionUtilisateur::TOUTES`), et même une des deux actions est
// refusée si le dossier ne descend pas du cabinet de la tâche (cloisonnement entre cabinets).
// Une seule politique, car la validation stricte rejette comme « impossible » une interdiction
// qui ne viserait que les actions que le schéma n'admet déjà pas pour ce principal (même cas que
// la remarque de `invariants.cedar` sur le principal Utilisateur).
@id("adr0037-agent-ia-deux-actions-du-cabinet-de-la-tache")
forbid (principal is Sigma::AgentIA, action, resource)
unless {
  action in [
    Sigma::Action::"LireContexteImputation",
    Sigma::Action::"ProposerAuBrouillard"
  ] &&
  resource in context.cabinet
};
