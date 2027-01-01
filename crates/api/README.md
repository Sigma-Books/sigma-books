# crate `api` — base de données et serveur en développement

Socle PostgreSQL de l'ADR 0011 : rôles, migrations, RLS forcée, contexte de tenant. Ce guide sert
à démarrer une base locale, l'approvisionner, la migrer, préparer les métadonnées `sqlx`, lancer
les tests d'isolation et le serveur.

## Rôles

| Rôle | Usage |
|---|---|
| `sigma_migration` | Propriétaire de la base, du schéma et des tables. `sqlx migrate` seulement, jamais à l'exécution. |
| `sigma_application` | Binaire `api`. Non propriétaire, sans `CREATE`, sous RLS. Droits posés table par table par les migrations. |
| `sigma_lecture_audit` | Lecture du journal d'audit (ADR 0014) : `SELECT` seul sur les quatre tables d'audit, pool distinct du binaire. |
| `sigma_ia` | Pipeline IA (L4, ADR 0037) : lecture ciblée et insertion seule de propositions (brouillon, données dérivées), **aucun droit** sur le comptable validé, le lettrage, le pointage, le référentiel ; liste exacte au catalogue (`catalogue/acteur_ia.toml`). Pool distinct, `SIGMA_URL_BASE_IA` (lue par la PR qui démarre le pipeline). Sans `SIGMA_MDP_IA`, le rôle est créé sans connexion possible : l'IA reste inactive. |
| `sigma_portail` | Portail client (L4, ADR 0042) : `INSERT` d'une pièce de source `portail`, de son dépôt idempotent, de sa première ligne de traitement et de sa tâche d'analyse ; lecture de **ses seuls** dépôts, suivi, états de traitement et affectation (politiques `0669` et `0670`), et du décompte sans identité des dépôts du dossier. **Aucune lecture** de `piece`, du comptable, des sessions ni des utilisateurs ; liste exacte au catalogue (`catalogue/portail.toml`), bornes propres au rôle par déclencheurs (`0663`). Pool distinct, `SIGMA_URL_BASE_PORTAIL` ; le serveur ne démarre pas si le rôle est trop privilégié. Sans `SIGMA_MDP_PORTAIL`, le rôle est créé sans connexion possible : le portail reste inactif (ses routes répondent 404). |
| `sigma_courriel` | Dépôt par courriel (L4, ADR 0044 ; migrations `0681`–`0684`) : recherche de l'adresse **par présentation de l'empreinte** de son jeton (`sigma.jeton_adresse`, politique `adresse_depot_porteur`), jamais lecture de l'empreinte ; `INSERT` des courriels reçus et de leur verdict par pièce, d'une pièce de source `courriel`, de sa première ligne de traitement et de sa tâche d'analyse ; file d'attente des messages bruts et compteurs agrégés (tables d'instance, `sigma.travail = 'courriel'`). **Aucune lecture** de `piece`, du comptable, des sessions ni des utilisateurs ; liste exacte au catalogue (`catalogue/courriel.toml`). Sans `SIGMA_MDP_COURRIEL`, le rôle est créé sans connexion possible : le dépôt par courriel est inactif. |

Aucun n'a `SUPERUSER`, `BYPASSRLS`, `CREATEROLE` ni `CREATEDB`. Ils sont créés par
l'**approvisionnement** (`sql/approvisionnement.sql`, exécuté par un super-utilisateur), pas par
une migration : un rôle se crée au niveau du cluster et le rôle de migration n'a pas `CREATEROLE`.

## Fichiers

| Fichier | Contenu |
|---|---|
| `sql/approvisionnement.sql` | Rôles, base, droits de connexion. Mots de passe lus dans l'environnement (`\getenv`), aucun dans le dépôt. |
| `migrations/` | Migrations `sqlx` : tables, RLS, politiques, `GRANT`. Numéros par plage de voie (« Migrations » ci-dessous). |
| `catalogue/<module>.toml` | Listes justifiées lues par le test de catalogue, un fichier par module (`socle`, `organisation`, `audit`, `sessions`, `facteurs`, `acteur_ia`…) : tables d'instance, tables de dossier sans dossier en contexte, lecture de ses cabinets, tables en ajout seul, fonctions `SECURITY DEFINER`. Une table n'est déclarée qu'une fois, tous fichiers confondus ; seule la liste `ajout_seul` se combine avec une autre (journal d'instance en ajout seul, ADR 0017). |
| `../../scripts/preparer-base.sh` | Approvisionnement puis migrations (développement et CI). |
| `../../.sqlx/` | Métadonnées des requêtes `query!`, versionnées : la compilation se passe de base. |

## Démarrer

Prérequis : Docker, `psql` 15 ou plus (`\getenv`), et `sqlx-cli` à la version de la CI :

```sh
cargo install sqlx-cli --locked --version 0.9.1 --no-default-features --features postgres,rustls
```

1. Copier `.env.example` (racine du dépôt) en `.env`, ignoré par Git, et remplacer chaque
   `changez-moi` par une valeur locale. Charger le fichier dans le shell :
   ```sh
   set -a; . ./.env; set +a
   ```
2. Démarrer PostgreSQL 17 (même version majeure que la CI), joignable de la seule machine :
   ```sh
   docker run -d --name sigma-books-pg -p 127.0.0.1:5432:5432 \
     -e POSTGRES_PASSWORD="$PGPASSWORD" postgres:17
   ```
3. Approvisionner et migrer (idempotent). Aucun mot de passe ne passe en argument de commande :
   psql lit ceux des rôles par `\getenv`, le super-utilisateur s'authentifie par `PGPASSWORD`
   (ou `~/.pgpass`), sqlx-cli reçoit `DATABASE_URL` par l'environnement.
   ```sh
   scripts/preparer-base.sh
   ```
4. Après toute modification d'une requête `query!` ou d'une migration, régénérer et versionner
   `.sqlx/` :
   ```sh
   cargo sqlx prepare --workspace
   ```

Sans base, la compilation lit `.sqlx/` (`SQLX_OFFLINE=true` force ce mode quand `DATABASE_URL`
est définie).

## Migrations

Chaque voie de travail numérote ses migrations dans sa **plage réservée** : deux voies ne
prennent jamais le même numéro.

| Plage | Voie |
|---|---|
| `0001` à `0099` | Socle déjà fusionné (organisation, identifiants, audit, sessions) |
| `0100` à `0199` | Authentification (PR 8b `0100`, 8c `0101`, 9a `0102`) |
| `0200` à `0299` | Comptabilité (PR 11, 13, 14) |
| `0300` à `0399` | Pièces (PR 12) |
| `0400` à `0499` | Intégrité et horodatage (PR 15) |
| `0500` à `0599` | Tiers et trésorerie (lot L3, plan `docs/lots/L3.md`, ADR 0031 à 0034) : sous-plages ci-dessous |
| `0600` à `0699` | IA et portail (lot L4, plan `docs/lots/L4.md`, ADR 0035 à 0043) : sous-plages ci-dessous |

