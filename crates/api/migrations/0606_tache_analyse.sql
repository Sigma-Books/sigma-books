-- Nature `analyse` de la file de tâches (L4, PR 4 ; ADR 0039 point 1, ADR 0022, ADR 0035 point 4).
--
-- Dépend de `tache` (`0400`, `0450`, `0451`, `0590`, `0596`) : numéro de la sous-plage « traitement
-- des pièces » (`0605`–`0609`), supérieur à ceux dont il dépend.
--
-- Une tâche `analyse` est l'**étape 1** du traitement d'une pièce déposée : le superviseur de `api`
-- (`api::superviseur`) lit l'objet, le fait traiter par le bac à sable confiné, interroge
-- l'antivirus, puis écrit le verdict et la transition d'état (`traitement_piece`, `analyse_piece`).
-- Elle ne porte que des **identifiants** : cabinet et dossier cibles, et la pièce (`objet`). Jamais
-- un contenu, un nom de fichier ni un nom de tiers.
--
-- Une seule tâche d'analyse non terminée par pièce : un retraitement attend la fin de la tâche
-- précédente (la reprise après arrêt passe par le bail, ADR 0022 point 4).
ALTER TABLE tache DROP CONSTRAINT tache_nature_check;
ALTER TABLE tache ADD CONSTRAINT tache_nature_check
    CHECK (nature IN ('horodatage', 'notification', 'courriel', 'surveillance', 'lettrage',
                      'analyse'));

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
);

CREATE UNIQUE INDEX tache_analyse_unique
    ON tache (cabinet_cible, dossier_cible, objet)
    WHERE nature = 'analyse' AND etat <> 'terminee';
CREATE INDEX tache_analyse_echeance
    ON tache (prochaine_tentative)
    WHERE nature = 'analyse' AND etat <> 'terminee';
