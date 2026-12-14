-- Durcissement de la PR 13a, relecture (L4 ; ADR 0042 point 1) : le suivi d'une pièce du portail
-- dit toujours l'état réel de la pièce. Complète `0662` (migration fusionnée, jamais modifiée).
--
-- Le rôle applicatif a `INSERT` sur `suivi_piece_portail` : sans ce garde, le cabinet pourrait
-- écrire `acceptee` sans écriture validée liée, ou `refusee` sur une pièce non écartée, et le
-- `ON CONFLICT DO NOTHING` du déclencheur d'acceptation garderait la ligne contradictoire.
-- `acceptee` : la pièce est liée à une écriture validée et n'est pas écartée ; `refusee` : la pièce
-- est écartée et n'est liée à aucune écriture validée (`0352` interdit déjà d'écarter une pièce
-- liée). Fonction ordinaire (droits et RLS de l'appelant), `EXECUTE` retiré à `PUBLIC`.
--
-- Montée de version : le contrôle ne porte que sur les insertions à venir ; les lignes existantes
-- ont été écrites par la route d'écart et le déclencheur d'acceptation, donc cohérentes.
CREATE FUNCTION suivi_piece_portail_coherent() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    ecartee boolean;
    liee boolean;
BEGIN
    SELECT p.ecartee_le IS NOT NULL INTO ecartee FROM public.piece p
     WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
       AND p.id = NEW.piece_id AND p.source = 'portail';
    liee := EXISTS (SELECT 1 FROM public.ecriture_validee_piece l
                     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
                       AND l.piece_id = NEW.piece_id);
    IF ecartee IS NULL
       OR (NEW.statut = 'acceptee' AND (ecartee OR NOT liee))
       OR (NEW.statut = 'refusee' AND (NOT ecartee OR liee)) THEN
        RAISE EXCEPTION 'le suivi ne dit pas l''état réel de la pièce' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION suivi_piece_portail_coherent() FROM PUBLIC;
CREATE TRIGGER suivi_piece_portail_coherent
    BEFORE INSERT ON suivi_piece_portail
    FOR EACH ROW EXECUTE FUNCTION suivi_piece_portail_coherent();

-- Une pièce déjà écartée ne devient pas « acceptée » (le déclencheur ci-dessus le refuserait et
-- ferait échouer la validation d'une écriture) : le déclencheur d'acceptation de `0662` l'ignore.
CREATE OR REPLACE FUNCTION suivi_piece_portail_acceptee() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.piece p
                WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
                  AND p.id = NEW.piece_id AND p.source = 'portail'
                  AND p.ecartee_le IS NULL) THEN
        INSERT INTO public.suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, cree_le)
        VALUES (NEW.cabinet_id, NEW.dossier_id, NEW.piece_id, 'acceptee', now())
        ON CONFLICT DO NOTHING;
    END IF;
    RETURN NEW;
END
$$;
