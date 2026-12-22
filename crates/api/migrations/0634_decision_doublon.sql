-- Décision humaine sur un doublon proposé, en **ajout seul** (L4, PR 10b ; ADR 0040 point 3 et
-- son amendement du 2026-12-22 ; spec §9.3, §20 ; plan L4 `:58`, C3, C14). La proposition est une
-- ligne de `doublon_piece` (écrite par l'IA, `0630`) ; la décision est **une ligne de plus**, d'une
-- autre table, écrite par le **rôle applicatif** sur ordre d'un humain autorisé (action Cedar
-- `DecideDoublon`) : l'IA n'a aucun droit ici (règle absolue 6, lecture C18).
--
--   `decision`         `fusion` (même document sous deux formes : l'autre pièce devient pièce
--                      complémentaire de l'écriture au brouillard de la pièce conservée),
--                      `lien` (deux documents d'un même mouvement : relation lue, aucune écriture
--                      modifiée) ou `distinct` (pas un doublon : la paire n'est plus proposée).
--                      `fusion` n'est admise que pour une paire **proposée** en fusion (contrôle de
--                      `api`, sous la même requête que l'insertion) ;
--   `piece_conservee`  la pièce principale de la fusion (l'une des deux), `NULL` sinon ;
--   `motif`            texte saisi par l'humain, jamais copié d'un document ; il reste dans cette
--                      table et n'entre pas dans l'audit chaîné (F2.11).
--
-- **Une seule décision par proposition** (clé primaire identique à celle de `doublon_piece`) : deux
-- décisions simultanées sur la même paire, une seule gagne (l'autre : 409 de l'API). Une décision
-- est **définitive** : l'effet d'une fusion (lien d'une pièce à un brouillon) se corrige par les
-- routes du brouillon, et le lien d'une écriture validée est verrouillé (ADR 0015). Rien n'est
-- supprimé : une fusion ne retire aucune pièce (Odoo `action_delete_duplicates`,
-- `account_move.py:6467-6469`, n'est pas repris ; ADR 0040).
--
-- Précédent le plus proche, **choix Sigma** pour le reste : Tryton enregistre qu'un utilisateur a
-- passé outre l'avertissement de similarité (`res.user.warning`, ajout seul par `skip`,
-- `trytond/res/user.py:987-1043`), par utilisateur et sans effet sur les documents ; Odoo ne
-- garde aucune décision (bandeau `duplicated_ref_ids`, `account_move.py:2099-2205`).
CREATE TABLE decision_doublon (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_a uuid NOT NULL,
    piece_b uuid NOT NULL,
    couche smallint NOT NULL,
    decision text NOT NULL CHECK (decision IN ('fusion', 'lien', 'distinct')),
    piece_conservee uuid,
    motif text NOT NULL CHECK (length(btrim(motif)) > 0 AND length(motif) <= 1000),
    decide_par uuid NOT NULL REFERENCES utilisateur (id),
    decide_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_a, piece_b, couche),
    FOREIGN KEY (cabinet_id, dossier_id, piece_a, piece_b, couche)
        REFERENCES doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche),
    CONSTRAINT decision_doublon_conservee CHECK (
        (decision = 'fusion' AND piece_conservee IS NOT NULL
         AND piece_conservee IN (piece_a, piece_b))
        OR (decision <> 'fusion' AND piece_conservee IS NULL)
    )
);

ALTER TABLE decision_doublon ENABLE ROW LEVEL SECURITY;
ALTER TABLE decision_doublon FORCE ROW LEVEL SECURITY;
CREATE POLICY decision_doublon_tenant ON decision_doublon
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
