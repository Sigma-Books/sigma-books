-- Réponses du client aux demandes du cabinet (L4, PR 13b-2 ; spec §9.6, §19 et §20 ; ADR 0042
-- point 3 et amendement de la PR 13b-2 ; plan L4-28, A'8).
--
-- Moteurs de référence (ouverts le 2026-12-28) : le portail d'Odoo laisse l'utilisateur de portail
-- poster un message sur un document (`odoo/addons/portal/controllers/thread.py:10-17`, l'auteur est
-- forcé au partenaire du portail) mais le laisse **modifier** son message (`:20-26`) et n'assainit
-- que du HTML (`mail/models/mail_thread.py:1649`) ; la liste de tickets du portail de Dolibarr est
-- en lecture seule (`htdocs/webportal/controllers/ticketlist.controller.class.php`) ; OCA et Tryton
-- n'ont aucune réponse d'un client. **Choix Sigma**, borné par la spec §9.6 (« réponse par pièce ou
-- par texte libre ») et A'8 (archivée ; la pièce interne WORM est la PR 13b-2b) : texte brut seul, ajout seul (écart
-- assumé avec Odoo : une correction est une nouvelle réponse).
--
-- Une table, **ajout seul** (ni UPDATE ni DELETE, même pour le propriétaire : déclencheur ; aucun
-- droit pour `sigma_ia`) : `reponse_client`, une ligne par réponse. `contenu` est le texte
-- canonique `reponse-client-v1` (`docs/integrite/reponse-client-v1.md`) **telle que hachée** ; `empreinte`
-- est sa SHA-256, recalculée et vérifiée par le déclencheur ci-dessous avec les lignes d'identité
-- du texte (cabinet, dossier, demande, réponse, client, instant, nature, date de la demande) : la
-- base refuse une archive qui ne dit pas ce que sa ligne dit. `empreinte_entree` est l'empreinte de
-- ce que l'appelant a envoyé (demande, nature, textes assainis) : elle distingue le rejeu d'une
-- même réponse de la réutilisation d'une clé pour une autre (même motif que `0662` et `0671`).
--
-- Le rôle du portail y a `INSERT` et `SELECT` seuls, borné à ses propres lignes
-- (`utilisateur_id = sigma.utilisateur`, comme `0669` à `0671`).
CREATE TABLE reponse_client (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    demande_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    cree_le timestamptz NOT NULL,
    -- Clé d'idempotence tirée par l'appareil (UUID), valable pour un client et un dossier.
    cle uuid NOT NULL,
    empreinte_entree bytea NOT NULL CHECK (octet_length(empreinte_entree) = 32),
    contenu text NOT NULL CHECK (
        octet_length(contenu) BETWEEN 1 AND 4000000
        AND contenu LIKE E'sigma-books reponse-client v1\n%fin\n'
        AND strpos(contenu, E'\r') = 0
    ),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, utilisateur_id, cle),
    FOREIGN KEY (cabinet_id, dossier_id, demande_id, utilisateur_id)
        REFERENCES demande_client (cabinet_id, dossier_id, id, utilisateur_id)
);
CREATE INDEX reponse_client_demande
    ON reponse_client (cabinet_id, dossier_id, demande_id, cree_le, id);

