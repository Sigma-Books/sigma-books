# Journal d'audit : entrée canonique, chaîne et export, version 2

Référence : spec §21, ADR 0014, 0016 et 0037 (point 3), `crates/integrite/src/audit/`. Menaces couvertes : F1.6 (répudiation), F2.6 (altération de l'audit), F2.11 (aucune valeur personnelle), F7.3 (ambiguïté de sérialisation), F7.5 (export malformé).

La version 2 **ajoute** un genre d'acteur, l'agent IA, à la version 1 (`audit-v1.md`). Elle ne la remplace pas et ne la modifie pas : `audit-v1.md` et ses vecteurs restent figés, les entrées déjà écrites ne sont jamais réécrites, la chaîne du journal comptable et ses formats v1 à v5 sont une autre chaîne. Ce format est **figé** à son tour : toute modification, même d'un caractère, crée une version 3. Les vecteurs de `crates/integrite/tests/vecteurs/audit-v2/`, produits indépendamment du code (Python, `hashlib`, `generer-audit-v2.py`), le vérifient.

## 1. Quelle version pour quelle entrée
Une entrée est au format v2 **si et seulement si** son acteur est l'agent IA ; toute autre entrée (utilisateur, `systeme`) reste au format v1, octet pour octet. Une même chaîne peut donc mêler des entrées v1 et v2. La version est fonction de l'entrée, jamais un choix de l'écrivain : un texte n'est accepté que s'il est exactement la sérialisation de l'entrée qu'il décrit (F7.3), si bien qu'un acteur `systeme` ou utilisateur sous le marqueur `audit v2`, ou un acteur IA sous `audit v1`, est refusé.

## 2. Règles communes et alphabets
Ceux de `audit-v1.md` §1 : UTF-8 sans BOM, une donnée par ligne `cle=valeur`, ordre des clés fixe, lecture stricte, lignes de 1 024 octets au plus, entrée de 4 Mio au plus ; UUID, symbole, texte, empreinte, instant et rang inchangés.

## 3. Entrée canonique v2 (contenu haché)

| Ligne | Présence | Valeur |
|---|---|---|
| `audit v2` | toujours | marqueur de version : il entre dans le contenu haché |
| `portee=`, `cabinet=`, `dossier=`, `rang=`, `instant=` | comme en v1 | `audit-v1.md` §2 |
| `acteur=` | toujours | UUID de l'**utilisateur technique** `ia` (ADR 0037 point 4), jamais `systeme` |
| `tache=` | toujours | UUID de la tâche de la file que l'agent traite |
| `action=` | toujours | symbole. Le format n'impose **pas** que ce soit l'une des deux actions de l'agent (`LireContexteImputation`, `ProposerAuBrouillard`) : `integrite` est pur et ne connaît pas Cedar. C'est `api` qui n'écrit que ces deux-là, sur décision de Cedar ; un vérificateur n'en juge pas |
| `ressource=` | toujours | `genre:uuid` |
| `politique=` | une ou plusieurs | symbole : `@id` d'une politique déterminante, dans l'ordre croissant des octets, sans doublon |
| `politiques=` | toujours | empreinte : version du jeu de politiques (`audit-v1.md` §6) |
| `motif=`, `donnee=`/`valeur=`, `champ=`/`avant=`/`apres=` | comme en v1 | `audit-v1.md` §2 |
| `fin` | toujours | fin de l'entrée |

**Absents** : `role=`, `session=`, `reauthentification=`. L'agent n'a ni rôle dans le cabinet, ni session, ni facteur : il agit par une décision de Cedar sur une tâche. Leur présence rend l'entrée illisible. `tache=` suit immédiatement `acteur=`.

Exemple (vecteur `entree-ia.txt`, rang 3 de la chaîne d'un dossier) :

```
audit v2
portee=dossier
cabinet=0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f
dossier=0193e0c3-1111-4a2b-8c3d-000000000001
rang=3
instant=2026-12-14T09:15:30.250000Z
acteur=0193e0c7-1111-4111-8111-0000000000a1
tache=0193e0c8-2222-4222-8222-0000000000b2
action=ProposerAuBrouillard
ressource=brouillon:0193e0c9-3333-4333-8333-0000000000c3
politique=adr0037-agent-ia-deux-actions
politiques=526f827b79753f86d781ffa8dffaf6c9dd5f9c3374f69aa2115ca16c20885e90
donnee=confiance
valeur=moyen
donnee=alertes
valeur=tiers_nouveau
fin
```

**Minimisation** (ADR 0014, ADR 0037, F2.11) : aucune valeur personnelle, aucun champ extrait d'une pièce, aucun libellé ni nom de tiers : des codes, des identifiants et des empreintes. L'acteur est désigné par l'UUID de l'utilisateur technique ; son libellé constant (« Assistant IA ») figure à l'annexe de l'export.

## 4. Chaîne de hachage
**Inchangée** (`audit-v1.md` §3) : mêmes empreinte de départ (`sigma-books audit v1\n`…) et même chaînage `empreinte_n = SHA-256(empreinte_{n-1} ‖ entrée canonique n)`. Une entrée v2 se chaîne à l'empreinte de la précédente, quelle que soit la version de celle-ci. La version de l'entrée entre dans le hachage par son marqueur.

## 5. Vérification
Celle de `audit-v1.md` §4 (mêmes anomalies, mêmes codes). Le vérificateur lit chaque entrée selon **sa propre ligne de marqueur**, `audit v1` ou `audit v2` ; un autre marqueur rend l'entrée illisible (`entree_illisible`).

## 6. Export d'audit
Même forme que `audit-v1.md` §5, avec ces différences :

- **En-tête** : `sigma-books export-audit v1` tant que l'export ne contient **que** des entrées v1 (les exports existants, et ceux des dossiers sans IA, ne changent pas d'un octet et restent lisibles par les anciens vérificateurs) ; `sigma-books export-audit v2` dès qu'il contient **au moins une** entrée v2. L'en-tête v2 sans entrée v2, ou l'en-tête v1 avec une entrée v2, est refusé : un seul texte par export.
- **Annexe des acteurs** : elle cite aussi l'UUID de l'utilisateur technique des entrées v2, avec son libellé constant au moment de l'export.
- Les entrées, empreintes, tête, nombre : inchangés.

### Compatibilité des vérificateurs
- `sigma-verifier` lit **v1 et v2** : il reconnaît un export d'audit au préfixe `sigma-books export-audit v`, lit l'en-tête, puis chaque entrée par son marqueur. Une version d'export qu'il ne connaît pas est refusée avec un message qui l'indique et demande de mettre à jour l'outil.
- Un vérificateur **antérieur à l'audit v2** ne reconnaît pas l'en-tête `export-audit v2` : il échoue **explicitement** (export illisible, code de retour 1) au lieu de vérifier à moitié. Il ne dit pas pourquoi : l'auditeur met à jour `sigma-verifier` avant de lire l'audit d'un dossier traité par l'IA (guide de l'auditeur).
- Message exact d'un vérificateur **déjà publié** (antérieur à l'audit v2) devant un export v2 : il traite le fichier comme un export d'intégrité et répond, sur la sortie standard, `RÉSULTAT : ANOMALIES (1)` puis `export illisible, ligne 1 : « sigma-books export v5 » attendu` (rapport « vérification d'intégrité (export illisible) »), code de retour **1**. Ce binaire ne se corrige pas : seul le nouvel outil dit « mettez à jour sigma-verifier ». Un test documenté (`crates/integrite/tests/audit_v2_vecteurs.rs`, `un_ancien_verificateur_echoue_explicitement_sur_un_export_v2`) fige ce comportement, en reproduisant la détection de l'ancien binaire.
- Le vérificateur v1+v2 est livré **avant** toute entrée v2 : aucun pipeline n'écrit d'entrée IA tant qu'il n'est pas publié (ADR 0037 point 3).
