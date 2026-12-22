-- Droits de `sigma_ia` pour les avis de virement (L4, PR 12b-1 ; ADR 0037 point 2, amendé par la
-- PR 12b-1 : `compte_tresorerie` en lecture).
--
-- `avis_virement` : `INSERT` seul (donnée dérivée, jamais modifiée), `SELECT` parce que la reprise
-- relit l'état. `compte_tresorerie` : `SELECT` seul, pour désigner le compte et le journal du
-- mouvement provisoire (jamais choisis par le modèle). Aucun droit sur `releve_import`,
-- `depot_releve`, `lettrage*` ni `pointage*` en écriture : le rapprochement est proposé, jamais
-- appliqué (règle absolue 6). Liste exacte : `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON avis_virement TO sigma_ia;
GRANT SELECT ON compte_tresorerie TO sigma_ia;
