-- Avoirs (L4-40, PR 9b ; plan `docs/lots/L4.md`, section « Avoirs », décisions D1 et D4).
--
-- 1. Les types de document `avoir_achat` et `avoir_vente` entrent dans la liste fermée de
--    `extraction.type_document` (classification et extraction : la même colonne). La contrainte de
--    `0621` n'est pas modifiée : elle est remplacée, sous son nom d'origine, par une liste qui
--    contient les neuf anciennes valeurs, rien n'est retiré. La table reste en ajout seul : aucune
--    ligne n'est lue ni réécrite.
-- 2. `proposition_ia.facture_origine_piece_id` : PROPOSITION du lien d'un avoir vers la pièce de sa
--    facture d'origine (décision D4 : facultatif, jamais exigé ; l'IA propose d'après le numéro
--    cité sur l'avoir, l'humain confirme). Le lien est au niveau de la **pièce** (choix Sigma : seul
--    Tryton le porte par ligne, `account_invoice/invoice.py:3197`). Renseigné seulement quand une
--    seule facture du même tiers porte ce numéro ; sinon `NULL`, et un code d'alerte le dit. Un
--    identifiant, jamais un contenu de pièce (F2.11). Clé étrangère COMPOSITE (le dossier y
--    figure) : la pièce visée est du même dossier. Aucun nouveau droit : `sigma_ia` a déjà
--    `SELECT, INSERT` sur la table (`0626`), la colonne est écrite à l'insertion seulement. Un
--    avoir ne peut pas viser sa propre pièce.
ALTER TABLE extraction DROP CONSTRAINT extraction_type_document_check;
ALTER TABLE extraction ADD CONSTRAINT extraction_type_document_check CHECK (type_document IN (
    'facture_achat', 'facture_vente', 'avoir_achat', 'avoir_vente', 'recu', 'releve_bancaire',
    'releve_mobile_money', 'avis_virement', 'note_de_frais', 'recapitulatif_paie', 'autre'));

ALTER TABLE proposition_ia
    ADD COLUMN facture_origine_piece_id uuid,
    ADD CONSTRAINT proposition_ia_facture_origine_fk
        FOREIGN KEY (cabinet_id, dossier_id, facture_origine_piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    ADD CONSTRAINT proposition_ia_facture_origine_autre
        CHECK (facture_origine_piece_id IS NULL OR facture_origine_piece_id <> piece_id);
