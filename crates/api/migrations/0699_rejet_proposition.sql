-- Rejet d'une proposition de l'IA par un humain (L4, PR 16a-4 ; ADR 0039 point 2 et amendement de
-- la PR 16a-4 ; ADR 0037 point 3 (« rejeter une proposition »), spec §20, plan L4 C14). Dernière
-- migration de la plage réservée `0690`–`0699` (la plage est pleine : la suite prend `0700`+).
--
-- Jusqu'ici `proposee` était **terminal** (`0607`, `0690`) et aucune route ne rejetait : le seul
-- recours, la suppression du brouillon, ne gardait ni motif ni trace et laissait la pièce `proposee`,
-- donc non retraitable. Le rejet (action humaine, `RejeterProposition`) :
--   1. supprime le brouillon d'origine `ia` (jamais une écriture validée : un brouillon validé
--      n'existe plus) ;
--   2. pose la **seule** sortie de `proposee` : `proposee -> manuelle`, code `rejetee`, même
--      tentative. La pièce redevient retraitable (`manuelle -> recue`, nouvelle tentative) ou se
--      saisit à la main comme en L2 ; elle n'entre jamais seule dans le pipeline ;
--   3. garde le rejet en **ajout seul** dans `rejet_proposition`, relié à la ligne de
--      `proposition_ia` qu'il rejette : niveau, raisons, alertes, tiers, règle appliquée ou écartée,
--      étage d'imputation et écriture type restent lisibles par jointure (matière de l'apprentissage
--      de la PR 17, qui n'est pas implémenté ici : aucune règle n'est modifiée ni suspendue).
-- Modèles : Tryton `document_incoming/document.py:93-103` (`processing -> draft`, `cancelled ->
-- draft` : un document se reprend, `done` ne revient pas ; l'état `cancelled` est conservé, `:96`) et
-- `account_invoice/invoice.py:476-484` (`cancelled` conservé, repris en `draft`) ; Odoo `button_cancel`
-- (`account_move.py:6440-6451` : une écriture comptabilisée est d'abord remise en brouillon,
-- `:6442-6445`, puis annulée et **conservée**, `:6451`) et `button_draft` (`:6325-6329`). Les deux
-- moteurs gardent l'objet annulé. Écart assumé (**choix Sigma**) : le brouillon de l'IA est supprimé
-- comme par la suppression existante (`:4100` Odoo `unlink`, Tryton `invoice.py:1633-1641`, la
-- suppression d'un brouillon non numéroté est admise), mais l'objet rejeté reste : la proposition
-- (`proposition_ia`, instantané d'imputation de `0641`) et le rejet (cette table) ne s'effacent pas.
--
-- Le code `rejetee` n'est admis que pour cette transition, et `proposee` ne se quitte que par lui
-- (seconde barrière derrière `api::base::traitement`, comme `0690`). **Règle absolue 6** : `sigma_ia`,
-- `sigma_portail` et `sigma_courriel` ont `INSERT` sur `traitement_piece` (`0691`, `0664`, `0684`) ;
-- le déclencheur n'accepte donc `rejetee` que du rôle `sigma_application` (liste blanche, refus par
-- défaut) **et** si la ligne de `rejet_proposition` de cette pièce et de cette tentative existe déjà
-- (rejet inscrit avant la transition, même transaction) : l'IA ne peut ni rejeter ni libérer une
-- pièce. Le même trou existait pour le code `liberee` (`0690`) : il est fermé ici par la liste noire
-- de ces trois rôles (la libération n'est que l'acte du rôle applicatif ; une liste blanche aurait
-- cassé les amorces de test faites en superutilisateur). Fonction ordinaire, sans `SECURITY
-- DEFINER`, chemin de recherche fixé ; droits d'exécution conservés.
CREATE OR REPLACE FUNCTION traitement_piece_transition() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    precedent public.traitement_piece%ROWTYPE;
BEGIN
    SELECT * INTO precedent FROM public.traitement_piece t
     WHERE t.cabinet_id = NEW.cabinet_id AND t.dossier_id = NEW.dossier_id
       AND t.piece_id = NEW.piece_id
     ORDER BY t.rang DESC LIMIT 1;
    IF NOT FOUND THEN
        IF NEW.etat <> 'recue' OR NEW.rang <> 1 OR NEW.tentative <> 1 THEN
            RAISE EXCEPTION 'traitement de pièce : la première ligne est « recue », rang 1'
                USING ERRCODE = 'check_violation';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.rang <> precedent.rang + 1 THEN
        RAISE EXCEPTION 'traitement de pièce : rang non contigu' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.etat = 'recue' THEN
        IF precedent.etat <> 'manuelle' OR NEW.tentative <> precedent.tentative + 1 THEN
            RAISE EXCEPTION 'traitement de pièce : seul un traitement manuel se reprend'
                USING ERRCODE = 'check_violation';
        END IF;
        RETURN NEW;
    END IF;
    -- Libération : seule sortie de la quarantaine, et seul usage du code `liberee`.
    IF precedent.etat = 'quarantaine' OR NEW.code = 'liberee' THEN
        IF precedent.etat = 'quarantaine' AND NEW.etat = 'manuelle'
           AND NEW.code = 'liberee' AND NEW.tentative = precedent.tentative THEN
            IF current_user IN ('sigma_ia', 'sigma_portail', 'sigma_courriel') THEN
                RAISE EXCEPTION 'traitement de pièce : la libération est un acte humain'
                    USING ERRCODE = 'insufficient_privilege';
            END IF;
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'traitement de pièce : la quarantaine ne se quitte que par une libération'
            USING ERRCODE = 'check_violation';
    END IF;
    -- Rejet : seule sortie de `proposee`, et seul usage du code `rejetee`.
    IF precedent.etat = 'proposee' OR NEW.code = 'rejetee' THEN
        IF precedent.etat = 'proposee' AND NEW.etat = 'manuelle'
           AND NEW.code = 'rejetee' AND NEW.tentative = precedent.tentative THEN
            IF current_user <> 'sigma_application' THEN
                RAISE EXCEPTION 'traitement de pièce : le rejet est un acte humain'
                    USING ERRCODE = 'insufficient_privilege';
            END IF;
            IF NOT EXISTS (SELECT 1 FROM public.rejet_proposition r
                            WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                              AND r.piece_id = NEW.piece_id AND r.tentative = NEW.tentative) THEN
                RAISE EXCEPTION 'traitement de pièce : aucun rejet inscrit pour cette proposition'
                    USING ERRCODE = 'check_violation';
            END IF;
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'traitement de pièce : une proposition ne se quitte que par un rejet'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.tentative <> precedent.tentative
       OR NOT ((precedent.etat, NEW.etat) IN (
            ('recue', 'analysee'), ('recue', 'quarantaine'), ('recue', 'manuelle'),
            ('analysee', 'classee'), ('analysee', 'manuelle'),
            ('classee', 'extraite'), ('classee', 'manuelle'), ('classee', 'refusee'),
            ('extraite', 'proposee'), ('extraite', 'manuelle'))) THEN
        RAISE EXCEPTION 'traitement de pièce : transition non admise'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;

-- Clé étrangère du rejet vers **la** proposition (pièce, tentative **et** brouillon à la fois) : la
-- clé primaire de `proposition_ia` est (pièce, tentative) et `brouillon_id` est unique ; cette clé
-- composite évite qu'un rejet cite un brouillon d'une autre proposition. Trivialement unique.
ALTER TABLE proposition_ia
    ADD CONSTRAINT proposition_ia_brouillon_piece
    UNIQUE (cabinet_id, dossier_id, piece_id, tentative, brouillon_id);

-- Le rejet, en ajout seul : une ligne par proposition (clé du brouillon rejeté), écrite par le rôle
-- applicatif sur ordre d'un humain autorisé. `motif` : texte saisi par l'humain, jamais copié d'un
-- document ; il reste dans cette table et n'entre pas dans l'audit chaîné (F2.11, comme
-- `decision_doublon`, `0634`). Pas de liste fermée de motifs : ni la spec, ni le plan, ni les
-- moteurs n'en donnent (choix Sigma) ; la PR 17 pourra en ajouter une, en colonne facultative.
CREATE TABLE rejet_proposition (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    brouillon_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL,
    motif text NOT NULL CHECK (
        length(btrim(motif)) > 0 AND octet_length(motif) <= 1000 AND motif !~ '[[:cntrl:]]'),
    rejete_par uuid NOT NULL REFERENCES utilisateur (id),
    rejete_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, brouillon_id),
    UNIQUE (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative, brouillon_id)
        REFERENCES proposition_ia (cabinet_id, dossier_id, piece_id, tentative, brouillon_id)
);

ALTER TABLE rejet_proposition ENABLE ROW LEVEL SECURITY;
ALTER TABLE rejet_proposition FORCE ROW LEVEL SECURITY;
CREATE POLICY rejet_proposition_tenant ON rejet_proposition
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Rôle applicatif : `SELECT` et `INSERT` seuls (ajout seul). Aucun droit pour `sigma_ia` (règle
-- absolue 6 : l'IA ne lit ni n'écrit la décision humaine ; sa proposition reste idempotente par
-- sa clé), ni pour les autres rôles.
GRANT SELECT, INSERT ON rejet_proposition TO sigma_application;
