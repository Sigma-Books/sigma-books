# 0041 — Règles apprises et leur contrôle humain : données versionnées, corrections observées, activation par un valideur, suspension automatique

- **Statut :** proposée
- **Date :** 2026-12-08

## Contexte
Spec §8.5 : l'imputation passe d'abord par une **règle validée** du dossier ; spec §8.8 : après **3 corrections identiques** (paramètre dédié), une règle est **proposée**, **active seulement après validation par un comptable**, **suspendue** si elle est corrigée dans plus de 20 % des applications sur les 30 derniers jours ; spec §20 : **activer une règle apprise** = administrateur et valideur. Menace IA6 (empoisonnement des règles apprises), nouvelle IA13 (modèle v0.7). Les règles sont **par dossier** (principe 12) et la spec §8.8 ne définit ni « identique », ni « corrigée », ni l'échantillon minimal (C5). Cet ADR ne livre pas de code ; il s'appuie sur l'acteur IA (ADR 0037), le pipeline (ADR 0039) et le moteur de règles de L3 (ADR 0034 point 8).

**Ce que font les moteurs de référence** (lu le 2026-12-08). **Convergence** : les règles sont des **données ordonnées** et **la première qui correspond l'emporte** (Tryton `modules/account_statement_rule/account.py:46-57` ; Odoo `addons/account/models/account_reconcile_model.py:98`, `_order = 'sequence, id'`) ; OCA garde une **configuration d'import par tiers** (compte, taxes, libellé) qui joue le rôle d'une règle saisie (`edi/account_invoice_import/models/res_partner.py:15-47`). **À ne pas reprendre** : Tryton évalue un montant par `simple_eval` (`account.py:326-330`) ; Odoo valide une expression régulière par un simple `re.compile` **sans borne** (`account_reconcile_model.py:152-160`, risque de temps exponentiel). **Aucun moteur n'apprend** de corrections : le cycle proposé, activé, suspendu est **choix Sigma** (spec §8.8).

## Décision

