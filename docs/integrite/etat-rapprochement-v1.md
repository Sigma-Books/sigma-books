# Pièce interne : état de rapprochement figé, forme canonique, version 1

Référence : spec §9.5 et §15.1 ; ADR 0015 ; ADR 0034 point 9 (amendements des 2026-11-27 et 2026-11-28, précisions de la PR 13b) ; `crates/api/src/pieces/etat_rapprochement.rs`. Menaces couvertes : F3.1 (remplacement d'une pièce), F7.3 (ambiguïté de sérialisation), F11.7 (fausse justification par pointage).

Un **état de rapprochement figé** est un **instantané** : ce que Sigma Books a calculé, à l'instant `calcule_le`, du rapprochement d'un compte de trésorerie à une date D, sur le registre de pointage, les relevés importés et les écritures validées visibles à cet instant (bornes `rang_registre`, `rang_imports`, `rang_chaine`). Le serveur le sérialise sous la forme ci-dessous, en calcule la SHA-256, puis le stocke **tel quel** comme toute pièce interne (stockage objet WORM, ADR 0015) ; la table `etat_rapprochement` (migration `0585`) en garde l'identifiant, en ajout seul. Le texte stocké est la pièce. Un nouveau figement crée une nouvelle pièce ; l'ancienne reste.

Ce format est **figé**. Toute modification, même d'un caractère, crée une version 2 : on ne modifie jamais la version 1. Les formats du journal (`format-v1.md` à `format-v5.md`), de l'audit (`audit-v1.md`) et de la note d'opérations diverses (`piece-interne-v1.md`) ne changent pas. Les vecteurs de `crates/api/tests/vecteurs/etat-rapprochement-v1/`, produits indépendamment du code (Python, `hashlib`), le vérifient (`crates/api/tests/etat_rapprochement_v1.rs`) ; des propriétés (`proptest`) vérifient l'aller-retour et le déterminisme de l'empreinte.

## 1. Règles communes

Celles de `piece-interne-v1.md` §1 :
- texte UTF-8 sans BOM ; chaque ligne se termine par `\n`, **y compris la dernière** ; aucun `\r` ;
- une donnée par ligne, `cle=valeur` ;
- aucune ligne vide, aucun commentaire ; les clés apparaissent **dans l'ordre du §2** ; une clé facultative absente est omise ;
- lecture **stricte** : un texte n'est accepté que s'il est exactement la sérialisation de l'état qu'il décrit **et** que ses montants sont cohérents (§3). Deux textes différents ne décrivent jamais le même état.

Aucune valeur ne contient de texte libre : ni libellé de relevé, ni libellé d'écriture, ni identifiant bancaire (minimisation ; ils se retrouvent par les identifiants des lignes, en ajout seul).

| Nom | Forme |
|---|---|
| UUID | 36 caractères `8-4-4-4-12`, hexadécimal **minuscule** |
| symbole | 1 à 64 caractères parmi `A-Z a-z 0-9 . _ -` |
| devise | 3 lettres majuscules `A-Z` (ISO 4217) |
| date | `AAAA-MM-JJ`, date du calendrier grégorien, années 0000 à 9999 |
| instant | `AAAA-MM-JJTHH:MM:SS.ffffffZ` : UTC, toujours six décimales |
| entier | décimal, sans signe ni zéro de tête (`0` admis) |
| montant | décimal exact signé : `-?(0\|[1-9][0-9]*)(\.[0-9]*[1-9])?`, sans `-0`, sans zéro final après la virgule, au plus 28 chiffres (partie entière et décimales ensemble, sans les zéros de tête de `0.`) |
| empreinte | SHA-256, 64 caractères `0-9a-f` |

## 2. État canonique

| Ligne | Présence | Valeur |
|---|---|---|
| `sigma-books etat-rapprochement v1` | toujours | marqueur de version : il entre dans le contenu haché |
| `cabinet=` | toujours | UUID du cabinet |
| `dossier=` | toujours | UUID du dossier |
| `compte_tresorerie=` | toujours | UUID du compte de trésorerie |
| `compte=` | toujours | symbole : numéro du compte général du compte de trésorerie (les vecteurs, fictifs, portent `CPT-1` et la devise de test `XTS`) |
| `devise=` | toujours | devise du compte |
| `date=` | toujours | date D de l'état |
| `depart=` | si un relevé existe | date de la première ligne du premier relevé du compte : départ du rapprochement |
| `rang_registre=` | toujours | entier : dernier rang d'opération (pointages et ruptures) du registre de pointage du compte pris en compte (0 : aucune opération) |
| `rang_imports=` | toujours | entier : dernier rang d'import de relevé du compte pris en compte (0 : aucun) |
| `rang_chaine=` | toujours | entier : dernier rang de la chaîne des écritures validées du dossier pris en compte (0 : aucune) |
| `auteur=` | toujours | UUID de l'utilisateur qui a figé l'état |
| `calcule_le=` | toujours | instant UTC du calcul (et du figement), horloge de `api`, lu sous les verrous |
| `ouverture_releve=` | toujours | montant : solde de début du premier relevé (0 s'il est inconnu) |
| `ouverture_releve_source=` | toujours | `declare`, `lu` ou `inconnu` |
| `ouverture_comptable=` | toujours | montant : solde des lignes d'écriture non confiées au registre (à-nouveaux, lignes antérieures au départ non pointées) |
| `solde_releve=` | toujours | montant : ouverture du relevé plus les lignes de relevé datées au plus tard D |
| `solde_comptable=` | toujours | montant : toutes les lignes validées du compte datées au plus tard D (débit positif) |
| `non_pointe_releve=` | toujours | montant : somme des parties non pointées des lignes de relevé |
| `non_pointe_comptable=` | toujours | montant : somme des parties non pointées des lignes d'écriture |
| `ecart=` | toujours | montant : `(solde_comptable − non_pointe_comptable) − (solde_releve − non_pointe_releve)` |
| `qualite_releve=` | toujours | `importe-non-certifie` : les relevés sont des pièces externes importées, dont Sigma Books ne prouve pas l'authenticité (ADR 0034 point 4, décision D3) |
| `releve=` | zéro ou plusieurs | empreinte du fichier d'un relevé qui a au moins une ligne datée au plus tard D, **croissantes, sans doublon** |
| `suspens_releve=` | zéro ou plusieurs | `ligne;date;montant;non_pointe` : UUID de la ligne de relevé, sa date, son montant (positif = entrée d'argent), sa partie non pointée à D ; par (date, ligne) **strictement croissants** |
| `suspens_comptable=` | zéro ou plusieurs | `ecriture;position;date;montant;non_pointe` : UUID de l'écriture validée, position de la ligne (entier de 1 à 32 767), date comptable, montant (débit positif), partie non pointée à D ; par (date, écriture, position) **strictement croissants** |
| `avertissement=` | zéro à 64 | symbole : code d'avertissement (`a_nouveaux_presents`, `aucun_releve`, `ouverture_releve_inconnue`, `ouvertures_discordantes`), **croissants, sans doublon** |
| `fin` | toujours | fin de l'état |

Exemple (vecteur `etat.txt`) :

```
sigma-books etat-rapprochement v1
cabinet=0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f
dossier=0193e0c3-1111-4a2b-8c3d-000000000001
compte_tresorerie=0193e0c5-2222-4c3d-9e4f-000000000001
compte=CPT-1
devise=XTS
date=2026-12-31
depart=2026-11-02
rang_registre=42
rang_imports=2
rang_chaine=1250
auteur=0193e0c4-aaaa-4bbb-8ccc-000000000001
calcule_le=2027-01-10T08:30:00.000001Z
ouverture_releve=1000
ouverture_releve_source=declare
ouverture_comptable=1000
solde_releve=160545.5
solde_comptable=143200
non_pointe_releve=12345.5
non_pointe_comptable=-5000
ecart=0
qualite_releve=importe-non-certifie
releve=29819e699db56f71eb97bd99b02a906e65c7a3843377c3fc67308d4c2d77f197
releve=aecb46cd37292c9fddc932559990fbb9137d2902c647886680ed00ba932da8c0
suspens_releve=0193e0c6-3333-4d4e-8f50-000000000003;2026-12-05;12345.5;12345.5
suspens_comptable=0193e0c7-4444-4e5f-9a61-000000000006;2;2026-12-06;-5000;-5000
fin
```

Les deux empreintes `releve=` sont les SHA-256 de deux textes fixes. SHA-256 : `5b97a75ce4cc31ecd98380c46208e38c6ec7cedfb55c9c354bbf72fbb98a5f03` (`etat.sha256`).

## 3. Cohérence exigée à la lecture

Un état n'est admis que si :
- chaque partie non pointée est **non nulle**, du **signe** du montant de sa ligne et au plus ce montant en valeur absolue (pointage partiel, ADR 0034, amendement du 2026-11-28) ; chaque suspens est daté au plus tard D ;
- `non_pointe_releve` et `non_pointe_comptable` sont les sommes exactes des parties non pointées listées ;
- `ecart` suit la formule du §2 **et** égale `ouverture_comptable − ouverture_releve` (identité du rapprochement : chaque pointage compté est équilibré ; ADR 0034, amendement du 2026-11-27) ;
- une ouverture `inconnu` vaut 0 ; sans `depart=` (aucun relevé), l'ouverture est `inconnu` et aucune ligne `releve=` n'apparaît.

**Écart nul** signifie : les ouvertures concordent et chaque différence entre le solde comptable et le solde du relevé est un suspens listé. Il ne dit pas que les suspens sont légitimes : un contrôle (clôture, L6) lit aussi les listes.

## 4. Stockage, téléchargement, portée

- Type stocké et servi : `text/plain; charset=utf-8` (comme `piece-interne-v1` : la contrainte de la table `piece` n'est pas modifiée ; le marqueur de première ligne distingue les deux formes), toujours en pièce jointe (ADR 0015), nom proposé `etat-rapprochement-<date>.txt`.
- L'empreinte est recalculée à chaque lecture, comme pour une pièce externe.
- La pièce est un **instantané**, non une promesse de rejeu : elle atteste ce qui a été calculé à `calcule_le`. Les bornes `rang_registre`, `rang_imports` et `rang_chaine` désignent ce que le calcul a lu (il ne lit que les opérations, imports et écritures de rang au plus ces bornes) ; elles expliquent un écart entre la pièce et un état recalculé plus tard (écriture validée ensuite mais datée au plus tard D, relevé importé ensuite, rupture postérieure), sans garantir qu'un recalcul ultérieur, par une autre version des règles, rende le même texte.

## 5. Vecteurs

| Fichier | Attendu |
|---|---|
| `etat.txt`, `etat-sans-releve.txt` | admis ; resérialisés à l'identique ; SHA-256 du fichier `.sha256` voisin |
| `rejet-*.txt` | refusés : fin de ligne finale absente, UUID en majuscules, montant avec zéro final ou `-0`, écart faux, total faux, identité du rapprochement violée, qualité absente, relevés en désordre, groupes dans le désordre, suspens postérieur à D, partie non pointée de signe contraire, clé inconnue, date invalide (30 février), instant sans microsecondes, montant de 29 chiffres, avertissements en désordre, `calcule_le=` absent, ouverture lue sans relevé (pas de `depart=`), devise en minuscules, tabulation ; le test vérifie la **cause** de chaque refus (variante d'erreur attendue) |
| (construit par le test) | refusé : fins de ligne CRLF |
