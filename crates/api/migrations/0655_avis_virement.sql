-- Avis de virement lu sur un document, et ce que le code en a fait (L4, PR 12b-1 ; spec §9.3 ;
-- ADR 0040 point 1, couche 3 ; ADR 0037 point 2 ; plan L4 « Modèle de données », C3, C18).
--
-- **Donnée dérivée** de l'extraction d'une pièce, sans effet comptable (règle absolue 6, lecture
-- C18) : écrite par l'acteur IA sous `sigma_ia` en **ajout seul**, dans la transaction qui fait
-- passer la pièce de `extraite` à `proposee`. Une ligne n'existe que si le code a **tranché** (tiers
-- reconnu, sens, compte de trésorerie unique, appariement sans ambiguïté) ; sinon la pièce reste en
-- traitement manuel et rien n'est écrit ici.
--
-- Deux issues, jamais les deux (spec §9.3, « avis de virement ») :
--   `ligne_releve`          une ligne de relevé **déjà importée** décrit le même mouvement : aucune
--                           écriture de plus, l'avis devient pièce complémentaire (lien lu ici) ;
--   `mouvement_provisoire`  aucune ligne ne le décrit encore : un brouillon d'origine `ia`
--                           (alerte `mouvement_provisoire`) est proposé ; il est confirmé, au
--                           rapprochement avec le relevé, sans nouvelle écriture (PR 12b-2).
-- `niveau` : niveau d'appariement avec la ligne de relevé (`certain` : la référence de l'avis figure
-- dans le libellé ou la référence de la ligne ; `probable` : même montant, même sens, date dans la
-- fenêtre ; spec §9.4 par analogie, choix Sigma).
--
-- Aucune clé étrangère vers `brouillon` (comme `proposition_releve` et `proposition_ia`) : le
-- cabinet supprime ou valide un brouillon, la trace de l'origine reste. Le tiers, le compte de
-- trésorerie et la ligne de relevé sont du **même dossier** (clés composites).
--
-- Textes (`reference`, `motif`) : données non fiables (IA15), jamais rendues comme du balisage,
-- jamais copiées dans l'audit (F2.11). Montant strictement positif : le sens le dit.
CREATE TABLE avis_virement (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    -- Colonne constante : la clé composite de l'extraction contient son étape.
    etape text NOT NULL DEFAULT 'extraction' CHECK (etape = 'extraction'),
    -- `emis` : sortie d'argent (le bénéficiaire est un fournisseur) ; `recu` : entrée (le donneur
    -- d'ordre est un client). Décidé par le code d'après les tiers du dossier, jamais par le modèle.
    sens text NOT NULL CHECK (sens IN ('emis', 'recu')),
    date date NOT NULL,
    montant numeric NOT NULL CHECK (montant > 0),
    devise text NOT NULL CHECK (devise ~ '^[A-Z]{3}$'),
    reference text CHECK (length(reference) <= 10000),
    motif text CHECK (length(motif) <= 10000),
    tiers_id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    suite text NOT NULL CHECK (suite IN ('ligne_releve', 'mouvement_provisoire')),
    niveau text CHECK (niveau IN ('certain', 'probable')),
    ligne_releve_id uuid,
    brouillon_id uuid,
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative, etape)
        REFERENCES extraction (cabinet_id, dossier_id, piece_id, tentative, etape),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_tresorerie_id)
        REFERENCES compte_tresorerie (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, ligne_releve_id)
        REFERENCES ligne_releve (cabinet_id, dossier_id, id),
    -- Chaque issue porte exactement ce qui la décrit.
    CONSTRAINT avis_virement_issue CHECK (
        (suite = 'ligne_releve' AND ligne_releve_id IS NOT NULL AND niveau IS NOT NULL
             AND brouillon_id IS NULL)
        OR (suite = 'mouvement_provisoire' AND brouillon_id IS NOT NULL
             AND ligne_releve_id IS NULL AND niveau IS NULL)
    )
);
-- Une ligne de relevé n'est le mouvement que d'un seul avis (deux avis identiques ne la réclament
-- pas tous deux : le second cherche une autre ligne).
CREATE UNIQUE INDEX avis_virement_ligne
    ON avis_virement (cabinet_id, dossier_id, ligne_releve_id) WHERE ligne_releve_id IS NOT NULL;
-- Un brouillon n'a qu'un seul avis pour origine.
CREATE UNIQUE INDEX avis_virement_brouillon
    ON avis_virement (cabinet_id, dossier_id, brouillon_id) WHERE brouillon_id IS NOT NULL;
-- Avis du compte de trésorerie, du plus récent au plus ancien (rapprochement, PR 12b-2).
CREATE INDEX avis_virement_compte
    ON avis_virement (cabinet_id, dossier_id, compte_tresorerie_id, date DESC);

ALTER TABLE avis_virement ENABLE ROW LEVEL SECURITY;
ALTER TABLE avis_virement FORCE ROW LEVEL SECURITY;
CREATE POLICY avis_virement_tenant ON avis_virement
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `traitement_pieces.toml`). Aucun droit pour le rôle applicatif : la lecture
-- par le cabinet (interface, PR 16) le demandera avec son besoin. Le rôle `sigma_ia` : `0656`.
