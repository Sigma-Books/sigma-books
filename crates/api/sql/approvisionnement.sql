-- Approvisionnement PostgreSQL de Sigma Books (ADR 0011).
--
-- Crée les six rôles et la base, puis fixe leurs droits au niveau du cluster.
-- Un rôle se crée au niveau du cluster et le rôle de migration n'a pas CREATEROLE :
-- ce n'est donc pas une migration. Le script est exécuté par un super-utilisateur
-- (en développement et en CI), avant `sqlx migrate run`. Il est idempotent.
--
-- Il ne contient aucun mot de passe. Ceux des rôles sont lus dans l'environnement par
-- `\getenv` (psql 15 ou plus) : ils ne figurent ni dans le dépôt, ni dans les arguments de la
-- commande (visibles par `ps`). Le super-utilisateur s'authentifie par les variables libpq
-- (`PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD`) ou un fichier `~/.pgpass`.
--
--   SIGMA_MDP_MIGRATION=… SIGMA_MDP_APPLICATION=… SIGMA_MDP_LECTURE_AUDIT=… \
--   psql -X -d postgres -v ON_ERROR_STOP=1 -v base=sigma_books \
--        -f crates/api/sql/approvisionnement.sql
--
-- (scripts/preparer-base.sh fait cet appel.)
--
-- Rôles :
--   sigma_migration      propriétaire de la base, du schéma et des tables ; `sqlx migrate` seulement.
--   sigma_application    rôle du binaire `api` ; droits posés table par table par les migrations.
--   sigma_lecture_audit  lecture du journal d'audit (ADR 0014) ; droits posés par les migrations.
--   sigma_ia             pipeline IA (L4, ADR 0037) : lecture ciblée et écriture en ajout seul de
--                        propositions ; droits posés par les migrations (`0603`) et listés au
--                        catalogue (`catalogue/acteur_ia.toml`). Mot de passe facultatif : sans
--                        `SIGMA_MDP_IA`, le rôle existe mais ne peut pas se connecter (NOLOGIN) :
--                        l'IA est inactive tant que l'exploitant ne lui donne pas d'identifiants.
--   sigma_portail       portail client (L4, ADR 0042) : lecture d'une liste blanche de tables et
--                        dépôt de pièces en ajout seul ; droits posés par les migrations (`0664`) et
--                        listés au catalogue (`catalogue/portail.toml`). Mot de passe facultatif :
--                        sans `SIGMA_MDP_PORTAIL`, le rôle existe mais ne peut pas se connecter
--                        (NOLOGIN) : le portail est inactif tant que l'exploitant ne lui donne pas
--                        d'identifiants.
--   sigma_courriel      dépôt par courriel (L4, ADR 0044) : réception d'un message signé par le
--                        relais, recherche de l'adresse par l'empreinte de son jeton, dépôt des
--                        pièces jointes en ajout seul ; droits posés par les migrations (`0684`) et
--                        listés au catalogue (`catalogue/courriel.toml`). Mot de passe facultatif :
--                        sans `SIGMA_MDP_COURRIEL`, le rôle existe mais ne peut pas se connecter
--                        (NOLOGIN) : le dépôt par courriel est inactif tant que l'exploitant ne lui
--                        donne pas d'identifiants.
-- Aucun n'a SUPERUSER, BYPASSRLS, CREATEROLE, CREATEDB ni REPLICATION.

\set ON_ERROR_STOP on

\if :{?base}
\else
  \echo 'approvisionnement : variable « base » manquante (-v base=...)'
  SELECT 1 / 0 AS variable_manquante;
\endif

-- Mots de passe, depuis l'environnement ; absents ou vides : arrêt.
\getenv mdp_migration SIGMA_MDP_MIGRATION
\getenv mdp_application SIGMA_MDP_APPLICATION
\getenv mdp_lecture_audit SIGMA_MDP_LECTURE_AUDIT
\getenv mdp_ia SIGMA_MDP_IA
\getenv mdp_portail SIGMA_MDP_PORTAIL
\getenv mdp_courriel SIGMA_MDP_COURRIEL
\if :{?mdp_migration}
\else
  \echo 'approvisionnement : SIGMA_MDP_MIGRATION absente de l''environnement'
  SELECT 1 / 0 AS variable_manquante;
