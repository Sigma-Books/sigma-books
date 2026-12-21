-- Paramètre du dossier : nombre de corrections identiques avant qu'une règle soit proposée
-- (L4, PR 11a ; spec §8.8 « Après 3 corrections identiques (paramètre dédié) » ; ADR 0041 point 2).
--
-- `NULL` = pas de réglage du dossier : la valeur du paquet de données est alors prise
-- (`corrections_avant_regle` de `crates/syscohada/data/parametres-ia.toml`, 3, origine « spec »).
-- Aucune valeur n'est écrite dans le code. Comme pour `0627`, aucun droit d'écriture n'est donné au
-- rôle applicatif ici : sans route, action Cedar ni audit, un `UPDATE` direct contournerait l'audit
-- chaîné ; la PR 17 (interface des paramètres IA) ouvrira le droit avec sa route.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN corrections_avant_regle integer
        CHECK (corrections_avant_regle BETWEEN 1 AND 100);
