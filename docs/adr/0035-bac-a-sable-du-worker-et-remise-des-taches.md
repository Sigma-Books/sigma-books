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
**nsjail** (recommandé : utilisateur non privilégié, espaces de noms, seccomp, cgroups, binaire unique) et **gVisor** (admis en production, noyau mis en bac à sable) sont les candidats ; un confinement fondé sur Landlock et seccomp sans binaire supplémentaire est à comparer. **Critères** : couvre les huit propriétés ; fonctionne **sans privilège** sur les exécuteurs d'intégration continue (les espaces de noms utilisateur y sont souvent restreints) et sur l'hébergeur visé ; surcoût mesuré ; maintenance et licence compatibles AGPL-3.0 (règle absolue 11). **La technologie est retenue par un amendement de cet ADR publié dans la PR 3b, après l'essai en CI** (fait : voir « Amendement du 2026-12-11 » ci-dessous) (précédent : les amendements des ADR 0031 et 0034). L'essai de confinement en CI exige l'autorisation du mainteneur de modifier un workflow, **dans l'issue de la PR concernée** (B5) ; à défaut, la preuve est exécutée en local et jointe à la PR.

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
- Aucun workflow n'est modifié par cet ADR (l'amendement ci-dessous accompagne la PR 3b, qui en ajoute un, avec l'autorisation du mainteneur du 2026-12-11).

## Alternatives écartées
- **Rendu dans le processus `api`** (Tryton, Odoo) : un PDF piégé exécuterait du code avec les droits du serveur (F4.1).
- **Messages signés par le bac à sable** : n'authentifient pas un processus compromis (C12).
- **Un bac à sable partagé et réutilisé** : une trace d'un fichier à l'autre (F4.3).
- **Mode dégradé sans confinement** quand la technologie manque : la sécurité deviendrait optionnelle ; le repli est le **traitement manuel**.
- **Antivirus par ligne de commande dans un shell** (Dolibarr) : injection de commande et absence de confinement.
- **Rastériser dans le navigateur** : exposerait le poste du comptable (ADR 0015).

## Amendement du 2026-12-11 (PR 3b) : technologie retenue, rastériseur, dépendances

Cet amendement tient la promesse du point 2 : il **retient la technologie** après l'essai en intégration continue, retient le **rastériseur** (« Conséquences », deuxième point) et justifie les **dépendances**. Les points 1, 3, 4 (protocole) et 5 à 7 sont inchangés, sauf ce qui est dit en « Écarts ».

### A. Ce que l'exécuteur GitHub permet réellement (mesures du 2026-12-11)
Exécuteur `ubuntu-24.04` hébergé (Ubuntu 24.04.5, noyau 7.0.0-1020-azure, 4 processeurs, 16 Go), utilisateur `runner` non privilégié, `sudo` sans mot de passe. Mesures faites par le workflow `.github/workflows/bac-a-sable.yml` (job `bac-a-sable-mesure`, lancement manuel : à relancer pour rouvrir ce choix).

| Capacité | Mesure |
|---|---|
| Landlock | actif (LSM `landlock`), **ABI 8** (réseau TCP : ABI 4 ; sockets Unix : ABI 9 seulement) |
| seccomp | disponible sans privilège (`Seccomp: 0` au départ, filtre installable) |
| Espaces de noms utilisateur | `unshare --user` réussit ; **`unshare --user --map-root-user --net` est refusé** (écriture de `uid_map` interdite) : `kernel.apparmor_restrict_unprivileged_userns = 1` par défaut ; levable par `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` |
| cgroups | v2, **non délégué** à l'utilisateur : limites par cgroup seulement avec `sudo` |
| bubblewrap 0.9.0 (paquet Ubuntu) | restriction active : **échec** (`loopback: Failed RTM_NEWADDR: Operation not permitted`) ; restriction levée : réseau coupé (connexion refusée), `/etc` absent, racine en lecture seule |
| nsjail 3.4 (commit `079d70d`) | **absent des paquets Ubuntu 24.04** ; compilé depuis la source en 14 s (protobuf, libnl, bison, flex) ; restriction levée : fonctionne sans privilège ; avec `sudo` : cgroup v2 (mémoire, processus) appliqué |
| gVisor (`runsc`, version 20261207.3) | distribué en archive (somme SHA-512 publiée par le même serveur : contrôle d'intégrité du transfert, non d'authenticité ; essai manuel seulement) ; restriction levée : `runsc --rootless --network=none do` fonctionne |
| Poste du mainteneur (WSL2, noyau 6.18) | Landlock ABI 7, espaces de noms utilisateur autorisés, bubblewrap présent |

