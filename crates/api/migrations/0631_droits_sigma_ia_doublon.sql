-- Droits de `sigma_ia` pour les doublons proposés (L4, PR 10 ; ADR 0037 point 2, qui liste déjà
-- `doublon_piece` parmi les tables écrites par l'IA : aucun amendement de l'ADR).
--
-- `INSERT` seul (proposition dérivée, jamais modifiée ni supprimée), `SELECT` parce que la reprise
-- relit ce qui est déjà proposé. Aucun droit sur les écritures, le lettrage ni le pointage : la
-- fusion, le lien et le rejet sont des actes humains. Liste exacte : `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON doublon_piece TO sigma_ia;
