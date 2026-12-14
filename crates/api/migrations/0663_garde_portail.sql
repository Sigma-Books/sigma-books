-- Gardes de base propres au rôle `sigma_portail` (L4, PR 13a ; ADR 0042 point 1, « ce qui
-- protège réellement le client »). Plage L4 `0660`–`0669`.
--
-- Le rôle du portail écrit dans trois tables partagées (`piece`, `traitement_piece`, `tache`) pour
-- que le dépôt d'un client suive le chemin d'une pièce comme les autres (bac à sable, ADR 0035).
-- Une politique RLS ne sait pas distinguer les rôles (le catalogue refuse les politiques
-- `TO <rôle>` et les politiques restrictives : `tests/catalogue.rs`) ; ce que ce rôle peut y
-- écrire est donc borné par des **déclencheurs**, comme l'origine d'un brouillon de l'IA (`0602`,
-- `0604`), seconde barrière derrière le code. Fonctions ordinaires (droits et RLS de l'appelant,
-- sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé. `current_user` est
-- le rôle de la connexion (ou de `SET ROLE`).

-- 1. Source d'une pièce : `portail` est posée par le rôle du portail, et par lui seul ; ce rôle ne
-- dépose aucune autre source (une pièce de cabinet ou de courriel) ni une pièce interne.
CREATE FUNCTION piece_source_portail() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF (COALESCE(NEW.source, '') = 'portail') <> (current_user = 'sigma_portail') THEN
        RAISE EXCEPTION 'la source portail est celle du rôle du portail, et la sienne seule'
            USING ERRCODE = 'check_violation';
    END IF;
    IF current_user = 'sigma_portail' AND NEW.nature <> 'externe' THEN
        RAISE EXCEPTION 'le portail ne dépose que des pièces externes'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION piece_source_portail() FROM PUBLIC;
CREATE TRIGGER piece_source_portail
    BEFORE INSERT ON piece
    FOR EACH ROW EXECUTE FUNCTION piece_source_portail();

-- 2. Une pièce du portail a son registre de dépôt : vérifié à la validation de la transaction
-- (le registre s'écrit après la pièce, dans la même transaction). Sans lui, la décision de suivi
-- (`suivi_piece_portail`) ne pourrait pas s'écrire à la validation d'une écriture.
CREATE FUNCTION piece_portail_enregistree() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.depot_portail d
                    WHERE d.cabinet_id = NEW.cabinet_id AND d.dossier_id = NEW.dossier_id
                      AND d.piece_id = NEW.id) THEN
        RAISE EXCEPTION 'pièce du portail sans registre de dépôt' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION piece_portail_enregistree() FROM PUBLIC;
CREATE CONSTRAINT TRIGGER piece_portail_enregistree
    AFTER INSERT ON piece
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW WHEN (NEW.source = 'portail')
    EXECUTE FUNCTION piece_portail_enregistree();

-- 3. État de traitement : le rôle du portail ne fait que **recevoir** une de ses pièces
-- (première ligne, état `recue`) ; toute la suite du traitement est celle du superviseur.
CREATE FUNCTION traitement_piece_portail() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user = 'sigma_portail' THEN
        IF NEW.etat <> 'recue' OR NEW.rang <> 1 OR NEW.tentative <> 1 THEN
            RAISE EXCEPTION 'le portail ne fait que recevoir une pièce' USING ERRCODE = 'check_violation';
        END IF;
        IF NOT EXISTS (SELECT 1 FROM public.depot_portail d
                        WHERE d.cabinet_id = NEW.cabinet_id AND d.dossier_id = NEW.dossier_id
                          AND d.piece_id = NEW.piece_id) THEN
            RAISE EXCEPTION 'le portail ne reçoit que ses propres pièces' USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION traitement_piece_portail() FROM PUBLIC;
CREATE TRIGGER traitement_piece_portail
    BEFORE INSERT ON traitement_piece
    FOR EACH ROW EXECUTE FUNCTION traitement_piece_portail();

-- 4. File de tâches : le rôle du portail ne planifie que l'analyse d'une de ses pièces.
CREATE FUNCTION tache_portail() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user = 'sigma_portail' THEN
        IF NEW.nature <> 'analyse' OR NEW.sujet <> 'piece' OR NEW.dossier_cible IS NULL
           OR NOT EXISTS (SELECT 1 FROM public.depot_portail d
                           WHERE d.cabinet_id = NEW.cabinet_cible AND d.dossier_id = NEW.dossier_cible
                             AND d.piece_id = NEW.objet) THEN
            RAISE EXCEPTION 'le portail ne planifie que l''analyse de ses propres pièces'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION tache_portail() FROM PUBLIC;
CREATE TRIGGER tache_portail
    BEFORE INSERT ON tache
    FOR EACH ROW EXECUTE FUNCTION tache_portail();
