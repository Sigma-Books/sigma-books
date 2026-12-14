-- Identité du client du portail (L4, PR 13a ; ADR 0042 point 1). Plage L4 `0660`–`0669`.
--
-- Le client est un `utilisateur` d'appartenance de rôle `client`, **distinct des utilisateurs du
-- cabinet** : un compte est « de portail » ou ne l'est pas, dès sa création, jamais les deux. Cela
-- tient à une colonne posée à la création du compte (`utilisateur.portail`, jamais modifiée) et à
-- trois déclencheurs qui la font respecter à la base même : l'appartenance, la session et
-- l'affectation à un dossier. Un client ne devient jamais membre du cabinet, un membre du cabinet
-- ne devient jamais client, et un client n'a ni affectation de cabinet (`acces_dossier`, `0001`)
-- ni session longue.
--
-- Moteurs de référence (lus le 2026-12-14) : Odoo ne distingue pas le client par une autre
-- nature d'identité, mais par un **groupe** d'un `res.users` (`odoo/addons/base/security/
-- base_groups.xml:74-83`) **exclusif** de ceux du personnel : `_check_disjoint_groups`
-- (`odoo/addons/base/models/res_users.py:535-546`, « no users are both portal and users »).
-- Tryton tient `web.user` à part des utilisateurs internes (`modules/web_user/user.py:59-72`).
-- Les deux convergent sur l'exclusivité (client XOR interne) : c'est ce que fixe cette migration.
-- L'imposer par une colonne immuable et des déclencheurs plutôt que par une contrainte de modèle
-- est un choix Sigma (la base est la dernière barrière).

-- Compte de portail. Posé à la création par `api` (invitation de rôle `client`), jamais modifié :
-- le rôle applicatif n'a pas `UPDATE` sur cette colonne (`0001` : aucun `UPDATE` sur `utilisateur`).
ALTER TABLE utilisateur ADD COLUMN portail boolean NOT NULL DEFAULT false;
ALTER TABLE utilisateur ADD CONSTRAINT utilisateur_portail_non_technique
    CHECK (NOT (portail AND technique IS NOT NULL));
-- `0600` a limité l'insertion aux colonnes nommées : `portail` s'y ajoute.
GRANT INSERT (portail) ON utilisateur TO sigma_application;

-- Rôle `client` : appartenance et invitation l'admettent. Un client ne se fabrique que par
-- l'invitation de rôle `client` (`InviterClient`) ; la route générique d'invitation de membre
-- ne l'accepte pas (`ROLES` de `crate::base::administration`).
ALTER TABLE appartenance DROP CONSTRAINT appartenance_role_check;
ALTER TABLE appartenance ADD CONSTRAINT appartenance_role_check
    CHECK (role IN ('administrateur', 'valideur', 'collaborateur', 'auditeur', 'client'));
ALTER TABLE invitation DROP CONSTRAINT invitation_role_check;
ALTER TABLE invitation ADD CONSTRAINT invitation_role_check
    CHECK (role IN ('administrateur', 'valideur', 'collaborateur', 'auditeur', 'client'));
-- Cible des clés étrangères composites qui figent le rôle (`acces_client`, `0661`).
ALTER TABLE appartenance ADD CONSTRAINT appartenance_role_unique
    UNIQUE (cabinet_id, utilisateur_id, role);

-- Une appartenance de rôle `client` n'existe que pour un compte de portail, et réciproquement ;
-- son rôle ne passe jamais de `client` à un autre, ni l'inverse. Fonction ordinaire (droits et RLS
-- de l'appelant, sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé.
-- Si le compte est invisible à l'appelant (contexte d'utilisateur absent), `portail` est NULL :
-- une appartenance `client` est alors refusée (le refus est la valeur par défaut) ; l'autre sens
-- ne l'est que pour un compte de portail **lu**, ce que posent toujours les parcours de `api`
-- (`sigma.utilisateur`, `crate::base::liens`).
CREATE FUNCTION appartenance_portail_coherente() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    de_portail boolean;
BEGIN
    IF TG_OP = 'UPDATE' AND (OLD.role = 'client') <> (NEW.role = 'client') THEN
        RAISE EXCEPTION 'le rôle client ne se change pas (ni vers client, ni depuis client)'
            USING ERRCODE = 'check_violation';
    END IF;
    IF TG_OP = 'INSERT' THEN
        SELECT u.portail INTO de_portail FROM public.utilisateur u WHERE u.id = NEW.utilisateur_id;
        IF NEW.role = 'client' AND de_portail IS NOT TRUE THEN
            RAISE EXCEPTION 'un client est un compte de portail' USING ERRCODE = 'check_violation';
        END IF;
        IF NEW.role <> 'client' AND de_portail IS TRUE THEN
            RAISE EXCEPTION 'un compte de portail n''est jamais membre du cabinet'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION appartenance_portail_coherente() FROM PUBLIC;
CREATE TRIGGER appartenance_portail_coherente
    BEFORE INSERT OR UPDATE OF role ON appartenance
    FOR EACH ROW EXECUTE FUNCTION appartenance_portail_coherente();

-- Une affectation de cabinet (`acces_dossier`, qui sert aux politiques du cabinet) n'est jamais
-- celle d'un client : l'affectation d'un client est `acces_client` (`0661`), sans effet sur les
-- politiques « affecté au dossier » du cabinet (ADR 0042 point 1 ter, confusion de privilèges).
CREATE FUNCTION acces_dossier_hors_client() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.appartenance a
                WHERE a.cabinet_id = NEW.cabinet_id AND a.utilisateur_id = NEW.utilisateur_id
                  AND a.role = 'client') THEN
        RAISE EXCEPTION 'un client n''a pas d''affectation de cabinet (acces_client)'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION acces_dossier_hors_client() FROM PUBLIC;
CREATE TRIGGER acces_dossier_hors_client
    BEFORE INSERT OR UPDATE ON acces_dossier
    FOR EACH ROW EXECUTE FUNCTION acces_dossier_hors_client();

-- Session courte (ADR 0042 point 1) : la session d'un compte de portail est reconnue comme telle
-- par la base, pour que ses durées (réglages d'instance, jamais supérieures à celles du cabinet)
-- s'appliquent. Colonne posée à l'insertion par le déclencheur, d'après le compte : `api` ne la
-- nomme pas, ne la modifie pas (aucun `UPDATE` accordé). Compte invisible : NULL, l'insertion
-- échoue (refus par défaut).
ALTER TABLE session ADD COLUMN portail boolean NOT NULL DEFAULT false;
ALTER TABLE session ALTER COLUMN portail DROP DEFAULT;
CREATE FUNCTION session_portail() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    SELECT u.portail INTO NEW.portail FROM public.utilisateur u WHERE u.id = NEW.utilisateur_id;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION session_portail() FROM PUBLIC;
CREATE TRIGGER session_portail
    BEFORE INSERT ON session
    FOR EACH ROW EXECUTE FUNCTION session_portail();
