-- Suite du durcissement de la lecture du portail (L4 ; ADR 0042 ; spec §20 : « lire SES pièces
-- envoyées et leur suivi ») : un client ne lit ni les dépôts, ni le suivi, ni les états de traitement
-- des pièces d'un **autre client du même dossier**. Même technique que `0669` : une condition de plus
-- dans la politique permissive de chaque table, valable pour `CURRENT_USER = sigma_portail` seulement
-- (listes `propre_au_client` et `propre_au_depot` du catalogue). Le cabinet (`sigma_application`) voit
-- tout. Complète `0607` et `0662` (jamais modifiées).
-- Registre de dépôt : le client ne lit que ses propres dépôts (la ligne porte son utilisateur).
DROP POLICY depot_portail_tenant ON depot_portail;
CREATE POLICY depot_portail_tenant ON depot_portail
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

-- Suivi et traitement d'une pièce : la ligne ne porte pas le déposant ; le client ne lit que ceux
-- des pièces **de ses propres dépôts** (le dépôt écrit sa ligne de registre avant le traitement).
-- La sous-requête lit `depot_portail` sous les droits de l'appelant : les rôles qui lisent ces
-- tables ont donc le droit de lire, **de ce registre, quatre colonnes** (identifiants, jamais la clé
-- d'idempotence ni l'empreinte), et la condition ne vaut que pour `sigma_portail`.
GRANT SELECT (cabinet_id, dossier_id, piece_id, utilisateur_id)
    ON depot_portail TO sigma_application, sigma_ia;

DROP POLICY suivi_piece_portail_tenant ON suivi_piece_portail;
CREATE POLICY suivi_piece_portail_tenant ON suivi_piece_portail
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR EXISTS (SELECT 1 FROM depot_portail d
                         WHERE d.cabinet_id = suivi_piece_portail.cabinet_id
                           AND d.dossier_id = suivi_piece_portail.dossier_id
                           AND d.piece_id = suivi_piece_portail.piece_id
                           AND d.utilisateur_id
                               = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid))
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR EXISTS (SELECT 1 FROM depot_portail d
                         WHERE d.cabinet_id = suivi_piece_portail.cabinet_id
                           AND d.dossier_id = suivi_piece_portail.dossier_id
                           AND d.piece_id = suivi_piece_portail.piece_id
                           AND d.utilisateur_id
                               = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid))
    );

DROP POLICY traitement_piece_tenant ON traitement_piece;
CREATE POLICY traitement_piece_tenant ON traitement_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR EXISTS (SELECT 1 FROM depot_portail d
                         WHERE d.cabinet_id = traitement_piece.cabinet_id
                           AND d.dossier_id = traitement_piece.dossier_id
                           AND d.piece_id = traitement_piece.piece_id
                           AND d.utilisateur_id
                               = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid))
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR EXISTS (SELECT 1 FROM depot_portail d
                         WHERE d.cabinet_id = traitement_piece.cabinet_id
                           AND d.dossier_id = traitement_piece.dossier_id
                           AND d.piece_id = traitement_piece.piece_id
                           AND d.utilisateur_id
                               = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid))
    );

-- Plafond du dossier : le portail ne lisant plus que ses propres dépôts, le nombre de dépôts du
-- dossier (tous clients) se lit dans un décompte **anonyme** : une ligne par dépôt, avec une clé de
-- substitution aléatoire et l'**heure** du dépôt arrondie à l'heure entière ; ni utilisateur, ni
-- pièce, ni clé étrangère vers la pièce, ni clé d'idempotence, ni empreinte. Un client qui lit ce
-- décompte (tout le dossier : `sigma_portail` y a `SELECT`) n'apprend que « il y a eu des dépôts
-- dans le dossier cette heure-là », jamais lesquels ni de qui. L'arrondi à l'heure fait compter,
-- pour la fenêtre glissante d'un jour, au plus une heure de trop (plafond au pire plus strict).
-- Ajout seul. Pas de rattrapage des dépôts antérieurs (le portail n'est pas déployé : aucun dépôt
-- réel) ; en leur absence, le plafond du jour ne compterait que les dépôts postérieurs.
CREATE TABLE depot_portail_decompte (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    heure timestamptz NOT NULL CHECK (heure = date_trunc('hour', heure, 'UTC')),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id)
);
CREATE INDEX depot_portail_decompte_jour ON depot_portail_decompte (cabinet_id, dossier_id, heure);

ALTER TABLE depot_portail_decompte ENABLE ROW LEVEL SECURITY;
ALTER TABLE depot_portail_decompte FORCE ROW LEVEL SECURITY;
CREATE POLICY depot_portail_decompte_tenant ON depot_portail_decompte
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
GRANT SELECT, INSERT ON depot_portail_decompte TO sigma_portail;
