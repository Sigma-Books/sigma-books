-- Propositions de brouillon tirées des lignes de relevé (L3-22, PR 12b de `docs/lots/L3.md` ;
-- ADR 0034 point 8 ; règle absolue 6).
--
-- Une proposition relie une ligne de relevé au **brouillon** créé par une action explicite
-- (jamais une écriture validée : le brouillon passe par la validation humaine de L2). Elle
-- cite la règle appliquée et sa version, ou la nature « attente » (compte d'attente désigné,
-- ligne « à justifier », spec §9.6). **Ajout seul** : le sort du brouillon (supprimé, validé)
-- se lit dans le brouillard et les écritures validées, dont l'identifiant reprend celui du
-- brouillon (`0203`). Aucune clé étrangère vers `brouillon` : un brouillon se supprime ou se
-- remplace par son écriture validée, la proposition reste (trace de l'origine).
CREATE TABLE proposition_releve (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    ligne_releve_id uuid NOT NULL,
    brouillon_id uuid NOT NULL,
    nature text NOT NULL CHECK (nature IN ('regle', 'attente')),
    regle_id uuid,
    regle_version integer,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, brouillon_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, ligne_releve_id)
        REFERENCES ligne_releve (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, regle_version)
        REFERENCES regle_releve (cabinet_id, dossier_id, id, version),
    CHECK ((nature = 'regle') = (regle_id IS NOT NULL)
           AND (regle_id IS NULL) = (regle_version IS NULL))
);
CREATE INDEX proposition_releve_ligne
    ON proposition_releve (cabinet_id, dossier_id, ligne_releve_id, cree_le DESC);

ALTER TABLE proposition_releve ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_releve FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_releve_tenant ON proposition_releve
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
GRANT SELECT, INSERT ON proposition_releve TO sigma_application;
