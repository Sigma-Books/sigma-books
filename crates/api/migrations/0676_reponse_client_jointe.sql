-- Pièces jointes du client à sa réponse (L4, PR 13b-2b-2 ; spec §9.6 et §19, A'8 ; ADR 0042,
-- amendement de la PR 13b-2b-2 ; plan L4-28).
--
-- Le client joint un justificatif à sa réponse par **le même chemin que le dépôt du portail** (13a :
-- route de dépôt, bac à sable et antivirus, verdicts, doublons des couches 1 et 2, plafonds F3.4) :
-- il dépose d'abord le fichier, puis **cite** la pièce obtenue dans sa réponse. Il n'existe aucun
-- chemin de dépôt parallèle. La réponse archivée (`reponse-client-v1`, `0672`) porte une ligne
-- `piece=rang;piece;empreinte` par pièce citée (le format la prévoit dès la version 1 : les vecteurs
-- existants ne changent pas) ; la matérialisation en pièce interne WORM (`0674`) hache donc ces
-- empreintes avec le texte de la réponse.
--
-- Cette table **relie** la réponse à ses pièces et laisse la base vérifier ce que `api` annonce :
-- la pièce citée est un dépôt **du même client** (registre `depot_portail`, `0662`), de la même
-- empreinte, non refusée par le cabinet ; l'archive cite exactement cette ligne ; et, à la fin de la
-- transaction, **toutes** les lignes `piece=` de l'archive ont leur lien (contrainte différée). Moteurs
-- de référence (`ir_attachment`, Odoo `ir_attachment.py:457-459` ; Tryton `ir/attachment.py:25-40`) :
-- la pièce jointe se modifie et se supprime dans les deux : **écart assumé**, ajout seul ici.
--
-- Ajout seul, même pour le propriétaire (déclencheur) ; `INSERT` par colonnes pour `sigma_portail`
-- seul, `SELECT` pour lui (bornée à ses lignes, `utilisateur_id` répété) et pour `sigma_application` ;
-- rien pour `sigma_ia` ni `sigma_courriel`. Clés étrangères composites vers la réponse (et son
-- client) et vers la pièce. Fonctions ordinaires, `EXECUTE` retiré à `PUBLIC`, chemin de recherche
-- fixé, aucun `SECURITY DEFINER`.
ALTER TABLE reponse_client
    ADD CONSTRAINT reponse_client_id_client UNIQUE (cabinet_id, dossier_id, id, utilisateur_id);

-- L'empreinte du lien est **celle de la pièce** : clé étrangère composite vers `piece` (vérifiée par
-- le propriétaire de la table, donc sans droit nouveau). Sans elle, le déclencheur comparerait
-- l'archive à `depot_portail.empreinte`, écrite par `sigma_portail`, sans lien avec le fichier réel.
-- `piece.empreinte` est immuable (`piece_ecart_definitif`, `0300`) et aucun rôle n'a `DELETE`.
ALTER TABLE piece
    ADD CONSTRAINT piece_id_empreinte UNIQUE (cabinet_id, dossier_id, id, empreinte);

CREATE TABLE reponse_client_jointe (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    reponse_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    rang integer NOT NULL CHECK (rang BETWEEN 1 AND 65535),
    piece_id uuid NOT NULL,
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    PRIMARY KEY (cabinet_id, dossier_id, reponse_id, rang, piece_id),
    FOREIGN KEY (cabinet_id, dossier_id, reponse_id, utilisateur_id)
        REFERENCES reponse_client (cabinet_id, dossier_id, id, utilisateur_id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, empreinte)
        REFERENCES piece (cabinet_id, dossier_id, id, empreinte)
);
CREATE INDEX reponse_client_jointe_piece
    ON reponse_client_jointe (cabinet_id, dossier_id, piece_id);

