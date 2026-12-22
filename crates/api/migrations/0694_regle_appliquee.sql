-- Application d'une règle d'imputation active (L4, PR 11b ; ADR 0041 points 1, 4 et « Pour la PR 11b » ;
-- spec §8.5 étage 1, §8.8 ; règle absolue 6). Sous-plage `0640`–`0644` épuisée : `0694` et `0695` de la
-- plage réservée `0690`–`0699` (documenté dans `docs/lots/L4.md`).
--
-- 1. `proposition_ia` garde la règle **appliquée** (identifiant et version : c'est aussi le
--    numérateur et le dénominateur de la suspension, `0695`) et, si une règle correspondait sans
--    pouvoir s'appliquer, la règle **écartée** et un motif stable (compte archivé depuis, journal
--    disparu, TVA inapplicable, assemblage incompatible, mot-clé illisible) : le repli est visible.
--    Codes et identifiants seulement, jamais un critère (il peut porter un nom de tiers).
-- 2. `sigma_ia` lit les règles et leurs versions (SELECT seul : aucun droit d'écriture, règle
--    absolue 6). La RLS ne peut pas se limiter à l'état `active` (le catalogue interdit toute
--    politique par rôle, ADR 0037 point 2) ; c'est donc la requête qui filtre, et un déclencheur
--    refuse qu'une proposition cite une règle qui n'est pas active à cet instant.
ALTER TABLE proposition_ia
    ADD COLUMN regle_id uuid,
    ADD COLUMN regle_version integer CHECK (regle_version >= 1),
    ADD COLUMN regle_ecartee_id uuid,
    ADD COLUMN regle_ecartee_motif text CHECK (regle_ecartee_motif IN (
        'compte_inutilisable', 'journal_inconnu', 'tva_non_applicable', 'effet_incompatible',
        'motif_invalide')),
    ADD CONSTRAINT proposition_ia_regle_coherente CHECK (
        (origine_imputation = 'regle') = (regle_id IS NOT NULL)
        AND (regle_id IS NULL) = (regle_version IS NULL)
        AND (regle_ecartee_id IS NULL) = (regle_ecartee_motif IS NULL)
        AND (regle_ecartee_id IS NULL OR origine_imputation <> 'regle')),
    ADD CONSTRAINT proposition_ia_regle_fk
        FOREIGN KEY (cabinet_id, dossier_id, regle_id, regle_version)
        REFERENCES regle_imputation_version (cabinet_id, dossier_id, regle_id, version),
    ADD CONSTRAINT proposition_ia_regle_ecartee_fk
        FOREIGN KEY (cabinet_id, dossier_id, regle_ecartee_id)
        REFERENCES regle_imputation (cabinet_id, dossier_id, id);
CREATE INDEX proposition_ia_par_regle ON proposition_ia (cabinet_id, dossier_id, regle_id)
    WHERE regle_id IS NOT NULL;

CREATE FUNCTION proposition_ia_regle_active() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.regle_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM regle_imputation r
         WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
           AND r.id = NEW.regle_id AND r.etat = 'active') THEN
        RAISE EXCEPTION 'une proposition ne cite qu''une règle active' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
REVOKE EXECUTE ON FUNCTION proposition_ia_regle_active() FROM PUBLIC;
CREATE TRIGGER proposition_ia_regle_active BEFORE INSERT ON proposition_ia
    FOR EACH ROW EXECUTE FUNCTION proposition_ia_regle_active();

GRANT SELECT ON regle_imputation, regle_imputation_version TO sigma_ia;
