-- Adresse de dépôt par courriel d'un dossier (L4, PR 14b-1 ; ADR 0042 point 6, ADR 0044
-- amendement du 2026-12-23 ; menaces F10.1, F10.4). Plage L4 `0680`–`0689`.
--
-- Une adresse **unique, non devinable** par dossier : la partie locale est un jeton de 160 bits
-- d'aléa (32 caractères base32), tiré par `api`, **affiché une seule fois** à l'administrateur et
-- jamais stocké : seule son empreinte SHA-256 (avec séparation de domaine) l'est, comme les liens
-- d'invitation (`lien_acces`, `0102`). Le rôle applicatif **n'a pas le droit de lire** cette
-- empreinte (`GRANT SELECT` colonne par colonne ci-dessous) : l'écrire suffit à émettre une
-- adresse. Le webhook (PR 14b-2, ADR 0044 point 6) ne la lira pas non plus : son rôle propre
-- la **présente** à une politique de ligne « porteur » (modèle `lien_acces_porteur`, `0102`) et
-- ne voit que `cabinet_id`, `dossier_id`, `id` et `revoquee_le`.
--
-- Une seule adresse **vivante** par dossier (index partiel). La régénération ne supprime rien :
-- elle ferme l'ancienne (`revoquee_le`, `motif_revocation = 'regeneree'`) et en ouvre une neuve ;
-- la révocation seule ferme sans remplacer. Une adresse fermée ne se rouvre jamais (déclencheur) :
-- l'adresse divulguée (F10.4) reste donc morte, et l'historique des adresses reste lisible.
--
-- Table « C » du plan (configuration journalisée) : le rôle applicatif a `SELECT`, `INSERT` et
-- l'`UPDATE` des **trois** seules colonnes de révocation, jamais `DELETE`. Chaque émission et
-- chaque révocation est inscrite à l'audit chaîné du dossier par la route (identifiants et motif,
-- jamais l'adresse ni son empreinte).
--
-- Moteurs de référence (ouverts le 2026-12-23). Tryton : l'identifiant d'une boîte est un
-- `uuid4` posé par un bouton, que l'on peut remplacer ou effacer (`inbound_email/inbound_email.py:
-- 64-72`), et il **est stocké en clair** et visible dans l'URL (`:52-62`) ; la régénération y est
-- une réécriture sans historique. Odoo : l'alias est un **nom** choisi par l'utilisateur, unique
-- par domaine (`mail/models/mail_alias.py:96`), non secret ; l'accès tient à `alias_contact`
-- (tous, partenaires, abonnés), pas à un jeton. Ni l'un ni l'autre ne hache ni ne borne la durée
-- de vie : ces trois points (jeton à haute entropie, empreinte seule, fermeture sans suppression)
-- sont des choix Sigma pour la menace F10.4.

CREATE TABLE adresse_depot (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    jeton_hache bytea NOT NULL CHECK (length(jeton_hache) = 32),
    cree_le timestamptz NOT NULL,
    cree_par uuid NOT NULL REFERENCES utilisateur (id),
    revoquee_le timestamptz,
    revoquee_par uuid REFERENCES utilisateur (id),
    motif_revocation text CHECK (motif_revocation IN ('regeneree', 'revoquee')),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    CHECK ((revoquee_le IS NULL) = (revoquee_par IS NULL)),
    CHECK ((revoquee_le IS NULL) = (motif_revocation IS NULL)),
    CHECK (revoquee_le IS NULL OR revoquee_le >= cree_le)
);
-- Un jeton ne désigne qu'une adresse, dans toute l'instance : la recherche du webhook se fait par
-- l'empreinte, sans cabinet ni dossier connus (PR 14b-2). Le jeton tiré est aléatoire sur 160
-- bits : une collision entre cabinets n'a aucune réalité, et l'index ne dit rien d'un autre tenant.
CREATE UNIQUE INDEX adresse_depot_jeton ON adresse_depot (jeton_hache);
-- Une seule adresse vivante par dossier.
CREATE UNIQUE INDEX adresse_depot_vivante ON adresse_depot (cabinet_id, dossier_id)
    WHERE revoquee_le IS NULL;

ALTER TABLE adresse_depot ENABLE ROW LEVEL SECURITY;
ALTER TABLE adresse_depot FORCE ROW LEVEL SECURITY;
CREATE POLICY adresse_depot_tenant ON adresse_depot
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Seule la fermeture d'une adresse vivante est une modification : identité, empreinte et
-- création sont figées, et une adresse fermée ne se modifie plus. La liste de colonnes du `GRANT`
-- ne couvre déjà que la révocation ; ce déclencheur est la seconde barrière (propriétaire de la
-- base, droit accordé plus tard par erreur). Fonction ordinaire (droits et RLS de l'appelant,
-- sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé.
CREATE FUNCTION adresse_depot_revocation_seule() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF OLD.revoquee_le IS NOT NULL THEN
        RAISE EXCEPTION 'adresse de dépôt déjà fermée' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.cabinet_id, NEW.dossier_id, NEW.id, NEW.jeton_hache, NEW.cree_le, NEW.cree_par)
       IS DISTINCT FROM
       (OLD.cabinet_id, OLD.dossier_id, OLD.id, OLD.jeton_hache, OLD.cree_le, OLD.cree_par) THEN
        RAISE EXCEPTION 'adresse de dépôt immuable hors révocation' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.revoquee_le IS NULL THEN
        RAISE EXCEPTION 'une adresse de dépôt ne se rouvre pas' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION adresse_depot_revocation_seule() FROM PUBLIC;
CREATE TRIGGER adresse_depot_revocation_seule
    BEFORE UPDATE ON adresse_depot
    FOR EACH ROW EXECUTE FUNCTION adresse_depot_revocation_seule();

-- Le cabinet émet (INSERT) et ferme (UPDATE des trois colonnes de révocation) ; jamais DELETE.
-- Lecture **sans** l'empreinte : le code applicatif n'a aucune raison de la relire, et une
-- injection SQL dans une route du cabinet ne livrerait aucune empreinte (défense en profondeur).
GRANT SELECT (cabinet_id, dossier_id, id, cree_le, cree_par, revoquee_le, revoquee_par,
              motif_revocation) ON adresse_depot TO sigma_application;
GRANT INSERT ON adresse_depot TO sigma_application;
GRANT UPDATE (revoquee_le, revoquee_par, motif_revocation) ON adresse_depot TO sigma_application;
