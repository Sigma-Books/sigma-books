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
-- Numéro : sous-plage « règles et propositions » (`0570`–`0579`), après `ligne_releve`,
-- `releve_import` (`0571`), `regle_releve` (`0572`) et `regle_prelevement` (`0575`).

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
                                'devise_differente', 'assiette_non_trouvee',
                                'assiette_hors_bornes')),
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

-- Seconde barrière en base de « une ligne de relevé n'a qu'un brouillon **en cours** » (ADR 0034
-- point 8, précisions de la PR 12b et de la PR 14), en plus du verrou du `compteur_pointage` que
-- prennent les deux modules : une ligne ne s'inscrit pas dans une proposition (de prélèvement ou
-- de relevé) si une **autre** proposition de cette ligne a encore son brouillon, ou son écriture
-- validée de même identifiant (`0203`). Un index unique ne peut pas le dire : un brouillon
-- supprimé rend la ligne de nouveau proposable (règle commune aux deux modules). Refus :
-- `unique_violation` (23505). Fonctions ordinaires (droits de l'appelant, sous RLS), `AFTER` :
-- la politique RLS (`WITH CHECK`) est appliquée d'abord.
CREATE FUNCTION proposition_prelevement_ligne_unique() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    courant uuid;
BEGIN
    SELECT r.brouillon_id INTO courant FROM public.proposition_prelevement r
     WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
       AND r.id = NEW.proposition_id;
    IF EXISTS (
        SELECT 1 FROM (
            SELECT q.brouillon_id FROM public.proposition_releve q
             WHERE q.cabinet_id = NEW.cabinet_id AND q.dossier_id = NEW.dossier_id
               AND q.ligne_releve_id = NEW.ligne_releve_id
            UNION ALL
            SELECT r.brouillon_id FROM public.proposition_prelevement_ligne s
              JOIN public.proposition_prelevement r
                ON r.cabinet_id = s.cabinet_id AND r.dossier_id = s.dossier_id
               AND r.id = s.proposition_id
             WHERE s.cabinet_id = NEW.cabinet_id AND s.dossier_id = NEW.dossier_id
               AND s.ligne_releve_id = NEW.ligne_releve_id
        ) autre
        WHERE autre.brouillon_id <> courant
          AND (EXISTS (SELECT 1 FROM public.brouillon b
                        WHERE b.cabinet_id = NEW.cabinet_id AND b.dossier_id = NEW.dossier_id
                          AND b.id = autre.brouillon_id)
               OR EXISTS (SELECT 1 FROM public.ecriture_validee e
                           WHERE e.cabinet_id = NEW.cabinet_id AND e.dossier_id = NEW.dossier_id
                             AND e.id = autre.brouillon_id))
    ) THEN
        RAISE EXCEPTION 'ligne de relevé déjà proposée (brouillon en cours)'
            USING ERRCODE = 'unique_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION proposition_prelevement_ligne_unique() FROM PUBLIC;
CREATE TRIGGER proposition_prelevement_ligne_unique
    AFTER INSERT ON proposition_prelevement_ligne
    FOR EACH ROW EXECUTE FUNCTION proposition_prelevement_ligne_unique();

-- Même barrière sur les propositions de relevé (`0574`, table de la PR 12b, inchangée par
-- ailleurs) : une ligne proposée par le module des prélèvements ne l'est pas une seconde fois.
CREATE FUNCTION proposition_releve_ligne_unique() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM (
            SELECT q.brouillon_id FROM public.proposition_releve q
             WHERE q.cabinet_id = NEW.cabinet_id AND q.dossier_id = NEW.dossier_id
               AND q.ligne_releve_id = NEW.ligne_releve_id
            UNION ALL
            SELECT r.brouillon_id FROM public.proposition_prelevement_ligne s
              JOIN public.proposition_prelevement r
                ON r.cabinet_id = s.cabinet_id AND r.dossier_id = s.dossier_id
               AND r.id = s.proposition_id
             WHERE s.cabinet_id = NEW.cabinet_id AND s.dossier_id = NEW.dossier_id
               AND s.ligne_releve_id = NEW.ligne_releve_id
        ) autre
        WHERE autre.brouillon_id <> NEW.brouillon_id
          AND (EXISTS (SELECT 1 FROM public.brouillon b
                        WHERE b.cabinet_id = NEW.cabinet_id AND b.dossier_id = NEW.dossier_id
                          AND b.id = autre.brouillon_id)
               OR EXISTS (SELECT 1 FROM public.ecriture_validee e
                           WHERE e.cabinet_id = NEW.cabinet_id AND e.dossier_id = NEW.dossier_id
                             AND e.id = autre.brouillon_id))
    ) THEN
        RAISE EXCEPTION 'ligne de relevé déjà proposée (brouillon en cours)'
            USING ERRCODE = 'unique_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION proposition_releve_ligne_unique() FROM PUBLIC;
CREATE TRIGGER proposition_releve_ligne_unique
    AFTER INSERT ON proposition_releve
    FOR EACH ROW EXECUTE FUNCTION proposition_releve_ligne_unique();

-- Ajout seul (catalogue `prelevements.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON proposition_prelevement TO sigma_application;
GRANT SELECT, INSERT ON proposition_prelevement_ligne TO sigma_application;
GRANT SELECT, INSERT ON proposition_prelevement_controle TO sigma_application;
