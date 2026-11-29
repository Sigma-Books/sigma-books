-- Paramétrage de prélèvement attaché à une règle de suggestion de relevé (L3-24, PR 14 de
-- `docs/lots/L3.md` ; ADR 0034 point 10, décision B5).
--
-- Une ligne de relevé est **reconnue** comme soumise au prélèvement de 0,5 % (CGI art. 220 ter)
-- ou à la taxe sur les transferts d'argent (art. 395 s.) quand la **première règle de
-- suggestion active qui lui correspond** (`regle_releve`, `0572` : même ordre que les
-- propositions de relevé) porte un paramétrage de prélèvement actif. Le paramétrage est une
-- **donnée** JSON canonique validée par l'API (codes génériques du socle de `crates/fiscal`, rôle
-- de compte du dossier pour chacun, exonération déclarée facultative, compte des frais de
-- l'opérateur facultatif) : aucun taux, plafond ni numéro de compte n'y est écrit par le code
-- (règles absolues 9 ; les valeurs viennent du paquet du pays à la date de l'opération).
--
-- **Versionné en ajout seul**, comme la règle (`0572`) : une version publiée ne change jamais ;
-- désactiver publie une version `actif = false`. Une proposition cite la version.
--
-- Numéro : la table dépend de `regle_releve` (`0572`) ; une migration de la sous-plage des
-- comptes de trésorerie (`0550`–`0559`) passerait avant elle sur une base neuve. Elle prend donc
-- la sous-plage des correctifs de L3 (`0596`), au-dessus de `0595` (`crates/api/README.md`).
CREATE TABLE regle_prelevement (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    -- Règle de suggestion (identifiant commun à ses versions).
    regle_id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    -- Toute règle a une version 1 : la clé étrangère cite l'existence de la règle dans le
    -- dossier, indépendamment de ses versions suivantes.
    regle_version_initiale integer NOT NULL DEFAULT 1 CHECK (regle_version_initiale = 1),
    actif boolean NOT NULL,
    definition text NOT NULL CHECK (octet_length(definition) BETWEEN 2 AND 4096),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, regle_id, version),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, regle_version_initiale)
        REFERENCES regle_releve (cabinet_id, dossier_id, id, version),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id, version_precedente)
        REFERENCES regle_prelevement (cabinet_id, dossier_id, regle_id, version),
    version_precedente integer GENERATED ALWAYS AS (NULLIF(version - 1, 0)) STORED
);

ALTER TABLE regle_prelevement ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_prelevement FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_prelevement_tenant ON regle_prelevement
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
GRANT SELECT, INSERT ON regle_prelevement TO sigma_application;
