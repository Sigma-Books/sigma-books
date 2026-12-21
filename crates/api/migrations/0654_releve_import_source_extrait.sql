-- Un import de relevé peut venir d'un relevé PDF ou image relu par un humain (L4, PR 12a-2 ; ADR
-- 0034 points 5 et 7 ; règle absolue 6).
--
-- **Même voie que le CSV** : l'import de L3 (`releve_import`, `ligne_releve`, empreinte de ligne et
-- rang d'occurrence, soldes, rupture, confirmation de doublon) est le seul chemin vers
-- `ligne_releve`. Sa source est soit un dépôt lu par un profil (colonnes de L3), soit un relevé
-- extrait (nouvelles colonnes), jamais les deux. `empreinte_fichier` est alors le SHA-256 de la
-- pièce PDF ou image (couche 1 des doublons : le même PDF ne s'importe pas deux fois sur un compte).
--
-- Un import cite le relevé extrait qu'il a lu : clé composite (cabinet, dossier, pièce, tentative).
-- Le déclencheur de gel (`releve_extrait_gele`) s'appuie sur ce lien.
ALTER TABLE releve_import
    ALTER COLUMN depot_id DROP NOT NULL,
    ALTER COLUMN profil_id DROP NOT NULL,
    ALTER COLUMN profil_version DROP NOT NULL,
    ADD COLUMN extrait_piece_id uuid,
    ADD COLUMN extrait_tentative integer,
    ADD CONSTRAINT releve_import_source CHECK (
        (depot_id IS NOT NULL AND profil_id IS NOT NULL AND profil_version IS NOT NULL
         AND extrait_piece_id IS NULL AND extrait_tentative IS NULL)
        OR (depot_id IS NULL AND profil_id IS NULL AND profil_version IS NULL
            AND extrait_piece_id IS NOT NULL AND extrait_tentative IS NOT NULL)),
    ADD CONSTRAINT releve_import_extrait FOREIGN KEY
        (cabinet_id, dossier_id, extrait_piece_id, extrait_tentative)
        REFERENCES releve_extrait (cabinet_id, dossier_id, piece_id, tentative);
CREATE INDEX releve_import_extrait_lien
    ON releve_import (cabinet_id, dossier_id, extrait_piece_id, extrait_tentative);

-- Gel : un relevé extrait déjà importé ne se modifie plus (les lignes importées en sont tirées).
-- Fonction ordinaire (droits de l'appelant, sous RLS), `search_path` fixé, `EXECUTE` retiré à PUBLIC.
CREATE FUNCTION releve_extrait_gele() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.releve_import i
                WHERE i.cabinet_id = NEW.cabinet_id AND i.dossier_id = NEW.dossier_id
                  AND i.extrait_piece_id = NEW.piece_id AND i.extrait_tentative = NEW.tentative) THEN
        RAISE EXCEPTION 'relevé extrait : déjà importé, il ne se modifie plus'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION releve_extrait_gele() FROM PUBLIC;
CREATE TRIGGER releve_extrait_gele BEFORE UPDATE ON releve_extrait
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_gele();
CREATE TRIGGER releve_extrait_ligne_gele BEFORE UPDATE ON releve_extrait_ligne
    FOR EACH ROW EXECUTE FUNCTION releve_extrait_gele();
