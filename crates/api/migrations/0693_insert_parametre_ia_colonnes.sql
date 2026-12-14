-- Droit d'insertion de `parametre_ia_dossier` restreint aux colonnes de `0610` (L4, suivi de la PR 9).
--
-- `0610` donnait `INSERT` sur toute la table au rôle applicatif : les colonnes d'imputation de
-- `0627` (`seuil_immobilisation`, `exemples_historique_max`, `montant_*`) seraient alors posables
-- à la création de la ligne, alors qu'aucune route, action Cedar ni audit ne les gouverne avant la
-- PR 17 (interface des paramètres IA). Seules les colonnes que la route des paramètres IA écrit
-- aujourd'hui (`appel_ia.rs::ecrire_parametre`) restent insérables ; `UPDATE` était déjà limité
-- aux colonnes de `0610` et `sigma_ia` n'a que `SELECT`.
REVOKE INSERT ON parametre_ia_dossier FROM sigma_application;
GRANT INSERT (cabinet_id, dossier_id, ia_active, fournisseurs, regions, etapes, classes,
              modifie_par, modifie_le)
    ON parametre_ia_dossier TO sigma_application;
