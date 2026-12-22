-- Activation d'une règle apprise : acte humain et séparation des tâches, en base (L4, PR 11b ;
-- ADR 0041 points 3 et « Pour la PR 11b » ; plan L4 B'8 ; spec §8.8, §20 ; règle absolue 6).
--
-- `0640` impose déjà : une règle apprise naît `proposee`, les transitions d'état sont celles de
-- l'ADR, `0642` : une règle apprise ne devient active que si elle porte ses corrections d'origine.
-- Ce déclencheur ajoute, **quel que soit le rôle** (comme les précédents : fonction ordinaire, sans
-- SECURITY DEFINER, sous RLS) :
--   1. une règle ne devient `active` (depuis `proposee` ou `suspendue`) que si la mise à jour porte
--      un **acteur humain** (`modifie_par` non nul) : l'acteur « système » de l'observation et de la
--      suspension laisse `modifie_par` à NULL et ne peut donc ni activer ni réactiver ;
--   2. séparation des tâches (B'8, menaces IA6, IA13) : quand le paramètre du cabinet est actif,
--      l'activateur n'est l'auteur d'aucune des corrections d'origine. Cedar la décide d'abord et
--      l'API la relit sous le verrou de la règle ; ce déclencheur est le dernier niveau (il lit
--      `cabinet.separation_taches` à l'instant de la mise à jour, jamais une copie).
-- Limite de sécurité, non un contrôle comptable ; aucun moteur de référence ne sépare l'auteur
-- d'une règle de celui qui l'active : choix Sigma.
CREATE FUNCTION regle_imputation_activation_humaine() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.etat = 'active' AND OLD.etat IN ('proposee', 'suspendue') THEN
        IF NEW.modifie_par IS NULL THEN
            RAISE EXCEPTION 'l''activation d''une règle est un acte humain' USING ERRCODE = '23514';
        END IF;
        IF EXISTS (SELECT 1 FROM cabinet c WHERE c.id = NEW.cabinet_id AND c.separation_taches)
           AND EXISTS (
               SELECT 1
                 FROM regle_imputation_correction l
                 JOIN correction k ON k.cabinet_id = l.cabinet_id AND k.dossier_id = l.dossier_id
                                  AND k.id = l.correction_id
                WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
                  AND l.regle_id = NEW.id AND k.auteur = NEW.modifie_par) THEN
            RAISE EXCEPTION 'séparation des tâches : l''auteur d''une correction d''origine n''active pas la règle'
                USING ERRCODE = '23514';
        END IF;
    END IF;
    RETURN NEW;
END $$;
REVOKE EXECUTE ON FUNCTION regle_imputation_activation_humaine() FROM PUBLIC;
CREATE TRIGGER regle_imputation_activation_humaine BEFORE UPDATE ON regle_imputation
    FOR EACH ROW EXECUTE FUNCTION regle_imputation_activation_humaine();
