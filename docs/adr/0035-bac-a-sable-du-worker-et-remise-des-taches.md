# 0035 — Bac à sable du worker et remise des tâches : propriétés exigées, un processus par tâche, ClamAV confiné, dérivés, refus de démarrer sans confinement

- **Statut :** proposée
- **Date :** 2026-12-08

## Contexte
Le lot L4 (`docs/lots/L4.md`) fait lire par le serveur des fichiers **hostiles** (PDF, images ; pièces déposées par le cabinet, par le portail ou par courriel). L'ADR 0015 a livré le stockage WORM **sans aucune analyse ni rendu** (« antivirus, rasterisation et bac à sable : L4 »). Les Fondations §3.3 et §3.8 exigent : type réel, limites, antivirus, rasterisation **dans un bac à sable sans réseau ni base**. Menaces : F4.1 à F4.5, F10.2, question Q1 (remise des tâches), et les nouvelles F4.6 à F4.8, F3.9 (modèle v0.7). Cet ADR est **sans effet sur le code** : il fixe les propriétés exigées avant la PR 3a ; **aucun appel à un modèle n'existe tant qu'il n'est pas appliqué** (principe P1 du plan).

**Ce que font les moteurs de référence (lecture du 2026-12-08).** Aucun ne confine la lecture d'un fichier :
- Tryton lit le PDF **dans le processus du serveur** (`pypdf`, `modules/document_incoming/document.py:8`, `:325-352`).
- Odoo lit les fichiers joints d'un PDF **dans le processus** et **avale** les erreurs (`addons/account/models/account_document_import_mixin.py:108-123` : tout échec rend une liste vide, sans conséquence visible).
- Dolibarr lance l'antivirus par une **ligne de commande exécutée par un shell**, protégée par `escapeshellarg` et un filtrage de caractères mais **non confinée** (`htdocs/core/class/antivir.class.php:133-165`) ; il **borne** pourtant la récursion (5), le nombre de fichiers (1 000), le ratio de compression (200) et la taille (10 Mio) (`:137-141`), **injectées dans la ligne seulement si** le réglage `MAIN_ANTIVIRUS_PARAM` contient les marqueurs `%maxreclevel`, etc. (`:144-151`) : ces notions de bornes sont reprises, pas la méthode.
- Aucun moteur ne confine ni ne borne en temps, mémoire ou sortie : **choix Sigma**, fondé sur les Fondations §3.3 et §3.8 et le modèle de menaces.

## Décision

### 1. Propriétés exigées du bac à sable (indépendantes de la technologie)
Un traitement de fichier hostile ne s'exécute **que** dans un processus qui réunit **toutes** ces propriétés ; il n'existe aucun mode dégradé :
1. **Un processus par tâche**, jamais réutilisé : aucune trace du fichier précédent (F4.3, F4.6) ; environnement détruit à la fin, y compris sur échec.
2. **Aucun réseau** : espace de noms réseau vide, appels système de réseau refusés par seccomp.
3. **Aucun accès à la base, au stockage objet ni à un secret** : l'environnement est vide ; aucun descripteur hérité hors des deux tubes ; ni identifiant de cabinet, de dossier ni de tâche significatif (un numéro de corrélation opaque, sans lien avec les identifiants du dépôt).
4. **Système de fichiers** : racine en lecture seule contenant le seul binaire et ses bibliothèques ; **un tampon éphémère** (mémoire) de taille bornée ; rien d'autre.
5. **Utilisateur sans privilège** : espace de noms utilisateur ou identifiant dédié, `no_new_privs`, aucune capacité.
6. **seccomp** : liste blanche d'appels système, échec fatal sur le reste.
7. **Plafonds** (mémoire, processeur, durée réelle, nombre de processus et de descripteurs, taille de sortie) appliqués par le noyau (cgroups ou équivalent) ; dépassement : processus tué, tâche en **traitement manuel** (ADR 0039) avec un code stable.
8. **Entrée** : les octets du fichier par un **tube** ; **sortie** : un **unique message borné** par un autre tube. L'erreur standard est bornée, jamais interprétée ni journalisée avec son contenu (F2.11).
9. **Le traitement du document est une propriété, pas seulement un corpus de test** : le bac à sable **rasterise seulement**. Il **n'exécute aucun JavaScript, aucune action de lancement ou d'ouverture, aucun formulaire** et **n'extrait ni n'ouvre aucun fichier joint** du PDF ; il **ne résout aucune ressource externe** (URL, fichier local, police ou image distante, flux externe) ; un document **chiffré**, protégé par mot de passe ou dont la structure dépasse les bornes est **refusé** (code stable) ; les images intégrées sont décodées **sous les bornes** de dimension et de mémoire du point 7 ; un polyglotte est traité selon son type **réel** (signature). Ces propriétés sont **vérifiées** par des tests de comportement (le corpus hostile de la PR 3b les exerce, il ne les définit pas) et le choix du rastériseur (point 2 de « Conséquences ») est refusé s'il ne peut pas les garantir.

