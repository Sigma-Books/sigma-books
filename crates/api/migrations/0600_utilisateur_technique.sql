-- Utilisateurs techniques (L4, PR 5 ; ADR 0037 point 4). Plage L4 `0600`–`0604` : acteur IA.
--
-- Un utilisateur technique est l'identité que portent `cree_par`, `deposee_par` et l'audit pour
-- une fonction de l'instance, pas un compte : `ia` (l'acteur IA, `AgentIA` pour Cedar) et
-- `depot_courriel` (pièces reçues par courriel, ADR 0042). Un seul par code et par instance.
-- Il n'a aucun droit propre. Moteurs de référence : Odoo `base.user_root`
-- (`odoo/addons/base/data/res_users_data.xml:4-11`, `SUPERUSER_ID`, `odoo/orm/utils.py:19`) et
-- Tryton `root` (`trytond/res/user.xml:6-11`) ont aussi un utilisateur technique distinct des
-- humains, mais lui donnent tous les droits : écart assumé, ici aucun (choix Sigma).
--
-- `courriel` et `nom` sont obligatoires (`0001`) : constants et non personnels. Le courriel est
-- une adresse réservée et non routable (`<code>@technique.invalid`, domaine `.invalid` de la
-- RFC 2606) ; `crate::courriel` refuse ce domaine à toute saisie.
ALTER TABLE utilisateur ADD COLUMN technique text
    CONSTRAINT utilisateur_technique_code CHECK (technique IN ('ia', 'depot_courriel'));

ALTER TABLE utilisateur ADD CONSTRAINT utilisateur_technique_constant CHECK (
    CASE
        WHEN technique IS NULL THEN lower(courriel) NOT LIKE '%@technique.invalid'
        ELSE courriel = technique || '@technique.invalid'
             AND nom = CASE technique WHEN 'ia' THEN 'Assistant IA'
                                      ELSE 'Dépôt par courriel' END
    END
);
CREATE UNIQUE INDEX utilisateur_technique_unique ON utilisateur (technique)
    WHERE technique IS NOT NULL;

-- Le rôle applicatif ne peut pas créer d'utilisateur technique : l'insertion ne nomme plus la
-- colonne `technique` (les deux lignes de l'instance sont créées ci-dessous, une fois pour toutes).
REVOKE INSERT ON utilisateur FROM sigma_application;
GRANT INSERT (id, courriel, nom, cree_le) ON utilisateur TO sigma_application;

-- Visibilité (ADR 0037 point 4) : la RLS de `utilisateur` (`0001`) ne montre que l'utilisateur
-- du contexte et les membres du cabinet ; un utilisateur sans appartenance serait invisible. Cette
-- politique ne rend visibles que les lignes techniques, constantes et sans donnée de personne
-- (libellé et adresse réservée) : elle ne lit donc aucun contexte (exception du catalogue,
-- `catalogue/acteur_ia.toml`). Les contrôles de clé étrangère ignorent la RLS : les insertions
-- de `cree_par` réussissent sans elle ; elle sert à joindre et à afficher l'auteur.
CREATE POLICY utilisateur_technique_lecture ON utilisateur
    FOR SELECT
    USING (technique IS NOT NULL);

-- Les deux lignes de l'instance. Identifiants tirés à la création, propres à chaque instance.
-- La RLS de `utilisateur` n'admet l'insertion que dans le contexte d'un cabinet : le contexte
-- ci-dessous est local à cette transaction et ne désigne aucun cabinet réel.
SELECT set_config('sigma.cabinet', gen_random_uuid()::text, true);
INSERT INTO utilisateur (id, courriel, nom, technique) VALUES
    (gen_random_uuid(), 'ia@technique.invalid', 'Assistant IA', 'ia'),
    (gen_random_uuid(), 'depot_courriel@technique.invalid', 'Dépôt par courriel', 'depot_courriel');
SELECT set_config('sigma.cabinet', '', true);
