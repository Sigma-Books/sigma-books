-- Compteur du débit par source du webhook du dépôt par courriel (L4, PR 14b-2b-2 ; ADR 0044
-- amendement du 2026-12-27).
--
-- Au-delà du débit admis pour une source (adresse du relais), le webhook répond **429** (le
-- relais garde le message et réessaie) sans consigner le message : le refus doit rester visible.
-- Le code `debit_source` s'ajoute à la liste fermée de `0682` (fusionnée, non modifiée) : la contrainte est remplacée par
-- une contrainte de même nom qui admet un code de plus. Aucune donnée du message ni de l'adresse :
-- une ligne par heure (UTC) et par code, comme les autres compteurs. Aucun droit nouveau : le
-- rôle `sigma_courriel` incrémente déjà ce compteur (`0684`).
ALTER TABLE courriel_compteur DROP CONSTRAINT courriel_compteur_code_check;
ALTER TABLE courriel_compteur ADD CONSTRAINT courriel_compteur_code_check CHECK (code IN (
    'secret_courant', 'secret_precedent', 'destinataire_invalide', 'verdict_invalide',
    'adresse_inconnue', 'trace_plafonnee', 'rejeu', 'attente_pleine', 'attente_jeton_plein',
    'abandon', 'debit_source'
));
