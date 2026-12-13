// Autorisations du client sur le portail (lot L4, ADR 0037 point 6, ADR 0042 ; spec §20 amendée
// par #316). Le client agit sur les dossiers auxquels il est affecté (invariant d'affectation,
// `invariants.cedar`) et sur rien d'autre : une interdiction explicite lui retire tout le
// comptable, quelles que soient les autorisations ajoutées plus tard.

// §20 : déposer des pièces (« ses dossiers »), répondre aux demandes, déposer un fichier de
// relevé ou de données, lire ses pièces et leur suivi, consulter les indicateurs du portail.
@id("adr0042-client-portail")
permit (
  principal,
  action in [
    Sigma::Action::"DeposerPiece",
    Sigma::Action::"RepondreDemande",
    Sigma::Action::"DeposerFichierDonnees",
    Sigma::Action::"ConsulterSesPieces",
    Sigma::Action::"ConsulterIndicateursPortail"
  ],
  resource
)
when { principal.role == Sigma::Role::"client" };

// Le client n'accède à aucune écriture, aucun brouillon, aucun tiers, aucun rapprochement, aucune
// édition : toute action hors des cinq du portail lui est refusée (liste blanche). Une action
// ajoutée plus tard est refusée au client tant qu'on ne l'a pas ajoutée ici et en `permit`.
@id("adr0042-client-aucun-droit-comptable")
forbid (principal is Sigma::Appartenance, action, resource)
when { principal.role == Sigma::Role::"client" }
unless {
  action in [
    Sigma::Action::"DeposerPiece",
    Sigma::Action::"RepondreDemande",
    Sigma::Action::"DeposerFichierDonnees",
    Sigma::Action::"ConsulterSesPieces",
    Sigma::Action::"ConsulterIndicateursPortail"
  ]
};
