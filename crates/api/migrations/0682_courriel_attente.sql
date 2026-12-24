-- File d'attente du dépôt par courriel et compteurs agrégés (L4, PR 14b-2a ; ADR 0044 amendement
-- du 2026-12-24, point 5 : « traitement en file » ; ADR 0022 ; menaces F10.1, F10.3, F3.5).
--
-- **Pourquoi une file** (mesure et raisonnement : ADR 0044, amendement du 2026-12-24). Une réponse
-- 202 uniforme exige qu'**aucune durée ne dépende de l'adresse** (inconnue, vivante ou révoquée) :
-- après la signature et la fenêtre d'horodatage, le webhook **consigne le message brut** ici et
-- répond aussitôt ; l'analyse (`formats::courriel`) et le dépôt sont faits plus tard par un
-- travailleur. Le webhook ne cherche donc **même pas** l'adresse : il n'y a rien à égaliser.
--
-- Cette table est **transitoire** : une ligne ne vit que le temps du traitement (puis elle est
-- supprimée : `DELETE` accordé à `sigma_courriel` sur cette seule table), ou jusqu'à l'abandon après
-- les tentatives et le délai d'instance (compteur `abandon`). Le corps brut n'est **jamais** copié
-- ailleurs : `courriel_recu` n'en garde rien (ADR 0042 point 6). C'est un écart assumé avec les
-- moteurs de référence, qui gardent le message sans limite de durée (Tryton `inbound.email.data`,
-- `modules/inbound_email/inbound_email.py:113-115`, `routes.py:53-58`). Les octets en attente sont
-- plafonnés (réglage d'instance) : au-delà, le webhook répond 503 (erreur transitoire, le relais
-- réessaie), quelle que soit l'adresse.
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
    jeton_hache bytea NOT NULL CHECK (octet_length(jeton_hache) = 32),
    spf text NOT NULL CHECK (spf IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dkim text NOT NULL CHECK (dkim IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dmarc text NOT NULL CHECK (dmarc IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    empreinte bytea NOT NULL CHECK (octet_length(empreinte) = 32),
    taille integer NOT NULL CHECK (taille > 0),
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
    CHECK ((etat = 'en_cours') = (reserve_jusqua IS NOT NULL)),
    CHECK ((etat = 'en_cours') = (prise IS NOT NULL)),
    UNIQUE (jeton_hache, empreinte)
);
CREATE INDEX courriel_attente_echeance ON courriel_attente (prochaine_tentative)
    WHERE etat = 'en_attente';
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
        'adresse_inconnue', 'trace_plafonnee', 'rejeu', 'attente_pleine', 'abandon'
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
