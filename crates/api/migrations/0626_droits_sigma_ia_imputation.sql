-- Droits de `sigma_ia` pour l'imputation et le brouillon proposé (L4, PR 9 ; ADR 0037 point 2,
-- amendement de la PR 9). Liste exacte : `catalogue/acteur_ia.toml`.
--
-- `proposition_ia` : INSERT seul (donnée dérivée, jamais modifiée), SELECT parce que la reprise
-- relit ce qu'elle a écrit. `tiers_identifiant` : lecture seule, pour reconnaître le tiers d'une
-- pièce par son identifiant légal (l'IA ne crée jamais de tiers). `compte_role_dossier` : lecture
-- seule, pour lire le compte d'écart de change que le dossier a désigné (aucun numéro dans le code).
GRANT SELECT, INSERT ON proposition_ia TO sigma_ia;
GRANT SELECT ON tiers_identifiant, compte_role_dossier TO sigma_ia;
