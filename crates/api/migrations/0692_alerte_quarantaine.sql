-- Alerte à l'administrateur sur une pièce mise en quarantaine (L4, PR 9 ; plan L4 B'5, menaces
-- F4.7 ; ADR 0025, 0035 §K). Nouveau sujet de notification `piece_en_quarantaine`, **de dossier**
-- (`dossier_cible` obligatoire), créé dans la transaction même qui inscrit l'état `quarantaine`
-- (`superviseur`) : l'alerte existe si et seulement si l'état est écrit. Destinataires : les
-- administrateurs actifs du cabinet (la libération de la quarantaine leur est réservée, spec §20).
-- Texte constant, identifiant du dossier seulement : ni nom de fichier, ni pièce, ni verdict.
--
-- Au plus une alerte non terminée par dossier : dix fichiers infectés déposés d'affilée donnent une
-- alerte tant que la précédente n'est pas traitée par le travailleur d'envoi, jamais dix courriels
-- (le plafond d'envoi par cabinet et par sujet borne le reste).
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
        'piece_en_quarantaine'))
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
ALTER TABLE tache ADD CONSTRAINT tache_quarantaine_avec_dossier
    CHECK (sujet <> 'piece_en_quarantaine' OR dossier_cible IS NOT NULL);
CREATE UNIQUE INDEX tache_quarantaine_unique
    ON tache (cabinet_cible, dossier_cible, sujet)
    WHERE nature = 'notification' AND etat <> 'terminee' AND sujet = 'piece_en_quarantaine';
