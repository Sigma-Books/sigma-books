-- Anonymisation d'un tiers en deux étapes (lot L3, PR 7b, L3-16 ; ADR 0031 point 7 et son
-- amendement du 2026-11-28 ; modèle de menaces VP9, VP17, Q15).
--
-- Tryton `Erase` (`party/party.py:1311-1417`, `account/party.py:361-370`) : tiers inactif, solde
-- nul, données personnelles vidées, sans délai. Sigma procède en deux étapes :
-- - `contact` (« effacement des données de contact ») : tiers archivé, solde nul ; adresses,
--   moyens de contact, coordonnées bancaires et motif d'archivage effacés ; le nom et les
--   identifiants légaux restent (ils figurent sur les pièces justificatives conservées dix ans,
--   AUDCIF art. 24) ;
-- - `complete` (« anonymisation complète ») : en plus, après la rétention du pack du pays du
--   dossier depuis la dernière écriture du tiers (ADR 0030 §5) : nom remplacé par une mention
--   fixe, identifiants légaux supprimés.
-- Les contrôles et l'effacement sont faits par l'API (`api::base::tiers`), avec les droits déjà
-- accordés : `UPDATE` de `tiers.nom` (L2) et de `tiers.motif_archivage` (`0500`), `DELETE` sur
-- les tables de fiche (`0501` à `0504`, régime C). La ligne du tiers, son code, son type et son
-- compte collectif restent toujours (ils sont dans le contenu haché ou en dépendent).
--
-- `tiers_anonymisation (tiers, étape, instant, auteur)` : ajout seul, **aucune donnée
-- personnelle** ; au plus une ligne par tiers et par étape (chaque étape est irréversible). Une
-- anonymisation complète inscrit aussi l'étape `contact` si elle n'avait pas été faite.

CREATE TABLE tiers_anonymisation (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    tiers_id uuid NOT NULL,
    etape text NOT NULL CHECK (etape IN ('contact', 'complete')),
    anonymise_le timestamptz NOT NULL DEFAULT now(),
    anonymise_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, tiers_id, etape),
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