Sous-plages de la voie L3 (réservées par la PR 2 du lot ; une PR n'écrit que dans sa sous-plage) :

| Sous-plage | Contenu |
|---|---|
| `0500`–`0509` | Tiers : fiche, identifiants, contacts, adresses, banques, fusion, anonymisation (PR 7a : `0500`–`0504` ; PR 7b : `0505` fusion, rupture, vue `tiers_resolu` ; `0506` anonymisation ; `0595` lettrage d'un tiers fusionné) |
| `0510`–`0519` | Conditions de règlement, `brouillon_ligne.date_echeance`, `echeance_ligne`, `echeance_report` (PR 8 : `0510`–`0514`) |
| `0520`–`0539` | Lettrage : `lettrage`, `lettrage_lien`, `lettrage_rupture`, `compteur_lettrage`, règles (PR 9a : `0520`–`0529`, dont `0520` `lettrage` ; PR 9b : `0530`–`0539`, dont `0530` `regle_lettrage`) |
| `0540`–`0559` | Comptes de trésorerie (PR 11 : `0540` `compte_tresorerie`, `0541` `arrete_caisse` ; `0542`–`0549` libres) |
| `0560`–`0579` | Profils, relevés importés, lignes de relevé, règles et propositions (PR 12a : `0560`–`0569`, dont `0560` type `text/csv` de `piece`, `0561` `profil_releve`, `0562` `depot_releve` ; PR 12b : `0570`–`0579`, dont `0570` `compteur_pointage`, `0571` `releve_import` et `ligne_releve`, `0572` `regle_releve`, `0573` `compte_role_dossier`, `0574` `proposition_releve` ; PR 14 : `0575` `regle_prelevement`, `0576` `proposition_prelevement`, ses lignes et ses contrôles) |
| `0580`–`0589` | Pointage, `etat_rapprochement` (PR 13a : `0580`–`0584`, dont `0580` `pointage` et colonne `dernier_rang` de `compteur_pointage`, `0581` `pointage_releve` et `pointage_ecriture`, `0582` `pointage_rupture`, `0583` déclencheurs de contrôle, `0584` contrôles différés des liens et garde des rangs ; PR 13b : `0585` `etat_rapprochement` et son déclencheur de contrôle) |
| `0590`–`0599` | Alertes de L3 (PR 15 : `0590`, nature `surveillance` et huit sujets de `tache`, colonne `releve_import.soldes_ambigus` ; `0596` nature `lettrage` : application automatique du lettrage par événements), correctifs (`0591` motif d'archivage d'un tiers facultatif ; `0595` lettrage d'un tiers fusionné) |

Sous-plages de la voie L4 (réservées par la PR 2 du lot, après vérification qu'aucune autre voie ne prend `0600` et au-delà ; une PR n'écrit que dans sa sous-plage) :

| Sous-plage | Contenu |
|---|---|
| `0600`–`0604` | Acteur IA (PR 5) : `0600` utilisateurs techniques (colonne `technique`, les deux lignes de l'instance, politique de lecture), `0601` refus d'appartenance, de facteur et de session pour un utilisateur technique, `0602` colonnes `origine`, `confiance`, `confiance_raisons`, `alertes` du brouillon et déclencheur d'origine, `0603` droits de `sigma_ia` (le rôle lui-même est créé par l'approvisionnement), `0604` déclencheurs : `sigma_ia` n'ajoute lignes, pièces et contributeurs qu'à un brouillon d'origine `ia`. Les droits de `sigma_ia` sur le traitement des pièces (`0607` à `0609`, numéros supérieurs) sont dans `0691` (`0690` : libération de la quarantaine, PR 4c) |
| `0605`–`0609` | Traitement des pièces : source de la pièce (`0605`), nature `analyse` de `tache` (`0606`), `traitement_piece` (`0607`), `analyse_piece` (`0608`) : PR 4a ; dérivés et tâche de purge (`0609`) : PR 4b |
| `0610`–`0619` | Fournisseur (PR 7) : `0610` `parametre_ia_dossier` (interrupteur du dossier, faux par défaut, restriction facultative), `0611` `appel_ia` (ajout seul : réservation puis résultat, aucun contenu), `0612` `consommation_ia_cabinet` (cumul mensuel verrouillé) et droits de `sigma_ia` (ADR 0036 et 0039, amendements de la PR 7) |
| `0620`–`0629` | Extraction et propositions (PR 8 : `0620`–`0624` ; PR 9 : `0625`–`0629`) : `0620` natures de tâche `classification`, `extraction`, `proposition` et leur index d'unicité, `0621` `extraction` (ajout seul, RLS forcée, aucun droit pour le rôle applicatif), `0622` droits de `sigma_ia` (`extraction` en `SELECT, INSERT`, `exercice` en `SELECT`) ; PR 9 : `0625` `proposition_ia` (ajout seul, RLS forcée), `0626` droits de `sigma_ia` (`proposition_ia` en `SELECT, INSERT` ; `SELECT` sur `tiers_identifiant` et `compte_role_dossier`), `0627` réglages d'imputation facultatifs de `parametre_ia_dossier` (seuil d'immobilisation, exemples d'historique, contrôle de montant), `0628` rôle de compte `ecart_change` (ADR 0037 et 0039) ; PR 9b (avoirs) : `0629` types `avoir_achat` et `avoir_vente` dans `extraction.type_document`, lien proposé vers la pièce de la facture d'origine (`proposition_ia.facture_origine_piece_id`) |
| `0630`–`0639` | Déduplication (PR 10a : `0630`–`0633` ; PR 10b : suite) : `0630` `doublon_piece` (paire de pièces en ordre canonique, couche, motif, proposition ; ajout seul, RLS forcée, clés étrangères composites, aucun droit pour le rôle applicatif), `0631` droits de `sigma_ia` (`SELECT, INSERT`), `0632` colonne générée `extraction.total_unite` (partie entière du total) et index `extraction_doublon` (une borne sur `numeric` n'est pas *leakproof* : elle ne sert pas de condition d'index sous RLS), `0633` fenêtre de dates facultative `parametre_ia_dossier.doublon_fenetre_jours` (sans droit d'écriture avant la PR 17) ; PR 10b-1 : `0634` `decision_doublon` (décision humaine, une par proposition, ajout seul, RLS forcée), `0635` droits du rôle applicatif (`SELECT` sur `doublon_piece`, `SELECT, INSERT` sur `decision_doublon` ; rien pour `sigma_ia`) ; `0636`–`0639` : PR 10b-2 (couche 4) |
| `0640`–`0649` | Règles : `regle_imputation` et versions, `correction`, état de règle (PR 11a : `0640`–`0643` ; PR 11b : `0644`, puis `0694` et `0695` dans la plage `0690`–`0699` ; `0645`–`0649` libres). PR 11a : `0640` `regle_imputation` (état, rang, origine ; déclencheurs de naissance et de transition) et `regle_imputation_version` (ajout seul : critère, effet), `0641` instantané de l'imputation proposée dans `proposition_ia` (journal, comptes, TVA ; `SELECT` pour le rôle applicatif), `0642` `observation_proposition`, `correction`, `regle_imputation_correction`, `correction_ecartee` (ajout seul) et déclencheur « règle apprise active seulement avec ses corrections d'origine », `0643` `parametre_ia_dossier.corrections_avant_regle` ; **aucun droit pour `sigma_ia`** (ADR 0041 et 0037, amendements du 2026-12-21) ; `0644` activation humaine (PR 11b : déclencheur `modifie_par` non nul et séparation des tâches) ; `0645`–`0649` libres |
| `0650`–`0659` | Relevés extraits, avis de virement, `proposition_rapprochement` (PR 12a : `0650`–`0654` ; PR 12b : `0655`–`0659`). PR 12a-1 : `0650` `releve_extrait` (en-tête d'un relevé lu sur un PDF ou une image, contrôle du solde recalculé, RLS forcée), `0651` `releve_extrait_ligne`, `0652` droits de `sigma_ia` (`SELECT, INSERT` sur les deux tables, rien sur `ligne_releve` ni `releve_import`) ; PR 12b-1 : `0655` `avis_virement` (issue décidée par le code : rapprochement proposé en couche 3 dans `doublon_piece`, sans lien, ou mouvement provisoire ; ajout seul, RLS forcée, aucun droit pour le rôle applicatif), `0656` droits de `sigma_ia` (`avis_virement` en `SELECT, INSERT`, `compte_tresorerie` en `SELECT`, cinq colonnes d'identifiants de `releve_import` et quatre de `depot_releve` en `SELECT`), `0657` `parametre_ia_dossier.rapprochement_fenetre_jours` et `rapprochement_reference_min` (aucune route d'écriture avant la PR 17) ; PR 12b-2 : `0658` `proposition_rapprochement` (ajout seul, RLS forcée, `SELECT, INSERT` pour `sigma_ia`, aucun droit sur `lettrage*` ni `pointage*`), `0659` réglages `engagement_*` de `parametre_ia_dossier` (fenêtre, écart en pour cent, frais fixes ; aucune route d'écriture avant la PR 17) |
| `0660`–`0679` | Portail : accès client aux dossiers, `demande_client`, `reponse_client`, clés d'idempotence, indicateurs (PR 13a : `0660`–`0669` ; suite : `0670`–`0679`). PR 13a : `0660` compte de portail (`utilisateur.portail`, rôle `client` admis, un client n'est ni membre ni affecté par `acces_dossier`, drapeau recopié dans `session.portail`), `0661` `acces_client` (affectation du client à un dossier), `0662` `depot_portail` (registre idempotent, ajout seul) et `suivi_piece_portail` (acceptée, refusée avec motif destiné au client), `0663` bornes du rôle `sigma_portail` (déclencheurs), `0664` droits de `sigma_portail`. Durcissement de la relecture (migrations nouvelles, `0660`–`0664` étant fusionnées : jamais modifiées) : `0665` contrôle d'appartenance du compte de portail après l'insertion (compte illisible refusé), `0666` `acces_client` en action du cabinet (dossier du contexte facultatif) et retrait définitif, `0667` liens figés de `depot_portail` (client, pièce du déposant de source `portail`), `0668` suivi fidèle à l'état réel de la pièce, `0669` lecture du rôle `sigma_portail` bornée à ses propres lignes (`acces_client`, `appartenance`). Suite (PR de suivi) : `0670` même borne pour `depot_portail`, `suivi_piece_portail` et `traitement_piece` (par le registre de dépôt), `SELECT` de quatre colonnes de `depot_portail` pour le rôle applicatif et l'IA, et décompte anonyme des dépôts du dossier (`depot_portail_decompte` : heure arrondie, ni pièce ni déposant) ; PR 13b-1 : `0671` `demande_client`, `demande_client_ligne` (instantané date, montant, devise, libellé nettoyé) et `demande_client_cloture` (ajout seul, `SELECT` seul pour `sigma_portail`, lecture bornée aux demandes adressées au client ; clé d'idempotence de création ; lignes figées par un déclencheur ; « à justifier » = statut `a_justifier` de L3) ; PR 13b-2 : `0672` `reponse_client` (texte canonique `reponse-client-v1` archivé en ajout seul, empreinte SHA-256 ; `INSERT` par colonnes pour `sigma_portail` **seul** (le déclencheur exige ce rôle), `SELECT` seul pour `sigma_application` ; la pièce interne WORM est la PR 13b-2b-1), `0673` clôture `traitee` (remplace le motif `repondue`) ; PR 13b-2b-1 : `0674` `reponse_client_piece` (lien d'une réponse à sa pièce interne WORM, ajout seul, `SELECT` et `INSERT` pour `sigma_application` seul, déclencheur d'empreinte ; une pièce liée ne s'écarte pas), `0675` toute clôture (« traitée » comme « annulée ») exige chaque réponse matérialisée ; suivi : la liste des pièces n'a pas de filtre par type, les pièces de réponse se retrouvent par `reponse_client_piece` (champ `piece` de `GET .../reponses`) ; PR 13b-2b-2 : `0676` pièces jointes à la réponse (`reponse_client_jointe`, ajout seul, `INSERT` par colonnes pour `sigma_portail`, déclencheur de dépôt et d'archive, contrainte différée de complétude) |
| `0680`–`0689` | Dépôt par courriel : `adresse_depot`, `courriel_recu` (PR 14 ; PR 14b-1 : `0680` `adresse_depot`, une adresse vivante par dossier, empreinte seule et illisible du rôle applicatif, fermeture sans suppression ni réouverture ; PR 14b-2a : `0681` `courriel_recu` et `courriel_recu_piece`, `0682` file d'attente bornée (taille, vie, plafonds par la base) et compteurs, **non activée avant la purge, livrée avec le webhook en 14b-2b**, `0683` politique porteur et gardes, `0684` droits de `sigma_courriel` ; PR 14b-2b-1 : purge de la file, sans migration ; PR 14b-2b-1b : traitement, éventuelle `0685` ; PR 14b-2b-2 : le webhook) |
| `0690`–`0699` | Alertes de L4 (nouveaux sujets de `tache`), correctifs (`0690` : libération de la quarantaine, PR 4c ; `0691` : droits de `sigma_ia` sur `traitement_piece`, `analyse_piece`, `derive_piece`, PR 5 ; `0692` : sujet `piece_en_quarantaine` de `tache`, PR 9 ; `0693` : `INSERT` de `parametre_ia_dossier` limité aux colonnes de `0610`, suivi de la PR 9 ; `0694` règle appliquée et règle écartée dans `proposition_ia`, `SELECT` de `sigma_ia` sur les règles, PR 11b ; `0695` paramètres de suspension, sujet `regle_suspendue`, PR 11b ; `0696` `SELECT` du rôle applicatif sur `avis_virement(cabinet_id, dossier_id, brouillon_id)`, PR 12b-4 ; `0697` : colonnes de mesure de qualité d'image de `analyse_piece`, PR 4d-2 ; `0698` : retrait de l'`INSERT` de `sigma_ia` sur `analyse_piece`, PR 4d-2 ; `0699` : rejet d'une proposition de l'IA, déclencheur de `traitement_piece` et table `rejet_proposition`, PR 16a-4 ; **la plage `0690`–`0699` est pleine : les migrations suivantes prennent `0700`+** ; `0700` : rejet d'une règle apprise proposée, table `regle_imputation_rejet` et déclencheurs, PR 17-1) |

Une migration fusionnée n'est **jamais modifiée** : colonne ajoutée, droit élargi ou contrainte nouvelle = **nouvelle** migration (comme `0451` pour `0400`), dans la sous-plage de la voie. Les tables dont dépend la voie (`tiers` en `0200`, `brouillon_ligne` en `0202`, `ecriture_validee` en `0203`, pièces en `0300`) appartiennent à des plages **inférieures déjà fusionnées** : aucune exception de numérotation n'est nécessaire.

Exception, pour la dépendance entre voies décrite ci-dessous : `0350_brouillard_pieces.sql` (voie
comptabilité, PR 13a) lie le brouillard aux pièces (`0300_pieces.sql`) ; elle porte un numéro
supérieur à celui de la voie dont elle dépend, hors de sa plage. Même cas pour
`0351_ecriture_validee_pieces.sql` (PR 13b), qui lie les écritures validées (`0203_validation.sql`,
dans la plage) aux pièces ; `0352_piece_liee_non_ecartee.sql` (déclencheur sur `piece`) en dépend aussi.
`0206_dossier_contexte.sql` (ADR 0027) ajoute au dossier pays, devise de tenue, échelle, fuseau, langue, forme juridique (`UPDATE` accordé, pays et devise figés par déclencheur dès la première écriture ou le premier brouillon), la table des identifiants légaux (`dossier_identifiant_legal`, ajout seul), remplace `CHECK devise <> 'XOF'` des lignes par un déclencheur qui compare à `dossier.devise_tenue`, et admet le format canonique 4. `0207_version_parametres_fiscaux.sql` (ADR 0030) ajoute `brouillon.version_parametres` et contrôle la forme de `ecriture_validee.version_parametres` (`sn-2025.1`, `sn-2025.1+d2`). `0209_pays_fige_pieces.sql` (ADR 0030) refuse aussi le changement de pays d'un dossier qui a des pièces. `0208_parametres_fiscaux_dossier.sql` (ADR 0030) ajoute la table `parametres_fiscaux_dossier` (versions propres à un dossier, ajout seul, RLS) et étend `dossier_contexte_fige` : le pays d'un dossier qui a une version propre ne change plus. `0204_contre_passation.sql` (PR 13c) ne dépend que de `0203` : contraintes d'une contre-passation (et, à l'origine, un index unique sur l'origine). `0205_contre_passations_multiples.sql` lève cette unicité (ADR 0021 point 4, révisé le 2026-11-25) : une écriture validée peut être contre-passée plusieurs fois ; l'index sur l'origine devient non unique.
`0591_tiers_motif_archivage_facultatif.sql` (correctif de L3, ADR 0031 point 5 amendé le 2026-11-28) remplace la contrainte `tiers_archivage` de `0500` : le motif d'archivage devient facultatif.
`0595_lettrage_tiers_resolu.sql` (PR 7b de L3) remplace la fonction du déclencheur de `0520_lettrage.sql` (voie lettrage) pour comparer le tiers résolu de la fusion (`0505`) : numéro supérieur à `0520`, dans la sous-plage des correctifs de L3.
`0450_taches_courriel.sql` (PR 9b) ajoute la nature `courriel` à la table `tache` de `0400`, `0451_alertes.sql` (PR 9c) ses sujets d'alerte : numéros supérieurs à celui de la voie dont elles dépendent, hors de sa plage.

`sqlx migrate` accepte des versions non contiguës et les applique dans l'ordre croissant sur une
base neuve (vérifié avec `sqlx-cli` 0.9.1). Limites :
- sur une base **existante**, une migration de numéro inférieur à la plus haute déjà appliquée
  (par exemple `0105` arrivée après `0200`) est appliquée **après**, sans erreur : l'ordre réel
  diffère alors de celui d'une base neuve. Les migrations de deux plages doivent donc être
  **indépendantes** (aucune ne dépend d'une table ou d'une colonne de l'autre plage) ; une
  dépendance entre voies passe par la fusion de la voie dont on dépend, puis une migration de
  numéro supérieur ;
- une migration appliquée puis retirée des sources (branche abandonnée sur une base de
  développement) fait échouer `sqlx migrate run` (« previously applied but is missing ») :
  recréer la base de développement ;
- une migration fusionnée ne se modifie jamais (somme de contrôle vérifiée par `sqlx`).

## Adresse de dépôt par courriel (L4, PR 14b-1 ; ADR 0042 point 6, ADR 0044)
Routes d'un dossier, action Cedar `GererAdresseDepot` (administrateur seul, relu en base) ; sans `SIGMA_COURRIEL_DEPOT_DOMAINE`, elles répondent 404. La **réception** : travailleur et purge (PR 14b-2b-1 et 14b-2b-1b), puis le **webhook signé** `POST /api/depot-courriel/reception` (PR 14b-2b-2, ADR 0044 amendement du 2026-12-27), absent (404) sans `SIGMA_COURRIEL_FICHIER_SECRET`.

| Route | Effet |
|---|---|
| `GET …/depot-courriel` | `{"active", "id"?, "cree_le"?}` ; jamais l'adresse |
| `POST …/depot-courriel/adresse` | émet l'adresse (jeton de 160 bits, base32) et **ferme l'ancienne** ; 201 `{"id", "adresse", "cree_le", "remplace"}` : **seule fois** où l'adresse se voit |
| `DELETE …/depot-courriel/adresse` | ferme sans remplacer ; **idempotent** : 204 même s'il n'y a rien à fermer, 404 seulement pour un dossier inconnu ou inaccessible |

- Table `adresse_depot` (`0680`) : empreinte SHA-256 seule, **illisible du rôle applicatif** (`SELECT` par colonnes), une adresse vivante par dossier, fermeture sans suppression ni réouverture (déclencheur). `sigma_ia` et `sigma_portail` : aucun droit. `sigma_courriel` : quatre colonnes (jamais l'empreinte), la ligne se trouve par la politique porteur `adresse_depot_porteur` (`0683`).
- Audit chaîné du dossier : identifiants et motif, jamais l'adresse, le jeton ni l'empreinte.

## File de validation (L4, PR 16a ; ADR 0039)
`GET …/dossiers/{dossier}/file-validation[?apres=&limite=]` (`AccederDossier`, les quatre rôles du cabinet ; lecture seule) : les brouillons d'origine `ia` du dossier, par date comptable puis identifiant, avec niveau, raisons et alertes **portés par la base** (écrits par `sigma_ia` seul), pièce, état de la pièce, tiers, doublons sans décision et `eligible_lot` avec ses `motifs_ineligibilite` (codes stables, `base::file_validation::motifs_ineligibilite`, pure : niveau « élevé » et alertes vides, brouillon non retouché par un humain ni « à revoir », proposition cohérente, tiers utilisable, pièce `proposee` non écartée, aucun doublon sans décision, pièce principale non absorbée par une fusion). L'API ne recalcule pas le score : elle relit ce que le niveau inscrit suppose. La validation par lot rejouera la même fonction sous verrou (PR 16a-2).

### Validation par lot des « élevés » (L4, PR 16a-2 ; ADR 0039)
`POST …/file-validation/validation-par-lot` (`ValiderParLot` : administrateur ou valideur, session fraîche) : `{"brouillons":[{"brouillon","version"}]}`, au plus `SIGMA_LOT_ELEVES_MAX` (1 à 100, 50 par défaut ; au-delà, `400 lot_trop_grand` ; le plafond est lu par l'interface dans `limites.lot_eleves_max` de `GET …/file-validation`, PR 16a-5). L'éligibilité de `file-validation` est **rejouée sous verrou** (brouillons, tiers des lignes et des propositions, pièces) ; **tout ou rien** comme le lot L2 : un seul refus et rien n'est écrit, `409 lot_refuse` avec les couples (brouillon, code) de tous les brouillons refusés (chaque brouillon refusé apparaît, avec les codes de la **première étape** qui l'a refusé seulement (version périmée ou identifiant absent, puis éligibilité, puis contrôles de forme et validation : un brouillon périmé n'est pas évalué sur l'éligibilité, un inéligible n'est pas soumis aux contrôles de forme), comme le lot L2) ; sinon `200` avec un résultat par brouillon (`valide` ou `deja_valide`) ; rejeu idempotent (un identifiant déjà validé n'est pas un refus). Code : `serveur/routes/brouillard/lot_eleves.rs` ; tests : `tests/file_validation.rs`.

## Mouvements à justifier par période (L4, PR 13b-4 ; ADR 0042)
`GET …/dossiers/{dossier}/mouvements-a-justifier[?exercice=&periode=&etat=&devise=&limite=&apres=]` (`CreerDemandeClient` : administrateur, valideur, collaborateur ; ni l'auditeur, 403, ni le client, 404 ; lecture seule, aucune trace). Réponse : `lignes` (**ligne par ligne** : `id`, `date`, `montant` décimal signé, `devise`, `libelle` du relevé avec ses `alertes` (texte du fichier, **réservé au cabinet**), `compte_tresorerie` (nom, numéro de compte, journal), `periode`, `etat` et `demande` de la dernière demande), `total` (lignes qui répondent aux filtres) et `suivant` (curseur `apres` = `AAAA-MM-JJ_<id de la dernière ligne>`, absent à la dernière page) ; `synthese` (**même requête de base**, mêmes filtres : par période comptable du dossier, devise et état, avec `lignes`, `entrees`, `sorties`, `demandes`, `reponses`, `pieces` : comptes seulement, jamais le texte des réponses ; `synthese_complete` faux au-delà de 1 000 groupes). Ordre déterministe `date, id` (curseur par clé, sans décalage). `limite` 1 à 100 (50, plafond du produit comme les listes de demandes) ; filtres validés (400) : `etat` (`aucune`, `ouverte`, `repondue`, `traitee`, `annulee`), `devise` (trois lettres, casse et espaces tolérés comme les propositions ; une devise absente du fichier est celle du dossier et se groupe et se filtre avec elle), `exercice` et `periode` (inconnus ou d'un autre dossier : 404). Une date hors de toute période : `periode` absente, dernier groupe de la synthèse. La définition de « à justifier » est écrite **une fois en SQL** (`base/sql_a_justifier.rs`, macro `requete!`), reprise par la liste des lignes d'un import (L3), le choix des lignes d'une demande et ce tableau ; `statut()` de L3 lit désormais la colonne SQL `a_justifier` (il ne recopie plus la règle). Le test d'équivalence compare le tableau à la route des lignes de L3 (même SQL des deux côtés) ; la vérification **indépendante** est un calcul Rust du restant attendu (`restant_attendu`) sur des jeux connus. Synthèse, total et page viennent d'**un seul instantané** (`REPEATABLE READ`, lecture seule). **Coût** : chaque page recalcule synthèse et total sur le périmètre filtré, sans index sur `ligne_releve.date` : linéaire dans le nombre de lignes du dossier (suivi : index `(cabinet, dossier, date)` si besoin). **Prédicat B** (PR 13b-5) : une ligne est « à justifier » si sa dernière proposition est une attente dont le brouillon existe, ou dont l'écriture validée laisse un **résiduel de lettrage** sur le compte d'attente ; `montant` est le **restant à justifier** (le résiduel après un reclassement partiel), `montant_releve` celui du relevé. Une attente reclassée en totalité (lettrage de sa ligne d'attente) n'est plus au tableau ni demandable ; la rupture du lettrage la rétablit ; les demandes déjà créées restent figées. Le compte d'attente désigné est lettrable par sa désignation (lettrage manuel et rupture). Aucune migration. Tests : `tests/demandes_client.rs` (`le_tableau_…`, `le_residuel_de_lettrage_…`), `tests/isolation/demandes_client.rs`.

## Règles d'imputation (L4, PR 11a ; ADR 0041)
Routes d'un dossier, décidées par Cedar (`roles/ia.cedar`) ; le rôle est relu en base pour la saisie et la désactivation. Une règle **saisie** naît active ; une règle **apprise** naît `proposee` (observation des corrections dans la surveillance du dossier) et n'a aucun effet : l'activation (`ActiverRegleApprise`), l'application à l'imputation et la suspension sont la PR 11b (ci-dessous).

| Route | Cedar | Rôles |
|---|---|---|
| `GET …/regles-imputation[?apres=&limite=]`, `GET …/regles-imputation/{regle_imputation}` | `ConsulterReglesImputation` | administrateur, valideur, collaborateur |
| `POST …/regles-imputation` | `CreerRegleImputation` | administrateur, valideur |
| `POST …/regles-imputation/{regle_imputation}/activation` | `ActiverRegleApprise` | administrateur, valideur (séparation des tâches du cabinet : pas l'auteur des corrections d'origine) |
| `POST …/regles-imputation/{regle_imputation}/rejet` | `RejeterRegleApprise` | administrateur, valideur (écart de plus au C14 ; pas de séparation des tâches : rejeter ne donne aucun effet) |
| `POST …/regles-imputation/{regle_imputation}/desactivation` | `DesactiverRegleImputation` | administrateur, valideur |

- Corps de création : `{"tiers"?: uuid, "mot_cle"?: {"mode": "contient"|"expression", "valeur": texte}, "effet": {"compte": numéro, "journal"?: code, "tva"?: [numéros]}, "rang"?: entier}` ; au moins un critère. Contrôles : tiers, journal et comptes **du dossier** (plan du dossier, jamais un numéro en dur) ; compte d'imputation ni collectif ni de TVA ; comptes de TVA désignés par le **paquet** (`ComptesTva`) ; expression linéaire bornée (`formats::motif`, bornes d'instance des relevés). Codes : 422 `regle_imputation_invalide`, `regle_imputation_motif`, `validation_compte_inconnu`, `tiers_inconnu`, `journal_inconnu` ; 409 `regles_imputation_max` (500 par dossier, choix Sigma, aussi pour l'observation), `regle_imputation_etat` (désactivation d'une règle qui n'est ni active ni suspendue).
- **Paramétrable** : nombre de corrections identiques avant une règle (`parametre_ia_dossier.corrections_avant_regle`, défaut du paquet `corrections_avant_regle` = 3, spec §8.8) ; bornes d'un passage d'observation (`SIGMA_REGLES_*`). Aucune valeur de pays.
- Activation (PR 11b, ADR 0041) : règle `proposee` ou `suspendue` seulement (409 `regle_imputation_etat`), 403 si l'auteur des corrections d'origine active avec la séparation des tâches, 422 si le compte cible n'est plus utilisable ; aucune ré-authentification (§21). **Application** : la première règle active qui correspond impute avant l'historique et le modèle ; effet revérifié à chaque application (repli visible : `proposition_ia.regle_ecartee_*`). **Suspension** automatique au-delà du seuil de corrections (paquet : 20 % sur 30 jours, échantillon minimal 5 ; surcharge `parametre_ia_dossier.regle_*_suspension`), alerte `regle_suspendue` aux administrateurs.
- Rejet (PR 17-1, ADR 0041 amendement 17-1, migration `0700`) : corps `{"version": n, "motif": texte}` (`version` du critère vue : 409 `regle_imputation_perimee` ; motif obligatoire, 1 000 octets, jamais dans l'audit) ; règle apprise `proposee` seulement (409 `regle_imputation_etat`), 404 uniforme, **idempotent** (même motif : 200 `deja_rejetee`) ; `rejetee` n'est admis en base que du rôle `sigma_application`, avec la trace de `regle_imputation_rejet` ; la règle rejetée n'est reproposée qu'avec au moins le seuil de corrections **postérieures au rejet** (pas rebloquée à vie) et **ne compte pas** dans le plafond de 500 (les archivées comptent toujours : question ouverte, ADR 0041).
- Audit chaîné de la création, de la désactivation et de la proposition d'une règle apprise : identifiant, origine, état, rang, compte ; **jamais le mot-clé**.

### Paramètres IA du dossier (PR 17-2, ADR 0036 amendement, migration `0701`)

| Route | Action Cedar | Rôles |
|---|---|---|
| `GET …/dossiers/{dossier}/parametres-ia` | `ConsulterParametresIa` | administrateur, valideur, collaborateur, auditeur (jamais le client ; écart au C14) |
| `POST …/dossiers/{dossier}/parametres-ia` | `ParametrerIaDossier` | administrateur seul (relu en base) |

- Lecture : `{"version", "parametres": {…20 paramètres, `null` = pas de réglage…}, "defauts": {…valeur du paquet `parametres-ia.toml` des **cinq** paramètres qui en ont une…}, "modifie_par", "modifie_le"}` ; version 0 = aucun réglage. `ia_active_dossier` n'est que l'interrupteur **du dossier** (l'IA exige aussi l'instance et la politique de localisation). Les décimaux sont des textes. Un paquet illisible est une erreur (500), jamais des défauts absents.
- Écriture : `{"version": n, …}` ; seuls les paramètres cités changent, `null` revient à l'absence de réglage (valeur du paquet si elle existe, sinon comportement de la fonction : défauts de rapprochement et d'engagement dans le code). Verrou optimiste (409 `parametre_ia_perime`), **idempotent** (200 `inchange`), bornes = `CHECK` de la table (422 `parametre_ia_invalide`, `ligne` = rang du paramètre, aussi pour une valeur qui dépasse sa colonne), champ inconnu ou `version` absente : 400. Audit chaîné : version et, par paramètre changé, ancienne et nouvelle valeur.
- **Restent des réglages d'instance** (jamais exposés en écriture) : `SIGMA_IA_ACTIVEE`, la politique de localisation, les plafonds de coût, de pièces et de pages, l'attestation de transfert. Un dossier ne peut que **restreindre** la politique. `sigma_ia` ne peut rien écrire (règle absolue 6). Surcharge durcissante des seuils de qualité d'image (`SIGMA_QUALITE_IMAGE_*`) : PR 17-2b (taille). L'étape `proposition` relit l'interrupteur du dossier avant tout brouillon (`ia_desactivee`).


## Tests

- `cargo test --all` : sans base, les tests de PostgreSQL ne sont pas compilés.
- `cargo test --all --all-features` : active `tests-postgres` (catalogue, RLS, requête, isolation
  par l'API, journal d'audit). Ils
  exigent `SIGMA_TEST_ADMIN_URL` (super-utilisateur) et `SIGMA_TEST_APPLICATION_URL` (et
  `SIGMA_TEST_IA_URL` pour le test `acteur_ia` : rôle `sigma_ia`, donc `SIGMA_MDP_IA` à
  l'approvisionnement ; le rôle `sigma_portail` est pris par `SET ROLE`, sans mot de passe), et une base
  migrée. Sans elles, ils **échouent** avec un message qui renvoie ici : ils ne s'ignorent jamais.

Le rôle de lecture d'audit est pris, dans les tests, par des connexions du super-utilisateur qui
font aussitôt `SET ROLE sigma_lecture_audit` (seuls ses droits s'appliquent alors, RLS comprise) ;
de même `SET ROLE sigma_migration` pour les tests où le propriétaire altère une entrée d'audit.

Les tests écrivent des cabinets aux identifiants aléatoires, créent le rôle de test
`sigma_test_contournement` (`BYPASSRLS`, `NOLOGIN`) et la base jetable
`sigma_test_catalogue_jetable`. Pour garder la base de développement propre, préparer une base de
test à part (`SIGMA_PG_BASE=sigma_books_test scripts/preparer-base.sh`) et y pointer les deux URL
de test.

**Tests déterministes sous charge.** Un test ne compare jamais une durée mesurée à une tolérance et
ne dépend jamais de l'instant du système pour un code TOTP :
- tout test qui calcule un code TOTP prend `HorlogeTest::alignee_sur_un_pas()` (horloge figée au
  milieu d'un pas de 30 s, à un instant **fixe** de 2026 ; `avancer` par multiples de 30 s) : sinon
  il peut chevaucher deux pas, et dépendre de l'heure du jour ;
- les échéances des tâches d'horodatage (`planifier_horodatage`) se calculent sur l'horloge de
  l'application injectée, jamais sur `now()` : un test à horloge figée ne dépend pas de l'heure
  réelle (le jeton quotidien est dû à minuit UTC de l'horloge, pas de la base) ;
- la durée plancher des échecs de connexion (`ReglagesFacteurs::attente_plancher`) s'injecte : les
  tests de structure enregistrent l'attente demandée (une par chemin d'échec, même durée) sans
  mesurer de temps, et le test en attente réelle n'affirme qu'une borne basse (jamais « au plus »).

## Nouvelle table

1. Migration : `cabinet_id` (et `dossier_id` pour une table de dossier), clés étrangères
   composites, index en tête sur `cabinet_id`, `ENABLE` et `FORCE ROW LEVEL SECURITY`, `GRANT`
   minimal au rôle applicatif, et des politiques `USING` et `WITH CHECK` de la forme exacte :
   `cabinet_id = NULLIF(current_setting('sigma.cabinet', true), '')::uuid`, plus, pour une table
   de dossier, `AND dossier_id = NULLIF(current_setting('sigma.dossier', true), '')::uuid`.
2. Exceptions, chacune justifiée dans le fichier du module, `catalogue/<module>.toml` (créé au
   besoin) : table d'instance (sans cabinet, avec ou
   sans RLS), table de dossier visible sans dossier en contexte, table en ajout seul (ni `UPDATE`
   ni `DELETE`), fonction `SECURITY DEFINER`. Toute fonction retire `EXECUTE` à `PUBLIC` ; aucun
   `ALTER DEFAULT PRIVILEGES`.
3. `cargo test --all --all-features` : le test de catalogue refuse toute table oubliée.

## Serveur

```sh
set -a; . ./.env; set +a
cargo run -p api
```

Connexion par la méthode de secours (mot de passe et TOTP) ou par un code de récupération
(« Méthode de secours » ci-dessous) ; les passkeys (PR 8c) : « Passkeys, WebAuthn » ci-dessous. Sans session ouverte,
toute autre route de l'API répond 401.

### Variables d'environnement

Chaque module lit ses variables et les documente dans une table de sa documentation ;
`serveur::config::Configuration` les compose (`src/serveur/config.rs`). Index :

| Variable | Obligatoire | Module (documentation) |
|---|---|---|
| `SIGMA_ADRESSE_ECOUTE` | oui | serveur (`src/serveur/config.rs`) |
| `SIGMA_ORIGINE` | oui | serveur (`src/serveur/config.rs`) |
| `SIGMA_REPERTOIRE_WEB` | non | serveur (`src/serveur/config.rs`) |
| `SIGMA_EN_TETE_ADRESSE_CLIENT` | non | serveur (`src/serveur/config.rs`) ; cru de tout pair sans `SIGMA_MANDATAIRES_CONFIANCE` : **l'API n'écoute que derrière le mandataire** |
| `SIGMA_MANDATAIRES_CONFIANCE` | non | serveur : plages CIDR des mandataires ; l'en-tête ci-dessus n'est cru que d'un pair de la liste, et l'adresse est l'entrée la plus à droite qui n'est pas de confiance (chaîne CDN puis répartiteur). Sans liste : seul le **dernier** élément compte (un seul mandataire). Le webhook du courriel refuse une source dont l'en-tête est présent mais inexploitable ; une plage de `SIGMA_COURRIEL_ADRESSES_RELAIS` ne doit pas recouper cette liste (refus de démarrer) |
| `SIGMA_URL_BASE_APPLICATION` | oui | base, rôle **applicatif** (`src/base/config.rs`) |
| `SIGMA_URL_BASE_LECTURE_AUDIT` | oui | base, rôle de **lecture d'audit**, pool distinct (`src/base/config.rs`) |
| `SIGMA_AUTORITES_HORODATAGE` | non | horodatage (`src/horodatage/config.rs`) |
| `SIGMA_SMTP_HOTE`, `SIGMA_SMTP_EXPEDITEUR`, `SIGMA_SMTP_PORT`, `SIGMA_SMTP_TLS`, `SIGMA_SMTP_UTILISATEUR`, `SIGMA_SMTP_FICHIER_MOT_DE_PASSE`, `SIGMA_SMTP_NOM_EXPEDITEUR`, `SIGMA_SMTP_NOM_HELO`, `SIGMA_SMTP_DELAI` | non (sans hôte, aucun envoi) | courriels (`src/envoi/config.rs`) |
| `SIGMA_CONSERVATION_SESSIONS_JOURS` | non | sessions (`src/serveur/session.rs`) |
| `SIGMA_FICHIER_CLE_INSTANCE` | oui | facteurs : fichier de la clé de l'instance (`src/serveur/facteurs.rs`) |
| `SIGMA_PIECES_S3_POINT_ACCES`, `SIGMA_PIECES_S3_COMPARTIMENT`, `SIGMA_PIECES_S3_CLE`, `SIGMA_PIECES_S3_SECRET` | oui | pièces (`src/pieces/config.rs`) |
| `SIGMA_PIECES_S3_HTTP_ASSUME` | oui (point d'accès `http://`) | pièces (`src/pieces/config.rs`) |
| `SIGMA_PIECES_S3_REGION`, `SIGMA_PIECES_S3_STYLE`, `SIGMA_PIECES_TAILLE_MAX`, `SIGMA_PIECES_RETENTION_ANS`, `SIGMA_PIECES_DELAI_DEPOT` | non | pièces (`src/pieces/config.rs`) |
| `SIGMA_ANALYSE_ACTIVE` (`1` active) puis, **si actif et sans valeur par défaut**, `SIGMA_ANALYSE_BINAIRE` (chemin absolu), `_PAGES_MAX`, `_LARGEUR_MAX`, `_HAUTEUR_MAX`, `_PIXELS_MAX`, `_TAILLE_SORTIE_MIO`, `_DELAI_SECONDES`, `_MEMOIRE_MIO`, `_RESOLUTION_DPI` ; facultatives : `_PERIODE_SECONDES`, `_TENTATIVES_MAX`, `_LOT`, `_RELANCE_SECONDES`, `_DELAI_EXTERNE_SECONDES` (délai de chaque appel au stockage et à l'antivirus, au moins égal au délai de l'antivirus), `_BAIL_MARGE_SECONDES` ; antivirus et dérivés : `SIGMA_ANTIVIRUS_ADRESSE`, `SIGMA_ANTIVIRUS_DELAI_SECONDES`, `SIGMA_ANTIVIRUS_SIGNATURES_AGE_MAX_HEURES`, `SIGMA_DERIVES_S3_COMPARTIMENT`, `SIGMA_DERIVES_PURGE_HEURES` (obligatoires, sans défaut), `SIGMA_DERIVES_S3_CLE`/`_SECRET` (facultatives, par paire) et `SIGMA_DERIVES_S3_LECTURE_CLE`/`_SECRET` (facultatives, par paire : identifiants de **lecture seule** du serveur HTTP pour les images de la visionneuse, PR 16a-3) | non | analyse des pièces par le bac à sable (`src/superviseur/config.rs` ; L4, ADR 0035) : pipeline optionnel, refus de démarrer sans bac à sable ni antivirus |
| `SIGMA_IA_ACTIVEE` (`1` active ; absente ou `0` : **aucun appel**) puis, **si actif et sans valeur par défaut**, `SIGMA_IA_POLITIQUE` (chemin absolu du fichier de déclarations, modèle `ia-politique.toml.example`), `_DELAI_SECONDES`, `_JETONS_SORTIE_MAX`, `_REPONSE_MAX_OCTETS`, `_DEVISE`, `_FUSEAU` ; clé de chaque fournisseur à jeton porteur : `SIGMA_IA_CLE_<NOM>` ; plafonds, **tous ou aucun** (aucun : aucun appel, `plafond_non_configure`) : `SIGMA_IA_PLAFOND_PIECE_PAGES`, `_PIECE_APPELS`, `_PIECE_COUT`, `_CABINET_MOIS_COUT`, `_CABINET_MOIS_PIECES`, `_DOSSIER_MOIS_COUT`, `_DOSSIER_MOIS_PIECES` ; facultatives : `SIGMA_IA_TENTATIVES_MAX` (2), `SIGMA_IA_ATTENTE_REPRISE_SECONDES` (1) | non | fournisseur de modèle sortant (`src/ia/config.rs` ; L4, ADR 0036 et 0039) : aucune valeur de pays ni de fournisseur par défaut ; clé jamais dans le dépôt ni dans un journal |
| `SIGMA_URL_BASE_IA` (URL PostgreSQL du rôle `sigma_ia` ; absente : **pipeline d'extraction inactif**) et, **si elle est donnée avec l'IA activée et sans valeur par défaut**, les bornes de la sortie du modèle `SIGMA_IA_SORTIE_TAILLE_MAX_OCTETS`, `_PROFONDEUR_MAX`, `_LIGNES_MAX`, `_MOUVEMENTS_MAX`, `_LIGNES_TVA_MAX`, `_RETENUES_MAX`, `_COORDONNEES_MAX`, `_ALERTES_MAX`, `_TEXTE_MAX`, `_JUSTIFICATION_MAX` ; facultatives : `SIGMA_EXTRACTION_PERIODE_SECONDES` (5), `_TENTATIVES_MAX` (5), `_LOT` (10), `_RELANCE_SECONDES` (5), `_DELAI_PAGE_SECONDES` (60), `_BAIL_MARGE_SECONDES` (120) ; seuils de qualité d'image `SIGMA_QUALITE_IMAGE_RESOLUTION_BASSE`, `_RESOLUTION_SUFFISANTE`, `_NETTETE_BASSE`, `_NETTETE_SUFFISANTE`, `_CONTRASTE_BAS`, `_CONTRASTE_SUFFISANT`, `_ROGNAGE_SUFFISANT_MAX`, `_ROGNAGE_BAS_MIN` (valeurs de départ « choix Sigma », validées au chargement) | non | pipeline d'extraction des pièces (`src/extraction/config.rs` ; L4, ADR 0039, amendement de la PR 8) : aucune valeur de pays ; l'URL contient un mot de passe, jamais journalisée |
| `SIGMA_URL_BASE_PORTAIL` (URL PostgreSQL du rôle `sigma_portail` ; absente : **portail inactif**, ses routes répondent 404) ; facultatives : `SIGMA_PORTAIL_TAILLE_MAX_OCTETS` (10 Mio), `SIGMA_PORTAIL_CLE_VIE_JOURS` (7), `SIGMA_PORTAIL_DEPOTS_HEURE_MAX` (60, par client), `SIGMA_PORTAIL_DEPOTS_CLIENT_JOUR_MAX` (200), `SIGMA_PORTAIL_DEPOTS_DOSSIER_JOUR_MAX` (500), `SIGMA_PORTAIL_DEMANDE_LIGNES_MAX` (200, lignes par demande au client), `SIGMA_PORTAIL_DEMANDES_OUVERTES_MAX` (100, par dossier), `SIGMA_PORTAIL_REPONSES_MAX` (20, réponses par demande), `SIGMA_PORTAIL_REPONSES_CLIENT_JOUR_MAX` (200, par client et par dossier, sur 24 h glissantes), `SIGMA_PORTAIL_SESSION_INACTIVITE_SECONDES` (900), `SIGMA_PORTAIL_SESSION_DUREE_MAX_SECONDES` (14 400) : jamais supérieures à celles du cabinet | non | portail client (`src/serveur/routes/portail.rs`, `src/serveur/session.rs` ; L4, ADR 0042) : aucune valeur de pays ; l'URL contient un mot de passe, jamais journalisée |
| `SIGMA_COURRIEL_DEPOT_DOMAINE` (domaine des adresses de dépôt par courriel ; absente : **fonction inactive**, ses routes répondent 404) | non | dépôt par courriel (`src/serveur/routes/depot_courriel.rs` ; L4, ADR 0042 point 6 et ADR 0044) : aucune valeur de pays ; le webhook et ses secrets sont la PR 14b-2b-2 |
| `SIGMA_URL_BASE_COURRIEL` (URL PostgreSQL du rôle `sigma_courriel` ; absente : **réception inactive**, pas de purge ; exige `SIGMA_COURRIEL_DEPOT_DOMAINE`) ; facultatives `SIGMA_COURRIEL_*` : `ATTENTE_VIE_HEURES` (24, 1 à 168), `TENTATIVES_MAX` (5 : prises avant la suppression forcée d'un message expiré dont l'abandon n'a pu être consigné), `BAIL_SECONDES` (600), `PERIODE_PURGE_SECONDES` (60), `LOT` (20) ; bornes de l'analyseur et plafonds, utilisés par le traitement du message (PR 14b-2b-1b) : `TAILLE_MAX` (40 Mio), `PIECES_TAILLE_MAX` (28 Mio), `PIECES_MAX` (20), `PARTIES_MAX` (200), `NOM_LONGUEUR_MAX` (120), `PLAFOND_ADRESSE_HEURE` (60), `PLAFOND_DOSSIER_JOUR` (500), `PLAFOND_EXPEDITEUR_HEURE` (20), `PLAFOND_TRACES_HEURE` (10), `REJETER_ECHEC_EXPEDITEUR` (0), `ANALYSE_DELAI_SECONDES` (30, 1 à 600, inférieur au bail : au-delà, abandon `illisible`), `PERIODE_TRAITEMENT_SECONDES` (5) ; webhook (PR 14b-2b-2) : `FICHIER_SECRET` (fichier du secret HMAC du relais, base64 de 32 octets au moins **sur une seule ligne**, droits 0600, p. ex. `umask 077 && openssl rand -base64 32 > <fichier>` ; **la clé HMAC est le contenu décodé du fichier, jamais la chaîne** (vecteur de test : ADR 0044) ; **absent : route du webhook absente, 404** ; présent sans `SIGMA_URL_BASE_COURRIEL` : refus de démarrer), `FICHIER_SECRET_PRECEDENT` (rotation seulement), `FENETRE_HORODATAGE_SECONDES` (300, passé et futur), `DEBIT_REQUETES_MINUTE` (600 par source, avant lecture du corps : 429), `DEBIT_DEPOT_MINUTE` (120 par source : au-delà **429** après une signature valide, compteur `debit_source`), `LECTURES_SIMULTANEES` (8), `LECTURES_PAR_SOURCE` (2), `DELAI_CORPS_SECONDES` (60), `ATTENTE_TRAME_SECONDES` (5), `DEBIT_CORPS_MIN_OCTETS_SECONDE` (65536), `ADRESSES_RELAIS` (plages CIDR du relais, **obligatoire pour activer la route** : sans elle, route absente, 404 ; toute autre source reçoit un 403 uniforme), `RELAIS_SANS_LISTE` (exactement `oui` : abandon explicite de la liste, **développement et essais seulement**, avertissement à chaque démarrage) : validés contre les bornes de la base au démarrage, un nom d'erreur par variable | non | réception du courriel (`src/reception_courriel/` ; L4, ADR 0044) : aucune valeur de pays ; l'URL contient un mot de passe, jamais journalisée |
| `SIGMA_ALERTES_FREQUENCE_HEURES`, `SIGMA_ALERTES_RAPPEL_JOURS`, `SIGMA_ALERTES_ECHEANCE_GRACE_JOURS`, `SIGMA_ALERTES_FIN_DE_MOIS_DELAI_JOURS`, `SIGMA_ALERTES_TENTATIVES_MAX`, `SIGMA_ALERTES_DELAI_REQUETE_SECONDES` | non | alertes de L3 (`src/alertes.rs`) |
| `SIGMA_REGLES_PROPOSITIONS_PAR_PASSAGE` (100, de 1 à 1 000), `SIGMA_REGLES_CORRECTIONS_PAR_PASSAGE` (5 000, de 1 à 50 000) | non | observation des corrections d'imputation, dans la surveillance du dossier (`src/alertes.rs`, `src/base/regles.rs`, ADR 0041) |
| `SIGMA_LETTRAGE_EVENEMENTS_ACTIF`, `SIGMA_LETTRAGE_EVENEMENTS_PERIODE_SECONDES`, `SIGMA_LETTRAGE_EVENEMENTS_TENTATIVES_MAX`, `SIGMA_LETTRAGE_EVENEMENTS_DELAI_REQUETE_SECONDES`, `SIGMA_LETTRAGE_EVENEMENTS_PAGES_MAX`, `SIGMA_LETTRAGE_EVENEMENTS_GROUPES_PAR_PAGE` | non | lettrage automatique par événements (`src/serveur/routes/lettrage/evenements.rs`) |

Un module qui ajoute des variables crée sa structure et sa lecture, documente leur table dans
son module, ajoute une ligne à cet index et branche sa lecture dans `Configuration`, à
l'emplacement réservé à sa voie.

Pipeline, en-têtes, anti-CSRF, limites : `src/serveur/mod.rs` et `src/serveur/pipeline.rs`.

### Nouvelle route

1. Une entrée dans la tranche de son module (`src/serveur/routes/<module>.rs`, constante
   `ROUTES`) : méthode, chemin avec `{cabinet}` (et `{dossier}`), action Cedar, portée, cas
   d'usage du module (variante de son énumération `Cas`). La table `routes::ROUTES` est
   l'assemblage des tranches de `routes::MODULES` : aucune route hors d'une tranche. Une route
   hors cabinet (portée `Utilisateur` ou `Session`) ne porte que sur l'utilisateur authentifié.
   Le module exécute ses cas d'usage ; son bras de `routes::executer` (cabinet) ou de
   `serveur::moi::executer` (hors cabinet) l'appelle.
2. Ses cas dans le fichier de cas de son module (`tests/isolation/<module>.rs`) : attentes pour
   une route d'un cabinet, scénario pour une route hors cabinet ; sans eux, le test « chaque
   route » échoue. Une route déclarée hors de la table fait échouer `tests/structure.rs`.
3. Une mutation (`POST`) rend ses traces d'audit (`serveur::audit::Trace`) : le pipeline les
   inscrit au journal d'audit chaîné dans la transaction de l'action, et refuse une mutation
   sans trace (ADR 0014).

## Sessions

ADR 0012 ; code : `src/serveur/session.rs` (jeton, cookie, anti-CSRF, authentification),
`src/serveur/routes/session.rs` et `src/serveur/routes/moi.rs` (routes), `src/serveur/moi.rs`
(cas d'usage hors cabinet), `src/base/session.rs` (table `session`, migration
`0004_sessions.sql`).

- **Jeton** de 256 bits (`getrandom`), en base64url dans le cookie
  `__Host-sigma_session` (`Secure`, `HttpOnly`, `SameSite=Strict`, `Path=/`, sans `Domain`,
  `Max-Age` égal au reste des 12 heures). Seule son empreinte SHA-256 est stockée ; il n'apparaît
  dans aucun journal.
- **Chaque requête relit sa session** dans une courte transaction qui ne pose que
  `sigma.jeton_session` (empreinte) : révocation immédiate. Refus (401) : session révoquée,
  inactive depuis 30 minutes, ouverte depuis plus de 12 heures (15 minutes pour une session
  restreinte ou d'enrôlement), ou de nature autre que `complete` hors des routes de la session
  elle-même. `derniere_activite` n'est réécrite qu'après une requête admise (nature, anti-CSRF,
  décision), au plus une fois par minute ; la rotation exige que la session porte encore
  l'empreinte du jeton présenté. L'horloge est
  injectable (`Application::avec_horloge`, tests).
- **Anti-CSRF lié à la session** : `base64url(SHA-256("sigma-books csrf v1\0" ‖ jeton))`, rendu
  par `GET /api/session` et par la rotation, exigé dans `x-sigma-csrf` sur toute mutation
  authentifiée (403 sinon), comparé en temps constant (`ctutils`), en plus des contrôles
  `Sec-Fetch-Site` et `Origin`.
- **Ouverture** : par une connexion (PR 8b : `serveur::session::ouvrir_session_dans`, dans la
  transaction de la connexion ; PR 8c : passkeys) ; elle purge les sessions closes **du même
  utilisateur** depuis plus de
  `SIGMA_CONSERVATION_SESSIONS_JOURS` jours (30 par défaut, à confirmer : adresse IP conservée,
  loi 2008-12).

| Route | Portée | Cedar |
|---|---|---|
| `GET /api/session` : état (nature, échéances, fraîcheur) et jeton anti-CSRF | session courante, toute nature | `ConsulterSaSession` (principal Utilisateur) |
| `POST /api/session/deconnexion` | session courante, toute nature | `RevoquerSaSession` (Utilisateur) |
| `POST /api/session/rotation` : nouveau jeton, même session | utilisateur | `TournerSaSession` (Utilisateur) |
| `GET /api/moi/sessions` | utilisateur | `ListerSesSessions` sur soi, puis `ConsulterSaSession` par session (Utilisateur) |
| `DELETE /api/moi/sessions/{session}` | utilisateur | `RevoquerSaSession` (Utilisateur) |
| `GET /api/moi/cabinets` : ses cabinets, sans cabinet en contexte | utilisateur | `AccederCabinet` par appartenance |

**Rotation et cabinet actif.** L'ADR 0012 demande une rotation au changement de cabinet actif ;
l'ADR 0011 interdit tout cabinet courant mémorisé côté serveur (F1.14). L'interface appelle donc
`POST /api/session/rotation` quand l'utilisateur change de cabinet ; le serveur tourne le jeton
sans rien retenir du cabinet, qui reste lu dans le chemin de chaque requête.

**Cedar, principal Utilisateur.** Toute route passe par Cedar (règle absolue 7). Une session
appartient à un utilisateur, pas à un cabinet : ses actions ont pour principal l'**utilisateur**
de la session authentifiée et pour ressource la session lue en base sous RLS, avec son titulaire
(`authz::Autorisation::decider_utilisateur`). Seul le titulaire est autorisé
(`crates/authz/politiques/utilisateur.cedar`, invariants `invariant-titulaire-session` et
`invariant-soi-meme`). La RLS (`utilisateur_id = sigma.utilisateur`) et le filtre de chaque
requête la bornent aussi : la session d'un autre est absente (404), même si Cedar se trompait.
La gestion des sessions d'un membre par l'administrateur (PR 9) sera une action de cabinet.

**Audit.** Ces actions ne touchent aucun cabinet. La déconnexion et la révocation d'une session
sont inscrites au journal d'instance des événements d'authentification (ADR 0017, « Méthode de
secours » ci-dessous) ; la rotation, sans effet sur l'accès, ne l'est pas.

## Méthode de secours

ADR 0012 et 0017 ; PR 8b (issue #170). Code : `src/facteurs/` (cryptographie, sans base ni
HTTP), `src/base/facteurs.rs` et `src/base/evenement.rs` (tables), `src/serveur/facteurs.rs`
(cas d'usage), `src/serveur/routes/facteurs.rs` (routes) ; migration `0100_secours.sql`,
catalogue `catalogue/facteurs.toml`.

- **Mot de passe** : 12 caractères au moins (blancs de tête et de fin retirés, suites internes
  réduites, comme pour la liste), 128 au plus, aucune règle de composition ; refusé
  s'il figure dans la liste embarquée des mots de passe compromis (`donnees/`, tirée de SecLists
  par `scripts/generer-mots-de-passe-compromis.py`, attribution `docs/provenance/seclists.md`).
  Argon2id, 19 Mio, 2 passes ; re-haché à la connexion si les paramètres changent. Le hachage
  s'exécute hors de la boucle asynchrone, au plus 4 à la fois, et hors de toute transaction.
- **TOTP** : RFC 6238, 6 chiffres, pas de 30 s, tolérance d'un pas. **Anti-rejeu** : le dernier
  pas accepté est en base ; un pas n'est admis que par une mise à jour conditionnelle
  (`totp_dernier_pas < $pas`, mot de passe inchangé) : de deux connexions concurrentes avec le
  même code, une seule passe. Un réenrôlement ne fait jamais reculer ce pas (`GREATEST`).
- **Clé de l'instance** (`SIGMA_FICHIER_CLE_INSTANCE`) : fichier de 32 octets en base64, droits
  0600 (ou 0400), refusé sinon ; sans clé, le serveur refuse de démarrer. Sous-clés HKDF-SHA256
  (TOTP, jeton d'enrôlement, débit par courriel). Secret TOTP chiffré en AES-256-GCM, utilisateur
  et identifiant de clé en données associées. Après un changement de clé, le TOTP est à
  réenrôler (`GET /api/moi/facteurs` : `utilisable` à faux). Créer une clé :
  `umask 077 && head -c 32 /dev/urandom | base64 > <fichier>`.
- **Enrôlement** en deux temps, sans état entre eux : la préparation rend le secret (et l'URI
  `otpauth`) et un jeton d'enrôlement qui le scelle, lié à l'utilisateur, à la session et à une
  échéance de 10 minutes ; la confirmation exige ce jeton, le mot de passe et un code. Elle
  remplace le secours, tire dix nouveaux codes de récupération (l'ancienne série est annulée) et
  révoque les autres sessions de l'utilisateur (changement de facteur, ADR 0012).
- **Codes de récupération** : 120 bits, base32 de Crockford, hachés (SHA-256), à usage unique
  (`utilise_le IS NULL`, atomique). Un code n'ouvre qu'une **session restreinte** : sa propre
  session et l'enrôlement du secours, rien d'autre (F1.12).
- **ADR 0012** : la session restreinte sert à enrôler un facteur. Elle enrôle une **passkey**
  (PR 8c, `EnrolerPasskey`) ou remplace le secours (`EnrolerSecours`, écart assumé de la PR 8b,
  conservé : le secours reste le repli de l'ADR).
- **Connexion sans contexte** : la transaction de connexion ne pose **jamais**
  `sigma.utilisateur`, mais `sigma.courriel_connexion` (politiques `*_connexion` de la migration
  `0100`) : elle ne voit que la ligne `utilisateur` du courriel saisi, son secours et ses codes, et
  ne peut qu'y consommer un pas ou un code et inscrire un échec de connexion. Les politiques ne
  comparant pas l'avant et l'après d'une ligne, deux déclencheurs `BEFORE UPDATE`
  (`facteur_secours_garde_connexion`, `code_recuperation_garde_connexion`, sans
  `SECURITY DEFINER`, `EXECUTE` retiré à PUBLIC) refusent, sans utilisateur authentifié, toute
  mise à jour autre que `totp_dernier_pas` en hausse stricte et `utilise_le` de NULL à une
  date ; l'insertion d'un événement y est bornée à un échec de connexion sans session. Type distinct
  (`TransactionConnexion`) ; elle ne devient la transaction de l'utilisateur que sur
  présentation d'un `FacteurVerifie`, fabriqué par la seule consommation d'un facteur. La
  consommation, la session, l'événement et l'audit sont validés ensemble. Aucune fonction
  `SECURITY DEFINER`.
- **Anti-énumération** : courriel inconnu, compte sans facteur, facteur faux ou rejoué, compte
  plafonné : même réponse (401) et même durée. Toute réponse d'échec d'une connexion, sur les
  deux routes, part au plus tôt après une **durée plancher** constante (500 ms, à garder
  au-dessus du pire cas mesuré) ; Argon2id s'exécute aussi dans tous les cas (chaîne factice
  sans secours, et pour la connexion par un code). Rien n'est inscrit pour un courriel inconnu.
- **Débit** : par adresse (20 tentatives de connexion par quart d'heure), par courriel saisi
  (10, que le compte existe ou non ; clé HMAC, le courriel n'est pas gardé en mémoire), par
  utilisateur pour la ré-authentification et l'enrôlement (10). Ces limites en mémoire se
  contournent par éviction (100 000 clés) ; s'y ajoute un **plafond persistant par compte** :
  10 échecs inscrits aux événements sur 15 minutes, au-delà desquels le facteur n'est plus
  vérifié, avec la même réponse 401 et la même durée (jamais un 429, qui révélerait le
  compte). Les tentatives restent inscrites : un tiers qui connaît le courriel peut retarder
  la connexion par secours du titulaire tant qu'il insiste.
- **Événements d'authentification** (ADR 0017) : table d'instance `evenement_authentification`,
  en ajout seul, non chaînée, sous RLS par utilisateur ; connexion (réussie ou refusée),
  ré-authentification, enrôlement, nouvelle série de codes, déconnexion, révocation. Ni mot de
  passe, ni code, ni jeton, ni empreinte. La connexion par le secours ou par un code,
  l'enrôlement et une nouvelle série de codes sont aussi inscrits dans l'audit chaîné de
  **chaque cabinet** où l'appartenance est active (acteur : l'utilisateur, avec son rôle dans ce
  cabinet).

| Route | Portée | Cedar |
|---|---|---|
| `POST /api/connexion/secours` : courriel, mot de passe, code TOTP ; session complète | sans session | `SeConnecter` (principal Anonyme), puis `OuvrirSession` (Utilisateur) |
| `POST /api/connexion/code-recuperation` : courriel, code ; session restreinte | sans session | `SeConnecter` (Anonyme), puis `OuvrirSession` (Utilisateur) |
| `POST /api/session/reauthentification` : mot de passe, code ; session fraîche, jeton tourné | session complète | `SeReauthentifier` |
| `GET /api/moi/facteurs` : secours (utilisable ou non), codes restants | session complète | `ConsulterSesFacteurs` |
| `GET /api/moi/evenements` : ses 100 derniers événements | session complète | `ConsulterSesEvenements` |
| `POST /api/moi/facteurs/secours/preparation` | session complète fraîche, ou restreinte | `EnrolerSecours` |
| `POST /api/moi/facteurs/secours` : jeton, mot de passe, code ; dix codes rendus | session complète fraîche, ou restreinte | `EnrolerSecours` |
| `POST /api/moi/facteurs/codes-recuperation` : nouvelle série | session complète fraîche | `RegenererCodesRecuperation` |

**Cedar et la connexion.** Toute route passe par Cedar (règle absolue 7). La connexion n'a pas
encore d'utilisateur authentifié : elle est décidée en deux temps (`crates/authz/src/facteurs.rs`,
`politiques/facteurs.cedar`). D'abord `SeConnecter`, de principal `Anonyme` et de ressource
`Instance` : action **publique et bornée**, qui ne rend rien par elle-même, dont la limitation de
débit borne les essais, et qu'aucun autre type n'admet (contrôlé au chargement des politiques).
Puis, le facteur vérifié et consommé, `OuvrirSession` avec le principal `Utilisateur` et, en
contexte, la méthode vérifiée et la nature de la session : le secours n'ouvre qu'une session
complète, le code de récupération qu'une session restreinte (invariant
`invariant-recuperation-restreinte`). La nature est en outre fixée par le facteur dans le code :
même une décision forcée à « autorisé » n'ouvre qu'une session restreinte avec un code (test
`isolation/facteurs.rs`). Les autres routes ont pour principal l'utilisateur de la session,
pour ressource lui-même, et pour contexte la session lue en base (nature, méthode, fraîcheur) ;
la RLS et le filtre des requêtes bornent tout à cet utilisateur.

**Hors de cette PR** : réinitialisation par un administrateur et alertes par courriel (PR 9),
purge des événements (durée à fixer, ADR 0017). Les passkeys (PR 8c) sont décrites ci-dessous.

### Passkeys, WebAuthn (PR 8c ; ADR 0006, ADR 0012, ADR 0018)

Les passkeys sont la méthode principale ; le secours ci-dessus est le repli. La vérification est
celle de `webauthn-rs` 0.6.2 (MPL-2.0, audité par SUSE), sur une copie corrigée de `crypto-glue`
(`vendor/crypto-glue/`, ADR 0018, `docs/provenance/crypto-glue.md`) ; rien de cryptographique
n'est écrit dans le dépôt. Code : `src/facteurs/passkey.rs` (protocole), `src/base/passkeys.rs`
(base), `src/serveur/passkeys.rs` (cas d'usage), migration `0101_passkeys.sql`.

- **Partie de confiance** : l'hôte de `SIGMA_ORIGINE`, seule origine admise. Une origine sans hôte
  nommé (adresse IP) interdit toute passkey : le binaire refuse de démarrer.
- **Vérification de l'utilisateur exigée** (code, biométrie), à l'enrôlement comme à chaque
  authentification, et recontrôlée sur le résultat : une passkey est un facteur fort à elle seule.
  Pas d'attestation, pas de passkey découvrable : on part du courriel, puis `allowCredentials`.
- **Une cérémonie, deux appels** : un « défi » (options WebAuthn rendues, état gardé en base, jeton
  dans le cookie `__Host-sigma_ceremonie`, `HttpOnly`, `Secure`, `SameSite=Strict`, 5 minutes), puis
  la réponse de l'authentificateur. L'état est **à usage unique** (`DELETE … RETURNING`) : une
  réponse rejouée, un défi échu, d'une autre session ou d'un autre compte ne passent pas. Le
  jeton n'est stocké que sous forme d'empreinte SHA-256.
- **Rien de secret en base** : `facteur_passkey.cle` est la `Passkey` sérialisée (clé publique,
  identifiant, compteur) ; la clé privée reste dans l'authentificateur. Le compteur est remplacé
  par une mise à jour conditionnelle (`WHERE cle = <état lu>`) : deux connexions concurrentes ne se
  superposent pas. Un identifiant de credential est unique dans toute l'instance.
- **RLS de la connexion** : comme le secours, sans utilisateur ; elle ne voit que les passkeys et
  les défis de **connexion** du compte du courriel saisi, ne peut changer d'une passkey que son
  état et sa dernière utilisation (déclencheur), et ne devient une transaction d'utilisateur que
  sur présentation du facteur vérifié.
- **Anti-énumération** : le défi d'une connexion rend la même forme (`{"defi": …}`, cookie compris),
  la même durée plancher (en succès comme en échec) pour un courriel inconnu, un compte sans
  passkey et un compte plafonné : faux identifiants dérivés du courriel par la clé de l'instance
  (stables ; 1 à 10, de 16 à 128 octets, tirés comme de vrais), rien d'écrit ; un compte plafonné
  reçoit ses vraies options, sans état gardé. Un échec rend toujours 401 `non_authentifie`.
- **Bornes** : 10 passkeys par utilisateur ; 4 défis de connexion en cours par compte ; nom de
  1 à 100 caractères sans caractère de contrôle ; mêmes débits que le secours.
- **Suppression** : session complète fraîche ; le compte garde au moins un facteur fort (une autre
  passkey ou un secours utilisable), sinon 422 `dernier_facteur` (F1.1). Un enrôlement ou une
  suppression révoque les autres sessions (ADR 0012).
- **Événements et audit** : `connexion` (méthode `passkey`), `enrolement_passkey`,
  `suppression_passkey`, `reauthentification`, et, dans l'audit de chaque cabinet actif,
  `OuvrirSession`, `EnrolerPasskey`, `SupprimerPasskey`. Aucun secret ni credential.

| Route | Portée | Cedar |
|---|---|---|
| `POST /api/connexion/passkey/defi` : courriel ; options d'authentification (réelles ou factices) | sans session | `SeConnecter` (Anonyme) |
| `POST /api/connexion/passkey` : courriel, réponse ; session complète | sans session | `SeConnecter`, puis `OuvrirSession` (Utilisateur) |
| `POST /api/session/reauthentification/passkey/defi`, `…/passkey` : réponse ; session fraîche, jeton tourné | session complète | `SeReauthentifier` |
| `POST /api/moi/facteurs/passkeys/defi`, `POST /api/moi/facteurs/passkeys` : nom, réponse | session complète fraîche, ou restreinte | `EnrolerPasskey` |
| `DELETE /api/moi/facteurs/passkeys/{passkey}` | session complète fraîche | `SupprimerPasskey` |

`GET /api/moi/facteurs` rend aussi ses passkeys (identifiant, nom, dates ; ni clé ni compteur).

**Tests** : `tests/passkeys.rs` (parcours de bout en bout avec un authentificateur logiciel,
`webauthn-authenticator-rs` en dépendance de développement : enrôlement, connexion,
ré-authentification, suppression, rejeu, défi échu, cérémonie d'un autre, concurrence, anti-
énumération, session restreinte, RLS) et `tests/isolation/passkeys.rs` (un cas par route, et
« Cedar se trompe »).

**Surveillance** (ADR 0018) : `cargo deny` ne vérifie pas les avis de la copie locale ; toute PR qui
touche à l'authentification vérifie les avis publiés pour `crypto-glue` et `webauthn-rs`.

## Journal d'audit

Format : `docs/integrite/audit-v1.md` (module pur `integrite::audit`). Tables (migration
`0003_audit.sql`) : entrées `audit_cabinet` et `audit_dossier` en **ajout seul** (`INSERT` seul
pour le rôle applicatif, `SELECT` seul pour le rôle de lecture), têtes `audit_tete_cabinet` et
`audit_tete_dossier` verrouillées `FOR UPDATE`. Routes : consultation paginée (`?apres=&limite=`,
100 au plus), vérification et export (ré-authentifié) de l'audit du cabinet (administrateur) et
d'un dossier (administrateur, valideur, auditeur affectés). La requête revérifie la portée
(administrateur lu en base pour le cabinet, dossier visible pour un dossier) : Cedar n'est pas la
seule barrière. Les lectures d'audit s'exécutent en `REPEATABLE READ READ ONLY`, bornées au rang
de la tête du même instantané : une action concurrente ne produit pas de fausse alerte.

**Limites acceptées en L2** :
- l'export d'audit est construit **en mémoire** (pas de réponse en flux) et **verrouille la tête**
  de la portée pendant toute sa durée : les actions de cette portée attendent la fin de l'export.
  Acceptable pour les volumes de L2 ; un export en flux, ou à partir d'un instantané sans verrou,
  sera à reprendre si les chaînes grossissent ;
- l'alerte à l'administrateur lors d'un export (spec §21, ADR 0014) n'est pas encore émise :
  elle arrive avec la file de tâches et les courriels (PR 9).

## Pièces justificatives

ADR 0015 ; code : `src/pieces/` (signature, stockage, client S3, forme canonique de la pièce
interne, accès à la table), `src/serveur/routes/pieces.rs` (routes), migration `0300_pieces.sql`,
format `docs/integrite/piece-interne-v1.md`.

| Route | Cedar | Contenu |
|---|---|---|
| `POST …/dossiers/{dossier}/pieces?nom=&empreinte=&doublon=confirme` | `DeposerPiece` | Corps : le fichier, brut. Type par signature (PDF, JPEG, PNG ; sinon 415), 20 Mio au plus pendant la réception (413), empreinte annoncée différente : 400. Doublon dans le dossier : 200 `{"doublon":true,"pieces":[…]}`, rien de stocké ; `doublon=confirme` l'ajoute (201, journalisé) |
| `POST …/pieces/internes` | `DeposerPiece` | `{"date","motif","lignes"}` : note d'OD canonique, stockée comme un fichier |
| `GET …/pieces?apres=&limite=` | `ConsulterEditions` | Pièces non écartées, plus récentes d'abord, 100 au plus |
| `GET …/pieces/{piece}/contenu` | `ConsulterEditions` | Pièce jointe (RFC 6266), `nosniff`, CSP `sandbox; default-src 'none'` ; empreinte recalculée, écart : 500, alerte `alerte=piece_alteree|piece_absente` et entrée d'audit |
| `POST …/pieces/{piece}/ecart` | `DeposerPiece` | `{"motif"}` : hors des listes, définitif, journalisé |
| `POST …/pieces/{piece}/liberation` | `LibererQuarantaine` | `{"motif"}` : sort une pièce de la quarantaine (`manuelle`, code `liberee`) ; administrateur seul **en session fraîche** (ré-authentification, spec §21 : 403 sinon, sans effet), journalisé (la décision d'audit consigne `reauthentification`) ; `409 piece_hors_quarantaine` sinon (PR 4c, 4d) |

Consultation : action Cedar `ConsulterEditions` (les quatre rôles du cabinet, §20), retenue
faute d'une ligne « consulter les pièces » au §20 ; aucune action dédiée en L2.

Doublons concurrents : le dépôt verrouille la ligne de son dossier (`FOR NO KEY UPDATE`) avant
de chercher l'empreinte, donc avant d'écrire l'objet. De deux dépôts simultanés du même fichier,
un seul passe sans avertissement, et aucun objet WORM n'est écrit pour l'autre. Un index unique
partiel ne détecterait le doublon qu'à l'insertion de la ligne, après l'écriture de l'objet,
gardé dix ans ; un verrou consultatif partagerait un espace de clés entre tenants (F3.5).

Mutations : rôle relu en base (administrateur, valideur, collaborateur), dossier visible relu
(affectation) ; Cedar n'est pas la seule barrière. La limite de 64 Kio des autres routes reste ;
le dépôt a la sienne (`SIGMA_PIECES_TAILLE_MAX`) et son délai (`SIGMA_PIECES_DELAI_DEPOT`),
appliqués par les intergiciels d'après la route reconnue (`Application::limites`).

**Stockage** : compatible S3, **obligatoire** : sans ses quatre variables, ou sans versionnement
et verrouillage d'objet du compartiment, le serveur refuse de démarrer. Le binaire ne connaît que
ce stockage ; celui en mémoire n'existe que dans `tests/` (test de structure). HTTP seul en L2 :
le TLS vers le stockage est reporté à L9 (relais TLS de l'hébergement ou client TLS) ; le
serveur refuse un point d'accès `http://` sans `SIGMA_PIECES_S3_HTTP_ASSUME=1`, qui assume
explicitement le transport en clair (« L9 : TLS ou relais local »). Chaque dépôt relit la
version écrite (`HEAD`) : sans mode `GOVERNANCE` ni fin de rétention au moins égale à celle
demandée, erreur, et rien n'est inscrit en base.

**Identifiants du stockage** : le rôle applicatif ne doit **jamais** avoir
`s3:BypassGovernanceRetention`, `s3:DeleteObjectVersion`, ni être l'identité racine du service.
Le démarrage le vérifie : il dépose une sentinelle (`sentinelle/<UUID>`, rétention d'un jour) et
tente de la supprimer en contournant le mode gouvernance ; si le service accepte, le serveur
refuse de démarrer. Chaque démarrage laisse donc une sentinelle, effaçable après un jour.

**Limites acceptées en L2** :
- le corps d'un dépôt (20 Mio au plus) est lu **avant** la décision Cedar, après
  l'authentification : le pipeline le lit avant d'ouvrir la transaction, pour qu'un client lent
  ne retienne pas de connexion à la base ; le lire après la décision imposerait de garder la
  transaction ouverte pendant la réception ;
- l'écriture de l'objet (`PUT`, puis `HEAD`) se fait dans la transaction de la requête, verrou
  du dossier tenu : une connexion à la base et le verrou restent pris pendant l'échange avec le
  stockage. Les relâcher imposerait de scinder la transaction du pipeline (audit compris),
  partagée par toutes les voies ; à reprendre si les dépôts d'un dossier se gênent ;
- **objets orphelins** : un objet écrit dont la ligne n'est pas inscrite (échec de la base, de
  l'audit ou du contrôle de rétention après le `PUT`) reste stocké sous verrou jusqu'au terme de
  sa rétention et n'est jamais servi. Aucune tâche ne les signale encore (file de tâches, issue
  à venir). Chaque objet : clé
`<cabinet>/<dossier>/<UUID v4>`, rétention de gouvernance d'au moins dix ans,
`If-None-Match: *`, `x-amz-checksum-sha256` ; lecture de la version écrite (`versionId`). Le rôle
applicatif du stockage n'a ni `s3:DeleteObjectVersion` ni `s3:BypassGovernanceRetention`.

**Service de développement et de test** (Silo, `pgsty/silo` : fork de MinIO, AGPL-3.0, même API ; MinIO
est archivé depuis avril 2026 et n'a plus d'image publiée. Conteneur à soi, port local seulement ;
identifiants tirés au hasard, jamais versionnés). Les images épinglées par empreinte sont dans
`.github/workflows/rust.yml` (`SIGMA_S3_IMAGE`, `SIGMA_S3_CLIENT_IMAGE`) :

```sh
docker run -d --name sigma-pieces-s3 -p 127.0.0.1:9100:9000 \
  -e MINIO_ROOT_USER -e MINIO_ROOT_PASSWORD "$SIGMA_S3_IMAGE" server /data
# Rôle applicatif : lecture et écriture des objets, rétention, configuration du compartiment.
cat > politique.json <<'FIN'
{"Version":"2012-10-17","Statement":[
 {"Effect":"Allow","Action":["s3:GetBucketVersioning","s3:GetBucketObjectLockConfiguration"],
  "Resource":["arn:aws:s3:::sigma-*"]},
 {"Effect":"Allow","Action":["s3:PutObject","s3:PutObjectRetention","s3:GetObject",
  "s3:GetObjectVersion","s3:GetObjectRetention"],"Resource":["arn:aws:s3:::sigma-*/*"]}]}
FIN
# Client `mc` : image `pgsty/mc` (l'image du serveur n'en contient pas).
mc() { docker run --rm --network host -e MC_HOST_local -v "$PWD/politique.json:/politique.json:ro" \
  "$SIGMA_S3_CLIENT_IMAGE" "$@"; }
export MC_HOST_local="http://$MINIO_ROOT_USER:$MINIO_ROOT_PASSWORD@127.0.0.1:9100"
mc admin user add local "$SIGMA_TEST_S3_CLE" "$SIGMA_TEST_S3_SECRET"
mc admin policy create local sigma-pieces /politique.json
mc admin policy attach local sigma-pieces --user "$SIGMA_TEST_S3_CLE"
mc mb --with-lock local/sigma-pieces
```

**Tests** :
- sans service S3 : `tests/pieces.rs` (`tests-postgres`, stockage en mémoire de même contrat) et
  `tests/piece_interne.rs` (vecteurs) ;
- contre le service : `tests/pieces_s3.rs`, fonctionnalité `tests-s3`. Ses tests sont marqués
  `#[ignore]` : `--all-features` les compile et les compte « ignorés » dans l'étape principale
  de la CI. Les lancer :
  `cargo test -p api --features tests-s3 --test pieces_s3 -- --include-ignored`. Sans service ni
  variables (`SIGMA_TEST_S3_*`, `.env.example`), ils **échouent**. Ils créent leurs propres
  compartiments `sigma-test-…` avec l'identité d'administrateur.
- **En CI** : le job `rust-test` lance Silo (`docker run`, identifiants tirés au hasard et masqués),
  prépare le rôle et le compartiment, puis exécute ces tests dans une étape dédiée
  (`-- --include-ignored`). Aucun nouveau check requis.

### Images pour la visionneuse (L4 PR 16a-3 ; ADR 0035)

`GET …/pieces/{piece}/pages` (liste) et `GET …/pieces/{piece}/image?page=N` (PNG de la page, 1 par défaut), action `ConsulterEditions`, jamais le client du portail. Type `image/png` fixe, `nosniff`, `Cache-Control: private, no-store`, `Range` ignoré ; taille (borne : `SIGMA_ANALYSE_TAILLE_SORTIE_MIO`), empreinte et signature revérifiées à la lecture, un écart écrit une alerte et une entrée d'audit ; 404 uniforme hors du dossier. Le serveur lit le compartiment des dérivés par le trait `LectureDerives` (lecture seule). Code : `src/serveur/routes/pieces/images.rs` ; tests : `tests/images_derivees.rs`.

## File de tâches et horodatage (PR 15a ; ADR 0010, 0022)

- Table d'instance `tache` (migration `0400`) : tâches `horodatage` (quotidien, verrouillage, clôture) et `notification` (exports d'audit, retard, témoin ; courriel : PR 9). Accès : `base::taches` (tenant : `planifier_horodatage`, `notifier` ; travailleur : `TransactionTravailleur`).
- Jetons : `jeton_horodatage` (ajout seul), `base::jetons`.
- Travailleur : `horodatage::tache::Travailleur`, lancé par le binaire `api` (un passage par minute ; `Horodateur` = le client des autorités, remplaçable en test). Pas de variable d'environnement de plus : la liste des autorités est `SIGMA_AUTORITES_HORODATAGE`.
- Tests : `tests/taches.rs` (autorité simulée, jeton figé de L1).

## Intégrité d'un dossier (PR 15b ; ADR 0007, 0010 ; spec §6.4, §21)

Routes `/api/cabinets/{c}/dossiers/{d}/integrite…` (administrateur, valideur, auditeur affectés) :

| Route | Rôle |
|---|---|
| `GET /integrite` | État : nombre d'écritures, tête, jetons, écritures sans jeton, attente et retard d'horodatage (> 24 h), témoin courant |
| `GET /integrite/jetons` | Jetons stockés (autorité, dates, nombre d'écritures couvert) |
| `GET /integrite/verification` | **Recalcul de la chaîne depuis la base** (#188) : rang, empreinte précédente, empreinte recalculée du texte stocké, colonnes (numéro, dates, libellé, format, lignes) rapprochées du texte, tête stockée, témoin et signature de chaque jeton. Rapport « intègre » ou anomalies localisées par rang et numéro (codes stables, jamais un libellé ni un montant) |
| `GET /integrite/temoin` | Témoin externe courant en pièce jointe, à conserver hors de l'instance (F2.4) |
| `POST /integrite/export` | Export d'intégrité au format en vigueur (v3, v4 si une écriture porte une étiquette fiscale), jetons compris ; **session fraîche**, audit (tête, nombre, jetons), alerte à l'administrateur dans la même transaction |

Choix : l'export recopie le texte et les empreintes **stockés** sans rien recalculer (une base altérée se voit à `sigma-verifier`) ; il est construit en mémoire, dans une transaction à instantané unique (limite acceptée en L2, comme l'export d'audit). La vérification reprend le calcul sur l'empreinte stockée après une anomalie : seule l'écriture altérée est signalée. Les signatures des jetons se vérifient hors du fil des requêtes (`spawn_blocking`). Tests : `tests/integrite.rs` (altérations faites par le rôle propriétaire), `api::verification` (propriété sur chaque octet).

## Brouillard

Brouillard persistant et journalisé (PR 13a ; `src/base/brouillard.rs`, `src/serveur/routes/brouillard.rs`).
Un seul état « brouillon », un drapeau facultatif « à revoir », un verrou optimiste (`version`).

- **Drapeau « à revoir »** : on enregistre qui l'a posé (`a_revoir_par`) ; **celui qui l'a posé ne
  le lève pas** (409 `revue_par_le_poseur`). Un drapeau posé par l'IA (lot ultérieur) aura un
  acteur distinct de l'humain, qui le lèvera. Il n'empêche jamais la validation unitaire (13b) ;
  **13c exclura de la validation par lot les écritures marquées** « à revoir ».
- **Période verrouillée** : la date d'un brouillon y est acceptée (seule une période ou un
  exercice clôturé refuse). La validation (13b) la refusera ; la clôture reste bloquée tant que le
  brouillon existe.
- **Montant XOF avec décimales** : accepté en saisie (jusqu'à 20 chiffres entiers, au-delà 422).
  La validation (13b) tranchera l'échelle d'après la devise de tenue : question ouverte.
- **Référentiel chargé sans verrou** : la saisie relit plan, journaux, tiers et exercices sans
  les verrouiller (limite assumée). Un compte ou un tiers peut être désactivé entre la saisie et
  la validation : la validation (13b) relit et recontrôle tout.
- **Lecture** : `GET /brouillard/{id}` s'exécute dans une transaction `REPEATABLE READ` en lecture
  seule (instantané unique). La liste est paginée par le curseur `apres=AAAA-MM-JJ_<uuid>` (clé
  de tri), `suivant` n'est émis que s'il reste une ligne.
- **Tables dépendantes** (`brouillon_ligne`, `_contributeur`, `_piece`) : exemptées du fil-piège
  sous condition (aucune colonne temporelle, clé étrangère vers `brouillon`), voir le catalogue.

## Contexte du dossier : pays, devise de tenue, fuseau (ADR 0027)

Code : `src/contexte_dossier.rs` (pur : valeurs par défaut du pays, contrôles, date du jour dans le fuseau), `crates/syscohada/data/pays.toml` (pack pays sourcé : dix-sept États, devises et échelle, fuseaux, types d'identifiants), `src/base/organisation.rs`, `src/serveur/routes/organisation.rs`, migration `0206`.

- **Création** (`POST …/dossiers`) : `pays` obligatoire (ISO 3166-1, États du pack) ; facultatifs `devise` (ISO 4217, table du pack ; défaut : celle du pays), `fuseau` (IANA, table du pack), `langue` (BCP 47), `forme_juridique` (1 à 100 caractères), `identifiants_legaux` (`[{"type","valeur"}]`, 10 au plus, un par type, type du pays, valeur de 1 à 64 caractères, aucun format imposé). Refus 422 : `pays_inconnu`, `devise_tenue_inconnue`, `fuseau_inconnu`, `contexte_dossier_invalide`. Les décimales de la devise de tenue sont **copiées** du pack à la création ; pays et devise (donc échelle) se figent à la première écriture validée.
- **Modification** (`POST …/dossiers/{dossier}/contexte`, action Cedar `ModifierContexteDossier` : administrateur du cabinet) : champs absents conservés, `"forme_juridique":null` l'efface. Fuseau, langue, forme juridique : à tout moment. **Pays et devise de tenue** : session fraîche (403 sinon), et seulement tant que le dossier n'a ni écriture validée (409 `dossier_deja_ecritures`) ni brouillon (409 `dossier_brouillard_non_vide`) ; l'échelle suit le pack ; un changement de pays exige que les identifiants légaux inscrits restent admis (422). `identifiants_legaux` (liste complète) **remplace** les identifiants tant qu'aucune écriture validée n'existe (409 `dossier_deja_ecritures` ensuite) ; avec un changement de pays, la liste (fournie ou existante) doit rester admise par le nouveau pays (422). Verrous : tête de chaîne, puis ligne du dossier en `FOR NO KEY UPDATE` (jamais `FOR UPDATE` : les clés étrangères prennent `KEY SHARE` sur cette ligne), qui attend les saisies de brouillon en cours (elles tiennent `FOR SHARE` sur la même ligne jusqu'à leur validation en base) ; chaque brouillon porte la devise et l'échelle de sa saisie, et la validation refuse un brouillon d'une autre devise de tenue (409 `brouillon_devise_tenue_perimee`, dans les deux sens) ; la validation relit la devise après le verrou de la tête (409 `contexte_dossier_modifie`) ; déclencheur `dossier_contexte_fige` en seconde barrière ; trace d'audit au journal du dossier.
- **Lecture** (`GET …/dossiers[/{dossier}]`, création) : `id`, `nom`, `pays`, `devise`, `decimales`, `fuseau`, `langue`, `forme_juridique`, et `identifiants_legaux` (lecture d'un dossier et création, pas la liste). `GET /api/cabinets/{cabinet}/pays` rend le pack, types d'identifiants bancaires des tiers compris (`identifiants_bancaires`), à tout rôle du cabinet (action Cedar `AccederCabinet` : données publiques du produit, aucune donnée d'un dossier ; la fiche d'un tiers en lit les types d'identifiants).
- **Devise de tenue** : passée à `compta-core` (`DeviseTenue`, via `Contexte::tenue` et les lignes) ; la saisie refuse plus de décimales que l'échelle (422 `montant_echelle_devise_tenue`), la validation aussi (`validation_montant_echelle_devise_tenue`) ; la relecture n'impose aucune échelle. Dossier XOF : formats canoniques v1 à v3 et export v3 ou v4 comme avant ; autre devise : écriture v4 et export v5 (`docs/integrite/format-v5.md`).
- **Date du jour** (validation, lot, contre-passation, alertes, ouverture d'un dossier) : celle du fuseau du dossier, jamais celle d'UTC.
- **Tests** : `tests/contexte_dossier.rs` (dossiers XOF, XAF et CDF de bout en bout, isolation entre cabinets).

## Éditions et alertes

Lectures seules (PR 14), ouvertes aux quatre rôles du cabinet sur les dossiers qu'ils voient
(§20) : `GET …/dossiers/{dossier}/editions/{balance,grand-livre,journaux,centralisateur}` et
`GET …/dossiers/{dossier}/alertes`. Le calcul est celui de `compta_core::editions` ; l'API relit
les écritures validées de l'exercice jusqu'à la fin de la période (et, en mode `provisoire`, le
brouillard équilibré) dans **un seul instantané** (`REPEATABLE READ`, lecture seule), en deux
requêtes à plat par nature d'écriture (`src/base/editions.rs`), et ne calcule rien elle-même.

- Paramètres : `exercice`, `du`, `au`, `mode` (`definitif` par défaut, `provisoire`), `comptes`,
  `journaux` (listes de 50 au plus) ; balance seulement : `format` (2, 4, 6 par défaut, 8) et
  `regroupement` (`compte`, `tronc`). Paramètre inconnu, répété ou invalide : 400.
- Borne : au plus 20 000 écritures par lecture (réglage `editions_ecritures_max`) ; au-delà, 409
  `edition_trop_volumineuse` (réduire la période). Pas de pagination : une édition est un état
  entier. Seules les écritures **de l'exercice** comptent.
- Lecture sur un **pool distinct** (`Requete::pool`, 4 connexions) : la transaction du pipeline
  tient déjà une connexion du pool applicatif ; en prendre une seconde dans le même pool
  interbloquerait l'API sous charge. Test : 16 éditions simultanées pour un pool de 4.
- Une écriture validée relue sans justification (aucune pièce liée) fait échouer l'édition (500) :
  `compta-core` refuse de la reconstituer, et c'est une alerte d'intégrité, non un cas à masquer.
  Seule la validation crée une écriture validée (et exige une justification) ; la reprise de
  données (§9) devra exiger une pièce.
- Mode provisoire : un brouillon déséquilibré ou illisible (valeur stockée que le référentiel
  actuel ne relit plus) est exclu et **signalé** (`brouillons_exclus`), il ne fait jamais
  échouer l'édition.
- Alertes : brouillard non validé par (période, journal) dès le lendemain de la fin de la période
  (AUDCIF art. 22 2°), et échéance de clôture des périodes terminées non clôturées, à 30 jours ou
  dépassée (point 15). La date du jour est celle de l'horloge de la requête.

## Administration du cabinet (PR 9a ; ADR 0012, 0023)

Code : `src/serveur/routes/administration.rs` (routes), `src/serveur/liens.rs` (usage d'un lien),
`src/base/administration.rs` et `src/base/liens.rs` (base), `src/courriel.rs` (saisies),
`src/instance.rs` (commandes), migration `0102_administration.sql`.

- **Routes d'un cabinet** (`/api/cabinets/{cabinet}/…`, administrateur actif, session fraîche pour
  les mutations) : `membres` (liste ; `…/{membre}/role`, `suspension`, `acces`, `sessions`),
  `invitations`, `reinitialisations`, `membres/{membre}/reinitialisation`, `separation-taches`.
  Hors cabinet : `POST /api/liens/utilisation` (anonyme) et `POST /api/moi/invitations/acceptation`.
- **Liens** : 256 bits, empreinte seule en base (table `lien_acces`), un seul vivant par cible,
  24 h (invitation) ou 1 h (réinitialisation). Jamais journalisés. `base::liens::emettre` les crée
  (la file de tâches de la PR 9b les envoie par courriel).
- **Commandes d'instance** (sur le serveur, `SIGMA_URL_BASE_APPLICATION` et `SIGMA_ORIGINE`
  seules requises) :
  ```sh
  api creer-cabinet --nom "Cabinet Diop" --administrateur-courriel awa@cabinet.example --administrateur-nom "Awa Diop"
  api reinitialiser-acces --cabinet <uuid> --courriel awa@cabinet.example --motif-code compte_compromis --motif "Identité vérifiée par appel"
  ```
  La première écrit le lien d'invitation une seule fois sur la sortie standard.

## Courriels (PR 9b ; ADR 0012, 0024)

Code : `src/envoi/` (`config`, `modele`, `transport`, `tache`), migration `0450_taches_courriel.sql`.

- **Relais SMTP, TLS obligatoire** (`STARTTLS` exigé ou TLS implicite ; aucun mode sans TLS). Mot de
  passe lu dans un **fichier** de droits 0600 ou 0400 (`SIGMA_SMTP_FICHIER_MOT_DE_PASSE`), jamais
  dans l'environnement. Sans `SIGMA_SMTP_HOTE`, aucun courriel ne part : les envois attendent dans
  la file et le serveur avertit au démarrage.
- **Envoi par la file de tâches** : l'invitation est planifiée à la demande, la réinitialisation à
  l'échéance du délai de 24 h ; le lien est émis **au moment de l'envoi** (jamais stocké en clair),
  un échec provisoire est rejoué avec un lien neuf (délai doublé, 8 tentatives au plus).
- **Tests** : `tests/envoi.rs` (transport en mémoire, PostgreSQL réel), `tests/envoi_smtp.rs` (faux
  relais en clair : rien n'est envoyé sans TLS). Les tests de `tests/envoi.rs` se sérialisent
  (la file est unique pour l'instance) et closent les envois laissés par les autres binaires.

## Alertes (PR 9c ; ADR 0022, 0025)

Les alertes sont des tâches `notification` créées dans la transaction de l'action (`base::taches::alerter`),
envoyées par le même travailleur que les liens (`envoi::tache`) aux administrateurs actifs du
cabinet de la tâche : exports d'audit et d'intégrité (#157), retard d'horodatage (F6.2), témoin
(question 9b), réinitialisation demandée, annulée ou aboutie (le membre concerné aussi),
changement de droits, séparation des tâches désactivée, connexion par le secours ou par un code de
récupération. Le membre conteste sa propre réinitialisation par
`POST /api/cabinets/{cabinet}/reinitialisations/{id}/contestation`. Tests : `tests/alertes.rs`.

## Trésorerie (L3-21, PR 11 ; ADR 0034 points 1 à 3)

Code : `src/serveur/routes/tresorerie.rs` (cas d'usage), `src/base/tresorerie.rs` (tables),
migrations `0540_compte_tresorerie.sql` et `0541_arrete_caisse.sql`, catalogue `tresorerie.toml`.

- **Compte de trésorerie** (banque, caisse, portefeuille) = un compte du plan + un journal de
  trésorerie. Création **assistée** par `muter` (seule voie de mutation du référentiel) : sous-compte
  `<défaut>-01`… du compte par défaut du type (marque `type_tresorerie` de `syscohada`, jamais un
  numéro dans le code) et journal `BQ1`, `CA1`, `MM1`… (spec §5.2), ou reprise d'un journal de
  trésorerie existant (`journal_existant`, le journal CA par défaut). Devise = devise de tenue (422
  `tresorerie_devise_etrangere` sinon) : la devise d'un compte suit la devise de tenue tant
  qu'aucun compte de trésorerie n'a de mouvement (écriture validée ou arrêté), puis la devise de
  tenue est figée (déclencheurs ordinaires de `0540`). Un journal repris garde le type de son compte
  (409 `tresorerie_type_incoherent`). Compte, journal et type ne changent plus ; nom, plafond
  (caisse), comptes d'écart (caisse) et archivage sont modifiables et journalisés.
- **Avertissements**, jamais des refus : `caisse_solde_crediteur`, `portefeuille_solde_crediteur`,
  `caisse_plafond_depasse` (`compta_core::rapprochement::avertissements_solde`) et
  `virement_interne_non_solde` (marque `virement_interne` de `syscohada`, 585), **calculés à la
  demande** sur les écritures validées (`?au=AAAA-MM-JJ` facultatif). La validation n'est pas
  modifiée (le plan L3 n'y admet que la copie de l'échéance).
- **Arrêté de caisse** : comptage figé en pièce interne `piece-interne-v1` (note d'OD, format
  inchangé) ; écart non nul proposé au brouillard (journal de la caisse, mêmes contrôles que la
  saisie, note en pièce principale) sur le compte d'excédent ou de manquant désigné ; sans compte
  désigné, avertissement `compte_ecart_non_designe` ; brouillon refusé par la saisie : arrêté
  enregistré quand même, avertissement `brouillon_ecart_non_cree` (`raison`). Caisse archivée :
  arrêté admis (ADR 0034, amendement du 2026-12-08). Table `arrete_caisse` en ajout seul.
- Fonctions partagées ajoutées hors du module : `routes::brouillard::{proposer, lier_principale}`
  et `routes::pieces::creer_note` (mêmes contrôles et même stockage que les routes de L2).

| Route | Cedar |
|---|---|
| `GET …/tresorerie/comptes`, `GET …/tresorerie/comptes/{compte_tresorerie}` : solde et avertissements | `ConsulterTresorerie` |
| `POST …/tresorerie/comptes` : création | `ParametrerTresorerie` |
| `POST …/tresorerie/comptes/{compte_tresorerie}/modification` | `ParametrerTresorerie` |
| `GET …/tresorerie/virements-internes` | `ConsulterTresorerie` |
| `POST …/tresorerie/comptes/{compte_tresorerie}/arretes`, `GET` (100 derniers) | `ArreterCaisse`, `ConsulterTresorerie` |

## Relevés : profils, dépôt, analyse (L3-22, PR 12a ; ADR 0034 points 4 à 6)

Code : `src/serveur/routes/releves.rs` (cas d'usage), `src/base/releves.rs` (tables), analyseur
pur `crates/formats` (profil, type texte, limites, alertes), migrations `0560` à `0562`, catalogue
`releves.toml`. L'import des lignes, les doublons de lignes, le contrôle des soldes, les règles et
les propositions de brouillon sont de la PR 12b (section suivante).

- **Profil d'import** (`{"nom", "profil"}`, forme `formats::releve::ProfilBrut` en JSON) : validé
  par `formats` (422 `releve_profil_*` : encodage hors liste, format de date sans année,
  colonnes de montant incohérentes…), stocké sous forme canonique avec son SHA-256. **Ajout
  seul** : la création publie la version 1, `…/versions` la suivante ; une version publiée ne
  change jamais. Au plus `profils_max` profils par dossier (409 `releve_profils_max`) et
  `versions_max` versions par profil (50, comme l'ADR 0030 : 409 `releve_profil_versions_max`) ;
  liste paginée (`apres=`, `limite=` de 1 à 100).
- **Dépôt** : le corps est le fichier, borné **pendant la réception** à `taille_fichier` (413).
  Type « texte » reconnu par le contenu (signatures PDF, JPEG, PNG refusées, aucun octet nul ni
  caractère de contrôle, décodable dans un encodage de la liste fermée : 415 `type_non_admis` ;
  ligne trop longue : 422 `releve_ligne_trop_longue` avec `ligne`). Pièce **externe** `text/csv`
  (WORM, empreinte, rétention du pays), servie en `application/octet-stream` en pièce jointe ;
  statut probant `importe_non_certifie` (D3). Compte de trésorerie archivé : dépôt et analyse
  **admis** (rien n'est comptabilisé ; ADR 0034, amendement du 2026-11-28). Fichier identique
  déjà déposé dans le dossier : 200
  `{"doublon":true,"depots":[…]}`, rien de stocké. Audit : identifiants, empreinte, taille ; ni le
  nom du fichier, ni un libellé, ni un identifiant bancaire.
- **Analyse** (aperçu) : relecture de la pièce (empreinte recalculée), `formats::releve::analyser`
  hors de la boucle asynchrone ; colonnes du profil, premières lignes (`lignes=`, 20 par défaut,
  100 au plus) avec leurs alertes (`libelle_formule`, `caractere_bidirectionnel`), totaux en
  décimal exact, dates extrêmes, premier et dernier soldes lus. Refus : 422 `releve_*` avec la
  ligne fautive ; pièce écartée : 409 `piece_ecartee`. **Aucune écriture** de lignes ni d'audit,
  sauf l'alerte d'une pièce relue altérée ou absente (500 et entrée d'audit, F3.1).
- **Réglages d'instance** (`Reglages::releves`, valeurs initiales de l'ADR 0034 point 6) : 5 Mio,
  20 000 lignes, 50 colonnes, 64 Kio par ligne, 1 000 caractères par cellule, 20 profils par
  dossier ; délai du dépôt : celui des pièces.

| Route | Cedar |
|---|---|
| `GET …/releves/profils[?apres=&limite=]`, `GET …/releves/profils/{profil}[?version=]` | `ConsulterTresorerie` |
| `POST …/releves/profils`, `POST …/releves/profils/{profil}/versions` | `ParametrerReleves` |
| `POST …/releves/comptes/{compte_tresorerie}/depots[?nom=&empreinte=]` | `DeposerReleve` |
| `GET …/releves/depots[?compte=]`, `GET …/releves/depots/{depot}` | `ConsulterTresorerie` |
| `GET …/releves/depots/{depot}/analyse/{profil}[?version=&lignes=]` | `ImporterReleve` |

## Relevés : import, doublons, soldes, règles, propositions (L3-22, PR 12b ; ADR 0034 points 5, 7, 8)

Code : `src/serveur/routes/releves/{import,regles,propositions}.rs` (cas d'usage, sous-modules de
`releves`), `src/base/releves/import.rs` (tables), migrations `0570` à `0574`, catalogue
`releves.toml`. Sources des moteurs et choix Sigma : en-tête de chaque sous-module.

- **Import** (`POST …/releves/depots/{depot}/imports/{profil}[?version=]`, corps facultatif
  `{"solde_debut","solde_fin","confirmer":[lignes physiques]}`) : relecture de la pièce, analyse
  par `formats` hors de la boucle asynchrone, lignes **brutes** en ajout seul (`ligne_releve` :
  montants `NUMERIC`, textes tels quels avec leurs alertes, texte brut, empreinte
  `releve-ligne-v1` et rang d'occurrence). **Aucune écriture** (ni brouillon). Pièce écartée :
  409 `piece_ecartee` ; compte de trésorerie archivé : import **admis** (aucune écriture).
- **Doublons** : une ligne dont (empreinte, rang) existe sur le compte est **ignorée et
  signalée** (`ignorees`, avertissement `lignes_deja_importees`, comme OCA) ; rien de nouveau, ou
  fichier identique déjà importé sur le compte (couche 1, ADR 0034) : 409 `releve_deja_importe` avec `imports` (renvoi)
  et `lignes_deja_importees`. `confirmer` importe des doublons jugés distincts au rang suivant
  (`confirmee`), chacun avec sa trace d'audit (`issue=confirmation_doublon`) ; une ligne non en
  doublon : 422 `releve_confirmation_invalide`.
- **Mouvement provisoire** (L4, PR 12b-3 ; spec §9.3, `docs/specification.md:427-428`) : une ligne
  importée que décrit un brouillon `ia` d'alerte `mouvement_provisoire` encore au brouillard (même
  compte, sens, montant, devise, date à `± rapprochement_fenetre_jours`, 30 par défaut) est
  signalée : `mouvements_provisoires` (avec `ambigu`) et avertissement
  `mouvement_provisoire_candidat` à l'import, champ du même nom dans les suggestions de pointage ;
  la sélection par défaut des propositions l'écarte et la rend dans `ignorees`
  (`mouvement_provisoire_candidat` ou `_ambigu`), **une ligne se force en la citant**. Un
  avertissement, aucune action sur le brouillon (ADR 0040). **Mouvement provisoire validé** (PR
  12b-4, migration `0696` : `SELECT` du rôle applicatif sur trois colonnes d'identifiants de
  `avis_virement`) : l'écriture validée issue d'un avis (`brouillon_id`), non contre-passée et non
  pointée (sauf avec cette ligne), décrit la ligne de la même façon (mêmes champs, `validee: true` à
  l'import). Les PR 12b-3 et 12b-4 sont les prérequis de confirmation des PR 17/18, sous les limites
  de l'ADR 0040.
- **Soldes** : déclarés (les deux) ou lus sur toutes les lignes, contrôlés (422
  `releve_soldes_incoherents`, avec la ligne pour un solde lu) ; inconnus : aucun contrôle.
  Sens du fichier déduit des soldes lus, sinon des dates ; s'il reste indéterminable, soldes lus
  non retenus et avertissement `releve_soldes_ambigus` (ADR 0034, précision du 2026-11-29).
  Rupture avec le relevé précédent du compte : avertissement `releve_rupture_solde`.
- **Verrous** (ordre de l'ADR 0032 point 8) : import : compte de trésorerie `FOR SHARE` (rang 3),
  pièce `FOR SHARE` (rang 4 : écart concurrent vu), `compteur_pointage` `FOR UPDATE` (rang 8)
  avant la recherche des doublons ; propositions : calendrier des dates visées (rang 1), puis 3, 4
  et 8, avant la saisie. Seconde barrière `UNIQUE (compte, empreinte, rang)`.
- **Règles** (`ParametrerReleves`) : ordonnées par `rang`, la première qui correspond l'emporte ;
  critères compte de trésorerie, sens, montant signé min et max, libellé (`contient`,
  `ne_contient_pas` sans casse, sur libellé ou référence ; `expression` linéaire bornée par
  `bornes_motif`) ; effet : compte, tiers, libellé ; versionnées en ajout seul (désactiver =
  version `actif: false`) ; au plus `regles_max` (100) et `regle_versions_max` (50).
- **Compte d'attente** (`ParametrerTresorerie`) : rôle `attente_releve` de `syscohada`, désigné
  par numéro (compte de mouvement actif, ni collectif ni de trésorerie), versionné en ajout seul ;
  la lecture rend aussi les suggestions des données (4711, 4712, à confirmer).
- **Propositions** (`ImporterReleve`) : `{"lignes":[…]}` facultatif (sinon lignes sans
  proposition en cours ni refus permanent — montant nul, devise différente, échelle, période
  close —, filtrées en SQL avant la limite `propositions_max` = 100 par appel) ; un **brouillon** par ligne par
  `routes::brouillard::proposer` (mêmes contrôles que la saisie), relevé en pièce principale ;
  contrepartie : règle, sinon compte d'attente (409 `releve_compte_attente_non_designe` s'il manque).
  Compte de trésorerie archivé : proposition **admise** (le brouillon n'est qu'une proposition ;
  ADR 0034, amendement du 2026-12-08). Ligne ignorée avec un code :
  `deja_proposee`, `montant_nul`, `devise_differente`, refus de la saisie ; aucune proposée : 409
  `releve_aucune_proposition`. Un libellé repris d'une ligne à alerte (`libelle_formule`…) est rendu
  dans `avertissements`, sans modification (neutralisation à l'export, L7). Statut des lignes : `a_proposer`, `proposee`, `comptabilisee`,
  `a_justifier` (proposition sur le compte d'attente).
- **Audit** : identifiants, empreintes, nombres, versions ; jamais un libellé, un montant ni un
  solde.

| Route | Cedar |
|---|---|
| `GET …/releves/regles[?apres=&limite=]`, `GET …/releves/compte-attente` | `ConsulterTresorerie` |
| `POST …/releves/regles`, `POST …/releves/regles/{regle}/versions` | `ParametrerReleves` |
| `POST …/releves/compte-attente` | `ParametrerTresorerie` |
| `POST …/releves/depots/{depot}/imports/{profil}[?version=]` | `ImporterReleve` |
| `GET …/releves/imports[?compte=&depot=&apres=&limite=]`, `GET …/releves/imports/{import}` | `ConsulterTresorerie` |
| `GET …/releves/imports/{import}/lignes[?apres=&limite=<1…500>]` | `ConsulterTresorerie` |
| `POST …/releves/imports/{import}/propositions` | `ImporterReleve` |

## Prélèvements : reconnaissance, contrôle, propositions (L3-24, PR 14 ; ADR 0034 point 10)

Code : `src/serveur/routes/prelevements/{codes,regles,propositions,controle}.rs`,
`src/base/prelevements.rs`, migrations `0575` et `0576`, catalogue `prelevements.toml`. Un
**mécanisme**, pas une thèse comptable (B5) : le dossier choisit les rôles et les comptes.

- **Paramétrage** d'une règle de suggestion (`ParametrerReleves`) : codes génériques du socle de
  `crates/fiscal`, rôle par code (`charge_prelevement` ou `dette_collectee`), exonération déclarée
  (connue d'une version du pays), compte des frais (ni collectif ni de trésorerie) ; versionné en
  ajout seul. Aucun taux ni plafond : ils viennent de la version des paramètres fiscaux de la date
  de l'opération (ADR 0030).
- **Comptes désignés** (`ParametrerTresorerie`) : rôles `charge_prelevement` et `dette_collectee`
  dans `compte_role_dossier` (`0573`) ; **aucune suggestion** (données de `syscohada`).
- **Reconnaissance** : la première règle active qui correspond à la ligne (ordre des propositions
  de relevé) porte un paramétrage actif. Aperçu paginé avec le montant attendu de chaque
  prélèvement (`statut` `calcule`, `exonere` ou `non_calculable` avec son motif).
- **Propositions** (`ProposerPrelevement`) : `{"operations":[{"paiement","prelevements":[{"code",
  "ligne"}],"frais":[…]}]}` facultatif (sinon chaque paiement reconnu sans proposition en cours,
  seul) ; un **brouillon** par opération (trésorerie au net, contrepartie de la règle, ligne de
  chaque prélèvement sur le compte de son rôle, frais), montants **du relevé**, relevé en pièce
  principale ; contrôle inscrit (`conforme`, `ecart`, `exonere`, `non_calculable`) avec la version
  des paramètres fiscaux. Rôle d'une ligne de prélèvement rattachée sans compte désigné : 409
  `prelevement_compte_non_designe` avant toute écriture. Opérations ignorées avec un code ; aucune : 409 `prelevement_aucune_proposition`.
  Une ligne n'a qu'un brouillon en cours, **partagé avec les propositions de relevé** (la vue
  `lignes!` de `base/releves/import.rs` lit les deux tables). Verrous et refus (pièce
  écartée ; compte archivé admis) : ceux des propositions de relevé.
- **Contrôle** : `assiette × taux / 100`, plafond par transaction **avant** l'arrondi, arrondi à
  l'échelle de la devise de tenue (moitié éloignée de zéro) ; exonération retenue sous son seuil
  (inclus), fenêtre de temps signalée, non contrôlée. Un écart n'empêche rien.
- **Audit** : identifiants, versions, statuts des contrôles ; jamais un libellé ni un montant.

| Route | Cedar |
|---|---|
| `GET …/prelevements/regles[?apres=&limite=]`, `GET …/prelevements/codes[?date=]`, `GET …/prelevements/comptes` | `ConsulterTresorerie` |
| `POST …/prelevements/regles/{regle}` | `ParametrerReleves` |
| `POST …/prelevements/comptes` | `ParametrerTresorerie` |
| `GET …/prelevements/imports/{import}/reconnaissance[?apres=&limite=]` | `ConsulterTresorerie` |
| `POST …/prelevements/imports/{import}/propositions` | `ProposerPrelevement` |
| `GET …/prelevements/propositions[?import=&apres=&limite=]` | `ConsulterTresorerie` |

## Rapprochement : état à une date, figement (L3-23, PR 13b ; ADR 0034 point 9)

Routes du module `rapprochement` (`src/serveur/routes/rapprochement/etat.rs`), sous
`/api/cabinets/{cabinet}/dossiers/{dossier}/rapprochement/comptes/{compte_tresorerie}` :
- `GET …/etat?date=AAAA-MM-JJ` (`ConsulterTresorerie`, les quatre rôles ; défaut : le jour du
  dossier) : état **calculé** par `compta_core::rapprochement` dans un instantané unique ; rend
  les ouvertures (relevé : solde de début du premier relevé, `declare`, `lu` ou `inconnu` ;
  comptable : à-nouveaux et lignes antérieures au départ non pointées), les soldes, les sommes non
  pointées, l'écart, **`ecart_nul` et les listes de suspens** des deux côtés, les empreintes des
  relevés, les bornes lues (`rang_registre`, `rang_imports`, `rang_chaine`) et la mention
  `qualite_releve: importe-non-certifie` (D3) ; avertissements `aucun_releve`,
  `ouverture_releve_inconnue`, `ouvertures_discordantes` (écart non nul : issue, importer le
  relevé antérieur), `a_nouveaux_presents` (à-nouveaux ou exercice antérieur dans l'ouverture
  comptable : double compte possible, limite connue avant L6).
- `POST …/etats` `{"date": "AAAA-MM-JJ"}` (`FigerRapprochement` : administrateur et valideur) :
  compte de trésorerie `FOR SHARE` (rang 3) puis compteur de pointage `FOR UPDATE` (rang 8) ;
  date au plus tard le jour du dossier (sinon 422 `etat_rapprochement_date_future`, choix
  Sigma) ; **instantané** de l'instant `calcule_le`, non une promesse de rejeu ; pièce
  interne `etat-rapprochement-v1` (`docs/integrite/etat-rapprochement-v1.md`) et ligne de
  `etat_rapprochement` en **ajout seul** (`0585` ; le déclencheur exige les rangs du compteur
  et une pièce interne non écartée). 201 avec l'état, la pièce et son empreinte.
- `GET …/etats?apres=<date>_<id>&limite=n` : états figés, dates décroissantes (50 par défaut,
  200 au plus) ; la pièce, téléchargeable par la route des pièces, fait foi.
- Rupture d'un pointage pris dans un état figé (rang au plus `rang_registre` de l'état, lignes
  datées au plus tard sa date) : avertissement `pointage_fige`, **jamais de refus** (B3).

Réglage d'instance : `SIGMA_RAPPROCHEMENT_ETAT_LIGNES_MAX` (lignes lues au plus de chaque côté,
50 000 par défaut, 1 à 500 000 ; au-delà, 409 `etat_rapprochement_trop_volumineux`). Rien n'est
propre à un pays : l'état ne lit aucune donnée du paquet (seule la rétention de la pièce en vient,
comme pour toute pièce).

## Lettrage (L3-18, PR 9a ; ADR 0032)

Code : `src/serveur/routes/lettrage.rs` (cas d'usage), `src/base/lettrage.rs` (tables), migration
`0520_lettrage.sql`, catalogue `lettrage.toml`. Règles : crate pur `compta_core::lettrage`, que
l'API **utilise** (registre du compte rebâti de la base, opérations rejouées par **rang
d'opération** persisté, `imputer`, `rompre`).

- **Ajout seul** : `lettrage` (opération : lettre, rang, date de l'opération, origine, auteur),
  `lettrage_lien` (lien partiel débit-crédit, montant `NUMERIC`), `lettrage_rupture` (dé-lettrage :
  date, auteur, motif) ; aucune écriture validée n'est modifiée. Résiduel calculé, jamais stocké.
  `compteur_lettrage` (dernière lettre, dernier rang) est l'état dérivé pris `FOR UPDATE`.
- **Conditions** (Tryton `move.py:646-690`) : lignes validées du dossier, même compte, compte
  lettrable selon les données de `syscohada`, même tiers résolu, au moins un débit et un crédit,
  non soldées ; aucun contrôle de période au lettrage. Un appel lettre N lignes (200 au plus),
  imputées du plus ancien au plus récent.
- **Dé-lettrage** : rupture en ajout seul, refusée (409 `lettrage_exercice_clos`) si une ligne
  liée appartient à un exercice clos, quelle que soit la date de l'opération (B2 ; ADR 0032,
  amendement du 2026-11-29) ; un lettrage dont une ligne est déjà dans un exercice clos reçoit
  l'avertissement `lettrage_non_rompable`. Une rupture ne précède jamais
  son lettrage (date recadrée sur celle du lettrage, jour du dossier gardé dans l'audit).
- **Verrous** (ADR 0032 point 8) : lettrage, compte puis tiers `FOR SHARE` puis compteur ;
  rupture, calendrier `FOR SHARE` puis compteur. Seconde barrière **autonome** : le déclencheur
  `lettrage_lien_controle` prend lui-même le compteur `FOR UPDATE`, puis contrôle sens, compte,
  même tiers et résiduel jamais négatif.
- **Tiers résolu** : `base::lettrage::tiers_resolus` et `tiers_rattaches`, seul point de lecture
  (vue `tiers_resolu` de la fusion, PR 7b ; le déclencheur la lit aussi, migration `0595`).
- **Raccord avec l'échéancier** (ADR 0033 point 2) : `base::echeancier::residuel` lit le résiduel
  réel (`base::lettrage::residuels`, agrégat des liens non rompus) ; la révision d'une échéance
  prend d'abord le compteur du compte de la ligne (`verrouiller_compte_de_ligne`), la lecture de
  l'échéancier non. L'imputation au kilomètre suit l'échéance effective au jour de l'opération
  (`routes::echeancier::echeance_de`), à défaut la date comptable.

| Route | Cedar |
|---|---|
| `POST …/lettrage/lettrages` : `{"lignes":[{"ecriture":…,"position":…},…],"proposition"?:true}` | `Lettrer` |
| `POST …/lettrage/lettrages/{lettrage}/rupture` : `{"motif":…}` | `Delettrer` |
| `GET …/lettrage/tiers/{tiers}`, `GET …/lettrage/comptes/{compte}` `[?apres=<rang>-<position>&limite=<1…5000>&ouvertes=true\|false]` : lignes (page de 1 000 par défaut, curseur `suivant` ; `ouvertes=true` : résiduel non nul seulement, filtré en SQL par l'agrégat de `residuels`), chacune avec le `libelle` de son écriture et son `echeance` effective au jour du dossier (`null` sans tiers), résiduels, lettres, lettrages et ruptures | `ConsulterEditionsTiers` |

### Lettrage automatique (L3-19, PR 9b ; ADR 0032 point 7)

Code : `src/serveur/routes/lettrage/automatique.rs`, `src/base/lettrage/automatique.rs`, migration
`0530_regle_lettrage.sql`. Règles : `compta_core::lettrage` (`RegistreLettrage::proposer`), dans
l'ordre de la spec §10.1 : référence (libellé de l'écriture, normalisé), montant exact à candidat
unique **réciproque**, combinaison bornée ; toujours en **proposition**, rien n'est inscrit.

- **Paramétrage du dossier** (`regle_lettrage`, versionné en ajout seul, 100 versions au plus) :
  combinaison active, `lignes_max` (2 à 6) et `budget` (1 à 100 000 évaluations par groupe et
  par règle), plafonnés aux valeurs initiales de l'ADR ; `application_automatique` (désactivée par
  défaut). Sans version : valeurs par défaut (version 0).
- **Proposition validée** : la route du lettrage manuel avec `"proposition": true` refait le
  calcul du groupe (compte, tiers résolu) sous les verrous et n'accepte qu'une proposition (409
  `lettrage_proposition_perimee`) ; origine `proposition_validee`.
- **Application automatique** (409 `lettrage_automatique_desactive` si le dossier ne l'autorise
  pas) : calcul **avant** les verrous, puis dossier `FOR SHARE` (paramétrage relu), compte et
  tiers bruts et résolus `FOR SHARE`, compteur ; chaque groupe est revalidé sous les verrous
  (lignes ouvertes, résiduels, échéances, tiers rattachés ; changé : écarté, `perimees`) ; une
  proposition touchant un exercice clos n'est jamais appliquée (`non_rompables`, avertissement
  `lettrage_non_rompable` dans les propositions). Inscription par la fonction du lettrage manuel
  (`routes::lettrage::inscrire`), origine `automatique`, sans auteur (acteur `systeme`) ; l'audit
  garde le déclencheur.
- **Verrous** (proposition validée) : compte puis tiers bruts **et** résolus `FOR SHARE`, puis
  compteur ; tiers rattachés relus après les verrous (changés : 409
  `lettrage_proposition_perimee`).
- **Réglages d'instance** (`Reglages::lettrage`, `ReglagesLettrage`) : `budget_page`
  (10 000 000 évaluations par règle et par page), `lignes_ouvertes_max` (20 000),
  `reference_min` (3 caractères).
- **Pages** (F2.16) : par groupes (tiers résolus), `apres=<tiers>|aucun`, `limite` 1 à 500 (100 ; au plus 10 000 000 / `budget` groupes),
  ou `tiers=<id>` ; au plus 20 000 lignes ouvertes par page (409 `lettrage_trop_volumineux`) ;
  calcul dans `spawn_blocking`.
- **Lecture des lignes** : `base::lettrage::lignes` lit chaque référence par clé dans des
  sous-requêtes latérales (`OFFSET 0`) : plan indépendant des statistiques (6,4 s avant, 0,09 s
  après pour 10 000 références, test ignoré `mesure_lecture_de_10000_lignes`).

| Route | Cedar |
|---|---|
| `GET …/lettrage/regles` | `ConsulterEditionsTiers` |
| `POST …/lettrage/regles` : `{"combinaison":…,"lignes_max":…,"budget":…,"application_automatique":…}` | `ParametrerLettrage` |
| `GET …/lettrage/comptes/{compte}/propositions[?apres=&limite=&tiers=]` | `Lettrer` |
| `POST …/lettrage/comptes/{compte}/application` : `{"apres"?,"limite"?,"tiers"?}` | `Lettrer` |

## Éditions de tiers (L3-20, PR 10 ; ADR 0033 points 4 et 5)

Code : `src/serveur/routes/editions_tiers.rs` (cas d'usage), `src/base/editions_tiers.rs`
(lectures en bloc). **Lecture seule**, aucune migration, aucune trace d'audit (comme les éditions
de L2). Calcul : crate pur `compta_core::editions_tiers`, appelé dans `spawn_blocking`.

- **Lignes** : lignes de tiers des comptes collectifs, mode `definitif` (validées) ou `provisoire`
  (avec le brouillard équilibré ; brouillons écartés comptés dans `brouillons_exclus`), tiers
  **résolu** par `base::lettrage::tiers_resolus`/`tiers_rattaches`, échéance effective
  (`routes::echeancier::echeance_de`), lettrages rebâtis par `routes::lettrage::charger`.
- **Périmètre** : grand livre, balance et relevé d'activité suivent la règle de L2 (un exercice,
  ouverture) ; balance âgée et relevé des lignes ouvertes à une date `D` lisent depuis le premier
  jour de l'exercice des derniers à-nouveaux validés au plus tard `D` **détaillés par tiers**
  (ligne de tiers sur un compte collectif ; des à-nouveaux agrégés ne comptent pas), sinon depuis
  le premier exercice (jamais à la fois les lignes de N et les à-nouveaux de N+1).
- **Signaux** : `avertissements` (`lettrage_hors_perimetre` : lien entre une ligne lue et une
  ligne antérieure au premier jour lu, écart possible entre tranches et solde auxiliaire, résolu
  en L6) ; `lignes_collectives_sans_tiers` (écartées comme chez Tryton).
- **Calcul** : lectures dans l'instantané, puis reconstitution des écritures, reconstruction des
  registres de lettrage (`routes::lettrage::rebatir`) et calcul dans `spawn_blocking`. Mesure
  locale (build de débogage) : 10 000 écritures, 20 000 lignes, 2 000 tiers : 0,67 s par page.
- **Pagination imposée** (F2.16) : `limite` (1 à 500, 100 par défaut) blocs (compte, tiers) par
  page, curseur `apres=<compte>_<tiers>` rendu dans `suivant` ; totaux toujours complets ; plus de
  `editions_ecritures_max` écritures lues : 409 `edition_trop_volumineuse`.

| Route | Cedar |
|---|---|
| `GET …/editions-tiers/balance-agee[?date=&mode=&bornes=&comptes=&tiers=&apres=&limite=]` (bornes par défaut 30, 60, 90 ; une à quatre, strictement croissantes et positives, sinon 422 `bornes_invalides` : ADR 0033, amendement du 2026-11-28) | `ConsulterEditionsTiers` |
| `GET …/editions-tiers/grand-livre`, `GET …/editions-tiers/balance` (`[?exercice=&du=&au=&mode=&comptes=&journaux=&tiers=&apres=&limite=]`, balance : `format=2\|4\|6\|8`) | `ConsulterEditionsTiers` |
| `GET …/editions-tiers/releves/{tiers}[?contenu=activite\|ouvertes&…]` | `ConsulterEditionsTiers` |

## Fournisseur de modèle sortant (L4-19, PR 7 ; ADR 0036 et 0039)

Module `api::ia` (garde, client, configuration) et `api::base::appel_ia` (accès aux tables). **Aucun
appel réel** tant qu'un fournisseur n'est pas retenu (B1) et qu'aucune pièce réelle n'est permise
(ADR 0036 point 5) : sans `SIGMA_IA_ACTIVEE=1`, le serveur ne lit rien et n'envoie rien.

- **Quatre verrous, chacun refuse par défaut** : l'instance (`SIGMA_IA_ACTIVEE`), le dossier (`parametre_ia_dossier.ia_active`, faux sans ligne), la politique de localisation (fichier `SIGMA_IA_POLITIQUE` : fournisseurs, régions, tarifs, triplets par pays, attestations ; modèle `ia-politique.toml.example`, valeurs fictives) et les **plafonds** (sept variables, tous ou aucun ; aucun ⇒ `plafond_non_configure`).
- **Garde** (`ServiceIa::appeler`) : à chaque essai, transaction de contrôle (réglage du dossier, pays, `ia::evaluer`, plafonds, **réservation** au coût maximal estimé) ; appel hors transaction ; transaction de résultat (jetons, durée, issue, coût réel). Un refus n'envoie rien et ne laisse aucune ligne. Le service est générique sur `FournisseurModele` : le pipeline (PR 8 et 9) l'emploie, les tests passent un fictif.
- **Client** (`ia::http`) : hôte exact de la région, TLS vérifié (rustls, racines du système), aucune redirection, adresses non publiques refusées (sauf hôte déclaré en mode « instance »), délai et taille bornés, clé en en-tête sensible jamais journalisée. Famille `chat_completions` (aucun outil, température 0).
- **Pays** : `fiscal::RegistreProtection` (série `protection-donnees.toml` par pays, ADR 0030 amendé) fournit l'obligation de stockage sur le territoire ; aucun pays n'est écrit dans le code.
- **Reporté** : alerte `plafond_ia` (PR 9). Route d'administration du réglage, action Cedar et audit : faits par la PR 17-2 (`POST …/parametres-ia`).
- **Tests** : `tests/fournisseur_ia.rs` (PostgreSQL : désactivé par défaut, localisation, plafonds, concurrence, essais, ajout seul, isolation, droits de `sigma_ia`) ; unitaires dans `src/ia/*` (client contre un serveur local en clair, configuration, déclarations, protocole, adresses) ; `ia/tests/politique.rs`, `fiscal/tests/protection.rs`.

## Pipeline d'extraction (L4-20, PR 8 ; ADR 0022, 0037, 0038, 0039)

Module `api::extraction` (boucle supervisée, étapes, contrôles, configuration) et
`api::base::extraction` (accès aux tables). Il ne démarre que si l'IA est activée **et** que
`SIGMA_URL_BASE_IA` est fournie ; il **échoue fermé** (pas de compartiment des dérivés, rôle
`sigma_ia` trop privilégié, utilisateur technique absent : aucune boucle, aucune tâche planifiée, la
pièce reste `analysee`).

- **Flux** : `analysee` → tâche `classification` (planifiée par le superviseur dans la transaction de
  l'état) → `classee` → tâche `extraction` → `extraite` → tâche `proposition` → `proposee` (brouillon) ou `manuelle`.
  Chaque étape : lecture sous `sigma_ia` (Cedar), lecture des pages hors transaction (empreinte
  recalculée), appel gardé, validation de la sortie (**non fiable**), écriture en une transaction
  (Cedar, verrou, états, audit v2), puis planification de la suite.
- **Reprise** : l'état est relu à chaque prise ; une étape déjà écrite n'est pas rejouée.
  Une étape épuisée range la pièce en `manuelle` **avant** de terminer la tâche (jamais de pièce
  sans tâche) ; un arrêt entre la réponse du modèle et l'écriture rejoue l'appel (comptabilisé).
  Les pièces déjà `analysee` à l'activation du pipeline ne sont pas rattrapées (ADR 0039).
- **Repli** : tout échec mène à `manuelle` avec un code stable (`CODES_MANUELS_PIPELINE`) ; une
  panne d'infrastructure rejoue la tâche (délai doublé) puis range la pièce.
- **Règle 6** : l'étape `proposition` n'écrit qu'un **brouillon** d'origine `ia` (jamais d'écriture
  validée, de lettrage ni de pointage) : imputation (règle, historique du tiers, modèle sur
  candidats), écriture construite par `compta-core`, confiance calculée par le code, repli manuel
  sans brouillon (`tiers_inconnu`, `compte_a_creer`, `contexte_invalide`, etc.). Voir l'ADR 0039
  (amendement de la PR 9).
- **Routes** : `POST …/pieces/{piece}/retraitement` (nouvelle tentative motivée) et
  `GET …/pieces/{piece}/traitement` (historique des états) ; PR 10b-1 : `GET …/pieces/{piece}/doublons`
  (propositions de doublon de la pièce et leur décision, `ConsulterEditions`) et
  `POST …/pieces/{piece}/doublons/decision` (`DecideDoublon` : administrateur, valideur,
  collaborateur ; corps `{autre, couche, decision: fusion|lien|distinct, conservee?, motif}` ; 400 forme
  du corps, 404 paire absente ou d'un autre dossier (uniforme, F3.5), 409 `doublon_deja_decide` (une
  autre décision existe ; le rejeu de la même rend la réponse initiale, 200), 409 `doublon_fusion_sans_effet`
  (rien où joindre l'autre pièce : rien n'est enregistré), 409 `piece_deja_absorbee`, 409 `piece_ecartee`
  ou `trop_de_pieces` si la fusion ne peut pas joindre la pièce ; une décision est définitive (choix
  Sigma) ; ADR 0040, amendement de la PR 10b-1).
- **Couche 4 (PR 10b-2)** : un reçu (`type_document = recu`, toujours en traitement manuel) et une
  facture d'achat du **même dossier** de même tiers connu, même TTC exact, même devise et dates à
  `rapprochement_fenetre_jours` (30 par défaut) au plus sont proposés en **lien** (`doublon_piece`,
  couche 4, motif `recu_facture_achat`), dans les deux ordres d'arrivée ; ni avoir ni vente ; aucune
  migration (choix Sigma, à confirmer par l'expert-comptable : ADR 0040, amendement de la PR 10b-2).
  **La fenêtre est celle de la couche 3** (`0657` : écart avis ↔ relevé) : la régler règle aussi la
  couche 4 ; un réglage distinct (migration `0636`) reste reporté (la route d'écriture existe depuis la PR 17-2). Limites : reçu contre reçu
  non traité (seul le hachage les signale) ; « reçu = preuve du règlement » non matérialisé (la
  décision `lien` n'a aucun effet).
- **Tests** : `tests/extraction.rs` (PostgreSQL, fournisseur fictif : flux complet SN et ZZ, refus de
  localisation, IA désactivée, sorties hostiles, contrôle bloquant, page altérée, reprise, rejeu,
  droits de `sigma_ia`, isolation, routes) ; unitaires dans `src/extraction/*` ;
  `tests/superviseur.rs` (chaînage). Les tests du lot partagent la file de tâches de la base : le
  fichier sérialise ses bancs.

## Travailler en voies parallèles

Trois voies avancent en parallèle sur le lot L2 : **authentification** (PR 8b, 8c, 9),
**comptabilité** (PR 11 à 15 : référentiel, pièces, brouillard, éditions, intégrité) et
**interface** (PR 16 à 18, `web/`). Règle : **une voie n'édite que ses modules**. Les registres
communs (liste des modules de routes, cas d'usage, fichiers de cas d'isolation) sont déjà
remplis pour tous les modules prévus ; les points d'insertion communs qui restent ont un
emplacement par voie, séparé des autres par un commentaire.

| Voie | Fichiers qui lui appartiennent |
|---|---|
| Authentification | `src/serveur/routes/{facteurs,passkeys,administration}.rs`, `tests/isolation/{facteurs,passkeys,administration}.rs`, `catalogue/<module>.toml` de ses tables, migrations `0100` à `0199`, `crates/authz/politiques/schema/utilisateur.cedarschema` et `utilisateur.cedar`, section « utilisateur » de `crates/authz/src/action.rs` ; méthode de secours (PR 8b) : `src/facteurs/`, `src/serveur/facteurs.rs`, `src/base/{facteurs,evenement}.rs`, `catalogue/facteurs.toml`, `crates/authz/politiques/schema/facteurs.cedarschema`, `crates/authz/politiques/facteurs.cedar`, `crates/authz/src/facteurs.rs` |
| Comptabilité | `src/serveur/routes/{referentiel,brouillard,editions}.rs` et leurs fichiers de cas, migrations `0200` à `0299` ; pièces (`pieces`) : `0300` à `0399` ; intégrité (`integrite`) : `0400` à `0499` ; `crates/authz/politiques/schema/{dossier,ecritures}.cedarschema`, `roles/{dossier,ecritures}.cedar`, sections correspondantes de `action.rs` |
| Interface | `web/` |

Points d'insertion communs, une ligne ou un bloc par voie : bras de `routes::executer` et de
`serveur::moi::executer` (remplacer `match cas {}` par l'appel au module), emplacement de la voie
dans `serveur::config::Configuration`, index des variables ci-dessus, `corps_de` de
`tests/commun/serveur.rs` (corps d'exemple d'une mutation). Les champs de journal d'un module se
déclarent dans sa tranche (`Module::champs_journal`), ceux d'un module hors routes à côté de
`horodatage::CHAMPS_JOURNAL`. `crates/authz/politiques/invariants.cedar` reste d'un seul tenant :
une modification y est revue par toutes les voies.

### Lot L3 : voie « tiers et trésorerie » (PR 6 de `docs/lots/L3.md`, L3-14)

La PR 6 a branché d'avance **tous** les modules de L3 : `pub mod`, variante de `CasUsage`, bras de
`CasUsage::module`, entrée de `MODULES` et bras de `routes::executer` (qui appelle déjà
`<module>::executer`), `mod` et bras de `cas_du_module` dans `tests/isolation/main.rs`. Chaque
squelette a une tranche vide, une énumération `Cas` vide et un `executer` réduit à `match cas {}` :
aucune route, aucun accès à la base. **Une PR de L3 n'édite donc aucun registre commun** : elle
remplit les fichiers de son module (`src/serveur/routes/<module>.rs`, `tests/isolation/<module>.rs`,
`tests/commun/<module>.rs`, `catalogue/<module>.toml`) et sa sous-plage de migrations. Les actions Cedar de L3 sont **toutes** déclarées, avec leurs politiques
et leurs tests (une matrice par domaine dans `crates/authz/tests/politiques.rs`).

| PR | Module de routes et fichier de cas | Catalogue | Migrations | Fichiers Cedar (si une action manque) |
|---|---|---|---|---|
| 7a, 7b | `tiers` | `tiers.toml` | `0500`–`0509` | `schema/tiers.cedarschema`, `roles/tiers.cedar`, section « tiers » de `action.rs`, `MATRICE_TIERS` |
| 8 | `echeancier` | `echeancier.toml` | `0510`–`0519` | idem (domaine « tiers ») |
| 9a, 9b | `lettrage` | `lettrage.toml` | `0520`–`0539` | `schema/lettrage.cedarschema`, `roles/lettrage.cedar`, section « lettrage », `MATRICE_LETTRAGE` |
| 10 | `editions_tiers` | aucun (lecture seule) | aucune | domaine « tiers » |
| 11 | `tresorerie` | `tresorerie.toml` | `0540`–`0559` | `schema/tresorerie.cedarschema`, `roles/tresorerie.cedar`, section « trésorerie », `MATRICE_TRESORERIE` |
| 12a, 12b | `releves` | `releves.toml` | `0560`–`0579` | domaine « trésorerie » |
| 13a, 13b | `rapprochement` | `rapprochement.toml` | `0580`–`0589` | domaine « trésorerie » |
| 14 | `prelevements` | `prelevements.toml` | aucune prévue | domaine « trésorerie » |

Les routes de tiers de L2 (`referentiel` : liste, création, modification) sont reprises par la
PR 7a dans `tiers`, aux mêmes chemins, sous les actions de L3 (section « Tiers » ci-dessous).
Points communs restants, rarement touchés : `invariants.cedar` (une action de L3 qui exigerait la
ré-authentification ; déjà fait pour la fusion et l'anonymisation) et `SENSIBLES` dans les tests de
`authz`. Le corps d'exemple d'une mutation (`corps_de` de `tests/commun/serveur.rs`) est déjà
délégué à `tests/commun/<module>.rs` (fonction `corps`, réduite à `match cas {}`).

`Cargo.lock` se **régénère**, il ne se fusionne pas à la main : en cas de conflit, reprendre la
version de `main` puis relancer `cargo build` (ou `cargo update -p <crate>` pour la seule
dépendance ajoutée). De même, `.sqlx/` se régénère par `cargo sqlx prepare --workspace`.

## Tiers (lot L3, PR 7a ; ADR 0031)

Code : `src/serveur/routes/tiers.rs` (routes, contrôles de forme, différences, traces),
`src/base/tiers.rs` (seul module qui écrit dans `tiers` et ses tables de fiche), migrations `0500`
à `0504`, types d'identifiants bancaires dans `crates/syscohada/data/pays.toml`
(`[[identifiant_bancaire]]`). Cedar : `roles/tiers.cedar` ; le rôle est relu en base (défense en
profondeur).

- `GET …/tiers` (`ConsulterTiers`, quatre rôles) : liste paginée (`apres`, `limite` ≤ 200), triée
  par nom ; filtres facultatifs `q` (texte encodé en URL, 1 à 200 caractères sans caractère de
  contrôle ni de format, cherché sans casse comme sous-chaîne littérale dans le **code ou le nom**
  seulement), `actif` (`true`, `false`), `type` ; requête paramétrée, curseur conservé.
  `GET …/tiers/{tiers}` : fiche (en-tête, identifiants, adresses, contacts, `avertissements`,
  `fusion` `{id, cible}` si le tiers est la source d'une fusion non rompue, `sources_fusion`,
  `anonymisation` : étapes faites), **sans** coordonnées bancaires.
- `GET …/comptes` (référentiel) : chaque compte dit s'il est `lettrable` (marque `lettrable` de
  `syscohada`, prédicat des routes du lettrage) et, s'il est collectif, ses `types_tiers` admis
  (marque `tiers` du référentiel copié ; vide sinon) : la fiche n'offre que les comptes qui
  admettent le type choisi.
- `POST …/tiers` (`CreerTiers` : administrateur, valideur, collaborateur) : `nom`, `type`, `compte_collectif`
  (contrôle croisé du référentiel, comme en L2 : 400), `code` facultatif (`A-Z 0-9 . _ -`, 1 à 20 ;
  tiré d'office `T` et six chiffres ; unique : 409 `tiers_code_deja_utilise` ; suite épuisée par un
  code saisi : 409 `tiers_code_tirage_impossible`), `devise`, `assujetti_tva`, `soumis_retenue`.
  Le code ne change jamais ; `type` et `compte_collectif` se modifient, **même après le premier
  mouvement** (contrôle croisé du référentiel : 400) : le nouveau compte ne vaut que pour les
  écritures futures, chaque ligne existante garde le sien (ADR 0031 point 1, amendement du
  2026-11-28, comme Tryton et Odoo).
- `POST …/tiers/{tiers}/modification` (`ModifierTiers` : rôles de saisie) : `nom`, `devise` (`null`
  l'efface), indicateurs, `condition_reglement` (condition du dossier, sinon 404 ; `null` l'efface ;
  PR 8) ; `identifiants`, `adresses`, `contacts` : une liste présente **remplace**
  la liste (ligne gardée par son `id`, ajoutée sans `id`, retirée si absente). Identifiants : types
  du pack du pays **du dossier**, un par type (422 `tiers_identifiant_type_inconnu`) ; valeurs
  bornées (422 `tiers_valeur_invalide`), sans caractère de contrôle ni de format Unicode `Cf` (422
  `tiers_caractere_invalide`) ; rien ne change : 409 `aucun_changement`.
- `POST …/tiers/{tiers}/archivage` `{motif?}` (motif **facultatif**, migration `0591`) et
  `…/desarchivage` (`ArchiverTiers`) : archivé, le tiers reste saisissable au brouillard, avec
  l'avertissement `tiers_archive` (ADR 0031 point 5, amendement du 2026-11-28 : ni Tryton ni Odoo
  ne refusent), ou `tiers_anonymise` s'il est anonymisé (réponse de la création et de la
  modification d'un brouillon ; audit : `avertissements=<code>@<ligne>`) ; désarchivage sous le
  contrôle croisé.
- `GET` et `POST …/tiers/{tiers}/comptes-bancaires` : lecture `ConsulterCoordonneesBancairesTiers`
  (**auditeur exclu**, VP17), remplacement `ModifierTiers` ; type du pack (422
  `tiers_compte_bancaire_type_inconnu`), aucune règle de forme ; chaque modification crée la
  notification `coordonnees_bancaires_tiers` aux administrateurs (F1.26).
- **Doublons signalés**, jamais refusés : même type et même valeur d'identifiant, même numéro
  bancaire chez un autre tiers du dossier (comparaison en majuscules, blancs, espaces insécables
  et caractères de format retirés) ; forme d'un courriel.
- **Audit** : une trace par changement, au dossier ; opérations, noms de champs, types ; jamais un
  nom, une adresse, un numéro ni le motif d'archivage.
- Bornes (limites de sécurité, F2.16, ordres de grandeur) : 10 identifiants, 20 adresses,
  50 contacts, 20 coordonnées bancaires ; dépassement : 422 `tiers_trop_d_identifiants`,
  `tiers_trop_d_adresses`, `tiers_trop_de_contacts`, `tiers_trop_de_comptes_bancaires`.

### Fusion, rupture, anonymisation (PR 7b, L3-16 ; ADR 0031 points 6 et 7)

Migrations `0505` (`tiers_fusion`, `tiers_fusion_rupture`, vues `tiers_fusion_active` et
`tiers_resolu` en `security_invoker`, déclencheur `tiers_fusion_profondeur`), `0506`
(`tiers_anonymisation`, une ligne par tiers et par étape) et `0595` (le déclencheur
`lettrage_lien_controle` de `0520` compare le tiers **résolu**) : trois tables **en ajout seul**,
à une exception près : le `motif` des fusions et ruptures peut être mis à `NULL` (`UPDATE (motif)`
et déclencheur `tiers_fusion_motif_efface` ; anonymisation complète, VP17). Actions `FusionnerTiers`, `RompreFusionTiers`, `AnonymiserTiers` :
**administrateur** et session **fraîche** (403 sinon) ; le rôle est relu en base.

- `POST …/tiers/{source}/fusion` `{cible, motif}` : lien en ajout seul, **aucune ligne d'écriture
  réécrite** (chaîne inchangée) ; la source est archivée (motif fixe). Aucune condition de type
  ni de compte collectif (ADR 0031 point 6, amendement du 2026-11-28 : Tryton n'en pose aucune) ;
  tiers distincts (400), profondeur 1 (409 `fusion_chainee`
  : cible déjà source, ou source déjà source ou cible d'une fusion non rompue ; seconde barrière en
  base). Avertissements non bloquants, comme Tryton : `noms_differents`,
  `identifiants_differents` (par type). Verrous `FOR UPDATE` des deux tiers par identifiant
  croissant (un lettrage prend leur ligne `FOR SHARE`).
- `GET …/tiers/{source}/fusion/apercu?cible=<uuid>` (`ApercevoirFusionTiers` : administrateur,
  sans session fraîche) : **aperçu sans effet** (ni verrou, ni écriture, ni trace) des
  avertissements que la fusion rendrait, avant l'action (Tryton `party/party.py:1191-1225`) ;
  mêmes refus que la fusion (400, 404, 409 `fusion_chainee`).
- `POST …/tiers/{source}/fusion/rupture` `{motif}` : ligne de rupture ; aucune fusion non rompue :
  409 `aucun_changement` ; un lettrage non rompu lie des lignes de la source à celles d'un autre
  tiers (la cible ou une autre source de la même cible) : 409 `fusion_non_rompable`. La source
  reste archivée.
- **Tiers résolu** : vue `tiers_resolu` (`resolu_id`), lue par `base::tiers::resoudre`,
  `base::lettrage::tiers_resolus` et `tiers_rattaches`, et par le déclencheur du lettrage ; toute
  requête qui regroupe des lignes par tiers (éditions) la joint ; jamais une lecture directe de
  `tiers_fusion`.
- `POST …/tiers/{tiers}/anonymisation` `{etape}` (`contact` ou `complete`), sur le tiers et les
  sources de ses fusions non rompues. Conditions des deux étapes : tous **archivés** (409
  `tiers_non_archive`), **solde nul** par compte sur leurs lignes validées (409
  `tiers_solde_non_nul`), aucune **échéance saisie** encore ouverte (409
  `tiers_echeance_ouverte`), aucun **brouillon** qui les cite (409 `tiers_brouillon_en_cours`).
  - `contact` : adresses, moyens de contact et coordonnées bancaires supprimés, motif d'archivage
    remplacé par une mention fixe ; nom et identifiants légaux conservés.
  - `complete` : en plus, nom remplacé par une mention fixe, identifiants légaux supprimés et
    motifs des fusions et ruptures qui citent le tiers mis à `NULL`,
    seulement si la dernière écriture validée précède la date du jour du dossier d'au moins la
    rétention du pack de son pays à cette date, relevée par le réglage d'instance (409
    `anonymisation_delai_non_ecoule`) ; sans écriture, rien à conserver. Inscrit aussi l'étape
    `contact` si elle manquait.
  Code, type, compte collectif et ligne du tiers toujours conservés. Étape déjà faite : 409
  `aucun_changement` (une donnée ressaisie après l'étape `contact` s'efface par l'étape
  `complete`, qui refait l'effacement des contacts). Audit : étape et noms de tables, jamais de valeur ni de motif.

## Échéancier (lot L3, PR 8 ; ADR 0033)

Code : `src/serveur/routes/echeancier.rs` (routes, modèles d'usage, conversions vers `compta_core::echeance`),
`src/base/echeancier.rs` (tables), migrations `0510` à `0514`, catalogue `echeancier.toml`.

- **Conditions de règlement** (`condition_reglement`, `condition_reglement_terme`, configuration) :
  code (texte de 1 à 20 caractères sans caractère de contrôle ni de format, unique dans le dossier :
  409 `condition_reglement_code_deja_utilise` ; immuable, choix de Sigma Books non exigé par
  l'ADR 0033),
  libellé, activité, 1 à 50 termes (`valeur` : `pourcentage` du total, `fixe` ou `solde` ;
  `delai` : `jours`, `fin_de_mois`, `fin_du_mois_suivant`, `jour_du_mois_suivant` avec `jour` 0 à
  31 ; `jours` signé). Dernier terme = solde, pourcentages sous 100 : contrôles de `compta-core`
  (422 `condition_reglement_invalide`). Termes remplacés en bloc ; aucune suppression d'une
  condition (archivage par `actif`). **Modèles d'usage** (`MODELES_D_USAGE`, repris d'Odoo, plus
  « 30 jours fin de mois ») créés avec chaque **nouveau** dossier ; les dossiers antérieurs n'en ont
  pas (création par la route).
- **Assistant** `GET …/conditions-reglement/{condition}/echeances?date=AAAA-MM-JJ&montant=1000` :
  termes datés (une ligne de tiers par terme), somme exacte, signe reporté (avoir), montant à
  l'échelle de la devise de tenue (422 `montant_echelle_devise_tenue`) ; aucune écriture.
- **Saisie** : `date_echeance` facultative sur une ligne de brouillon, **ligne de tiers seulement**
  (422 `echeance_sans_tiers`, contrainte en seconde barrière) ; aucune autre règle (Tryton et Odoo
  admettent toute date). **Validation** (unitaire, lot) : `base::validation::inserer` appelle
  `base::echeancier::copier_echeances` (un `INSERT … SELECT`), hors du contenu haché ; chaque
  échéance va sur la ligne validée de même position, compte, sens, montant et tiers, sinon la
  validation échoue entière (500, tout ou rien) ; la contre-passation n'en copie aucune. Colonne exemptée du fil-piège du brouillard (`brouillard_colonne_non_comptable` du
  catalogue : date non comptable, type `date` contrôlé).
- **Échéances** `GET …/echeances/{ecriture}[?au=AAAA-MM-JJ]` : lignes de tiers, échéance
  initiale, révisions, échéance effective à `au` (défaut : jour du dossier ; repli sur la date
  comptable), résiduel, `statut` (`ouverte`, `partiellement_reglee`, `soldee`) et `situation`
  (`a_echoir`, `echue` avec `retard_jours`, `soldee`), calculés.
- **Échéancier d'un tiers** `GET …/echeances/tiers/{tiers}[?au=&ouvertes=true|false&apres=<rang>-<position>&limite=<1…1000>]` :
  lignes validées du tiers **et des sources de ses fusions non rompues** (tiers résolu), dans
  l'ordre de la chaîne (curseur `suivant`, page de 200 par défaut), chacune avec son écriture
  (`ecriture`, `numero`, `date_comptable`, `libelle`) et les mêmes champs calculés que
  l'échéancier d'une écriture ; `ouvertes=true` : résiduel non nul seulement.
- **Révision** `POST …/echeances/{ecriture}/revisions` `{position, nouvelle_echeance, motif}` :
  ajout seul (`echeance_report`, rang suivant), motif obligatoire de 400 octets au plus sans
  caractère de contrôle ni de format (422 `echeance_motif_invalide`), ligne sans tiers : 422
  `echeance_sans_tiers` ; résiduel nul : 409 `echeance_soldee` ; rang pris par une révision
  concurrente : 409 `echeance_revision_concurrente`. **Résiduel** : interface
  `base::echeancier::residuel` (montant entier tant que le lettrage n'est pas livré) ; la PR 9a y
  prend le `compteur_lettrage` du compte `FOR UPDATE` (ADR 0032 point 8) et retire les liens.
- **Audit** : condition (opération, code, champs, nombre de termes), révision (position, rang, dates) ;
  jamais le motif ni le libellé.
- **Rôles relus en base** (défense en profondeur) : constantes du module, recopiées des politiques
  Cedar ; `tests/echeancier.rs` (`les_roles_relus_en_base_suivent_cedar`) vérifie, Cedar forcé,
  qu'ils refusent exactement les rôles que Cedar refuse.

| Route | Cedar |
|---|---|
| `GET …/conditions-reglement`, `GET …/conditions-reglement/{condition}` | `ConsulterTiers` |
| `POST …/conditions-reglement`, `POST …/conditions-reglement/{condition}/modification` | `ParametrerConditionsReglement` |
| `GET …/conditions-reglement/{condition}/echeances` (assistant) | `SaisirBrouillard` |
| `GET …/echeances/{ecriture}`, `GET …/echeances/tiers/{tiers}` | `ConsulterEditionsTiers` |
| `POST …/echeances/{ecriture}/revisions` | `ReviserEcheance` |

## Paramètres fiscaux par pays (ADR 0030)

Code : `src/parametres_fiscaux.rs` (versions que voit un dossier, version enregistrée, rétention), crate `crates/fiscal` (socle, paquets de pays, registre ; `api` ne nomme aucun pays), migration `0207`.

- **Registre** : `Application` porte `fiscal::Registre::officiel()` (validé au démarrage : le binaire refuse de démarrer s'il est invalide) ; `Requete::registre_fiscal()` le donne au cas d'usage ; les tests le substituent (`Application::remplacer_registre_fiscal`). Le pays vient du contexte du dossier (ADR 0027).
- **Version choisie par la date comptable** de l'écriture : `ParametresDuDossier::applicable(date)`. La saisie contrôle les étiquettes contre elle (valides ce jour-là), le brouillon enregistre `version_parametres`, la validation (unitaire, lot) la recalcule, **recontrôle les étiquettes** (422 `etiquette_invalide`) et l'enregistre dans l'écriture (colonne et clé `parametres=` du contenu haché). La contre-passation reprend la version de son origine. Les relectures (éditions, contre-passation) utilisent la **version enregistrée**, sans égard aux dates de validité.
- **Aucune version applicable** (date antérieure à la première version du pays, pays sans paquet) : l'écriture sans étiquette se valide, sans version ; une ligne étiquetée est refusée (422 `parametres_fiscaux_absents` à la saisie, `validation_parametres_fiscaux_absents` à la validation).
- Les vues du brouillon et de l'écriture validée rendent `version_parametres` (absent si aucune).
- **Pays figé** : la modification du contexte refuse de changer le pays d'un dossier qui a une version de paramètres propre (409 `dossier_parametres_fiscaux_propres`) ; la table existe (migration `0208`), sa lecture et sa création arrivent avec la PR 4 (ADR 0030 point 8).
- Le registre officiel n'est jamais avalé : `Application::erreur_registre_fiscal` le garde, le binaire refuse de démarrer s'il est invalide ; `remplacer_registre_fiscal` n'existe que pour les tests.
- **Rétention des pièces** : celle du paquet du pays du dossier à la date du dépôt (date civile dans le fuseau du dossier ; plancher OHADA de dix ans à défaut de version) ; `SIGMA_PIECES_RETENTION_ANS` ne fait que la **relever**. Le pays d'un dossier qui a des pièces ne change plus (409 `dossier_pieces_presentes`, déclencheur `0209` en seconde barrière).

### Versions de paramètres fiscaux propres à un dossier (ADR 0030, PR 4)

Code : `src/serveur/routes/parametres_fiscaux.rs` (routes et cas d'usage), `src/base/parametres_fiscaux.rs` (table `parametres_fiscaux_dossier`, ajout seul, migrations `0208` et `0210`), `src/parametres_fiscaux.rs` (relecture contrôlée d'une ligne), `crates/fiscal` (`ParametresFiscaux::deriver`, `vers_texte`). Cedar : `ConsulterParametresFiscaux` (tout rôle qui voit le dossier), `CreerVersionParametresFiscaux` (administrateur du cabinet, session fraîche : invariant, recontrôlé par le cas d'usage).

- `GET …/dossiers/{dossier}/parametres-fiscaux` : paquet du pays et versions propres (`identifiant`, `portee`, `date_effet`, `date_fin`, `motif`, `cree_par`, `cree_le`, `empreinte`).
- `GET …/parametres-fiscaux/applicable[?date=AAAA-MM-JJ]` : version applicable (sans date : le jour du dossier), ses taux, régimes (taux admis, exigibilités, déduction), motifs valides ce jour-là, rétention ; `version: null` si aucune.
- `POST …/parametres-fiscaux` `{date_effet, date_fin?, motif, taux?: {role: "19"}, regimes_retires?: ["MARGE"]}` : **nouvelle version**, jamais une modification ; 201. Aucune route de modification ni de suppression. La version dérive de celle qui s'applique à `date_effet` (paquet ou version précédente du dossier) ; son contenu complet est stocké et relu par le validateur commun.
- **Règles** : seuls les taux des rôles du socle (`normal`, `reduit`), décimal canonique dans ]0 ; 100] (un taux nul n'est pas représentable : une exonération est un régime), et le retrait de régimes du socle offerts par la base (jamais un régime exonéré ni à motifs) ; au plus 50 versions ; `date_effet` postérieure à la dernière version du dossier, hors période clôturée et exercice clos ; motif de 1 à 400 octets ; refus d'un régime utilisé par une écriture validée (409 `parametres_regime_utilise`) ; pays sans paquet (422) ; pays figé dès qu'une version propre existe (409 `dossier_parametres_fiscaux_propres`).
- **Codes stables** : 422 `parametres_date_effet_lointaine`, `parametres_aucun_changement`, `parametres_taux_invalide`, `parametres_role_inconnu`, `parametres_regime_inconnu`, `parametres_regime_non_retirable`, `parametres_motif_invalide`, `parametres_periode_invalide`, `parametres_aucune_base`, `parametres_pays_sans_paquet` ; 409 `parametres_date_effet_cloturee`, `parametres_date_effet_anterieure`, `parametres_regime_utilise`, `parametres_trop_de_versions`.
- **Ré-authentification** : une session non fraîche reçoit **403 `interdit`**, comme `ValiderParLot`, les clôtures et la modification du pays ; l'interface lit la fraîcheur par `GET /api/session` (`fraiche`), se ré-authentifie (`POST /api/session/reauthentification`) puis rejoue. Cedar (invariant) et le cas d'usage la contrôlent tous deux.
- **Verrous et bornes** : exercice et période de `date_effet` en `FOR SHARE` avant lecture du statut, puis tête de chaîne, puis ligne du dossier ; `date_effet` au plus un an (366 jours) après le jour du dossier (422 `parametres_date_effet_lointaine`) ; retrait d'un régime refusé seulement s'il est utilisé par une écriture validée datée dans la période d'application ; motif sans contrôle (C0, C1) ni caractère bidirectionnel (l'interface l'échappe à l'affichage).
- **Avertissement** : la création renvoie `avertissements: [{code: "ecritures_deja_validees", nombre}]` quand des écritures validées sont déjà datées dans la période d'application (elles gardent leur version enregistrée : deux taux dans une même période).
- **Ligne illisible** : une ligne altérée hors des routes fait échouer (500, fermeture sûre) la lecture du dossier ; le journal technique porte l'erreur `parametres_fiscaux_illisibles`, sans donnée.
- **Audit chaîné** (action `CreerVersionParametresFiscaux`) : identifiant, version de base, dates, rôles et codes modifiés, empreinte ; **jamais le motif** (texte libre).
- **Sélection de bout en bout** : la saisie, la validation (unitaire, lot, avec relecture des versions sous la tête de chaîne : 409 `contexte_dossier_modifie` si une version a été créée entre-temps), la contre-passation et les éditions chargent les versions propres ; l'écriture enregistre `sn-2025.1+d<N>`. L'identifiant `+d<N>` n'est unique que dans un dossier : le contenu se lit par (dossier, identifiant).
