-- Écriture des paramètres IA du dossier par la route d'administration (L4, PR 17-2 ; ADR 0036
-- point 2, amendement de la PR 17-2 ; plan C14 « activer ou désactiver l'IA d'un dossier »).
--
-- Les migrations `0627`, `0633`, `0643`, `0657`, `0659` et `0695` n'ont donné AUCUN droit d'écriture
-- au rôle applicatif sur leurs colonnes : sans route, action Cedar ni audit, un `UPDATE` direct aurait
-- contourné l'audit chaîné. La route `POST …/parametres-ia` (`ParametrerIaDossier`, administrateur)
-- les apporte : ce fichier ouvre l'`UPDATE` de ces colonnes au seul rôle applicatif.
--
-- 1. `version` : verrou optimiste de la route (un administrateur qui écrit sur une lecture périmée est
--    refusé, 409). Une ligne créée vaut 1 ; une ligne absente vaut 0 pour la route.
-- 2. Droit d'`UPDATE` des colonnes de réglage au rôle applicatif. L'`INSERT` reste limité aux colonnes
--    de `0610` (`0693`) : la route crée la ligne avec l'interrupteur, puis écrit les autres colonnes.
--    `sigma_ia` garde `SELECT` seul (`0612`) : l'IA ne peut ni s'activer ni régler ses propres seuils
--    (règle absolue 6). Aucun `DELETE` : désactiver, c'est `ia_active = false`.
-- Les bornes de chaque paramètre sont les `CHECK` de la table (`0610`, `0627`, `0633`, `0643`,
-- `0657`, `0659`, `0695`) : la route les relit par l'erreur de la base, sans les dupliquer.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN version integer NOT NULL DEFAULT 1 CHECK (version >= 1);

GRANT UPDATE (seuil_immobilisation, exemples_historique_max, montant_comparables_min,
              montant_ecarts_types, montant_fenetre_max, doublon_fenetre_jours,
              rapprochement_fenetre_jours, rapprochement_reference_min,
              engagement_fenetre_jours, engagement_ecart_pourcent, engagement_frais_montants,
              corrections_avant_regle, regle_seuil_suspension, regle_fenetre_suspension,
              regle_echantillon_suspension, version)
    ON parametre_ia_dossier TO sigma_application;
