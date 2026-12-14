-- Affectation d'un client à un dossier (L4, PR 13a ; ADR 0042 point 1 ter).
--
-- Table **distincte** de `acces_dossier` : cette dernière sert aux politiques du cabinet
-- (« affecté au dossier », délégation de validation) ; y inscrire un client risquerait qu'une
-- politique de cabinet lui ouvre un droit (confusion de privilèges). Variante « réutiliser
-- `acces_dossier` avec une contrainte et un test » évaluée et **écartée** : elle laisserait le
-- même objet servir aux deux populations, et `0660` interdit déjà à `acces_dossier` d'accueillir
-- un client.
--
-- Choix Sigma (les moteurs n'ont pas d'affectation par dossier : Odoo affecte le client par son
-- **tiers**, `odoo/addons/account/security/account_security.xml:247-258`, Tryton par la **partie**
-- du document ; Sigma cloisonne par dossier, spec §2 principe 12, F1.8).
--
-- Le rôle est figé par une clé étrangère composite : la ligne ne peut viser qu'une appartenance de
-- rôle `client` (`0660`), et cette appartenance ne change plus de rôle. Un retrait ne supprime pas
-- la ligne (historique) : il renseigne `retire_le` et `retire_par` ; une nouvelle affectation est
-- une nouvelle ligne.
CREATE TABLE acces_client (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL UNIQUE,
    utilisateur_id uuid NOT NULL,
    role text NOT NULL DEFAULT 'client' CHECK (role = 'client'),
    cree_le timestamptz NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    retire_le timestamptz,
    retire_par uuid REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, utilisateur_id, role)
        REFERENCES appartenance (cabinet_id, utilisateur_id, role),
    CHECK ((retire_le IS NULL) = (retire_par IS NULL)),
    CHECK (retire_le IS NULL OR retire_le >= cree_le)
);
-- Une seule affectation vivante par client et par dossier.
CREATE UNIQUE INDEX acces_client_vivant
    ON acces_client (cabinet_id, dossier_id, utilisateur_id) WHERE retire_le IS NULL;
CREATE INDEX acces_client_utilisateur ON acces_client (cabinet_id, utilisateur_id);

ALTER TABLE acces_client ENABLE ROW LEVEL SECURITY;
ALTER TABLE acces_client FORCE ROW LEVEL SECURITY;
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
-- Sans dossier en contexte (action du cabinet : affecter, retirer, lister), tous les dossiers du
-- cabinet ; avec un dossier (requête du client), ce dossier seul : même forme que `acces_dossier`
-- (`0001`). L'affectation est une action du cabinet pour que l'alerte « droits modifiés » (tâche
-- du cabinet, sans dossier cible) s'écrive dans la même transaction.

-- Le cabinet affecte (INSERT) et retire (UPDATE des seules colonnes de retrait) ; jamais DELETE.
GRANT SELECT, INSERT ON acces_client TO sigma_application;
GRANT UPDATE (retire_le, retire_par) ON acces_client TO sigma_application;

-- Le retrait est irréversible et unique : on ne rouvre pas une affectation retirée, on ne réécrit
-- ni la date ni l'auteur du retrait (historique). Une nouvelle affectation est une nouvelle ligne.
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