### B. Options comparées et décision
| | A. nsjail ou bubblewrap (espaces de noms) | B. **Confinement natif** : Landlock + seccomp + `setrlimit` appliqués par le worker | C. gVisor |
|---|---|---|---|
| Privilège sur l'exécuteur | **espaces de noms utilisateur : bloqués par défaut** ; il faut `sudo sysctl` (réglage de l'exécuteur) ; cgroups : `sudo` | **aucun** | espaces de noms utilisateur (même blocage) ou `sudo` |
| Composant externe | binaire à installer (bubblewrap : paquet ; nsjail : à compiler, étiquette à épingler) | **aucun** (crates Rust) | archive à télécharger, noyau tiers |
| Propriétés 1 à 8 | toutes (réseau vide, racine en lecture seule, utilisateur, cgroups) | toutes **par équivalent fonctionnel** (tableau C) | toutes, noyau en bac à sable |
| Limite réelle | dépend de l'hébergeur (espaces de noms, cgroups) ; sur l'exécuteur, d'un réglage système | pas d'espace de noms ni de cgroup ; même utilisateur que le superviseur ; surface du noyau (liste blanche de 13 appels) | surcoût de performance ; dépendance à l'hébergeur |
| Licence, entretien | nsjail Apache-2.0 (Google), bubblewrap LGPL-2.0-ou-plus | crates MIT ou Apache-2.0 ; entretien : tableau D | Apache-2.0 |

**Décision.** Le **confinement natif (B) est retenu et obligatoire** : c'est la seule option qui s'applique **sans privilège, sans binaire externe et sans réglage de l'exécuteur**, donc la seule dont l'essai en CI est une preuve et qui reste vraie sur n'importe quel hébergement Linux. Il est appliqué **par le worker lui-même, avant de traiter un octet du fichier** (le tampon de lecture de l'en-tête a pu en lire quelques kilo-octets : inoffensif, ils sont déjà dans le processus ; entre l'en-tête de la requête, écrit par le superviseur, et le fichier) ; un échec arrête le processus (code 78) sans avoir lu le fichier : **aucun mode dégradé** (point 3). Les couches (A) et (C), les utilisateurs dédiés et les cgroups sont **admis en plus**, jamais à la place, lorsque l'hébergeur le permet ; leur choix relève de L9 (hébergement). Une couche d'espaces de noms **est essayée en CI** (le même worker lancé dans bubblewrap ; job `bac-a-sable-espaces-de-noms`), ce qui prouve que les deux se superposent.

