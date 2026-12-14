-- Paramètres de l'imputation propres au dossier (L4, PR 9 ; ADR 0039 points 5 et 6, ADR 0038
-- point 1 ; plan C9 et C10). `crates/syscohada/data/parametres-ia.toml` annonçait cette
-- surcharge (« table `parametre_ia_dossier`, L4 PR 9 »).
--
-- Chaque colonne est **facultative** : `NULL` = pas de réglage du dossier. Aucune valeur par défaut
-- n'est inventée ici (spec §8.5 : « montant >= seuil » sans seuil, plan C10) :
--   `seuil_immobilisation`      alerte `immobilisation_probable` inactive tant qu'il est `NULL` ;
--   `exemples_historique_max`   nombre d'exemples d'historique envoyés au modèle (0 = aucun) ; sans
--                               valeur, le défaut du pack (`parametres-ia.toml`) ou aucun exemple ;
--   `montant_*`                 contrôle d'anomalie de montant (moyenne et écarts-types d'Odoo,
--                               `account_move.py:2321`, `:2355` : valeurs de départ dans
--                               `compta_core::confiance::ParametresMontant::DE_DEPART`).
-- La route d'écriture, son action Cedar et son audit sont ceux de l'interface des paramètres IA
-- (PR 17) ; d'ici là le réglage se pose en base par l'exploitant.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN seuil_immobilisation numeric(20, 8) CHECK (seuil_immobilisation > 0),
    ADD COLUMN exemples_historique_max integer
        CHECK (exemples_historique_max BETWEEN 0 AND 20),
    ADD COLUMN montant_comparables_min integer
        CHECK (montant_comparables_min BETWEEN 2 AND 1000),
    ADD COLUMN montant_ecarts_types numeric(6, 3) CHECK (montant_ecarts_types >= 0),
    ADD COLUMN montant_fenetre_max integer
        CHECK (montant_fenetre_max BETWEEN 2 AND 1000),
    -- Les trois paramètres du contrôle de montant vont ensemble (tous posés ou aucun) : sans cela,
    -- un réglage partiel mélangerait une valeur du dossier et une valeur de départ.
    ADD CONSTRAINT parametre_ia_montant_ensemble CHECK (
        (montant_comparables_min IS NULL) = (montant_ecarts_types IS NULL)
        AND (montant_comparables_min IS NULL) = (montant_fenetre_max IS NULL)
        AND (montant_fenetre_max IS NULL OR montant_fenetre_max >= montant_comparables_min));
GRANT UPDATE (seuil_immobilisation, exemples_historique_max, montant_comparables_min,
              montant_ecarts_types, montant_fenetre_max)
    ON parametre_ia_dossier TO sigma_application;
