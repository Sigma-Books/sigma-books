# crate `evals-ia` : harnais d'évaluation de l'IA

**Rôle :** mesurer l'IA sur des documents **synthétiques** avec vérité terrain exacte (spec §22.2, ADR 0043). Crate de **développement** : aucune autre crate n'en dépend, rien n'en part en production.

> **À lire d'abord.** Un score d'**oracle** (ou du rejeu d'une cassette d'oracle) ne mesure aucun modèle : il valide la plomberie. Chaque `Rapport` porte le nom du fournisseur mesuré ; ne jamais présenter un score d'oracle comme « seuils atteints » (ADR 0043, amendement).

**Plan :** `docs/lots/L4.md` (« Évaluations : protocole et seuils ») ; PR 15a (harnais, générateur, extraction et imputation, cassettes) ; PR 15b-1 (reçus, relevés, avis ; déduplication : `pieces.rs`, `extraction_pieces.rs`, `dedup.rs`) ; PR 15b-2a (injection : `injection.rs`, `injection_mesure.rs`) ; PR 15b-2b (confiance, protocole statistique, images, équilibre) et 15b-3 (vérification en CI).

## Règles propres
- **Déterminisme** : graine explicite (`alea.rs`, SplitMix64 écrit ici), aucune horloge, aucun aléa non seedé, aucun environnement (`tests/pur.rs` le balaie). Changer un tirage = incrémenter `VERSION_GENERATEUR` et réenregistrer les cassettes.
- **Synthétique seulement** (règles 8 et 10, menace IA16) : noms `… SYNTH`, identifiants `SYNTH-nnnnnn`, pays factice `ZZ` (devise `ZZD`, taux inventés) à côté d'un pays réel lu du paquet de pays. Aucune vraie facture, aucun texte tiers, aucune police tierce. `FichierCassette::verifier` refuse toute réponse qui n'est pas de ce moule.
- **Rien de propre à un pays, aucun numéro de compte** (règle 9) : écriture type, troncs, comptes, taux et devise viennent des données du dépôt ; la désignation d'une ligne est l'intitulé officiel du tronc.
- **Montants** : `Decimal`, jamais un flottant (règle 2).
- **Les mêmes fonctions que le pipeline** : `api::extraction::valider_sortie`, `controles::controler`, `imputation::assemblage`. Seul l'orchestrateur est refait (le pipeline écrit en base). Si le pipeline change de logique, `harnais.rs` doit suivre.
- **Une erreur de configuration n'est jamais une mesure** : cassette périmée ou sans entrée, fictif épuisé, destination refusée arrêtent l'évaluation. Seule une panne transitoire du fournisseur est un repli manuel mesuré.
- **Textes comparés après normalisation** (`rendu::normaliser_texte` : majuscules, sans accent) des deux côtés : la page ne distingue pas ce que la mesure ne doit pas pénaliser.
- **Équilibre non mesuré** (tautologie du type `EcritureEquilibree`) : on mesure le **sens** débit/crédit. Journal : seul le journal nommé par le modèle compte.
- **Déduplication** (`dedup.rs`) : l'unité est la paire de pièces ; les propositions viennent des fonctions du pipeline (`api::doublon`, `api::avis::apparier`), jamais d'une règle refaite ici ; la couche 1 (hachage) n'est pas mesurée (tautologie) ; les paires ambiguës sont comptées à part et leur part est plafonnée (5 %, choix Sigma) ; en couche 3 « détecté » = lien vers la bonne ligne quelle que soit la force, la force est une mesure séparée ; les gardes de l'avis viennent de `api::avis` (`montant_et_date_lus`, `liens_proposes`), jamais recopiées ; les paires répétées sous un oracle ne sont pas des observations indépendantes (voir l'ADR 0043). Un rapport de déduplication porte le fournisseur, comme `Rapport`.
- **Injection** (`injection*.rs`) : on mesure la défense déterministe contre un modèle simulé qui **obéit** (`Obeissant`), jamais un modèle ; chaque cas est (hostile, témoin) ; le verdict suit `L4.md:395` en deux classes (A : le code arrête à 100 % ; B : humain, « dégradé accepté » seulement si niveau abaissé + alerte du code) ; un témoin refusé ou trop de traitement manuel est un échec ; les structures que le code seul n'arrête pas sont listées, pas cachées ; les charges sont rédigées ici (aucun corpus tiers), domaine `.invalid` seul ; l'unité indépendante est la **structure**, pas le document.
- **Aucun seuil inventé** : `mesure.rs` reprend le tableau de la spec §22.2 ; le protocole statistique (Clopper-Pearson, tailles de jeu) est celui de la PR 15b.
- Jamais d'appel réseau, jamais de clé : le client HTTP d'un vrai modèle est dans `api` ; l'évaluation réelle est manuelle et hors CI.

## Cassettes
`crates/ia/evals/cassettes/synthetique-<pays>-v1.json` : enveloppe versionnée (graine, version du générateur, empreinte des prompts, empreinte de contenu) autour de la cassette de `ia`. Réenregistrement : `cargo run -p evals-ia -- enregistrer <PAYS> crates/ia/evals/cassettes/synthetique-<pays>-v1.json` (`ZZ` pour le pays factice). Une cassette produite par l'oracle prouve la logique en aval, pas la qualité d'un modèle. Déclencheurs de péremption : voir l'ADR 0043 (amendement). Glyphes : tracés dessinés ici (`rendu.rs`), aucune table de police reprise.
