-- Droits du rôle `sigma_portail` (L4, PR 13a ; ADR 0042 point 1, « ce qui protège réellement le
-- client » ; règle absolue 7). Le rôle est créé par l'approvisionnement du cluster
-- (`sql/approvisionnement.sql`), comme `sigma_ia` : cette migration suppose qu'il existe (sinon
-- les `GRANT` échouent : relancer `scripts/preparer-base.sh`).
--
-- Principe : le client **dépose et lit ce qui le concerne**, rien d'autre. Aucun droit sur les
-- écritures, brouillons, tiers, rapprochements, lettrage, plan des comptes, journaux, sessions,
-- utilisateurs : l'identité est authentifiée par le pool applicatif **avant** l'ouverture d'une
-- transaction de ce rôle, qui n'en relit que ce que la décision exige. La liste exacte est celle
-- de `catalogue/portail.toml`, que le test de catalogue compare aux droits réels (tout droit non
-- listé fait échouer la CI).
--
-- Les politiques RLS sont `FOR ALL` sans clause `TO` : elles s'appliquent à ce rôle (cabinet ET
-- dossier du contexte, `USING` et `WITH CHECK`) ; le `GRANT` le borne, et les déclencheurs de
-- `0663` bornent ce qu'il écrit dans les tables partagées.
GRANT USAGE ON SCHEMA public TO sigma_portail;

-- Lecture de la décision : appartenance (rôle, état), cabinet, dossier (pays, devise, fuseau du
-- contexte), affectation du client, paramètres fiscaux du dossier (durée de rétention d'une pièce
-- déposée, lue du paquet du pays).
GRANT SELECT ON appartenance, cabinet, dossier, acces_client, parametres_fiscaux_dossier
    TO sigma_portail;

-- Registre de dépôt et suivi : le client n'a **aucun** droit sur `piece` ; ses pièces sont les
-- lignes de `depot_portail`, leur sort est `suivi_piece_portail` (lecture seule).
GRANT SELECT, INSERT ON depot_portail TO sigma_portail;
GRANT SELECT ON suivi_piece_portail TO sigma_portail;

-- Dépôt : la pièce (INSERT seul, source `portail` imposée par `0663`), sa réception (première
-- ligne `recue`, SELECT parce que le déclencheur de transition de `0607` relit la dernière
-- ligne de la pièce : états et codes du dossier du contexte, jamais un contenu) et la tâche d'analyse (INSERT seul).
GRANT INSERT ON piece TO sigma_portail;
GRANT SELECT, INSERT ON traitement_piece TO sigma_portail;
GRANT INSERT ON tache TO sigma_portail;

-- Audit de ses actions (ADR 0014) : dans la transaction de l'action, portée dossier seulement,
-- comme `sigma_ia` (`0603`).
GRANT INSERT ON audit_dossier TO sigma_portail;
GRANT SELECT, INSERT ON audit_tete_dossier TO sigma_portail;
GRANT UPDATE (rang, empreinte) ON audit_tete_dossier TO sigma_portail;
