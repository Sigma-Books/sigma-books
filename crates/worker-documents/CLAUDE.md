# crate `worker-documents` — traitement isolé des documents

**Rôle :** traiter les fichiers déposés (non fiables) : détection du type réel, limites, rasterisation des PDF en images, retrait des métadonnées. Renvoie images et métadonnées. L'antivirus (ClamAV) est piloté par le superviseur de `api`, dans son propre confinement (ADR 0035 point 5), pas par ce crate.

**Fondations :** §3.8. **ADR :** 0035 (bac à sable), 0038 (sorties non fiables). **Plan :** `docs/lots/L4.md` (PR 3a : protocole, type réel, limites ; PR 3b : rasterisation).

## Règles propres
- S'exécute dans un **bac à sable** : aucun réseau, aucun accès à la base, système de fichiers éphémère, seccomp/gVisor/nsjail (technologie retenue par la PR 3b, amendement de l'ADR 0035).
- Communication avec le superviseur **uniquement par deux tubes** (entrée et sortie standard) créés par le superviseur pour la tâche : une requête (bornes + octets du fichier), **un seul message borné** en retour. Le tube est l'authentification ; une signature n'authentifierait pas un processus compromis (ADR 0035 point 4). Ce libellé remplace « messages signés via la file » (Fondations §3.3, non modifiées : écart signalé au mainteneur).
- **Aucune dépendance** à `api`, à une base, à un client réseau, à un exécuteur asynchrone (liste fermée vérifiée par `tests/isolement.rs`) ; ni `std::net`, `std::fs`, `std::env`, ni lancement de processus. Toute nouvelle dépendance (en particulier un rastériseur, PR 3b) est justifiée dans la PR et ajoute son entrée à la liste du test.
- Les bibliothèques de rendu PDF (souvent en C/C++) ne sont appelées **que** dans ce worker.
- **Limites reçues de l'appelant** (`Limites` : taille, pages, dimensions, taille de sortie, délai, mémoire) : réglages d'instance lus par `api`, **jamais codés ici**, aucune propre à un pays. Délai et mémoire sont appliqués par le noyau et le superviseur. Seule exception, un **plafond structurel** de `taille_sortie` (`Limites::TAILLE_SORTIE_MAX`, 256 Mio, choix Sigma) : le superviseur réserve jusqu'à deux fois cette taille pour lire et valider un message.
- **Type réel** : signature à l'offset 0 seulement ; ni l'extension, ni le nom, ni le type annoncé ne comptent. Types admis : PDF, JPEG, PNG.
- **Protocole** : format binaire canonique (un message = une seule représentation), version, numéro de corrélation opaque, codes d'erreur d'une **liste fermée** (`CodeErreur`, valeurs stables). Taille contrôlée **avant** la lecture ; la mémoire suit les octets reçus, jamais la longueur annoncée ; aucune erreur ne porte un octet du fichier (F2.11). Le superviseur revérifie chaque image par son en-tête (`lire_dimensions`) sans décoder un pixel.
- Toute modification du format du message est une nouvelle `VERSION_PROTOCOLE` (la version 1 est provisoire jusqu'à la PR 3b).
- **Fuzzing** des entrées : `fuzz/` (cibles `type_reel`, `reponse`, `requete`) ; le plan prévoit d'étendre le job `rust-fuzz-smoke` (autorisation du mainteneur requise pour modifier un workflow, plan L4 B5).
- Aucun `unsafe` (`#![forbid(unsafe_code)]`), aucun `unwrap`/`expect` hors tests.
