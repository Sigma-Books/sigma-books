-- Droits du rôle `sigma_ia` (L4, PR 5 ; ADR 0037 point 2 ; règle absolue 6, lecture confirmée par
-- le mainteneur le 2026-12-08, plan C18). Le rôle est créé par l'approvisionnement du cluster
-- (`sql/approvisionnement.sql`), comme `sigma_lecture_audit` : cette migration suppose qu'il
-- existe (sinon les `GRANT` échouent : relancer `scripts/preparer-base.sh`).
--
-- Principe : l'IA **lit** de quoi proposer et **écrit des propositions et des données dérivées**,
-- en ajout seul, sans aucun effet comptable avant la validation humaine. Elle n'a **aucun droit**
-- sur les écritures validées (hors lecture), le lettrage, le pointage, l'échéancier, le référentiel,
-- les tiers, les comptes, les journaux. La liste exacte est celle de `catalogue/acteur_ia.toml`, que
-- le test de catalogue compare aux droits réels (tout droit non listé fait échouer la CI).
--
-- Les tables du traitement des pièces (`traitement_piece`, `analyse_piece` : `0607`, `0608` ;
-- `derive_piece` : `0609`) portent des numéros supérieurs à cette migration, qui ne peut donc pas
-- les nommer sur une base neuve : leurs droits sont dans `0690_droits_sigma_ia_traitement.sql`.
--
-- Les politiques RLS existantes sont `FOR ALL` sans clause `TO` : elles s'appliquent déjà à
-- `sigma_ia` (cabinet ET dossier du contexte, `USING` et `WITH CHECK`) ; c'est le `GRANT` qui borne
-- le rôle. Les tables que L4 crée plus tard ajoutent leurs droits dans leur propre migration et
-- leur ligne au catalogue (une table accessible à l'IA exige un amendement de l'ADR 0037).
GRANT USAGE ON SCHEMA public TO sigma_ia;

-- Lecture seule : écritures validées et leurs lignes et liens de pièces (historique d'un tiers,
-- spec §8.5), plan des comptes, tiers et coordonnées bancaires (contrôle d'anomalie), journaux,
-- paramètres du dossier (`dossier` : pays, devise de tenue, lue aussi par le déclencheur de
-- devise des lignes de brouillon ; `parametres_fiscaux_dossier`), pièces (métadonnées) et pages
-- dérivées (`0690`), puis lecture seule de l'appariement (spec §9.4) : relevés, échéances, lettrage,
-- pointage.
GRANT SELECT ON
    ecriture_validee, ecriture_validee_ligne, ecriture_validee_piece,
    compte, journal, tiers, tiers_compte_bancaire,
    dossier, parametres_fiscaux_dossier,
    piece,
    ligne_releve, echeance_ligne,
    lettrage, lettrage_lien, lettrage_rupture,
    pointage, pointage_releve, pointage_ecriture, pointage_rupture
TO sigma_ia;

-- Écriture : INSERT seul (jamais UPDATE ni DELETE : le cabinet seul corrige un brouillon), avec
-- SELECT parce que le pipeline relit ce qu'il a écrit (idempotence, plafonds, reprise).
-- `brouillon_contributeur` : le créateur y est inscrit, sans quoi la séparation des tâches
-- (ADR 0028) ne verrait pas l'IA.
GRANT SELECT, INSERT ON
    brouillon, brouillon_ligne, brouillon_piece, brouillon_contributeur
TO sigma_ia;

-- Audit de ses actions : l'entrée s'écrit dans la transaction de l'action (ADR 0014). Entrées
-- en INSERT seul ; tête de chaîne de dossier : SELECT, INSERT et UPDATE des seules colonnes de
-- tête (`SELECT … FOR UPDATE` l'exige), comme le rôle applicatif (`0003`). Portée dossier
-- seulement : l'IA n'agit que sur le dossier d'une tâche.
GRANT INSERT ON audit_dossier TO sigma_ia;
GRANT SELECT, INSERT ON audit_tete_dossier TO sigma_ia;
GRANT UPDATE (rang, empreinte) ON audit_tete_dossier TO sigma_ia;
