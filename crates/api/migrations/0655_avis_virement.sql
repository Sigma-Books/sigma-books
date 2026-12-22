-- Avis de virement lu sur un document, et ce que le code en a fait (L4, PR 12b-1 ; spec §9.3 ;
-- ADR 0040 point 1, couche 3 ; ADR 0037 point 2 ; plan L4 « Modèle de données », C3, C18).
--
-- **Donnée dérivée** de l'extraction d'une pièce, sans effet comptable (règle absolue 6, lecture
-- C18) : écrite par l'acteur IA sous `sigma_ia` en **ajout seul**, dans la transaction qui fait
-- passer la pièce de `extraite` à `proposee`. Une ligne n'existe que si le code a **tranché** (tiers
-- reconnu, sens, compte de trésorerie unique) ; sinon la pièce reste en traitement manuel et rien
-- n'est écrit ici.
--
-- **Aucun lien définitif avec une ligne de relevé n'est écrit ici** (plan L4 `:58` : le résultat est
-- une proposition, la décision est humaine et journalisée ; C3 : l'avis n'est joint à une écriture que
-- par décision). Deux issues, jamais les deux (spec §9.3) :
--   `lien_propose`          au moins une ligne de relevé déjà importée a le même montant, le même sens
--                           et une date voisine : **aucune écriture** n'est proposée (« une seule
--                           écriture de trésorerie ») et le rapprochement est une **proposition de
--                           couche 3** dans `doublon_piece` (une paire avis, pièce du relevé par pièce
--                           concernée ; motif = force : `avis_reference` ou `avis_montant_date`, choix
--                           Sigma) ; la décision humaine est la PR 10b ; `force_rapprochement` en garde
--                           la meilleure force ;
--   `mouvement_provisoire`  aucune ligne ne le décrit : un brouillon d'origine `ia` (alerte
--                           `mouvement_provisoire`) est proposé ; sa confirmation avec le relevé qui
--                           arrive ensuite est la PR 12b-2.
--
-- Aucune clé étrangère vers `brouillon` (comme `proposition_releve` et `proposition_ia`) : le
-- cabinet supprime ou valide un brouillon, la trace de l'origine reste. Le tiers et le compte de
-- trésorerie sont du **même dossier** (clés composites).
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
    suite text NOT NULL CHECK (suite IN ('lien_propose', 'mouvement_provisoire')),
    force_rapprochement text CHECK (force_rapprochement IN ('reference', 'montant_date')),
    brouillon_id uuid,
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative, etape)
        REFERENCES extraction (cabinet_id, dossier_id, piece_id, tentative, etape),
    FOREIGN KEY (cabinet_id, dossier_id, tiers_id) REFERENCES tiers (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_tresorerie_id)
        REFERENCES compte_tresorerie (cabinet_id, dossier_id, id),
    -- Un brouillon si et seulement si mouvement provisoire ; une force si et seulement si lien proposé.
    CONSTRAINT avis_virement_issue
        CHECK ((suite = 'mouvement_provisoire') = (brouillon_id IS NOT NULL)
               AND (suite = 'lien_propose') = (force_rapprochement IS NOT NULL))
);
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
