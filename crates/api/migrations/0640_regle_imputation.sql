-- Règles d'imputation du dossier, saisies ou apprises (L4, PR 11a ; ADR 0041 points 1 et 3 ;
-- spec §8.5 « règle validée du dossier » et §8.8 « règles apprises »).
--
-- Deux tables, comme l'ADR 0041 point 1 :
--   `regle_imputation`          identité et **état** de la règle (modifiable, journalisé à l'audit) ;
--   `regle_imputation_version`  critère et effet, **en ajout seul** : une version publiée ne change
--                               jamais (comme `regle_releve`, `0572`, et les profils, `0561`).
--
-- Moteurs lus le 2026-12-21. Convergence : les règles sont des **données ordonnées** et **la première
-- qui correspond l'emporte** (Tryton `account_statement_rule/account.py:46-57`, `break` ligne 57 ;
-- Odoo `account/models/account_reconcile_model.py:98`, `_order = 'sequence, id'`) ; OCA garde une
-- configuration d'import par tiers (compte, taxes, journal) qui joue le rôle d'une règle saisie
-- (`edi/account_invoice_import/models/res_partner.py:15-47`). Aucun moteur n'apprend de corrections :
-- le cycle `proposee` → `active` → `suspendue` est un **choix Sigma** (spec §8.8).
--
-- **Règle absolue 6 en base.** Une règle `apprise` naît toujours `proposee` ; elle ne devient
-- `active` que par une transition d'état faite par un humain (PR 11b, `ActiverRegleApprise`), et
-- seulement si elle porte la liste de ses corrections d'origine (`0642`). Une règle `saisie` (un
-- administrateur ou un valideur l'écrit : acte humain) naît `active`. Les déclencheurs ci-dessous
-- l'imposent quel que soit le rôle ; `sigma_ia` n'a aucun droit sur ces tables (ADR 0041, amendement
-- du 2026-12-21).
--
-- Critère : un **tiers**, ou un **mot-clé** du libellé (comparaison simple, ou expression linéaire
-- de taille bornée, même moteur et mêmes bornes que les règles de relevé, ADR 0034 point 8) ; jamais
-- de code évalué (Tryton `simple_eval`, Odoo `re.compile` sans borne : non repris).
-- Effet : un compte du plan du dossier (clé étrangère composite : le dossier y figure), un journal
-- facultatif et la ventilation de TVA facultative (numéros de comptes de TVA du dossier, contrôlés
-- par l'API contre le plan et les rôles du paquet du pays ; aucun numéro n'est écrit par le code).
CREATE TABLE regle_imputation (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    origine text NOT NULL CHECK (origine IN ('saisie', 'apprise')),
    etat text NOT NULL CHECK (etat IN ('proposee', 'active', 'suspendue', 'rejetee', 'archivee')),
    -- Ordre d'application (le plus petit d'abord ; à rang égal, l'identifiant).
    rang integer NOT NULL CHECK (rang BETWEEN 1 AND 100000),
    -- Auteur humain d'une règle saisie ; absent d'une règle apprise (acteur « système »).
    cree_par uuid REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    modifie_par uuid REFERENCES utilisateur (id),
    modifie_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    CHECK ((origine = 'saisie') = (cree_par IS NOT NULL)),
    -- Une règle saisie n'est jamais « proposée » ni « rejetée » : elle est écrite par un humain.
    CHECK (origine = 'apprise' OR etat IN ('active', 'suspendue', 'archivee'))
);
CREATE INDEX regle_imputation_ordre ON regle_imputation (cabinet_id, dossier_id, rang, id);

