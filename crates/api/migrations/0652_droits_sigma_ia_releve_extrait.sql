-- Droits de `sigma_ia` pour les relevés lus (L4, PR 12a ; ADR 0037 point 2, qui liste déjà
-- `releve_extrait` parmi les tables écrites par l'IA ; amendement de la PR 12a pour la table des
-- lignes).
--
-- `INSERT` seul (donnée dérivée, jamais modifiée), `SELECT` parce que la reprise relit l'état. Aucun
-- droit sur `ligne_releve`, `releve_import`, `depot_releve` ni `compteur_pointage` : l'import est un
-- acte humain (règle absolue 6). Liste exacte : `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON releve_extrait TO sigma_ia;
GRANT SELECT, INSERT ON releve_extrait_ligne TO sigma_ia;
