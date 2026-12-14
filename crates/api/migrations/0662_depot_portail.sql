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
--
-- Liens figés par la base (et non par le seul code) : le déposant est un **client** (clé étrangère
-- composite vers l'appartenance, rôle `client` fixé, `0660`) ; la pièce est **de source `portail`
-- et déposée par ce même client** (clé étrangère composite vers `piece`, qui porte aussi la
-- source et le déposant). Un client ne peut donc ni inscrire au registre la pièce du cabinet ou
-- d'un autre client, ni se faire passer pour un autre : l'isolation entre deux clients d'un même
-- dossier ne repose pas que sur le filtre des requêtes.
ALTER TABLE piece ADD CONSTRAINT piece_source_deposant_unique
    UNIQUE (cabinet_id, dossier_id, id, source, deposee_par);

CREATE TABLE depot_portail (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    role text NOT NULL DEFAULT 'client' CHECK (role = 'client'),
    source text NOT NULL DEFAULT 'portail' CHECK (source = 'portail'),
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
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, source, utilisateur_id)
        REFERENCES piece (cabinet_id, dossier_id, id, source, deposee_par),
    FOREIGN KEY (cabinet_id, utilisateur_id, role)
        REFERENCES appartenance (cabinet_id, utilisateur_id, role),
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

-- Le statut dit toujours le vrai état de la pièce, quel que soit l'auteur de l'insertion (le rôle
-- applicatif a `INSERT` : sans ce garde, le cabinet pourrait écrire `acceptee` sans écriture
-- validée liée, ou `refusee` sur une pièce non écartée, et `ON CONFLICT DO NOTHING` du
-- déclencheur d'acceptation garderait la ligne contradictoire). `acceptee` : la pièce est liée à
-- une écriture validée et n'est pas écartée ; `refusee` : la pièce est écartée et n'est liée à
-- aucune écriture validée (`0352` interdit déjà d'écarter une pièce liée).
CREATE FUNCTION suivi_piece_portail_coherent() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    ecartee boolean;
    liee boolean;
BEGIN
    SELECT p.ecartee_le IS NOT NULL INTO ecartee FROM public.piece p
     WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
       AND p.id = NEW.piece_id AND p.source = 'portail';
    liee := EXISTS (SELECT 1 FROM public.ecriture_validee_piece l
                     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
                       AND l.piece_id = NEW.piece_id);
    IF ecartee IS NULL
       OR (NEW.statut = 'acceptee' AND (ecartee OR NOT liee))
       OR (NEW.statut = 'refusee' AND (NOT ecartee OR liee)) THEN
        RAISE EXCEPTION 'le suivi ne dit pas l''état réel de la pièce' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION suivi_piece_portail_coherent() FROM PUBLIC;
CREATE TRIGGER suivi_piece_portail_coherent
    BEFORE INSERT ON suivi_piece_portail
    FOR EACH ROW EXECUTE FUNCTION suivi_piece_portail_coherent();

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
                  AND p.id = NEW.piece_id AND p.source = 'portail'
                  AND p.ecartee_le IS NULL) THEN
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
