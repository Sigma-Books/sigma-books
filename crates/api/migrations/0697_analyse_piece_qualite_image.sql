-- Qualité d'image mesurée par le bac à sable, stockée avec le verdict de l'analyse (L4, PR 4d-2 ;
-- ADR 0035 section M, ADR 0039 amendement de la PR 4d-2).
--
-- Colonnes ajoutées à `analyse_piece` (ajout seul : INSERT et SELECT, aucun droit nouveau, même
-- politique de ligne, même RLS forcée) : les indicateurs du **document** au pire de ses pages,
-- rapportés par le worker confiné (protocole 3) et revérifiés par le superviseur. Aucun seuil ici :
-- les seuils sont des réglages d'instance lus par `api` au moment de proposer.
-- - `cote_court` : plus petit côté court des pages, en pixels ;
-- - `nettete` : variance du laplacien, 0 à 1 040 400 (1 020 au carré) ;
-- - `contraste` : écart entre les centiles 1 et 99 de la luminance, 0 à 255 ;
-- - `rognage` : pour-mille, 0 à 1 000 ;
-- - `mesure_protocole` : version du protocole qui a produit la mesure (les définitions en
--   dépendent : une autre version n'est pas lue comme une mesure).
-- Les cinq colonnes sont **toutes nulles** (page non mesurée, échec, analyse d'avant cette
-- migration : jamais « suffisante », défaut sûr) ou **toutes renseignées**, et seulement pour un
-- fichier admis par le bac à sable.
ALTER TABLE analyse_piece
    ADD COLUMN cote_court integer,
    ADD COLUMN nettete integer,
    ADD COLUMN contraste smallint,
    ADD COLUMN rognage smallint,
    ADD COLUMN mesure_protocole smallint,
    ADD CONSTRAINT analyse_piece_mesure_qualite CHECK (
        (cote_court IS NULL AND nettete IS NULL AND contraste IS NULL AND rognage IS NULL
            AND mesure_protocole IS NULL)
        OR (bac_issue = 'admis'
            AND cote_court IS NOT NULL AND cote_court BETWEEN 1 AND 100000
            AND nettete IS NOT NULL AND nettete BETWEEN 0 AND 1040400
            AND contraste IS NOT NULL AND contraste BETWEEN 0 AND 255
            AND rognage IS NOT NULL AND rognage BETWEEN 0 AND 1000
            AND mesure_protocole IS NOT NULL AND mesure_protocole >= 1)
    );
