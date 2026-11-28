-- Anonymisation d'un tiers sous délai de rétention (lot L3, PR 7b, L3-16 ; ADR 0031 point 7, plan
-- B6 ; modèle de menaces VP9, VP17, Q15).
--
-- Tryton `Erase` (`party/party.py:1311-1417`, `account/party.py:361-370`) : tiers inactif, solde
-- nul, données personnelles vidées. Sigma y ajoute le délai de rétention du pack du pays du
-- dossier (ADR 0030 §5), choix documenté par l'ADR 0031 point 7. Les contrôles et l'effacement
-- sont faits par l'API (`api::base::tiers::anonymiser`), avec les droits déjà accordés : `UPDATE`
-- de `tiers.nom` (L2) et de `tiers.motif_archivage` (`0500`), `DELETE` sur les tables de fiche
-- (`0501` à `0504`, régime C). La ligne du tiers, son code, son type et son compte collectif
-- restent (ils sont dans le contenu haché ou en dépendent).
--
-- `tiers_anonymisation (tiers, instant, auteur)` : ajout seul, **aucune donnée personnelle** ;
-- au plus une anonymisation par tiers (elle est irréversible).

CREATE TABLE tiers_anonymisation (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    tiers_id uuid NOT NULL,
    anonymise_le timestamptz NOT NULL DEFAULT now(),
    anonymise_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, tiers_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id)
);

ALTER TABLE tiers_anonymisation ENABLE ROW LEVEL SECURITY;
ALTER TABLE tiers_anonymisation FORCE ROW LEVEL SECURITY;
CREATE POLICY tiers_anonymisation_tenant ON tiers_anonymisation
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul : ni UPDATE ni DELETE (catalogue `tiers.toml`, liste `ajout_seul`).
GRANT SELECT, INSERT ON tiers_anonymisation TO sigma_application;
