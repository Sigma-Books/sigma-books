-- Relevé lu sur un PDF ou une image, en attente de revue : l'en-tête (L4, PR 12a ; ADR 0034
-- points 5 et 7, ADR 0037 point 2, ADR 0039 points 2 et 5 ; plan L4 « Modèle de données »).
--
-- **Donnée dérivée** de l'extraction d'une pièce, sans effet comptable (règle absolue 6, lecture
-- C18) : écrite par l'acteur IA sous `sigma_ia` en **ajout seul**, avec ses lignes (`0651`), dans la
-- transaction qui fait passer la pièce de `extraite` à `proposee`. Rien n'ici devient une
-- `ligne_releve` : l'import dans le compte de trésorerie est un acte humain (PR 12a-2), par la voie
-- de L3 (doublons, rang, soldes, rupture). Le compte de trésorerie n'est **pas** choisi par l'IA :
-- il se désigne à la revue.
--
-- Une ligne par `(pièce, tentative)` : la clé d'unicité de l'ADR 0039 point 2, donc une étape
-- rejouée n'ajoute pas un second relevé. Elle cite l'extraction validée dont elle est tirée.
--
-- Soldes en `NUMERIC` (jamais un flottant, règle absolue 2), signe : un compte peut être débiteur.
-- `controle_solde` : « solde initial + somme des mouvements = solde final » (spec §8.4 : « Bloquant » ;
-- `docs/lots/L4.md:57`, `:229` : Odoo ne fait que signaler, Tryton bloque seulement si
-- `journal.validation == 'balance'` (`account_statement/statement.py:64`, `:209`, `:462`) ; les moteurs
-- divergent, la spec tranche) est **recalculé par le code** à partir de la
-- sortie validée. `reussi` ou `non_applicable` (un solde ou un montant manque : aucun contrôle,
-- comme l'ADR 0034 point 7) ; un échec n'arrive jamais ici, la pièce reste alors en traitement
-- manuel (`controle_bloquant`).
--
-- Période : informative, jamais contrôlée ici (une période lue à l'envers se montre à la revue).
--
-- Textes (établissement, numéro de compte) : données non fiables (IA15), jamais rendues comme du
-- balisage. Aucun nom de fichier ni contenu brut de la pièce (F2.11).
CREATE TABLE releve_extrait (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    -- Colonne constante : la clé composite de l'extraction contient son étape.
    etape text NOT NULL DEFAULT 'extraction' CHECK (etape = 'extraction'),
    type_document text NOT NULL CHECK (type_document IN ('releve_bancaire', 'releve_mobile_money')),
    etablissement text CHECK (length(etablissement) <= 10000),
    numero_compte text CHECK (length(numero_compte) <= 10000),
    periode_debut date,
    periode_fin date,
    solde_initial numeric,
    solde_final numeric,
    devise text CHECK (devise ~ '^[A-Z]{3}$'),
    controle_solde text NOT NULL
        CONSTRAINT releve_extrait_controle_solde CHECK (controle_solde IN ('reussi', 'non_applicable')),
    nombre_lignes integer NOT NULL CHECK (nombre_lignes BETWEEN 1 AND 100000),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative, etape)
        REFERENCES extraction (cabinet_id, dossier_id, piece_id, tentative, etape),
    -- Un contrôle réussi suppose les deux soldes lus.
    CONSTRAINT releve_extrait_soldes_lus
        CHECK (controle_solde <> 'reussi' OR (solde_initial IS NOT NULL AND solde_final IS NOT NULL))
);

ALTER TABLE releve_extrait ENABLE ROW LEVEL SECURITY;
ALTER TABLE releve_extrait FORCE ROW LEVEL SECURITY;
CREATE POLICY releve_extrait_tenant ON releve_extrait
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `traitement_pieces.toml`). Aucun droit pour le rôle applicatif : la revue
-- (PR 12a-2) le demandera avec son besoin, dans `0653`. Le rôle `sigma_ia` : `0652`.
