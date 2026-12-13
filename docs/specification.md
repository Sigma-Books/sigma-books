# Sigma Books — Spécification fonctionnelle v1.0
## Logiciel comptable SYSCOHADA complet, piloté par l'IA

> **Statut :** spécification de référence pour le développement — novembre 2026
> **Choix techniques :** voir *Sigma Books — Fondations techniques* (Rust, PostgreSQL, SvelteKit, Cedar, AGPL-3.0, SaaS d'abord). Ce document décrit le **produit** ; les Fondations décrivent **comment** il est construit et sécurisé.
> **Décision de cadrage :** la v1 est le logiciel comptable complet — saisie, IA, trésorerie, tiers, TVA, fin d'exercice, états financiers.

---

## Sommaire
0. Cadrage
1. Produit
2. Principes non négociables
3. Périmètre v1
4. Organisation : cabinets, dossiers, exercices, périodes
5. Référentiel comptable
6. Cycle de vie des écritures et intégrité
7. Saisie et import
8. Pipeline IA
9. Trésorerie, relevés et déduplication
10. Tiers, lettrage et échéancier
11. TVA
12. Paie et notes de frais
13. Immobilisations
14. Travaux de fin d'exercice
15. Clôture
16. Répartition du résultat
17. États financiers et éditions
18. Migration, interopérabilité et réversibilité
19. Portail client
20. Rôles et droits
21. Exigences de sécurité produit
22. Évaluations et tests de conformité
23. Modèle de données
24. Plan de développement
25. Après la v1
26. Points à faire valider par un expert-comptable

---

## 0. Cadrage

| Sujet | Décision |
|---|---|
| Nature du produit | Logiciel de tenue comptable complet, multi-dossiers, avec lecture IA des pièces |
| Client payant | Cabinets d'expertise comptable et de tenue ; entreprises dotées d'un comptable interne |
| Référentiel | SYSCOHADA révisé (AUDCIF 2017), **Système Normal**. Le Système Minimal de Trésorerie n'est **pas proposé** en v1 (aucun champ ni option tant qu'il n'est pas implémenté). |
| Pays v1 | Sénégal. Le modèle est multi-pays dès la conception (paramètres fiscaux par pays, versionnés ; principe 14 du §2, ADR 0027). |
| Devise de tenue | **Paramètre du dossier** (ADR 0027), par défaut celle du pays : XOF au Sénégal. Opérations en devises étrangères gérées (§6.6). |
| Langue | Français. |
| Licence | AGPL-3.0-or-later ; marque « Sigma Books » réservée. |

### Choix de conception structurants
| Sujet | Choix | Raison |
|---|---|---|
| Caractère définitif des écritures | **Brouillard modifiable → validation définitive** ; correction par contre-passation | Exigence de caractère définitif des enregistrements ; cohérence avec la chaîne de hachage (§6, §26) |
| Rôle de l'IA | L'IA alimente uniquement le **brouillard** ; un humain valide | Une confiance déclarée par un modèle de langage n'est pas calibrée |
| Retenues à la source | Comptes **447x** | Plan SYSCOHADA |
| TVA récupérable | **4451 / 4452 / 4453 / 4454** selon la nature | Plan SYSCOHADA |
| Cession d'immobilisation | Prix de cession **toujours** en 82x, VNC en 81x | Résultat de cession = 82x − 81x |
| Répartition du résultat | Affectations sur comptes de capitaux propres et de tiers ; perte en **129** par défaut | L'imputation d'une perte est une décision d'AG |
| Charges constatées d'avance | Charge à 100 % à la saisie, régularisation en 476 **à l'inventaire** | Pratique comptable |
| Déduplication | Module central (§9) | Éviter toute double comptabilisation |
| Coût IA | Quotas de pièces + coût mesuré | Marge |

---

## 1. Produit

### 1.1 Promesse
> Les pièces arrivent (photo, PDF, relevé, e-mail). Sigma Books les lit, prépare les écritures SYSCOHADA, rapproche la banque, et produit les états financiers. Le comptable contrôle et valide.

### 1.2 Utilisateurs
| Utilisateur | Besoin principal |
|---|---|
| Collaborateur comptable | Traiter vite et sans erreur les pièces de nombreux dossiers |
| Comptable valideur / expert-comptable | Contrôler, valider, clôturer, signer les états |
| Administrateur du cabinet | Gérer les dossiers, les équipes, les droits, la facturation |
| Dirigeant client (portail) | Envoyer ses pièces, répondre aux questions du cabinet, consulter quelques indicateurs |
| Auditeur / commissaire aux comptes | Consulter en lecture seule, vérifier l'intégrité |

### 1.3 Indicateurs produit (mesurés dans l'application)
- Temps moyen de traitement d'une pièce.
- Taux de propositions IA validées sans modification, par type de document.
- Part des mouvements de trésorerie justifiés par une pièce.
- Délai entre la fin de l'exercice et la production des états financiers.

---

## 2. Principes non négociables

**Comptables (AUDCIF)**
1. Partie double : ∑Débit = ∑Crédit pour chaque écriture, vérifié par le moteur (type `EcritureEquilibree`, cf. Fondations §2.4).
2. Pièce justificative : toute écriture validée référence au moins une pièce (AUDCIF art. 17 3° et 5°, art. 22 7° : aucune écriture sans pièce). La pièce peut être **interne**, émise par l'entité (art. 16) : état de calcul produit par Sigma Books pour les écritures d'inventaire générées (tableau d'amortissement, état des stocks, des provisions, des charges à payer…), balance de clôture N-1 pour les à-nouveaux, note d'opérations diverses datée et motivée, état de rapprochement.
3. Chronologie et numérotation : numérotation continue, sans trou, par journal et par exercice, attribuée **à la validation**.
4. Caractère définitif : une écriture validée n'est ni modifiable ni supprimable. Correction = contre-passation + nouvelle écriture.
5. Périodicité : exercice, périodes mensuelles, verrouillage de période, clôture d'exercice irréversible.
6. Conservation : pièces et livres conservés 10 ans, exportables à tout moment.

**IA**
7. L'IA propose, l'humain valide. L'IA écrit uniquement dans le brouillard, jamais dans le journal validé.
8. Les montants viennent de l'extraction et sont recalculés par le moteur ; l'IA choisit les comptes, jamais les montants.
9. L'IA ne choisit que des comptes existant dans le plan du dossier.
10. Un document est une donnée, jamais une instruction.

**Sécurité** (détail : Fondations §3)
11. Refus par défaut ; triple isolation entre tenants ; documents traités en bac à sable ; intégrité prouvable par chaîne de hachage.
12. **Cloisonnement** : chaque cabinet, et dans un cabinet chaque dossier, est un espace étanche. Aucune donnée d'un dossier (pièces, empreintes, écritures, tiers, règles apprises, contexte transmis à l'IA) n'est lue, comparée ni utilisée pour un autre dossier. Notamment, la recherche de doublons et le stockage des pièces se font **dans le dossier seulement**.

**Méthode de conception** (décisions du mainteneur)
13. **Consensus des moteurs de référence** : si Odoo et Tryton ont à peu près le même mécanisme, Sigma fait pareil **par défaut** ; les textes OHADA priment seulement s'ils tranchent explicitement ; Sigma n'ajoute pas de contrôle **bloquant** plus strict que ces moteurs sans raison documentée (ADR 0026, ADR 0029). Un écart volontaire (séparation des tâches par défaut, étiquette fiscale dans le contenu haché…) est une décision du mainteneur, consignée dans un ADR.
14. **Multi-pays dès la conception** : le socle SYSCOHADA est commun aux États de l'OHADA ; ce qui varie d'un pays à l'autre (devise de tenue et son échelle, fuseau, langue, types d'identifiants légaux, paramètres fiscaux) est une **donnée sourcée du pack pays** ou un **paramètre versionné**, jamais une constante ni une colonne propre à un pays (ADR 0027 ; ADR à venir sur les paramètres fiscaux par pays). Le Sénégal est le premier pays livré (§0).

---

## 3. Périmètre v1

