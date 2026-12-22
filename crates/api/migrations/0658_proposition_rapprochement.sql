-- Propositions de rapprochement d'un mouvement avec un engagement (L4, PR 12b-2 ; spec §9.4 et
-- §10.1 ; plan L4 « Modèle de données », D6, C18 ; ADR 0037 point 2).
--
-- **Donnée dérivée sans effet comptable** (règle absolue 6, lecture C18) : écrite par l'acteur IA
-- sous `sigma_ia` en **ajout seul**, dans la transaction qui fait passer la pièce de `extraite` à
-- `proposee`. Elle dit : « ce mouvement paraît régler cet engagement, à ce niveau, pour ce
-- montant ». **Aucun lettrage, aucun pointage, aucun lien n'est écrit** : la proposition ne devient
-- un lettrage que par une route de L3 (`Lettrer`), par un humain, une fois le règlement validé
-- (un lettrage ne porte que sur des lignes d'écritures validées, ADR 0032 point 1).
--
-- Deux natures, jamais mêlées :
--   `reglement`  l'avis de virement (pièce) règle une ligne de tiers ouverte d'une écriture
--                validée ; `brouillon_id` est le mouvement provisoire (écriture de règlement au
--                brouillard, spec §9.4), absent quand l'avis décrit une ligne de relevé déjà
--                importée (aucune écriture proposée : « une seule écriture de trésorerie », §9.3) ;
--   `avoir`      le brouillon d'un avoir (`brouillon_id`) s'impute sur la ligne de tiers ouverte de
--                sa facture d'origine (décision D6).
--
-- Niveaux (§9.4) : `certain` (référence de facture présente), `probable` (même montant, même tiers,
-- date à ± la fenêtre du dossier), `possible` (même montant hors de la fenêtre de dates : critère
-- `montant_hors_fenetre` ; écart de montant dans la tolérance du dossier ou égal
-- à des frais d'opérateur déclarés par le dossier), `a_justifier` (aucun candidat : la ligne n'a ni
-- engagement ni écriture ; aucune cible). `rang` ordonne la présentation (le meilleur d'abord) ; le
-- code ne choisit jamais entre plusieurs candidats de même niveau.
--
-- Aucune clé étrangère vers `brouillon` (comme `avis_virement`, `proposition_ia`) : le cabinet le
-- supprime ou le valide, la trace de l'origine reste. La cible est une ligne d'écriture **validée du
-- même dossier** (clé composite). Montant : décimal exact, strictement positif.
CREATE TABLE proposition_rapprochement (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    rang smallint NOT NULL CHECK (rang BETWEEN 1 AND 20),
    nature text NOT NULL CHECK (nature IN ('reglement', 'avoir')),
    niveau text NOT NULL CHECK (niveau IN ('certain', 'probable', 'possible', 'a_justifier')),
    -- Ce qui fonde le niveau (code stable) ; absent sans cible.
    critere text CHECK (critere IN (
        'reference', 'montant_date', 'montant_hors_fenetre', 'ecart_pourcentage', 'ecart_frais',
        'facture_origine')),
    ecriture_id uuid,
    position smallint,
    -- Montant à lettrer : règlement, le plus petit du montant du mouvement et du résiduel de la cible
    -- (choix Sigma) ; avoir, son montant (D6 : jamais au-delà du solde).
    montant numeric CHECK (montant > 0 AND montant < 100000000000000000000),
    brouillon_id uuid,
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative, rang),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id) REFERENCES piece (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, ecriture_id, position)
        REFERENCES ecriture_validee_ligne (cabinet_id, dossier_id, ecriture_id, position),
    -- Une cible et ce qui l'explique, ou rien : « à justifier » n'a ni cible, ni critère, ni montant.
    CONSTRAINT proposition_rapprochement_cible CHECK (
        (niveau = 'a_justifier') = (ecriture_id IS NULL)
        AND (ecriture_id IS NULL) = (position IS NULL)
        AND (ecriture_id IS NULL) = (critere IS NULL)
        AND (ecriture_id IS NULL) = (montant IS NULL)),
    -- « À justifier » ne vaut que pour un mouvement ; un avoir sans facture d'origine n'a rien à
    -- proposer (D4 : lien facultatif), donc aucune ligne ; le critère d'un avoir est son lien.
    CONSTRAINT proposition_rapprochement_nature CHECK (
        (nature = 'reglement' AND (critere IS NULL OR critere <> 'facture_origine'))
        OR (nature = 'avoir' AND niveau <> 'a_justifier' AND critere = 'facture_origine')),
    -- « À justifier » est la seule proposition de la pièce (rang 1) ; un rang plus bas n'existe pas.
    CONSTRAINT proposition_rapprochement_justifier CHECK (niveau <> 'a_justifier' OR rang = 1)
);
-- Une cible n'est proposée qu'une fois par tentative (rejeu : rien de plus).
CREATE UNIQUE INDEX proposition_rapprochement_cible_unique
    ON proposition_rapprochement (cabinet_id, dossier_id, piece_id, tentative, ecriture_id, position)
    WHERE ecriture_id IS NOT NULL;
-- Propositions visant une ligne validée (file de validation, PR 16 ; mouvements à justifier, §9.6).
CREATE INDEX proposition_rapprochement_cible
    ON proposition_rapprochement (cabinet_id, dossier_id, ecriture_id, position)
    WHERE ecriture_id IS NOT NULL;
CREATE INDEX proposition_rapprochement_brouillon
    ON proposition_rapprochement (cabinet_id, dossier_id, brouillon_id)
    WHERE brouillon_id IS NOT NULL;

ALTER TABLE proposition_rapprochement ENABLE ROW LEVEL SECURITY;
ALTER TABLE proposition_rapprochement FORCE ROW LEVEL SECURITY;
CREATE POLICY proposition_rapprochement_tenant ON proposition_rapprochement
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul (catalogue `traitement_pieces.toml`). `sigma_ia` : `SELECT` (reprise) et `INSERT`
-- (ADR 0037 point 2 liste déjà la table, aucun amendement) ; **aucun droit** sur `lettrage*` ni
-- `pointage*` (C18). Aucun droit pour le rôle applicatif : la lecture par le cabinet (interface,
-- PR 16) demandera le sien.
GRANT SELECT, INSERT ON proposition_rapprochement TO sigma_ia;
