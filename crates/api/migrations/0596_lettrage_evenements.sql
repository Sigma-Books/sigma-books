-- Application automatique du lettrage par événements (L3, suite de la PR 9b ; ADR 0034, amendement
-- du 2026-12-08 ; ADR 0022 et 0032 point 7).
--
-- Dépend de `tache` (`0400`, `0450`, `0451`, `0590`) et de `regle_lettrage` (`0530`) : numéro de
-- la sous-plage « alertes de L3 et correctifs » (`0590`–`0599`), supérieur à ceux dont il dépend.
--
-- Nature `lettrage`, sujet `evenement` : le passage de l'application automatique du lettrage sur
-- **un** dossier, planifié par un événement (fin d'import de relevé, validation d'une écriture
-- qui touche un compte lettrable) **dans la transaction de l'événement**, et pris par le
-- travailleur de la file (`api::serveur::routes::lettrage::evenements`) sous le contexte de ce
-- seul dossier, acteur « système ». Elle ne porte que des identifiants : aucun compte, aucun
-- tiers, aucune ligne. Aucun parcours des dossiers (ADR 0022 point 3).
--
-- Une seule tâche **en attente** par dossier : une tâche en cours n'empêche pas d'en planifier une
-- autre (comme l'horodatage, `0400`), sans quoi une validation survenue pendant un passage
-- resterait sans passage.
ALTER TABLE tache DROP CONSTRAINT tache_nature_check;
ALTER TABLE tache ADD CONSTRAINT tache_nature_check
    CHECK (nature IN ('horodatage', 'notification', 'courriel', 'surveillance', 'lettrage'));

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
    OR (nature = 'lettrage' AND dossier_cible IS NOT NULL AND sujet = 'evenement')
);

CREATE UNIQUE INDEX tache_lettrage_unique
    ON tache (cabinet_cible, dossier_cible)
    WHERE nature = 'lettrage' AND etat = 'en_attente';
CREATE INDEX tache_lettrage_echeance
    ON tache (prochaine_tentative)
    WHERE nature = 'lettrage' AND etat <> 'terminee';
