-- Cumul du mois d'un CABINET et droits de `sigma_ia` (L4, PR 7 ; ADR 0039 point 4).
--
-- Le plafond mensuel par cabinet exige de connaître la consommation de TOUS les dossiers du
-- cabinet, alors que `appel_ia` est une table de dossier (RLS : cabinet ET dossier) et que la
-- transaction de travail d'une tâche IA n'a que le dossier de la tâche en contexte. Plutôt que
-- d'élargir la lecture de `appel_ia` à tout le cabinet, un état dérivé (régime « D ») au niveau du
-- cabinet porte les deux sommes : coût (réservations et résultats, corrigé au solde) et pièces
-- distinctes du mois. Table de cabinet : politique « cabinet du contexte » seulement.
--
-- Concurrence : la ligne du mois se verrouille (`SELECT … FOR UPDATE`) avant le contrôle, si bien
-- que deux réservations du même cabinet se suivent ; le contrôle et la réservation sont dans la
-- même transaction, validée AVANT l'appel au modèle (le verrou n'est jamais tenu pendant l'appel).
-- Une réservation jamais soldée (arrêt du processus) reste comptée : le plafond ne se relâche
-- jamais tout seul, un humain le constate (choix Sigma, plus prudent que « plus récentes que le
-- bail », ADR 0039 point 4).
CREATE TABLE consommation_ia_cabinet (
    cabinet_id uuid NOT NULL REFERENCES cabinet (id),
    mois date NOT NULL,
    cout numeric(20, 8) NOT NULL DEFAULT 0 CHECK (cout >= 0),
    pieces integer NOT NULL DEFAULT 0 CHECK (pieces >= 0),
    PRIMARY KEY (cabinet_id, mois)
);

ALTER TABLE consommation_ia_cabinet ENABLE ROW LEVEL SECURITY;
ALTER TABLE consommation_ia_cabinet FORCE ROW LEVEL SECURITY;
CREATE POLICY consommation_ia_cabinet_tenant ON consommation_ia_cabinet
    FOR ALL
    USING (cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid)
    WITH CHECK (cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid);

-- État dérivé : `UPDATE` des seules colonnes de somme (que `SELECT … FOR UPDATE` exige), jamais
-- DELETE. Lecture par le rôle applicatif (coût IA de l'administrateur, PR 17).
GRANT SELECT ON consommation_ia_cabinet TO sigma_application;

-- Droits de `sigma_ia` (ADR 0037 point 2, étendu par l'amendement de la PR 7) : lire le réglage du
-- dossier ; ajouter ses appels ; tenir le cumul du cabinet. Liste exacte :
-- `catalogue/acteur_ia.toml`.
GRANT SELECT ON parametre_ia_dossier TO sigma_ia;
GRANT SELECT, INSERT ON appel_ia TO sigma_ia;
GRANT SELECT, INSERT ON consommation_ia_cabinet TO sigma_ia;
GRANT UPDATE (cout, pieces) ON consommation_ia_cabinet TO sigma_ia;