### C. Propriétés du point 1 et preuves
| Propriété | Réalisation native | Preuve (`crates/worker-documents/tests/`) |
|---|---|---|
| 1. Un processus par tâche | le binaire traite une requête et sort ; aucun état partagé | `processus.rs` |
| 2. Aucun réseau | seccomp : **aucun** appel `socket`, `connect`… (13 appels autorisés, voir D) ; Landlock : TCP refusé (ABI 4) | `confinement.rs::aucun_reseau` : un serveur d'écoute du test ne reçoit **aucune** connexion, avec toutes les couches, seccomp seul, Landlock seul ; témoin : sans couche la connexion arrive |
| 3. Ni base, ni stockage objet, ni secret | pas de socket TCP ni Unix, pas de fichier, environnement vide posé par le superviseur, `RLIMIT_NOFILE` = 3, aucune ouverture possible, `mmap` **anonyme seulement** (un descripteur hérité ne peut pas être projeté) ; le superviseur ne passe de toute façon que deux tubes (PR 4) | `confinement.rs::aucun_acces_a_la_base_ni_au_stockage` (prise Unix d'écoute : aucune connexion), `aucune_lecture_de_fichier_ni_de_l_environnement` (l'environnement est protégé par le non-vidage, pas par Landlock) |
| 4. Système de fichiers | Landlock : **ensemble de règles vide** (aucun chemin) ; seccomp : pas d'`open` ; plus strict que « racine en lecture seule » : il n'y a **rien** à lire ni à écrire ; tampon éphémère = la mémoire | `confinement.rs::aucune_ecriture_hors_du_canal` (aucun fichier créé), `aucune_lecture_…` |
| 5. Sans privilège | `no_new_privs`, processus **non vidable** (ni vidage mémoire du fichier, ni lecture de sa mémoire par un autre processus du même utilisateur), aucune capacité | `confinement.rs::privileges_et_vidage_memoire_retires` |
| 6. seccomp | liste blanche, `KILL_PROCESS` sur le reste ; pas de `fork`, `clone`, `execve`, `ptrace`, `kill`, de projection mémoire exécutable | `confinement.rs::ni_processus_ni_fil_ni_signal` ; les preuves réseau, fichier, base et mémoire sont refaites avec **chaque couche seule** (processus, fil et signal : seccomp ; les plafonds `NPROC`, `NOFILE`, `FSIZE` et la portée des signaux de Landlock ne sont pas éprouvés séparément) |
| 7. Plafonds | `RLIMIT_AS` (mémoire), `RLIMIT_CPU` (temps processeur, `SIGXCPU` puis `SIGKILL`), `NPROC`, `NOFILE`, `FSIZE`, `CORE`, `MEMLOCK`, `MSGQUEUE` ; durée réelle et taille de sortie : superviseur (PR 4) | `confinement.rs::plafond_de_memoire`, `plafond_de_temps_processeur` ; bombes : `corpus_hostile.rs` |
| 8. Tubes et message unique | protocole de la PR 3a (inchangé, version 2) | `tube.rs`, `processus.rs` |
| 9. Traitement du document | **désarmement et reconstruction** : tout fichier est décodé en pixels puis ré-encodé en PNG minimal (en-tête, données, fin) ; ni script, ni action, ni fichier joint, ni ressource externe n'existent dans la sortie ni ne sont exécutés ; document protégé par un mot de passe refusé (voir section I pour le mot de passe utilisateur vide) | `corpus_hostile.rs` (métadonnées, scripts, joints, chiffré, polyglottes) |

### D. Liste blanche d'appels système (x86_64 ; `src/confinement.rs`)
`read` (descripteur 0 seulement), `write` (descripteur 1 seulement ; le worker n'écrit jamais sur l'erreur standard), `mmap` (**anonyme**, jamais exécutable) et `mprotect` (**jamais exécutable**), `brk`, `munmap`, `mremap`, `madvise`, `getrandom`, `rt_sigprocmask`, `rt_sigreturn`, `exit`, `exit_group`. Liste **établie par traçage** d'un rendu réel (`ptrace`, chaque appel refusé journalisé) puis réduite. Un appel hors liste tue le processus (`SIGSYS`) ; **l'épuisement de la mémoire se termine donc par un signal** (le corpus hostile n'admet que ce signal ou une erreur typée : `corpus_hostile.rs::borne` ; que le plafond de `RLIMIT_AS` s'applique est prouvé par la sonde, `plafond_de_memoire`), non par un code d'erreur : le superviseur le range en « mémoire ou sortie dépassée » (PR 4). Chaque essai de `SIGSYS` vérifie que le signal tombe **après** la pose du confinement. Le filtre est écrit pour `x86_64`, `aarch64` et `riscv64` ; **seul `x86_64` est essayé** (CI et poste du mainteneur).