\endif
\if :{?mdp_application}
\else
  \echo 'approvisionnement : SIGMA_MDP_APPLICATION absente de l''environnement'
  SELECT 1 / 0 AS variable_manquante;
\endif
\if :{?mdp_lecture_audit}
\else
  \echo 'approvisionnement : SIGMA_MDP_LECTURE_AUDIT absente de l''environnement'
  SELECT 1 / 0 AS variable_manquante;
\endif

-- Mot de passe de `sigma_ia` : facultatif (voir l'en-tête) ; présent, il ne peut pas être vide.
\if :{?mdp_ia}
  SELECT :'mdp_ia' = '' AS mdp_ia_vide \gset
  \if :mdp_ia_vide
    \echo 'approvisionnement : SIGMA_MDP_IA est vide (la retirer pour un rôle sans connexion)'
    SELECT 1 / 0 AS mot_de_passe_vide;
  \endif
\endif

-- Mot de passe de `sigma_portail` : facultatif, même règle.
\if :{?mdp_portail}
  SELECT :'mdp_portail' = '' AS mdp_portail_vide \gset
  \if :mdp_portail_vide
    \echo 'approvisionnement : SIGMA_MDP_PORTAIL est vide (la retirer pour un rôle sans connexion)'
    SELECT 1 / 0 AS mot_de_passe_vide;
  \endif
\endif

-- Mot de passe de `sigma_courriel` : facultatif, même règle.
\if :{?mdp_courriel}
  SELECT :'mdp_courriel' = '' AS mdp_courriel_vide \gset
  \if :mdp_courriel_vide
    \echo 'approvisionnement : SIGMA_MDP_COURRIEL est vide (la retirer pour un rôle sans connexion)'
    SELECT 1 / 0 AS mot_de_passe_vide;
  \endif
\endif

SELECT :'mdp_migration' = '' OR :'mdp_application' = '' OR :'mdp_lecture_audit' = '' AS mdp_vide \gset
\if :mdp_vide
  \echo 'approvisionnement : un mot de passe est vide'
  SELECT 1 / 0 AS mot_de_passe_vide;
\endif

-- Rôles : créés s'ils manquent, puis attributs et mot de passe (re)fixés à chaque passage.
SELECT format('CREATE ROLE %I', nom)
FROM (VALUES ('sigma_migration'), ('sigma_application'), ('sigma_lecture_audit'), ('sigma_ia'),
             ('sigma_portail'), ('sigma_courriel'))
     AS r (nom)
WHERE NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname = r.nom)
\gexec

ALTER ROLE sigma_migration WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
    PASSWORD :'mdp_migration';
ALTER ROLE sigma_application WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
    PASSWORD :'mdp_application';
ALTER ROLE sigma_lecture_audit WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
    PASSWORD :'mdp_lecture_audit';
\if :{?mdp_ia}
  ALTER ROLE sigma_ia WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD :'mdp_ia';
\else
  ALTER ROLE sigma_ia WITH NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD NULL;
\endif

\if :{?mdp_portail}
  ALTER ROLE sigma_portail WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD :'mdp_portail';
\else
  ALTER ROLE sigma_portail WITH NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD NULL;
\endif

\if :{?mdp_courriel}
  ALTER ROLE sigma_courriel WITH LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD :'mdp_courriel';
\else
  ALTER ROLE sigma_courriel WITH NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB NOREPLICATION
      PASSWORD NULL;
\endif

-- Base : créée si elle manque, possédée par le rôle de migration (le schéma `public`
-- appartient à `pg_database_owner`, donc à lui).
SELECT format('CREATE DATABASE %I OWNER sigma_migration', :'base')
WHERE NOT EXISTS (SELECT 1 FROM pg_catalog.pg_database WHERE datname = :'base')
\gexec

ALTER DATABASE :"base" OWNER TO sigma_migration;

-- Connexion réservée aux six rôles ; aucun objet temporaire pour personne d'autre que le propriétaire.
REVOKE ALL ON DATABASE :"base" FROM PUBLIC;
GRANT CONNECT ON DATABASE :"base" TO sigma_migration, sigma_application, sigma_lecture_audit,
    sigma_ia, sigma_portail, sigma_courriel;
