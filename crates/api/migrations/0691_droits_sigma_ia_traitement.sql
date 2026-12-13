-- Droits de `sigma_ia` sur le traitement des pièces (L4, PR 5 ; ADR 0037 point 2). Suite de
-- `0603_droits_sigma_ia.sql` : ces tables (`0607`, `0608`, `0609`, PR 4) portent des numéros
-- supérieurs à la sous-plage de la PR 5 (`0600`–`0604`), d'où ce correctif dans la sous-plage
-- `0690`–`0699` (voir `crates/api/README.md`, « Migrations » ; `0690` est réservé à la libération de
-- la quarantaine, ADR 0035 §L, d'où `0691`).
--
-- `traitement_piece` et `analyse_piece` : INSERT seul, SELECT parce que le déclencheur de
-- transition et la reprise les relisent (jamais UPDATE ni DELETE : ajout seul). `derive_piece` :
-- lecture seule des pages rasterisées que le pipeline soumet à l'extraction (ajoutée à la liste
-- de l'ADR 0037 point 2, qui parle de « pièces (métadonnées) »). Liste exacte :
-- `catalogue/acteur_ia.toml`.
GRANT SELECT, INSERT ON traitement_piece, analyse_piece TO sigma_ia;
GRANT SELECT ON derive_piece TO sigma_ia;