### E. Limites connues, dites plutôt que cachées
- **Pas d'espace de noms ni de cgroup** dans la couche obligatoire : le processus voit les numéros des autres processus (sans pouvoir les lire : non vidable, `/proc` fermé par Landlock ; ni les signaler : `kill` interdit, portée des signaux Landlock ABI 6) ; les plafonds de mémoire sont ceux de `RLIMIT_AS` (mémoire **virtuelle**, plus stricte que la mémoire résidente). Recommandation de déploiement : utilisateur dédié, et si possible bubblewrap, nsjail ou gVisor en plus.
- **Même utilisateur que le superviseur** : le superviseur doit lancer le worker avec **un environnement vide** et **deux tubes seulement** ; un utilisateur dédié le renforce (L9).
- **Surface du noyau** : un défaut du noyau atteignable par les 13 appels autorisés reste possible ; c'est la raison d'être de la couche (A) ou (C) en production.
- **Landlock réseau** exige un noyau 6.7 ; en dessous, seccomp seul coupe le réseau (essayé seul). **Sockets Unix** : Landlock seulement à partir de l'ABI 9 ; seccomp les coupe (essayé). **Landlock pour le système de fichiers (noyau 5.13) est exigé** : sans lui, le worker refuse de s'exécuter.
- **Hors Linux**, le worker refuse de s'exécuter.
- **Auto-test du superviseur (point 3)** : la PR 4 réutilise `confinement::appliquer` et la sonde d'essai (fonctionnalité `sonde`, jamais livrée) ; le conditionnement de l'auto-test est décidé en PR 4.

