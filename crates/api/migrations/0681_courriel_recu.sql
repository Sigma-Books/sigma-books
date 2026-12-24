-- Courriels reçus et verdict par pièce (L4, PR 14b-2a ; ADR 0044 amendement du 2026-12-23, points
-- 5, 7 et 8 ; ADR 0042 point 6 ; menaces F10.1 à F10.5, F3.4, F3.5). Plage L4 `0680`–`0689`.
--
-- `courriel_recu` : une ligne par courriel **reçu sur une adresse de dépôt connue** (empreinte,
-- verdicts du relais, issue), **sans corps, sans objet, sans autre en-tête**. Ajout seul : ni
-- UPDATE ni DELETE, pour personne. Le rôle `sigma_courriel` (`0684`) l'écrit et la relit (plafonds
-- et rejeu) ; le rôle applicatif n'y a aucun droit en 14b-2a (la file de validation en demandera
-- au besoin, PR suivante).
--
-- **Rejeu** (ADR 0044 point 7) : `UNIQUE (cabinet, dossier, adresse, empreinte)`. L'empreinte
-- couvre tout le message, `Message-ID` compris : « (`Message-ID`, empreinte) unique » et « empreinte
-- unique » sont la même contrainte ; le `Message-ID`, que l'expéditeur choisit, n'est **jamais** une
-- clé seule (il ne ferait écarter un vrai courriel que par collision voulue). Il n'est gardé que
-- haché (`identifiant_hache`), indicatif. Un message sans empreinte (adresse révoquée : rien du
-- message n'est lu) n'entre pas dans l'unicité.
--
-- **Issues** : `depose` (au moins une pièce déposée), `sans_piece` (aucune pièce admissible :
-- tout écarté ou doublon), `refus_analyseur` (borne de `formats::courriel::Refus`, `refus`),
-- `verdict_rejete` (SPF, DKIM ou DMARC en échec, réglage d'instance « rejeter » : non déposé, verdict
-- **stocké**, ADR 0042 point 6), `quota` (plafond de dépôt, F3.4), `adresse_revoquee` (adresse
-- fermée : rien du message, ADR 0044 point 5), `abandonne` (message mis en file puis **jamais
-- traité** : le motif `motif_abandon` dit pourquoi — `expire` (délai de la file dépassé),
-- `tentatives` (tentatives épuisées), `illisible` (message qui ne s'analyse pas), `plafond` (plafond
-- du dossier atteint à la reprise) —, pour qu'un 202 déjà rendu ne laisse pas une perte silencieuse
-- sans trace : l'empreinte du message y est, rien d'autre). Une adresse **inconnue** n'a, elle, que
-- le compteur `abandon` (aucun dossier où écrire). Le code de refus, le motif et l'issue sont des
-- listes fermées : aucune valeur du message n'est copiée.
--
-- **Expéditeur** : adresse `From` normalisée (liste blanche ASCII de `formats::courriel`),
-- **indicative**, jamais une authentification ni une autorisation (ADR 0044 point 6). Gardée pour
-- les plafonds par expéditeur (F10.4) et la file de validation (« marquage de l'expéditeur »,
-- ADR 0042 point 6) ; **jamais** à l'audit ni dans un journal. Donnée personnelle (loi 2008-12 du
-- Sénégal, art. 35 (article non vérifié sur le texte officiel) : conservation limitée à la durée
-- nécessaire) : **durée par défaut = celle de
-- la pièce** (paquet du pays, ADR 0030 point 5), colonne **nullable** ; voie d'anonymisation :
-- `UPDATE courriel_recu SET expediteur = NULL` par un **rôle de maintenance** (aucun rôle de
-- l'application n'a ce droit : la table est en ajout seul), à l'échéance ; modalités : décision
-- Q19 (conservation des courriels reçus, plan L4).
--
-- **Marque** : un courriel dont l'authentification du relais échoue (règle de l'instance) est
-- déposé **marqué** (la file de validation l'affiche) ou rejeté, selon le réglage d'instance.
--
-- `courriel_recu_piece` : une ligne par **partie** du message (pièce déposée, doublon, partie
-- écartée), rang unique dans le message (le rang de `formats::courriel`). Nom assaini (libellé,
-- jamais un chemin) et empreinte propre de la pièce : clé d'idempotence = (courriel, rang) et
-- l'empreinte de la pièce. Une pièce déposée par ce chemin a toujours sa ligne (vérifié à la
-- validation de la transaction, `0683`), comme `depot_portail` pour le portail.
--
-- Moteurs de référence (ouverts le 2026-12-24). Tryton : le message **brut entier** est gardé
-- sans limite de durée dans `inbound.email.data` (`modules/inbound_email/inbound_email.py:113-115`,
-- `routes.py:53-58`) et traité dans la requête ; une pièce jointe devient un document enfant, son
-- nom nettoyé des seuls caractères interdits (`modules/document_incoming/document.py:192-224`).
-- Odoo : refus du doublon sur le **seul** `Message-ID`, avec un verrou consultatif **non bloquant**
-- (`pg_try_advisory_xact_lock`) : une livraison concurrente du même identifiant est **ignorée comme
-- doublon**, non sérialisée (`odoo/addons/mail/models/mail_thread.py:1482-1494`) ; une pièce est
-- toute partie avec un nom de fichier ou une disposition « attachment » (`:1670`, `:1681-1696`).
-- Aucun des deux ne garde de verdict par pièce, d'empreinte de message ni de plafond, et Sigma
-- **ne garde pas le message** (ADR 0042 point 6, amendé : seulement transitoire en file) : tout
-- cela est un choix Sigma (menaces F10.1 à F10.5, F3.4). L'unicité en base remplace le verrou
-- d'Odoo (même effet pour la livraison concurrente : une seule ligne, sans fenêtre).
--
-- **Bornes dures de la base** (valeurs maximales des réglages d'instance : le chargement de la
-- configuration, PR 14b-2b, **refuse** tout réglage au-dessus, afin qu'un réglage plus haut ne
-- produise jamais une violation de contrainte en production) : 1 000 parties par message (`rang`,
-- `pieces_deposees`, `pieces_ecartees` ; `Limites::parties` et `pieces` ≤ 1 000) et 255 octets
-- de nom (`Limites::longueur_nom` ≤ 255, comme `piece.nom_origine`, `0300`).

