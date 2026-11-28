-- Règles de suggestion des lignes de relevé du dossier (L3-22, PR 12b de `docs/lots/L3.md` ;
-- ADR 0034 point 8).
--
-- Règles **ordonnées**, la première qui correspond l'emporte (Tryton
-- `account_statement_rule/account.py:46-57` ; OCA `account_reconcile_oca/models/
-- account_reconcile_model.py`, tri par `sequence`). Critères et effet : une **donnée** JSON
-- canonique validée par l'API (aucune formule évaluée : le `simple_eval` de Tryton, `:320-382`,
-- n'est pas repris), relue et revalidée à chaque usage. **Versionnée en ajout seul**, comme les
-- profils (`0561`) : une version publiée ne change jamais ; désactiver une règle publie une
-- version `actif = false`. Une proposition cite la règle **et sa version**.
CREATE TABLE regle_releve (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    -- Ordre d'application (le plus petit d'abord ; à rang égal, l'identifiant).
    rang integer NOT NULL CHECK (rang BETWEEN 1 AND 100000),
    actif boolean NOT NULL,
    nom text NOT NULL CHECK (
        length(nom) <= 200 AND length(btrim(nom)) >= 1 AND nom !~ '[[:cntrl:]]'
    ),
    definition text NOT NULL CHECK (octet_length(definition) BETWEEN 2 AND 16384),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id, version),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, id, version_precedente)
        REFERENCES regle_releve (cabinet_id, dossier_id, id, version),
    version_precedente integer GENERATED ALWAYS AS (NULLIF(version - 1, 0)) STORED
);

ALTER TABLE regle_releve ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_releve FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_releve_tenant ON regle_releve
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `releves.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON regle_releve TO sigma_application;