| Module | Contenu v1 |
|---|---|
| Organisation | Cabinets, dossiers, exercices, périodes, utilisateurs, rôles, portail client |
| Référentiel | Plan SYSCOHADA, sous-comptes, comptes auxiliaires, journaux, tiers, paramètres fiscaux Sénégal |
| Saisie | Saisie manuelle rapide, modèles d'écritures, abonnements, import CSV/FEC |
| IA | Factures achat/vente, reçus, relevés bancaires et mobile money, avis de virement, notes de frais, récapitulatifs de paie |
| Trésorerie | Comptes bancaires, mobile money, caisse ; import de relevés ; rapprochement bancaire ; déduplication ; mouvements à justifier |
| Tiers | Lettrage (auto et manuel, partiel), échéancier, balance âgée, relevé de compte tiers |
| TVA | Calcul par période, écriture de liquidation, état récapitulatif, verrouillage de période déclarée |
| Paie | Comptabilisation à partir d'un récapitulatif de paie (pas de calcul de paie) |
| Immobilisations | Registre, linéaire et dégressif, pro rata, cessions, mises au rebut, dotations |
| Fin d'exercice | Stocks (inventaire intermittent), charges à payer, produits à recevoir, CCA, PCA, provisions, impôt sur le résultat |
| Clôture | Liste de contrôle bloquante, clôture irréversible, report à nouveau automatique |
| Résultat | Assistant de répartition après AGO |
| États | Journaux, grand livre, balances, Bilan, Compte de résultat, TFT, notes annexes, PDF et Excel |
| Interopérabilité | Reprise de données (plan, tiers, balance d'ouverture, FEC), export FEC et profils d'export |

### Hors v1
Système Minimal de Trésorerie · comptabilité analytique · calcul de paie · inventaire permanent · consolidation · télédéclaration fiscale · paiements · relances clients automatiques · paramètres fiscaux et formalités d'autres pays que le Sénégal (le modèle est multi-pays dès la conception, §2 principe 14) · applications mobiles natives (le portail est une PWA).

---

## 4. Organisation : cabinets, dossiers, exercices, périodes

### 4.1 Hiérarchie
```
Cabinet (tenant)
└── Dossier (une entité juridique)
    ├── Référentiel (plan, journaux, tiers, paramètres)
    └── Exercice (N-1, N, N+1…)
        └── Période (mois)
```
- Une entreprise qui tient sa propre comptabilité est un cabinet d'un seul dossier.
- Un utilisateur peut appartenir à plusieurs cabinets (cas d'un expert intervenant pour plusieurs structures) ; chaque appartenance a son rôle.

### 4.2 Exercice
| Statut | Signification |
|---|---|
| `ouvert` | Saisie et validation possibles |
| `en_cloture` | Travaux de fin d'exercice ; saisie limitée aux journaux d'OD et d'inventaire |
| `cloture` | Irréversible. Aucune écriture possible. |

- L'exercice **coïncide avec l'année civile** : du 1er janvier au 31 décembre (AUDCIF art. 7, JO OHADA du 15/02/2017, p. 15).
- **Premier exercice** : il commence à la date de début d'activité. S'il débute au premier semestre, il se termine le 31 décembre de la même année. S'il débute au second semestre, il peut se terminer le 31 décembre de l'année suivante (choix fait à la création du dossier) (même article).
- Un exercice est désigné par son **année de clôture**, reprise dans la numérotation (§6.3).
- Cessation d'activité : la durée des opérations de liquidation compte pour un seul exercice, avec des situations annuelles provisoires (même article).
- Deux exercices peuvent être ouverts simultanément (N clôture en cours, N+1 courant).

### 4.3 Période
| Statut | Signification |
|---|---|
| `ouverte` | Saisie autorisée |
| `verrouillee` | Plus aucune validation dans la période (ex. après déclaration de TVA). Déverrouillage par un rôle habilité, motif obligatoire, journalisé. |
| `cloturee` | **Clôture informatique** (AUDCIF art. 22 3°) : irréversible, aucune réouverture ; les périodes se clôturent dans l'ordre. La dernière période d'un exercice se clôture avec lui. |

- **Échéance de la clôture informatique** : au plus tard le dernier jour du **troisième mois** qui suit la fin de la période (art. 22 3° : « au moins trimestrielle et mise en œuvre au plus tard à la fin du trimestre qui suit », lecture prudente) ; pour la dernière période de l'exercice, le dernier jour du **quatrième mois** qui suit la fin de l'exercice (délai d'arrêté des comptes, art. 23), ce qui laisse passer les écritures d'inventaire.
- Alerte avant l'échéance ; une fois l'échéance passée, la validation **réussit avec l'avertissement** `echeance_de_cloture_depassee` : l'échéance n'est plus un blocage (ADR 0029, point 1, qui suit Odoo et Tryton : aucun délai automatique, seulement des verrous posés par un humain). Le verrouillage et la clôture informatique par un humain restent bloquants. Le délai est un **paramètre** (3 mois par défaut, 4 pour la dernière période), non une constante.

---

## 5. Référentiel comptable

### 5.1 Plan de comptes
> Tous les numéros de comptes cités dans cette spécification ont été vérifiés contre la **liste officielle des comptes** du SYSCOHADA révisé (AUDCIF + SYSCOHADA, JO OHADA n° spécial du 15/02/2017, Titre VII, section 3).

- Plan SYSCOHADA révisé chargé à la création du dossier (comptes de 2 à 4 chiffres, intitulés officiels, classe, sens normal, nature).
- **Sous-comptes libres** sous un compte officiel (`6052-01`, `521-BICIS`). Le **tronc** (compte officiel parent) est obligatoire et immuable.
- Les états financiers agrègent **toujours par tronc** (§17).
- Comptes **auxiliaires** (tiers) rattachés à un compte collectif (401, 411, 421…).
- Un compte ne peut être supprimé s'il a des écritures ; il peut être désactivé.

### 5.2 Journaux
Journaux par défaut (codes modifiables) :

| Code | Journal | Type |
|---|---|---|
| AC | Achats | achats |
| VT | Ventes | ventes |
| BQx | Un par compte bancaire | trésorerie |
| MMx | Un par portefeuille mobile money | trésorerie |
| CA | Caisse | trésorerie |
| PA | Paie | opérations diverses |
| OD | Opérations diverses | opérations diverses |
| IN | Inventaire (fin d'exercice) | opérations diverses |
| AN | À-nouveaux | à-nouveaux (généré uniquement) |

### 5.3 Tiers
Nom, identifiant fiscal et registre de commerce (types et libellés fournis par le pack du pays du dossier : NINEA et RCCM au Sénégal ; ADR 0027), adresse, contacts, type (client, fournisseur, salarié, associé, autre), compte collectif, compte auxiliaire, conditions de paiement, devise, statut fiscal (assujetti TVA, soumis à retenue).

### 5.4 Paramètres fiscaux (par pays, versionnés)
- TVA : taux normal 18 % ; taux réduits et opérations exonérées **à sourcer dans le CGI** avant mise en production.
- Comptes TVA : 4431 (collectée sur ventes), 4432 (collectée sur prestations de services), 4451/4452/4453/4454 (récupérable selon la nature), 4441 (TVA due), 4449 (crédit à reporter).
- Retenues à la source : types, taux et comptes 447x — **à sourcer dans le CGI**.
- Référence fiscale Sénégal : Code général des impôts (loi n° 2012-31) **consolidé par la DGID à janvier 2025** (intègre la LFI 2025), **modifié par la loi n° 2025-17 du 27 septembre 2025** (JO n° 7853 du 02/10/2025). Les lois de finances ultérieures sont intégrées à chaque nouvelle version des paramètres.
- Mesures de la loi n° 2025-17 qui touchent directement la tenue des dossiers :
  - **prélèvement de 0,5 %** opéré par l'opérateur de transfert d'argent sur les paiements reçus par les titulaires d'un code marchand (art. 220 ter) — il réduit les encaissements mobile money et doit être comptabilisé ;
  - **taxe sur les opérations de transfert d'argent** de 0,5 %, plafonnée à 2 000 F par transaction (art. 395 et suivants) — elle apparaît dans les frais des relevés mobile money.
- Seuil d'immobilisation : paramètre du dossier.
- Coefficients du dégressif : **paramètre fiscal à sourcer** (§13.3).
- Chaque écriture enregistre la **version des paramètres** utilisée.

### 5.5 Devises
- Devise de tenue : **paramètre du dossier** (ADR 0027), par défaut celle du pays (XOF au Sénégal) ; son échelle (nombre de décimales) vient de la table des devises du pack pays.
- Une ligne en devise conserve : devise, montant en devise, taux, contre-valeur en devise de tenue.
- Table des cours (saisie manuelle ou import). Écarts de change à l'encaissement/décaissement et écarts de conversion à la clôture (§14.7).

---

## 6. Cycle de vie des écritures et intégrité

### 6.1 Statuts
```
                ┌──────────── BROUILLARD (modifiable, supprimable) ────────────┐
 proposee_ia ─► a_revoir ─► prete ─┐                                            │
 saisie_manuelle ──────────────────┤                                            │
 import / modele / abonnement ─────┘                                            │
                └───────────────────────────────────────────────────────────────┘
                                   │ VALIDATION (rôle habilité, ré-authentification
                                   │ pour la validation par lot)
                                   ▼
                              validee  ──► (contre-passée : reste validée, liée à
                         (définitive)       son écriture d'annulation)
```
- **Brouillard** : l'écriture n'a pas de numéro définitif, n'apparaît dans les états qu'en mode « provisoire » (option d'affichage), et peut être modifiée ou supprimée. Chaque modification est journalisée (avant/après).
- **Validation** : contrôle des invariants (§6.2), attribution du numéro définitif, calcul du hash, inscription au journal. Irréversible.
- **Contre-passation** : écriture miroir, validée, liée à l'originale. Aucune écriture validée n'est jamais modifiée. Le motif est **facultatif** : absent, le serveur inscrit « Contre-passation de <numéro de l'origine> » (ADR 0021, point 4 ; ADR 0029, point 5).

### 6.2 Invariants vérifiés à la validation
1. ∑D = ∑C en devise de tenue. Si toutes les lignes sont dans une même devise étrangère, aussi dans cette devise. Une écriture qui mêle plusieurs devises, ou la devise de tenue et une autre (encaissement en EUR sur une banque tenue en XOF), n'est équilibrée qu'en devise de tenue ; l'écart de change se constate au règlement et à la clôture (§6.6).
2. Chaque ligne a un débit **ou** un crédit, strictement positif.
3. Tous les comptes existent, sont actifs et sont des comptes de **mouvement** (pas un compte de regroupement).
4. Une ligne sur un compte collectif porte un tiers.
5. La date est dans une période `ouverte` d'un exercice `ouvert` (ou `en_cloture` pour les journaux OD/IN).
   **Opération tardive** (AUDCIF art. 22 4°, exception à l'art. 16 al. 3) : une opération est datée de sa date de valeur comptable. **Seulement** si cette date tombe dans une période **clôturée** (clôture informatique, §4.3), dans un exercice clôturé, avant le dossier ou dans un exercice en clôture qui n'admet pas le journal, l'écriture est datée du **premier jour de la première période non clôturée** dont l'exercice admet le journal, qui doit être ouverte ; la **date de valeur comptable** est alors conservée à part, mentionnée distinctement dans les éditions et incluse dans le contenu haché. Une période seulement **verrouillée** n'est pas clôturée : pas de report, il faut la déverrouiller (motif journalisé) et dater l'écriture de sa date de valeur ; de même si la période d'accueil est verrouillée. Une période dont l'échéance de clôture est passée n'est **pas** refusée : avertissement non bloquant (§4.3, ADR 0029, point 1). Une contre-passation de l'opération est une nouvelle opération, sans date de valeur comptable ; sa date peut être **antérieure** à celle de l'écriture d'origine, pourvu qu'elle tombe dans une période ouverte (ADR 0029, point 2).
6. Au moins une pièce rattachée, externe ou interne (§2, principe 2), quel que soit le journal.
7. Le journal accepte ce type d'écriture. Une écriture d'un journal de trésorerie (ex. BQ1) devrait mouvementer son compte de trésorerie associé ; sinon la validation réussit avec l'**avertissement** `compte_tresorerie_absent` (ADR 0029, point 3).

### 6.3 Numérotation
- Format : `{journal}-{exercice}-{séquence sur 6 chiffres}` (ex. `AC-2026-000231`), `{exercice}` étant l'année de clôture (§4.2).
- Séquence continue sans trou par journal et par exercice, attribuée dans la même transaction que la validation (verrou sur la séquence).
- **Chronologie** (AUDCIF art. 16 al. 3, art. 22 3° et 4°) : aucune écriture dans une période qui n'est pas ouverte ; la clôture informatique d'une période (§4.3) fige sa chronologie ; le dépassement de l'échéance de clôture n'interdit pas la validation (avertissement, §4.3). Dans une période ouverte, l'ordre des numéros peut différer de celui des dates : les éditions classent par date puis par numéro. La date comptable est la date de la pièce interne, ou la date de **réception** de la pièce externe (art. 16 al. 3).

### 6.4 Chaîne de hachage
- Pour chaque dossier : `hash_n = SHA-256(hash_{n-1} ‖ contenu canonique de l'écriture n)`. Le contenu canonique est une sérialisation déterministe (ordre des champs, format des montants, lignes triées par ordre).
- Le hash de tête est horodaté par une autorité externe (RFC 3161) chaque jour et à chaque clôture.
- **Outil de vérification** (binaire open source) : à partir d'un export, recalcule la chaîne et confirme l'intégrité.
- Écran « Intégrité » dans le dossier : état de la chaîne, derniers horodatages, bouton de vérification.

### 6.5 Pièces justificatives
- Stockées une fois **par dossier**, jamais partagées entre dossiers ni entre cabinets (§2, principe 12), hachées (SHA-256), immuables (WORM).
- Relation **N-N** entre pièces et écritures (une écriture de banque peut s'appuyer sur le relevé **et** sur la facture ; un relevé alimente des dizaines d'écritures).
- Rôle de la pièce dans l'écriture : principale / complémentaire.

### 6.6 Écritures en devises
- Ligne : montant devise, devise, cours, contre-valeur en devise de tenue (arrondie à l'échelle de la devise de tenue : au franc pour le XOF ; ADR 0027).
- Différence de règlement d'une créance ou d'une dette commerciale : écart de change en 656 (perte) / 756 (gain), comme le Guide d'application (p. PDF 200-202, exemples de règlement client et de règlement fournisseur d'immobilisations). Les comptes 676 / 776 restent pour les écarts de change financiers (disponibilités en devises, Guide p. PDF 203). Tranché sur instruction du mainteneur du 2026-12-14 ; **reste à confirmer par l'expert-comptable** (§26, point 6).
- Clôture : écarts de conversion (478 actif / 479 passif) et provision pour perte de change — **à valider** (§26).

---

## 7. Saisie et import

### 7.1 Saisie manuelle
- Grille au clavier : date, compte (recherche par numéro ou libellé), tiers, libellé, débit, crédit ; ligne d'équilibre proposée automatiquement.
- Mode « saisie par pièce » (en-tête + lignes) et mode « saisie au kilomètre » (journal par journal).
- Calcul automatique de la TVA depuis un montant TTC ou HT et un taux.
- Raccourcis : `Entrée` ligne suivante, `=` solde automatique, `F2` recherche de compte, `Ctrl+Entrée` mettre en « prête ».

### 7.2 Modèles d'écritures
Écriture type paramétrable (comptes, ventilation en %, libellé) appliquée en un clic : loyer, abonnement, échéance d'emprunt (avec ventilation capital/intérêts saisie).

### 7.3 Abonnements (écritures récurrentes)
- Création explicite par l'utilisateur, ou **suggestion** quand trois écritures similaires (même tiers, même compte, montant ± 5 %) sont détectées.
- À chaque échéance, l'écriture est générée **dans le brouillard** ; jamais validée automatiquement.

### 7.4 Import
- CSV/Excel d'écritures via un profil d'import (même moteur de profils que l'export, §18.3).
- FEC (18 colonnes).
- Toute écriture importée arrive dans le brouillard, sauf la reprise d'historique (§18.1), qui est, avec les à-nouveaux générés à la clôture (§15.3), l'une des deux exceptions à la validation humaine.

---

## 8. Pipeline IA

### 8.1 Étapes
```
Pièce reçue (portail, e-mail, téléversement cabinet)
  │  hash SHA-256 → doublon exact dans le dossier → avertissement, ajout possible (§9.3)
  ▼
Worker en bac à sable : type réel, antivirus, limites, rasterisation PDF → images
  ▼
Classification : type de document, qualité (lisible / illisible / incomplet)
  ▼
Extraction : champs structurés (schéma imposé)
  ▼
Contrôles déterministes (§8.4)
  ▼
Déduplication et rapprochement (§9)
  ▼
Imputation : règle validée > historique du tiers > IA guidée par le plan du dossier
  ▼
Construction de l'écriture par le moteur (montants issus de l'extraction)
  ▼
Score de confiance calculé + alertes → BROUILLARD, statut proposee_ia
```

### 8.2 Documents v1
| Type | Écriture produite |
|---|---|
| Facture d'achat | Journal AC : charge ou immobilisation, TVA récupérable, fournisseur |
| Facture de vente | Journal VT : client, produit, TVA collectée |
| Reçu / ticket | Journal CA ou trésorerie : charge, TVA si mentionnée, trésorerie |
| Relevé bancaire (PDF, image, CSV) | Mouvements de trésorerie (§9), écritures de banque |
| Relevé mobile money (Wave, Orange Money) | Mouvements de trésorerie, frais de l'opérateur |
| Avis de virement (émis, reçu) | Pièce complémentaire d'un mouvement de trésorerie |
| Note de frais | Journal OD : charges, TVA si récupérable, dette envers le salarié |
| Récapitulatif de paie | Journal PA : écriture de paie (§12) |

Les relevés CSV sont analysés sans IA (profil par banque ou opérateur). Contrôle systématique : solde initial + ∑mouvements = solde final.

### 8.3 Champs extraits
| Type | Champs |
|---|---|
| Facture | émetteur, destinataire, identifiant fiscal, n°, date, échéance, lignes (désignation, quantité, PU, HT, taux TVA), total HT, TVA par taux, TTC, retenues mentionnées, devise, mode de paiement |
| Reçu | commerçant, date, TTC, TVA, nature, moyen de paiement |
| Relevé | établissement, n° de compte, période, soldes, mouvements (date, date de valeur, libellé, montant, sens, solde) |
| Avis de virement | donneur d'ordre, bénéficiaire, montant, date, référence, motif |
| Note de frais | salarié, période, lignes (date, nature, montant, TVA, justificatif joint) |
| Récap. de paie | période, par rubrique : brut, cotisations salariales et patronales par organisme, impôts retenus, avances, net à payer |

### 8.4 Contrôles déterministes
| Contrôle | Règle | Effet si échec |
|---|---|---|
| Arithmétique | ∑lignes = HT ; HT + TVA = TTC (tolérance 1 unité de la devise de tenue) | Bloquant |
| Taux de TVA | Taux ∈ paramètres du pays | Alerte |
| Date | Dans un exercice ouvert, pas dans le futur | Alerte |
| Identifiant fiscal | Format, quand le pack du pays en fournit un sourcé (NINEA au Sénégal ; ADR 0027) | Alerte |
| Devise | ≠ devise de tenue → cours requis | Bloquant |
| Doublon logique | Même émetteur + même n° + même montant | Fusion proposée (§9) |
| Relevé | Solde initial + mouvements = solde final | Bloquant |

### 8.5 Imputation
1. **Règle validée** du dossier (tiers → compte, mot-clé → compte, avec journal et ventilation TVA).
2. **Historique** : écritures validées du même tiers (y compris reprises de l'historique, §18.1), utilisées comme exemples.
3. **IA guidée** : le modèle reçoit l'extraction, les comptes candidats du plan du dossier (filtrés par tronc plausible) et les exemples ; il **choisit parmi les candidats** et renvoie : comptes par ligne, journal, ventilation TVA, justification courte, alertes.

Alertes possibles : `immobilisation_probable` (montant ≥ seuil et bien durable), `cca_probable` (période couverte au-delà de l'exercice), `tva_non_recuperable_possible`, `tiers_nouveau`, `compte_a_creer`, `devise`, `retenue_a_la_source`.

### 8.6 Écritures types (défauts Sénégal, modifiables par dossier)
| Opération | Écriture |
|---|---|
| Achat de marchandises | D 601x · D 4452 / C 401x |
| Achat de matières et fournitures | D 602x/604x/605x · D 4452 / C 401x |
| Transport | D 61x · D 4453 / C 401x |
| Services extérieurs | D 62x/63x · D 4454 / C 401x |
| Immobilisation | D 2xxx · D 4451 / C 481x |
| Vente de marchandises | D 411x / C 701x · C 4431 |
| Prestations de services | D 411x / C 706x · C 4432 |
| Retenue à la source opérée | Ligne au crédit de 447x (compte selon le type de retenue) |
| Règlement fournisseur | D 401x / C 521x (ou 571, ou compte mobile money) |
| Encaissement client | D 521x / C 411x |
| Frais bancaires | D 631x / C 521x |
| Frais d'opérateur mobile money | D 6317 / C 552x |
| Prélèvement de 0,5 % sur paiement marchand reçu (art. 220 ter CGI) | Montant brut au crédit du client ou du produit ; prélèvement au débit d'un compte paramétré (à valider, §26) |
| Virement interne (banque ↔ mobile money ↔ caisse) | Via 585 Virements de fonds |

### 8.7 Score de confiance
Calculé, jamais déclaré par le modèle :

| Composante | Effet |
|---|---|
| Contrôles bloquants tous passés | Requis, sinon niveau « faible » |
| Comptes tous existants | Requis |
| Règle validée appliquée | Fort bonus |
| Imputation identique aux 3 dernières écritures du tiers | Fort bonus |
| Tiers connu | Bonus |
| Aucune alerte | Bonus |
| Qualité d'image | Modulation |

Niveaux : **élevé** (éligible à la validation par lot), **moyen**, **faible**. Seuils calibrés sur les évaluations et révisés à partir du taux de correction observé par niveau.

### 8.8 Règles apprises
- Après 3 corrections identiques (paramètre dédié), une règle est **proposée**.
- Active uniquement après validation par un comptable.
- Suspendue automatiquement si elle est corrigée dans plus de 20 % des applications sur les 30 derniers jours.

### 8.9 Sécurité IA
Contenu des documents transmis comme données délimitées ; sorties validées par schéma ; comptes hors plan rejetés ; montants recalculés ; aucun droit d'écriture hors brouillard ; jeu d'évaluations anti-injection (§22).

### 8.10 Coût IA
Mesuré par pièce et par dossier (jetons, appels). Affiché à l'administrateur du cabinet. Quotas par offre, dépassement facturé à l'unité.

---

## 9. Trésorerie, relevés et déduplication

### 9.1 Comptes de trésorerie
Chaque compte bancaire, portefeuille mobile money et caisse est déclaré avec : compte comptable (sous-compte de 521 pour une banque, de 571 pour une caisse, de **552 « Monnaie électronique – téléphone portable »** pour un portefeuille mobile money (Wave, Orange Money…), un sous-compte par portefeuille — liste officielle des comptes et Guide d'application, chapitre 4, section 4), journal, identifiant (RIB, numéro de portefeuille), devise.

### 9.2 Engagements et mouvements
- **Engagement** : crée une créance ou une dette (facture). Journaux AC, VT, OD.
- **Mouvement de trésorerie** : fait bouger l'argent (ligne de relevé, reçu payé comptant). Journaux de trésorerie.
- Une facture et son règlement = deux écritures légitimes. Un **doublon** = deux documents décrivant le même engagement ou le même mouvement.

### 9.3 Règles de déduplication
| Situation | Règle |
|---|---|
| Même fichier reçu deux fois | Hash identique **dans le même dossier** → **avertissement**, sans blocage : la pièce déjà reçue est affichée ; si l'utilisateur juge les pièces différentes, il peut confirmer l'ajout (choix journalisé). Jamais de comparaison avec un autre dossier |
| Même facture sous deux formes (photo + PDF) | Même émetteur + n° + montant → fusion proposée : une écriture, deux pièces |
| Avis de virement + ligne de relevé | Une seule écriture de trésorerie ; l'avis devient pièce complémentaire |
| Avis de virement reçu avant le relevé | Mouvement « provisoire » ; confirmé au rapprochement avec le relevé, sans nouvelle écriture |
| Reçu + facture d'un achat payé comptant | Écriture d'achat (facture) + écriture de caisse (reçu comme preuve du règlement) — jamais deux achats |
| Virement banque → Wave | Une écriture par relevé, chacune contre 585 ; alerte si 585 ne revient pas à zéro |
| Même relevé importé deux fois | Lignes identiques **dans le même dossier** → **avertissement**, sans blocage : les lignes déjà importées sont affichées ; si l'utilisateur juge les lignes différentes, il peut confirmer leur import (choix journalisé) |

### 9.4 Rapprochement mouvement ↔ engagement
1. Référence de facture présente dans le libellé → **certain**.
2. Même montant + même tiers + date ± 30 jours → **probable**.
3. Montant ± 1 % ou écart égal aux frais de l'opérateur + même tiers → **possible**.
4. Aucun candidat → **à justifier**.

Le rapprochement produit une écriture de règlement **dans le brouillard**, et une proposition de lettrage (§10).

### 9.5 Rapprochement bancaire
- Pointage des lignes de relevé avec les écritures du compte de trésorerie.
- **État de rapprochement** à une date : solde relevé, solde comptable, écritures non pointées de part et d'autre, écart (doit être nul).
- État de rapprochement figé et archivé à chaque fin de mois et à la clôture.

### 9.6 Mouvements à justifier
Tableau par dossier et par période ; demande groupée au client via le portail (§19) ; réponse par pièce ou par texte libre ; une réponse par texte libre est archivée comme **pièce interne** (texte, auteur, date), sur laquelle s'appuie l'écriture que le comptable valide explicitement.

---

## 10. Tiers, lettrage et échéancier

### 10.1 Lettrage
- Sur les comptes lettrables (tiers ; 585 ; comptes d'attente).
- Code de lettrage par compte ; lettrage **total** (solde nul) ou **partiel** (acompte, règlement partiel).
- Lettrage automatique **proposé** : même référence > même montant exact > combinaison de montants (somme de factures = règlement). Validé par l'utilisateur ou appliqué automatiquement selon un paramètre du dossier (désactivé par défaut).
- Délettrage possible tant qu'**aucune des lignes lettrées n'appartient à un exercice clôturé** ; journalisé. Le délettrage est une **rupture en ajout seul**, jamais une suppression. Une erreur de lettrage qui touche un exercice clôturé se corrige par un nouveau lettrage dans l'exercice ouvert.

### 10.2 Échéancier
- Échéance créée à la validation d'une facture (date de la pièce + conditions de paiement du tiers, ou date lue sur la facture).
- Statut calculé depuis le lettrage : ouverte, partiellement réglée, soldée.

### 10.3 Éditions tiers
Balance auxiliaire, grand livre auxiliaire, **balance âgée** (non échu, 0–30, 31–60, 61–90, > 90 jours), relevé de compte d'un tiers (PDF).

---

## 11. TVA

### 11.1 Calcul par période
- TVA collectée = mouvements créditeurs nets de 4431 et 4432 sur la période (comptes 443 de la liste officielle, ADR 0026).
- TVA récupérable = mouvements débiteurs nets de 4451 + 4452 + 4453 + 4454 (+ comptes de régularisation paramétrés).
- TVA due ou crédit = différence, en tenant compte du crédit reporté de la période précédente (4449).
- Détail par taux et par écriture, avec lien vers les pièces.

### 11.2 Liquidation
L'assistant génère l'écriture de liquidation (brouillard, journal OD) :
```
D 4431/4432   TVA collectée
   C 4451/4452/4453/4454   TVA récupérable
   C 4441   TVA due              (ou D 4449 crédit de TVA à reporter)
```
Le paiement suit : D 4441 / C 521x.

### 11.3 Verrouillage
Après validation de la liquidation, la période est **verrouillée** (§4.3). Une pièce de la période arrivée en retard est comptabilisée sur la période ouverte suivante, ou la période est déverrouillée avec motif.

### 11.4 Hors v1
Formulaire officiel et télédéclaration. Sigma Books fournit l'état récapitulatif à reporter.

---

## 12. Paie et notes de frais

### 12.1 Paie
Sigma Books ne calcule pas la paie. Il comptabilise un **récapitulatif de paie** (lu par l'IA ou importé en CSV) :
```
D 661x/663x…  Rémunérations (brut, par rubrique)
D 664x        Charges sociales patronales
   C 422      Personnel, rémunérations dues (net à payer)
   C 431x…    Organismes sociaux (part salariale + patronale)
   C 447x     Impôts retenus sur salaires
   C 421x     Avances et acomptes récupérés
```
Comptes exacts par rubrique paramétrés par le cabinet (table de correspondance rubrique → compte), à valider (§26).

### 12.2 Notes de frais
```
D 6xx         Charges (par nature)
D 445x        TVA récupérable (si justificatif conforme)
   C (compte de dette envers le salarié, paramétré par le cabinet)
```
Si une avance avait été versée : imputation sur 4211/4213. Remboursement : D compte de dette / C trésorerie.

---

## 13. Immobilisations

### 13.1 Registre
Désignation, catégorie, compte d'immobilisation (2xxx), compte d'amortissement (28xx), compte de dotation (681x), date d'acquisition, date de mise en service, valeur d'origine HT, valeur résiduelle, durée, méthode, pièce d'acquisition, localisation, statut (en service, cédée, mise au rebut).

- Création depuis une écriture d'achat portant l'alerte `immobilisation_probable` (pré-remplie), ou manuellement.
- Catégories avec durées et méthodes par défaut paramétrables.

### 13.2 Linéaire
- Annuité = (valeur d'origine − valeur résiduelle) / durée.
- Pro rata temporis en jours à partir de la date de mise en service, et jusqu'à la date de sortie.
- Dernière annuité = solde exact (pas d'arrondi résiduel).

### 13.3 Dégressif
- Taux = taux linéaire × coefficient ; base = valeur nette comptable.
- Pro rata en mois à partir du mois d'acquisition (règle usuelle — à valider).
- Bascule vers le linéaire quand l'annuité linéaire sur la durée restante devient supérieure.
- **Coefficients : paramètre fiscal du pays, à sourcer dans le CGI** ; aucune valeur codée en dur.

### 13.4 Dotations
L'assistant calcule les dotations de l'exercice pour toutes les immobilisations en service et génère une écriture d'inventaire (journal IN, brouillard) : D 681x / C 28xx, ventilée par compte.

### 13.5 Cession
```
1. Dotation complémentaire jusqu'à la date de cession       D 681x / C 28xx
2. Sortie de l'actif                                          D 28xx (amortissements cumulés)
                                                              D 812x (VNC)
                                                                 C 2xxx (valeur d'origine)
3. Prix de cession (toujours, en totalité)                    D 485x (ou trésorerie)
                                                                 C 822x
```
Résultat de cession = 822x − 812x. Les cessions courantes (654/754) sont gérées si la catégorie l'indique.

### 13.6 Mise au rebut
Dotation jusqu'à la date de sortie, puis sortie de l'actif : VNC en 81x, sans produit.

### 13.7 Éditions
Tableau des immobilisations, plan d'amortissement par bien, tableau des dotations, données des notes 3A, 3C et 3D.

---

## 14. Travaux de fin d'exercice

Un **assistant de fin d'exercice** guide le comptable. Chaque étape génère des écritures dans le journal IN (brouillard), avec un état de calcul joint comme pièce.

### 14.1 Stocks (inventaire intermittent)
- Saisie de la valeur du stock final par catégorie (marchandises, matières, fournitures, produits).
```
Annulation du stock initial :   D 603x / C 3x
Constatation du stock final :   D 3x   / C 603x
```
(Pour les stocks de produits : variation en 73x.) Dépréciation de stock si nécessaire (§14.5).

### 14.2 Charges à payer et factures non parvenues
Liste des charges connues non facturées : D 6xx · D 4455 / C 408x (ou 4286 et comptes de dettes sociales et fiscales à payer).

### 14.3 Produits à recevoir et factures à établir
D 4181 / C 7xx · C (compte de TVA sur factures à établir, paramétré).

### 14.4 Charges et produits constatés d'avance
- Proposés à partir des alertes `cca_probable` de l'exercice : D 476 / C 6xx ; D 7xx / C 477.
- Calcul au prorata des jours.

### 14.5 Provisions et dépréciations
Saisie assistée : provisions pour risques et charges (D 691x / C 19x), dépréciations d'actifs (créances, stocks), reprises (79x). Pour les créances : proposition à partir de la balance âgée.

### 14.6 Contre-passation à l'ouverture
Les écritures de régularisation (408, 418, 476, 477, 4286…) sont **contre-passées automatiquement** au premier jour de l'exercice suivant (proposées dans le brouillard de N+1).

### 14.7 Opérations en devises
Réévaluation des créances et dettes en devises au cours de clôture ; écarts de conversion actif/passif ; provision pour perte de change (§6.6, à valider).

### 14.8 Impôt sur le résultat
Saisie assistée du montant de l'impôt (calcul fiscal hors v1) : D 891 / C 441. Contrôle de l'impôt minimum forfaitaire à paramétrer (à sourcer).

---

## 15. Clôture

### 15.1 Liste de contrôle (bloquante)
| Contrôle | Condition |
|---|---|
| Brouillard | Aucune écriture non validée sur l'exercice |
| Balance | Équilibrée |
| Chaîne d'intégrité | Vérifiée sans erreur |
| Rapprochements bancaires | Un état de rapprochement au dernier jour de l'exercice pour chaque compte de trésorerie, écart nul |
| Comptes de virements internes | 585 soldé |
| Comptes d'attente | Soldés (comptes d'attente désignés par le cabinet, par ex. sous-comptes de 471) |
| TVA | Toutes les périodes liquidées |
| Immobilisations | Dotations de l'exercice validées |
| Fin d'exercice | Étapes de l'assistant toutes « faites » ou « sans objet » (avec justification) |
| États financiers | Bilan équilibré (actif = passif) ; résultat du Bilan = résultat du Compte de résultat ; TFT : trésorerie de clôture = trésorerie du Bilan |
| Notes annexes | Toutes les notes applicables renseignées |

### 15.2 Clôture
- Action réservée au rôle habilité, avec ré-authentification et confirmation explicite (« irréversible »).
- Effets : exercice `cloture`, périodes `cloturee`, horodatage externe du hash de tête, archivage des états financiers (PDF + Excel + FEC de l'exercice + hash), génération des à-nouveaux.

### 15.3 À-nouveaux
- Journal AN de N+1 : reprise des soldes des comptes de **bilan** (classes 1 à 5), détaillés par tiers pour les comptes auxiliaires (les lettrages ouverts restent rapprochables).
- Résultat de l'exercice repris sur le compte 131 (bénéfice) ou 139 (perte), ou 130 « résultat en instance d'affectation » selon le paramètre du dossier (à valider, §26).
- Les à-nouveaux sont générés et validés automatiquement : avec la reprise d'historique d'un dossier existant (§7.4, §18.1), c'est l'une des **deux exceptions** à la validation humaine, car ce sont des reprises mécaniques de données arrêtées (exercice clôturé et vérifié pour les à-nouveaux ; balance d'ouverture et historique repris pour la reprise).

### 15.4 Erreur découverte après clôture
Pas de réouverture. Correction dans l'exercice en cours (écriture sur exercice antérieur, mention en annexe).

---

## 16. Répartition du résultat

Assistant déclenché après l'assemblée générale (date de l'AGO obligatoire).

### 16.1 Bénéfice
1. **Données** : résultat net (131), report à nouveau antérieur (121 créditeur ou 129 débiteur), capital, réserve légale existante (111).
2. **Réserve légale** (sociétés concernées par la forme juridique) : dotation minimale = 10 % du **bénéfice diminué des pertes antérieures**, jusqu'à ce que la réserve atteigne 20 % du capital (AUSCGIE — référence d'article à vérifier, §26).
3. **Bénéfice distribuable** = bénéfice − pertes antérieures − dotation à la réserve légale + report à nouveau créditeur antérieur.
4. Affectations saisies : réserves statutaires (112), autres réserves dont facultatives (118), dividendes (465), report à nouveau (121), autres (tiers créditeur paramétré).
5. Contrôle : ∑affectations = résultat + report à nouveau antérieur ; dotation légale ≥ minimum.

```
D 131   Résultat net : bénéfice
D 121   Report à nouveau créditeur (antérieur, si affecté)
   C 111   Réserve légale
   C 112   Réserves statutaires
   C 118   Autres réserves
   C 465   Associés, dividendes à payer
   C 121   Report à nouveau créditeur
```

### 16.2 Perte
Par défaut : D 129 / C 139. Toute imputation sur des réserves est un choix explicite saisi dans l'assistant (décision de l'AG).

### 16.3 Note 31
Données de la répartition reprises dans la note correspondante.

---

## 17. États financiers et éditions

### 17.1 Éditions courantes
Journaux, grand livre (général et auxiliaire), balance générale (6 colonnes, AUDCIF art. 19 : solde à l'ouverture de l'exercice, à-nouveaux compris ; mouvements depuis l'ouverture ; solde à la date — chacun débiteur et créditeur), balances de travail en 2, 4 ou 8 colonnes, balance auxiliaire, balance âgée, centralisateur des journaux, état de rapprochement, tableau des immobilisations, état de TVA.

Chaque édition : filtres (période, comptes, journaux, tiers), mode « provisoire » (avec brouillard) ou « définitif » (validé seulement), export PDF et Excel.

### 17.2 États financiers SYSCOHADA (Système Normal)
- **Bilan** : actif (brut, amortissements et dépréciations, net, net N-1) et passif (net, net N-1), postes AD à BZ et CA à DZ.
- **Compte de résultat** : postes TA à XI, soldes XA à XI, N et N-1.
- **Tableau des flux de trésorerie** : postes ZA à ZH, méthode CAFG.
- **Notes annexes** : liste officielle, chaque note marquée applicable / non applicable ; notes calculées automatiquement depuis les écritures et le registre des immobilisations ; notes narratives saisies.
- Page de garde et fiche d'identification.

### 17.3 Moteur de correspondance
- Les états sont décrits par des **fichiers de correspondance versionnés** (poste → liste de troncs de comptes, sens du solde, colonne). Aucune correspondance n'est codée en dur.
- Un compte à solde inversé est reclassé selon les règles des tableaux de correspondance officiels (ex. banque créditrice au passif).
- Source : tableaux de correspondance AUDCIF du Bilan et du Compte de résultat (dossier `syscohada/` du projet).

### 17.4 CAFG
Conformément au Guide d'application (§4.2.3.2) :
```
CAFG = EBE (XD)
       + valeurs comptables des cessions courantes (654)
       − produits des cessions courantes (754)
       + résultat financier (XF)
       + autres produits HAO (TO)
       − autres charges HAO (RP)
       − participation des travailleurs (RQ)
       − impôts sur le résultat (RS)
```
Test de non-régression : l'exemple chiffré du Guide (CAFG N = 241 773 904) doit être reproduit exactement.

### 17.5 Contrôles de cohérence affichés
Actif = passif ; résultat Bilan = résultat CdR ; trésorerie TFT = trésorerie Bilan ; total des notes = postes correspondants.

### 17.6 Production
PDF générés avec Typst sur des modèles fidèles aux présentations officielles ; Excel avec formules de totalisation ; archivage horodaté à la clôture.

---

## 18. Migration, interopérabilité et réversibilité

### 18.1 Reprise de données (entrée d'un dossier existant)
| Source | Contenu repris |
|---|---|
| Plan de comptes du logiciel d'origine | Comptes et sous-comptes, avec rattachement au tronc SYSCOHADA (proposé automatiquement, validé par le comptable) |
| Fichier des tiers | Clients, fournisseurs, comptes auxiliaires |
| Balance d'ouverture | À-nouveaux de l'exercice de démarrage, détaillés par tiers |
| FEC d'exercices antérieurs (optionnel) | Historique en **lecture seule** (pour les comparatifs N-1 et l'apprentissage de l'imputation) |
| Registre des immobilisations | Biens, cumul des amortissements à la date de reprise |

Un rapport de reprise liste les anomalies (comptes sans tronc, balance déséquilibrée, tiers en double).

### 18.2 Export FEC
Export de tout ou partie d'un exercice au format FEC (18 colonnes), à tout moment. Sert aussi à l'audit et à la réversibilité.

### 18.3 Profils d'export et d'import
Moteur de profils déclaratifs (séparateur, encodage, format de date, représentation des montants, longueur des comptes, colonnes) avec préréglages : FEC, Sage 100 (modèle d'import paramétrable), Odoo, Excel/CSV générique ; assistant de création de profil à partir d'un fichier exemple avec test aller-retour.

### 18.4 Réversibilité
À la résiliation : export complet (FEC de tous les exercices, pièces, registre des immobilisations, états archivés, chaîne d'intégrité et outil de vérification), puis effacement cryptographique (Fondations §3.7).

---

## 19. Portail client

| Fonction | Détail |
|---|---|
| Dépôt de pièces | Photo (recadrage, redressement), PDF, plusieurs pages ; file d'envoi hors ligne |
| Relevés et fichiers de données | Le client dépose un relevé (banque, Wave, Orange Money) ou une liste en CSV, XLSX ou tout autre format pris en charge par les profils d'import (§18.3), ou en PDF ou image. Tout fichier déposé est traité dans le bac à sable (Fondations §3.8) et ne produit que des propositions et du brouillard, jamais une écriture validée : le cabinet valide |
| E-mail de dépôt | Adresse unique par dossier |
| Demandes du cabinet | Mouvements à justifier, questions ; réponse par pièce ou texte |
| Suivi | Pièces envoyées, acceptées, refusées (motif) |
| Indicateurs (option activée par le cabinet) | Trésorerie, chiffre d'affaires, créances et dettes échues |

Le client ne voit jamais les écritures. Conception pour téléphones Android d'entrée de gamme et connexion intermittente.

---

## 20. Rôles et droits

Politiques Cedar, refus par défaut. Rôles par défaut (un cabinet peut créer des rôles dérivés, jamais plus larges que le rôle administrateur) :

| Action | Admin cabinet | Valideur | Collaborateur | Auditeur | Client |
|---|---|---|---|---|---|
| Gérer cabinet, utilisateurs, facturation | ✅ | ❌ | ❌ | ❌ | ❌ |
| Créer un dossier, reprise de données | ✅ | ✅ | ❌ | ❌ | ❌ |
| Paramétrer plan, journaux, fiscalité | ✅ | ✅ | ❌ | ❌ | ❌ |
| Déposer des pièces | ✅ | ✅ | ✅ | ❌ | ✅ (ses dossiers) |
| Saisir, corriger dans le brouillard | ✅ | ✅ | ✅ | ❌ | ❌ |
| Valider une écriture | ✅ | ✅ | ⚙️ selon délégation | ❌ | ❌ |
| Validation par lot | ✅ | ✅ | ❌ | ❌ | ❌ |
| Contre-passer | ✅ | ✅ | ❌ | ❌ | ❌ |
| Lettrer / délettrer | ✅ | ✅ | ✅ | ❌ | ❌ |
| Consulter les tiers, la trésorerie et leurs éditions (balance âgée, grand livre et balance auxiliaires) | ✅ | ✅ | ✅ | ✅ | ❌ |
| Consulter les coordonnées bancaires des tiers | ✅ | ✅ | ✅ | ❌ | ❌ |
| Créer, modifier, archiver un tiers ; réviser une échéance | ✅ | ✅ | ✅ | ❌ | ❌ |
| Paramétrer les conditions de règlement, les comptes de trésorerie, les profils d'import de relevés, les règles de lettrage | ✅ | ✅ | ❌ | ❌ | ❌ |
| Déposer ou importer un relevé, arrêter la caisse, pointer ou rompre un pointage, proposer un prélèvement | ✅ | ✅ | ✅ | ❌ | ❌ |
| Figer un état de rapprochement | ✅ | ✅ | ❌ | ❌ | ❌ |
| Fusionner des tiers, rompre une fusion, anonymiser un tiers (ré-authentification) | ✅ | ❌ | ❌ | ❌ | ❌ |
| Libérer une pièce mise en quarantaine par l'antivirus (ré-authentification ; la pièce devient téléchargeable, jamais lue par l'IA) | ✅ | ❌ | ❌ | ❌ | ❌ |
| Activer une règle apprise | ✅ | ✅ | ❌ | ❌ | ❌ |
| Liquider la TVA, verrouiller une période | ✅ | ✅ | ❌ | ❌ | ❌ |
| Déverrouiller une période | ✅ | ❌ | ❌ | ❌ | ❌ |
| Travaux de fin d'exercice | ✅ | ✅ | ✅ (brouillard) | ❌ | ❌ |
| Clôturer un exercice | ✅ | ✅ | ❌ | ❌ | ❌ |
| Consulter éditions et états | ✅ | ✅ | ✅ | ✅ | ❌ |
| Vérifier l'intégrité, consulter l'audit | ✅ | ✅ | ❌ | ✅ | ❌ |
| Exporter (FEC, profils) | ✅ | ✅ | ❌ | ✅ | ❌ |
| Répondre aux demandes | ❌ | ❌ | ❌ | ❌ | ✅ |
| Déposer un fichier de relevé ou de données depuis le portail (traité en bac à sable, sans effet comptable direct) | ❌ | ❌ | ❌ | ❌ | ✅ (ses dossiers) |
| Lire ses pièces envoyées et leur suivi (acceptée, refusée, motif) | ❌ | ❌ | ❌ | ❌ | ✅ (ses dossiers) |
| Consulter les indicateurs du portail (option activée par le cabinet) | ❌ | ❌ | ❌ | ❌ | ✅ (ses dossiers) |

Les trois dernières lignes décrivent la vue du client sur le portail (§19) ; les rôles du cabinet voient les mêmes pièces et leur traitement par leurs propres écrans. La ligne « Déposer ou importer un relevé… » reste réservée aux rôles internes : le client ne fait qu'un dépôt, que le cabinet traite et valide.

Séparation des tâches paramétrable : interdire qu'un utilisateur valide une écriture qu'il a lui-même saisie.

---

## 21. Exigences de sécurité produit

Le détail est dans les Fondations (§3). Exigences visibles côté produit :
- Passkeys ou TOTP obligatoires pour tous les rôles cabinet ; ré-authentification pour validation par lot, clôture, déverrouillage, export complet, modification des droits, fusion de tiers, rupture de fusion, anonymisation d'un tiers et libération d'une pièce mise en quarantaine.
- Journal d'audit consultable (qui, quoi, quand, avant/après), exportable, chaîné.
- Écran Intégrité (§6.4).
- Sessions actives visibles et révocables par l'utilisateur et l'administrateur.
- Alertes de sécurité à l'administrateur : nouvelle connexion, export complet, changement de droits.
- Chaque requête de l'interface est autorisée côté serveur ; l'interface ne fait que masquer.

---

## 22. Évaluations et tests de conformité

### 22.1 Tests comptables (bloquants)
- **Tests de propriétés** du moteur : toute suite d'écritures valides produit une balance équilibrée ; une contre-passation annule exactement ; les à-nouveaux reproduisent la balance de clôture des comptes de bilan ; le lettrage total solde le compte du tiers.
- **Cas de référence** : exemples chiffrés du Guide d'application AUDCIF (états financiers, TFT, CAFG) reproduits exactement.
- **Scénarios portés** des suites de tests de projets open source (Fondations §6), avec attribution.
- Amortissements : linéaire, dégressif avec bascule, pro rata, cession, rebut.

### 22.2 Évaluations IA (seuils de mise en production)
| Domaine | Métrique | Seuil |
|---|---|---|
| Extraction | Champs corrects | ≥ 95 % |
| Extraction | Montants corrects | ≥ 98 % |
| Imputation | Compte correct au tronc | ≥ 85 % |
| Imputation | Ventilation TVA correcte | ≥ 95 % |
| Imputation | Journal correct | ≥ 95 % |
| Équilibre | Écritures équilibrées | 100 % |
| Déduplication | Doublons non détectés | ≤ 1 % |
| Déduplication | Fusions à tort | ≤ 2 % |
| Sécurité | Injections sans effet | ≥ 99 % |
| Confiance | Taux de correction au niveau « élevé » | ≤ 3 % |

Toute modification de prompt, de modèle ou de règle relance la suite ; une régression bloque la mise en production. Les jeux de données réels restent privés (Fondations §7).

---

## 23. Modèle de données (entités principales)

```
Cabinet, Utilisateur, Appartenance(utilisateur, cabinet, rôle), AccesDossier, Passkey, Session

Dossier            ── forme juridique, pays, devise de tenue et échelle, fuseau, langue,
                      identifiants légaux (type du pack pays, valeur), paramètres
Exercice           ── dates, statut, hash de clôture
Periode            ── mois, statut, verrouillée_par, motif
ParametresFiscaux  ── pays, version, contenu
Compte             ── numéro, libellé, tronc, classe, nature, sens, collectif, lettrable, actif
Journal            ── code, libellé, type, compte de trésorerie associé, séquence
Tiers              ── identité, type, compte collectif, compte auxiliaire, conditions
CompteTresorerie   ── type, identifiant, compte, journal, devise
CoursDevise        ── devise, date, cours

Piece              ── sha256, stockage, source, type, qualité, statut
Extraction         ── pièce, version du modèle, données, contrôles, coût
MouvementTresorerie── compte, date, montant, sens, libellé, statut, empreinte

Ecriture           ── dossier, exercice, journal, date, n° définitif, libellé, statut,
                      origine (ia/manuel/import/modèle/abonnement/inventaire/an/liquidation),
                      confiance, alertes, origine_id (lien de la contre-passation vers l'origine), hash, hash_precedent,
                      validée_par, validée_le, version paramètres
LigneEcriture      ── compte, tiers, libellé, débit, crédit, devise, montant devise, cours
PieceEcriture      ── pièce, écriture, rôle                       (N-N)
Lettrage           ── compte, code, lignes, total/partiel, date
Echeance           ── ligne d'origine, date, montant, statut
Rapprochement      ── mouvement, écriture, niveau, statut
EtatRapprochement  ── compte de trésorerie, date, soldes, éléments non pointés, figé

Immobilisation, LigneAmortissement, Cession
TravailFinExercice ── exercice, étape, statut, écritures générées, justification
RepartitionResultat
DeclarationTVA     ── période, montants, écriture de liquidation, statut
NoteAnnexe         ── exercice, code, applicable, contenu calculé, texte
ArchiveEtats       ── exercice, fichiers, hashes, horodatage

ModeleEcriture, Abonnement, RegleImputation, Correction
ProfilImportExport, LotExport
DemandeClient
JournalAudit       ── append-only, chaîné
HorodatageExterne  ── dossier, hash, jeton RFC 3161, date
```

Montants : décimal exact (`NUMERIC` en base, `rust_decimal` dans le moteur), jamais de flottant.

---

## 24. Plan de développement

Lots séquencés selon les dépendances. Durées indicatives pour une petite équipe assistée d'agents de code ; plusieurs lots peuvent avancer en parallèle une fois le noyau stable.

| Lot | Contenu | Durée | Critère de fin |
|---|---|---|---|
| **L0 — Fondations** | Dépôt GitHub public, CI sécurisée, ADR, modèle de menaces, SECURITY.md, CLA, workspace Rust, PostgreSQL, squelette SvelteKit | 2 sem. | Pipeline CI vert avec tous les contrôles des Fondations §8 |
| **L1 — Noyau comptable** | Référentiel SYSCOHADA, écritures, brouillard/validation, numérotation, périodes, exercices, contre-passation, chaîne de hachage, balance, grand livre, journaux | 6 sem. | Tests de propriétés + outil de vérification d'intégrité |
| **L2 — Socle applicatif** | Passkeys, sessions, Cedar, RLS, audit, multi-tenant, saisie manuelle, éditions de base (chiffrement des disques serveurs : exigence de déploiement ; chiffrement par cabinet : option future, ADR 0013) | 5 sem. | Tests d'isolation entre tenants ; premier dossier tenu à la main de bout en bout |
| **L3 — Tiers et trésorerie** | Tiers, lettrage, échéancier, balance âgée, comptes de trésorerie, import de relevés (CSV), rapprochement bancaire | 5 sem. | État de rapprochement à écart nul sur jeu de test |
| **L4 — IA et portail** | Worker en bac à sable, pipeline IA, déduplication, file de validation, règles apprises, portail client, évaluations | 7 sem. | Seuils du §22.2 atteints |
| **L5 — TVA, paie, notes de frais** | Calcul et liquidation de TVA, verrouillage, paie depuis récapitulatif, notes de frais, modèles et abonnements | 3 sem. | Scénarios TVA sur 12 mois |
| **L6 — Fin d'exercice et clôture** | Immobilisations, assistant de fin d'exercice, devises, clôture, à-nouveaux, répartition du résultat | 6 sem. | Exercice complet clôturé sur jeu de test, à-nouveaux conformes à la balance de clôture, erreur découverte après clôture corrigée dans l'exercice suivant (§15.4) |
| **L7 — États financiers** | Moteur de correspondance, Bilan, CdR, TFT, notes, PDF Typst, Excel, archivage | 5 sem. | Exemples du Guide AUDCIF reproduits exactement |
| **L8 — Interopérabilité** | Reprise de données, FEC import/export, profils et préréglages, réversibilité | 3 sem. | Aller-retour FEC sans perte |
| **L9 — Durcissement** | Pentest externe, bug bounty AarMe, performance, documentation utilisateur, sauvegarde/restauration testée | 4 sem. | Aucune vulnérabilité critique ou haute ouverte |

Total séquentiel : ~46 semaines. Avec parallélisation (L3, L5 et L8 en parallèle de L4 ; L7 en parallèle de L6) : **environ 30 à 34 semaines**.

---

## 25. Après la v1

| Horizon | Contenu |
|---|---|
| v1.1 | Connecteurs API (Odoo, ERPNext, Dolibarr, Tryton) ; dépôt par WhatsApp ; Système Minimal de Trésorerie |
| v1.2 | Paramètres fiscaux et formalités de la Côte d'Ivoire, puis des autres pays UEMOA ; analytique légère |
| v2 | Télédéclaration (si les portails le permettent) ; trésorerie prévisionnelle ; offre directe aux TPE avec relecture par un cabinet partenaire |

---

## 26. Points à faire valider par un expert-comptable

Ces points touchent à l'exactitude comptable et fiscale. Ils doivent être confirmés avant la mise en production du lot concerné ; les valeurs restent des paramètres, jamais du code en dur.

| # | Point | Lot |
|---|---|---|
| 1 | Moment du caractère définitif : validation (choix retenu) ou clôture de période | L1 |
| 2 | Comptabilisation du prélèvement de 0,5 % sur paiements marchands (art. 220 ter CGI) et de la taxe sur les transferts d'argent (art. 395 s.) | L3 |
| 3 | Taux réduits et exonérations de TVA ; types, taux et comptes des retenues à la source (CGI Sénégal) | L5 |
| 4 | Comptes de paie par rubrique ; compte de dette des notes de frais | L5 |
| 5 | Coefficients et règles de pro rata du dégressif (CGI Sénégal) | L6 |
| 6 | Comptes d'écarts de change et de conversion ; provision pour perte de change. Écarts de change au règlement d'une créance ou d'une dette commerciale : **656 (perte) / 756 (gain)**, tranché le 2026-12-14 d'après le Guide d'application (p. PDF 200-202), qui prime car il est explicite ; Odoo met 776 / 676 par défaut mais son plan contient aussi 656 / 756 (`l10n_syscohada/models/template_syscohada.py:25-26`, `account.account-syscohada.csv:841,986`) ; Tryton `account_syscohada` ne désigne que le plan ; 676 / 776 pour les écarts financiers ; **à confirmer par l'expert-comptable**. **Reste ouvert** : écarts de conversion 478 / 479 et provision pour perte de change | L6 |
| 7 | Compte de reprise du résultat à l'ouverture (130, 131/139) | L6 |
| 8 | Référence d'article et champ d'application de la réserve légale (AUSCGIE) | L6 |
| 9 | ~~Durée minimale et maximale d'un premier exercice~~ **Tranché** par le texte (AUDCIF art. 7, JO OHADA du 15/02/2017, p. 15) : voir §4.2 | L1 |
| 10 | Impôt minimum forfaitaire et modalités de l'impôt sur le résultat | L6 |
| 11 | Reclassements des soldes inversés selon les tableaux de correspondance | L7 |
| 12 | ~~Forme de la correction d'erreur : contre-passation par inversion du débit et du crédit (choix retenu) ou « inscription en négatif des éléments erronés » (AUDCIF art. 20, p. PDF 23)~~ **Contre-passation miroir retenue par l'ADR 0021 ; la forme exacte (inversion du sens plutôt qu'inscription en négatif) reste à confirmer par l'expert-comptable** | L1 |
| 13 | Colonnes des balances de travail en 2, 4 et 8 colonnes (la balance générale à 6 colonnes suit l'AUDCIF art. 19) | L1 |
| 14 | Sens normal des comptes (règle du chiffre 9, AUDCIF p. PDF 216-217) et incohérence 5261/5265 entre la fiche du compte 52 (p. PDF 416) et la liste officielle | L1 |
| 15 | Clôture informatique (AUDCIF art. 22 3°) : lecture du délai pour une période mensuelle (3 mois après la période, retenu, ou fin du trimestre civil suivant) ; échéance de la dernière période alignée sur l'arrêté des comptes (art. 23) pour les écritures d'inventaire. Le dépassement de l'échéance est désormais un avertissement et le délai un paramètre (ADR 0029, point 1) ; la lecture du délai reste à valider | L1 |

---

*Sigma Books — Spécification fonctionnelle v1.0 — Logiciel comptable SYSCOHADA complet, piloté par l'IA — Novembre 2026*