### 2. Technologie : critères, décision reportée à la PR 3b
**nsjail** (recommandé : utilisateur non privilégié, espaces de noms, seccomp, cgroups, binaire unique) et **gVisor** (admis en production, noyau mis en bac à sable) sont les candidats ; un confinement fondé sur Landlock et seccomp sans binaire supplémentaire est à comparer. **Critères** : couvre les huit propriétés ; fonctionne **sans privilège** sur les exécuteurs d'intégration continue (les espaces de noms utilisateur y sont souvent restreints) et sur l'hébergeur visé ; surcoût mesuré ; maintenance et licence compatibles AGPL-3.0 (règle absolue 11). **La technologie est retenue par un amendement de cet ADR publié dans la PR 3b, après l'essai en CI** (précédent : les amendements des ADR 0031 et 0034). L'essai de confinement en CI exige l'autorisation du mainteneur de modifier un workflow, **dans l'issue de la PR concernée** (B5) ; à défaut, la preuve est exécutée en local et jointe à la PR.

### 3. Refus de démarrer sans confinement (C13)
Le **pipeline** de L4 est **optionnel** : au démarrage, le superviseur de `api` exécute un **auto-test** (un processus confiné qui tente de se connecter au réseau, d'ouvrir un fichier hors du tampon, de dépasser sa mémoire, de lire l'environnement) ; si la technologie n'est pas disponible **ou** si un essai réussit, **le pipeline ne démarre pas** : aucune tâche d'analyse n'est réclamée, les pièces restent en traitement manuel, l'état est visible à l'administrateur. L'instance elle-même démarre (le dépôt de pièces de L2 est inchangé ; Fondations §5.2 : un binaire et une base suffisent pour installer). Le même refus s'applique si le compartiment objet n'est pas en WORM (ADR 0015) ou si ClamAV est absent.

