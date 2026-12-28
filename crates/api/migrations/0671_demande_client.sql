-- Demandes du cabinet au client : demande groupée de « mouvements à justifier » ou question libre
-- (L4, PR 13b-1 ; spec §9.6, §19 et §20 ; ADR 0042 point 3 ; plan L4-28, A'8).
--
-- Moteurs de référence (ouverts le 2026-12-28) : **aucun** n'a de demande de justification faite à un
-- client. Odoo n'offre au portail que la lecture des factures du client (règle d'enregistrement,
-- `odoo/addons/account/security/account_security.xml:247-258`, `account/controllers/portal.py:52-66`) ;
-- OCA `account_reconcile_oca` ne porte qu'un drapeau interne « à vérifier » sur l'écriture
-- (`account_reconcile_oca/models/account_bank_statement_line.py:1241-1243`) ; Dolibarr `webportal`
-- liste des documents et des tickets du tiers sans demande du cabinet (`htdocs/webportal/controllers/`) ;
-- Tryton n'a pas de portail au-delà de l'identité (`modules/web_user/user.py`). **Choix Sigma** :
-- la forme ci-dessous, bornée par la spec §9.6 (« demande groupée au client via le portail ; réponse
-- par pièce ou par texte libre »).
--
-- Trois tables, **ajout seul** (ni UPDATE ni DELETE, aucune pour le rôle IA) :
--   `demande_client`         une demande, adressée à UN client affecté au dossier (« les demandes qui
--                            le concernent », spec §19) : un autre client du même dossier ne la lit pas ;
--   `demande_client_ligne`   ses lignes « à justifier » (statut `a_justifier` de L3, `docs/lots/L3.md:56` : dernière proposition sur le compte d'attente ; Odoo juge sur le résiduel du compte d'attente, `account_bank_statement_line.py:291-308` : écart assumé, ADR 0042) : **instantané** (date, montant, devise,
--                            libellé nettoyé et borné) copié de `ligne_releve` à la création. Le rôle du
--                            portail ne lit donc **jamais** `ligne_releve` (ni solde, ni référence, ni
--                            tiers, ni compte de trésorerie, ni identifiant de transaction) ; la clé
--                            étrangère composite garantit que la ligne est du même dossier ;
--   `demande_client_cloture` fin de vie d'une demande (une seule ligne) : `annulee` par le cabinet ;
--                            `repondue` est réservé à la suite (PR 13b-2).
--
-- L'identifiant du client est répété sur les trois tables (clé étrangère composite vers la demande) :
-- la politique de ligne du rôle du portail est la même partout (`utilisateur_id = sigma.utilisateur`,
-- liste `propre_au_client` du catalogue), sans sous-requête.
CREATE TABLE demande_client (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    role text NOT NULL DEFAULT 'client' CHECK (role = 'client'),
    nature text NOT NULL CHECK (nature IN ('mouvements', 'question')),
    -- Texte du cabinet destiné au client (donnée, affichée comme du texte) : sans caractère de
    -- contrôle, de format ni bidirectionnel. Obligatoire pour une question.
    message text CHECK (
        octet_length(message) BETWEEN 1 AND 2000
        AND message !~ '[[:cntrl:]]'
        AND message !~ '[\u00AD\u061C\u200B-\u200F\u2028-\u202E\u2060-\u2064\u2066-\u206F\uFEFF]'
        AND length(btrim(message)) > 0
    ),
    cree_le timestamptz NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    -- Idempotence de la création (même motif que `depot_portail`, `0662`) : clé tirée par l'appelant,
    -- valable pour **un** auteur et un dossier ; `empreinte` = SHA-256 du contenu demandé (client,
    -- nature, message, lignes dans l'ordre). Rejouer la même clé avec le même contenu rend la
    -- demande déjà créée ; avec un autre contenu, 409.
    cle uuid NOT NULL,
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, id, utilisateur_id),
    UNIQUE (cabinet_id, dossier_id, cree_par, cle),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    -- Le destinataire est un client du cabinet (le rôle est figé, `0660`) ; son affectation au
    -- dossier est vérifiée par la requête qui crée la demande et relue à chaque lecture du client.
    FOREIGN KEY (cabinet_id, utilisateur_id, role)
        REFERENCES appartenance (cabinet_id, utilisateur_id, role),
    CHECK (nature <> 'question' OR message IS NOT NULL)
);
CREATE INDEX demande_client_client
    ON demande_client (cabinet_id, dossier_id, utilisateur_id, cree_le DESC, id DESC);

