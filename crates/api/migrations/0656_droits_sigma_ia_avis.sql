-- Droits de `sigma_ia` pour les avis de virement (L4, PR 12b-1 ; ADR 0037 point 2, amendé par la
-- PR 12b-1 : trois tables lues de plus).
--
-- `avis_virement` : `INSERT` seul (donnée dérivée, jamais modifiée), `SELECT` parce que la reprise
-- relit l'état. `compte_tresorerie` : `SELECT` seul, pour désigner le compte et le journal du
-- mouvement provisoire (jamais choisis par le modèle). `releve_import` et `depot_releve` : `SELECT`
-- de **cinq** (`releve_import`, dont `extrait_piece_id` pour un import issu d'un relevé PDF ou image,
-- `0654`) et **quatre** (`depot_releve`) **colonnes d'identifiants**, pour retrouver la **pièce du
-- relevé** d'une ligne de relevé (la proposition de couche 3 est une paire de pièces, `doublon_piece`) ; jamais
-- l'empreinte, les soldes ni le profil. Aucune écriture sur ces tables, aucun droit sur
-- `lettrage*` ni `pointage*` : le rapprochement est proposé, jamais appliqué (règle absolue 6).
-- Liste exacte : `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON avis_virement TO sigma_ia;
GRANT SELECT ON compte_tresorerie TO sigma_ia;
GRANT SELECT (cabinet_id, dossier_id, id, depot_id, extrait_piece_id) ON releve_import TO sigma_ia;
GRANT SELECT (cabinet_id, dossier_id, id, piece_id) ON depot_releve TO sigma_ia;
