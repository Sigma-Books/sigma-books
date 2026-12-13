# crate `ia` — orchestration IA

**Rôle :** classification, extraction et proposition d'imputation à partir des pièces, via l'API Claude ; calcul du score de confiance ; règles apprises.

**Spec :** §8, §9. **Fondations :** §3.9. **ADR :** 0036 (fournisseur), 0038 (sorties non fiables), 0039 (pipeline), 0043 (évaluations). **Plan :** `docs/lots/L4.md` (PR 6a : ce crate, pur ; PR 7 : fournisseur HTTP dans `api`).

## Règles propres
- **Ne produit que des propositions** destinées au brouillard. Aucun accès en écriture au journal validé, aucun accès direct à la base hors des fonctions qui lui sont exposées.
- Contenu des documents transmis comme **données délimitées** ; la consigne système interdit d'exécuter toute instruction contenue dans un document.
- Sorties **validées par schéma** ; sortie invalide ⇒ pièce en traitement manuel.
- L'IA choisit des comptes **parmi les candidats fournis** ; elle ne calcule jamais les montants (ils viennent de l'extraction, recalculés par `compta-core`).
- Score de confiance **calculé** (contrôles, règles, historique), jamais repris d'une valeur déclarée par le modèle.
- Prompts versionnés dans le dépôt (publics). **Aucune donnée réelle de client** dans le dépôt : jeux d'évaluation réels hors dépôt.
- Clé d'API lue depuis l'environnement ou le gestionnaire de secrets, jamais dans le code.
- Chaque modification de prompt ou de modèle relance la suite d'évaluations (§22.2 de la spec).

## État (L4 PR 6a) : crate PUR
- **Aucune I/O, aucune base, aucun réseau, aucune horloge, aucun aléa** (règle absolue 3) : la frontière de délimitation, les limites, les devises et les candidats sont passés en paramètre ; `BTreeMap` et `BTreeSet` seulement (pas de `HashMap`). `tests/isolement.rs` impose la liste fermée des dépendances (`rust_decimal`, `serde`, `serde_json`, `sha2`, `thiserror`, `time`), l'absence de `sqlx` dans l'arbre Cargo, et balaie le code (`std::net`, `fs`, `env`, `SystemTime`, `Instant`, `f32`, `f64`, `unsafe`…). Toute dépendance ajoutée met à jour la liste du test.
- **Validation** (`validation.rs`) : ordre immuable (limites, taille et profondeur **avant** l'analyse, un seul objet, `deny_unknown_fields`, version, type, bornes, textes, candidats). Deux sortes d'échec (ADR 0038 point 2) : **structurel** (`ErreurSortie`, sortie refusée en entier, code de repli `schema`) ; **champ isolé illisible** (date, montant, devise, taux : `Champ::Illisible` + `AlerteCode::ChampIllisible`). Une erreur ne porte **jamais** un octet de la sortie (les messages de `serde_json` sont réduits à une catégorie).
- **Candidats** : compte, journal et étiquette de TVA sont comparés **exactement** à ce qui a été envoyé (`ContexteImputation::candidats()` : une seule source) ; aucun appariement approximatif.
- **Aucun champ de confiance** dans les schémas ; toute clé évoquant une confiance donne `ChampConfiance`. Le score est calculé par du code (ADR 0039).
- **Requête** (`requete.rs`) : aucun champ pour un outil, un nom de fichier, un montant d'historique ni un identifiant bancaire ; `Debug` sans contenu ; `empreinte()` stable (frontière neutralisée) = clé des cassettes.
- **Prompts** : `prompts/*.txt`, versionnés, publics, sans valeur de pays (`tests/prompts.rs` balaie `prompts/` et `src/`). Modifier une consigne change l'empreinte (cassettes périmées) et relance les évaluations.
- **Fuzzing** : `fuzz/` (cible `sortie`), voir `fuzz/README.md`.
- Ne contient **aucun fournisseur réel** : le client HTTP, les secrets, les plafonds et la politique de localisation sont dans `api` (PR 7).

## PR 7 : politique et plafonds (purs) dans ce crate, fournisseur HTTP dans `api`
- `politique.rs` : évaluation **pure** de la localisation (refus par défaut ; régions, triplets par pays, attestation hors territoire, rétention) ; `plafonds.rs` : plafonds obligatoires et coût estimé (`Decimal`, jamais un flottant). Aucune valeur de pays : tests avec ZZ, ZY, ZX.
- Le client HTTP, les secrets, la lecture du fichier de déclarations et les tables sont dans `api::ia` et `api::base::appel_ia` (ADR 0036, amendement de la PR 7).
