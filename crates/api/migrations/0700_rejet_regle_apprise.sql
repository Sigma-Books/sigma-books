-- Rejet d'une règle apprise proposée par un humain (L4, PR 17-1 ; ADR 0041, amendement de la PR 17-1 ;
-- spec §8.8 « active uniquement après validation par un comptable », §20 ; plan L4 C14 ; règle
-- absolue 6 : l'IA propose, l'humain valide).
--
-- `0640` admet déjà la transition `proposee -> rejetee` sans dire **qui** l'écrit ni **avec quelle
-- trace** : aucune route ne la faisait (PR 11b, point 9 : une règle `proposee` non traitée bloquait sa
-- re-proposition et comptait dans le plafond). Ce fichier la réserve à l'acte humain :
--   1. `regle_imputation_rejet` : le rejet en **ajout seul**, une ligne par règle (clé primaire :
--      un rejet est définitif), avec la version du critère que l'humain a vue (verrou optimiste),
--      son motif (texte libre de l'humain, jamais dans l'audit : F2.11, comme `rejet_proposition`,
--      `0699`, et `decision_doublon`, `0634`), son auteur et sa date ;
--   2. `regle_imputation_rejet_garde` (avant l'insertion du rejet) : liste **blanche** : seul le rôle
--      `sigma_application` écrit un rejet (42501 pour tout autre rôle, `sigma_ia` et superutilisateur
--      compris), la règle est alors `proposee`, et l'auteur du rejet est l'utilisateur authentifié
--      de la transaction (`sigma.utilisateur`, posé par le pipeline, jamais revendiqué) ;
--   3. `regle_imputation_rejet_etat` (avant la mise à jour de la règle) : l'état `rejetee` n'est admis
--      que du rôle `sigma_application` **et** si le rejet de cette règle, de cet auteur et de cet
--      instant est déjà inscrit (même transaction) ; une règle rejetée ne change plus ;
--   4. `regle_imputation_rejet_complet` (déclencheur de contrainte différé) : une ligne de rejet ne
--      survit pas à sa transaction si la règle n'est pas devenue `rejetee` (pas de trace orpheline,
--      qui interdirait un vrai rejet : un seul rejet par règle).
-- `sigma_ia`, `sigma_portail` et `sigma_courriel` n'ont aucun droit sur ces tables ; les droits de
-- `0640` (UPDATE des seules colonnes d'état) sont inchangés. Fonctions ordinaires, sans SECURITY
-- DEFINER, chemin de recherche fixé, EXECUTE retiré à PUBLIC (comme `0699`).
--
-- Effets voulus (choix Sigma) : une règle `rejetee` **n'est plus ouvrante** (`regle_ouverte_identique`
-- et `corrections_eligibles` ne retiennent que `proposee`, `active`, `suspendue`) mais n'est **pas
-- rebloquée à vie** (le contexte change) : elle ne peut être reproposée qu'avec au moins le seuil
-- `corrections_avant_regle` de corrections **postérieures au rejet** (`corrections_eligibles` écarte
-- celles observées, ou dont l'écriture a été validée, au plus tard à `rejete_le`). Elle **ne compte
-- pas** dans le plafond de 500 règles (`nombre_de_regles` exclut `rejetee` ; `archivee` reste comptée).
CREATE TABLE regle_imputation_rejet (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    regle_id uuid NOT NULL,
    -- Version du critère de la règle que l'humain a vue : verrou optimiste du rejet.
    version integer NOT NULL CHECK (version >= 1),
    motif text NOT NULL CHECK (
        length(btrim(motif)) > 0 AND octet_length(motif) <= 1000 AND motif !~ '[[:cntrl:]]'),
    rejete_par uuid NOT NULL REFERENCES utilisateur (id),
    rejete_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, regle_id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id)
        REFERENCES regle_imputation (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, version)
        REFERENCES regle_imputation_version (cabinet_id, dossier_id, regle_id, version)
);

CREATE FUNCTION regle_imputation_rejet_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user <> 'sigma_application' THEN
        RAISE EXCEPTION 'rejet de règle : le rejet est un acte humain'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    IF NEW.rejete_par IS DISTINCT FROM NULLIF(current_setting('sigma.utilisateur', true), '')::uuid THEN
        RAISE EXCEPTION 'rejet de règle : l''auteur est l''utilisateur authentifié'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM public.regle_imputation r
                    WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                      AND r.id = NEW.regle_id AND r.origine = 'apprise' AND r.etat = 'proposee') THEN
        RAISE EXCEPTION 'rejet de règle : seule une règle apprise proposée se rejette'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION regle_imputation_rejet_garde() FROM PUBLIC;
CREATE TRIGGER regle_imputation_rejet_garde BEFORE INSERT ON regle_imputation_rejet
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_rejet_garde();

CREATE FUNCTION regle_imputation_rejet_etat() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.etat = 'rejetee' THEN
        RAISE EXCEPTION 'règle rejetée : état définitif' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.etat = 'rejetee' THEN
        IF current_user <> 'sigma_application' THEN
            RAISE EXCEPTION 'rejet de règle : le rejet est un acte humain'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
        IF NEW.modifie_par IS NULL OR NOT EXISTS (
               SELECT 1 FROM public.regle_imputation_rejet j
                WHERE j.cabinet_id = NEW.cabinet_id AND j.dossier_id = NEW.dossier_id
                  AND j.regle_id = NEW.id AND j.rejete_par = NEW.modifie_par
                  AND j.rejete_le = NEW.modifie_le) THEN
            RAISE EXCEPTION 'rejet de règle : aucun rejet inscrit pour cette règle'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION regle_imputation_rejet_etat() FROM PUBLIC;
CREATE TRIGGER regle_imputation_rejet_etat BEFORE UPDATE ON regle_imputation
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_rejet_etat();

CREATE FUNCTION regle_imputation_rejet_complet() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.regle_imputation r
                    WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                      AND r.id = NEW.regle_id AND r.etat = 'rejetee') THEN
        RAISE EXCEPTION 'rejet de règle : la règle n''est pas devenue rejetée'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION regle_imputation_rejet_complet() FROM PUBLIC;
CREATE CONSTRAINT TRIGGER regle_imputation_rejet_complet AFTER INSERT ON regle_imputation_rejet
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_rejet_complet();

ALTER TABLE regle_imputation_rejet ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_imputation_rejet FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_imputation_rejet_tenant ON regle_imputation_rejet
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul pour le rôle applicatif ; aucun droit pour `sigma_ia` (règle absolue 6).
GRANT SELECT, INSERT ON regle_imputation_rejet TO sigma_application;