### 4. Protocole du message de sortie (C12) et remise des tâches (Q1)
- **Remise** : une tâche d'analyse est une ligne de la file (ADR 0022 : nouvelle nature de `tache`, identifiants seuls). Le **superviseur**, dans `api`, la réclame, lit l'objet dans le stockage, **crée les deux tubes du processus confiné**, lance le bac à sable, lit le message, valide et écrit le résultat. Le bac à sable n'a **aucun** moyen de joindre un autre composant : le **canal** créé par le superviseur pour cette tâche est son **authentification** (`crates/worker-documents/CLAUDE.md` et la menace F4.5 parlent de « messages signés via la file » : une signature n'authentifie pas un processus potentiellement compromis, qui peut signer n'importe quoi). Ce qui protège est la **validation** du message : version de protocole connue, schéma strict (champ inconnu refusé), taille maximale **avant** décodage, profondeur bornée, nombre de pages et dimensions dans les limites, codes d'erreur d'une liste fermée. **Fuzzing** du décodeur (PR 3a). Le libellé de `crates/worker-documents/CLAUDE.md` est ajusté par la PR 3a ; les Fondations §3.3 (« messages signés via la file ») **ne sont pas modifiées** : écart signalé au mainteneur.
- **Contenu du message** : version du protocole ; type réel détecté (signature, jamais l'extension ni le type annoncé) ; nombre de pages ; dimensions ; **indicateurs de qualité d'image mesurés par le code** (résolution, netteté, contraste, rognage ; seuils paramétrables, ADR 0039) ; pages rasterisées (PNG ou JPEG), **métadonnées retirées** ; ou une erreur typée.
- **Le superviseur ne décode pas les pixels.** Il revérifie, par un lecteur d'en-tête minimal et borné, la signature, les dimensions, le nombre et la taille de chaque image ; le contenu des pixels n'est jamais interprété par `api`. Les images sont servies avec `nosniff`, un type fixe et la CSP `sandbox` de l'ADR 0015 ; le navigateur reste un décodeur : **résidu accepté et dit** (R27, modèle de menaces v0.7).

### 5. Antivirus : ClamAV dans un confinement distinct
- ClamAV **analyse lui aussi un fichier hostile** (F4.7) : le démon tourne dans **son propre confinement** (utilisateur sans privilège, système de fichiers en lecture seule hors base de signatures, **aucun accès sortant**), le fichier lui est transmis **par flux** (jamais un chemin partagé). Les signatures sont mises à jour par un **composant séparé, le seul à sortir sur Internet** (liste blanche des domaines des signatures).
- Verdicts : `sain`, `infecte`, `indeterminé` (erreur, délai, bornes dépassées). **`infecte` et `indeterminé` sont traités de même** : jamais envoyé au modèle ni servi. Bornes de récursion, de nombre de fichiers, de ratio et de taille : **paramètres d'instance** ; valeurs de départ : celles de Dolibarr (`antivir.class.php:137-141`) citées ci-dessus, ajustées à la mesure en PR 4. Alerte à l'administrateur si les signatures ont plus de *n* jours (réglage d'instance).
- **Ordre** : le bac à sable d'abord (type réel, bornes ; un fichier hors bornes n'est pas envoyé à ClamAV), puis ClamAV sur les octets de la pièce. **Les pages rasterisées ne sont stockées qu'après un verdict `sain`.**
- **Quarantaine** : la pièce, déjà sous WORM, **n'est pas supprimée** (le verrou l'interdit, ADR 0015) ; elle est marquée par une transition d'état en **ajout seul** (`traitement_piece`, ADR 0039), alerte à l'administrateur (mécanisme de l'ADR 0025), aucun téléchargement ; **seul un humain** peut l'écarter (action d'**écarter** de l'ADR 0015, motif, journalisée).

### 6. Dérivés (images rasterisées)
Les pages rasterisées ne sont **pas des pièces** : stockées sous `<cabinet>/<dossier>/derive/<UUID v4>` dans un **compartiment sans verrou** (régénérables par le bac à sable), accessibles **par l'API seule** (clés non devinables, F3.9), **purgées** après un délai (réglage d'instance, valeur posée à la mesure). Elles servent au modèle et à la visionneuse de la file de validation ; le **PDF d'origine n'est jamais affiché** dans le navigateur (ADR 0015). Le pays du dossier ne change rien : la rétention des **pièces** vient du paquet du pays (ADR 0030 point 5), pas des dérivés.

### 7. Bornes
Taille, nombre de pages, dimensions, délai, mémoire, taille de sortie : **réglages d'instance**, lus par `api` et **passés** au bac à sable (jamais codés dans `worker-documents`). Les valeurs de départ sont **posées à la mesure par la PR 3b** ; aucun chiffre n'est fixé ici. Aucune valeur n'est propre à un pays.

## Conséquences
- Les PR 3a (protocole, type réel, limites, fuzzing), 3b (rasterisation, corpus hostile, essai de confinement, amendement de cet ADR) et 4 (superviseur, ClamAV, verdicts, quarantaine, dérivés) suivent cet ordre ; **aucune** n'appelle de modèle.
- Un rastériseur de PDF est une **dépendance** à justifier en PR 3b (bibliothèque ou outil externe ; licences à vérifier : certains outils sont sous GPL ou AGPL, règle absolue 11 ; critère : exécuté **uniquement** dans le bac à sable).
- Preuves : tests « aucun réseau, aucune base, aucun accès S3 depuis le bac à sable », un fichier par exécution, dépassement de temps, de mémoire et de sortie, refus de démarrer sans bac à sable, corpus hostile synthétique (bombe de décompression, 10 000 pages, image géante, PDF à actions, JavaScript et fichiers joints, polyglottes, type annoncé différent du type réel), fichier de test EICAR **reconstitué à l'exécution** (jamais écrit tel quel dans le dépôt).
- Coût : un processus par fichier déposé ; mesuré en PR 19.
- Aucun workflow n'est modifié par cet ADR.

## Alternatives écartées
- **Rendu dans le processus `api`** (Tryton, Odoo) : un PDF piégé exécuterait du code avec les droits du serveur (F4.1).
- **Messages signés par le bac à sable** : n'authentifient pas un processus compromis (C12).
- **Un bac à sable partagé et réutilisé** : une trace d'un fichier à l'autre (F4.3).
- **Mode dégradé sans confinement** quand la technologie manque : la sécurité deviendrait optionnelle ; le repli est le **traitement manuel**.
- **Antivirus par ligne de commande dans un shell** (Dolibarr) : injection de commande et absence de confinement.
- **Rastériser dans le navigateur** : exposerait le poste du comptable (ADR 0015).
