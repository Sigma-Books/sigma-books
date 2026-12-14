# crate `syscohada` — référentiel normatif

**Rôle :** données normatives du SYSCOHADA révisé : liste des comptes (2 à 4 chiffres, intitulés, classe, nature, sens), troncs, correspondances postes ↔ comptes du Bilan, du Compte de résultat et du TFT, liste des notes annexes.

**Spec :** §5.1, §17.3. **Fondations :** §6, §7.

## Règles propres
- Les données vivent dans des **fichiers de données versionnés** (`data/*.toml` ou `*.json`), chargés et validés au démarrage ou à la compilation (`include_str!` + test de validation).
- **Chaque entrée cite sa source** : document, page, version. Exemple : `source = "AUDCIF+SYSCOHADA, JO OHADA 15/02/2017, Titre VII §3, p. PDF 249"`.
- Source qui fait foi : la **liste officielle des comptes** de l'AUDCIF (références locales : `references/officiel/AUDCIF_…pdf`, extrait `references/extraits/SYSCOHADA_liste_des_comptes_OCR.txt`). L'extrait est issu d'une OCR : en cas de doute, vérifier sur le PDF.
- Les tableaux de `references/travail/` ne sont **pas** officiels : ne pas les reprendre sans contrôle contre les modèles officiels de l'AUDCIF (erreur connue : poste BB `21` au lieu de `31`).
- Aucun texte de tiers recopié au-delà des numéros et intitulés de comptes et des libellés de postes.

## Tests exigés
- Unicité des numéros ; chaque compte a un parent cohérent ; chaque tronc référencé par une correspondance existe.
- Chaque poste du Bilan, du CdR et du TFT a une correspondance ; aucun compte de bilan n'est orphelin.
- **Pack pays** (`data/pays.toml`, ADR 0027) : valeurs par défaut d'un dossier par pays de l'OHADA (devise de tenue et échelle, fuseau à décalage constant, langue, types d'identifiants légaux). Aucun paramètre fiscal (ils relèvent de `fiscal-*`). Une devise, un fuseau ou un type d'identifiant s'ajoute par une ligne de données **avec sa source** ; un pays à heure d'été exige un nouvel ADR.
- **Tiers et trésorerie** (L3-12, ADR 0032 et 0034) : marques `lettrable` (héritée, jamais sur un compte admis en journal de trésorerie, jamais redondante) et `type_tresorerie` (un compte par type, admis en journal de trésorerie) dans `comptes.toml`, chacune avec la page de sa fiche ; rôles de comptes désignés par le dossier dans `roles-comptes.toml` (codes fermés, suggestions sourcées « à confirmer », aucune suggestion sans source). Un compte non sourcé n'est pas marqué.
- **Écritures types et paramètres de l'IA** (L4-18, spec §8.5 à §8.6, ADR 0030 et 0038) : `data/ecritures-types.toml` (socle commun, aucun champ de pays ; chaque type et chaque ligne citent leur source avec une page « p. PDF », la page de la liste officielle de chaque tronc y figure) et `data/parametres-ia.toml` (défauts du produit sourcés ; un paramètre que les sources ne chiffrent pas n'a pas de valeur). Une ligne désigne un compte par ses **troncs**, un **rôle** (TVA, dossier) ou une **marque** de `comptes.toml` ; jamais un numéro dans le code. Un type qui dépend d'un prélèvement cite un code générique du socle fiscal et ne vaut que pour un pays dont le paquet le publie (`EcrituresTypes::applicables` ; test de cohérence avec `crates/fiscal`, pays réel SN et factice ZZ, dans `crates/fiscal/tests/ecritures_types.rs`). Le tableau de la spec §8.6 reste « à valider » (spec §26) : chaque type porte `a_confirmer_par`. **Avoirs** (L4-40) : un type dont les pièces ont `avoir = true` contre-passe un type de facture (mêmes troncs, **sens inversé**, contrôlé par le chargeur) ; les comptes « non ventilés » (6019 à 6089, 7019) ne figurent que dans des types seconds (décision D3, à confirmer : le Guide p. PDF 27 et la liste officielle se contredisent).
