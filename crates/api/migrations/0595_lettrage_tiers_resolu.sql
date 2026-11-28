-- Lettrage d'un tiers fusionné : le déclencheur `lettrage_lien_controle` (0520) compare le tiers
-- **résolu** des lignes (lot L3, PR 7b, L3-16 ; ADR 0031 point 6, ADR 0032).
--
-- `0520` le prévoyait : « la PR 7b remplacera la comparaison par une migration de numéro
-- supérieur ». Numéro hors de la sous-plage de la PR 7b (`0505`–`0509`) : la fonction est créée
-- par `0520` (voie lettrage, déjà fusionnée) ; sur une base neuve, un `CREATE OR REPLACE` de
-- numéro inférieur précéderait sa création. Pris dans la sous-plage des correctifs de L3
-- (`0590`–`0599`, `0590` étant réservé aux alertes de la PR 15). Même fonction, mot pour mot, à
-- trois lectures près : le tiers de chaque ligne est lu par la vue `tiers_resolu` (`0505`,
-- `security_invoker`, sous la RLS de l'appelant). Le déclencheur `0520` reste attaché (même
-- nom de fonction). Fonction ordinaire, sans `SECURITY DEFINER`, `EXECUTE` retiré à PUBLIC.

CREATE OR REPLACE FUNCTION lettrage_lien_controle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    compte uuid;
    numero text;
    tiers_debit uuid;
    tiers_credit uuid;
    tiers_lettrage uuid;
    debit_lu boolean;
    credit_lu boolean;
    deja boolean;
    cote record;
BEGIN
    SELECT t.compte_id, c.numero INTO compte, numero
      FROM public.lettrage t
      JOIN public.compte c ON c.cabinet_id = t.cabinet_id AND c.dossier_id = t.dossier_id
                          AND c.id = t.compte_id
     WHERE t.cabinet_id = NEW.cabinet_id AND t.dossier_id = NEW.dossier_id
       AND t.id = NEW.lettrage_id;
    IF compte IS NULL THEN
        -- Lettrage absent : la clé étrangère refuse le lien.
        RETURN NEW;
    END IF;
    INSERT INTO public.compteur_lettrage (cabinet_id, dossier_id, compte_id, dernier_rang)
         VALUES (NEW.cabinet_id, NEW.dossier_id, compte, 0)
    ON CONFLICT DO NOTHING;
    PERFORM 1 FROM public.compteur_lettrage
      WHERE cabinet_id = NEW.cabinet_id AND dossier_id = NEW.dossier_id AND compte_id = compte
        FOR UPDATE;

    -- Tiers **résolu** de chaque ligne (vue `tiers_resolu`, 0505) : la cible d'une fusion non
    -- rompue dont le tiers de la ligne est la source, sinon lui-même.
    SELECT true, r.resolu_id INTO debit_lu, tiers_debit FROM public.ecriture_validee_ligne l
      LEFT JOIN public.tiers_resolu r
        ON r.cabinet_id = l.cabinet_id AND r.dossier_id = l.dossier_id AND r.tiers_id = l.tiers_id
     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
       AND l.ecriture_id = NEW.debit_ecriture_id AND l.position = NEW.debit_position;
    SELECT true, r.resolu_id INTO credit_lu, tiers_credit FROM public.ecriture_validee_ligne l
      LEFT JOIN public.tiers_resolu r
        ON r.cabinet_id = l.cabinet_id AND r.dossier_id = l.dossier_id AND r.tiers_id = l.tiers_id
     WHERE l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
       AND l.ecriture_id = NEW.credit_ecriture_id AND l.position = NEW.credit_position;
    IF debit_lu IS NULL OR credit_lu IS NULL THEN
        -- Ligne absente du dossier : la clé étrangère refuse le lien.
        RETURN NEW;
    END IF;
    SELECT true, r.resolu_id INTO deja, tiers_lettrage
      FROM public.lettrage_lien k
      JOIN public.ecriture_validee_ligne l
        ON l.cabinet_id = k.cabinet_id AND l.dossier_id = k.dossier_id
       AND l.ecriture_id = k.debit_ecriture_id AND l.position = k.debit_position
      LEFT JOIN public.tiers_resolu r
        ON r.cabinet_id = l.cabinet_id AND r.dossier_id = l.dossier_id AND r.tiers_id = l.tiers_id
     WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
       AND k.lettrage_id = NEW.lettrage_id
     LIMIT 1;
    IF tiers_debit IS DISTINCT FROM tiers_credit
       OR (deja AND tiers_debit IS DISTINCT FROM tiers_lettrage) THEN
        RAISE EXCEPTION 'lien de lettrage : tiers différents'
            USING ERRCODE = 'check_violation';
    END IF;

    FOR cote IN
        SELECT l.ecriture_id, l.position, l.sens, l.compte_numero, l.montant, v.sens_attendu
          FROM (VALUES (NEW.debit_ecriture_id, NEW.debit_position, 'debit'),
                       (NEW.credit_ecriture_id, NEW.credit_position, 'credit'))
               AS v (ecriture_id, position, sens_attendu)
          JOIN public.ecriture_validee_ligne l
            ON l.cabinet_id = NEW.cabinet_id AND l.dossier_id = NEW.dossier_id
           AND l.ecriture_id = v.ecriture_id AND l.position = v.position
    LOOP
        IF cote.sens <> cote.sens_attendu OR cote.compte_numero IS DISTINCT FROM numero THEN
            RAISE EXCEPTION 'lien de lettrage : sens ou compte de la ligne incohérent'
                USING ERRCODE = 'check_violation';
        END IF;
        IF cote.montant - NEW.montant - COALESCE((
               SELECT sum(k.montant)
                 FROM public.lettrage_lien k
                WHERE k.cabinet_id = NEW.cabinet_id AND k.dossier_id = NEW.dossier_id
                  AND ((k.debit_ecriture_id = cote.ecriture_id
                        AND k.debit_position = cote.position)
                       OR (k.credit_ecriture_id = cote.ecriture_id
                           AND k.credit_position = cote.position))
                  AND NOT EXISTS (
                      SELECT 1 FROM public.lettrage_rupture r
                       WHERE r.cabinet_id = k.cabinet_id AND r.dossier_id = k.dossier_id
                         AND r.lettrage_id = k.lettrage_id)), 0) < 0 THEN
            RAISE EXCEPTION 'lien de lettrage : résiduel négatif'
                USING ERRCODE = 'check_violation';
        END IF;
    END LOOP;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION lettrage_lien_controle() FROM PUBLIC;
