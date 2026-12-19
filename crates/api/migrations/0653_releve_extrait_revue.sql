-- Revue humaine d'un relevé lu sur un PDF ou une image (L4, PR 12a-2 ; ADR 0034 points 5 et 7,
-- ADR 0037 point 2 ; plan L4 « Modèle de données » : `releve_extrait` est de régime C, modifiable
-- **avant l'import**).
--
-- Ce que la revue modifie, et seulement cela : les valeurs lues (soldes, période, devise, textes
-- de l'en-tête ; date, valeur, libellé, montant signé, solde des lignes), le contrôle du solde et son
-- écart **recalculés par le code** à chaque correction, et l'auteur et l'instant de la dernière
-- revue. Le rôle applicatif reçoit `SELECT` et l'`UPDATE` de ces colonnes **seulement** : ni `INSERT`
-- (l'IA seule écrit ces lignes), ni `DELETE`, ni droit sur la clé (pièce, tentative, rang) ni sur
-- `cree_le`, `type_document`, `nombre_lignes`. L'extraction d'origine (`extraction.donnees`,
-- ajout seul, illisible du rôle applicatif) garde ce que le modèle a lu : la revue ne l'efface pas.
--
-- **Gel à l'import** : dès qu'un import de L3 cite le relevé (`0654`), toute modification est
-- refusée par un déclencheur, quel que soit le rôle (fonction ordinaire, sans `SECURITY DEFINER`).
-- **Version** : incrémentée à chaque correction ; l'import cite la version qu'il a relue, et est refusé
-- (409) si le relevé a changé depuis (un second relecteur peut corriger entre la revue du premier et
-- son import : l'import ne vaut que pour ce qui a été revu).
--
-- **Contrôle du solde** : à la lecture, un solde qui ne concorde pas range la pièce en traitement manuel
-- (spec §8.4, bloquant : aucun relevé n'est proposé). Mais une **correction humaine** peut rompre
-- l'égalité : `echec` et `ecart_solde` (écart exact, absent si le calcul dépasse la capacité du décimal)
-- sont alors permis ; l'import est refusé tant que le solde ne concorde pas.
ALTER TABLE releve_extrait
    ADD COLUMN revu_par uuid REFERENCES utilisateur (id),
    ADD COLUMN revu_le timestamptz,
    ADD COLUMN version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    ADD COLUMN ecart_solde numeric,
    DROP CONSTRAINT releve_extrait_controle_solde,
    DROP CONSTRAINT releve_extrait_soldes_lus,
    ADD CONSTRAINT releve_extrait_controle_solde
        CHECK (controle_solde IN ('reussi', 'echec', 'non_applicable')),
    ADD CONSTRAINT releve_extrait_soldes_lus
        CHECK (controle_solde = 'non_applicable' OR (solde_initial IS NOT NULL AND solde_final IS NOT NULL)),
    ADD CONSTRAINT releve_extrait_ecart
        CHECK (ecart_solde IS NULL OR (controle_solde = 'echec' AND ecart_solde <> 0)),
    ADD CONSTRAINT releve_extrait_revu CHECK ((revu_par IS NULL) = (revu_le IS NULL));

GRANT SELECT ON releve_extrait, releve_extrait_ligne TO sigma_application;
GRANT UPDATE (etablissement, numero_compte, periode_debut, periode_fin, solde_initial,
              solde_final, devise, controle_solde, ecart_solde, revu_par, revu_le, version)
    ON releve_extrait TO sigma_application;
GRANT UPDATE (date, date_valeur, libelle, montant, solde, alertes)
    ON releve_extrait_ligne TO sigma_application;

-- **Aucune insertion après la revue** : `sigma_ia` garde `INSERT` sur les deux tables (`0652`). Un
-- relevé neuf ne porte ni revue, ni version avancée, ni écart (l'IA n'écrit que ce qu'elle a lu) ; une
-- ligne ne s'ajoute qu'à un relevé non revu. Fonctions ordinaires (droits de l'appelant, sous RLS),
-- `search_path` fixé, `EXECUTE` retiré à PUBLIC ; le déclencheur vaut pour tout rôle, super-utilisateur
-- compris. L'import vérifie en outre que le nombre de lignes est `nombre_lignes`.
CREATE FUNCTION releve_extrait_neuf() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NEW.revu_par IS NOT NULL OR NEW.revu_le IS NOT NULL OR NEW.version <> 1
       OR NEW.ecart_solde IS NOT NULL OR NEW.controle_solde = 'echec' THEN
        RAISE EXCEPTION 'relevé extrait : un relevé neuf n''est ni revu ni en échec'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION releve_extrait_neuf() FROM PUBLIC;
CREATE TRIGGER releve_extrait_neuf BEFORE INSERT ON releve_extrait
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_neuf();

CREATE FUNCTION releve_extrait_ligne_inserable() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.releve_extrait e
                WHERE e.cabinet_id = NEW.cabinet_id AND e.dossier_id = NEW.dossier_id
                  AND e.piece_id = NEW.piece_id AND e.tentative = NEW.tentative
                  AND e.revu_par IS NOT NULL) THEN
        RAISE EXCEPTION 'relevé extrait : revu, aucune ligne ne s''ajoute'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION releve_extrait_ligne_inserable() FROM PUBLIC;
CREATE TRIGGER releve_extrait_ligne_inserable BEFORE INSERT ON releve_extrait_ligne
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_ligne_inserable();

-- **La version ne dépend pas de la bonne volonté de l'appelant** : le rôle applicatif a `UPDATE (version)`
-- et un `UPDATE` direct (hors des routes) ne doit ni figer la version, ni la reculer, ni la sauter.
-- `releve_extrait_version` : tout `UPDATE` de l'en-tête vaut une modification, la version passe à
-- `OLD.version + 1` quelle que soit la valeur écrite (version forcée). `releve_extrait_ligne_version` :
-- modifier une ligne touche l'en-tête (donc sa version) **une fois par transaction** (si l'en-tête
-- n'a pas déjà été réécrit par cette transaction, ce qui est le cas des routes : en-tête, puis lignes).
-- Fonctions ordinaires (droits de l'appelant, sous RLS), `search_path` fixé, `EXECUTE` retiré à PUBLIC.
CREATE FUNCTION releve_extrait_version() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    NEW.version := OLD.version + 1;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION releve_extrait_version() FROM PUBLIC;
CREATE TRIGGER releve_extrait_version BEFORE UPDATE ON releve_extrait
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_version();

CREATE FUNCTION releve_extrait_ligne_version() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.releve_extrait e
                    WHERE e.cabinet_id = NEW.cabinet_id AND e.dossier_id = NEW.dossier_id
                      AND e.piece_id = NEW.piece_id AND e.tentative = NEW.tentative
                      AND e.xmin = pg_catalog.pg_current_xact_id()::pg_catalog.xid) THEN
        UPDATE public.releve_extrait e SET version = e.version
         WHERE e.cabinet_id = NEW.cabinet_id AND e.dossier_id = NEW.dossier_id
           AND e.piece_id = NEW.piece_id AND e.tentative = NEW.tentative;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION releve_extrait_ligne_version() FROM PUBLIC;
CREATE TRIGGER releve_extrait_ligne_version BEFORE UPDATE ON releve_extrait_ligne
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_ligne_version();
