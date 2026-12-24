-- File d'attente du dépôt par courriel et compteurs agrégés (L4, PR 14b-2a ; ADR 0044 amendement
-- du 2026-12-24, point 5 : « traitement en file » ; ADR 0022 ; menaces F10.1, F10.3, F3.4, F3.5).
--
-- **Pourquoi une file** (mesure et raisonnement : ADR 0044, amendement du 2026-12-24). Une réponse
-- 202 uniforme exige qu'**aucune durée ne dépende de l'adresse** (inconnue, vivante ou révoquée) :
-- après la signature et la fenêtre d'horodatage, le webhook **consigne le message brut** ici et
-- répond aussitôt ; l'analyse (`formats::courriel`) et le dépôt sont faits plus tard par un
-- travailleur. Le webhook ne cherche donc **même pas** l'adresse : il n'y a rien à égaliser.
--
-- **Cette table garde des corps de messages EN BASE** : c'est une exception **bornée et
-- transitoire** à l'ADR 0015 (« fichiers en base » écarté pour les pièces, qui sont dans le stockage
-- objet sous rétention), amendé dans la même PR. Le stockage objet des pièces est un WORM de dix ans :
-- inadéquat pour un message qui doit disparaître. Un message est supprimé dès qu'il est traité
-- (`DELETE` accordé à `sigma_courriel` sur cette seule table) ; `courriel_recu` n'en garde rien
-- (ADR 0042 point 6, amendé). **Écart avec Tryton**, qui garde le message brut sans limite de durée
-- (`modules/inbound_email/inbound_email.py:113-115`, `routes.py:53-58`) ; Odoo ne garde pas
-- l'original par défaut (`mail_thread.py:1439`, `save_original=False`), Dolibarr non plus.
--
-- **Une ligne n'est jamais insérable sans bornes** (la base les impose, quel que soit le code) :
-- 1. taille d'un corps : `taille <= 64 Mio` (colonne) ; les `Limites` et `SIGMA_COURRIEL_TAILLE_MAX`
--    (PR 14b-2b) restent **en dessous**, validées au chargement de la configuration ;
-- 2. vie : `expire_le` obligatoire, au plus 7 jours après la réception (colonne) ; la durée de
--    départ (24 heures) est un réglage d'instance posé par le code ;
-- 3. plafonds de lignes et d'octets, **globaux** (2 000 lignes, 2 Gio) et **par jeton présenté**
--    (20 lignes, 128 Mio), par déclencheur `BEFORE INSERT` : au-delà, l'insertion est refusée
--    (`SB011` : plafond global, `SB012` : plafond du jeton) et le webhook **répond tout de même
--    202**, sans consigner (message perdu, compteur `attente_pleine` ou `attente_jeton_plein`). Le
--    plafond **par jeton** ne protège que contre **un seul jeton** (une adresse, vraie ou
--    inventée) qui monopoliserait la file ; il ne protège **pas** contre un flot de jetons
--    **différents** : 100 jetons inventés suffisent à remplir les 2 000 lignes (le jeton consigné est
--    le jeton **présenté**, non une adresse validée : la ligne ne dit rien de l'existence de
--    l'adresse). **Risque résiduel, accepté et documenté** : tant que la purge n'existe pas, la file
--    peut se remplir et les dépôts légitimes sont alors perdus (202 sans consigner, compteur) ;
--    même après la purge, un flot de jetons inventés peut priver temporairement les dépôts légitimes.
--    Mitigations de la PR 14b-2b : purge à courte échéance et **limitation de débit par source**
--    (adresse du relais ou de l'émetteur) avant toute consignation. Les contrôles comptent la table sans verrou : en concurrence, le
--    dépassement est au plus le nombre d'insertions simultanées (taille du pool), jamais illimité.
--    Les réglages d'instance (14b-2b) restent **sous** ces bornes dures.
-- **La purge périodique** (messages dont `expire_le` est passé : trace `abandonne` dans
-- `courriel_recu` quand l'adresse se retrouve, compteur `abandon` sinon, puis suppression) est une
-- tâche d'instance de la **PR 14b-2b** : **la file n'est pas activée avant elle**. Cette
-- garantie tient **par absence de code seulement** : aucune route de webhook, aucun usage de
-- `sigma_courriel` ni de `courriel_attente` dans `crates/api/src`, et le rôle reste sans connexion
-- tant que `SIGMA_MDP_COURRIEL` est absent (test). **Condition de la PR 14b-2b** : elle livre la
-- purge **dans la même PR** que la route du webhook.
--
-- **Sauvegardes** : un corps transitoire peut subsister dans les sauvegardes et les WAL de la base
-- jusqu'à leur rotation (ADR 0013, points 1 et 3 ; effacement à la résiliation) : durée maximale
-- = rétention des sauvegardes (fixée en L9) ; documenté, non évité (loi 2008-12, art. 35
-- (article non vérifié sur le texte officiel) : durée nécessaire ; le corps n'est lu que par le travailleur et disparaît de la base active en quelques
-- minutes à 24 heures).
--
-- **Table d'instance** : à la réception, ni cabinet ni dossier ne sont connus (le jeton n'est
-- présenté que plus tard). Sous RLS : seule une transaction qui pose `sigma.travail = 'courriel'`
-- (le code du webhook et du travailleur du dépôt, sous le rôle `sigma_courriel`), sans cabinet en
-- contexte, voit et modifie ces lignes ; comme `tache` (`0400`, `sigma.travail = 'file'`) : le
-- réglage ne remplace pas le contrôle d'accès, il borne ce que la RLS ouvre à ce code.
--
-- Le jeton n'est présent que **haché** (`jeton_hache`, même empreinte que `adresse_depot`) ; les
-- verdicts sont ceux du relais, dans la partie signée de la requête (ADR 0044 point 3) ; l'empreinte
-- du corps est calculée à la réception (le rejeu d'une requête signée ne ressert pas deux fois la
-- file : `UNIQUE (jeton_hache, empreinte)`).
CREATE TABLE courriel_attente (
    id uuid PRIMARY KEY,
    recu_le timestamptz NOT NULL,
    -- Fin de vie obligatoire : au plus sept jours (la purge, PR 14b-2b, la fait respecter).
    expire_le timestamptz NOT NULL,
    jeton_hache bytea NOT NULL CHECK (octet_length(jeton_hache) = 32),
    spf text NOT NULL CHECK (spf IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dkim text NOT NULL CHECK (dkim IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dmarc text NOT NULL CHECK (dmarc IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    taille integer NOT NULL CHECK (taille > 0 AND taille <= 67108864),
    corps bytea NOT NULL,
    etat text NOT NULL DEFAULT 'en_attente' CHECK (etat IN ('en_attente', 'en_cours')),
    prochaine_tentative timestamptz NOT NULL,
    -- Bail d'un message pris : passé ce délai, un autre passage le reprend (arrêt du processus).
    reserve_jusqua timestamptz,
    -- Jeton de prise, tiré à chaque prise : seul le travailleur qui l'a tiré le termine ou le
    -- reporte (même principe que `tache`, `0400`).
    prise uuid,
    tentatives integer NOT NULL DEFAULT 0 CHECK (tentatives >= 0),
    CHECK (octet_length(corps) = taille),
    CHECK (expire_le > recu_le AND expire_le <= recu_le + interval '7 days'),
    CHECK ((etat = 'en_cours') = (reserve_jusqua IS NOT NULL)),
    CHECK ((etat = 'en_cours') = (prise IS NOT NULL)),
    UNIQUE (jeton_hache, empreinte)
);
CREATE INDEX courriel_attente_echeance ON courriel_attente (prochaine_tentative)
    WHERE etat = 'en_attente';
CREATE INDEX courriel_attente_expiration ON courriel_attente (expire_le);
CREATE INDEX courriel_attente_bail ON courriel_attente (reserve_jusqua) WHERE etat = 'en_cours';

ALTER TABLE courriel_attente ENABLE ROW LEVEL SECURITY;
ALTER TABLE courriel_attente FORCE ROW LEVEL SECURITY;
CREATE POLICY courriel_attente_travailleur ON courriel_attente
    FOR ALL
    USING (
        NULLIF(current_setting('sigma.cabinet', true), '') IS NULL
        AND current_setting('sigma.travail', true) = 'courriel'
    )
    WITH CHECK (
        NULLIF(current_setting('sigma.cabinet', true), '') IS NULL
        AND current_setting('sigma.travail', true) = 'courriel'
    );

-- Plafonds de la file, imposés par la base (voir l'en-tête). Fonction ordinaire (droits et RLS de
-- l'appelant, sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche fixé.
CREATE FUNCTION courriel_attente_plafonds() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    lignes bigint;
    octets bigint;
BEGIN
    SELECT count(*), COALESCE(sum(a.taille), 0) INTO lignes, octets
      FROM public.courriel_attente a WHERE a.jeton_hache = NEW.jeton_hache;
    IF lignes >= 20 OR octets + NEW.taille > 134217728 THEN
        RAISE EXCEPTION 'file du courriel : plafond du jeton présenté' USING ERRCODE = 'SB012';
    END IF;
    SELECT count(*), COALESCE(sum(a.taille), 0) INTO lignes, octets FROM public.courriel_attente a;
    IF lignes >= 2000 OR octets + NEW.taille > 2147483648 THEN
        RAISE EXCEPTION 'file du courriel : plafond global' USING ERRCODE = 'SB011';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION courriel_attente_plafonds() FROM PUBLIC;
CREATE TRIGGER courriel_attente_plafonds
    BEFORE INSERT ON courriel_attente
    FOR EACH ROW EXECUTE FUNCTION courriel_attente_plafonds();

-- Compteurs agrégés de l'instance, **sans aucune valeur du message ni de l'adresse** : une ligne
-- par heure (UTC) et par code. Ce qui ne se consigne pas ligne à ligne (adresse inconnue, requête
-- signée mais mal formée, plafond de traces atteint, rejeu) n'a qu'un compteur (ADR 0044 point 5 :
-- « celui qui connaît une adresse fermée ne fait pas grossir la table »). Les codes
-- `secret_courant` et `secret_precedent` comptent les signatures **valides** par secret, pour
-- vérifier qu'un relais n'utilise plus l'ancien avant de le retirer (rotation, ADR 0044 point 4).
-- Croissance bornée : (heures × codes), jamais fonction du trafic. Sous RLS comme la file.
CREATE TABLE courriel_compteur (
    heure timestamptz NOT NULL CHECK (heure = date_trunc('hour', heure, 'UTC')),
    code text NOT NULL CHECK (code IN (
        'secret_courant', 'secret_precedent', 'destinataire_invalide', 'verdict_invalide',
        'adresse_inconnue', 'trace_plafonnee', 'rejeu', 'attente_pleine', 'attente_jeton_plein',
        'abandon'
    )),
    nombre bigint NOT NULL CHECK (nombre >= 1),
    PRIMARY KEY (heure, code)
);

ALTER TABLE courriel_compteur ENABLE ROW LEVEL SECURITY;
ALTER TABLE courriel_compteur FORCE ROW LEVEL SECURITY;
CREATE POLICY courriel_compteur_travailleur ON courriel_compteur
    FOR ALL
    USING (
        NULLIF(current_setting('sigma.cabinet', true), '') IS NULL
        AND current_setting('sigma.travail', true) = 'courriel'
    )
    WITH CHECK (
        NULLIF(current_setting('sigma.cabinet', true), '') IS NULL
        AND current_setting('sigma.travail', true) = 'courriel'
    );
