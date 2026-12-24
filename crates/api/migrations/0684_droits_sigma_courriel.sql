-- Droits du rôle `sigma_courriel` (L4, PR 14b-2a ; ADR 0044 amendement du 2026-12-23, point 6 ;
-- ADR 0037 amendement du 2026-12-24 ; règle absolue 7). Le rôle est créé par l'approvisionnement du
-- cluster (`sql/approvisionnement.sql`), comme `sigma_ia` et `sigma_portail` : cette migration
-- suppose qu'il existe (sinon les `GRANT` échouent : relancer `scripts/preparer-base.sh`).
--
-- Principe : le webhook **reçoit et dépose**, rien d'autre. Aucun droit sur les écritures,
-- brouillons, tiers, rapprochements, lettrage, plan des comptes, journaux, sessions, utilisateurs,
-- et **aucune lecture de `piece`** (ses pièces sont les lignes de `courriel_recu_piece`).
-- L'authentification de l'appelant (signature du relais) est faite par le code **avant** toute
-- transaction de ce rôle. La liste exacte est celle de `catalogue/courriel.toml`, que le test de
-- catalogue compare aux droits réels (tout droit non listé fait échouer la CI).
--
-- Les politiques RLS sont `FOR ALL` sans clause `TO` : elles s'appliquent à ce rôle (cabinet ET
-- dossier du contexte, `USING` et `WITH CHECK`) ; le `GRANT` le borne, et les déclencheurs de
-- `0683` bornent ce qu'il écrit dans les tables partagées.
GRANT USAGE ON SCHEMA public TO sigma_courriel;

-- Adresse de dépôt : quatre colonnes, **jamais** l'empreinte du jeton. La ligne se trouve par la
-- politique porteur de `0683` (empreinte présentée par réglage de session) : elle ne rend que
-- `cabinet_id`, `dossier_id`, `id` et `revoquee_le`.
GRANT SELECT (cabinet_id, dossier_id, id, revoquee_le) ON adresse_depot TO sigma_courriel;

-- Contexte de la décision : l'identité du dossier (cabinet et identifiant, relus pour la décision
-- Cedar) et son **pays** (paquet du pays, rétention des pièces, ADR 0030 point 5), puis la version
-- propre de paramètres fiscaux du dossier : seulement les colonnes qui servent à résoudre la
-- rétention (pays, version, dates d'effet, contenu), jamais `empreinte`, `cree_par`, `cree_le` ni
-- `motif`, et **jamais le nom du dossier**. Lecture seule, sous la RLS du cabinet et du dossier.
GRANT SELECT (cabinet_id, id, pays) ON dossier TO sigma_courriel;
GRANT SELECT (cabinet_id, dossier_id, numero, pays, version, date_effet, date_fin, contenu)
    ON parametres_fiscaux_dossier TO sigma_courriel;

-- Courriels reçus et verdict par pièce : ajout seul (ni UPDATE ni DELETE). SELECT pour les
-- plafonds, le rejeu et le doublon (dans le dossier seulement, sous la RLS).
GRANT SELECT, INSERT ON courriel_recu, courriel_recu_piece TO sigma_courriel;

-- File d'attente et compteurs (tables d'instance sous RLS `sigma.travail = 'courriel'`) : la file
-- est lue, prise (colonnes de prise seulement), puis **supprimée** à la fin du traitement ;
-- le compteur est incrémenté (jamais supprimé ici).
GRANT SELECT, INSERT, DELETE ON courriel_attente TO sigma_courriel;
GRANT UPDATE (etat, prochaine_tentative, reserve_jusqua, prise, tentatives)
    ON courriel_attente TO sigma_courriel;
GRANT SELECT, INSERT ON courriel_compteur TO sigma_courriel;
GRANT UPDATE (nombre) ON courriel_compteur TO sigma_courriel;

-- Dépôt : la pièce (INSERT seul, source `courriel` imposée par `0683`), sa réception (première
-- ligne `recue` ; SELECT parce que le déclencheur de transition de `0607` relit la dernière ligne
-- de la pièce par `SELECT *` sous les droits de l'appelant) et la tâche d'analyse (INSERT seul).
GRANT INSERT ON piece TO sigma_courriel;
GRANT SELECT, INSERT ON traitement_piece TO sigma_courriel;
GRANT INSERT ON tache TO sigma_courriel;

-- Politique de ligne de `traitement_piece` (`0670`) : sa sous-requête lit quatre colonnes
-- d'identifiants du registre du portail (`depot_portail`), et PostgreSQL contrôle le droit sur
-- toute table citée par une politique, **quelle que soit la branche évaluée** (même `INSERT`
-- seul). Même droit minimal que celui de `sigma_application` et `sigma_ia` (`0670`) : quatre
-- colonnes d'identifiants, jamais la clé d'idempotence, l'empreinte ni le nom d'origine, sous la
-- RLS du dossier du contexte. Le rôle n'écrit ni ne lit rien d'autre de ce registre, et la
-- condition de `0670` ne vaut que pour `sigma_portail` : pour lui, la sous-requête n'est pas
-- évaluée (la liste `select_colonnes` de `catalogue/courriel.toml` le fige).
GRANT SELECT (cabinet_id, dossier_id, piece_id, utilisateur_id) ON depot_portail TO sigma_courriel;

-- Audit de ses actions (ADR 0014) : dans la transaction de l'action, portée dossier seulement,
-- comme `sigma_portail` (`0664`) et `sigma_ia` (`0603`).
GRANT INSERT ON audit_dossier TO sigma_courriel;
GRANT SELECT, INSERT ON audit_tete_dossier TO sigma_courriel;
GRANT UPDATE (rang, empreinte) ON audit_tete_dossier TO sigma_courriel;