-- Transitions de la demande contrôlées en base : une réponse ne s'ajoute qu'à une demande **non
-- close** (annulée ou traitée), adressée à ce client ; l'archive dit ce que sa ligne dit. Le verrou
-- consultatif (par cabinet et demande, levé à la fin de la transaction) sérialise la réponse et la
-- clôture : sans lui, une réponse concurrente d'une clôture pourrait lui échapper. Il est bloquant
-- ici (dernière barrière) ; les routes prennent d'abord le même verrou sans attente et répondent
-- 429 si elles ne l'obtiennent pas. **Seul le rôle du portail écrit une réponse** : la valeur
-- probante de l'archive (spec §26) tient à ce que le cabinet ne puisse pas parler au nom du client.
-- Le droit `INSERT` n'est donc donné qu'à `sigma_portail`, et le déclencheur le redit
-- (`current_user`, comme `0663` : le pool applicatif ne change pas de rôle en cours de requête).
-- Fonction ordinaire (droits
-- et RLS de l'appelant), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé, aucun
-- `SECURITY DEFINER`.
CREATE FUNCTION reponse_client_garde() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    d record;
    l text[];
    instant_utc constant text := 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"';
BEGIN
    IF current_user <> 'sigma_portail' THEN
        RAISE EXCEPTION 'réponse au client : seul le client écrit sa réponse'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    PERFORM pg_catalog.pg_advisory_xact_lock(
        pg_catalog.hashtextextended(
            'reponse_client:' || NEW.cabinet_id::text || ':' || NEW.demande_id::text, 0));
    SELECT x.nature, x.cree_le INTO d FROM public.demande_client x
     WHERE x.cabinet_id = NEW.cabinet_id AND x.dossier_id = NEW.dossier_id
       AND x.id = NEW.demande_id AND x.utilisateur_id = NEW.utilisateur_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'réponse au client : demande inconnue ou adressée à un autre client'
            USING ERRCODE = 'foreign_key_violation';
    END IF;
    IF EXISTS (SELECT 1 FROM public.demande_client_cloture c
                WHERE c.cabinet_id = NEW.cabinet_id AND c.dossier_id = NEW.dossier_id
                  AND c.demande_id = NEW.demande_id) THEN
        RAISE EXCEPTION 'réponse au client : la demande est close'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.empreinte <> pg_catalog.sha256(pg_catalog.convert_to(NEW.contenu, 'UTF8')) THEN
        RAISE EXCEPTION 'réponse au client : empreinte différente de celle du contenu'
            USING ERRCODE = 'check_violation';
    END IF;
    l := pg_catalog.string_to_array(NEW.contenu, E'\n');
    IF l[2] IS DISTINCT FROM 'cabinet=' || NEW.cabinet_id::text
       OR l[3] IS DISTINCT FROM 'dossier=' || NEW.dossier_id::text
       OR l[4] IS DISTINCT FROM 'demande=' || NEW.demande_id::text
       OR l[5] IS DISTINCT FROM 'reponse=' || NEW.id::text
       OR l[6] IS DISTINCT FROM 'client=' || NEW.utilisateur_id::text
       OR l[7] IS DISTINCT FROM 'instant=' ||
              pg_catalog.to_char(NEW.cree_le AT TIME ZONE 'UTC', instant_utc)
       OR l[8] IS DISTINCT FROM 'nature=' || d.nature
       OR l[9] IS DISTINCT FROM 'demande_le=' ||
              pg_catalog.to_char(d.cree_le AT TIME ZONE 'UTC', instant_utc) THEN
        RAISE EXCEPTION 'réponse au client : le contenu ne décrit pas cette ligne'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_garde() FROM PUBLIC;
CREATE TRIGGER reponse_client_garde
    BEFORE INSERT ON reponse_client
    FOR EACH ROW EXECUTE FUNCTION reponse_client_garde();

-- Ajout seul, même pour le propriétaire : une réponse ne se modifie ni ne se supprime.
CREATE FUNCTION reponse_client_ajout_seul() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    RAISE EXCEPTION 'réponse au client : ajout seul (une correction est une nouvelle réponse)'
        USING ERRCODE = 'check_violation';
END
$$;
REVOKE EXECUTE ON FUNCTION reponse_client_ajout_seul() FROM PUBLIC;
CREATE TRIGGER reponse_client_ajout_seul
    BEFORE UPDATE OR DELETE ON reponse_client
    FOR EACH ROW EXECUTE FUNCTION reponse_client_ajout_seul();

ALTER TABLE reponse_client ENABLE ROW LEVEL SECURITY;
ALTER TABLE reponse_client FORCE ROW LEVEL SECURITY;
CREATE POLICY reponse_client_tenant ON reponse_client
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

-- Le cabinet **lit** les réponses de ses dossiers (`SELECT` seul : il ne répond jamais à la place du
-- client) ; le client relit les siennes (rejeu) et n'écrit que par colonnes explicites. Aucun
-- `UPDATE`, `DELETE` ni `TRUNCATE` ; rien pour `sigma_ia` ni `sigma_courriel`.
GRANT SELECT ON reponse_client TO sigma_application;
GRANT SELECT ON reponse_client TO sigma_portail;
GRANT INSERT (cabinet_id, dossier_id, id, demande_id, utilisateur_id, cree_le, cle,
              empreinte_entree, contenu, empreinte)
    ON reponse_client TO sigma_portail;
