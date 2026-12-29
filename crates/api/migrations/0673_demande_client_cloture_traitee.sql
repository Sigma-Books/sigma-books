-- Fin de vie d'une demande au client (L4, PR 13b-2 ; ADR 0042, amendement de la PR 13b-2).
--
-- États de la demande : **ouverte** (aucune réponse, aucune clôture), **répondue** (au moins une
-- réponse, aucune clôture : le client peut en ajouter, une correction est une nouvelle réponse),
-- **close** (une ligne de `demande_client_cloture`). « Répondue » est donc **dérivé** de
-- `reponse_client` et non une clôture : le motif réservé `repondue` de `0671`, qui aurait fermé la
-- demande à la première réponse, est remplacé par `traitee` (le cabinet a lu les réponses et
-- clôt la demande). Aucune ligne `repondue` n'a jamais été écrite (aucune route ne le faisait).
ALTER TABLE demande_client_cloture DROP CONSTRAINT demande_client_cloture_motif_check;
ALTER TABLE demande_client_cloture
    ADD CONSTRAINT demande_client_cloture_motif_check CHECK (motif IN ('annulee', 'traitee'));

-- Transition contrôlée en base : une demande n'est « traitée » qu'après une réponse. Même verrou
-- que `reponse_client_garde` (`0672`, clé par cabinet et demande) : une réponse et une clôture
-- concurrentes se suivent. Ce verrou est **bloquant** : c'est la dernière barrière, atteinte
-- seulement si deux transactions franchissent ensemble le verrou **non bloquant** des routes
-- (`pg_try_advisory_xact_lock`, même clé, qui répond 429 sans attendre) ; l'attente est alors bornée
-- par la fin de l'autre transaction (délai de requête).
CREATE FUNCTION demande_client_cloture_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    PERFORM pg_catalog.pg_advisory_xact_lock(
        pg_catalog.hashtextextended(
            'reponse_client:' || NEW.cabinet_id::text || ':' || NEW.demande_id::text, 0));
    IF NEW.motif = 'traitee' AND NOT EXISTS (
        SELECT 1 FROM public.reponse_client r
         WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
           AND r.demande_id = NEW.demande_id) THEN
        RAISE EXCEPTION 'demande au client : traitée sans aucune réponse'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION demande_client_cloture_garde() FROM PUBLIC;
CREATE TRIGGER demande_client_cloture_garde
    BEFORE INSERT ON demande_client_cloture
    FOR EACH ROW EXECUTE FUNCTION demande_client_cloture_garde();
