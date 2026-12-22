-- Réglages du rapprochement d'un avis de virement avec une ligne de relevé (L4, PR 12b-1 ; ADR 0040
-- point 1, couche 3). **Choix Sigma** : la spec §9.3 ne chiffre aucun de ces seuils (le « ± 30 jours »
-- du §9.4 vaut pour le rapprochement mouvement ↔ engagement, pas pour avis ↔ ligne de relevé).
--
-- `rapprochement_fenetre_jours` : écart maximal, en jours, entre la date de l'avis et celle de la ligne.
-- `NULL` (défaut) : 30 jours, par prudence (même ordre de grandeur que le §9.4 ; choix Sigma).
-- `rapprochement_reference_min` : longueur minimale, en caractères **après normalisation**, de la
-- référence d'un avis pour qu'elle serve de preuve (force `avis_reference`) ; `NULL` : 6 (choix Sigma ;
-- une référence plus courte se retrouve par hasard dans un libellé).
-- Comme les réglages de `0627` et `0633` : **aucun droit d'écriture** pour le rôle applicatif avant la
-- route des paramètres IA (PR 17) ; d'ici là, un réglage se pose en base par l'exploitant.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN rapprochement_fenetre_jours integer
        CHECK (rapprochement_fenetre_jours BETWEEN 1 AND 366),
    ADD COLUMN rapprochement_reference_min integer
        CHECK (rapprochement_reference_min BETWEEN 1 AND 64);
