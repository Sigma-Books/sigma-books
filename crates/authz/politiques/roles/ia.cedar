// Autorisations (`permit`) des rôles du cabinet sur l'IA et ses propositions (lot L4, ADR 0037
// point 6, plan C14). La spec §20 est muette sur ces lignes : rôles proposés par l'ADR, rattachés
// à la ligne du §20 la plus proche, à faire amender par le mainteneur.
//
// Même règle que les autres fichiers de `roles/` : seul le rôle est regardé ; cloisonnement,
// affectation et ré-authentification sont des interdictions transverses (`invariants.cedar`).

// Interrupteur du dossier, coût, adresse de dépôt, invitation et affectation d'un client :
// administrateur seul. Inviter et affecter un client changent des droits (ré-authentification,
// invariants.cedar).
@id("adr0037-administrer-ia-et-portail")
permit (
  principal,
  action in [
    Sigma::Action::"ParametrerIaDossier",
    Sigma::Action::"ConsulterCoutIa",
    Sigma::Action::"GererAdresseDepot",
    Sigma::Action::"InviterClient",
    Sigma::Action::"AffecterClient"
  ],
  resource
)
when { principal.role == Sigma::Role::"administrateur" };

// Lire les paramètres IA du dossier (PR 17-2) : les quatre rôles du cabinet, jamais le client. La
// spec §20 est muette (écart au C14, rôles proposés) ; les paramètres sont des réglages techniques, sans
// donnée personnelle ; les écrire reste réservé à l'administrateur (ci-dessus).
@id("adr0036-consulter-parametres-ia")
permit (principal, action == Sigma::Action::"ConsulterParametresIa", resource)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur",
    Sigma::Role::"auditeur"
  ].contains(principal.role)
};

// Retraiter une pièce, confirmer ou refuser un doublon, rejeter une proposition, créer une
// demande au client : comme « Saisir, corriger dans le brouillard ».
@id("adr0037-traiter-propositions")
permit (
  principal,
  action in [
    Sigma::Action::"RetraiterPiece",
    Sigma::Action::"DecideDoublon",
    Sigma::Action::"RejeterProposition",
    Sigma::Action::"CreerDemandeClient"
  ],
  resource
)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur"
  ].contains(principal.role)
};

// §20 « Activer une règle apprise » : administrateur, valideur.
@id("s20-activer-regle-apprise")
permit (principal, action == Sigma::Action::"ActiverRegleApprise", resource)
when {
  [Sigma::Role::"administrateur", Sigma::Role::"valideur"].contains(principal.role)
};

// Rejeter une règle apprise proposée (PR 17-1, ADR 0041) : comme « Activer une règle apprise »
// (administrateur, valideur) ; la spec §20 est muette (écart au C14, rôles proposés). La séparation
// des tâches ne vaut pas : rejeter ne donne aucun effet à la règle.
@id("s20-rejeter-regle-apprise")
permit (principal, action == Sigma::Action::"RejeterRegleApprise", resource)
when {
  [Sigma::Role::"administrateur", Sigma::Role::"valideur"].contains(principal.role)
};

// Règles d'imputation (PR 11a, ADR 0041) : les lire, comme « Saisir, corriger dans le brouillard » ;
// les saisir et les désactiver, comme « Activer une règle apprise » (administrateur, valideur : la
// règle saisie naît active, c'est l'acte de validation). L'acteur IA n'a aucune de ces actions.
@id("adr0041-consulter-regles-imputation")
permit (principal, action == Sigma::Action::"ConsulterReglesImputation", resource)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur"
  ].contains(principal.role)
};

@id("adr0041-gerer-regles-imputation")
permit (
  principal,
  action in [
    Sigma::Action::"CreerRegleImputation",
    Sigma::Action::"DesactiverRegleImputation"
  ],
  resource
)
when {
  [Sigma::Role::"administrateur", Sigma::Role::"valideur"].contains(principal.role)
};
