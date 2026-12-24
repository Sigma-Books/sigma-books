// Dépôt par courriel (lot L4, PR 14b-2 ; ADR 0044 amendement du 2026-12-23, point 6 ; ADR 0042
// point 6 ; règle absolue 6 : l'IA propose, l'humain valide ; menaces F10.1 à F10.5).
//
// Le principal `DepotCourriel` (l'utilisateur technique `depot_courriel`) est distinct de
// l'appartenance, de l'utilisateur et de l'acteur IA : les invariants de cabinet
// (`invariants.cedar`) ne le visent pas, ses interdictions sont ici. Il n'a qu'une action, sur le
// dossier de l'adresse qui a reçu le courriel ; une interdiction l'emporte sur toute autorisation
// ajoutée plus tard.

// Déposer une pièce jointe : sur un dossier, et seulement si l'adresse est vivante. Le schéma
// n'admet déjà aucune autre action pour ce principal ; l'interdiction ci-dessous le redit sans
// dépendre du schéma.
@id("adr0044-depot-courriel-une-action")
permit (
  principal is Sigma::DepotCourriel,
  action == Sigma::Action::"DeposerPieceParCourriel",
  resource is Sigma::Dossier
) when {
  context.adresse_vivante
};

// Interdiction de tout le reste, en une seule politique : toute autre action est refusée à ce
// principal (y compris une action ajoutée plus tard : le test de `crates/authz/src/courriel.rs`
// parcourt `Action::TOUTES`, `ActionUtilisateur::TOUTES`, les actions des facteurs et celles de
// l'acteur IA), et même l'action permise est refusée si le dossier ne descend pas du cabinet de
// l'adresse (cloisonnement entre cabinets), si ce n'est pas le dossier de l'adresse (deux dossiers
// d'un même cabinet), ou si l'adresse n'est pas vivante. Une seule
// politique : la validation stricte rejette comme « impossible » une interdiction qui ne viserait
// que des actions que le schéma n'admet déjà pas pour ce principal (même cas que `agent_ia.cedar`).
@id("adr0044-depot-courriel-une-action-du-cabinet-de-l-adresse")
forbid (principal is Sigma::DepotCourriel, action, resource)
unless {
  action == Sigma::Action::"DeposerPieceParCourriel" &&
  resource == context.dossier &&
  resource in context.cabinet &&
  context.adresse_vivante
};
