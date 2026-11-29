-- Seconde barrière du pointage, compléments (L3-23, PR 13a ; ADR 0034 point 9 et précisions de
-- la PR 13a), derrière `0583` :
--
-- 1. **Liens ajoutés à part.** Le contrôle d'équilibre de `0583` ne se déclenche qu'à l'insertion
--    du pointage : un lien inséré seul, dans une autre transaction, sur un pointage existant ne le
--    déclenchait pas. Chaque lien déclenche donc aussi, **à la validation de la transaction**
--    (déclencheur de contrainte différé), le recontrôle de son pointage (deux côtés non vides,
--    sommes égales) et du résiduel de sa ligne (somme des liens non rompus du signe de la ligne,
--    au plus son montant), sous le compteur du compte de trésorerie pris `FOR UPDATE` (rang 8).
-- 2. **Rangs d'opération.** Pointages et ruptures partagent la suite des rangs du compte
--    (`compta_core::rapprochement::RegistrePointage::rejouer`) : une rupture a un rang
--    **supérieur** à celui du pointage qu'elle rompt, et aucun rang n'est pris deux fois entre
--    les deux tables (les `UNIQUE (…, rang)` de `0580` et `0582` sont séparés). Contrôlé avant
--    insertion, sous le compteur : sinon la relecture échouerait (500).
--
-- Fonctions ordinaires (droits de l'appelant, sous RLS), `EXECUTE` retiré à PUBLIC.

CREATE FUNCTION pointage_lien_differe() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    n_releve bigint;
    n_ecriture bigint;
    s_releve numeric;
    s_ecriture numeric;
    montant_ligne numeric;
    lie numeric;
BEGIN
    PERFORM 1 FROM public.compteur_pointage
      WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
        AND compte_tresorerie_id = NEW.compte_tresorerie_id
        FOR UPDATE;
    SELECT count(*), COALESCE(sum(montant), 0) INTO n_releve, s_releve
      FROM public.pointage_releve
     WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
       AND pointage_id = NEW.pointage_id;
    SELECT count(*), COALESCE(sum(montant), 0) INTO n_ecriture, s_ecriture
      FROM public.pointage_ecriture
     WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
       AND pointage_id = NEW.pointage_id;
    IF n_releve = 0 OR n_ecriture = 0 OR s_releve <> s_ecriture THEN
        RAISE EXCEPTION 'pointage déséquilibré ou incomplet'
            USING ERRCODE = 'check_violation';
    END IF;
    IF TG_TABLE_NAME = 'pointage_releve' THEN
        SELECT l.montant INTO montant_ligne FROM public.ligne_releve l
         WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
           AND l.id = (to_jsonb(NEW) ->> 'ligne_releve_id')::uuid;
        SELECT COALESCE(sum(k.montant), 0) INTO lie FROM public.pointage_releve k
         WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
           AND k.ligne_releve_id = (to_jsonb(NEW) ->> 'ligne_releve_id')::uuid
           AND NOT EXISTS (SELECT 1 FROM public.pointage_rupture r
                            WHERE r.cabinet_id = k.cabinet_id AND r.dossier_id = k.dossier_id
                              AND r.pointage_id = k.pointage_id);
    ELSE
        SELECT CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END INTO montant_ligne
          FROM public.ecriture_validee_ligne l
         WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
           AND l.ecriture_id = (to_jsonb(NEW) ->> 'ecriture_id')::uuid
           AND l.position = (to_jsonb(NEW) ->> 'position')::smallint;
        SELECT COALESCE(sum(k.montant), 0) INTO lie FROM public.pointage_ecriture k
         WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
           AND k.ecriture_id = (to_jsonb(NEW) ->> 'ecriture_id')::uuid
           AND k.position = (to_jsonb(NEW) ->> 'position')::smallint
           AND NOT EXISTS (SELECT 1 FROM public.pointage_rupture r
                            WHERE r.cabinet_id = k.cabinet_id AND r.dossier_id = k.dossier_id
                              AND r.pointage_id = k.pointage_id);
    END IF;
    IF montant_ligne IS NULL OR montant_ligne = 0
       OR (lie <> 0 AND sign(lie) <> sign(montant_ligne))
       OR abs(lie) > abs(montant_ligne) THEN
        RAISE EXCEPTION 'lien de pointage : résiduel de la ligne dépassé'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION pointage_lien_differe() FROM PUBLIC;

CREATE CONSTRAINT TRIGGER pointage_releve_differe
    AFTER INSERT ON pointage_releve
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION pointage_lien_differe();
CREATE CONSTRAINT TRIGGER pointage_ecriture_differe
    AFTER INSERT ON pointage_ecriture
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION pointage_lien_differe();

-- Rangs d'opération : une suite unique par compte de trésorerie, pointages et ruptures confondus ;
-- une rupture suit le pointage qu'elle rompt.
CREATE FUNCTION pointage_rang_controle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    rang_pointage bigint;
BEGIN
    INSERT INTO public.compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id)
         VALUES (NEW.cabinet_id, NEW.dossier_id, NEW.compte_tresorerie_id)
    ON CONFLICT DO NOTHING;
    PERFORM 1 FROM public.compteur_pointage
      WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
        AND compte_tresorerie_id = NEW.compte_tresorerie_id
        FOR UPDATE;
    IF EXISTS (SELECT 1 FROM public.pointage p
                WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
                  AND p.compte_tresorerie_id = NEW.compte_tresorerie_id AND p.rang = NEW.rang)
       OR EXISTS (SELECT 1 FROM public.pointage_rupture r
                   WHERE r.cabinet_id = NEW.cabinet_id AND r.dossier_id = NEW.dossier_id
                     AND r.compte_tresorerie_id = NEW.compte_tresorerie_id
                     AND r.rang = NEW.rang) THEN
        RAISE EXCEPTION 'pointage : rang d''opération déjà pris'
            USING ERRCODE = 'unique_violation';
    END IF;
    IF TG_TABLE_NAME = 'pointage_rupture' THEN
        SELECT p.rang INTO rang_pointage FROM public.pointage p
         WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
           AND p.id = (to_jsonb(NEW) ->> 'pointage_id')::uuid;
        IF rang_pointage IS NOT NULL AND NEW.rang <= rang_pointage THEN
            RAISE EXCEPTION 'rupture de pointage : rang antérieur au pointage rompu'
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION pointage_rang_controle() FROM PUBLIC;

CREATE TRIGGER pointage_rang_controle
    BEFORE INSERT ON pointage
    FOR EACH ROW EXECUTE FUNCTION pointage_rang_controle();
CREATE TRIGGER pointage_rupture_rang_controle
    BEFORE INSERT ON pointage_rupture
    FOR EACH ROW EXECUTE FUNCTION pointage_rang_controle();
