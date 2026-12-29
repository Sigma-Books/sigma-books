-- Clôture « traitée » : toute réponse du client est matérialisée en pièce interne (L4, PR 13b-2b-1 ;
-- ADR 0042, amendement de la PR 13b-2b-1). Remplace la fonction de `0673` (même déclencheur) : en
-- plus d'au moins une réponse, **chaque** réponse de la demande a sa pièce interne
-- (`reponse_client_piece`, `0674`). Une demande n'est « traitée » qu'une fois ce que le client a
-- répondu devenu une pièce WORM sur laquelle une écriture peut s'appuyer. Même verrou que `0672`.
CREATE OR REPLACE FUNCTION demande_client_cloture_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    PERFORM pg_catalog.pg_advisory_xact_lock(
        pg_catalog.hashtextextended(
            'reponse_client:' || NEW.cabinet_id::text || ':' || NEW.demande_id::text, 0));
    IF NEW.motif = 'traitee' THEN
        IF NOT EXISTS (
            SELECT 1 FROM public.reponse_client r
             WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
               AND r.demande_id = NEW.demande_id) THEN
            RAISE EXCEPTION 'demande au client : traitée sans aucune réponse'
                USING ERRCODE = 'check_violation';
        END IF;
        IF EXISTS (
            SELECT 1 FROM public.reponse_client r
             WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
               AND r.demande_id = NEW.demande_id
               AND NOT EXISTS (SELECT 1 FROM public.reponse_client_piece p
                                WHERE p.cabinet_id = r.cabinet_id AND p.dossier_id = r.dossier_id
                                  AND p.reponse_id = r.id)) THEN
            RAISE EXCEPTION 'demande au client : une réponse n''est pas matérialisée en pièce interne'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
