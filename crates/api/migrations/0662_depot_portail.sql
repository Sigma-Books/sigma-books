-- Dépôt idempotent du portail et suivi des pièces du client (L4, PR 13a ; ADR 0042 points 1 et 2).
--
-- `depot_portail` : une ligne par pièce déposée **par un client** (source `portail`), avec la clé
-- d'idempotence fournie par l'appareil. C'est aussi le **seul registre que lit le client** : il
-- n'a aucun droit sur `piece` (`0664`), donc « ses pièces » (spec §19) sont exactement les lignes
-- de ce registre pour son dossier, jamais une pièce du cabinet ni du courriel. Les métadonnées
-- (nom, type, taille, empreinte) copient celles de la pièce, immuable (`0300`).
--
-- Idempotence (menace F1.27) : la clé est un UUID tiré par l'appareil ; elle vaut pour **un client
-- et un dossier** (clé primaire) : une reprise après coupure rend la même pièce. Elle est liée
-- au client et non à la session : la file d'envoi hors ligne reprend après une nouvelle
-- connexion (ADR 0042 point 5), donc une autre session. Vie bornée par `expire_le` : passé ce
-- délai (réglage d'instance), la clé est refusée, jamais réutilisée pour une autre pièce.
-- Ajout seul : ni UPDATE ni DELETE.
CREATE TABLE depot_portail (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    cle uuid NOT NULL,
    piece_id uuid NOT NULL,
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    type_contenu text NOT NULL CHECK (type_contenu IN (
        'application/pdf', 'image/jpeg', 'image/png', 'text/csv'
    )),
    taille bigint NOT NULL CHECK (taille > 0),
    nom_origine text CHECK (
        octet_length(nom_origine) BETWEEN 1 AND 255 AND nom_origine !~ '[[:cntrl:]]'
    ),
    deposee_le timestamptz NOT NULL,
    expire_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, utilisateur_id, cle),
    UNIQUE (cabinet_id, dossier_id, piece_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id) REFERENCES piece (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, utilisateur_id) REFERENCES appartenance (cabinet_id, utilisateur_id),
    CHECK (expire_le > deposee_le)
);
CREATE INDEX depot_portail_liste ON depot_portail (cabinet_id, dossier_id, deposee_le DESC, piece_id DESC);
CREATE INDEX depot_portail_empreinte ON depot_portail (cabinet_id, dossier_id, empreinte);

ALTER TABLE depot_portail ENABLE ROW LEVEL SECURITY;
ALTER TABLE depot_portail FORCE ROW LEVEL SECURITY;
CREATE POLICY depot_portail_tenant ON depot_portail
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Aucun droit au rôle applicatif : seul le rôle du portail écrit et lit ce registre (`0664`).

-- Suivi d'une pièce du portail, vu du client (ADR 0042 point 1) : **une** décision par pièce,
-- jamais modifiée. Une pièce sans ligne est « en cours » ; `acceptee` quand elle est liée à une
-- écriture validée (déclencheur ci-dessous), `refusee` quand le cabinet l'écarte, avec un
-- **motif destiné au client** : un code d'une liste fermée et un texte court facultatif. Le
-- `motif_ecart` interne de la pièce (`0300`) n'est jamais montré au client. Le texte est une
-- donnée (jamais interprété) : sans caractère de contrôle ni de contrôle bidirectionnel.
CREATE TABLE suivi_piece_portail (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    statut text NOT NULL CHECK (statut IN ('acceptee', 'refusee')),
    motif_code text CHECK (motif_code IN ('illisible', 'incomplete', 'hors_dossier', 'doublon', 'autre')),
    motif_texte text CHECK (
        octet_length(motif_texte) BETWEEN 1 AND 500
        AND motif_texte !~ '[[:cntrl:]]'
        AND motif_texte !~ '[؜‎‏‪-‮⁦-⁩]'
        AND length(btrim(motif_texte)) > 0
    ),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES depot_portail (cabinet_id, dossier_id, piece_id),
    CHECK ((statut = 'refusee') = (motif_code IS NOT NULL)),
    CHECK (motif_texte IS NULL OR statut = 'refusee')
);

ALTER TABLE suivi_piece_portail ENABLE ROW LEVEL SECURITY;
ALTER TABLE suivi_piece_portail FORCE ROW LEVEL SECURITY;
CREATE POLICY suivi_piece_portail_tenant ON suivi_piece_portail
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Le cabinet écrit la décision (écart, validation) ; ajout seul (`catalogue/portail.toml`).
GRANT SELECT, INSERT ON suivi_piece_portail TO sigma_application;

-- « Acceptée » = liée à une écriture **validée** : le lien est copié à la validation
-- (`ecriture_validee_piece`, `0351`) et ne s'écarte plus (`0352`). Un déclencheur ordinaire écrit
-- la décision dans la transaction de la validation, sous les droits de l'appelant : pas de tâche
-- à retard, pas d'acteur système. Écart au plan (« tâche système », ADR 0042 point 1, L4 PR 13a) :
-- choix Sigma, justifié dans la PR ; la route du client ne lit toujours **jamais** les liens
-- aux écritures, seulement ce suivi. Sans effet pour une pièce qui n'est pas du portail.
CREATE FUNCTION suivi_piece_portail_acceptee() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.piece p
                WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
                  AND p.id = NEW.piece_id AND p.source = 'portail') THEN
        INSERT INTO public.suivi_piece_portail (cabinet_id, dossier_id, piece_id, statut, cree_le)
        VALUES (NEW.cabinet_id, NEW.dossier_id, NEW.piece_id, 'acceptee', now())
        ON CONFLICT DO NOTHING;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION suivi_piece_portail_acceptee() FROM PUBLIC;
CREATE TRIGGER suivi_piece_portail_acceptee
    AFTER INSERT ON ecriture_validee_piece
    FOR EACH ROW EXECUTE FUNCTION suivi_piece_portail_acceptee();
