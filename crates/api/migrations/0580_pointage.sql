-- Pointage bancaire en ajout seul (L3-23, PR 13a de `docs/lots/L3.md` ; ADR 0034 point 9 et
-- amendement du 2026-11-28 : pointage partiel ; spec §9.5).
--
-- Aucune écriture validée ni ligne de relevé n'est touchée (règle absolue 5, P3) : le pointage
-- s'écrit dans des tables propres, **en ajout seul** :
-- - `pointage` : une **opération** (compte de trésorerie, rang d'opération du compte, date de
--   l'opération dans le fuseau du dossier, origine, auteur) ;
-- - `pointage_releve` et `pointage_ecriture` (`0581`) : ses **liens**, chacun avec son montant
--   signé (pointage partiel : une ligne se pointe en plusieurs fois, la somme de ses liens non
--   rompus ne dépassant jamais son montant ; Tryton `pending_amount`,
--   `account_statement/statement.py:1210-1226` ; Odoo `amount_residual`,
--   `account_bank_statement_line.py:286-313`) ;
-- - `pointage_rupture` (`0582`) : la correction est une rupture ajoutée, jamais une suppression
--   (Dolibarr, Odoo et OCA mutent ou suppriment : écart nécessaire, P3).
-- Le **résiduel** d'une ligne est calculé, jamais écrit. La relecture rejoue les opérations par
-- **rang** (`compta_core::rapprochement::RegistrePointage::rejouer`), tiré du compteur du compte
-- (`compteur_pointage.dernier_rang`, rang 8 de l'ordre des verrous, ADR 0032 point 8).
--
-- Isolation (ADR 0011) : `dossier_id` sur chaque table, RLS activée et **forcée**, politique
-- `FOR ALL` exacte en `USING` et `WITH CHECK`, clés étrangères **composites** incluant le dossier
-- et le compte de trésorerie (un lien ne cite qu'une ligne de relevé du compte de son pointage),
-- `GRANT` minimaux, aucune fonction `SECURITY DEFINER`.

-- Compteur d'opérations de pointage du compte de trésorerie (table de la PR 12b, `0570`).
ALTER TABLE compteur_pointage
    ADD COLUMN dernier_rang bigint NOT NULL DEFAULT 0 CHECK (dernier_rang >= 0);
GRANT UPDATE (dernier_rang) ON compteur_pointage TO sigma_application;

-- Cible des clés composites des liens : une ligne de relevé et son compte de trésorerie.
ALTER TABLE ligne_releve
    ADD CONSTRAINT ligne_releve_compte UNIQUE (cabinet_id, dossier_id, id, compte_tresorerie_id);

CREATE TABLE pointage (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    -- Rang d'opération du compte (pointages et ruptures) : il ordonne la relecture.
    rang bigint NOT NULL CHECK (rang >= 1),
    -- Jour de l'opération dans le fuseau du dossier : audit et ordre seulement ; l'état à une
    -- date ne le lit pas (ADR 0034, amendement du 2026-11-27).
    date_operation date NOT NULL,
    -- `manuelle` (lignes choisies) ou `proposition_validee` (route explicite : la ligne de relevé
    -- et la ligne de trésorerie de l'écriture validée issue de sa proposition).
    origine text NOT NULL CHECK (origine IN ('manuelle', 'proposition_validee')),
    auteur uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_tresorerie_id)
        REFERENCES compte_tresorerie (cabinet_id, dossier_id, id),
    -- Cible des clés des liens et de la rupture (même compte de trésorerie).
    UNIQUE (cabinet_id, dossier_id, id, compte_tresorerie_id),
    UNIQUE (cabinet_id, dossier_id, compte_tresorerie_id, rang)
);

ALTER TABLE pointage ENABLE ROW LEVEL SECURITY;
ALTER TABLE pointage FORCE ROW LEVEL SECURITY;
CREATE POLICY pointage_tenant ON pointage
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `rapprochement.toml`).
GRANT SELECT, INSERT ON pointage TO sigma_application;
