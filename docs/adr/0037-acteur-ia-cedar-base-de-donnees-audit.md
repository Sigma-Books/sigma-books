# 0037 — Acteur IA : principal Cedar, rôle PostgreSQL `sigma_ia`, audit `audit-v2`, utilisateurs techniques

- **Statut :** proposée
- **Date :** 2026-12-08

## Contexte
La règle absolue 6 (« l'IA propose, l'humain valide ») et l'ADR 0008 : l'IA n'a **aucun accès en écriture au journal validé** ; elle écrit au brouillard. Or le pipeline de L4 doit **lire** du comptable (historique d'un tiers, plan des comptes, coordonnées bancaires pour un contrôle d'anomalie) et **écrire** des brouillons et des données dérivées. Constats du dépôt (relevés le 2026-12-08) :
- **Autorisation** : les principaux Cedar sont `Appartenance` et `Utilisateur` ; aucun principal « agent IA » (`crates/authz/src/lib.rs`, `entites.rs`). `DeposerPiece`, `SaisirBrouillard`, `ValiderParLot`, `RepondreDemande`, `ActiverRegleApprise` sont déclarées **sans politique** (`action.rs:121-159`) ; le rôle `Client` est défini sans droit.
- **Base** : `brouillon.cree_par` est `NOT NULL REFERENCES utilisateur` (`0202`) ; `piece.deposee_par` de même (`0300`) ; le brouillon a `a_revoir` et `a_revoir_par`, **sans** `origine`, `confiance` ni `alertes` que la spec §23 attend (C1). Les rôles PostgreSQL existants : migration, application, lecture d'audit (ADR 0011, `crates/api/README.md`).
- **Audit** : `audit v1` exige pour un acteur utilisateur `role=`, `session=`, `politique=`, `politiques=`, `reauthentification=` ; un acteur `systeme` n'a **ni rôle, ni session, ni décision** (`docs/integrite/audit-v1.md:36-49`). **Aucun des deux cas ne convient** à l'IA, qui a une **décision Cedar** à tracer mais **pas de session** (C2).
- **Dérogation du système** (ADR 0025, amendement point 9) : l'acteur système lit les données comptables **sans décision Cedar**, sous le garde-fou « aucune écriture, aucun brouillon, aucune pièce ». Elle **ne couvre pas** l'IA, qui écrit des brouillons (C17).

**Ce que font les moteurs de référence.** Les deux ont un **utilisateur technique distinct des humains** : Odoo `base.user_root`, « technical admin user » (`odoo/odoo/addons/base/data/res_users_data.xml:4-11`) ; Tryton `root`, **inactif** et administrateur (`trytond/res/user.xml:6-11`). **Ils lui donnent tous les droits** (superutilisateur, administrateur) : écart assumé, l'utilisateur technique de Sigma n'a **aucun** droit propre. Aucun moteur n'a d'IA : le reste est **choix Sigma**.

**Lecture de la règle 6 confirmée par le mainteneur (2026-12-08, C18).** La règle protège le **journal comptable** : l'IA n'écrit que des **propositions et des données dérivées**, sans effet comptable tant qu'un humain n'agit pas ; elle n'a **aucun droit** sur les tables validées, le lettrage, le pointage, l'échéancier, le référentiel.

## Décision

### 1. Principal Cedar `AgentIA`, deux actions
- Un type de principal **`AgentIA`** (UUID de l'utilisateur technique de l'IA, point 4), **distinct** de `Appartenance` et d'`Utilisateur`. Il n'a **que deux actions**, sur la ressource `Dossier` de la tâche :
  - **`LireContexteImputation`** : lecture seule de l'historique validé du tiers, du plan des comptes, des tiers et de leurs coordonnées bancaires, des journaux, des paramètres du dossier et du paquet, des métadonnées de pièces, des règles (point 2) ;
  - **`ProposerAuBrouillard`** : **seule action d'écriture** de l'IA. Elle couvre **toutes** ses écritures du point 2 (brouillon et lignes, données dérivées, propositions, coûts), toutes **sans effet comptable** sauf le brouillon, qui ne le devient que par **validation humaine** (ADR 0021).
- Une politique **`forbid`** refuse tout `AgentIA` sur toute autre action. **Test** : il parcourt `Action::TOUTES` (et `ActionUtilisateur::TOUTES`) et exige un refus pour chaque action sauf ces deux-là : il se met à jour **tout seul** pour une action future.
- **Chaque accès, lecture comprise, est décidé par Cedar** : une décision par action au début de la transaction de travail, tracée à l'audit (point 3). La dérogation de l'ADR 0025 point 9 **ne s'applique pas** à l'IA (l'ADR 0025 n'est pas modifié) ; elle reste celle du système (analyse des pièces, instantané des indicateurs : ADR 0039 et 0042).

