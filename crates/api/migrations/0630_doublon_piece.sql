-- Doublon proposé entre deux pièces du dossier, en **ajout seul** (L4, PR 10 ; ADR 0040 points 1
-- à 4 ; spec §9.3). Donnée **dérivée** : une **proposition** de fusion ou de lien, jamais une
-- action (règle absolue 6, lecture C18) ; la décision humaine (fusion, lien, distinct) est une
-- ligne d'une autre table, ajoutée par la PR 10b. Rien n'est supprimé, rien n'est fusionné ici :
-- Odoo propose de **supprimer** les doublons brouillons (`account_move.py:6467-6470`), Sigma ne le
-- fait jamais (une pièce ne s'efface pas, ADR 0015).
--
-- Une ligne par `(paire de pièces, couche)` : la paire est en **ordre canonique** (`piece_a <
-- piece_b`, imposé par `CHECK`), donc la même paire n'a qu'une ligne quel que soit l'ordre de
-- traitement des deux pièces et le nombre de tentatives de l'extraction (`ON CONFLICT DO NOTHING`).
--   `couche`      1 fichier (livrée par l'ADR 0015, pas écrite ici), 2 doublon logique, 3 avis de
--                 virement et ligne de relevé, 4 reçu d'un achat facturé : les quatre couches de
--                 l'ADR 0040, toutes **dans le dossier** ;
--   `motif`       code stable du critère (couche 2 : `logique_probable` ou `logique_possible`) ;
--   `proposition` `fusion` (même document sous deux formes) ou `lien` (deux documents d'un même
--                 mouvement).
-- **Aucune comparaison entre dossiers** : les deux pièces sont du même dossier par les clés
-- étrangères composites, et aucune empreinte comparable entre dossiers n'existe (ADR 0040 point 4).
-- Rien d'un contenu de pièce (F2.11) : des identifiants et des codes.
CREATE TABLE doublon_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_a uuid NOT NULL,
    piece_b uuid NOT NULL,
    couche smallint NOT NULL CHECK (couche BETWEEN 1 AND 4),
    motif text NOT NULL CHECK (motif ~ '^[a-z0-9_]{1,40}$'),
    proposition text NOT NULL CHECK (proposition IN ('fusion', 'lien')),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_a, piece_b, couche),
    FOREIGN KEY (cabinet_id, dossier_id, piece_a) REFERENCES piece (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_b) REFERENCES piece (cabinet_id, dossier_id, id),
    CONSTRAINT doublon_piece_ordre_canonique CHECK (piece_a < piece_b)
);
-- Les paires d'une pièce, de l'un ou de l'autre côté (liste des doublons proposés d'une pièce).
CREATE INDEX doublon_piece_b ON doublon_piece (cabinet_id, dossier_id, piece_b);

ALTER TABLE doublon_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE doublon_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY doublon_piece_tenant ON doublon_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `traitement_pieces.toml`). Aucun droit pour le rôle applicatif : la liste
-- et la décision (PR 10b) le demanderont avec leur besoin. Le rôle `sigma_ia` : `0631`.
