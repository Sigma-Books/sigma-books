-- États de traitement d'une pièce, en **ajout seul** (L4, PR 4 ; ADR 0039 point 2).
--
-- Une ligne par **transition** : état, instant, code, tentative ; jamais modifiée ni supprimée.
-- L'état courant d'une pièce est sa dernière ligne (`rang` le plus grand). La pièce, elle, reste
-- immuable (ADR 0015) : l'historique du traitement est une preuve, pas une colonne qui change.
--
-- États : `recue`, `analysee`, `classee`, `extraite`, `proposee`, `manuelle`, `quarantaine`,
-- `refusee`. Transitions admises (liste fermée, contrôlée par le déclencheur ci-dessous, seconde
-- barrière derrière `api::base::traitement`) :
--     recue       -> analysee | quarantaine | manuelle
--     analysee    -> classee | manuelle
--     classee     -> extraite | manuelle | refusee
--     extraite    -> proposee | manuelle
--     manuelle    -> recue                (retraitement explicite : **nouvelle tentative**)
-- Aucune sortie de `proposee`, de `quarantaine` ni de `refusee` (écarter la pièce est l'action de
-- l'ADR 0015).
--
-- Idempotence : `(pièce, tentative, état)` est unique ; une étape rejouée ne s'ajoute pas deux
-- fois. Le `rang` (1, 2, 3…) est contigu : deux écritures concurrentes de la même pièce se
-- heurtent sur la clé primaire.
--
-- `code` : code stable (`^[a-z0-9_]{1,40}$`), jamais un texte libre ni un contenu (F2.11). Il est
-- **obligatoire** pour `manuelle` (la raison du repli, ADR 0039 point 3) ; facultatif pour
-- `quarantaine` et `refusee` ; absent des autres états.
CREATE TABLE traitement_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    rang integer NOT NULL CHECK (rang >= 1),
    tentative integer NOT NULL CHECK (tentative >= 1),
    etat text NOT NULL CHECK (etat IN ('recue', 'analysee', 'classee', 'extraite', 'proposee',
                                       'manuelle', 'quarantaine', 'refusee')),
    code text CHECK (code ~ '^[a-z0-9_]{1,40}$'),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, rang),
    UNIQUE (cabinet_id, dossier_id, piece_id, tentative, etat),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    CHECK (etat <> 'manuelle' OR code IS NOT NULL),
    CHECK (etat IN ('manuelle', 'quarantaine', 'refusee') OR code IS NULL)
);

ALTER TABLE traitement_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE traitement_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY traitement_piece_tenant ON traitement_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul : ni UPDATE ni DELETE (catalogue `traitement_pieces.toml`).
GRANT SELECT, INSERT ON traitement_piece TO sigma_application;

-- Seconde barrière : première ligne `recue` (rang 1, tentative 1) ; ensuite rang contigu, transition
-- admise, tentative inchangée ; seul `manuelle -> recue` ouvre la tentative suivante. Fonction
-- ordinaire (droits de l'appelant, sous RLS : elle ne voit que le dossier du contexte), sans
-- `SECURITY DEFINER`, `EXECUTE` retiré à PUBLIC, chemin de recherche fixé.
CREATE FUNCTION traitement_piece_transition() RETURNS trigger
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
REVOKE EXECUTE ON FUNCTION traitement_piece_transition() FROM PUBLIC;

CREATE TRIGGER traitement_piece_transition
    BEFORE INSERT ON traitement_piece
    FOR EACH ROW EXECUTE FUNCTION traitement_piece_transition();
