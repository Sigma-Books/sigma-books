-- Retrait de l'INSERT de `sigma_ia` sur `analyse_piece` (L4, PR 4d-2 ; règle absolue 6, ADR 0037).
--
-- `0691` avait accordé `SELECT, INSERT` à `sigma_ia` sur `traitement_piece` et `analyse_piece`. Or
-- le superviseur du bac à sable (`superviseur/mod.rs`, `enregistrer`) écrit `analyse_piece` avec le
-- pool du rôle **applicatif** (`sigma_application`, `0608`), jamais avec `sigma_ia` : ce droit
-- d'écriture ne sert à rien. Depuis `0697`, la table porte les indicateurs de qualité d'image qui
-- décident du niveau de confiance ; le rôle du modèle ne doit donc avoir aucun chemin d'écriture
-- vers eux. `SELECT` reste (l'étape `proposition` relit la mesure). Liste exacte :
-- `catalogue/acteur_ia.toml`.
REVOKE INSERT ON analyse_piece FROM sigma_ia;