CREATE TABLE demande_client_ligne (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    demande_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    rang smallint NOT NULL CHECK (rang >= 1),
    ligne_releve_id uuid NOT NULL,
    -- Instantané de ce que le client voit : le minimum pour reconnaître le mouvement.
    date date NOT NULL,
    montant numeric NOT NULL CHECK (montant <> 0 AND abs(montant) < 100000000000000000000),
    devise text CHECK (devise ~ '^[A-Z]{3}$'),
    libelle text NOT NULL CHECK (
        char_length(libelle) BETWEEN 1 AND 200
        AND libelle !~ '[[:cntrl:]]'
        AND libelle !~ '[\u00AD\u061C\u200B-\u200F\u2028-\u202E\u2060-\u2064\u2066-\u206F\uFEFF]'
    ),
    PRIMARY KEY (cabinet_id, dossier_id, demande_id, rang),
    UNIQUE (cabinet_id, dossier_id, demande_id, ligne_releve_id),
    FOREIGN KEY (cabinet_id, dossier_id, demande_id, utilisateur_id)
        REFERENCES demande_client (cabinet_id, dossier_id, id, utilisateur_id),
    FOREIGN KEY (cabinet_id, dossier_id, ligne_releve_id)
        REFERENCES ligne_releve (cabinet_id, dossier_id, id)
);
-- « Cette ligne est-elle déjà demandée ? » (une ligne n'est demandée qu'une fois à la fois).
CREATE INDEX demande_client_ligne_releve
    ON demande_client_ligne (cabinet_id, dossier_id, ligne_releve_id);

-- Demande figée : les lignes d'une demande ne s'ajoutent qu'**à sa création**, dans la même
-- transaction que la demande (comme les liens de dépôt figés, `0667`) ; une fois la demande hors de
-- cet état, aucune ligne n'est ajoutée, modifiée ni supprimée, même par un rôle qui aurait le droit
-- d'écrire la table. Une demande close n'accepte jamais de ligne.
CREATE FUNCTION demande_client_ligne_figee() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        RAISE EXCEPTION 'demande au client : les lignes sont figées'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM public.demande_client d
                    WHERE d.cabinet_id = NEW.cabinet_id AND d.dossier_id = NEW.dossier_id
                      AND d.id = NEW.demande_id
                      AND d.xmin = pg_catalog.pg_current_xact_id()::pg_catalog.xid) THEN
        RAISE EXCEPTION 'demande au client : lignes ajoutées hors de la création de la demande'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION demande_client_ligne_figee() FROM PUBLIC;
CREATE TRIGGER demande_client_ligne_figee
    BEFORE INSERT OR UPDATE OR DELETE ON demande_client_ligne
    FOR EACH ROW EXECUTE FUNCTION demande_client_ligne_figee();

CREATE TABLE demande_client_cloture (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    demande_id uuid NOT NULL,
    utilisateur_id uuid NOT NULL,
    motif text NOT NULL CHECK (motif IN ('annulee', 'repondue')),
    cree_le timestamptz NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    PRIMARY KEY (cabinet_id, dossier_id, demande_id),
    FOREIGN KEY (cabinet_id, dossier_id, demande_id, utilisateur_id)
        REFERENCES demande_client (cabinet_id, dossier_id, id, utilisateur_id)
);

ALTER TABLE demande_client ENABLE ROW LEVEL SECURITY;
ALTER TABLE demande_client FORCE ROW LEVEL SECURITY;
ALTER TABLE demande_client_ligne ENABLE ROW LEVEL SECURITY;
ALTER TABLE demande_client_ligne FORCE ROW LEVEL SECURITY;
ALTER TABLE demande_client_cloture ENABLE ROW LEVEL SECURITY;
ALTER TABLE demande_client_cloture FORCE ROW LEVEL SECURITY;

-- Cabinet ET dossier du contexte ; pour le rôle du portail, une condition de plus : le client ne lit
-- que ce qui lui est adressé (même technique que `0669` et `0670` : ni politique `TO rôle`, ni
-- politique restrictive, que le catalogue interdit, ADR 0011).
CREATE POLICY demande_client_tenant ON demande_client
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );
CREATE POLICY demande_client_ligne_tenant ON demande_client_ligne
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );
CREATE POLICY demande_client_cloture_tenant ON demande_client_cloture
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
        AND (current_user <> 'sigma_portail'
             OR utilisateur_id = NULLIF(current_setting('sigma.utilisateur', true), '')::uuid)
    );

-- Le cabinet crée et annule (ajout seul) ; le client lit ce qui lui est adressé (la réponse est la
-- PR 13b-2), **colonne par colonne**, comme `0670` : jamais l'auteur au cabinet, la clé
-- d'idempotence, l'empreinte ni, sur les lignes, l'identifiant de la ligne de relevé ; sur la
-- clôture, seule l'existence compte. Aucun droit pour `sigma_ia` ni `sigma_courriel`.
GRANT SELECT, INSERT ON demande_client, demande_client_ligne, demande_client_cloture
    TO sigma_application;
GRANT SELECT (cabinet_id, dossier_id, id, utilisateur_id, nature, message, cree_le)
    ON demande_client TO sigma_portail;
GRANT SELECT (cabinet_id, dossier_id, demande_id, utilisateur_id, rang, date, montant, devise,
              libelle)
    ON demande_client_ligne TO sigma_portail;
GRANT SELECT (cabinet_id, dossier_id, demande_id, utilisateur_id)
    ON demande_client_cloture TO sigma_portail;
