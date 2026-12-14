-- Durcissement de la PR 13a, relecture (L4 ; ADR 0042 point 1) : contrôle d'appartenance du compte
-- de portail **après** l'insertion, et refus d'un compte illisible. Remplace le déclencheur de
-- `0660` (migration fusionnée, jamais modifiée) : numéros `0665`–`0669`.
--
-- Défaut corrigé : `0660` lisait `utilisateur.portail` **avant** l'insertion de l'appartenance. Or
-- la RLS de `utilisateur` (`0001`) ne rend un compte visible que par son utilisateur de contexte ou
-- par l'appartenance qui le lie au cabinet : un compte invisible donnait `portail` NULL, et
-- `IS TRUE` laissait passer un compte de portail comme membre du cabinet. Lue **après**
-- l'insertion, la ligne d'appartenance (même cabinet, imposé par `WITH CHECK`) rend le compte
-- visible, et la valeur n'est jamais NULL pour un parcours valide ; un compte tout de même
-- illisible est refusé, dans les deux sens (le refus est la valeur par défaut). Un compte neuf,
-- créé « puis visible une fois membre » (`0001`), reste admis.
--
-- Fonctions ordinaires (droits et RLS de l'appelant, sans `SECURITY DEFINER`), `EXECUTE` retiré à
-- `PUBLIC`, chemin de recherche fixé.

-- Le rôle d'une appartenance ne passe ni vers `client` ni depuis `client` (avant la mise à jour).
CREATE FUNCTION appartenance_role_fige() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF (OLD.role = 'client') <> (NEW.role = 'client') THEN
        RAISE EXCEPTION 'le rôle client ne se change pas (ni vers client, ni depuis client)'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION appartenance_role_fige() FROM PUBLIC;

-- Remplace le déclencheur d'insertion et de mise à jour de `0660`.
DROP TRIGGER appartenance_portail_coherente ON appartenance;
CREATE TRIGGER appartenance_role_fige
    BEFORE UPDATE OF role ON appartenance
    FOR EACH ROW EXECUTE FUNCTION appartenance_role_fige();

CREATE OR REPLACE FUNCTION appartenance_portail_coherente() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    de_portail boolean;
BEGIN
    SELECT u.portail INTO de_portail FROM public.utilisateur u WHERE u.id = NEW.utilisateur_id;
    IF de_portail IS NULL THEN
        RAISE EXCEPTION 'compte introuvable ou invisible : appartenance refusée'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.role = 'client' AND NOT de_portail THEN
        RAISE EXCEPTION 'un client est un compte de portail' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.role <> 'client' AND de_portail THEN
        RAISE EXCEPTION 'un compte de portail n''est jamais membre du cabinet'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
CREATE TRIGGER appartenance_portail_coherente
    AFTER INSERT ON appartenance
    FOR EACH ROW EXECUTE FUNCTION appartenance_portail_coherente();
