-- Revue humaine d'un relevé lu sur un PDF ou une image (L4, PR 12a-2 ; ADR 0034 points 5 et 7,
-- ADR 0037 point 2 ; plan L4 « Modèle de données » : `releve_extrait` est de régime C, modifiable
-- **avant l'import**).
--
-- Ce que la revue modifie, et seulement cela : les valeurs lues (soldes, période, devise, textes
-- de l'en-tête ; date, valeur, libellé, montant signé, solde des lignes), le contrôle du solde et son
-- écart **recalculés par le code** à chaque correction, et l'auteur et l'instant de la dernière
-- revue. Le rôle applicatif reçoit `SELECT` et l'`UPDATE` de ces colonnes **seulement** : ni `INSERT`
-- (l'IA seule écrit ces lignes), ni `DELETE`, ni droit sur la clé (pièce, tentative, rang) ni sur
-- `cree_le`, `type_document`, `nombre_lignes`. L'extraction d'origine (`extraction.donnees`,
-- ajout seul, illisible du rôle applicatif) garde ce que le modèle a lu : la revue ne l'efface pas.
--
-- **Gel à l'import** : dès qu'un import de L3 cite le relevé (`0654`), toute modification est
-- refusée par un déclencheur, quel que soit le rôle (fonction ordinaire, sans `SECURITY DEFINER`).
ALTER TABLE releve_extrait
    ADD COLUMN revu_par uuid REFERENCES utilisateur (id),
    ADD COLUMN revu_le timestamptz,
    ADD CONSTRAINT releve_extrait_revu CHECK ((revu_par IS NULL) = (revu_le IS NULL));

GRANT SELECT ON releve_extrait, releve_extrait_ligne TO sigma_application;
GRANT UPDATE (etablissement, numero_compte, periode_debut, periode_fin, solde_initial,
              solde_final, devise, controle_solde, ecart_solde, revu_par, revu_le)
    ON releve_extrait TO sigma_application;
GRANT UPDATE (date, date_valeur, libelle, montant, solde, alertes)
    ON releve_extrait_ligne TO sigma_application;
