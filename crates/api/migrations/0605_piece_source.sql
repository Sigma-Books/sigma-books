-- Source d'une pièce (L4, PR 4 ; plan `docs/lots/L4.md`, modèle de données, ADR 0042 point « dépôt
-- depuis le portail »). Plage L4 `0605`–`0609` : traitement des pièces.
--
-- Origine du dépôt : `cabinet` (route de dépôt du cabinet, seule en service en L4 PR 4), `portail`
-- (client, PR 13a) ou `courriel` (PR 14). Écrite à l'insertion, **jamais modifiée** : le
-- déclencheur `piece_ecart_definitif` (`0300`) garde désormais `source` parmi les colonnes
-- immuables. `NULL` : pièce déposée avant L4, par construction du cabinet (le portail et le
-- courriel n'existaient pas) ; la lecture compte `COALESCE(source, 'cabinet')`.
--
-- La clé d'idempotence d'un dépôt du portail (reprise après coupure sans doublon) arrive avec la
-- route qui s'en sert (PR 13a, plage `0660`–`0669`) : aucune colonne inutilisée ici.
ALTER TABLE piece ADD COLUMN source text CHECK (source IN ('cabinet', 'portail', 'courriel'));

-- Même corps que `0300`, avec `source` en plus dans la liste des colonnes immuables.
CREATE OR REPLACE FUNCTION piece_ecart_definitif() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.ecartee_le IS NOT NULL THEN
        RAISE EXCEPTION 'pièce déjà écartée' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.cabinet_id, NEW.dossier_id, NEW.id, NEW.nature, NEW.type_contenu, NEW.taille,
        NEW.empreinte, NEW.nom_origine, NEW.cle_objet, NEW.version_objet, NEW.retenue_jusqu_au,
        NEW.deposee_par, NEW.deposee_le, NEW.source)
       IS DISTINCT FROM
       (OLD.cabinet_id, OLD.dossier_id, OLD.id, OLD.nature, OLD.type_contenu, OLD.taille,
        OLD.empreinte, OLD.nom_origine, OLD.cle_objet, OLD.version_objet, OLD.retenue_jusqu_au,
        OLD.deposee_par, OLD.deposee_le, OLD.source) THEN
        RAISE EXCEPTION 'pièce immuable' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION piece_ecart_definitif() FROM PUBLIC;