### 2. Rôle PostgreSQL `sigma_ia` et pool distinct
- Un **rôle `sigma_ia`** (`NOBYPASSRLS`, non propriétaire, sans `CREATE`), créé par l'approvisionnement du cluster comme `sigma_lecture_audit` (`scripts/preparer-base.sh` ; le rôle de migration n'a pas `CREATEROLE`), identifiants fournis à l'exécution. Le pipeline IA utilise un **pool de connexions distinct** sous ce rôle (précédent : pool de lecture d'audit, ADR 0014). La **réclamation** d'une tâche reste au rôle applicatif ; la **transaction de travail** s'ouvre sur le pool `sigma_ia` au contexte de tenant (cabinet, dossier) de la tâche. Les politiques RLS sont étendues au rôle (`USING` et `WITH CHECK` par cabinet et dossier).
- **Lecture** (`SELECT`, liste au catalogue `crates/api/catalogue/*.toml`) : écritures validées et leurs lignes et liens de pièces, plan des comptes, tiers et leurs coordonnées bancaires, journaux, paramètres du dossier et du paquet, pièces (métadonnées), règles.
- **Écriture** (`INSERT` seul sauf mention) : `brouillon`, `brouillon_ligne`, `brouillon_piece` ; `extraction`, `proposition_ia`, `releve_extrait`, `avis_virement` ; `traitement_piece`, `analyse_piece`, `appel_ia` ; `doublon_piece` ; `proposition_rapprochement` ; `regle_imputation` (état `proposee` seulement) et `correction` ; les entrées d'audit de ses actions et la mise à jour des seules colonnes de tête de la chaîne d'audit (nécessaire : l'entrée s'écrit dans la transaction de l'action, ADR 0014).
- **Aucun droit** : `INSERT`, `UPDATE`, `DELETE` sur `ecriture_validee*`, **`lettrage*` et `pointage*`** (propositions seulement), `echeance_*`, `etat_rapprochement`, `ligne_releve` (créée par l'import **humain**), `tiers`, `compte`, `journal` et tout le référentiel ; `UPDATE` ou `DELETE` sur un brouillon existant (le cabinet seul corrige). L'IA ne crée donc **ni tiers, ni compte, ni journal** : elle signale `tiers_nouveau` et `compte_a_creer`. **Test de catalogue** : il énumère les droits de `sigma_ia` et **échoue sur tout droit non listé** ; test de connexion : le pool d'une tâche IA répond `current_user = sigma_ia`.
- **Trois niveaux, un seul suffit** : Cedar (deux actions), base (`sigma_ia`), dépendances (`ia` ne dépend ni de `sqlx` ni de `api` : test de métadonnées de Cargo). La règle 6 tient si l'un cède.

### 3. Audit : format `audit v2`, nouveau genre d'acteur `ia` (C2)
**Option retenue (a)** ; l'option (b) (session technique) est écartée.
- **Nouveau document** `docs/integrite/audit-v2.md` (PR 5), marqueur `audit v2` **dans le contenu haché**. Mêmes règles que `audit-v1.md` ; le genre d'acteur `ia` s'ajoute : `acteur=` (UUID de l'utilisateur technique), `politique=` et `politiques=` **présents** (la décision Cedar est tracée), `tache=` (UUID de la tâche de la file) ; **ni `role=`, ni `session=`, ni `reauthentification=`**. Les entrées d'un acteur utilisateur ou `systeme` gardent leur forme.
- **Ce qui change** : `docs/integrite/audit-v2.md`, le module d'audit de `integrite` (sérialisation et lecture) et **`sigma-verifier`**, qui lit **v1 et v2** (dispatch par la ligne de marqueur de chaque entrée ; vecteurs mixtes). **Ce qui ne change pas** : `audit-v1.md` et ses vecteurs, la chaîne du **journal comptable** et ses formats v1 à v5 (l'audit est une chaîne distincte, ADR 0014), la méthode de chaînage (une entrée v2 se chaîne à l'empreinte de la précédente, quelle que soit sa version), l'annexe des acteurs ; les entrées déjà écrites ne sont pas réécrites. Précédent : l'évolution des formats d'écriture v1 à v5.
- **Alternative (b) écartée** : une ligne de session propre à l'IA, sans facteur, pour remplir `session=` et `reauthentification=non` : le format et le vérificateur resteraient intacts, mais la session deviendrait un artefact qui **fausse la sémantique** des sessions visibles et révocables (ADR 0012) et doit être exclue de leurs listes. Une **troisième voie** (tracer l'IA comme `systeme` avec la décision en `donnee=`) est écartée aussi : elle effacerait la distinction entre une décision Cedar et une dérogation.
- **Aucune valeur personnelle** dans l'audit (F2.11) : codes, identifiants, empreintes ; jamais un champ extrait, un libellé ni un nom de tiers (précédent : R23, #301).

### 4. Utilisateurs techniques
- Une colonne **`utilisateur.technique`** (code de la fonction : `ia`, `depot_courriel` ; `NULL` pour un humain), **un seul utilisateur par code et par instance**, créé par migration ou commande d'instance (UUID d'instance, sans cabinet). `depot_courriel` porte `piece.deposee_par` des pièces reçues par courriel (ADR 0042).
- **Contraintes** : un utilisateur technique **ne peut recevoir ni appartenance, ni facteur d'authentification, ni session, ni lien d'invitation** : contraintes de base (déclencheurs de refus sur ces tables), refus du cas d'usage d'administration, `forbid` Cedar ; toute tentative est journalisée et alertée à l'administrateur (menaces F1.10, F1.30). Il n'a **aucun droit propre** : c'est l'identité que portent `cree_par` et l'audit, pas un compte.
- **Affichage** : un libellé constant (« Assistant IA ») résolu à l'affichage ; aucun nom.
- **Séparation des tâches** (ADR 0028) : l'utilisateur technique est un **contributeur** d'un brouillon qu'il crée, mais **ne valide jamais** ; l'humain qui valide sans l'avoir modifié n'est pas contributeur : le flux nominal passe sans changement de l'ADR 0028. Un humain qui **corrige** la proposition en devient contributeur et ne peut plus la valider si le paramètre est actif (comportement existant : `crates/api/src/serveur/routes/brouillard/validation.rs`).

### 5. Colonnes du brouillon (C1)
`brouillon.origine` (`manuelle`, `ia`, `import`, `modele`… ; les lignes existantes prennent `manuelle`), `brouillon.confiance` (niveau et **raisons** : codes stables, jamais un texte du modèle) et `brouillon.alertes` (codes d'une liste fermée), **écrits à la création** ; l'`UPDATE` du reste est inchangé. « Proposée par l'IA » = `origine = 'ia'` et non encore relue ; l'état `prete` de la spec reste hors lot. Migrations `0600`–`0604` (PR 5).

### 6. Actions et rôles du lot (C14, propositions)
La spec §20 est muette sur ces droits ; la **spec n'est pas modifiée**, l'amendement est demandé au mainteneur. Propositions pour la PR 5 :
| Action | Rôles |
|---|---|
| Activer ou désactiver l'IA d'un dossier ; voir le coût IA ; gérer l'adresse de dépôt ; inviter et affecter un client | administrateur |
| Retraiter une pièce ; confirmer ou refuser un doublon ou une fusion ; rejeter une proposition ; créer une demande au client | administrateur, valideur, collaborateur |
| `ActiverRegleApprise` (spec §20) ; `ValiderParLot` (ADR 0021) | administrateur, valideur |
| Lire ses pièces et leur statut ; `DeposerPiece` ; `RepondreDemande` ; `ConsulterIndicateursPortail` (si activés) | client, avec `forbid` sur tout le comptable (ADR 0042) |

## Conséquences
- PR 5 : `AgentIA`, ses deux actions, `forbid`, politiques du portail, rôle `sigma_ia` et approvisionnement, `audit-v2` et `sigma-verifier` (lecture v1 et v2), colonnes du brouillon, utilisateurs techniques, catalogue des droits. Aucune modification de `validation.rs`.
- Les ADR 0039 à 0042 s'appuient sur ces deux actions et sur la liste de tables ci-dessus ; une table nouvelle accessible à l'IA exige un amendement de cet ADR et du catalogue.
- Coût : un second pool et un second format d'audit ; bénéfice : la règle 6 est vérifiée par trois niveaux indépendants.

## Alternatives écartées
- **L'IA sous le rôle applicatif** avec seule la discipline du code : un seul niveau ; une erreur écrirait dans l'écriture validée.
- **Droit d'écrire les données dérivées par le rôle applicatif sur ordre du pipeline** : possible (C18, lecture stricte), mais le pipeline ne serait plus confiné par la base ; retenue seulement si le mainteneur refuse la lecture de C18.
- **Donner à l'utilisateur technique le rôle d'un humain** (Odoo, Tryton) : un compte détourné aurait des droits.
