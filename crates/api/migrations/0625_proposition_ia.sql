-- Proposition de l'IA pour une pièce, en **ajout seul** (L4, PR 9 ; ADR 0037 point 2, ADR 0039
-- points 2, 5 et 6, plan L4 « Modèle de données »). Donnée **dérivée** : elle relie l'extraction
-- d'une pièce au brouillon que l'acteur IA a proposé et garde ce qui explique la proposition
-- (niveau de confiance et raisons, alertes, origine de l'imputation). Aucun effet comptable
-- (règle absolue 6, lecture C18) : le brouillon, seul, peut le devenir, par validation humaine.
--
-- Une ligne par `(pièce, tentative)` : la clé d'unicité de l'ADR 0039 point 2, donc une étape
-- rejouée n'ajoute pas une seconde proposition (la clé primaire est aussi la barrière contre deux
-- passages simultanés, avec le verrou consultatif de la pièce).
--
-- **Aucune clé étrangère vers `brouillon`** (comme `proposition_releve`, `0574`) : le cabinet
-- modifie et supprime un brouillon (ADR 0021) ; supprimer le brouillon d'une proposition ne doit
-- ni échouer ni effacer la trace de la proposition. `brouillon_id` est un identifiant, sans lien.
-- L'extraction d'origine, le tiers et la pièce sont des clés composites : le dossier y figure.
--
-- Rien d'un contenu de pièce (F2.11) : des codes stables, des identifiants. Les noms de fournisseur
-- et de modèle sont des noms logiques, comme dans `extraction` (`0621`).
CREATE TABLE proposition_ia (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    -- Colonne constante : la clé composite de l'extraction contient son étape.
    etape text NOT NULL DEFAULT 'extraction' CHECK (etape = 'extraction'),
    brouillon_id uuid NOT NULL,
    tiers_id uuid NOT NULL,
    -- Niveau **calculé par le code** (`compta-core`), jamais repris du modèle (ADR 0039 point 6).
    niveau text NOT NULL CHECK (niveau IN ('faible', 'moyen', 'eleve')),
    raisons text[] NOT NULL CHECK (
        cardinality(raisons) BETWEEN 1 AND 20
        AND array_position(raisons, NULL) IS NULL
        AND array_to_string(raisons, ',') ~ '^[a-z0-9_]{1,40}(,[a-z0-9_]{1,40})*$'),
    alertes text[] NOT NULL DEFAULT '{}' CHECK (
        cardinality(alertes) <= 20
        AND array_position(alertes, NULL) IS NULL
        AND (cardinality(alertes) = 0
             OR array_to_string(alertes, ',') ~ '^[a-z0-9_]{1,40}(,[a-z0-9_]{1,40})*$')),
    -- Étage de l'imputation qui a décidé (spec §8.5) : règle validée, historique du tiers, modèle.
    origine_imputation text NOT NULL CHECK (origine_imputation IN ('regle', 'historique', 'modele')),
    -- Code de l'écriture type de `crates/syscohada/data/ecritures-types.toml` appliquée.
    ecriture_type text NOT NULL CHECK (ecriture_type ~ '^[a-z0-9_]{1,40}$'),
    -- Modèle employé : renseigné si et seulement si l'imputation vient du modèle.
    fournisseur text CHECK (fournisseur ~ '^[a-z0-9_]{1,40}$'),
    modele text CHECK (modele ~ '^[a-z0-9_]{1,40}$'),
    prompt_nom text CHECK (prompt_nom ~ '^[a-z0-9_-]{1,60}$'),
    prompt_version integer CHECK (prompt_version >= 1),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    UNIQUE (cabinet_id, dossier_id, brouillon_id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative, etape)
        REFERENCES extraction (cabinet_id, dossier_id, piece_id, tentative, etape),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    CHECK ((origine_imputation = 'modele')
           = (fournisseur IS NOT NULL AND modele IS NOT NULL
              AND prompt_nom IS NOT NULL AND prompt_version IS NOT NULL)),
    CHECK (origine_imputation = 'modele'
           OR (fournisseur IS NULL AND modele IS NULL
               AND prompt_nom IS NULL AND prompt_version IS NULL))
);

ALTER TABLE proposition_ia ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_ia FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_ia_tenant ON proposition_ia
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `proposition_ia.toml`). Aucun droit pour le rôle applicatif : l'écran de
-- validation (PR 16) le demandera avec son besoin. Le rôle `sigma_ia` : `0626`.