### F. Rastériseur : `hayro` (Rust sûr)
| | `hayro` 0.10 (**retenu**) | PDFium (`pdfium-render`) | MuPDF (`mupdf`) | Poppler (`pdftoppm`) |
|---|---|---|---|---|
| Langage | Rust ; `forbid(unsafe_code)` dans `hayro`, `hayro-interpret` et `hayro-font` ; `hayro-syntax` contient un `unsafe` (changement de durée de vie, `src/page.rs:506`, version 0.10.0), les dépendances SIMD aussi | C++, bibliothèque à fournir | C, liée à la construction | C++, **outil externe** |
| Licence | Apache-2.0 ou MIT | BSD-3 et Apache-2.0 | **AGPL-3.0** (compatible, mais lie le projet à l'éditeur) | GPL : processus à lancer, interdit au worker |
| JavaScript, lancement, pièces jointes, formulaires | **non implémentés** (donc non exécutables) | à désactiver un par un | à désactiver | à désactiver |
| Limites | version 0.x ; fidélité incomplète (transparence isolée et « knockout » non gérées) ; polices CJK de repli non embarquées ; épuisement de mémoire = arrêt du processus | binaire à fournir et à signer, mises à jour de sécurité fréquentes | idem, plus de code C à confiner | création de processus incompatible avec la liste blanche |

Le plan (« Fondations §3.8 : les bibliothèques de rendu PDF sont écrites en C/C++ : c'est précisément le code à confiner ») est **mieux servi** : le code qui lit le fichier est du Rust sûr, **et** il est confiné. Risque assumé : la fidélité du rendu ; les évaluations (PR 15) la mesurent, et l'ADR se rouvre si un seuil du §22.2 n'est pas atteint à cause du rendu.

### G. Dépendances ajoutées (besoin, alternatives, licence, entretien) ; `cargo deny check` passe, `deny.toml` inchangé
| Crate (version) | Besoin | Alternatives | Licence | Entretien (crates.io, 2026-12-11) |
|---|---|---|---|---|
| `hayro` 0.10.0 et sa famille (`hayro-syntax`, `-interpret`, `vello_cpu`, `kurbo`, `skrifa`…) | rasteriser les PDF | tableau F | Apache-2.0 ou MIT | publiée le 2026-12-07, 8 M de téléchargements |
| `png` 0.18.1 | décoder et ré-encoder les PNG | `image` (plus lourde) | MIT ou Apache-2.0 | 367 M de téléchargements, projet `image-rs` |
| `zune-jpeg` 0.5.15 | décoder les JPEG (déjà tirée par `hayro`) | `jpeg-decoder` (remplacée par `zune-jpeg` dans `image-rs`) | MIT, Apache-2.0 ou Zlib | 197 M de téléchargements |
| `landlock` 0.4.8 | Landlock (projet officiel `landlock-lsm`) | appels système bruts (`unsafe`, interdit) | MIT ou Apache-2.0 | publiée le 2026-11-20 |
| `seccompiler` 0.5.0 | construire et installer le filtre seccomp (`rust-vmm`, utilisé par Firecracker) | `libseccomp` (C), BPF à la main | Apache-2.0 ou BSD-3-Clause | 38 M de téléchargements |
| `rustix` 1.1.6 | `setrlimit`, `no_new_privs`, non-vidage, en code sûr (déjà dans l'arbre) | `nix`, `libc` (`unsafe`) | Apache-2.0 avec exception LLVM, Apache-2.0 ou MIT | 1,5 G de téléchargements |
| `libc` 0.2.191 | **constantes seules** des numéros d'appels système (aucune fonction : `tests/isolement.rs` l'interdit) | table maison | MIT ou Apache-2.0 | 2,2 G de téléchargements |

**Données de tiers embarquées** (hors du champ de `cargo deny`, qui ne contrôle que les licences des crates) : polices Foxit/PDFium (BSD-3-Clause, `hayro-font`), tables CMap d'Adobe (BSD-3-Clause, `hayro-cmap`), profils ICC (CC0-1.0, `hayro-interpret`). Les avis BSD doivent être reproduits en distribution binaire : registre `docs/provenance/hayro.md`, texte dans `crates/worker-documents/AVIS-TIERS.md` (à joindre à toute image ou archive, L9).

Le test `tests/isolement.rs` garde la **liste fermée** des dépendances directes ; il exclut `src/bin/` (la sonde, derrière la fonctionnalité `sonde`).

### H. Moteurs de référence (ordre suprême) et « choix Sigma »
Relus le 2026-12-11. **Taille** : Odoo plafonne l'envoi par un paramètre (`web.max_file_upload_size`, 128 Mio par défaut ; `odoo/odoo/addons/base/models/ir_http.py:306-309`) et Tryton par un réglage (`request.max_size`, `document_incoming.max_size` ; `modules/document_incoming/routes.py:27-30`) : **repris** (réglage d'instance, `Limites::taille_fichier`). **Antivirus** : Dolibarr borne récursion, nombre de fichiers, ratio et taille (`htdocs/core/class/antivir.class.php:137-141`) : repris au point 5 (PR 4). **Pages, dimensions, temps, mémoire, sortie, confinement, désarmement des fichiers** : aucun des quatre moteurs n'en a, ils lisent le fichier dans le processus : **choix Sigma**.

### I. Écarts et points signalés au mainteneur
- **Protocole version 2** : la requête porte `resolution_dpi` (réglage d'instance, jamais codé dans le worker). Le code d'erreur 7 (provisoire) est retiré ; `SortieTropGrande` (12) devient émissible par le worker (ses pages encodées ne tiennent pas dans la borne `taille_sortie`).
- **Une image source (PNG, JPEG) est ré-encodée en PNG** : plus sûr (le superviseur et le navigateur ne voient que du PNG fabriqué par Sigma), mais une photo de plusieurs mégapixels donne un PNG volumineux (réglage `taille_sortie` ; sinon pièce en traitement manuel). L'orientation EXIF est perdue avec les métadonnées : à traiter avec les **indicateurs de qualité d'image** (ADR 0035 point 4), **reportés** à la PR qui en a besoin (protocole version 3, seuils de l'ADR 0039), non faits en PR 3b.
- **Un PDF protégé par un mot de passe est refusé ; un PDF chiffré dont le mot de passe utilisateur est vide est rasterisé** : constat d'essai, non voulu au départ. La bibliothèque retombe sur le mot de passe vide quand le mot de passe fourni échoue (`hayro-syntax` 0.10.0, `src/crypto/mod.rs:66-71`) ; aucune API publique n'indique qu'un document est chiffré. Le point 1.9 dit « chiffré » : la lettre n'est pas tenue pour ce cas. Aucune barrière n'est franchie (tout lecteur l'ouvre) et la sortie reste un PNG reconstruit, mais la décision est à prendre : l'accepter (état actuel, `tests/corpus_hostile.rs::pdf_chiffre_sans_mot_de_passe_utilisateur_est_rasterise`) ou refuser tout `/Encrypt` par analyse du fichier avant ouverture.
- **Validation côté superviseur renforcée** : le décodeur du message n'accepte que du PNG, de structure `IHDR`, `IDAT`+, `IEND` et rien après (un bloc auxiliaire ou une queue trahit un worker compromis).
- **Fondations §3.3** cite « gVisor/nsjail, seccomp » : la technologie retenue est seccomp et Landlock sans gVisor ni nsjail obligatoires. Fondations **non modifiées** ; écart signalé.
- **Échec fermé éprouvé** : `tests/processus.rs::executer_ne_lit_pas_le_fichier_quand_le_confinement_echoue` (le lecteur n'avance pas au-delà de l'en-tête) et `tests/confinement.rs::le_worker_sort_avec_78_quand_le_confinement_echoue` (le vrai binaire, Landlock rendu indisponible par un filtre seccomp hérité, sort avec le code 78 sans rien écrire).
- **Contrôle requis (décision du mainteneur)** : `rust-test` rejoue ces essais sans `SIGMA_BAC_A_SABLE_EXIGE` : sur une machine sans confinement ils sont ignorés. Seul `.github/workflows/bac-a-sable.yml` les rend obligatoires ; il devrait devenir un **contrôle requis** (ruleset, hors du champ de cette PR). Il n'a pas de filtre `paths:` : le job `bac-a-sable-detecter` tourne toujours, les jobs lourds sont ignorés (état « skipped », qui satisfait un contrôle requis) quand aucun chemin concerné n'a changé.

### J. Amendement de la PR 4a (superviseur dans `api`, 2026-12-11)
- **Auto-test au démarrage** (point 3 : « la PR 4 décide comment ») : le superviseur lance le **vrai** worker sur un PNG de contrôle 1 × 1 fabriqué sur place et exige un message valide d'une page. Le worker ne lit un fichier qu'après avoir posé Landlock, les limites et seccomp, et sort avec le code 78 sinon : un succès prouve que le confinement est en place **sur cette machine**. Les propriétés (aucun réseau, aucune base, aucune socket Unix, aucun fichier) sont prouvées par les essais de CI (`crates/api/tests/superviseur_bac.rs`, sonde d'essai lancée par la même commande que le superviseur), pas rejouées à chaque démarrage. Sans antivirus configuré ou avec un antivirus qui ne répond pas, le pipeline ne démarre pas non plus ; l'instance démarre, aucune analyse n'est planifiée (`Pieces::activer_analyse` n'est appelé qu'après les contrôles).
- **Lancement** : environnement vide, aucun argument, répertoire `/`, erreur standard fermée, deux tubes, processus tué à la sortie de la tâche. Le code d'erreur d'un worker qui sort 78 est un **bac à sable indisponible** (la tâche est rejouée, délai doublé, puis la pièce passe en traitement manuel), jamais un refus du fichier. Les descripteurs hérités ne sont pas fermés explicitement (`forbid(unsafe_code)`) : ils sont `CLOEXEC` en Rust, et le worker pose `RLIMIT_NOFILE` ; un faux worker d'essai vérifie qu'aucun descripteur autre que les tubes et `/dev/null` n'est hérité.
- **Issues du bac à sable** : un signal `SIGXCPU` est un `delai_depasse`, tout autre signal une `memoire_depassee` (point 2), une sortie qui atteint la borne est une `sortie_trop_grande` (le processus est tué sans être attendu), un message invalide une `sortie_invalide`.
- **Codes de repli manuel ajoutés** à la liste de l'ADR 0039 point 3 : `stockage` (objet illisible après les tentatives permises) et `empreinte` (l'objet relu ne correspond pas à l'empreinte de la pièce, F3.1).
- **`infecte` et `indetermine` se traitent de même** (point 5) : état `quarantaine`, code `infecte` ou `indetermine`. Une panne de l'antivirus (service injoignable) est rejouée, puis au-delà des tentatives la pièce est en quarantaine `indetermine`. L'antivirus n'est interrogé qu'après un bac à sable qui a **admis** le fichier.
- **Dépendance** : `api` dépend de `worker-documents` avec `default-features = false` (types du protocole et limites seulement) ; la rasterisation, les décodeurs et le confinement sont derrière la fonctionnalité `moteur` et n'entrent pas dans le binaire `api`.
- **Sources** : Dolibarr `htdocs/core/class/antivir.class.php:108-120` (virus et erreur du scanneur arrêtent tous deux le dépôt), `htdocs/core/lib/files.lib.php:1453-1462` ; Tryton `trytond/ir/queue_.py:90-135` (file `FOR UPDATE SKIP LOCKED`) et `modules/document_incoming/document.py:228-257` (traitement en file, fichier conservé). Odoo et Tryton n'ont pas d'antivirus : le confinement, l'auto-test et la cartographie des verdicts sont des **choix Sigma**.
