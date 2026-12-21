-- Corrections observées et lien des règles à leurs corrections d'origine (L4, PR 11a ; ADR 0041
-- points 2 et 3 ; spec §8.8).
--
-- Une **correction** est la différence constatée entre l'imputation proposée par l'IA
-- (`proposition_ia`, instantané de `0641`) et l'écriture que le cabinet a validée pour la même pièce
-- (l'écriture validée reprend l'identifiant du brouillon : `proposition_ia.brouillon_id`). Elle est
-- calculée par l'acteur « système » (la surveillance du dossier, ADR 0025 amendé), jamais par
-- l'IA : aucun droit de `sigma_ia` sur ces tables. Ajout seul. Codes et numéros de comptes seulement.
--
--   `observation_proposition`   une ligne par proposition **examinée** (conforme ou corrigée) : sans
--                               elle, un second passage recalculerait tout, et la suspension (PR 11b)
--                               n'aurait pas de dénominateur (« applications » d'une règle) ;
--   `correction`                une ligne par proposition **corrigée** : valeurs proposées et finales
--                               de chaque champ (compte, journal, TVA) et la liste des champs changés ;
--   `regle_imputation_correction`  corrections d'origine d'une règle apprise (visible à l'activation,
--                               séparation des tâches de la PR 11b) ; une correction ne fonde qu'une
--                               règle (UNIQUE).
CREATE TABLE observation_proposition (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL,
    ecriture_id uuid NOT NULL,
    corrigee boolean NOT NULL,
    -- Motif constant d'une proposition abandonnée (donnée invalide) : notée examinée, jamais
    -- réessayée, inscrite à l'audit ; NULL pour une proposition observée normalement.
    abandon text CHECK (abandon = 'donnee_invalide'),
    CHECK (abandon IS NULL OR NOT corrigee),
    observee_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative)
        REFERENCES proposition_ia (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, ecriture_id)
        REFERENCES ecriture_validee (cabinet_id, dossier_id, id)
);

CREATE TABLE correction (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL,
    ecriture_id uuid NOT NULL,
    tiers_id uuid NOT NULL,
    journal_propose text NOT NULL,
    journal_final text NOT NULL,
    comptes_proposes text[] NOT NULL,
    comptes_finaux text[] NOT NULL,
    tva_proposee text[] NOT NULL,
    tva_finale text[] NOT NULL,
    champs text[] NOT NULL CHECK (
        cardinality(champs) BETWEEN 1 AND 3 AND champs <@ ARRAY['compte', 'journal', 'tva']::text[]
        AND array_position(champs, NULL) IS NULL),
    -- Le valideur de l'écriture : auteur de la correction (séparation des tâches, PR 11b).
    auteur uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative)
        REFERENCES observation_proposition (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, journal_propose)
        REFERENCES journal (cabinet_id, dossier_id, code),
    FOREIGN KEY (cabinet_id, dossier_id, journal_final)
        REFERENCES journal (cabinet_id, dossier_id, code),
    CHECK (cardinality(comptes_proposes) BETWEEN 1 AND 200
           AND cardinality(comptes_finaux) BETWEEN 1 AND 200
           AND cardinality(tva_proposee) <= 200 AND cardinality(tva_finale) <= 200
           AND array_position(comptes_proposes, NULL) IS NULL
           AND array_position(comptes_finaux, NULL) IS NULL
           AND array_position(tva_proposee, NULL) IS NULL
           AND array_position(tva_finale, NULL) IS NULL),
    -- Le jeu de champs annoncé est exactement celui qui diffère.
    CHECK ((('compte' = ANY (champs)) = (comptes_proposes IS DISTINCT FROM comptes_finaux))
           AND (('journal' = ANY (champs)) = (journal_propose <> journal_final))
           AND (('tva' = ANY (champs)) = (tva_proposee IS DISTINCT FROM tva_finale)))
);
CREATE INDEX correction_par_tiers ON correction (cabinet_id, dossier_id, tiers_id);

CREATE TABLE regle_imputation_correction (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    regle_id uuid NOT NULL,
    correction_id uuid NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, regle_id, correction_id),
    UNIQUE (cabinet_id, dossier_id, correction_id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id)
        REFERENCES regle_imputation (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, correction_id)
        REFERENCES correction (cabinet_id, dossier_id, id)
);

-- Une règle apprise ne devient active que si elle porte ses corrections d'origine.
CREATE FUNCTION regle_imputation_origine_requise() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.origine = 'apprise' AND NEW.etat = 'active' AND OLD.etat <> 'active'
       AND NOT EXISTS (
           SELECT 1 FROM regle_imputation_correction l
           WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
             AND l.regle_id = NEW.id) THEN
        RAISE EXCEPTION 'règle apprise sans corrections d''origine' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
REVOKE EXECUTE ON FUNCTION regle_imputation_origine_requise() FROM PUBLIC;
CREATE TRIGGER regle_imputation_origine_requise BEFORE UPDATE ON regle_imputation
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_origine_requise();

ALTER TABLE observation_proposition ENABLE ROW LEVEL SECURITY;
ALTER TABLE observation_proposition FORCE ROW LEVEL SECURITY;
CREATE POLICY observation_proposition_tenant ON observation_proposition
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Corrections écartées : une correction qui ne peut fonder une règle (donnée invalide, constatée à la
-- proposition de la règle) est notée une fois, avec un motif constant, et n'est plus relue ni
-- réauditée à chaque passage. Ajout seul.
CREATE TABLE correction_ecartee (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    correction_id uuid NOT NULL,
    motif text NOT NULL CHECK (motif = 'donnee_invalide'),
    ecartee_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, correction_id),
    FOREIGN KEY (cabinet_id, dossier_id, correction_id)
        REFERENCES correction (cabinet_id, dossier_id, id)
);
ALTER TABLE correction_ecartee ENABLE ROW LEVEL SECURITY;
ALTER TABLE correction_ecartee FORCE ROW LEVEL SECURITY;
CREATE POLICY correction_ecartee_tenant ON correction_ecartee
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
ALTER TABLE correction ENABLE ROW LEVEL SECURITY;
ALTER TABLE correction FORCE ROW LEVEL SECURITY;
CREATE POLICY correction_tenant ON correction
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
ALTER TABLE regle_imputation_correction ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_imputation_correction FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_imputation_correction_tenant ON regle_imputation_correction
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul, rôle applicatif (acteur « système ») : ni UPDATE ni DELETE. Aucun droit pour `sigma_ia`.
GRANT SELECT, INSERT ON observation_proposition, correction, regle_imputation_correction,
    correction_ecartee
    TO sigma_application;