### 1. Une règle est une donnée versionnée en ajout seul
- Tables `regle_imputation` (configuration modifiable et journalisée : état, ordre, origine) et `regle_imputation_version` (**ajout seul** : critère, effet, auteur, date) ; **jamais** de code évalué. **Critère** : un tiers, ou un mot-clé sur le libellé de la ligne extraite, par comparaison simple ou **expression linéaire de taille bornée** (même moteur et mêmes bornes que les règles de relevé de L3, ADR 0034 point 8 : crate `regex`, temps linéaire, programme borné, expression refusée à la création au-delà). **Effet** : comptes **du plan du dossier**, journal, ventilation de TVA (étiquette fiscale et rôles du paquet, ADR 0019, 0030). Aucun numéro de compte, taux ni valeur de pays n'est écrit par le code.
- **Origine** : `saisie` (un valideur ou l'administrateur la crée et l'active) ou `apprise` (créée par le pipeline à l'état `proposee`). **États** : `proposee → active → suspendue`, plus `rejetee` et `archivee` ; une suspendue ne **revient** que par une **réactivation humaine**.
- **Ordre** : la première règle active qui correspond l'emporte (Tryton, Odoo) ; l'ordre est une donnée. Une règle applicable **évite l'appel d'imputation** au modèle (ADR 0039 point 5) ; l'extraction à partir de l'image reste faite.
- Une règle **ne sort jamais de son dossier** (principe 12) : aucune comparaison, aucun partage entre dossiers ni cabinets, même sous forme d'empreinte.

### 2. Corrections observées et propositions de règles
- Une **correction** (`correction`, ajout seul) est la **différence constatée** entre une proposition de l'IA et l'écriture que le cabinet a **validée** pour la même pièce : champ (compte, journal, ventilation de TVA), valeur proposée, valeur finale — **codes et numéros de comptes seulement, jamais un texte** (F2.11). Elle se **déduit par comparaison** de l'instantané `proposition_ia` (codes proposés) et de l'écriture validée liée aux mêmes pièces (ADR 0015) ; une tâche la calcule **sans toucher au chemin de validation** (`validation.rs` inchangé), planifiée par les mêmes événements que la surveillance des dossiers (ADR 0025, amendement point 1 : lecture de la file, du dossier, jamais un parcours de tous les dossiers) ; le déclenchement exact est fixé en PR 11a.
- **Définitions (C5)**, paramétrables **par dossier** : deux corrections sont **identiques** si elles ont la **même clé** (tiers, ou mot-clé) et les **mêmes comptes, journal et ventilation de TVA** finals ; une proposition est **corrigée** si l'écriture validée diffère d'elle sur ces champs ; une règle est **proposée** après ***n*** corrections identiques (**3 par défaut**, spec §8.8) ; **échantillon minimal** de **5** applications (par défaut) avant toute suspension, faute de quoi « 1 correction sur 1 application » vaudrait 100 %.
- Une règle `proposee` **porte la liste de ses corrections d'origine** (auteurs, dates, pièces) : elle est visible à l'activation.

### 3. Activation et séparation des tâches
- **`ActiverRegleApprise`** : administrateur ou valideur (spec §20). La **séparation des tâches** du cabinet (ADR 0028) s'étend à la règle (B'8 ; **choix Sigma** : aucun moteur ne sépare l'auteur d'une règle de celui qui l'active) : quand le paramètre du cabinet est actif, **le valideur qui l'active n'est pas l'auteur d'une des corrections d'origine** ; contrôle fait par Cedar **et** relu en base après verrou, comme pour la validation d'écriture. C'est une **limite de sécurité** (IA6, IA13), non un contrôle comptable. Ni l'ADR 0012 ni la spec §21 ne listent l'activation d'une règle parmi les actions à **ré-authentification** : **pas de ré-authentification**, à confirmer par le mainteneur.
- **Audit chaîné** de toute création, activation, suspension, réactivation et archivage (code, identifiant, jamais le critère s'il contient un nom de tiers ; ADR 0014).

### 4. Suspension automatique
- Au-delà de **20 %** de propositions corrigées sur **30 jours** (spec §8.8 ; **paramètres du dossier**) et avec au moins l'échantillon minimal, une tâche **suspend** la règle, inscrit à l'audit (acteur système) et alerte les administrateurs (mécanisme de l'ADR 0025, un sujet `regle_suspendue` par dossier, rappel d'instance). La spec §8.8 ne prévoit la suspension que des règles **apprises** ; l'étendre aux règles de **saisie** est un **choix Sigma** (la mesure vaut pour toute règle), de même que l'échantillon minimal (C5) ; la **réactivation** est **humaine** et inscrite à l'audit.
- Les **taux** sont calculés sur les applications de la règle (`proposition_ia` qui la cite), pas sur un échantillon extérieur.

### 5. Cohérence avec le reste
- **Aucun apprentissage hors du dossier** et **aucun retour au fournisseur** (ADR 0036) : les corrections ne servent qu'à proposer une règle du dossier.
- Ce que l'IA écrit ici est **proposé** : `regle_imputation` à l'état `proposee` et `correction` (ADR 0037) ; elle **n'active** jamais une règle.
- Le **taux de correction par niveau de confiance** alimente la calibration du score (ADR 0039 point 6) ; il n'active rien.

## Conséquences
- PR 11a : migrations `0640`–`0644` (règles saisies, `correction`, propositions) ; PR 11b : activation, application, suspension, alertes. Interface (PR 17) : règle, origine des corrections, activation, suspension.
- **Tests** : cycle complet (3 corrections, proposition, activation par un valideur, application sans appel au modèle, suspension après dépassement, réactivation humaine) ; refus d'activation par l'auteur des corrections quand la séparation est active ; règle d'un dossier jamais appliquée à un autre ; échantillon minimal respecté ; règle d'expression trop grande refusée.
- **Paramétrable** : *n*, taux, fenêtre, échantillon minimal, **par dossier** ; aucune valeur de pays.

## Alternatives écartées
- **Activation automatique** après *n* corrections : un collaborateur ou un client pourrait fabriquer une règle (IA13) ; spec §8.8 exige un comptable.
- **Expression régulière non bornée** (Odoo) ou **évaluation de formule** (Tryton) : déni de service et exécution de contenu configuré.
- **Règles partagées entre dossiers d'un cabinet** : contraire au principe 12.
- **Suspension sans échantillon minimal** : une seule correction suspendrait une règle neuve.
