-- Propositions de brouillon tirées d'un paiement soumis à prélèvement (L3-24, PR 14 de
-- `docs/lots/L3.md` ; ADR 0034 point 10, décision B5 ; règle absolue 6).
--
-- Une proposition relie une **opération** (une ligne de paiement reconnue par une règle, et les
-- lignes de prélèvement et de frais du même relevé que l'utilisateur lui rattache) au
-- **brouillon** créé par une action explicite : jamais une écriture validée (le brouillon passe par
-- la validation humaine de L2). Elle enregistre la **version des paramètres fiscaux** appliquée
-- au contrôle (ADR 0030 : la version de la date de l'opération) et le **résultat du contrôle**
-- par prélèvement (montant attendu, montant lu sur le relevé, statut) : le montant du relevé
-- n'est jamais recalculé, le calcul sert de contrôle (ADR 0034 point 10).
--
-- **Ajout seul** (catalogue `prelevements.toml`). Aucune clé étrangère vers `brouillon` : un
-- brouillon se supprime ou devient une écriture validée de même identifiant (`0203`), la
-- proposition reste (trace de l'origine), comme `proposition_releve` (`0574`).
--
-- Numéro : dépend de `ligne_releve`, `releve_import` (`0571`) et `regle_releve` (`0572`), donc
-- au-dessus de `0574` (sous-plage des correctifs de L3, comme `0596`).

-- Clé candidate : une ligne de proposition cite la ligne de relevé **et son import** (celui de la
-- proposition), par une clé étrangère composite.
ALTER TABLE ligne_releve
    ADD CONSTRAINT ligne_releve_id_import UNIQUE (cabinet_id, dossier_id, id, import_id);

CREATE TABLE proposition_prelevement (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    import_id uuid NOT NULL,
    brouillon_id uuid NOT NULL,
    -- Règle de suggestion qui a reconnu le paiement, et sa version.
    regle_id uuid NOT NULL,
    regle_version integer NOT NULL,
    -- Version du paramétrage de prélèvement de cette règle.
    regle_prelevement_version integer NOT NULL,
    -- Version des paramètres fiscaux à la date de l'opération (forme de `0207`) ; nulle si aucune
    -- version ne s'applique à cette date.
    version_parametres text
        CHECK (version_parametres ~ '^[a-z]{2}-[0-9]{4}\.[0-9]{1,4}(\+d[0-9]{1,10})?$'),
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, brouillon_id),
    UNIQUE (cabinet_id, dossier_id, id, import_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, import_id)
        REFERENCES releve_import (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, regle_version)
        REFERENCES regle_releve (cabinet_id, dossier_id, id, version),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, regle_prelevement_version)
        REFERENCES regle_prelevement (cabinet_id, dossier_id, regle_id, version)
);
CREATE INDEX proposition_prelevement_recentes
    ON proposition_prelevement (cabinet_id, dossier_id, cree_le DESC, id DESC);

-- Lignes de relevé de l'opération : le paiement (une seule), les lignes de prélèvement (avec leur
-- code) et les lignes de frais. Une ligne figure au plus une fois par proposition.
CREATE TABLE proposition_prelevement_ligne (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    proposition_id uuid NOT NULL,
    import_id uuid NOT NULL,
    ligne_releve_id uuid NOT NULL,
    nature text NOT NULL CHECK (nature IN ('paiement', 'prelevement', 'frais')),
    code text CHECK (code ~ '^[A-Z][A-Z0-9_]{0,63}$'),
    PRIMARY KEY (cabinet_id, dossier_id, proposition_id, ligne_releve_id),
    FOREIGN KEY (cabinet_id, dossier_id, proposition_id, import_id)
        REFERENCES proposition_prelevement (cabinet_id, dossier_id, id, import_id),
    FOREIGN KEY (cabinet_id, dossier_id, ligne_releve_id, import_id)
        REFERENCES ligne_releve (cabinet_id, dossier_id, id, import_id),
    CHECK ((nature = 'prelevement') = (code IS NOT NULL))
);
CREATE UNIQUE INDEX proposition_prelevement_un_paiement
    ON proposition_prelevement_ligne (cabinet_id, dossier_id, proposition_id)
    WHERE nature = 'paiement';
CREATE INDEX proposition_prelevement_ligne_releve
    ON proposition_prelevement_ligne (cabinet_id, dossier_id, ligne_releve_id);

-- Contrôle d'un prélèvement de la règle sur l'opération : assiette, montants attendu (avant et
-- après arrondi) et lu, statut. Montants en décimal exact (`NUMERIC`, jamais de flottant).
CREATE TABLE proposition_prelevement_controle (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    proposition_id uuid NOT NULL,
    code text NOT NULL CHECK (code ~ '^[A-Z][A-Z0-9_]{0,63}$'),
    statut text NOT NULL CHECK (statut IN ('conforme', 'ecart', 'exonere', 'non_calculable')),
    -- Motif d'un contrôle non calculable (version absente, prélèvement absent ou hors validité,
    -- devise différente, assiette non trouvée dans le texte).
    motif text CHECK (motif IN ('sans_version', 'absent_de_la_version', 'hors_validite',
                                'devise_differente', 'assiette_non_trouvee')),
    -- Exonération déclarée par la règle et son sort (retenue, ou non : inconnue de la version,
    -- seuil dépassé).
    exoneration text CHECK (exoneration ~ '^[A-Z][A-Z0-9_]{0,63}-[A-Za-z0-9_]{1,8}$'),
    exoneration_retenue boolean,
    assiette numeric NOT NULL CHECK (assiette >= 0),
    attendu_avant_arrondi numeric CHECK (attendu_avant_arrondi >= 0),
    attendu numeric CHECK (attendu >= 0),
    lu numeric NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, proposition_id, code),
    FOREIGN KEY (cabinet_id, dossier_id, proposition_id)
        REFERENCES proposition_prelevement (cabinet_id, dossier_id, id),
    CHECK ((statut = 'non_calculable') = (motif IS NOT NULL)),
    CHECK ((statut = 'non_calculable') = (attendu IS NULL)),
    CHECK ((attendu IS NULL) = (attendu_avant_arrondi IS NULL)),
    CHECK ((exoneration IS NULL) = (exoneration_retenue IS NULL))
);

ALTER TABLE proposition_prelevement ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_prelevement FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_prelevement_tenant ON proposition_prelevement
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

ALTER TABLE proposition_prelevement_ligne ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_prelevement_ligne FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_prelevement_ligne_tenant ON proposition_prelevement_ligne
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

ALTER TABLE proposition_prelevement_controle ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_prelevement_controle FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_prelevement_controle_tenant ON proposition_prelevement_controle
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul (catalogue `prelevements.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON proposition_prelevement TO sigma_application;
GRANT SELECT, INSERT ON proposition_prelevement_ligne TO sigma_application;
GRANT SELECT, INSERT ON proposition_prelevement_controle TO sigma_application;
