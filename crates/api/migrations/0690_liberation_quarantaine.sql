-- Libération d'une pièce de la quarantaine (L4, PR 4c ; ADR 0035 §L, ADR 0039 point 2).
--
-- Jusqu'ici aucune sortie de `quarantaine` (déclencheur de `0607`). La PR 4c ajoute **une** sortie,
-- réservée à un acte humain autorisé (action Cedar `LibererQuarantaine`, administrateur du cabinet,
-- motif, audit chaîné) :
--     quarantaine -> manuelle, avec le code `liberee`, même tentative.
-- La pièce n'est **jamais** remise dans le pipeline : `manuelle` ne mène ni à `analysee` ni au
-- modèle ; elle est servie comme toute pièce en traitement manuel. Un retraitement ultérieur
-- (`manuelle -> recue`, nouvelle tentative) repasse par le bac à sable et l'antivirus : un fichier
-- toujours jugé infecté retourne en quarantaine.
--
-- Le code `liberee` n'est admis que pour cette transition (et réciproquement, la quarantaine ne
-- se quitte que par lui). Seconde barrière derrière `api::base::traitement`, comme `0607`.
-- Fonction ordinaire (droits de l'appelant, sous RLS), sans `SECURITY DEFINER`, chemin de
-- recherche fixé ; les droits d'exécution de la fonction existante sont conservés.
CREATE OR REPLACE FUNCTION traitement_piece_transition() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    precedent public.traitement_piece%ROWTYPE;
BEGIN
    SELECT * INTO precedent FROM public.traitement_piece t
     WHERE t.cabinet_id = NEW.cabinet_id AND t.dossier_id = NEW.dossier_id
       AND t.piece_id = NEW.piece_id
     ORDER BY t.rang DESC LIMIT 1;
    IF NOT FOUND THEN
        IF NEW.etat <> 'recue' OR NEW.rang <> 1 OR NEW.tentative <> 1 THEN
            RAISE EXCEPTION 'traitement de pièce : la première ligne est « recue », rang 1'
                USING ERRCODE = 'check_violation';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.rang <> precedent.rang + 1 THEN
        RAISE EXCEPTION 'traitement de pièce : rang non contigu' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.etat = 'recue' THEN
        IF precedent.etat <> 'manuelle' OR NEW.tentative <> precedent.tentative + 1 THEN
            RAISE EXCEPTION 'traitement de pièce : seul un traitement manuel se reprend'
                USING ERRCODE = 'check_violation';
        END IF;
        RETURN NEW;
    END IF;
    -- Libération : seule sortie de la quarantaine, et seul usage du code `liberee`.
    IF precedent.etat = 'quarantaine' OR NEW.code = 'liberee' THEN
        IF precedent.etat = 'quarantaine' AND NEW.etat = 'manuelle'
           AND NEW.code = 'liberee' AND NEW.tentative = precedent.tentative THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'traitement de pièce : la quarantaine ne se quitte que par une libération'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.tentative <> precedent.tentative
       OR NOT ((precedent.etat, NEW.etat) IN (
            ('recue', 'analysee'), ('recue', 'quarantaine'), ('recue', 'manuelle'),
            ('analysee', 'classee'), ('analysee', 'manuelle'),
            ('classee', 'extraite'), ('classee', 'manuelle'), ('classee', 'refusee'),
            ('extraite', 'proposee'), ('extraite', 'manuelle'))) THEN
        RAISE EXCEPTION 'traitement de pièce : transition non admise'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
