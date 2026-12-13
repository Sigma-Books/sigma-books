-- Origine, confiance et alertes d'un brouillon (L4, PR 5 ; ADR 0037 point 5 ; plan C1, spec §23).
--
-- `origine` : `manuelle` (saisie par un humain, valeur des lignes existantes), `ia` (proposée par
-- l'acteur IA), `import` et `modele` (réservées : leurs voies les posent plus tard). « Proposée
-- par l'IA » = `origine = 'ia'` et non encore relue. `confiance` : niveau seulement, **calculé par
-- le code**, jamais repris d'un modèle ; `confiance_raisons` : codes stables ; `alertes` : codes
-- d'une liste fermée tenue par le code (la base impose la forme, pas la liste : une alerte
-- nouvelle ne demande pas de migration). Jamais un texte du modèle (F2.11).
--
-- Colonnes **écrites à la création** : le rôle applicatif n'a pas `UPDATE` sur elles (son `UPDATE`
-- est colonne par colonne, `0202`) ; le reste du brouillon reste modifiable comme avant.
ALTER TABLE brouillon
    ADD COLUMN origine text NOT NULL DEFAULT 'manuelle'
        CONSTRAINT brouillon_origine_valeur CHECK (origine IN ('manuelle', 'ia', 'import', 'modele')),
    ADD COLUMN confiance text
        CONSTRAINT brouillon_confiance_niveau CHECK (confiance IN ('faible', 'moyen', 'eleve')),
    ADD COLUMN confiance_raisons text[] NOT NULL DEFAULT '{}',
    ADD COLUMN alertes text[] NOT NULL DEFAULT '{}',
    -- Un brouillon de l'IA porte son niveau ; un autre n'en porte pas (le calcul est celui du
    -- pipeline) ; pas de raison sans niveau.
    ADD CONSTRAINT brouillon_confiance_origine CHECK (
        (origine = 'ia') = (confiance IS NOT NULL)
        AND (confiance IS NOT NULL OR cardinality(confiance_raisons) = 0)
    ),
    -- Codes stables, sans élément nul, en nombre borné.
    ADD CONSTRAINT brouillon_confiance_raisons_codes CHECK (
        cardinality(confiance_raisons) <= 20
        AND array_position(confiance_raisons, NULL) IS NULL
        AND (cardinality(confiance_raisons) = 0
             OR array_to_string(confiance_raisons, ',')
                ~ '^[a-z0-9_]{1,40}(,[a-z0-9_]{1,40})*$')
    ),
    ADD CONSTRAINT brouillon_alertes_codes CHECK (
        cardinality(alertes) <= 20
        AND array_position(alertes, NULL) IS NULL
        AND (cardinality(alertes) = 0
             OR array_to_string(alertes, ',') ~ '^[a-z0-9_]{1,40}(,[a-z0-9_]{1,40})*$')
    );

-- Seconde barrière de la règle absolue 6 : seul le rôle `sigma_ia` écrit un brouillon d'origine
-- `ia`, et il n'en écrit pas d'autre. Aucun autre rôle (applicatif compris) ne peut donc se faire
-- passer pour l'IA, ni l'IA pour un humain.
--
-- La fonction ne lit aucune table : sous `sigma_ia`, une lecture de `utilisateur` exigerait un
-- droit sur `appartenance` (la politique `utilisateur_lecture`, `0001`, la cite), que l'IA n'a pas
-- et n'aura pas. L'identité du créateur (`cree_par` = utilisateur technique `ia`) et celle du
-- contributeur sont donc écrites et tracées par le pipeline (décision Cedar, entrée d'audit
-- `audit v2`), non contrôlées ici ; l'attribuer à un autre ne donnerait de toute façon aucun droit
-- (la séparation des tâches n'exclut que les contributeurs : ADR 0028).
--
-- Fonction ordinaire (sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche
-- fixé. `current_user` est le rôle qui déclenche (celui de la connexion, ou `SET ROLE`).
CREATE FUNCTION brouillon_origine_ia() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF (NEW.origine = 'ia') <> (current_user = 'sigma_ia') THEN
        RAISE EXCEPTION 'brouillon d''origine ia : réservé au rôle sigma_ia, et seul lui l''écrit'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION brouillon_origine_ia() FROM PUBLIC;

CREATE TRIGGER brouillon_origine_ia
    BEFORE INSERT ON brouillon
    FOR EACH ROW EXECUTE FUNCTION brouillon_origine_ia();
