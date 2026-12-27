-- Lectures du dépôt par courriel : fuseau du dossier et empreinte de la version propre (L4, PR
-- 14b-2b-1 ; ADR 0044 amendement du 2026-12-25 ; ADR 0027 et 0030 ; plage L4 `0680`–`0689`).
--
-- Le dépôt d'une pièce reçue par courriel pose, comme tout dépôt, la fin de rétention de l'objet
-- sous verrou : l'année de rétention est celle du paquet du pays **à la date du jour du dossier,
-- lue dans le fuseau du dossier** (ADR 0027 : jamais celle d'UTC ; `ContexteDossier::date_du_jour`).
--
-- 1. `dossier.fuseau` : sans lui, le dépôt par courriel devrait deviner la date (UTC) et pourrait,
--    autour d'un changement d'année, choisir une autre version du paquet que le dépôt du cabinet ou
--    du portail pour la même pièce. La 14b-2a n'avait accordé que `pays` (`0684`). Jamais le nom,
--    la devise ni la langue du dossier.
-- 2. `parametres_fiscaux_dossier.empreinte` : une version propre du dossier se **relit contrôlée**
--    (ADR 0030, `version_depuis_ligne` : l'empreinte du contenu doit être celle de la colonne, une
--    ligne altérée est une donnée incohérente et la lecture échoue fermée). `0684` n'accordait pas
--    l'empreinte, ce qui aurait obligé à croire le contenu sans le vérifier. Toujours ni `id`, ni
--    `cree_par`, ni `cree_le`, ni `motif`.
--
-- Lecture seule, sous la RLS du cabinet et du dossier du contexte (rien n'est lisible sans contexte).
GRANT SELECT (fuseau) ON dossier TO sigma_courriel;
GRANT SELECT (empreinte) ON parametres_fiscaux_dossier TO sigma_courriel;
