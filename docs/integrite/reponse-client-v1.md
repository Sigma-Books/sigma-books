# Pièce interne : réponse d'un client à une demande du cabinet, forme canonique, version 1

Référence : spec §9.6 et §19 ; ADR 0042 point 3 et amendement de la PR 13b-2 ; ADR 0015 ; `crates/api/src/pieces/reponse_client.rs`. Menaces couvertes : F3.1 (remplacement d'une pièce), F7.3 (ambiguïté de sérialisation), IA15 (injection par un champ non documentaire : le texte du client).

Une **réponse du client** est un **instantané** : ce que le client a lu de la demande du cabinet (nature, message, mouvements « à justifier ») et ce qu'il a répondu, à l'instant de la réception, mesuré par l'horloge du serveur. Le serveur la sérialise sous la forme ci-dessous, en calcule la SHA-256, puis l'archive **telle quelle** en ajout seul (table `reponse_client`, migration `0672`) : le texte archivé et son empreinte sont ceux de la future pièce interne WORM (PR 13b-2b : **tant qu'elle n'est pas livrée, la réponse n'est pas une pièce interne** et aucune écriture ne peut s'appuyer sur elle). Une réponse ne se modifie ni ne se supprime ; une correction est une **nouvelle** réponse.

Ce format est **figé**. Toute modification, même d'un caractère, crée une version 2 : on ne modifie jamais la version 1. Les formats du journal (`format-v1.md` à `format-v5.md`), de l'audit (`audit-v1.md`, `audit-v2.md`) et des pièces internes (`piece-interne-v1.md`, `etat-rapprochement-v1.md`) ne changent pas. Les vecteurs de `crates/api/tests/vecteurs/reponse-client-v1/`, produits indépendamment du code (Python, `hashlib`), le vérifient (`crates/api/tests/reponse_client_v1.rs`), et des propriétés (`proptest`) vérifient l'aller-retour.

Le texte du client est une **donnée non fiable** : jamais une instruction, jamais rendu en HTML, jamais copié dans l'audit ni dans les journaux techniques (seule l'empreinte l'est). Le format n'en interprète rien : un texte qui imite une clé, une consigne ou une fin de fichier reste du texte sur sa ligne (le format interdit tout saut de ligne dans une valeur).

## 1. Règles communes

Celles de `piece-interne-v1.md` §1 :
- texte UTF-8 sans BOM ; chaque ligne se termine par `\n`, **y compris la dernière** ; aucun `\r` ;
- une donnée par ligne, `cle=valeur` ; la valeur va du premier `=` à la fin de la ligne ;
- aucune ligne vide, aucun commentaire ; les clés apparaissent **dans l'ordre du §2** ;
- lecture **stricte** : un texte n'est accepté que s'il est exactement la sérialisation de la réponse qu'il décrit. Deux textes différents ne décrivent jamais la même réponse.

| Nom | Forme |
|---|---|
| UUID | 36 caractères `8-4-4-4-12`, hexadécimal **minuscule** |
| texte | sans caractère de contrôle (`Cc`, tabulation comprise), de format (`Cf`, dont U+202E) ni séparateur de ligne ou de paragraphe (`Zl`, `Zp`) ; repris tel quel : ni normalisation Unicode, ni retrait d'espaces ; longueur en octets UTF-8, bornée selon la clé (§2) |
| instant | `AAAA-MM-JJTHH:MM:SS.ffffffZ` : UTC, toujours six décimales, années 0000 à 9999 |
| date | `AAAA-MM-JJ`, date du calendrier grégorien, années 0000 à 9999 |
| rang | entier décimal de 1 à 65 535, sans signe ni zéro de tête |
| montant | décimal exact signé : `-?(0\|[1-9][0-9]*)(\.[0-9]*[1-9])?`, sans `-0`, sans zéro final après la virgule, au plus 28 chiffres significatifs (comme `etat-rapprochement-v1.md` §1) |
| devise | 3 lettres majuscules `A-Z`, ou vide (le mouvement n'en porte pas) |
| empreinte | SHA-256, 64 caractères `0-9a-f` |

## 2. Réponse canonique

| Ligne | Présence | Valeur |
|---|---|---|
| `sigma-books reponse-client v1` | toujours | marqueur de version : il entre dans le contenu haché |
| `cabinet=` | toujours | UUID du cabinet |
| `dossier=` | toujours | UUID du dossier : la réponse n'est valable que dans ce dossier |
| `demande=` | toujours | UUID de la demande à laquelle le client répond |
| `reponse=` | toujours | UUID de cette réponse |
| `client=` | toujours | UUID de l'utilisateur (client) qui répond : l'identité vient de la session, jamais du corps de la requête |
| `instant=` | toujours | instant de réception, horloge de `api` |
| `nature=` | toujours | `mouvements` ou `question` : celle de la demande |
| `demande_le=` | toujours | instant de création de la demande (la demande est figée : ce que le client a lu) |
| `message=` | si la demande en porte un | texte : 1 à 2 000 octets, non blanc : le message du cabinet, tel que le client l'a lu |
| `mouvement=` | `mouvements` : 1 à 1 000 ; `question` : aucune | `rang;date;montant;devise;libelle` : le mouvement tel que le client l'a lu ; rangs **1, 2, 3…** consécutifs ; `libelle` est le **dernier** champ (1 à 200 caractères, texte, il peut contenir `;`) |
| `justification=` | `mouvements` : une **par mouvement**, dans l'ordre des rangs ; `question` : aucune | `rang;texte` : texte de 0 à 1 000 octets, **non blanc sauf si le mouvement a au moins une pièce** `piece=` ; le texte peut contenir `;` |
| `piece=` | `mouvements` : 0 à 10 par mouvement ; `question` : aucune | `rang;piece;empreinte` : pièce déposée par le client par le chemin du portail (quarantaine et antivirus : ADR 0035, 0042) et SHA-256 de son fichier ; par (rang, UUID de la pièce) **strictement croissants** |
| `texte=` | `question` : toujours ; `mouvements` : jamais | texte : 1 à 4 000 octets, non blanc : la réponse à la question libre |
| `fin` | toujours | fin de la réponse |

Exemple (vecteur `reponse.txt`) :

```
sigma-books reponse-client v1
cabinet=0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f
dossier=0193e0c3-1111-4a2b-8c3d-000000000001
demande=0193e0c5-2222-4c3d-9e4f-000000000001
reponse=0193e0c6-3333-4d4e-8f50-000000000001
client=0193e0c7-4444-4e5f-9a61-000000000001
instant=2026-12-28T10:00:00.000007Z
nature=mouvements
demande_le=2026-12-20T08:30:00.000001Z
message=Merci de justifier ces deux mouvements
mouvement=1;2026-12-05;-12345.5;XTS;VIR RECU; client Alpha (synthetique)
mouvement=2;2026-12-06;80000;;Versement especes
justification=1;Facture F-12 payee par virement ; voir l'echange du 4 decembre
justification=2;
piece=2;0193e0c8-5555-4f60-8b72-000000000001;4ee1afaa4b63fb9e6080f6539e5e5ac4ddfb59d936400de403abea68947f6ff8
fin
```

SHA-256 : `10fe2c45b1eb67a827965866f065624c8a3306d2766b397e34dc5d87efe07f4a` (`reponse.sha256`).

**Minimisation** : aucun solde, aucune référence bancaire, aucun tiers ni compte de trésorerie : seulement ce que la demande donnait déjà au client (date, montant, devise, libellé nettoyé). Le texte libre peut en citer.

**Pièces** : la clé `piece=` fait partie du format dès la version 1 pour qu'une pièce jointe n'impose pas une version 2 ; la route de la PR 13b-2 n'en produisait pas (réponses en texte seulement) ; **la PR 13b-2b-2 les produit sans changer le format** : le client dépose le fichier par la route de dépôt du portail (13a), puis cite la pièce obtenue dans sa réponse ; le serveur relit l'empreinte du dépôt en base (jamais celle que le client annoncerait) et la reporte dans la ligne `piece=`. Les quatre vecteurs admis (dont `reponse.txt`, qui porte déjà une ligne `piece=`) et les rejets restent **inchangés** et passent encore : la version 1 n'est pas modifiée, aucune version 2 n'est nécessaire. Une réponse de la version 1 ne dit pas que le fichier cité est sain : le verdict de l'analyse reste celui de la pièce (ADR 0035).

## 3. Cohérence exigée à la lecture

Une réponse n'est admise que si :
- `nature=mouvements` : les rangs des `mouvement=` sont 1, 2, 3… sans trou, il y a autant de `justification=` que de mouvements, dans le même ordre, chacune portant le rang de son mouvement ; chaque justification vide a au moins une pièce ; aucune pièce ne cite un rang inconnu ;
- `nature=question` : aucun `mouvement=`, `justification=` ni `piece=`, un seul `texte=` ;
- chaque texte respecte l'alphabet et la borne de sa clé (§1, §2).

## 4. Stockage, portée

- **Archive** : le texte est stocké tel quel dans `reponse_client.contenu`, avec sa SHA-256 (`empreinte`) ; la base **recalcule** l'empreinte et vérifie les lignes d'identité, d'instant et de nature contre la ligne de la table et celle de la demande (déclencheur de `0672`) ; l'empreinte est recalculée à chaque lecture par `api`. La table est en ajout seul (aucun `UPDATE` ni `DELETE`, même pour le propriétaire : déclencheur).
- **Pièce justificative (ADR 0015)** : la matérialisation de la réponse en pièce interne WORM du dossier (texte servi en `text/plain; charset=utf-8`, nom proposé `reponse-client-<date>.txt`, liée à un brouillon par les routes de pièces) est une action humaine du cabinet, **livrée par la PR 13b-2b-1** (les lignes `piece=` sont dans le texte haché : la pièce interne WORM porte donc les empreintes des pièces jointes, PR 13b-2b-2) (route `POST .../demandes-client/{demande_client}/reponses/{reponse}/piece`, décidée par Cedar sous `CreerDemandeClient`, par `sigma_application`, jamais par le portail, l'IA ni le superviseur) ; le texte et l'empreinte de la pièce **sont** ceux de l'archive (texte canonique ci-dessus, octets exacts, SHA-256 inchangé) et la base vérifie l'égalité (empreinte et taille) avant d'accepter le lien. Les vecteurs d'intégrité ci-dessous restent valables : le format n'a pas changé.
- La réponse est un **instantané** : elle atteste ce que le client a répondu à `instant`, non que ce soit exact. Elle ne change jamais seule le statut d'un mouvement : le comptable lit la réponse et décide (aucune écriture validée, aucun brouillon n'est créé par elle).

## 5. Vecteurs

| Fichier | Attendu |
|---|---|
| `reponse.txt`, `reponse-simple.txt`, `reponse-question.txt`, `reponse-question-injection.txt` | admis ; resérialisés à l'identique ; SHA-256 du fichier `.sha256` voisin. Ce sont les instantanés v1 **fixés** : leur relecture est le test de compatibilité |
| `rejet-*.txt` | refusés : fin de ligne finale absente, UUID en majuscules, instant sans microsecondes, clés dans le désordre, clé inconnue, nature inconnue, rang décalé, justification d'un autre rang ou manquante, justification vide sans pièce, pièce d'un rang inconnu, empreinte en majuscules, montant avec zéro final, devise en minuscules, date invalide (29 février 2027), tabulation, caractère bidirectionnel U+202E, séparateur de ligne U+2028, `texte=` sur des mouvements, question sans texte ou avec justification, message blanc |
| (construit par le test) | refusé : fins de ligne CRLF (le dépôt normalise les fins de ligne de ses fichiers texte) |
