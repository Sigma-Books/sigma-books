-- Droits du rôle applicatif pour la décision humaine d'un doublon (L4, PR 10b ; ADR 0040 point 3).
--
-- `doublon_piece` en lecture seule (la proposition est écrite par `sigma_ia`, `0631` : le rôle
-- applicatif ne la modifie jamais) ; `decision_doublon` en `SELECT, INSERT` (ajout seul, `0634`).
-- Aucun droit nouveau pour `sigma_ia` : l'insertion d'une proposition est déjà idempotente
-- (`ON CONFLICT DO NOTHING` sur la clé de la paire), une paire jugée `distincte` n'est donc pas
-- reproposée, sans que l'IA lise la décision (ADR 0037 non amendé).
GRANT SELECT ON doublon_piece TO sigma_application;
GRANT SELECT, INSERT ON decision_doublon TO sigma_application;
