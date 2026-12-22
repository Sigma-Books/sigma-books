-- Fenêtre de dates du rapprochement d'un avis de virement avec une ligne de relevé (L4, PR 12b-1 ;
-- spec §9.4 « date ± 30 jours » ; ADR 0040 point 1, couche 3).
--
-- `rapprochement_fenetre_jours` : écart maximal, en jours, entre la date de l'avis et celle de la
-- ligne de relevé. `NULL` (défaut) : **30 jours**, la valeur du texte de la spec §9.4 (le même
-- critère « date ± 30 jours » sert l'appariement du mouvement et de l'engagement) ; la valeur est
-- donc commune à tous les pays et se règle **par dossier**. Comme les réglages de `0627` et `0633` :
-- aucun droit d'écriture pour le rôle applicatif avant la route des paramètres IA (PR 17).
ALTER TABLE parametre_ia_dossier
    ADD COLUMN rapprochement_fenetre_jours integer
        CHECK (rapprochement_fenetre_jours BETWEEN 1 AND 366);
