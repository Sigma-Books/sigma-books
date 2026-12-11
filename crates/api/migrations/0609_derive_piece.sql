-- Dérivés d'une pièce : pages rasterisées par le bac à sable (L4, PR 4b ; ADR 0035 point 6, ADR 0039).
--
-- Dépend de `piece` (`0300`) et de `tache` (`0606`). Numéro de la sous-plage « traitement des
-- pièces » (`0605`–`0609`).
--
-- Un dérivé **n'est pas une pièce** : c'est une image PNG fabriquée par Sigma (le worker ne rend
-- que du PNG reconstruit), régénérable, stockée sous `<cabinet>/<dossier>/derive/<UUID v4>` dans un
-- compartiment **sans verrou** et **purgée** après un délai d'instance. Elle n'est écrite qu'après
-- un verdict d'antivirus `sain`. La table ne garde que ce qu'il faut pour la relire et la purger :
-- clé, empreinte, taille, dimensions ; jamais un nom de fichier ni un contenu.
--
-- Ajout seul, **sauf** `purgee_le` : seule colonne modifiable (une fois, de NULL à un instant),
-- comme l'écart d'une pièce (`0300`). Le déclencheur rend toutes les autres colonnes immuables et la
-- purge définitive. Aucun DELETE : la ligne reste la preuve que le dérivé a existé.
CREATE TABLE derive_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    page integer NOT NULL CHECK (page >= 1),
    cle_objet text NOT NULL CHECK (cle_objet ~ '^[0-9a-f-]{36}/[0-9a-f-]{36}/derive/[0-9a-f-]{36}$'),
    taille integer NOT NULL CHECK (taille > 0),
    empreinte bytea NOT NULL CHECK (length(empreinte) = 32),
    largeur integer NOT NULL CHECK (largeur >= 1),
    hauteur integer NOT NULL CHECK (hauteur >= 1),
    cree_le timestamptz NOT NULL,
    purgee_le timestamptz,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative, page),
    UNIQUE (cle_objet),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    CHECK (purgee_le IS NULL OR purgee_le >= cree_le)
);

ALTER TABLE derive_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE derive_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY derive_piece_tenant ON derive_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
GRANT SELECT, INSERT ON derive_piece TO sigma_application;
GRANT UPDATE (purgee_le) ON derive_piece TO sigma_application;

CREATE FUNCTION derive_piece_purge_definitive() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.purgee_le IS NOT NULL THEN
        RAISE EXCEPTION 'dérivé déjà purgé' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.cabinet_id, NEW.dossier_id, NEW.piece_id, NEW.tentative, NEW.page, NEW.cle_objet,
        NEW.taille, NEW.empreinte, NEW.largeur, NEW.hauteur, NEW.cree_le)
       IS DISTINCT FROM
       (OLD.cabinet_id, OLD.dossier_id, OLD.piece_id, OLD.tentative, OLD.page, OLD.cle_objet,
        OLD.taille, OLD.empreinte, OLD.largeur, OLD.hauteur, OLD.cree_le) THEN
        RAISE EXCEPTION 'dérivé immuable' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION derive_piece_purge_definitive() FROM PUBLIC;
CREATE TRIGGER derive_piece_purge_definitive
    BEFORE UPDATE ON derive_piece
    FOR EACH ROW EXECUTE FUNCTION derive_piece_purge_definitive();

-- Tâche `purge` (sujet `derives`) : une **en attente** par pièce, due à la fin du délai de
-- conservation des dérivés ; elle supprime les objets puis marque `purgee_le`. Ne porte que des
-- identifiants. L'unicité ne vise que l'état `en_attente` : une nouvelle analyse de la pièce
-- (retraitement) pendant qu'une purge est **en cours** planifie sa propre purge, sans quoi ses
-- dérivés, écrits après la lecture de la purge en cours, n'auraient aucune purge. Une purge en
-- cours qui se reporte alors qu'une autre attend se fusionne dans celle-ci (`reporter`).
ALTER TABLE tache DROP CONSTRAINT tache_nature_check;
ALTER TABLE tache ADD CONSTRAINT tache_nature_check
    CHECK (nature IN ('horodatage', 'notification', 'courriel', 'surveillance', 'lettrage',
                      'analyse', 'purge'));

ALTER TABLE tache DROP CONSTRAINT tache_check;
ALTER TABLE tache ADD CONSTRAINT tache_check CHECK (
    (nature = 'horodatage' AND dossier_cible IS NOT NULL
        AND sujet IN ('quotidien', 'verrouillage', 'cloture'))
    OR (nature = 'notification' AND sujet IN (
        'export_audit_cabinet', 'export_audit_dossier', 'export_integrite',
        'retard_horodatage', 'temoin',
        'reinitialisation_demandee', 'reinitialisation_annulee', 'reinitialisation_aboutie',
        'droits_modifies', 'separation_desactivee', 'connexion_secours',
        'code_recuperation_utilise', 'coordonnees_bancaires_tiers',
        'echeance_en_retard', 'etat_rapprochement_absent', 'tresorerie_solde_crediteur',
        'caisse_plafond_depasse', 'virement_interne_non_solde', 'releve_soldes_ambigus',
        'releve_lignes_en_attente', 'pointage_fige_rompu'))
    OR (nature = 'courriel' AND dossier_cible IS NULL AND objet IS NOT NULL
        AND sujet IN ('invitation', 'reinitialisation'))
    OR (nature = 'surveillance' AND dossier_cible IS NOT NULL AND sujet = 'dossier')
    OR (nature = 'lettrage' AND dossier_cible IS NOT NULL AND sujet IN ('evenement', 'reprise')
        AND (sujet = 'reprise' OR curseur_compte IS NULL)
        AND (curseur_apres IS NULL OR curseur_compte IS NOT NULL))
    OR (nature = 'analyse' AND dossier_cible IS NOT NULL AND objet IS NOT NULL
        AND sujet = 'piece')
    OR (nature = 'purge' AND dossier_cible IS NOT NULL AND objet IS NOT NULL
        AND sujet = 'derives')
);

CREATE UNIQUE INDEX tache_purge_unique
    ON tache (cabinet_cible, dossier_cible, objet)
    WHERE nature = 'purge' AND etat = 'en_attente';
CREATE INDEX tache_purge_echeance
    ON tache (prochaine_tentative)
    WHERE nature = 'purge' AND etat <> 'terminee';
