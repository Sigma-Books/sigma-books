//! Actions du schéma Cedar (`politiques/schema/*.cedarschema`).
//!
//! La correspondance entre ces énumérations et le schéma est vérifiée au
//! chargement : une action absente du schéma, ou appliquée à un autre type
//! de ressource, empêche le démarrage.
//!
//! Les actions sont classées par domaine, comme les fragments du schéma :
//! cabinet, dossier, écritures, puis les domaines du lot L3 (tiers, lettrage,
//! trésorerie) ([`Action`], principal `Appartenance`), puis utilisateur
//! ([`ActionUtilisateur`], principal `Utilisateur`). Une nouvelle action
//! s'ajoute en une ligne, dans la section de son domaine : chaque voie de
//! travail n'édite que la sienne (`crates/api/README.md`, « Travailler en voies
//! parallèles »).

/// Type de ressource sur lequel porte une action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeRessource {
    /// Le cabinet (tenant).
    Cabinet,
    /// Un dossier du cabinet.
    Dossier,
    /// Une écriture au brouillard.
    EcritureBrouillon,
    /// Une écriture validée, définitive.
    EcritureValidee,
    /// Une règle d'imputation du dossier (L4, ADR 0041 point 3).
    RegleImputation,
}

impl TypeRessource {
    /// Nom du type d'entité dans le schéma, sans l'espace de noms.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Cabinet => "Cabinet",
            Self::Dossier => "Dossier",
            Self::EcritureBrouillon => "EcritureBrouillon",
            Self::EcritureValidee => "EcritureValidee",
            Self::RegleImputation => "RegleImputation",
        }
    }
}

