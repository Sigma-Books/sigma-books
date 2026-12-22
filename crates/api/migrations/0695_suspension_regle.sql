-- Suspension automatique d'une règle et alerte à l'administrateur (L4, PR 11b ; ADR 0041 point 4 ;
-- spec §8.8 « suspendue automatiquement si elle est corrigée dans plus de 20 % des applications sur les
-- 30 derniers jours » ; plan L4 C5).
--
-- 1. Trois paramètres du dossier ; `NULL` = valeur du paquet (`parametres-ia.toml` :
--    `seuil_suspension_regle` 20, `fenetre_suspension_regle` 30, `echantillon_minimal_suspension` 5).
--    Aucun droit d'écriture du rôle applicatif tant que la PR 17 n'a pas sa route (comme `0627`, `0643`).
-- 2. Sujet de notification `regle_suspendue` : une alerte par dossier (index unique tant qu'elle n'est
--    pas terminée), aux administrateurs actifs du cabinet, texte constant sans donnée de la règle
--    (comme `piece_en_quarantaine`, `0692`).
ALTER TABLE parametre_ia_dossier
    ADD COLUMN regle_seuil_suspension integer CHECK (regle_seuil_suspension BETWEEN 1 AND 99),
    ADD COLUMN regle_fenetre_suspension integer CHECK (regle_fenetre_suspension BETWEEN 1 AND 365),
    ADD COLUMN regle_echantillon_suspension integer
        CHECK (regle_echantillon_suspension BETWEEN 1 AND 10000);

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
        'releve_lignes_en_attente', 'pointage_fige_rompu',
        'piece_en_quarantaine', 'regle_suspendue'))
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
    OR (nature IN ('classification', 'extraction', 'proposition')
        AND dossier_cible IS NOT NULL AND objet IS NOT NULL AND sujet = 'piece')
);
ALTER TABLE tache ADD CONSTRAINT tache_regle_suspendue_avec_dossier
    CHECK (sujet <> 'regle_suspendue' OR dossier_cible IS NOT NULL);
CREATE UNIQUE INDEX tache_regle_suspendue_unique
    ON tache (cabinet_cible, dossier_cible, sujet)
    WHERE nature = 'notification' AND etat <> 'terminee' AND sujet = 'regle_suspendue';