CREATE TABLE regle_imputation_version (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    regle_id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    tiers_id uuid,
    mot_cle text CHECK (
        length(mot_cle) BETWEEN 1 AND 200 AND mot_cle !~ '[[:cntrl:]]'
    ),
    mode_mot_cle text CHECK (mode_mot_cle IN ('contient', 'expression')),
    compte_numero text NOT NULL,
    journal_code text,
    tva_comptes text[] CHECK (
        cardinality(tva_comptes) BETWEEN 1 AND 8
        AND array_position(tva_comptes, NULL) IS NULL
        AND array_to_string(tva_comptes, ',')
            ~ '^[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*(,[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*)*$'
    ),
    cree_par uuid REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, regle_id, version),
    FOREIGN KEY (cabinet_id, dossier_id, regle_id)
        REFERENCES regle_imputation (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_numero)
        REFERENCES compte (cabinet_id, dossier_id, numero),
    FOREIGN KEY (cabinet_id, dossier_id, journal_code)
        REFERENCES journal (cabinet_id, dossier_id, code),
    CHECK (tiers_id IS NOT NULL OR mot_cle IS NOT NULL),
    CHECK ((mot_cle IS NULL) = (mode_mot_cle IS NULL))
);

-- Naissance et transitions d'état. Fonctions ordinaires : droits de l'appelant, sous RLS, sans
-- SECURITY DEFINER ; EXECUTE retiré à PUBLIC (le déclencheur s'exécute avec les droits de
-- l'instruction qui l'a tiré, qui n'ont pas besoin de ce droit).
CREATE FUNCTION regle_imputation_naissance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.origine = 'saisie' AND NEW.etat <> 'active' THEN
        RAISE EXCEPTION 'une règle saisie naît active' USING ERRCODE = '23514';
    END IF;
    IF NEW.origine = 'apprise' AND NEW.etat <> 'proposee' THEN
        RAISE EXCEPTION 'une règle apprise naît proposée' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
REVOKE EXECUTE ON FUNCTION regle_imputation_naissance() FROM PUBLIC;
CREATE TRIGGER regle_imputation_naissance BEFORE INSERT ON regle_imputation
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_naissance();

CREATE FUNCTION regle_imputation_transition() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.cabinet_id <> OLD.cabinet_id OR NEW.dossier_id <> OLD.dossier_id
       OR NEW.id <> OLD.id OR NEW.origine <> OLD.origine
       OR NEW.cree_par IS DISTINCT FROM OLD.cree_par OR NEW.cree_le <> OLD.cree_le THEN
        RAISE EXCEPTION 'identité et origine d''une règle immuables' USING ERRCODE = '23514';
    END IF;
    IF NEW.etat <> OLD.etat AND NOT (
        (OLD.etat = 'proposee' AND NEW.etat IN ('active', 'rejetee'))
        OR (OLD.etat = 'active' AND NEW.etat IN ('suspendue', 'archivee'))
        OR (OLD.etat = 'suspendue' AND NEW.etat IN ('active', 'archivee'))
    ) THEN
        RAISE EXCEPTION 'transition d''état de règle refusée' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
REVOKE EXECUTE ON FUNCTION regle_imputation_transition() FROM PUBLIC;
CREATE TRIGGER regle_imputation_transition BEFORE UPDATE ON regle_imputation
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_transition();

ALTER TABLE regle_imputation ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_imputation FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_imputation_tenant ON regle_imputation
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
ALTER TABLE regle_imputation_version ENABLE ROW LEVEL SECURITY;
ALTER TABLE regle_imputation_version FORCE ROW LEVEL SECURITY;
CREATE POLICY regle_imputation_version_tenant ON regle_imputation_version
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Droits minimaux : le rôle applicatif crée (INSERT) et ne change que l'état (colonnes nommées) ;
-- jamais DELETE. Les versions sont en ajout seul. Aucun droit pour `sigma_ia` (PR 11b y ajoutera
-- la lecture des règles actives, pour les appliquer sans appel au modèle).
GRANT SELECT, INSERT ON regle_imputation TO sigma_application;
GRANT UPDATE (etat, modifie_par, modifie_le) ON regle_imputation TO sigma_application;
GRANT SELECT, INSERT ON regle_imputation_version TO sigma_application;
