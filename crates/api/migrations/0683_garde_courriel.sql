-- Politique « porteur » de l'adresse de dépôt et gardes de base propres au rôle `sigma_courriel`
-- (L4, PR 14b-2a ; ADR 0044 amendement du 2026-12-23, point 6, et du 2026-12-24 ; ADR 0042 point
-- 6 ; modèle : `lien_acces_porteur` de `0102`, `0663`). Plage L4 `0680`–`0689`.
--
-- 1. **Recherche de l'adresse par son empreinte.** Le webhook ne connaît ni cabinet ni dossier : il
-- **présente** l'empreinte du jeton reçu (`sigma.jeton_adresse`, hexadécimal, jamais le jeton) et la
-- politique ne laisse voir que la ligne de cette empreinte. La politique est `FOR SELECT` seulement
-- (le porteur ne modifie rien) et sans clause `TO` (le catalogue refuse les politiques réservées à
-- un rôle, ADR 0011) : elle vaut pour **tous** les rôles, mais sans le réglage elle ne montre rien
-- (`decode('', 'hex')` n'est pas évalué : `NULLIF` rend `NULL`, la comparaison n'est jamais vraie).
-- Le rôle n'a le droit de lire **aucune** colonne d'empreinte (`0684`) : la politique la compare
-- sans que le rôle puisse la lire (comportement testé : `tests/depot_courriel_base.rs`).
CREATE POLICY adresse_depot_porteur ON adresse_depot
    FOR SELECT
    USING (jeton_hache = decode(NULLIF(current_setting('sigma.jeton_adresse', true), ''), 'hex'));

