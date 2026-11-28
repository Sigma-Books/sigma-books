-- Comptes désignés par le dossier pour un rôle de `crates/syscohada/data/roles-comptes.toml`
-- (L3-22, PR 12b de `docs/lots/L3.md` ; ADR 0034 point 8, décision B4).
--
-- Le rôle `attente_releve` (compte d'attente des lignes de relevé sans contrepartie connue) est à
-- désigner **avant la première proposition sans règle** : Odoo exige un compte d'attente par
-- journal (`account/models/account_journal.py:508-518`, `account_bank_statement_line.py:628-
-- 642`), Tryton une affectation (`account_statement/statement.py:596-614`). Le compte vient du
-- plan du dossier (clé étrangère composite) : aucun numéro dans le code (règle absolue 9) ; la
-- suggestion 4711 / 4712 reste une donnée sourcée de `syscohada`, jamais appliquée d'office.
--
-- **Versionnée en ajout seul** : changer la désignation publie la version suivante ; la
-- dernière vaut. Les rôles `charge_prelevement` et `dette_collectee` (PR 14) prendront la même
-- table.
CREATE TABLE compte_role_dossier (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    role text NOT NULL CHECK (role IN ('attente_releve', 'charge_prelevement', 'dette_collectee')),
    version integer NOT NULL CHECK (version >= 1),
    compte_id uuid NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, role, version),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_id) REFERENCES compte (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, role, version_precedente)
        REFERENCES compte_role_dossier (cabinet_id, dossier_id, role, version),
    version_precedente integer GENERATED ALWAYS AS (NULLIF(version - 1, 0)) STORED
);

ALTER TABLE compte_role_dossier ENABLE ROW LEVEL SECURITY;
ALTER TABLE compte_role_dossier FORCE ROW LEVEL SECURITY;
CREATE POLICY compte_role_dossier_tenant ON compte_role_dossier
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
GRANT SELECT, INSERT ON compte_role_dossier TO sigma_application;
