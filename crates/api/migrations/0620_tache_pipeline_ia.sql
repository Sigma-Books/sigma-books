-- Natures `classification`, `extraction` et `proposition` de la file de tâches (L4, PR 8 ;
-- ADR 0039 point 1, ADR 0022).
--
-- Dépend de `tache` (`0400`… `0609`) : numéro de la sous-plage « extraction et propositions »
-- (`0620`–`0629`), supérieur à ceux dont il dépend.
--
-- Une tâche d'étape est une étape du traitement d'une pièce déjà analysée (`0606`) : elle ne porte
-- que des **identifiants** (cabinet et dossier cibles, pièce dans `objet`), jamais un contenu, un
-- nom de fichier ni un nom de tiers. L'étape suivante est planifiée quand la précédente a écrit sa
-- transition d'état (`traitement_piece`) ; une tâche reprise après un arrêt relit l'état et ne
-- refait pas ce qui est déjà inscrit (reprise idempotente).
--
-- Une seule tâche non terminée par pièce et par nature : un retraitement attend la fin de la
-- tâche précédente.
ALTER TABLE tache DROP CONSTRAINT tache_nature_check;
ALTER TABLE tache ADD CONSTRAINT tache_nature_check
    CHECK (nature IN ('horodatage', 'notification', 'courriel', 'surveillance', 'lettrage',
                      'analyse', 'purge', 'classification', 'extraction', 'proposition'));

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
    OR (nature IN ('classification', 'extraction', 'proposition')
        AND dossier_cible IS NOT NULL AND objet IS NOT NULL AND sujet = 'piece')
);

CREATE UNIQUE INDEX tache_etape_ia_unique
    ON tache (nature, cabinet_cible, dossier_cible, objet)
    WHERE nature IN ('classification', 'extraction', 'proposition') AND etat <> 'terminee';
CREATE INDEX tache_etape_ia_echeance
    ON tache (nature, prochaine_tentative)
    WHERE nature IN ('classification', 'extraction', 'proposition') AND etat <> 'terminee';