macro_rules! actions {
    ($( $(#[$doc:meta])* $variante:ident => $ressource:ident ),+ $(,)?) => {
        /// Action soumise à autorisation (une par ligne utile du tableau de la
        /// spec §20, voir le schéma pour le détail).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Action {
            $( $(#[$doc])* $variante, )+
        }

        impl Action {
            /// Toutes les actions déclarées dans le schéma.
            pub const TOUTES: &'static [Action] = &[ $( Action::$variante, )+ ];

            /// Identifiant de l'action dans le schéma (`Sigma::Action::"…"`),
            /// repris par le journal d'audit (ADR 0014, clé `action=`).
            #[must_use]
            pub const fn nom(self) -> &'static str {
                match self { $( Action::$variante => stringify!($variante), )+ }
            }

            /// Type de ressource auquel l'action s'applique.
            #[must_use]
            pub const fn type_ressource(self) -> TypeRessource {
                match self { $( Action::$variante => TypeRessource::$ressource, )+ }
            }
        }
    };
}

actions! {
    // ---------------------------------------------------------------------
    // Domaine « cabinet » (`schema/cabinet.cedarschema`)
    // ---------------------------------------------------------------------
    /// Voir le cabinet : le choisir comme cabinet actif parmi les siens
    /// (`GET /api/moi/cabinets`, ADR 0012), tout rôle du cabinet.
    AccederCabinet => Cabinet,
    /// Paramètres du cabinet, utilisateurs, sessions (§20, administrateur).
    GererCabinet => Cabinet,
    /// Changements de droits : invitation, rôle, suspension, affectation,
    /// délégation (§20 ; ré-authentification).
    ModifierDroits => Cabinet,
    /// Réinitialiser l'accès d'un membre (ADR 0012, F1.12 ; ré-authentification).
    ReinitialiserAcces => Cabinet,
    /// Contester la réinitialisation de son propre accès pendant le délai de 24 heures (ADR 0012) :
    /// tout rôle du cabinet ; la requête vérifie que la réinitialisation est bien la sienne.
    AnnulerSaReinitialisation => Cabinet,
    /// Activer la séparation des tâches (Q5.3).
    ActiverSeparationDesTaches => Cabinet,
    /// Désactiver la séparation des tâches (Q5.3 ; ré-authentification).
    DesactiverSeparationDesTaches => Cabinet,
    /// Consulter l'audit de portée cabinet (ADR 0014 ; administrateur, ADR 0016).
    ConsulterAuditCabinet => Cabinet,
    /// Vérifier la chaîne d'audit du cabinet (administrateur, ADR 0016).
    VerifierAuditCabinet => Cabinet,
    /// Exporter l'audit de portée cabinet (administrateur, ADR 0016 ;
    /// ré-authentification).
    ExporterAuditCabinet => Cabinet,
    /// Créer un dossier (§20).
    CreerDossier => Cabinet,
    /// Facturation (§20) : lot ultérieur, aucune politique.
    GererFacturation => Cabinet,

    // ---------------------------------------------------------------------
    // Domaine « dossier » (`schema/dossier.cedarschema`)
    // ---------------------------------------------------------------------
    /// Voir un dossier : distingue 403 (visible) de 404 (d'autrui, ADR 0011).
    AccederDossier => Dossier,
    /// Paramétrer plan, journaux, fiscalité (§20).
    ParametrerDossier => Dossier,
    /// Modifier le contexte du dossier : pays, devise de tenue, fuseau, langue, forme juridique
    /// (ADR 0027) ; administrateur du cabinet. La ré-authentification n'est exigée que si le pays
    /// ou la devise changent : elle est contrôlée par le cas d'usage, pas par un invariant.
    ModifierContexteDossier => Dossier,
    /// Consulter les versions de paramètres fiscaux du dossier : paquet du pays et versions
    /// propres (ADR 0030) ; tout rôle qui voit le dossier.
    ConsulterParametresFiscaux => Dossier,
    /// Créer une version de paramètres fiscaux propre au dossier (ADR 0030) : administrateur du
    /// cabinet ; ré-authentification. Une version n'est jamais modifiée ni supprimée.
    CreerVersionParametresFiscaux => Dossier,
    /// Déposer des pièces (§20).
    DeposerPiece => Dossier,
    /// Libérer une pièce de la quarantaine (L4, PR 4c ; ADR 0035 §L) : acte humain, motif
    /// obligatoire, administrateur du cabinet seul, **ré-authentification** exigée (spécification
    /// §20 et §21, décision du mainteneur du 2026-12-13 ; plan L4-14d).
    LibererQuarantaine => Dossier,
    /// Créer un brouillon (§20 « Saisir dans le brouillard »).
    SaisirBrouillard => Dossier,
    /// Validation par lot (§20 ; ré-authentification). Chaque écriture du lot
    /// doit aussi être autorisée par [`Action::ValiderEcriture`].
    ValiderParLot => Dossier,
    /// Verrouiller une période (§20).
    VerrouillerPeriode => Dossier,
    /// Déverrouiller une période (§20 ; ré-authentification).
    DeverrouillerPeriode => Dossier,
    /// Clôture informatique d'une période (ré-authentification).
    CloturerPeriode => Dossier,
    /// Ouvrir l'exercice suivant (administrateur, valideur : décision du
    /// 2026-11-19, #172 ; ré-authentification).
    OuvrirExerciceSuivant => Dossier,
    /// Clôturer un exercice (§20 ; ré-authentification).
    CloturerExercice => Dossier,
    /// Consulter éditions et états (§20).
    ConsulterEditions => Dossier,
    /// Vérifier l'intégrité (§20).
    VerifierIntegrite => Dossier,
    /// Consulter l'audit du dossier (§20).
    ConsulterAudit => Dossier,
    /// Exporter une édition (§20).
    Exporter => Dossier,
    /// Export complet : FEC, livres, audit du dossier (§20 ; ré-authentification).
    ExporterComplet => Dossier,
    /// Export d'intégrité (§20 ; ré-authentification).
    ExporterIntegrite => Dossier,
    /// Reprise de données (§20) : L8, aucune politique.
    ReprendreDonnees => Dossier,
    /// Activer une règle apprise (§20) : administrateur, valideur (`roles/ia.cedar`) ; séparation
    /// des tâches sur les auteurs des corrections d'origine (`invariants.cedar`, ADR 0041 point 3).
    ActiverRegleApprise => RegleImputation,
    /// Liquider la TVA (§20) : L5, aucune politique.
    LiquiderTva => Dossier,
    /// Travaux de fin d'exercice (§20) : L6, aucune politique.
    TravauxFinExercice => Dossier,
    /// Répondre aux demandes (§20, portail client) : client (`roles/portail.cedar`).
    RepondreDemande => Dossier,

    // ---------------------------------------------------------------------
    // Domaine « écritures » (`schema/ecritures.cedarschema`)
    // ---------------------------------------------------------------------
    /// Modifier ou supprimer un brouillon (§20 « corriger dans le brouillard »).
    CorrigerBrouillard => EcritureBrouillon,
    /// Valider une écriture (§20 ; délégation Q5.2 ; séparation des tâches Q5.3).
    ValiderEcriture => EcritureBrouillon,
    /// Contre-passer une écriture validée (§20).
    ContrePasser => EcritureValidee,

    // ---------------------------------------------------------------------
    // Domaine « tiers » (`schema/tiers.cedarschema`, lot L3 ; ADR 0031, 0033 ;
    // rôles : `docs/lots/L3.md`, point C6). Toutes portent sur le dossier.
    // ---------------------------------------------------------------------
    /// Liste et fiche des tiers, sans les coordonnées bancaires (les quatre rôles).
    ConsulterTiers => Dossier,
    /// Coordonnées bancaires des tiers (lecture) : auditeur exclu (VP17).
    ConsulterCoordonneesBancairesTiers => Dossier,
    /// Créer un tiers (comme la saisie : administrateur, valideur, collaborateur ; écart E3 du
    /// 2026-11-28).
    CreerTiers => Dossier,
    /// Tenir la fiche courante d'un tiers, coordonnées bancaires comprises (comme la saisie).
    ModifierTiers => Dossier,
    /// Archiver ou désarchiver un tiers (comme la saisie : archivage libre, ADR 0031 point 5).
    ArchiverTiers => Dossier,
    /// Fusionner deux tiers par lien (administrateur ; ré-authentification).
    FusionnerTiers => Dossier,
    /// Rompre une fusion de tiers (administrateur ; ré-authentification, comme la fusion :
    /// interprétation à confirmer).
    RompreFusionTiers => Dossier,
    /// Anonymiser un tiers sous délai de rétention (administrateur ; ré-authentification).
    AnonymiserTiers => Dossier,
    /// Aperçu d'une fusion de tiers, sans effet : ses avertissements avant l'action
    /// (administrateur, comme la fusion ; lecture, sans ré-authentification).
    ApercevoirFusionTiers => Dossier,
    /// Conditions de règlement du dossier (comme le paramétrage).
    ParametrerConditionsReglement => Dossier,
    /// Réviser l'échéance d'une ligne de tiers validée, en ajout seul (comme la saisie).
    ReviserEcheance => Dossier,
    /// Éditions de tiers : grand livre et balance auxiliaires, balance âgée, relevé de compte,
    /// échéancier, lettrages (comme « Consulter éditions et états »).
    ConsulterEditionsTiers => Dossier,

    // ---------------------------------------------------------------------
    // Domaine « lettrage » (`schema/lettrage.cedarschema`, lot L3 ; ADR 0032).
    // ---------------------------------------------------------------------
    /// Lettrer (§20 « Lettrer / délettrer ») : lettrage manuel, propositions.
    Lettrer => Dossier,
    /// Délettrer (§20 « Lettrer / délettrer ») : ligne de rupture, jamais une suppression.
    Delettrer => Dossier,
    /// Règles de lettrage automatique et paramètre d'application (comme le paramétrage).
    ParametrerLettrage => Dossier,

    // ---------------------------------------------------------------------
    // Domaine « trésorerie » (`schema/tresorerie.cedarschema`, lot L3 ; ADR 0034 ;
    // rôles : `docs/lots/L3.md`, point C6).
    // ---------------------------------------------------------------------
    /// Comptes de trésorerie, relevés, lignes, pointages, états figés (les quatre rôles).
    ConsulterTresorerie => Dossier,
    /// Comptes de trésorerie et comptes désignés du dossier (comme le paramétrage).
    ParametrerTresorerie => Dossier,
    /// Profils d'import et règles de suggestion des relevés (comme le paramétrage).
    ParametrerReleves => Dossier,
    /// Déposer un relevé CSV et l'analyser, sans écriture (comme la saisie).
    DeposerReleve => Dossier,
    /// Importer un relevé déposé, propositions de brouillon (comme la saisie).
    ImporterReleve => Dossier,
    /// Arrêté de caisse : comptage figé, écart proposé en brouillon (comme la saisie).
    ArreterCaisse => Dossier,
    /// Pointer des lignes de relevé avec des lignes d'écriture (comme la saisie).
    PointerReleve => Dossier,
    /// Rompre un pointage (comme la saisie).
    RomprePointage => Dossier,
    /// Figer un état de rapprochement (valideur, et administrateur).
    FigerRapprochement => Dossier,
    /// Reconnaître un prélèvement ou une taxe et en proposer le brouillon (comme la saisie).
    ProposerPrelevement => Dossier,

    // ---------------------------------------------------------------------
    // Domaine « IA » (`schema/ia.cedarschema`, lot L4 ; ADR 0037 point 6, plan C14). Les deux
    // actions de l'acteur IA (`AgentIA`) sont à part : [`crate::ActionIa`].
    // ---------------------------------------------------------------------
    /// Activer ou désactiver l'IA d'un dossier et régler ses paramètres (administrateur).
    ParametrerIaDossier => Dossier,
    /// Lire les paramètres IA d'un dossier (administrateur, valideur, collaborateur, auditeur ;
    /// jamais le client ; L4 PR 17-2).
    ConsulterParametresIa => Dossier,
    /// Voir le coût de l'IA (administrateur).
    ConsulterCoutIa => Dossier,
    /// Gérer l'adresse de dépôt par courriel du dossier (administrateur).
    GererAdresseDepot => Dossier,
    /// Inviter un client au portail (administrateur ; ré-authentification).
    InviterClient => Cabinet,
    /// Affecter un client à un dossier, ou le retirer (administrateur ; ré-authentification) :
    /// décidée sur le cabinet, le dossier étant dans la requête, comme l'affectation d'un membre.
    AffecterClient => Cabinet,
    /// Retraiter une pièce (administrateur, valideur, collaborateur).
    RetraiterPiece => Dossier,
    /// Confirmer ou refuser un doublon ou une fusion proposés (comme la ligne précédente).
    DecideDoublon => Dossier,
    /// Rejeter une proposition de l'IA (comme la ligne précédente).
    RejeterProposition => Dossier,
    /// Créer une demande au client (comme la ligne précédente).
    CreerDemandeClient => Dossier,
    /// Lire les règles d'imputation du dossier (administrateur, valideur, collaborateur).
    ConsulterReglesImputation => Dossier,
    /// Saisir une règle d'imputation (administrateur, valideur : comme « activer une règle »).
    CreerRegleImputation => Dossier,
    /// Désactiver une règle d'imputation (administrateur, valideur).
    DesactiverRegleImputation => Dossier,
    /// Rejeter une règle apprise proposée (administrateur, valideur ; L4 PR 17-1, ADR 0041) : sur le
    /// dossier, car le rejet ne donne aucun effet à la règle (la séparation des tâches ne vaut que pour
    /// l'activation).
    RejeterRegleApprise => Dossier,

    // ---------------------------------------------------------------------
    // Domaine « portail » (`schema/portail.cedarschema`, lot L4 ; ADR 0037 point 6, ADR 0042) :
    // actions du client, avec `DeposerPiece` et `RepondreDemande`.
    // ---------------------------------------------------------------------
    /// Déposer un fichier de relevé ou de données depuis le portail (client).
    DeposerFichierDonnees => Dossier,
    /// Lire ses pièces envoyées et leur suivi (client).
    ConsulterSesPieces => Dossier,
    /// Consulter les indicateurs du portail, si le cabinet les active (client).
    ConsulterIndicateursPortail => Dossier,
}

/// Type de ressource d'une action de l'utilisateur sur lui-même.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeRessourceUtilisateur {
    /// Une session (ADR 0012).
    Session,
    /// L'utilisateur lui-même.
    Utilisateur,
}

impl TypeRessourceUtilisateur {
    /// Nom du type d'entité dans le schéma, sans l'espace de noms.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Session => "Session",
            Self::Utilisateur => "Utilisateur",
        }
    }
}