CREATE FUNCTION reponse_client_jointe_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    ligne text;
BEGIN
    IF current_user <> 'sigma_portail' THEN
        RAISE EXCEPTION 'pièce jointe : seul le client joint un fichier à sa réponse'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    ligne := 'piece=' || NEW.rang::text || ';' || NEW.piece_id::text || ';'
          || pg_catalog.encode(NEW.empreinte, 'hex');
    -- L'archive cite exactement cette pièce (le texte commence par le marqueur, sans ligne vide).
    IF NOT EXISTS (SELECT 1 FROM public.reponse_client r
                    WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                      AND r.id = NEW.reponse_id
                      AND pg_catalog.strpos(E'\n' || r.contenu, E'\n' || ligne || E'\n') > 0) THEN
        RAISE EXCEPTION 'pièce jointe : la réponse archivée ne cite pas cette pièce'
            USING ERRCODE = 'check_violation';
    END IF;
    -- Un dépôt du même client, de la même empreinte (la clé étrangère la lie à `piece`), que le
    -- cabinet n'a pas **refusé** (`suivi_piece_portail`, seule trace d'un écart de pièce du portail).
    IF NOT EXISTS (SELECT 1 FROM public.depot_portail d
                    WHERE d.cabinet_id = NEW.cabinet_id AND d.dossier_id = NEW.dossier_id
                      AND d.piece_id = NEW.piece_id AND d.utilisateur_id = NEW.utilisateur_id
                      AND d.empreinte = NEW.empreinte)
       OR EXISTS (SELECT 1 FROM public.suivi_piece_portail s
                   WHERE s.cabinet_id = NEW.cabinet_id AND s.dossier_id = NEW.dossier_id
                     AND s.piece_id = NEW.piece_id AND s.statut = 'refusee') THEN
        -- Nom de contrainte stable : `api` le reconnaît (écart du cabinet survenu entre la lecture
        -- et l'insertion) pour répondre 400 comme pour toute pièce citée non admise.
        RAISE EXCEPTION 'pièce jointe : ce n''est pas un dépôt admis de ce client'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'reponse_client_jointe_depot_admis';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_jointe_garde() FROM PUBLIC;
CREATE TRIGGER reponse_client_jointe_garde
    BEFORE INSERT ON reponse_client_jointe
    FOR EACH ROW EXECUTE FUNCTION reponse_client_jointe_garde();

CREATE FUNCTION reponse_client_jointe_ajout_seul() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    RAISE EXCEPTION 'pièce jointe : ajout seul (une correction est une nouvelle réponse)'
        USING ERRCODE = 'check_violation';
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_jointe_ajout_seul() FROM PUBLIC;
CREATE TRIGGER reponse_client_jointe_ajout_seul
    BEFORE UPDATE OR DELETE ON reponse_client_jointe
    FOR EACH ROW EXECUTE FUNCTION reponse_client_jointe_ajout_seul();

-- Complétude, **différée à la fin de la transaction** : chaque ligne `piece=` de l'archive a son
-- lien (le texte ne se modifie pas, les liens ne se retirent pas : l'égalité est définitive). Une
-- réponse qui cite une pièce sans lien, ou dont le lien manque, est refusée au `COMMIT`.
CREATE FUNCTION reponse_client_jointes_completes() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    cites bigint;
    liees bigint;
BEGIN
    SELECT pg_catalog.count(*) INTO cites
      FROM pg_catalog.unnest(pg_catalog.string_to_array(NEW.contenu, E'\n')) AS l(ligne)
     WHERE l.ligne LIKE 'piece=%';
    SELECT pg_catalog.count(*) INTO liees FROM public.reponse_client_jointe j
     WHERE j.cabinet_id = NEW.cabinet_id AND j.dossier_id = NEW.dossier_id
       AND j.reponse_id = NEW.id;
    IF cites <> liees THEN
        RAISE EXCEPTION 'réponse au client : les pièces citées et leurs liens diffèrent'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_jointes_completes() FROM PUBLIC;
CREATE CONSTRAINT TRIGGER reponse_client_jointes_completes
    AFTER INSERT ON reponse_client
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION reponse_client_jointes_completes();

ALTER TABLE reponse_client_jointe ENABLE ROW LEVEL SECURITY;
ALTER TABLE reponse_client_jointe FORCE ROW LEVEL SECURITY;
CREATE POLICY reponse_client_jointe_tenant ON reponse_client_jointe
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );

GRANT SELECT ON reponse_client_jointe TO sigma_application;
GRANT SELECT ON reponse_client_jointe TO sigma_portail;
GRANT INSERT (cabinet_id, dossier_id, reponse_id, utilisateur_id, rang, piece_id, empreinte)
    ON reponse_client_jointe TO sigma_portail;
