-- Fusion de tiers par lien et rupture de fusion (lot L3, PR 7b, L3-16 ; ADR 0031 point 6, plan D1).
--
-- Voie « tiers et trésorerie », sous-plage 0500 à 0509 (crates/api/README.md, « Migrations »).
--
-- Les trois moteurs lus réécrivent le tiers des lignes (Tryton `party/party.py:1218-1274`,
-- `account/party.py:351-358`), contournent l'audit (Odoo `merge_partner_automatic.py:8-9`) ou
-- suppriment la source (Dolibarr `societe.class.php:6208-6400`). Sigma ne le peut pas : le tiers
-- est dans le contenu haché des écritures validées (règle absolue 5). La fusion est donc un
-- **lien en ajout seul** : aucune ligne d'écriture (brouillon ou validée) n'est réécrite.
--
-- - `tiers_fusion` (source, cible, instant, auteur, motif) : ajout seul. La source est archivée
--   par l'API dans la même transaction. Source et cible : même dossier (clés étrangères
--   composites), distinctes.
-- - `tiers_fusion_rupture` (fusion, instant, auteur, motif) : ajout seul ; une fusion est rompue
--   au plus une fois. Une fusion se **défait par une rupture**, jamais par une suppression
--   (menace F1.26 : « réversible par une rupture »).
-- - **Seule exception à l'ajout seul** : le `motif` (texte libre, qui peut nommer une personne)
--   est mis à `NULL` par l'anonymisation complète du tiers source ou cible (ADR 0031 point 7,
--   amendement du 2026-11-28 ; VP17 ; loi n° 2008-12 art. 35 et 69, lue par extraits : choix
--   Sigma). `UPDATE (motif)` seul est accordé, et le déclencheur `tiers_fusion_motif_efface`
--   refuse toute autre colonne changée et toute valeur non nulle ; jamais de `DELETE`.
-- - Vue `tiers_resolu` : **seule** résolution du tiers d'une ligne (ADR 0031 point 6 :
--   « faite en un seul endroit ») : pour chaque tiers, la cible de la fusion non rompue dont il
--   est la source, sinon lui-même. Les lettrages, l'échéancier et les éditions de L3 la lisent
--   (`api::base::tiers::resoudre` et jointure sur `tiers_resolu`). `security_invoker` : lue sous
--   les droits et la RLS de l'appelant.
-- - Profondeur 1 (ADR 0031 point 6) : une cible n'est jamais source, une source n'est jamais
--   cible ni source de deux fusions non rompues. L'API le contrôle sous les verrous des deux
--   tiers (409 `fusion_chainee`) ; le déclencheur `tiers_fusion_profondeur` le refuse encore en
--   base (seconde barrière).

CREATE TABLE tiers_fusion (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    source_id uuid NOT NULL,
    cible_id uuid NOT NULL,
    -- `NULL` seulement après l'anonymisation complète d'un des deux tiers (l'API l'exige à la
    -- fusion et à la rupture).
    motif text CHECK (length(motif) <= 200 AND length(btrim(motif)) >= 1),
    fusionne_le timestamptz NOT NULL DEFAULT now(),
    fusionne_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, source_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, cible_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    CHECK (source_id <> cible_id)
);
CREATE INDEX tiers_fusion_source ON tiers_fusion (cabinet_id, dossier_id, source_id);
CREATE INDEX tiers_fusion_cible ON tiers_fusion (cabinet_id, dossier_id, cible_id);

ALTER TABLE tiers_fusion ENABLE ROW LEVEL SECURITY;
ALTER TABLE tiers_fusion FORCE ROW LEVEL SECURITY;
CREATE POLICY tiers_fusion_tenant ON tiers_fusion
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul, hors l'effacement du motif (ci-dessous) ; jamais de DELETE.
GRANT SELECT, INSERT ON tiers_fusion TO sigma_application;
GRANT UPDATE (motif) ON tiers_fusion TO sigma_application;

