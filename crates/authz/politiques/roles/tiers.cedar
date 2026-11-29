// Autorisations (`permit`) du domaine « tiers » (lot L3) : fiche, fusion, anonymisation,
// conditions de règlement, échéances, éditions de tiers.
//
// La spec §20 n'a aucune ligne pour ces actions : les rôles sont ceux que le plan propose
// (`docs/lots/L3.md`, point C6 ; ADR 0031, 0033), en rattachant chaque action à la ligne du §20
// la plus proche, jamais au-delà. Comme les autres fichiers de `roles/`, ces politiques ne
// regardent que le rôle : le cloisonnement entre cabinets, l'affectation aux dossiers et la
// ré-authentification sont des interdictions transverses (`invariants.cedar`), qui l'emportent.
// Le rôle `client` n'a aucune action de L3 (portail : L4).

// Liste et fiche des tiers, sans les coordonnées bancaires : comme « Consulter éditions et
// états » (les quatre rôles du cabinet ; plan C6).
@id("l3-c6-consulter-tiers")
permit (principal, action == Sigma::Action::"ConsulterTiers", resource)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur",
    Sigma::Role::"auditeur"
  ].contains(principal.role)
};

// Coordonnées bancaires des tiers : mêmes rôles, **auditeur exclu** (minimisation, VP17 ;
// plan C6, ADR 0031 point 8). Le contrôle des comptes n'exige pas le RIB d'un fournisseur.
@id("l3-c6-consulter-coordonnees-bancaires-tiers")
permit (principal, action == Sigma::Action::"ConsulterCoordonneesBancairesTiers", resource)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur"
  ].contains(principal.role)
};

// Tenir les conditions de règlement du dossier : comme « Paramétrer plan, journaux, fiscalité »
// (administrateur, valideur ; plan C6).
@id("l3-c6-parametrer-tiers")
permit (principal, action == Sigma::Action::"ParametrerConditionsReglement", resource)
when {
  [Sigma::Role::"administrateur", Sigma::Role::"valideur"].contains(principal.role)
};

// Créer un tiers, tenir sa fiche courante, l'archiver ou le désarchiver, réviser l'échéance d'une
// ligne de tiers : comme « Saisir, corriger dans le brouillard » (administrateur, valideur,
// collaborateur ; plan C6, ADR 0033). La **création** est rattachée ici depuis le 2026-11-28
// (écart E3 du tableau des décisions de L3) : **suit Tryton, choix Sigma ; Odoo diverge**. Tryton
// ne restreint pas la création d'un tiers (aucun `ir.model.access` sur `party.party` dans
// `modules/party/*.xml`) ; Odoo la **réserve** au groupe « Creation » des contacts
// (`group_partner_manager`, `odoo/addons/base/security/base_groups.xml:68-72`,
// `ir.model.access.csv:75`), `group_user` n'ayant que la lecture (`:76`). Un collaborateur qui
// saisit une écriture doit pouvoir créer le tiers qu'elle cite. La spec §20 n'a pas de ligne
// « tiers » : amendement à demander au mainteneur. L'archivage est libre et réversible (ADR 0031 point 5) :
// décision du mainteneur du 2026-11-27, aucun contrôle plus strict que la saisie. Aucune de ces
// actions ne touche une écriture validée : la fiche est hors du contenu haché, la révision
// d'échéance est une ligne en ajout seul. Une coordonnée bancaire modifiée est journalisée et
// alerte l'administrateur (ADR 0031 point 3, F1.26).
@id("l3-c6-tenir-fiche-tiers-et-echeances")
permit (
  principal,
  action in [
    Sigma::Action::"CreerTiers",
    Sigma::Action::"ModifierTiers",
    Sigma::Action::"ArchiverTiers",
    Sigma::Action::"ReviserEcheance"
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

// Fusion par lien, rupture d'une fusion, anonymisation : administrateur seul, avec
// ré-authentification (invariants.cedar ; plan C6, ADR 0031 points 6 et 7). Comme Tryton, qui
// réserve `Replace` et `Erase` au groupe d'administration des tiers. La **rupture** d'une fusion
// n'est pas nommée par l'ADR 0031 point 6 ni par le plan C6 (qui ne parlent que de la fusion) :
// elle en reçoit les conditions par interprétation, à confirmer (défaire une fusion change le
// tiers résolu de toutes les lignes de la source, comme la fusion elle-même).
@id("l3-c6-fusion-anonymisation-tiers")
permit (
  principal,
  action in [
    Sigma::Action::"FusionnerTiers",
    Sigma::Action::"RompreFusionTiers",
    Sigma::Action::"AnonymiserTiers"
  ],
  resource
)
when { principal.role == Sigma::Role::"administrateur" };

// Aperçu d'une fusion, sans effet (lecture des deux fiches et de leurs fusions) : les
// avertissements que la fusion rendrait, **avant** l'action, comme Tryton qui les présente avant de
// remplacer (`party/party.py:1191-1225`). Mêmes rôles que la fusion (administrateur seul), qui est
// la seule à s'en servir ; pas de ré-authentification : rien n'est écrit, et l'aperçu ne livre
// rien de plus que la fiche (`ConsulterTiers`) des deux tiers.
@id("l3-apercevoir-fusion-tiers")
permit (principal, action == Sigma::Action::"ApercevoirFusionTiers", resource)
when { principal.role == Sigma::Role::"administrateur" };

// Éditions de tiers (grand livre et balance auxiliaires, balance âgée, relevé de compte,
// échéancier, lettrages) : comme « Consulter éditions et états » (les quatre rôles ; plan C6).
@id("l3-c6-consulter-editions-tiers")
permit (principal, action == Sigma::Action::"ConsulterEditionsTiers", resource)
when {
  [
    Sigma::Role::"administrateur",
    Sigma::Role::"valideur",
    Sigma::Role::"collaborateur",
    Sigma::Role::"auditeur"
  ].contains(principal.role)
};