CREATE TABLE courriel_recu (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    adresse_id uuid NOT NULL,
    recu_le timestamptz NOT NULL,
    issue text NOT NULL CHECK (issue IN (
        'depose', 'sans_piece', 'refus_analyseur', 'verdict_rejete', 'quota', 'adresse_revoquee',
        'abandonne'
    )),
    motif_abandon text CHECK (motif_abandon IN ('plafond', 'expire', 'illisible', 'tentatives')),
    refus text CHECK (refus IN (
        'vide', 'trop_grand', 'entetes_trop_gros', 'trop_profond', 'trop_de_parties',
        'trop_de_pieces', 'piece_trop_grande', 'pieces_trop_grandes'
    )),
    empreinte bytea CHECK (octet_length(empreinte) = 32),
    identifiant_hache bytea CHECK (octet_length(identifiant_hache) = 32),
    expediteur text CHECK (octet_length(expediteur) BETWEEN 3 AND 254 AND expediteur ~ '^[!-~]+$'),
    spf text NOT NULL CHECK (spf IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dkim text NOT NULL CHECK (dkim IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    dmarc text NOT NULL CHECK (dmarc IN ('pass', 'fail', 'none', 'neutral', 'temperror', 'permerror')),
    marque boolean NOT NULL DEFAULT false,
    pieces_deposees integer NOT NULL DEFAULT 0 CHECK (pieces_deposees BETWEEN 0 AND 1000),
    pieces_ecartees integer NOT NULL DEFAULT 0 CHECK (pieces_ecartees BETWEEN 0 AND 1000),
    PRIMARY KEY (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, adresse_id)
        REFERENCES adresse_depot (cabinet_id, dossier_id, id),
    CHECK ((issue = 'refus_analyseur') = (refus IS NOT NULL)),
    CHECK ((issue = 'abandonne') = (motif_abandon IS NOT NULL)),
    CHECK ((issue = 'depose') = (pieces_deposees > 0)),
    -- Adresse fermée : rien du message n'est lu, rien n'en est gardé.
    CHECK ((issue = 'adresse_revoquee') = (empreinte IS NULL)),
    CHECK (issue <> 'adresse_revoquee'
           OR (identifiant_hache IS NULL AND expediteur IS NULL AND NOT marque
               AND pieces_deposees = 0 AND pieces_ecartees = 0)),
    -- Un message abandonné n'a jamais été lu : seule l'empreinte (calculée à la réception) reste.
    CHECK (issue <> 'abandonne'
           OR (empreinte IS NOT NULL AND identifiant_hache IS NULL AND expediteur IS NULL
               AND NOT marque AND pieces_deposees = 0 AND pieces_ecartees = 0)),
    -- Un refus de l'analyseur n'a lu aucune partie : ni expéditeur, ni identifiant, ni pièce.
    CHECK (issue <> 'refus_analyseur'
           OR (identifiant_hache IS NULL AND expediteur IS NULL
               AND pieces_deposees = 0 AND pieces_ecartees = 0)),
    CHECK (NOT marque OR issue IN ('depose', 'sans_piece', 'verdict_rejete'))
);
-- Rejeu : une seule ligne par message reçu sur une adresse (voir l'en-tête).
-- Un message abandonné n'entre pas dans l'unicité : sa relivraison par le relais est un nouvel essai,
-- non un rejeu.
CREATE UNIQUE INDEX courriel_recu_rejeu
    ON courriel_recu (cabinet_id, dossier_id, adresse_id, empreinte)
    WHERE empreinte IS NOT NULL AND issue <> 'abandonne';
-- Plafonds (F3.4) par adresse et par dossier, sur une fenêtre de temps.
CREATE INDEX courriel_recu_adresse ON courriel_recu (cabinet_id, dossier_id, adresse_id, recu_le);
CREATE INDEX courriel_recu_dossier ON courriel_recu (cabinet_id, dossier_id, recu_le);
CREATE INDEX courriel_recu_expediteur ON courriel_recu (cabinet_id, dossier_id, expediteur, recu_le)
    WHERE expediteur IS NOT NULL;

ALTER TABLE courriel_recu ENABLE ROW LEVEL SECURITY;
ALTER TABLE courriel_recu FORCE ROW LEVEL SECURITY;
CREATE POLICY courriel_recu_tenant ON courriel_recu
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

CREATE TABLE courriel_recu_piece (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    courriel_id uuid NOT NULL,
    rang integer NOT NULL CHECK (rang BETWEEN 1 AND 1000),
    verdict text NOT NULL CHECK (verdict IN ('deposee', 'doublon', 'ecartee')),
    -- Motif de l'écart (liste de `formats::courriel::Motif`) : seulement pour une partie écartée.
    motif text CHECK (motif IN (
        'type_non_admis', 'codage_inconnu', 'illisible', 'en_ligne_trop_grande', 'en_ligne_plafond'
    )),
    -- Nom assaini par l'analyseur : un libellé (jamais un chemin), donnée non fiable.
    nom text CHECK (
        octet_length(nom) BETWEEN 1 AND 255 AND nom !~ '[[:cntrl:]]'
    ),
    -- Pièce reconnue par sa signature : empreinte propre et type réel.
    empreinte bytea CHECK (octet_length(empreinte) = 32),
    type_contenu text CHECK (type_contenu IN ('application/pdf', 'image/jpeg', 'image/png')),
    taille bigint CHECK (taille > 0),
    en_ligne boolean NOT NULL DEFAULT false,
    piece_id uuid,
    -- Liens figés vers la pièce : source `courriel` et déposant (l'utilisateur technique).
    source text CHECK (source = 'courriel'),
    deposee_par uuid,
    -- Pour un doublon : la pièce de ce même dossier déjà reçue par courriel (jamais d'un autre).
    doublon_de uuid,
    PRIMARY KEY (cabinet_id, dossier_id, courriel_id, rang),
    FOREIGN KEY (cabinet_id, dossier_id, courriel_id)
        REFERENCES courriel_recu (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, source, deposee_par)
        REFERENCES piece (cabinet_id, dossier_id, id, source, deposee_par),
    FOREIGN KEY (cabinet_id, dossier_id, doublon_de) REFERENCES piece (cabinet_id, dossier_id, id),
    UNIQUE (cabinet_id, dossier_id, piece_id),
    CHECK ((verdict = 'ecartee') = (motif IS NOT NULL)),
    CHECK ((verdict = 'deposee') = (piece_id IS NOT NULL)),
    CHECK ((piece_id IS NULL) = (source IS NULL) AND (piece_id IS NULL) = (deposee_par IS NULL)),
    CHECK ((verdict = 'doublon') = (doublon_de IS NOT NULL)),
    -- Une pièce lue (déposée ou doublon) a son empreinte, son type et sa taille ; une partie
    -- écartée peut ne pas avoir été lue jusqu'au bout : rien n'est alors affirmé.
    CHECK (verdict = 'ecartee' OR (empreinte IS NOT NULL AND type_contenu IS NOT NULL
                                   AND taille IS NOT NULL))
);
-- Doublon parmi les pièces reçues par courriel dans le dossier (jamais d'un autre dossier).
CREATE INDEX courriel_recu_piece_empreinte
    ON courriel_recu_piece (cabinet_id, dossier_id, empreinte) WHERE verdict = 'deposee';

ALTER TABLE courriel_recu_piece ENABLE ROW LEVEL SECURITY;
ALTER TABLE courriel_recu_piece FORCE ROW LEVEL SECURITY;
CREATE POLICY courriel_recu_piece_tenant ON courriel_recu_piece
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
