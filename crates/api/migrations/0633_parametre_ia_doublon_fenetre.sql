-- Fenêtre de dates facultative du doublon logique (L4, PR 10 ; ADR 0040 point 2, plan B'7).
--
-- `doublon_fenetre_jours` : écart maximal, en jours, entre les dates de deux pièces pour qu'elles
-- restent un doublon logique. `NULL` (défaut) : **aucune fenêtre**, seuls l'émetteur, le numéro
-- et le montant comptent. Tryton prend ± 60 jours (`account_invoice/invoice.py:2233-2234`,
-- `:2241-2247`) ; Sigma ne pose aucune valeur par défaut (choix du dossier, jamais d'un pays).
-- Comme les réglages de `0627` : **aucun droit d'écriture** pour le rôle applicatif avant la route
-- des paramètres IA (PR 17) ; d'ici là, le réglage se pose en base par l'exploitant.
ALTER TABLE parametre_ia_dossier
    ADD COLUMN doublon_fenetre_jours integer CHECK (doublon_fenetre_jours BETWEEN 1 AND 3650);
