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
--                      `api`) ;
--   `piece_conservee`  la pièce principale de la fusion (l'une des deux), `NULL` sinon ;
--   `effet`            ce que la décision a fait : `brouillon_lie` (l'autre pièce est jointe au
--                      brouillon de la pièce conservée), `ecriture_validee` (lien verrouillé,
--                      relation lue) ou `aucun` (`lien` et `distinct` seulement : une **fusion
--                      sans effet est refusée** par l'API et par `CHECK`, sinon la décision,
--                      définitive, laisserait croire à une fusion qui n'a rien joint) ;
--   `brouillons`       les brouillons où le lien est en place (un rejeu de la même décision rend la
--                      réponse initiale) ;
--   `motif`            texte saisi par l'humain, jamais copié d'un document ; il reste dans cette
--                      table et n'entre pas dans l'audit chaîné (F2.11).
--
-- **Une seule décision par proposition** (clé primaire identique à celle de `doublon_piece`) : deux
-- décisions simultanées sur la même paire, une seule gagne (l'autre : 409 de l'API, sauf rejeu de
-- la même décision : réponse initiale). Une décision est **définitive** (choix Sigma, comme le
-- lettrage ; la spec §9.3 et §20 n'en disent rien ; un chemin de correction en ajout seul, sur le
-- modèle de la rupture d'une fusion de tiers, §20, est à rouvrir sur demande du mainteneur) :
-- l'effet d'une fusion (lien d'une pièce à un brouillon) se corrige par les routes du brouillon,
-- et le lien d'une écriture validée est verrouillé (ADR 0015). Rien n'est supprimé : une fusion ne
-- retire aucune pièce (Odoo `action_delete_duplicates`, `account_move.py:6467-6469`, n'est pas
-- repris ; ADR 0040).
--
-- Précédents : la fusion de tiers de Tryton désactive la source et réécrit les références, sans
-- assistant inverse (`party/party.py:1182`, `:1238-1239`) ; Tryton enregistre aussi qu'un
-- utilisateur a passé outre l'avertissement de similarité (`res.user.warning`, ajout seul par
-- `skip`, `trytond/res/user.py:987-1043`) ; Odoo ne garde aucune décision
-- (`_fetch_duplicate_reference`, `account_move.py:2105`). Le reste est un **choix Sigma**.
CREATE TABLE decision_doublon (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_a uuid NOT NULL,
    piece_b uuid NOT NULL,
    couche smallint NOT NULL,
    decision text NOT NULL CHECK (decision IN ('fusion', 'lien', 'distinct')),
    piece_conservee uuid,
    effet text NOT NULL CHECK (effet IN ('brouillon_lie', 'ecriture_validee', 'aucun')),
    brouillons uuid[] NOT NULL DEFAULT '{}',
    motif text NOT NULL CHECK (length(btrim(motif)) > 0 AND length(motif) <= 1000),
    decide_par uuid NOT NULL REFERENCES utilisateur (id),
    decide_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_a, piece_b, couche),
    FOREIGN KEY (cabinet_id, dossier_id, piece_a, piece_b, couche)
        REFERENCES doublon_piece (cabinet_id, dossier_id, piece_a, piece_b, couche),
    CONSTRAINT decision_doublon_conservee CHECK (
        (decision = 'fusion' AND piece_conservee IS NOT NULL
         AND piece_conservee IN (piece_a, piece_b) AND effet <> 'aucun')
        OR (decision <> 'fusion' AND piece_conservee IS NULL AND effet = 'aucun')
    )
);
-- Les décisions d'une pièce vue de l'autre côté de la paire (pièce déjà absorbée par une fusion).
CREATE INDEX decision_doublon_b ON decision_doublon (cabinet_id, dossier_id, piece_b);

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
