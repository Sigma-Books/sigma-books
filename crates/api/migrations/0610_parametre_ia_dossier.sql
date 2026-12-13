-- Interrupteur IA du dossier et restriction facultative de la politique de localisation (L4,
-- PR 7 ; ADR 0036 point 2, ADR 0039). Régime « C » du plan : configuration modifiable (par le
-- rôle applicatif ; la route d'administration, son action Cedar et son audit arrivent avec
-- l'interface des paramètres IA, PR 17 ; spec §20).
--
-- **Refus par défaut** : une ligne absente vaut `ia_active = false`, et la colonne est fausse par
-- défaut. L'IA ne peut s'exécuter que si les TROIS interrupteurs sont allumés : `SIGMA_IA_ACTIVEE`
-- (instance), la politique de localisation (instance, restreinte par ce dossier) et `ia_active`.
--
-- `fournisseurs`, `regions`, `etapes`, `classes` : sous-ensemble **de la politique d'instance**
-- (un dossier ne peut que RESTREINDRE, jamais élargir : `ia::evaluer` intersecte). `NULL` = pas de
-- restriction sur cette dimension ; un tableau vide = rien n'est permis. Valeurs : noms logiques
-- (`^[a-z0-9_]{1,40}$`) ou, pour `etapes` et `classes`, listes fermées.
CREATE TABLE parametre_ia_dossier (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    ia_active boolean NOT NULL DEFAULT false,
    fournisseurs text[],
    regions text[],
    etapes text[],
    classes text[],
    modifie_par uuid NOT NULL REFERENCES utilisateur (id),
    modifie_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    CHECK (fournisseurs IS NULL OR (cardinality(fournisseurs) <= 50
        AND array_to_string(fournisseurs, ',') ~ '^[a-z0-9_,]*$')),
    CHECK (regions IS NULL OR (cardinality(regions) <= 50
        AND array_to_string(regions, ',') ~ '^[a-z0-9_,]*$')),
    CHECK (etapes IS NULL
        OR etapes <@ ARRAY['classification', 'extraction', 'imputation']::text[]),
    CHECK (classes IS NULL
        OR classes <@ ARRAY['images_piece', 'champs_extraits', 'contexte_imputation']::text[])
);

ALTER TABLE parametre_ia_dossier ENABLE ROW LEVEL SECURITY;
ALTER TABLE parametre_ia_dossier FORCE ROW LEVEL SECURITY;
CREATE POLICY parametre_ia_dossier_tenant ON parametre_ia_dossier
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Configuration : lecture, création, modification des seules colonnes de réglage ; jamais DELETE
-- (désactiver = `ia_active = false`). `sigma_ia` : lecture seule (migration `0612`).
GRANT SELECT, INSERT ON parametre_ia_dossier TO sigma_application;
GRANT UPDATE (ia_active, fournisseurs, regions, etapes, classes, modifie_par, modifie_le)
    ON parametre_ia_dossier TO sigma_application;
