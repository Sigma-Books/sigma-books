-- Réglages du rapprochement d'un mouvement avec un engagement (L4, PR 12b-2 ; spec §9.4, « date
-- ± 30 jours », « montant ± 1 % ou écart égal aux frais de l'opérateur »). Valeurs du dossier ;
-- sans valeur, le code retient les chiffres de la spec (30 jours, 1 %) et **aucun frais** : aucun
-- barème de frais d'opérateur n'est une donnée sourcée du paquet de pays ni d'un moteur (ADR 0034,
-- précisions de la PR 13a ; spec §26 à compléter). Aucune valeur de pays en dur (règle absolue 9).
--
-- `engagement_fenetre_jours` : écart de dates au plus d'un candidat « probable ».
-- `engagement_ecart_pourcent` : écart de montant au plus, en pour cent du montant du mouvement,
--   d'un candidat « possible » (0 : seulement un montant égal).
-- `engagement_frais_montants` : montants **fixes** de frais d'opérateur (devise de tenue) : un écart
--   égal à l'un d'eux rend le candidat « possible ». Un taux se dit par `engagement_ecart_pourcent`.
-- Comme `0633` et `0657` : **aucun droit d'écriture** pour le rôle applicatif avant la route des
-- paramètres IA (PR 17) ; d'ici là, un réglage se pose en base par l'exploitant.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN engagement_fenetre_jours integer
        CHECK (engagement_fenetre_jours BETWEEN 1 AND 366),
    ADD COLUMN engagement_ecart_pourcent numeric(5, 2)
        CHECK (engagement_ecart_pourcent BETWEEN 0 AND 50),
    ADD COLUMN engagement_frais_montants numeric[]
        CHECK (engagement_frais_montants IS NULL
               OR (cardinality(engagement_frais_montants) <= 20
                   AND array_position(engagement_frais_montants, NULL) IS NULL
                   AND 0 < ALL (engagement_frais_montants)
                   AND 100000000000000000000 > ALL (engagement_frais_montants)));
