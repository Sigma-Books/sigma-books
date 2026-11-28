-- Relevés importés et leurs lignes brutes (L3-22, PR 12b de `docs/lots/L3.md` ; ADR 0034 points 5
-- et 7 ; spec §9.3).
--
-- L'import **n'écrit aucune écriture** : il inscrit des lignes brutes, immuables, séparées de la
-- comptabilité (modèle `account.statement.origin` de Tryton, `account_statement/statement.py`,
-- et `raw_data` d'OCA, `account_statement_import_base/models/account_bank_statement_line.py:13-
-- 14`). Une ligne ne devient une écriture que par une proposition de brouillon validée par un
-- humain (règle absolue 6). Montants en décimal exact (`NUMERIC`) ; signe : positif = entrée
-- d'argent (ADR 0034 point 5).
--
-- Doublons (ADR 0034 point 7, couche 2) : empreinte de ligne `releve-ligne-v1` de `formats` et
-- **rang d'occurrence**, clé `UNIQUE (compte de trésorerie, empreinte, rang)` par compte du
-- dossier (jamais entre dossiers ni cabinets : F3.5 ; l'unicité globale d'OCA,
-- `account_bank_statement_line.py:16-19`, n'est pas reprise). Une ligne confirmée distincte
-- prend le rang suivant, `confirmee = true` (confirmation journalisée par l'API).

-- Un import cite un dépôt **du même compte de trésorerie** : clé candidate du dépôt (table de la
-- PR 12a, inchangée par ailleurs).
ALTER TABLE depot_releve
    ADD CONSTRAINT depot_releve_compte UNIQUE (cabinet_id, dossier_id, id, compte_tresorerie_id);

CREATE TABLE releve_import (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    depot_id uuid NOT NULL,
    profil_id uuid NOT NULL,
    profil_version integer NOT NULL,
    -- SHA-256 du fichier (celle de la pièce du dépôt), couche 1 des doublons.
    empreinte_fichier bytea NOT NULL CHECK (octet_length(empreinte_fichier) = 32),
    -- Rang de l'import dans le compte (compteur `compteur_pointage.imports`).
    rang bigint NOT NULL CHECK (rang >= 1),
    -- Soldes du relevé : déclarés par l'utilisateur ou lus dans la colonne de solde ; absents
    -- s'ils ne sont pas connus (aucun contrôle alors, ADR 0034 point 7).
    solde_debut numeric,
    solde_fin numeric,
    source_soldes text CHECK (source_soldes IN ('declares', 'lus')),
    premiere_date date,
    derniere_date date,
    lignes_lues integer NOT NULL CHECK (lignes_lues >= 0),
    lignes_importees integer NOT NULL CHECK (lignes_importees >= 0),
    lignes_ignorees integer NOT NULL CHECK (lignes_ignorees >= 0),
    lignes_confirmees integer NOT NULL CHECK (lignes_confirmees >= 0),
    importe_par uuid NOT NULL REFERENCES utilisateur (id),
    importe_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, id, compte_tresorerie_id),
    UNIQUE (cabinet_id, dossier_id, compte_tresorerie_id, rang),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, depot_id, compte_tresorerie_id)
        REFERENCES depot_releve (cabinet_id, dossier_id, id, compte_tresorerie_id),
    FOREIGN KEY (cabinet_id, dossier_id, profil_id, profil_version)
        REFERENCES profil_releve (cabinet_id, dossier_id, id, version),
    -- Soldes : tous deux connus ou tous deux absents, avec leur source.
    CHECK ((solde_debut IS NULL) = (solde_fin IS NULL)
           AND (solde_debut IS NULL) = (source_soldes IS NULL)),
    CHECK (lignes_importees + lignes_ignorees = lignes_lues),
    CHECK (lignes_confirmees <= lignes_ignorees),
    CHECK (lignes_importees + lignes_confirmees >= 1)
);
-- Couche 1 : imports du compte (dans le dossier) qui ont lu le même fichier.
CREATE INDEX releve_import_empreinte
    ON releve_import (cabinet_id, dossier_id, compte_tresorerie_id, empreinte_fichier);
CREATE INDEX releve_import_depot ON releve_import (cabinet_id, dossier_id, depot_id);

ALTER TABLE releve_import ENABLE ROW LEVEL SECURITY;
ALTER TABLE releve_import FORCE ROW LEVEL SECURITY;
CREATE POLICY releve_import_tenant ON releve_import
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `releves.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON releve_import TO sigma_application;

CREATE TABLE ligne_releve (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    import_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    -- Ligne physique du fichier (à partir de 1).
    ligne integer NOT NULL CHECK (ligne >= 1),
    date date NOT NULL,
    date_valeur date,
    -- Textes tels que dans le fichier (jamais interprétés ; bornés par les limites de `formats` :
    -- 1 000 caractères par cellule, 64 Kio par ligne).
    libelle text NOT NULL CHECK (length(libelle) <= 1000),
    reference text CHECK (length(reference) <= 1000),
    montant numeric NOT NULL,
    solde numeric,
    devise text CHECK (length(devise) <= 1000),
    identifiant_transaction text CHECK (length(identifiant_transaction) <= 1000),
    brut text NOT NULL CHECK (octet_length(brut) <= 262144),
    -- Alertes de `formats` (`champ:code`, séparées par des virgules) : un texte du fichier n'est
    -- jamais rendu sans elles (F7.6, F11.8).
    alertes text NOT NULL DEFAULT ''
        CHECK (alertes ~ '^([a-z_]+:[a-z_]+(,[a-z_]+:[a-z_]+)*)?$'),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    rang integer NOT NULL CHECK (rang >= 1),
    confirmee boolean NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, compte_tresorerie_id, empreinte, rang),
    UNIQUE (cabinet_id, dossier_id, import_id, ligne),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, import_id, compte_tresorerie_id)
        REFERENCES releve_import (cabinet_id, dossier_id, id, compte_tresorerie_id),
    -- Une ligne confirmée distincte suit au moins une ligne identique (rang suivant).
    CHECK (NOT confirmee OR rang >= 2)
);
-- Lignes d'un import, dans l'ordre du fichier (pagination par la ligne physique).
CREATE INDEX ligne_releve_import ON ligne_releve (cabinet_id, dossier_id, import_id, ligne);

ALTER TABLE ligne_releve ENABLE ROW LEVEL SECURITY;
ALTER TABLE ligne_releve FORCE ROW LEVEL SECURITY;
CREATE POLICY ligne_releve_tenant ON ligne_releve
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `releves.toml`) : ni UPDATE ni DELETE.
GRANT SELECT, INSERT ON ligne_releve TO sigma_application;
