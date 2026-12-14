# 0040 — Déduplication : quatre couches dans le dossier, règle d'unicité, fusion proposée jamais imposée, aucun canal de fuite

- **Statut :** proposée
- **Date :** 2026-12-08

## Contexte
Spec §9.3 : un **doublon** est la même facture sous deux formes, le même fichier reçu deux fois, un avis de virement et sa ligne de relevé… Le cloisonnement (spec §2 principe 12, ADR 0015, menace F3.5) interdit toute comparaison **hors du dossier**. L'ADR 0015 livre la **couche 1** (empreinte SHA-256 du fichier dans le dossier : avertissement, ajout confirmé journalisé) ; l'ADR 0034 point 7 livre les doublons de **lignes de relevé**. L4 ajoute le doublon **logique** et les rapprochements entre documents (couches 2 à 4). Cet ADR ne livre pas de code.

**Ce que font les moteurs de référence** (lu le 2026-12-08) — **convergence** d'Odoo et de Tryton, donc Sigma fait pareil :
- **Avertissement, jamais un blocage** : Odoo affiche les `duplicated_ref_ids` en bandeau (`addons/account/models/account_move.py:2099-2205`, `views/account_move_views.xml:803-815`) ; Tryton lève un `res.user.warning` que l'utilisateur peut passer outre (`modules/account_invoice/invoice.py:2198-2224`), **appelé à la validation et à la comptabilisation** (`:2040`, `:2106`).
- **Dans la société seule** (ici : le dossier) : Odoo `account_move.py:2184` (`move.company_id = duplicate_move.company_id`) ; Tryton `invoice.py:2236` (`('company', '=', …)`).
- **Même tiers** : Tryton l'exige (`:2238`) ; Odoo aussi, sauf un brouillon **sans partenaire**, comparé aux brouillons de même nature (`account_move.py:2190-2191`). OCA apparie d'abord le tiers puis cherche le numéro, sans casse (`edi/account_invoice_import/wizard/account_invoice_import.py:762-815`, `:929-936`).
- **Critères** : Tryton : même tiers, même **référence**, même type, **fenêtre de ± 60 jours** sur la date, rien si la facture n'a pas de référence, **montant non comparé** (`invoice.py:2226-2250`) ; Odoo : même type, même devise, même tiers, et soit même référence, soit **même montant et même date** (`account_move.py:2160-2176`).
- **Ce qui est écarté** : Odoo propose un bouton qui **supprime** les doublons (`action_delete_duplicates`, `account_move.py:6467-6469`) : **non repris** (une pièce ne s'efface jamais, ADR 0015) ; la recherche d'Odoo, de Tryton et d'OCA est **exacte** (référence, montant, date), sans empreinte perceptuelle ni vecteur ; seul Midday (étude, non portable) stocke des **vecteurs**, mais pour des étiquettes de documents et des catégories de transactions (`packages/db/src/schema.ts:308-314`, `:325-332`, `vector({ dimensions: 768 })`), pas pour les doublons : l'exclusion de l'empreinte perceptuelle et des vecteurs est un **choix Sigma**, **hors lot**.

## Décision

### 1. Quatre couches, toutes dans le dossier
1. **Fichier** (livré, ADR 0015) : SHA-256 identique dans le dossier : avertissement ; l'ajout confirmé est journalisé.
2. **Doublon logique** : mêmes **émetteur normalisé**, **numéro normalisé** et **montant** (règle du point 2), comparés aux **extractions** du dossier et aux factures **déjà comptabilisées** (extractions liées à une écriture validée par les liens de pièces) ; résultat : **fusion proposée** (spec §9.3 : une écriture, deux pièces).
3. **Avis de virement, ligne de relevé et facture** (spec §9.4 : certain, probable, possible, à justifier) : un avis de virement et la ligne de relevé qu'il décrit = **une seule écriture de trésorerie** ; l'avis arrivé **avant** le relevé produit un **mouvement provisoire** (brouillon d'origine `ia`, alerte `mouvement_provisoire`), confirmé au rapprochement **sans nouvelle écriture** (ADR du rapprochement, PR 12b).
4. **Reçu d'un achat déjà facturé** : écriture d'achat (facture) + écriture de caisse (reçu comme preuve du règlement), **jamais deux achats**.

### 2. Règle d'unicité du doublon logique (choix Sigma encadré par les moteurs)
- **Émetteur normalisé** : l'identifiant légal lu sur le document **si le paquet du pays en définit le type** (ADR 0027, 0031), sinon le nom **sans casse, sans accents ni ponctuation, espaces réduits** ; l'émetteur est **rapproché d'un tiers connu** du dossier d'abord (précédent OCA : tiers apparié **avant** la recherche).
- **Numéro normalisé** : sans casse (OCA : `=ilike`), espaces et séparateurs retirés. **Montant** : TTC, **à l'échelle de la devise** du document (ADR 0027), en décimal exact. Même devise exigée (Odoo, Tryton).
- **Tiers inconnu** : un émetteur sans tiers connu est un doublon logique **possible** sur le seul couple numéro + montant (Odoo `:2190-2191`, exception du brouillon sans partenaire ; spec §9.3 : même émetteur). **Fenêtre de dates** facultative, **paramètre du dossier**, absente par défaut (Tryton : ± 60 jours ; `invoice.py:2234`, `:2239-2246`) ; sans numéro lisible, pas de doublon logique par numéro (Tryton `:2229`), seulement la couche 3.
- **Plus large que Tryton** (le montant est comparé et la date facultative), **plus étroit qu'Odoo** (le numéro est exigé). La règle est **symétrique** et **indépendante de l'ordre de traitement** ; elle est testée par propriétés.
- **Nature de pièce** (amendement L4-40, 2026-12-14 ; plan L4, section « Avoirs », D5) : la clé porte aussi la **nature de pièce** (facture ou avoir), en plus du sens (achat ou vente). Une facture et son avoir de mêmes émetteur, numéro et montant ne sont **pas** un doublon ; deux avoirs identiques le restent. Sources lues : Odoo `account_move.py:2187` (même `move_type` exigé ; `in_refund` est distinct de `in_invoice`, `:59-67`) et OCA `account_invoice_import.py:769` (filtre sur le type) convergent ; Tryton ne le peut pas (l'avoir y a le **même** `type`, `invoice.py:2237`). Le montant d'un avoir est **positif** (D1), comme celui d'une facture.

### 3. Résultat : une proposition, une décision humaine journalisée
- Table **`doublon_piece`** (ajout seul, RLS par cabinet et dossier, clés composites) : paire de pièces (ordre canonique, donc unique), **couche**, **motif** (code), **proposition** (`fusion`, `lien`) ; la **décision** humaine (`fusion`, `lien`, `distinct`) est **une ligne de plus**, avec son auteur, son horodatage et le motif (jamais un texte copié d'un document). L'IA n'écrit que la **proposition** (ADR 0037) ; la décision est un acte du cabinet (administrateur, valideur ou collaborateur).
- **Fusion** = la seconde pièce devient **pièce complémentaire** de l'écriture de la première (lien du brouillon, spec §6.5) ; le brouillon éventuellement créé pour la seconde est **rejeté** par le cabinet. **Aucune pièce n'est supprimée** (WORM) ; **lien** = relation lue sans modification des écritures ; **distinct** = mémorisé pour ne pas reproposer la paire.
- **Écriture déjà validée** (C3) : l'ADR 0015 verrouille le lien aux pièces dès la validation et le fait entrer dans le contenu haché ; l'avis est donc joint à l'écriture **tant qu'elle est au brouillard** ; ensuite la relation se **lit** par `doublon_piece` et le **pointage** de L3 relie la ligne de relevé à l'écriture existante, **sans nouvelle écriture** ni format haché modifié.
- **Où l'avertissement apparaît** : sur l'écran du brouillon et dans la **file de validation** (non bloquant). **Seul Tryton le revérifie à la validation** (`invoice.py:2040`, `:2106`) ; Odoo ne le revérifie pas : il affiche un **bandeau** (`views/account_move_views.xml:803-815`) et **suspend la comptabilisation automatique** (`account_move.py:5987`). Sigma **ne le répète pas dans `validation.rs`** (le plan interdit de toucher le chemin des écritures validées) : écart avec Tryton seul, **signalé** au mainteneur, à rouvrir s'il le demande (revue `core`).

### 4. Cloisonnement : aucun canal de fuite (F3.5, IA7)
Toute requête de déduplication porte `cabinet_id` **et** `dossier_id` (RLS forcée, index commençant par le dossier) ; **aucun index, aucune empreinte comparable entre dossiers** (l'empreinte logique éventuelle prend l'identifiant du dossier en entrée) ; la réponse et son délai **ne dépendent pas** du contenu d'un autre dossier ; deux dépôts concurrents du même fichier n'ajoutent pas deux pièces (verrou sur l'empreinte du dossier). Aucune comparaison entre cabinets même s'ils sont **un même client** : Odoo et Tryton cloisonnent par société, Sigma par dossier.

### 5. Performance
Requête sur index ; objectif de départ **moins de 200 ms par pièce** sur un jeu de 10 000 pièces et 50 000 extractions, **à confirmer par la mesure** (PR 10).

## Conséquences
- PR 6b (`compta-core` : règle d'unicité, normalisation), PR 10 (migrations `0630`–`0639`, couches 1 à 4, isolation et uniformité des réponses), PR 12b (couche 3 et mouvement provisoire).
- Évaluation (ADR 0043) : « doublons non détectés ≤ 1 % » et « fusions à tort ≤ 2 % » sur des paires **presque identiques** (numéros voisins, montants proches).
- Aucune suppression : un doublon confirmé encombre moins qu'une pièce perdue ; la purge relève de la résiliation (ADR 0013).

## Alternatives écartées
- **Supprimer le doublon** (Odoo `:6467-6469`) : contraire au WORM et à la règle 5.
- **Bloquer le doublon** : aucun moteur ne bloque (Odoo bandeau, Tryton avertissement) ; spec §9.3.
- **Empreinte perceptuelle ou vecteurs** : aucun consensus ni source ; coût et risque de canal de fuite.
- **Doublon sur l'empreinte globale** (OCA `unique(unique_import_id)` est global à la base, `account_statement_import_base`, cité par l'ADR 0034) : canal de fuite entre cabinets.
