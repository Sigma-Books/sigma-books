-- Durcissement de la PR 13a, relecture (L4 ; ADR 0042) : le rôle `sigma_portail` ne lit, de
-- l'appartenance et de l'affectation, que **les lignes de l'utilisateur du contexte**. Complète
-- `0001`, `0661` et `0666` (migrations fusionnées, jamais modifiées).
--
-- Défaut corrigé : `0666` rend le dossier du contexte facultatif dans la politique de `acces_client`
-- (affecter, retirer et lister les clients sont des actions du cabinet). Sans dossier en contexte, le
-- rôle du portail aurait donc lu les affectations de **tous** les clients du cabinet ; de même, la
-- politique d'`appartenance` ne borne que le cabinet (autres clients, membres). Le catalogue interdit
-- une politique réservée à un rôle (`TO`) ou restrictive (ADR 0011) : la borne est une condition de
-- plus de la politique permissive existante, qui ne vaut que pour ce rôle (`CURRENT_USER`) ; les
-- autres rôles sont inchangés. Sous `sigma_portail`, le contexte (cabinet, dossier éventuel,
-- utilisateur) est posé par le pipeline du portail à partir du jeton de session, jamais du client.
-- Forme déclarée dans `catalogue/portail.toml` (liste `propre_au_client`).
DROP POLICY acces_client_tenant ON acces_client;
CREATE POLICY acces_client_tenant ON acces_client
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (NULLIF(current_setting('sigma.dossier', true), '') IS NULL
             OR dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid)
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (NULLIF(current_setting('sigma.dossier', true), '') IS NULL
             OR dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid)
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );

DROP POLICY appartenance_tenant ON appartenance;
CREATE POLICY appartenance_tenant ON appartenance
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );

-- `traitement_piece` : la lecture reste entière pour le dossier du contexte (états et codes, jamais
-- un contenu) et ne peut pas être resserrée : le déclencheur de transition de `0607` relit la
-- dernière ligne de la pièce par `SELECT *` **sous les droits de l'appelant** (pas de
-- `SECURITY DEFINER`, règle de la base) ; une vue `security_invoker` exigerait de toute façon le
-- droit sur la table. Résidu accepté, consigné dans l'ADR 0042 : aucune route ne renvoie cette lecture.
