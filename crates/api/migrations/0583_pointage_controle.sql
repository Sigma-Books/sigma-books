-- Seconde barrière du pointage (L3-23, PR 13a ; ADR 0034 point 9 et amendement du 2026-11-28),
-- derrière `compta-core` et le verrou de l'API, comme `lettrage_lien_controle` (`0520`).
--
-- 1. Chaque lien, avant insertion, prend **lui-même** le compteur du compte de trésorerie
--    `FOR UPDATE` (créé à la demande, rang 8 de l'ordre des verrous, ADR 0032 point 8), puis
--    relit les liens non rompus de sa ligne (chaque requête a son propre instantané en READ
--    COMMITTED : deux insertions concurrentes se suivent) : montant du signe de la ligne, ligne
--    de montant non nul, somme des liens non rompus au plus le montant de la ligne (pointage
--    partiel) ; une ligne d'écriture est sur le compte du compte de trésorerie.
-- 2. Un pointage a, **à la validation de la transaction**, au moins un lien de chaque côté et des
--    sommes égales (déclencheur de contrainte différé : les liens s'insèrent après l'opération).
--
-- Fonctions ordinaires (droits de l'appelant, sous RLS : elles ne voient que le dossier du
-- contexte), `EXECUTE` retiré à PUBLIC. Une ligne absente laisse la clé étrangère refuser le lien.

CREATE FUNCTION pointage_releve_controle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    montant_ligne numeric;
    lie numeric;
BEGIN
    INSERT INTO public.compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id)
         VALUES (NEW.cabinet_id, NEW.dossier_id, NEW.compte_tresorerie_id)
    ON CONFLICT DO NOTHING;
    PERFORM 1 FROM public.compteur_pointage
      WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
        AND compte_tresorerie_id = NEW.compte_tresorerie_id
        FOR UPDATE;
    SELECT l.montant INTO montant_ligne FROM public.ligne_releve l
     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
       AND l.id = NEW.ligne_releve_id AND l.compte_tresorerie_id = NEW.compte_tresorerie_id;
    IF montant_ligne IS NULL THEN
        -- Ligne absente du compte : la clé étrangère refuse le lien.
        RETURN NEW;
    END IF;
    SELECT COALESCE(sum(k.montant), 0) INTO lie FROM public.pointage_releve k
     WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
       AND k.ligne_releve_id = NEW.ligne_releve_id
       AND NOT EXISTS (SELECT 1 FROM public.pointage_rupture r
                        WHERE r.cabinet_id = k.cabinet_id AND r.dossier_id = k.dossier_id
                          AND r.pointage_id = k.pointage_id);
    IF montant_ligne = 0 OR sign(NEW.montant) <> sign(montant_ligne)
       OR abs(lie + NEW.montant) > abs(montant_ligne) THEN
        RAISE EXCEPTION 'lien de pointage : montant hors du résiduel de la ligne de relevé'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION pointage_releve_controle() FROM PUBLIC;

CREATE TRIGGER pointage_releve_controle
    BEFORE INSERT ON pointage_releve
    FOR EACH ROW EXECUTE FUNCTION pointage_releve_controle();

CREATE FUNCTION pointage_ecriture_controle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    montant_ligne numeric;
    numero_ligne text;
    numero_tresorerie text;
    lie numeric;
BEGIN
    INSERT INTO public.compteur_pointage (cabinet_id, dossier_id, compte_tresorerie_id)
         VALUES (NEW.cabinet_id, NEW.dossier_id, NEW.compte_tresorerie_id)
    ON CONFLICT DO NOTHING;
    PERFORM 1 FROM public.compteur_pointage
      WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id
        AND compte_tresorerie_id = NEW.compte_tresorerie_id
        FOR UPDATE;
    SELECT CASE WHEN l.sens = 'debit' THEN l.montant ELSE -l.montant END, l.compte_numero
      INTO montant_ligne, numero_ligne
      FROM public.ecriture_validee_ligne l
     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
       AND l.ecriture_id = NEW.ecriture_id AND l.position = NEW.position;
    IF montant_ligne IS NULL THEN
        -- Ligne absente du dossier : la clé étrangère refuse le lien.
        RETURN NEW;
    END IF;
    SELECT c.numero INTO numero_tresorerie
      FROM public.compte_tresorerie t
      JOIN public.compte c ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
                          AND c.id = t.compte_id
     WHERE t.cabinet_id = NEW.cabinet_id AND t.dossier_id = NEW.dossier_id
       AND t.id = NEW.compte_tresorerie_id;
    IF numero_ligne IS DISTINCT FROM numero_tresorerie THEN
        RAISE EXCEPTION 'lien de pointage : ligne hors du compte de trésorerie'
            USING ERRCODE = 'check_violation';
    END IF;
    SELECT COALESCE(sum(k.montant), 0) INTO lie FROM public.pointage_ecriture k
     WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
       AND k.ecriture_id = NEW.ecriture_id AND k.position = NEW.position
       AND NOT EXISTS (SELECT 1 FROM public.pointage_rupture r
                        WHERE r.cabinet_id = k.cabinet_id AND r.dossier_id = k.dossier_id
                          AND r.pointage_id = k.pointage_id);
    IF sign(NEW.montant) <> sign(montant_ligne)
       OR abs(lie + NEW.montant) > abs(montant_ligne) THEN
        RAISE EXCEPTION 'lien de pointage : montant hors du résiduel de la ligne d''écriture'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION pointage_ecriture_controle() FROM PUBLIC;

CREATE TRIGGER pointage_ecriture_controle
    BEFORE INSERT ON pointage_ecriture
    FOR EACH ROW EXECUTE FUNCTION pointage_ecriture_controle();

CREATE FUNCTION pointage_equilibre() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    n_releve bigint;
    n_ecriture bigint;
    s_releve numeric;
    s_ecriture numeric;
BEGIN
    SELECT count(*), COALESCE(sum(montant), 0) INTO n_releve, s_releve
      FROM public.pointage_releve
     WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id AND pointage_id = NEW.id;
    SELECT count(*), COALESCE(sum(montant), 0) INTO n_ecriture, s_ecriture
      FROM public.pointage_ecriture
     WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id AND pointage_id = NEW.id;
    IF n_releve = 0 OR n_ecriture = 0 OR s_releve <> s_ecriture THEN
        RAISE EXCEPTION 'pointage déséquilibré ou incomplet'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END
$$;
REVOKE EXECUTE ON FUNCTION pointage_equilibre() FROM PUBLIC;

-- Différé : contrôlé à la validation de la transaction, quand tous les liens sont inscrits.
CREATE CONSTRAINT TRIGGER pointage_equilibre
    AFTER INSERT ON pointage
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION pointage_equilibre();
