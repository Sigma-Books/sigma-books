-- `sigma_ia` n'ajoute des lignes, des pièces et des contributeurs qu'à un brouillon **d'origine
-- `ia`** (L4, PR 5 ; ADR 0037 point 2 : « le cabinet seul corrige » un brouillon existant).
-- Sans ce déclencheur, le droit `INSERT` sur `brouillon_ligne`, `brouillon_piece` et
-- `brouillon_contributeur` (`0603`) lui permettrait d'ajouter des lignes à un brouillon humain
-- existant, sans toucher à sa `version`.
--
-- Fonction ordinaire (sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche
-- fixé. Elle lit `brouillon` avec les droits et la RLS de l'appelant (`sigma_ia` y a `SELECT`,
-- même cabinet et même dossier). Les autres rôles ne sont pas concernés : leurs écritures passent
-- par les cas d'usage humains.
CREATE FUNCTION brouillon_parent_origine_ia() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user = 'sigma_ia' AND NOT EXISTS (
        SELECT 1 FROM public.brouillon b
         WHERE b.cabinet_id = NEW.cabinet_id AND b.dossier_id = NEW.dossier_id
           AND b.id = NEW.brouillon_id AND b.origine = 'ia') THEN
        RAISE EXCEPTION 'sigma_ia n''ajoute qu''à un brouillon d''origine ia'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION brouillon_parent_origine_ia() FROM PUBLIC;

CREATE TRIGGER brouillon_ligne_parent_ia
    BEFORE INSERT ON brouillon_ligne
    FOR EACH ROW EXECUTE FUNCTION brouillon_parent_origine_ia();
CREATE TRIGGER brouillon_piece_parent_ia
    BEFORE INSERT ON brouillon_piece
    FOR EACH ROW EXECUTE FUNCTION brouillon_parent_origine_ia();
CREATE TRIGGER brouillon_contributeur_parent_ia
    BEFORE INSERT ON brouillon_contributeur
    FOR EACH ROW EXECUTE FUNCTION brouillon_parent_origine_ia();
