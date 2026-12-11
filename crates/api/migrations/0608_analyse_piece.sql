-- Verdict de l'analyse d'une pièce, en **ajout seul** (L4, PR 4 ; ADR 0035 points 4 et 5, ADR 0039
-- point 1, menaces F4.1 à F4.8).
--
-- Une ligne par tentative d'analyse (clé : pièce et tentative de `traitement_piece`), écrite dans la
-- même transaction que la transition d'état qu'elle motive. Aucune donnée du contenu : un type, des
-- nombres, des codes stables.
--
-- - `bac_issue` : `admis` (le bac à sable a rendu des pages), `refuse` (le bac à sable a refusé le
--   fichier : code d'erreur du worker, `code_erreur`) ou `echec` (processus tué, délai, sortie
--   invalide, code de sortie : décidé par le superviseur, `code_erreur`).
-- - `type_reel`, `pages`, `largeur_max`, `hauteur_max` : mesurés par le **bac à sable**, revérifiés
--   par le superviseur sans décoder un pixel (ADR 0035 point 4) ; seulement pour `admis`.
-- - `antivirus` : verdict de ClamAV sur les octets de la pièce (`sain`, `infecte`, `indetermine`) ;
--   `NULL` si l'antivirus n'a pas été interrogé (le bac à sable a refusé le fichier : un fichier hors
--   bornes n'est pas envoyé à ClamAV, ADR 0035 point 5).
-- - `duree_ms` : durée réelle du seul bac à sable.
CREATE TABLE analyse_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    analysee_le timestamptz NOT NULL,
    bac_issue text NOT NULL CHECK (bac_issue IN ('admis', 'refuse', 'echec')),
    code_erreur text CHECK (code_erreur ~ '^[a-z0-9_]{1,40}$'),
    type_reel text CHECK (type_reel IN ('application/pdf', 'image/jpeg', 'image/png')),
    pages integer CHECK (pages >= 1),
    largeur_max integer CHECK (largeur_max >= 1),
    hauteur_max integer CHECK (hauteur_max >= 1),
    antivirus text CHECK (antivirus IN ('sain', 'infecte', 'indetermine')),
    duree_ms integer NOT NULL CHECK (duree_ms >= 0),
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    CHECK (
        (bac_issue = 'admis' AND code_erreur IS NULL AND type_reel IS NOT NULL
            AND pages IS NOT NULL AND largeur_max IS NOT NULL AND hauteur_max IS NOT NULL
            AND antivirus IS NOT NULL)
        OR (bac_issue <> 'admis' AND code_erreur IS NOT NULL AND type_reel IS NULL
            AND pages IS NULL AND largeur_max IS NULL AND hauteur_max IS NULL
            AND antivirus IS NULL)
    )
);

ALTER TABLE analyse_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE analyse_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY analyse_piece_tenant ON analyse_piece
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
GRANT SELECT, INSERT ON analyse_piece TO sigma_application;
