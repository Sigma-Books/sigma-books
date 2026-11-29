-- Motif d'archivage d'un tiers facultatif (lot L3, correctif ; ADR 0031 point 5, amendement du
-- 2026-11-28).
--
-- `0500` exigeait le motif avec l'instant d'archivage (contrainte `tiers_archivage`). Aucun moteur
-- de référence ne demande de motif pour archiver un tiers : Tryton désactive (`DeactivableMixin`,
-- `party/party.py:34-36`), Odoo masque par le champ `active`
-- (`odoo/addons/base/models/res_partner.py:251`) ; l'archivage reste journalisé
-- (audit chaîné, sans valeur). Le motif devient facultatif ; il ne peut toujours exister que sur
-- un tiers archivé. L'instant et l'auteur vont toujours ensemble, et un tiers archivé est inactif.
--
-- Numéro pris dans la sous-plage des correctifs de L3 (`0590`–`0599` ; `0590` réservé aux alertes,
-- `0595` au lettrage d'un tiers fusionné) : `tiers` et la contrainte viennent de `0500`, déjà
-- fusionnée. Aucun droit ne change : `UPDATE (motif_archivage)` est accordé depuis `0500`.

ALTER TABLE tiers
    DROP CONSTRAINT tiers_archivage,
    -- Archivé : `actif` faux ; instant et auteur vont ensemble ; motif facultatif, jamais sans
    -- archivage.
    ADD CONSTRAINT tiers_archivage CHECK (
        (archive_le IS NULL) = (archive_par IS NULL)
        AND (motif_archivage IS NULL OR archive_le IS NOT NULL)
        AND (archive_le IS NULL OR NOT actif)
    );
