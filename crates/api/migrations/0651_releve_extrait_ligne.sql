-- Lignes d'un relevé lu sur un PDF ou une image, en attente de revue (L4, PR 12a ; voir `0650`).
--
-- Une ligne par mouvement lu, dans l'ordre du document (`rang`, à partir de 1). Ajout seul, écrite
-- par `sigma_ia` dans la transaction de l'en-tête. **Montant signé comme `ligne_releve`** (ADR 0034
-- point 5 : positif = entrée d'argent) : le code le calcule du montant lu et du sens lu ; le modèle
-- ne donne jamais un montant signé ni une confiance.
--
-- Un champ **absent ou illisible** n'est pas inventé (spec §8.9) : la date ou le montant reste nul
-- et l'alerte `date_manquante` ou `montant_manquant` le dit, pour que la revue (PR 12a-2) le
-- complète ; aucune ligne incomplète ne s'importe. Le libellé est une donnée non fiable (IA15) :
-- texte seulement, jamais interprété ; un libellé à formule est signalé par l'alerte du code
-- `libelle_formule` portée par `extraction.alertes`.
CREATE TABLE releve_extrait_ligne (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    piece_id uuid NOT NULL,
    tentative integer NOT NULL CHECK (tentative >= 1),
    rang integer NOT NULL CHECK (rang >= 1),
    date date,
    date_valeur date,
    libelle text CHECK (length(libelle) <= 10000),
    montant numeric,
    solde numeric,
    alertes text[] NOT NULL DEFAULT '{}' CHECK (
        cardinality(alertes) <= 2
        AND array_position(alertes, NULL) IS NULL
        AND (cardinality(alertes) = 0
             OR array_to_string(alertes, ',') ~ '^(date_manquante|montant_manquant)(,(date_manquante|montant_manquant))?$')),
    PRIMARY KEY (cabinet_id, dossier_id, piece_id, tentative, rang),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id, tentative)
        REFERENCES releve_extrait (cabinet_id, dossier_id, piece_id, tentative),
    -- Un champ nul porte son alerte, et inversement.
    CHECK ((date IS NULL) = ('date_manquante' = ANY (alertes))),
    CHECK ((montant IS NULL) = ('montant_manquant' = ANY (alertes)))
);

ALTER TABLE releve_extrait_ligne ENABLE ROW LEVEL SECURITY;
ALTER TABLE releve_extrait_ligne FORCE ROW LEVEL SECURITY;
CREATE POLICY releve_extrait_ligne_tenant ON releve_extrait_ligne
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );
-- Ajout seul (catalogue `traitement_pieces.toml`). Aucun droit pour le rôle applicatif (`0653`).
