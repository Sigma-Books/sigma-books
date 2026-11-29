-- Liens d'un pointage (L3-23, PR 13a ; ADR 0034 point 9 et amendement du 2026-11-28) : une ligne
-- de relevé ou une ligne d'écriture validée du compte de trésorerie, avec le **montant** pour
-- lequel elle entre dans le pointage, signé comme la ligne (relevé : positif = entrée d'argent,
-- ADR 0034 point 5 ; écriture : débit positif, crédit négatif). Montants `NUMERIC` exacts, jamais
-- nuls. Ajout seul. Les contrôles (signe, compte, résiduel, équilibre) sont ceux de
-- `compta-core`, doublés par les déclencheurs de `0583`.

CREATE TABLE pointage_releve (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    pointage_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    ligne_releve_id uuid NOT NULL,
    montant numeric NOT NULL CHECK (montant <> 0 AND abs(montant) < 100000000000000000000),
    PRIMARY KEY (cabinet_id, dossier_id, pointage_id, ligne_releve_id),
    FOREIGN KEY (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id)
        REFERENCES pointage (cabinet_id, dossier_id, id, compte_tresorerie_id),
    -- La ligne de relevé est du compte de trésorerie du pointage.
    FOREIGN KEY (cabinet_id, dossier_id, ligne_releve_id, compte_tresorerie_id)
        REFERENCES ligne_releve (cabinet_id, dossier_id, id, compte_tresorerie_id)
);
-- Résiduel d'une ligne : les liens qui la citent.
CREATE INDEX pointage_releve_ligne ON pointage_releve (cabinet_id, dossier_id, ligne_releve_id);

ALTER TABLE pointage_releve ENABLE ROW LEVEL SECURITY;
ALTER TABLE pointage_releve FORCE ROW LEVEL SECURITY;
CREATE POLICY pointage_releve_tenant ON pointage_releve
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `rapprochement.toml`).
GRANT SELECT, INSERT ON pointage_releve TO sigma_application;

CREATE TABLE pointage_ecriture (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    pointage_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    -- Ligne d'écriture validée : (écriture, position) ; son compte est celui du compte de
    -- trésorerie (contrôlé par le déclencheur de `0583`).
    ecriture_id uuid NOT NULL,
    position smallint NOT NULL,
    montant numeric NOT NULL CHECK (montant <> 0 AND abs(montant) < 100000000000000000000),
    PRIMARY KEY (cabinet_id, dossier_id, pointage_id, ecriture_id, position),
    FOREIGN KEY (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id)
        REFERENCES pointage (cabinet_id, dossier_id, id, compte_tresorerie_id),
    FOREIGN KEY (cabinet_id, dossier_id, ecriture_id, position)
        REFERENCES ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position)
);
CREATE INDEX pointage_ecriture_ligne
    ON pointage_ecriture (cabinet_id, dossier_id, ecriture_id, position);

ALTER TABLE pointage_ecriture ENABLE ROW LEVEL SECURITY;
ALTER TABLE pointage_ecriture FORCE ROW LEVEL SECURITY;
CREATE POLICY pointage_ecriture_tenant ON pointage_ecriture
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `rapprochement.toml`).
GRANT SELECT, INSERT ON pointage_ecriture TO sigma_application;
