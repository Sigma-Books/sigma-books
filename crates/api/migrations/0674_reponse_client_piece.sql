-- Pièce interne WORM de la réponse du client (L4, PR 13b-2b-1 ; spec §9.6 et §19, A'8 ; ADR 0015,
-- 0042 amendement de la PR 13b-2b-1 ; plan L4-28).
--
-- Une réponse du client est archivée en ajout seul dans `reponse_client` (`0672`) : texte canonique
-- `reponse-client-v1` et SHA-256. Ce n'est pas encore une **pièce** : A'8 veut un texte « archivé
-- comme pièce interne », sur laquelle s'appuie l'écriture que le comptable valide. Cette migration
-- relie une réponse à sa pièce interne (WORM, conservation d'au moins dix ans : contrainte de
-- `piece`, `0300`), créée par le **cabinet** sur **action humaine** (`sigma_application`, décision
-- Cedar `CreerDemandeClient`, route `.../reponses/{reponse}/piece`), jamais par le portail
-- (`0663` lui interdit toute pièce interne), l'IA, le superviseur ni un autre rôle : le déclencheur
-- exige `current_user = 'sigma_application'`, et `sigma_application` n'est membre d'aucun de ces
-- rôles (`verifier_application_hors_portail`).
--
-- Moteurs de référence (ouverts le 2026-12-29) : Odoo rattache une pièce à un enregistrement par
-- `res_model` et `res_id` (`odoo/addons/base/models/ir_attachment.py:457-459`) et en garde une somme
-- de contrôle SHA-1 en lecture seule (`:477`) ; Tryton par une référence `resource`
-- (`trytond/ir/resource.py:22`, `ir/attachment.py:25`). Ni l'un ni l'autre n'interdit de modifier
-- ou de supprimer la pièce jointe : **choix Sigma** (ajout seul, WORM, empreinte vérifiée en base).
--
-- Une table, **ajout seul** : `reponse_client_piece`, une ligne par réponse matérialisée (une
-- pièce par réponse, une réponse par pièce). Le déclencheur vérifie que la pièce est **interne**,
-- non écartée, **de même empreinte et de même taille que l'archive** (donc le texte exact de la
-- réponse), déposée par l'auteur du lien ; une pièce quelconque ne peut pas être liée. Isolation
-- (ADR 0011) : RLS forcée, politique `FOR ALL` par cabinet et dossier, clés étrangères composites,
-- `SELECT` et `INSERT` pour `sigma_application` seul ; rien pour `sigma_portail`, `sigma_ia` ni
-- `sigma_courriel`.
CREATE TABLE reponse_client_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    reponse_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    cree_le timestamptz NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, reponse_id),
    UNIQUE (cabinet_id, dossier_id, piece_id),
    FOREIGN KEY (cabinet_id, dossier_id, reponse_id)
        REFERENCES reponse_client (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id)
);

-- Fonction ordinaire (droits et RLS de l'appelant), `EXECUTE` retiré à `PUBLIC`, chemin de recherche
-- fixé, aucun `SECURITY DEFINER`. Le verrou consultatif (même clé que `0672` et `0673`) sérialise
-- la matérialisation et la clôture ; il est bloquant ici (dernière barrière : la route prend
-- d'abord le même verrou sans attente).
CREATE FUNCTION reponse_client_piece_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    r record;
BEGIN
    IF current_user <> 'sigma_application' THEN
        RAISE EXCEPTION 'réponse au client : la pièce est créée par le cabinet seul'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    SELECT x.demande_id, x.empreinte, x.contenu INTO r FROM public.reponse_client x
     WHERE x.cabinet_id = NEW.cabinet_id AND x.dossier_id = NEW.dossier_id
       AND x.id = NEW.reponse_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'réponse au client : réponse inconnue'
            USING ERRCODE = 'foreign_key_violation';
    END IF;
    PERFORM pg_catalog.pg_advisory_xact_lock(
        pg_catalog.hashtextextended(
            'reponse_client:' || NEW.cabinet_id::text || ':' || r.demande_id::text, 0));
    IF NOT EXISTS (SELECT 1 FROM public.piece p
                    WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
                      AND p.id = NEW.piece_id AND p.nature = 'interne'
                      AND p.type_contenu = 'text/plain; charset=utf-8'
                      AND p.ecartee_le IS NULL
                      AND p.empreinte = r.empreinte
                      AND p.taille = pg_catalog.octet_length(pg_catalog.convert_to(r.contenu, 'UTF8'))
                      AND p.deposee_par = NEW.cree_par) THEN
        RAISE EXCEPTION 'réponse au client : la pièce n''est pas celle de l''archive'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_piece_garde() FROM PUBLIC;
CREATE TRIGGER reponse_client_piece_garde
    BEFORE INSERT ON reponse_client_piece
    FOR EACH ROW EXECUTE FUNCTION reponse_client_piece_garde();

-- Ajout seul, même pour le propriétaire.
CREATE FUNCTION reponse_client_piece_ajout_seul() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    RAISE EXCEPTION 'réponse au client : le lien à la pièce est en ajout seul'
        USING ERRCODE = 'check_violation';
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_piece_ajout_seul() FROM PUBLIC;
CREATE TRIGGER reponse_client_piece_ajout_seul
    BEFORE UPDATE OR DELETE ON reponse_client_piece
    FOR EACH ROW EXECUTE FUNCTION reponse_client_piece_ajout_seul();

ALTER TABLE reponse_client_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE reponse_client_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY reponse_client_piece_tenant ON reponse_client_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
GRANT SELECT, INSERT ON reponse_client_piece TO sigma_application;

-- Une pièce liée à une réponse du client ne s'écarte pas (comme une pièce liée à une écriture ou à
-- un brouillon, `0352`) : c'est la preuve de ce que le client a répondu. Remplace la fonction de
-- `0352` (même déclencheur) en ajoutant ce lien.
CREATE OR REPLACE FUNCTION piece_liee_non_ecartee() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.ecartee_le IS NULL AND NEW.ecartee_le IS NOT NULL AND (
        EXISTS (SELECT 1 FROM public.ecriture_validee_piece v
                 WHERE v.cabinet_id = OLD.cabinet_id AND v.dossier_id = OLD.dossier_id
                   AND v.piece_id = OLD.id)
        OR EXISTS (SELECT 1 FROM public.brouillon_piece b
                    WHERE b.cabinet_id = OLD.cabinet_id AND b.dossier_id = OLD.dossier_id
                      AND b.piece_id = OLD.id)
        OR EXISTS (SELECT 1 FROM public.reponse_client_piece c
                    WHERE c.cabinet_id = OLD.cabinet_id AND c.dossier_id = OLD.dossier_id
                      AND c.piece_id = OLD.id)
    ) THEN
        RAISE EXCEPTION 'pièce liée : elle ne s''écarte pas' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
