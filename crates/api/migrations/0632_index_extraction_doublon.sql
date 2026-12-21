-- Index de la recherche du doublon logique (L4, PR 10 ; ADR 0040 point 5 : requête sur index,
-- objectif de départ moins de 200 ms par pièce sur 10 000 pièces et 50 000 extractions).
--
-- La recherche compare une pièce aux extractions **de son dossier** dont le total est voisin du
-- sien ; l'égalité exacte à l'échelle de la devise est ensuite décidée par `compta-core`.
--
-- **Pourquoi une colonne entière** : la sécurité par ligne (RLS) n'évalue avant ses propres
-- conditions que les opérateurs *leakproof* ; or les comparaisons de `numeric` ne le sont pas
-- (`numeric_ge`, `numeric_le` : `proleakproof = false`), donc une borne sur `total_ttc` ne peut
-- pas servir de condition d'index sous RLS (constaté : parcours séquentiel de toutes les
-- extractions). Les comparaisons d'entiers le sont (`int8ge`, `int8le`). `total_unite` est la partie
-- entière du total, calculée par la base (colonne générée : jamais écrite par l'IA, aucun droit
-- d'insertion à ajouter) ; un total à moins d'une unité d'un autre a une partie entière à moins
-- d'une unité de la sienne (borne sûre pour toute échelle de devise).
--
-- L'index commence par le cabinet et le dossier : **aucune entrée ne se compare d'un dossier à
-- l'autre** (ADR 0040 point 4, F3.5).
ALTER TABLE extraction
    ADD COLUMN total_unite bigint GENERATED ALWAYS AS (floor(total_ttc)::bigint) STORED;
CREATE INDEX extraction_doublon ON extraction (cabinet_id, dossier_id, total_unite);