macro_rules! actions_utilisateur {
    ($( $(#[$doc:meta])* $variante:ident => $ressource:ident ),+ $(,)?) => {
        /// Action de l'utilisateur **sur lui-même** (ADR 0012), de principal
        /// `Utilisateur` : ses sessions, hors de tout cabinet. Type distinct de
        /// [`Action`], dont le principal est une appartenance : aucune des deux ne
        /// peut être décidée pour l'autre principal (le schéma le refuserait aussi).
        ///
        /// Jeu sobre de quatre actions : la déconnexion est la révocation de la
        /// session courante ([`ActionUtilisateur::RevoquerSaSession`]), même
        /// condition et même effet (seul le motif enregistré diffère).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ActionUtilisateur {
            $( $(#[$doc])* $variante, )+
        }

        impl ActionUtilisateur {
            /// Toutes les actions de l'utilisateur sur lui-même déclarées au schéma.
            pub const TOUTES: &'static [ActionUtilisateur] =
                &[ $( ActionUtilisateur::$variante, )+ ];

            /// Identifiant de l'action dans le schéma (`Sigma::Action::"…"`).
            #[must_use]
            pub const fn nom(self) -> &'static str {
                match self { $( ActionUtilisateur::$variante => stringify!($variante), )+ }
            }

            /// Type de ressource auquel l'action s'applique.
            #[must_use]
            pub const fn type_ressource(self) -> TypeRessourceUtilisateur {
                match self {
                    $( ActionUtilisateur::$variante => TypeRessourceUtilisateur::$ressource, )+
                }
            }
        }
    };
}

actions_utilisateur! {
    // ---------------------------------------------------------------------
    // Domaine « utilisateur » (`schema/utilisateur.cedarschema`)
    // ---------------------------------------------------------------------
    /// État de sa session courante et jeton anti-CSRF.
    ConsulterSaSession => Session,
    /// Rotation du jeton de sa session.
    TournerSaSession => Session,
    /// Révocation d'une de ses sessions, déconnexion comprise.
    RevoquerSaSession => Session,
    /// Liste de ses sessions (ressource : l'utilisateur lui-même).
    ListerSesSessions => Utilisateur,
}
