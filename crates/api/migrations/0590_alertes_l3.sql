-- Alertes de L3 (L3-25, PR 15 de `docs/lots/L3.md` ; ADR 0022, 0025 et son amendement du
-- 2026-11-30, 0033, 0034 ; décisions B3 et D2).
--
-- Dépend de `tache` (`0400`, `0450`, `0451`, `0504`), de `releve_import` (`0571`) : numéro de la
-- sous-plage « alertes de L3 » (`0590`–`0599`), supérieur à ceux dont il dépend.
--
-- 1. Nature `surveillance` : passage périodique d'**un dossier** par le travailleur de la file
--    (`api::alertes`), qui y constate les situations à signaler et se replanifie tant que le
--    dossier a quelque chose à surveiller. Une seule tâche non terminée par dossier. Elle est
--    planifiée par les événements (validation, par la tâche d'horodatage qu'elle crée ; création
--    d'un compte de trésorerie), jamais par un parcours des dossiers (ADR 0022 point 3).
-- 2. Huit sujets de notification **de dossier** (`dossier_cible` obligatoire), au plus une alerte
--    non terminée par dossier et par sujet (dédoublonnage, index unique ci-dessous) :
--    `echeance_en_retard`, `etat_rapprochement_absent` (B3), `tresorerie_solde_crediteur` et
--    `caisse_plafond_depasse` (D2), `virement_interne_non_solde` (spec §9.3), `releve_soldes_ambigus`,
--    `releve_lignes_en_attente`, `pointage_fige_rompu` (ADR 0034 point 9).
-- Aucun montant, aucun nom, aucune donnée du dossier : des identifiants et des codes stables.
ALTER TABLE tache DROP CONSTRAINT tache_nature_check;
ALTER TABLE tache ADD CONSTRAINT tache_nature_check
    CHECK (nature IN ('horodatage', 'notification', 'courriel', 'surveillance'));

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
);
ALTER TABLE tache ADD CONSTRAINT tache_alertes_l3_avec_dossier CHECK (
    sujet NOT IN ('echeance_en_retard', 'etat_rapprochement_absent', 'tresorerie_solde_crediteur',
                  'caisse_plafond_depasse', 'virement_interne_non_solde', 'releve_soldes_ambigus',
                  'releve_lignes_en_attente', 'pointage_fige_rompu')
    OR dossier_cible IS NOT NULL
);

-- Une surveillance non terminée par dossier ; reprise des surveillances à échéance.
CREATE UNIQUE INDEX tache_surveillance_unique
    ON tache (cabinet_cible, dossier_cible)
    WHERE nature = 'surveillance' AND etat <> 'terminee';
CREATE INDEX tache_surveillance_echeance
    ON tache (prochaine_tentative)
    WHERE nature = 'surveillance' AND etat <> 'terminee';
-- Dédoublonnage : une alerte de L3 non terminée par dossier et par sujet. 10 000 lignes en
-- retard donnent **une** alerte, jamais une par ligne.
CREATE UNIQUE INDEX tache_alerte_l3_unique
    ON tache (cabinet_cible, dossier_cible, sujet)
    WHERE nature = 'notification' AND etat <> 'terminee'
      AND sujet IN ('echeance_en_retard', 'etat_rapprochement_absent',
                    'tresorerie_solde_crediteur', 'caisse_plafond_depasse',
                    'virement_interne_non_solde', 'releve_soldes_ambigus',
                    'releve_lignes_en_attente', 'pointage_fige_rompu');

-- Relevé importé dont le sens du fichier est indéterminable (ADR 0034, précision du 2026-11-29 du
-- point 7, avertissement `releve_soldes_ambigus`) : jusqu'ici tracé à l'audit seulement, il est
-- conservé avec l'import pour l'alerte. Faux pour les imports antérieurs (inconnu). La table
-- reste en ajout seul : la colonne est écrite à l'insertion, jamais modifiée (aucun `UPDATE`
-- accordé).
ALTER TABLE releve_import ADD COLUMN soldes_ambigus boolean NOT NULL DEFAULT false;
-- Des soldes retenus (déclarés ou lus) lèvent l'ambiguïté.
ALTER TABLE releve_import ADD CONSTRAINT releve_import_soldes_ambigus
    CHECK (NOT soldes_ambigus OR source_soldes IS NULL);
