-- Rôle `ecart_change` des comptes désignés par le dossier (L4, PR 9 ; plan L4, PR 8 « compte
-- d'écart de change », `crates/syscohada/data/roles-comptes.toml`).
--
-- Le constructeur de l'écriture proposée (`compta-core`) reçoit le compte d'écart de change en
-- **paramètre** : aucune donnée ne le désigne (spec §26 ne tranche pas entre les comptes de pertes
-- et de gains de change). Le dossier le désigne, comme `attente_releve` ; sans désignation,
-- l'imputation se replie sur le traitement manuel (code `ecart_change_absent`), jamais sur un
-- numéro inventé.
ALTER TABLE compte_role_dossier DROP CONSTRAINT compte_role_dossier_role_check;
ALTER TABLE compte_role_dossier ADD CONSTRAINT compte_role_dossier_role_check
    CHECK (role IN ('attente_releve', 'charge_prelevement', 'dette_collectee', 'ecart_change'));
