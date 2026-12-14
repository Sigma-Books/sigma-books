-- Classification et extraction d'une pièce, en **ajout seul** (L4, PR 8 ; ADR 0039 points 1, 2 et
-- 5, ADR 0038 point 2). Donnée **dérivée** de la pièce, sans effet comptable (règle absolue 6,
-- lecture C18) : écrite par l'acteur IA sous `sigma_ia`, jamais modifiée ni supprimée.
--
-- Une ligne par `(pièce, tentative, étape)` : la clé d'unicité de l'ADR 0039 point 2, donc une
-- étape rejouée n'ajoute pas une seconde ligne.
--   `classification` : type de document et qualité de lecture annoncée par le modèle (elle ne peut
--                      que **abaisser** la confiance, ADR 0039 point 6) ;
--   `extraction`     : la sortie du modèle **après validation par schéma** (`ia::validation`), en
--                      JSON, **montants en chaînes décimales** (jamais un nombre JSON : règle
--                      absolue 2, refusé par la validation) ; relue et revalidée par le code qui
--                      l'emploie (PR 9), jamais crue sur parole. Les contrôles déterministes de la
--                      spec §8.4 y sont consignés (code et issue), de même que les alertes
--                      calculées par le code (`champ_illisible`, `libelle_formule`).
-- `total_ttc` (NUMERIC) et `devise` sont les seuls montants lus **hors** du JSON, pour les listes et
-- la comparaison à l'historique ; ils sont dérivés de la sortie validée par le même code.
--
-- Rien d'un autre contenu : ni image, ni nom de fichier, ni texte hors schéma (F2.11).
CREATE TABLE extraction (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    etape text NOT NULL CHECK (etape IN ('classification', 'extraction')),
    type_document text NOT NULL CHECK (type_document IN (
        'facture_achat', 'facture_vente', 'recu', 'releve_bancaire', 'releve_mobile_money',
        'avis_virement', 'note_de_frais', 'recapitulatif_paie', 'autre')),
    qualite text CHECK (qualite IN ('lisible', 'illisible', 'incomplet')),
    donnees jsonb,
    total_ttc numeric(20, 8) CHECK (total_ttc >= 0),
    devise text CHECK (devise ~ '^[A-Z]{3}$'),
    alertes text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(alertes) <= 200
               AND array_to_string(alertes, ',') ~ '^([a-z0-9_]{1,40}(:[a-z0-9_.]{1,80})?(,|$))*$'),
    controles text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(controles) <= 20
               AND array_to_string(controles, ',')
                   ~ '^([a-z0-9_]{1,40}:(reussi|echec|non_applicable)(,|$))*$'),
    fournisseur text NOT NULL CHECK (fournisseur ~ '^[a-z0-9_]{1,40}$'),
    modele text NOT NULL CHECK (modele ~ '^[a-z0-9_]{1,40}$'),
    prompt_nom text NOT NULL CHECK (prompt_nom ~ '^[a-z0-9_-]{1,60}$'),
    prompt_version integer NOT NULL CHECK (prompt_version >= 1),
    schema_version integer NOT NULL CHECK (schema_version >= 1),
    cree_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative, etape),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id)
        REFERENCES piece (cabinet_id, dossier_id, id),
    CHECK ((etape = 'classification') = (qualite IS NOT NULL)),
    CHECK ((etape = 'extraction') = (donnees IS NOT NULL)),
    CHECK (etape = 'extraction' OR (total_ttc IS NULL AND devise IS NULL
                                    AND cardinality(alertes) = 0 AND cardinality(controles) = 0)),
    CHECK (donnees IS NULL OR jsonb_typeof(donnees) = 'object')
);

ALTER TABLE extraction ENABLE ROW LEVEL SECURITY;
ALTER TABLE extraction FORCE ROW LEVEL SECURITY;
CREATE POLICY extraction_tenant ON extraction
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul : ni UPDATE ni DELETE (catalogue `extraction.toml`). Le rôle applicatif ne reçoit
-- aucun droit : l'écran de validation (PR 16) le demandera avec son besoin.
