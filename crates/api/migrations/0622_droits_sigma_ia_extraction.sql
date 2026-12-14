-- Droits de `sigma_ia` pour l'extraction (L4, PR 8 ; ADR 0037 point 2, amendement de la PR 8).
--
-- `extraction` : INSERT seul (donnée dérivée, jamais modifiée), SELECT parce que la reprise et
-- l'étape suivante la relisent. `exercice` : lecture seule, pour le contrôle déterministe de la date
-- d'un document (« dans un exercice ouvert », spec §8.4) ; aucune écriture. Liste exacte :
-- `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON extraction TO sigma_ia;
GRANT SELECT ON exercice TO sigma_ia;
