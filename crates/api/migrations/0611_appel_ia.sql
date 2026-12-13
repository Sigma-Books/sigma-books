-- Appels au modèle : coût et jetons, en **ajout seul** (L4, PR 7 ; ADR 0039 point 4, menaces F5.5,
-- IA10 ; spec §8.10). **Aucun contenu** : ni image, ni champ extrait, ni texte du modèle, ni nom de
-- fichier (F2.11) ; des identifiants, des noms logiques, des jetons, une durée, des codes.
--
-- Deux genres de lignes par appel (jamais modifiées) :
--   `reservation` : posée AVANT l'appel, au coût maximal estimé (pages, jetons bornés, tarif
--                   déclaré) ; compte dans le cumul tant qu'aucun résultat ne la solde ;
--   `resultat`    : posée APRÈS l'appel, rattachée à sa réservation (une seule), avec le coût réel,
--                   les jetons comptés, la durée et l'issue (code stable).
-- Le cumul d'un dossier = les résultats + les réservations non soldées (`api::base::appel_ia`).
--
-- `fournisseur`, `modele` : noms LOGIQUES déclarés par l'exploitant (jamais une URL ni une clé).
-- `cout` : `NUMERIC` (règle absolue 2), dans la devise d'instance (`devise`, réglage). `mois` : mois
-- civil (premier jour) dans le fuseau de l'instance, posé par l'application.
CREATE TABLE appel_ia (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    etape text NOT NULL CHECK (etape IN ('classification', 'extraction', 'imputation')),
    genre text NOT NULL CHECK (genre IN ('reservation', 'resultat')),
    reservation_id uuid,
    fournisseur text NOT NULL CHECK (fournisseur ~ '^[a-z0-9_]{1,40}$'),
    modele text NOT NULL CHECK (modele ~ '^[a-z0-9_]{1,40}$'),
    mois date NOT NULL,
    cout numeric(20, 8) NOT NULL CHECK (cout >= 0),
    devise text NOT NULL CHECK (devise ~ '^[A-Z]{3}$'),
    jetons_entrants integer CHECK (jetons_entrants >= 0),
    jetons_sortants integer CHECK (jetons_sortants >= 0),
    duree_ms integer CHECK (duree_ms >= 0),
    issue text CHECK (issue ~ '^[a-z0-9_]{1,40}$'),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, reservation_id)
        REFERENCES appel_ia (cabinet_id, dossier_id, id),
    -- Une réservation n'a ni jetons, ni durée, ni issue, ni parente ; un résultat a tout.
    CHECK (CASE genre
        WHEN 'reservation' THEN reservation_id IS NULL AND jetons_entrants IS NULL
            AND jetons_sortants IS NULL AND duree_ms IS NULL AND issue IS NULL
        ELSE reservation_id IS NOT NULL AND jetons_entrants IS NOT NULL
            AND jetons_sortants IS NOT NULL AND duree_ms IS NOT NULL AND issue IS NOT NULL
    END),
    -- Une réservation est soldée par au plus un résultat.
    UNIQUE (cabinet_id, dossier_id, reservation_id)
);
CREATE INDEX appel_ia_piece ON appel_ia (cabinet_id, dossier_id, piece_id);
CREATE INDEX appel_ia_mois ON appel_ia (cabinet_id, dossier_id, mois);

ALTER TABLE appel_ia ENABLE ROW LEVEL SECURITY;
ALTER TABLE appel_ia FORCE ROW LEVEL SECURITY;
CREATE POLICY appel_ia_tenant ON appel_ia
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul : ni UPDATE ni DELETE (catalogue `fournisseur_ia.toml`). Lecture par le rôle
-- applicatif : coût IA affiché à l'administrateur (PR 17).
GRANT SELECT, INSERT ON appel_ia TO sigma_application;

-- Seconde barrière : un résultat solde une RÉSERVATION de la même pièce, de la même étape, de la
-- même tentative, du même fournisseur et du même modèle. Fonction ordinaire (droits de l'appelant,
-- sous RLS), sans `SECURITY DEFINER`, `EXECUTE` retiré à PUBLIC, chemin de recherche fixé.
CREATE FUNCTION appel_ia_resultat() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    reservation public.appel_ia%ROWTYPE;
BEGIN
    IF NEW.genre <> 'resultat' THEN
        RETURN NEW;
    END IF;
    SELECT * INTO reservation FROM public.appel_ia r
     WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
       AND r.id = NEW.reservation_id;
    IF NOT FOUND OR reservation.genre <> 'reservation'
       OR reservation.piece_id <> NEW.piece_id OR reservation.etape <> NEW.etape
       OR reservation.tentative <> NEW.tentative OR reservation.fournisseur <> NEW.fournisseur
       OR reservation.modele <> NEW.modele OR reservation.mois <> NEW.mois
       OR reservation.devise <> NEW.devise THEN
        RAISE EXCEPTION 'appel IA : le résultat ne solde pas sa réservation'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION appel_ia_resultat() FROM PUBLIC;

CREATE TRIGGER appel_ia_resultat
    BEFORE INSERT ON appel_ia
    FOR EACH ROW EXECUTE FUNCTION appel_ia_resultat();
