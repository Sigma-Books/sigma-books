-- Durcissement de la PR 13a, relecture (L4 ; ADR 0042 point 1 ter) : `acces_client`, action du
-- cabinet, et retrait définitif. Complète `0661` (migration fusionnée, jamais modifiée).
--
-- 1. Affecter, retirer et lister les clients sont des actions du **cabinet** (le dossier est dans la
--    requête), pour que l'alerte « droits modifiés » (tâche du cabinet, sans dossier cible, `0451`)
--    s'écrive dans la même transaction. La politique prend la forme de celle d'`acces_dossier`
--    (`0001`) : dossier du contexte facultatif (`dossier_facultatif`, `catalogue/portail.toml`) ;
--    une requête du client a toujours son dossier en contexte, donc reste bornée à lui.
DROP POLICY acces_client_tenant ON acces_client;
CREATE POLICY acces_client_tenant ON acces_client
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (NULLIF(current_setting('sigma.dossier', true), '') IS NULL
             OR dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (NULLIF(current_setting('sigma.dossier', true), '') IS NULL
             OR dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid)
    );

-- 2. Le retrait est irréversible et unique : on ne rouvre pas une affectation retirée, on ne
--    réécrit ni la date ni l'auteur du retrait (historique) ; une nouvelle affectation est une
--    nouvelle ligne.
CREATE FUNCTION acces_client_retrait_definitif() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.retire_le IS NOT NULL THEN
        RAISE EXCEPTION 'affectation déjà retirée : l''historique ne se réécrit pas'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.retire_le IS NULL THEN
        RAISE EXCEPTION 'le retrait d''une affectation ne se défait pas'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.cabinet_id, NEW.dossier_id, NEW.id, NEW.utilisateur_id, NEW.role, NEW.cree_le,
        NEW.cree_par)
       IS DISTINCT FROM
       (OLD.cabinet_id, OLD.dossier_id, OLD.id, OLD.utilisateur_id, OLD.role, OLD.cree_le,
        OLD.cree_par) THEN
        RAISE EXCEPTION 'affectation immuable hors retrait' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION acces_client_retrait_definitif() FROM PUBLIC;
CREATE TRIGGER acces_client_retrait_definitif
    BEFORE UPDATE ON acces_client
    FOR EACH ROW EXECUTE FUNCTION acces_client_retrait_definitif();
