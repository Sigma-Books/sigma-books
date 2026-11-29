-- Règles de lettrage automatique du dossier (L3-19, PR 9b de `docs/lots/L3.md` ; ADR 0032
-- point 7 ; spec §10.1).
--
-- Les règles elles-mêmes sont **fixes et déterministes**, dans l'ordre de la spec (référence,
-- montant exact, combinaison) et calculées par le crate pur `compta_core::lettrage` : aucune
-- formule n'est stockée ni évaluée (Tryton `simple_eval` non repris, F11). Le dossier n'en règle
-- que le **paramétrage** : combinaison active ou non, bornes de la combinaison (nombre de lignes,
-- budget d'évaluations : F2.16) et le paramètre « application automatique » (désactivé par défaut,
-- spec §10.1). Sans aucune version, les valeurs par défaut de l'API s'appliquent (combinaison
-- active, 6 lignes, 100 000 évaluations, application automatique désactivée).
--
-- **Versionnées en ajout seul** comme les règles de relevé (`0572`) : une version publiée ne
-- change jamais ; la dernière fait foi ; chaque version cite la précédente (suite sans trou).
-- Isolation (ADR 0011) : RLS activée et forcée, politique exacte, clés composites, `GRANT`
-- minimaux, aucune fonction `SECURITY DEFINER`.
CREATE TABLE regle_lettrage (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    version integer NOT NULL CHECK (version BETWEEN 1 AND 100),
    -- Règle 3 (combinaison bornée) active ; les règles 1 et 2 le sont toujours (ordre de la spec).
    combinaison boolean NOT NULL,
    -- Bornes de la combinaison (`compta_core::lettrage::Bornes`) : plafonds de l'ADR 0032
    -- point 7 (valeurs initiales), que le dossier peut abaisser, jamais dépasser.
    lignes_max smallint NOT NULL CHECK (lignes_max BETWEEN 2 AND 6),
    budget integer NOT NULL CHECK (budget BETWEEN 1 AND 100000),
    -- Application des propositions sans validation ligne à ligne (spec §10.1).
    application_automatique boolean NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    version_precedente integer GENERATED ALWAYS AS (NULLIF(version - 1, 0)) STORED,
    PRIMARY KEY (cabinet_id, dossier_id, version),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, version_precedente)
        REFERENCES regle_lettrage (cabinet_id, dossier_id, version)
);

ALTER TABLE regle_lettrage ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_lettrage FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_lettrage_tenant ON regle_lettrage
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `lettrage.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON regle_lettrage TO sigma_application;