CREATE TABLE tiers_fusion_rupture (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    fusion_id uuid NOT NULL,
    -- `NULL` seulement après l'anonymisation complète d'un des deux tiers (l'API l'exige à la
    -- fusion et à la rupture).
    motif text CHECK (length(motif) <= 200 AND length(btrim(motif)) >= 1),
    rompu_le timestamptz NOT NULL DEFAULT now(),
    rompu_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    -- Une fusion est rompue au plus une fois.
    UNIQUE (cabinet_id, dossier_id, fusion_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, fusion_id)
        REFERENCES tiers_fusion (cabinet_id, dossier_id, id)
);

ALTER TABLE tiers_fusion_rupture ENABLE ROW LEVEL SECURITY;
ALTER TABLE tiers_fusion_rupture FORCE ROW LEVEL SECURITY;
CREATE POLICY tiers_fusion_rupture_tenant ON tiers_fusion_rupture
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

GRANT SELECT, INSERT ON tiers_fusion_rupture TO sigma_application;
GRANT UPDATE (motif) ON tiers_fusion_rupture TO sigma_application;

-- Seconde barrière de l'effacement du motif (le droit de colonne est la première) : une mise à
-- jour ne peut que mettre `motif` à `NULL` ; toute autre colonne changée est refusée. Fonction
-- ordinaire (droits de l'appelant), commune aux deux tables.
CREATE FUNCTION tiers_fusion_motif_efface() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF NEW.motif IS NOT NULL
       OR (to_jsonb(NEW) - 'motif') IS DISTINCT FROM (to_jsonb(OLD) - 'motif') THEN
        RAISE EXCEPTION 'fusion de tiers : seul l''effacement du motif est admis'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION tiers_fusion_motif_efface() FROM PUBLIC;

CREATE TRIGGER tiers_fusion_motif_efface
    BEFORE UPDATE ON tiers_fusion
    FOR EACH ROW EXECUTE FUNCTION tiers_fusion_motif_efface();
CREATE TRIGGER tiers_fusion_rupture_motif_efface
    BEFORE UPDATE ON tiers_fusion_rupture
    FOR EACH ROW EXECUTE FUNCTION tiers_fusion_motif_efface();

-- Fusions non rompues.
CREATE VIEW tiers_fusion_active WITH (security_invoker = true) AS
    SELECT f.cabinet_id, f.dossier_id, f.id, f.source_id, f.cible_id
    FROM tiers_fusion f
    WHERE NOT EXISTS (SELECT 1 FROM tiers_fusion_rupture r
                       WHERE r.cabinet_id = f.cabinet_id AND r.dossier_id = f.dossier_id
                         AND r.fusion_id = f.id);
GRANT SELECT ON tiers_fusion_active TO sigma_application;

-- Tiers résolu de chaque tiers : la cible de sa fusion non rompue, sinon lui-même (profondeur 1 :
-- une cible n'est jamais source, la résolution s'arrête là).
CREATE VIEW tiers_resolu WITH (security_invoker = true) AS
    SELECT t.cabinet_id, t.dossier_id, t.id AS tiers_id,
           coalesce(f.cible_id, t.id) AS resolu_id
    FROM tiers t
    LEFT JOIN tiers_fusion_active f
      ON f.cabinet_id = t.cabinet_id AND f.dossier_id = t.dossier_id AND f.source_id = t.id;
GRANT SELECT ON tiers_resolu TO sigma_application;

-- Seconde barrière de la profondeur 1 (l'API la contrôle sous les verrous des deux tiers).
-- `AFTER` : la politique RLS (`WITH CHECK`) est appliquée d'abord. Fonction ordinaire (droits
-- de l'appelant, sous RLS : la nouvelle fusion est dans le dossier du contexte).
CREATE FUNCTION tiers_fusion_profondeur() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.tiers_fusion_active f
                WHERE f.cabinet_id = NEW.cabinet_id AND f.dossier_id = NEW.dossier_id
                  AND f.id <> NEW.id
                  AND (f.source_id = NEW.source_id
                       OR f.source_id = NEW.cible_id
                       OR f.cible_id = NEW.source_id)) THEN
        RAISE EXCEPTION 'fusion de tiers : profondeur 1 dépassée'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION tiers_fusion_profondeur() FROM PUBLIC;

CREATE TRIGGER tiers_fusion_profondeur
    AFTER INSERT ON tiers_fusion
    FOR EACH ROW EXECUTE FUNCTION tiers_fusion_profondeur();
