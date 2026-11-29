-- Rupture d'un pointage (L3-23, PR 13a ; ADR 0034 point 9, décision B3) : ajoutée, jamais une
-- suppression ; les liens du pointage restent, ses lignes retrouvent leur part. Aucun verrou des
-- pointages après figement (aucun moteur n'en a) : rompre un pointage pris dans un état figé
-- **avertit** (API). Au plus une rupture par pointage ; repointer crée un nouveau pointage.

CREATE TABLE pointage_rupture (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    pointage_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    rang bigint NOT NULL CHECK (rang >= 1),
    date_operation date NOT NULL,
    -- Texte de 400 octets au plus, sans caractère de contrôle, comme le motif d'une rupture de
    -- lettrage (`compta_core::MotifRupture`). Jamais repris dans l'audit.
    motif text NOT NULL CHECK (
        octet_length(motif) <= 400 AND length(btrim(motif)) >= 1 AND motif !~ '[[:cntrl:]]'
    ),
    auteur uuid NOT NULL REFERENCES utilisateur (id),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, pointage_id, compte_tresorerie_id)
        REFERENCES pointage (cabinet_id, dossier_id, id, compte_tresorerie_id),
    UNIQUE (cabinet_id, dossier_id, pointage_id),
    UNIQUE (cabinet_id, dossier_id, compte_tresorerie_id, rang)
);

ALTER TABLE pointage_rupture ENABLE ROW LEVEL SECURITY;
ALTER TABLE pointage_rupture FORCE ROW LEVEL SECURITY;
CREATE POLICY pointage_rupture_tenant ON pointage_rupture
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `rapprochement.toml`).
GRANT SELECT, INSERT ON pointage_rupture TO sigma_application;
