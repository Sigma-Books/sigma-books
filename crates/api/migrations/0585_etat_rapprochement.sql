-- États de rapprochement figés (L3-23, PR 13b de `docs/lots/L3.md` ; ADR 0034 point 9 et
-- précisions de la PR 13b ; spec §9.5 et §15.1).
--
-- Un figement calcule l'état d'un compte de trésorerie à une date D sur ce qui est visible
-- **à l'instant** (bornes : rang d'opération `rang_registre` et rang d'import `rang_imports`, lus
-- sous le compteur du compte ; rang de chaîne des écritures validées `rang_chaine`), le
-- sérialise sous la forme canonique `etat-rapprochement-v1` (`docs/integrite/`), le stocke comme
-- **pièce interne** (WORM, empreinte SHA-256 : ADR 0015) et l'inscrit ici, **en ajout seul** : un
-- nouveau figement pour le même (compte, date) s'ajoute, l'ancien reste. Aucun verrou des
-- pointages après figement (B3, choix Sigma : aucun moteur n'en a) : rompre un pointage pris dans
-- un état figé **avertit** (`pointage_fige`), il ne le refuse pas ; un pointage est pris dans
-- l'état E si son rang est au plus `E.rang_registre` et toutes ses lignes datées au plus `E.date_etat`.
-- L'état est un **instantané** du calcul de son instant (`fige_le`), non une promesse de rejeu.
--
-- Les montants repris ici sont ceux de la pièce (lecture paginée sans relire l'objet) ; la pièce
-- fait foi. Contraintes : formule de l'écart et identité du rapprochement (`écart = ouverture
-- comptable − ouverture du relevé`, ADR 0034 amendement du 2026-11-27).
--
-- Isolation (ADR 0011) : RLS activée et forcée, politique `FOR ALL` par cabinet et dossier en
-- `USING` et `WITH CHECK`, clés étrangères composites incluant le dossier, `GRANT` minimaux (ni
-- UPDATE ni DELETE), aucune fonction `SECURITY DEFINER`.

CREATE TABLE etat_rapprochement (
    cabinet_id uuid NOT NULL,
    dossier_id uuid NOT NULL,
    id uuid NOT NULL,
    compte_tresorerie_id uuid NOT NULL,
    date_etat date NOT NULL,
    -- Dernier rang d'opération du registre de pointage pris en compte (0 : aucune opération).
    rang_registre bigint NOT NULL CHECK (rang_registre >= 0),
    -- Dernier rang d'import de relevé du compte pris en compte (0 : aucun).
    rang_imports bigint NOT NULL CHECK (rang_imports >= 0),
    -- Dernier rang de la chaîne des écritures validées du dossier pris en compte (0 : aucune).
    rang_chaine bigint NOT NULL CHECK (rang_chaine >= 0),
    ouverture_releve numeric NOT NULL,
    ouverture_comptable numeric NOT NULL,
    solde_releve numeric NOT NULL,
    solde_comptable numeric NOT NULL,
    non_pointe_releve numeric NOT NULL,
    non_pointe_comptable numeric NOT NULL,
    ecart numeric NOT NULL,
    suspens_releve integer NOT NULL CHECK (suspens_releve >= 0),
    suspens_comptable integer NOT NULL CHECK (suspens_comptable >= 0),
    piece_id uuid NOT NULL,
    fige_par uuid NOT NULL REFERENCES utilisateur (id),
    fige_le timestamptz NOT NULL,
    PRIMARY KEY (cabinet_id, dossier_id, id),
    -- Une pièce ne fige qu'un état.
    UNIQUE (cabinet_id, dossier_id, piece_id),
    FOREIGN KEY (cabinet_id, dossier_id) REFERENCES dossier (cabinet_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, compte_tresorerie_id)
        REFERENCES compte_tresorerie (cabinet_id, dossier_id, id),
    FOREIGN KEY (cabinet_id, dossier_id, piece_id) REFERENCES piece (cabinet_id, dossier_id, id),
    CHECK (ecart = (solde_comptable - non_pointe_comptable) - (solde_releve - non_pointe_releve)),
    CHECK (ecart = ouverture_comptable - ouverture_releve)
);
-- Lecture paginée par compte (dates décroissantes) et recherche des états qui couvrent un
-- pointage (`pointage_fige`).
CREATE INDEX etat_rapprochement_compte
    ON etat_rapprochement (cabinet_id, dossier_id, compte_tresorerie_id, date_etat, id);

ALTER TABLE etat_rapprochement ENABLE ROW LEVEL SECURITY;
ALTER TABLE etat_rapprochement FORCE ROW LEVEL SECURITY;
CREATE POLICY etat_rapprochement_tenant ON etat_rapprochement
    FOR ALL
    USING (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    )
    WITH CHECK (
        cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid
        AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid
    );

-- Ajout seul (catalogue `rapprochement.toml`).
GRANT SELECT, INSERT ON etat_rapprochement TO sigma_application;

-- Seconde barrière, derrière l'API : l'état est inscrit **sous le compteur** du compte (rang 8 de
-- l'ordre des verrous, ADR 0032 point 8), sur le registre et les imports de cet instant
-- (`rang_registre` et `rang_imports` égaux aux rangs du compteur) ; sa pièce est une pièce
-- **interne** non écartée. Une ligne hors du dossier du contexte est laissée à la politique
-- (`WITH CHECK` la refuse) : le contrôle ne la lirait pas, sous RLS. Fonction ordinaire (droits
-- de l'appelant, sous RLS), `EXECUTE` retiré à PUBLIC.
CREATE FUNCTION etat_rapprochement_controle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
DECLARE
    dernier bigint;
    imports bigint;
BEGIN
    IF NEW.cabinet_id IS DISTINCT FROM NULLIF(current_setting('sigma.cabinet', true), '')::uuid
       OR NEW.dossier_id IS DISTINCT FROM NULLIF(current_setting('sigma.dossier', true), '')::uuid
    THEN
        RETURN NEW;
    END IF;
    SELECT c.dernier_rang, c.imports INTO dernier, imports FROM public.compteur_pointage c
     WHERE c.cabinet_id = NEW.cabinet_id AND c.dossier_id = NEW.dossier_id
       AND c.compte_tresorerie_id = NEW.compte_tresorerie_id
       FOR UPDATE;
    IF COALESCE(dernier, 0) <> NEW.rang_registre OR COALESCE(imports, 0) <> NEW.rang_imports THEN
        RAISE EXCEPTION 'état de rapprochement : registre de pointage périmé'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM public.piece p
                    WHERE p.cabinet_id = NEW.cabinet_id AND p.dossier_id = NEW.dossier_id
                      AND p.id = NEW.piece_id AND p.nature = 'interne'
                      AND p.ecartee_le IS NULL) THEN
        RAISE EXCEPTION 'état de rapprochement : pièce interne attendue'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION etat_rapprochement_controle() FROM PUBLIC;

CREATE TRIGGER etat_rapprochement_controle
    BEFORE INSERT ON etat_rapprochement
    FOR EACH ROW EXECUTE FUNCTION etat_rapprochement_controle();
