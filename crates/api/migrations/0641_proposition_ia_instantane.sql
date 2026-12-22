-- Instantané de l'imputation proposée (L4, PR 11a ; ADR 0041 point 2 : « se déduit par comparaison de
-- l'instantané `proposition_ia` (codes proposés) et de l'écriture validée »).
--
-- Le brouillon proposé est **supprimé** à la validation (`validation::supprimer_brouillon`) : sans
-- instantané, la différence entre ce que l'IA a proposé et ce que le cabinet a validé ne se
-- retrouverait plus. Trois colonnes de **codes et de numéros de comptes** (jamais un texte, F2.11),
-- écrites par le pipeline avec la proposition (`sigma_ia` a déjà l'INSERT de la table) :
--   `journal_code`          code du journal proposé ;
--   `comptes_imputation`    numéros des comptes d'imputation (hors TVA et hors tiers), triés, sans doublon ;
--   `comptes_tva`           numéros des comptes de TVA des lignes proposées, triés, sans doublon (vide : aucune).
-- `NULL` pour une proposition faite avant cette migration : elle n'est jamais observée.
ALTER TABLE proposition_ia
    ADD COLUMN journal_code text CHECK (journal_code ~ '^[A-Z0-9]{1,8}$'),
    ADD COLUMN comptes_imputation text[] CHECK (
        cardinality(comptes_imputation) BETWEEN 1 AND 200
        AND array_position(comptes_imputation, NULL) IS NULL
        AND array_to_string(comptes_imputation, ',')
            ~ '^[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*(,[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*)*$'),
    ADD COLUMN comptes_tva text[] CHECK (
        cardinality(comptes_tva) <= 200
        AND array_position(comptes_tva, NULL) IS NULL
        AND (cardinality(comptes_tva) = 0
             OR array_to_string(comptes_tva, ',')
                ~ '^[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*(,[1-9][0-9]{1,3}(-[A-Z0-9]{1,12})*)*$')),
    ADD CONSTRAINT proposition_ia_instantane_ensemble CHECK (
        (journal_code IS NULL) = (comptes_imputation IS NULL)
        AND (journal_code IS NULL) = (comptes_tva IS NULL));

-- Lecture par le rôle applicatif (l'acteur « système » qui observe les corrections, `0642`) : la
-- table n'avait aucun droit pour lui. Lecture seule ; l'écriture reste à `sigma_ia`.
GRANT SELECT ON proposition_ia TO sigma_application;
