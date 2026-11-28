-- Compteur de pointage d'un compte de trésorerie (L3-22, PR 12b de `docs/lots/L3.md` ; ADR 0034
-- point 7 « Concurrence », ADR 0032 point 8, rang 8 de l'ordre des verrous).
--
-- PostgreSQL ne permet pas de verrouiller une ligne sans `UPDATE`, et les lignes de relevé sont en
-- ajout seul : l'import, la confirmation d'un doublon, les propositions de brouillon (et, en PR
-- 13a, le pointage, sa rupture et le figement) prennent donc ce compteur `FOR UPDATE`. Deux
-- imports concurrents du même fichier se suivent : le second voit les lignes du premier et
-- n'ajoute rien (ADR 0034 point 7). La table est créée ici, première PR qui la prend ; la PR 13a
-- y ajoute ses colonnes de compteur par une migration de sa sous-plage.
--
-- État dérivé (régime « D » du plan) : créé à la demande, `UPDATE` de la seule colonne de compteur
-- (que PostgreSQL exige pour `SELECT … FOR UPDATE`), jamais `DELETE`.
CREATE TABLE compteur_pointage (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    -- Nombre d'imports de relevé du compte (ordre des imports) ; 0 : aucun.
    imports bigint NOT NULL DEFAULT 0 CHECK (imports >= 0),
    PRIMARY KEY (cabinet_id, dossier_id, compte_tresorerie_id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_tresorerie_id)
        REFERENCES compte_tresorerie (cabinet_id, dossier_id, id)
);

ALTER TABLE compteur_pointage ENABLE ROW LEVEL SECURITY;
ALTER TABLE compteur_pointage FORCE ROW LEVEL SECURITY;
CREATE POLICY compteur_pointage_tenant ON compteur_pointage
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

GRANT SELECT, INSERT ON compteur_pointage TO sigma_application;
GRANT UPDATE (imports) ON compteur_pointage TO sigma_application;