-- Les gardes ci-dessous bornent ce que le rôle écrit dans les tables partagées (`piece`,
-- `traitement_piece`, `tache`) ; une politique RLS ne distingue pas les rôles (le catalogue refuse
-- les politiques `TO <rôle>`). Fonctions ordinaires (droits et RLS de l'appelant, sans
-- `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé ; `current_user` est
-- le rôle de la connexion (ou de `SET ROLE`).

-- 2. Source d'une pièce : `courriel` est posée par le rôle du courriel, et par lui seul ; ce rôle
-- ne dépose aucune autre source ni une pièce interne. (`piece_source_portail`, `0663`, refuse déjà
-- que le portail pose `courriel` : sa règle est `source = 'portail'` si et seulement si le rôle du
-- portail.) La pièce du courriel ne porte pas d'identité d'utilisateur humain : `deposee_par` est
-- l'utilisateur technique `depot_courriel` (ADR 0037 point 4), écrit par le code ; il n'est pas
-- relu ici (sous `sigma_courriel`, une lecture de `utilisateur` exigerait un droit sur
-- `appartenance`, que ce rôle n'a pas : même raisonnement que `0602`), mais le registre et l'audit
-- le portent.
CREATE FUNCTION piece_source_courriel() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF (COALESCE(NEW.source, '') = 'courriel') <> (current_user = 'sigma_courriel') THEN
        RAISE EXCEPTION 'la source courriel est celle du rôle du courriel, et la sienne seule'
            USING ERRCODE = 'check_violation';
    END IF;
    IF current_user = 'sigma_courriel' AND NEW.nature <> 'externe' THEN
        RAISE EXCEPTION 'le dépôt par courriel ne dépose que des pièces externes'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION piece_source_courriel() FROM PUBLIC;
CREATE TRIGGER piece_source_courriel
    BEFORE INSERT ON piece
    FOR EACH ROW EXECUTE FUNCTION piece_source_courriel();

-- 3. Une pièce du courriel a sa ligne de registre : vérifié à la validation de la transaction
-- (le registre s'écrit après la pièce, dans la même transaction). Une pièce sans verdict ni
-- empreinte de message ne rejoindrait aucun courriel reçu.
CREATE FUNCTION piece_courriel_enregistree() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.courriel_recu_piece r
                    WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                      AND r.piece_id = NEW.id) THEN
        RAISE EXCEPTION 'pièce du courriel sans registre de réception' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION piece_courriel_enregistree() FROM PUBLIC;
CREATE CONSTRAINT TRIGGER piece_courriel_enregistree
    AFTER INSERT ON piece
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW WHEN (NEW.source = 'courriel')
    EXECUTE FUNCTION piece_courriel_enregistree();

-- 4. Un courriel déposé suit l'état **réel** de son adresse (refus par défaut) : seule une adresse
-- vivante reçoit un dépôt (issue autre que `adresse_revoquee` et `abandonne`), seule une adresse
-- fermée est consignée `adresse_revoquee` ; un message `abandonne` (mis en file puis jamais traité)
-- se consigne sur l'adresse quel que soit son état. La lecture se fait sous les droits de l'appelant : le rôle voit la
-- ligne de l'adresse par la politique porteur (ou, le contexte de dossier posé, par la politique du
-- tenant) ; une adresse invisible est refusée. Une fermeture concurrente, validée entre ce
-- contrôle et la fin de la transaction, n'est pas vue (fenêtre de quelques millisecondes,
-- acceptée : la pièce reste en quarantaine puis à la file de validation, comme tout dépôt).
CREATE FUNCTION courriel_recu_adresse_coherente() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    vivante boolean;
BEGIN
    SELECT a.revoquee_le IS NULL INTO vivante FROM public.adresse_depot a
     WHERE a.cabinet_id = NEW.cabinet_id AND a.dossier_id = NEW.dossier_id
       AND a.id = NEW.adresse_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'courriel reçu : adresse de dépôt introuvable ou invisible'
            USING ERRCODE = 'check_violation';
    END IF;
    -- Un message abandonné (jamais traité) est consigné sur l'adresse, vivante ou fermée depuis.
    IF NEW.issue <> 'abandonne' AND (NEW.issue = 'adresse_revoquee') = vivante THEN
        RAISE EXCEPTION 'courriel reçu : l''issue ne correspond pas à l''état de l''adresse'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION courriel_recu_adresse_coherente() FROM PUBLIC;
CREATE TRIGGER courriel_recu_adresse_coherente
    BEFORE INSERT ON courriel_recu
    FOR EACH ROW EXECUTE FUNCTION courriel_recu_adresse_coherente();

-- 5. État de traitement : le rôle du courriel ne fait que **recevoir** une de ses pièces (première
-- ligne, état `recue`) ; toute la suite du traitement est celle du superviseur.
CREATE FUNCTION traitement_piece_courriel() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user = 'sigma_courriel' THEN
        IF NEW.etat <> 'recue' OR NEW.rang <> 1 OR NEW.tentative <> 1 THEN
            RAISE EXCEPTION 'le dépôt par courriel ne fait que recevoir une pièce'
                USING ERRCODE = 'check_violation';
        END IF;
        IF NOT EXISTS (SELECT 1 FROM public.courriel_recu_piece r
                        WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                          AND r.piece_id = NEW.piece_id) THEN
            RAISE EXCEPTION 'le dépôt par courriel ne reçoit que ses propres pièces'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION traitement_piece_courriel() FROM PUBLIC;
CREATE TRIGGER traitement_piece_courriel
    BEFORE INSERT ON traitement_piece
    FOR EACH ROW EXECUTE FUNCTION traitement_piece_courriel();

-- 6. File de tâches : le rôle du courriel ne planifie que l'analyse d'une de ses pièces.
CREATE FUNCTION tache_courriel() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF current_user = 'sigma_courriel' THEN
        IF NEW.nature <> 'analyse' OR NEW.sujet <> 'piece' OR NEW.dossier_cible IS NULL
           OR NOT EXISTS (SELECT 1 FROM public.courriel_recu_piece r
                           WHERE r.cabinet_id = NEW.cabinet_cible AND r.dossier_id = NEW.dossier_cible
                             AND r.piece_id = NEW.objet) THEN
            RAISE EXCEPTION 'le dépôt par courriel ne planifie que l''analyse de ses propres pièces'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION tache_courriel() FROM PUBLIC;
CREATE TRIGGER tache_courriel
    BEFORE INSERT ON tache
    FOR EACH ROW EXECUTE FUNCTION tache_courriel();
