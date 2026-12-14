-- Durcissement de la PR 13a, relecture (L4 ; ADR 0042 points 1 et 2) : liens du registre
-- `depot_portail` figés par la base. Complète `0662` (migration fusionnée, jamais modifiée).
--
-- Le déposant est un **client** (clé étrangère composite vers l'appartenance, rôle `client` fixé :
-- `appartenance_role_unique`, `0660`) ; la pièce est **de source `portail` et déposée par ce même
-- client** (clé étrangère composite vers `piece`, qui porte aussi la source et le déposant). Un
-- client ne peut donc ni inscrire au registre la pièce du cabinet ou d'un autre client, ni se faire
-- passer pour un autre : l'isolation entre deux clients d'un même dossier ne repose pas que sur le
-- filtre des requêtes.
--
-- Montée de version : les lignes existantes viennent toutes de la route du portail (source
-- `portail`, déposant = client) et reçoivent les valeurs par défaut des deux colonnes ; l'ajout
-- des contraintes échoue **bruyamment** si une ligne ne les respectait pas (jamais en silence).
ALTER TABLE piece ADD CONSTRAINT piece_source_deposant_unique
    UNIQUE (cabinet_id, dossier_id, id, source, deposee_par);

ALTER TABLE depot_portail
    ADD COLUMN role text NOT NULL DEFAULT 'client' CHECK (role = 'client'),
    ADD COLUMN source text NOT NULL DEFAULT 'portail' CHECK (source = 'portail');

ALTER TABLE depot_portail DROP CONSTRAINT depot_portail_cabinet_id_dossier_id_piece_id_fkey;
ALTER TABLE depot_portail DROP CONSTRAINT depot_portail_cabinet_id_utilisateur_id_fkey;
ALTER TABLE depot_portail
    ADD CONSTRAINT depot_portail_piece_du_deposant_fkey
        FOREIGN KEY (cabinet_id, dossier_id, piece_id, source, utilisateur_id)
        REFERENCES piece (cabinet_id, dossier_id, id, source, deposee_par),
    ADD CONSTRAINT depot_portail_client_fkey
        FOREIGN KEY (cabinet_id, utilisateur_id, role)
        REFERENCES appartenance (cabinet_id, utilisateur_id, role);
