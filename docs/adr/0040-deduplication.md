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
Requête sur index ; objectif de départ **moins de 200 ms par pièce** sur un jeu de 10 000 pièces et 50 000 extractions, **à confirmer par la mesure** (PR 10a).

## Conséquences
- PR 6b (`compta-core` : règle d'unicité, normalisation), PR 10a (migrations `0630`–`0633`, couches 1 et 2, isolation et uniformité des réponses), puis PR 12b (couche 3 et mouvement provisoire), puis PR 10b (migrations `0634`–`0639`, décisions humaines, fusion, couche 4 : le reçu est une extraction, sans dépendance à la 12b ; la 10b suit la 12b parce que les décisions portent aussi sur les paires de la couche 3).
- Évaluation (ADR 0043) : « doublons non détectés ≤ 1 % » et « fusions à tort ≤ 2 % » sur des paires **presque identiques** (numéros voisins, montants proches).
- Aucune suppression : un doublon confirmé encombre moins qu'une pièce perdue ; la purge relève de la résiliation (ADR 0013).

## Alternatives écartées
- **Supprimer le doublon** (Odoo `:6467-6469`) : contraire au WORM et à la règle 5.
- **Bloquer le doublon** : aucun moteur ne bloque (Odoo bandeau, Tryton avertissement) ; spec §9.3.
- **Empreinte perceptuelle ou vecteurs** : aucun consensus ni source ; coût et risque de canal de fuite.
- **Doublon sur l'empreinte globale** (OCA `unique(unique_import_id)` est global à la base, `account_statement_import_base`, cité par l'ADR 0034) : canal de fuite entre cabinets.

## Amendement du 2026-12-21 (PR 10a : stockage des propositions et couche 2)
La PR 10 est livrée en deux PR (la plage `0630`–`0639` reste celle de la PR 10), **dans cet ordre** :
**10a** (cet amendement : table `doublon_piece`, couche 2 dans le pipeline, isolation), puis la **12b**
(couche 3, avis de virement), puis **10b** (décisions humaines, fusion, couche 4). Le plan du lot
(`L4.md`) est corrigé en conséquence : la 10b dépend de la 12b, qui dépend de la 10a.

- **Moteurs relus le 2026-12-21** (le texte de l'ADR ci-dessus reste exact ; deux précisions). *OCA* :
  le doublon **écarte l'import** avec un avertissement (`account_invoice_import.py:797-816`, `continue` à la ligne 816),
  il ne propose rien ; Sigma **propose et ne perd rien**. *Dolibarr* : un index **unique**
  (`ref_supplier`, `fk_soc`, `entity`, `htdocs/install/mysql/tables/llx_facture_fourn.key.sql:21`)
  **bloque** la seconde facture : la phrase « aucun moteur ne bloque » des alternatives écartées vaut
  pour Odoo et Tryton ; Dolibarr diverge, la spec (§9.3) et la convergence d'Odoo et de Tryton tranchent.
- **Table `doublon_piece`** (`0630`, ajout seul) : clé `(cabinet, dossier, pièce a, pièce b, couche)`, la
  paire en **ordre canonique imposé par `CHECK (piece_a < piece_b)`** (donc la même ligne quel que soit
  l'ordre de traitement des pièces et le nombre de tentatives : `ON CONFLICT DO NOTHING`), clés
  étrangères composites vers `piece` (deux dossiers dans une même paire : impossible), motif en code
  stable, proposition `fusion` ou `lien`. Écrite par `sigma_ia` (`0631`, `SELECT, INSERT` : l'ADR 0037
  point 2 liste déjà la table, **aucun amendement de l'ADR 0037**). La décision humaine est une autre
  table, en PR 10b ; le rôle applicatif n'a encore aucun droit.
- **Couche 2 dans l'étape `proposition`** : la clé de la pièce (rapprochée du tiers **avant** la
  recherche) est comparée aux **dernières extractions des autres pièces non écartées du dossier**, de
  même type de document (donc mêmes nature et nature de pièce, décision D5), de la devise de tenue,
  revalidées comme la pièce. Le **tiers de chaque côté est retrouvé de la même façon**
  (`retrouver_le_tiers`, sur la même liste de tiers actifs) : celui d'un candidat n'est **pas** lu dans
  `proposition_ia` (absent d'une pièce rangée en manuel), ce qui ferait dépendre la paire de l'ordre de
  traitement. La recherche a lieu **avant** tout repli manuel : une pièce rangée en
  `manuelle` (`tiers_inconnu`, `donnees_incompletes`, …) est quand même comparée. Un émetteur inconnu
  donne « possible » (`logique_possible`), un même tiers ou un même émetteur normalisé « probable »
  (`logique_probable`). Aucun blocage, aucune fusion : une proposition et le nombre de doublons dans
  l'audit (codes seulement).
- **Fenêtre de dates** : colonne facultative `parametre_ia_dossier.doublon_fenetre_jours` (`0633`),
  **absente par défaut** ; comme les réglages de `0627`, sans droit d'écriture avant la route des
  paramètres IA (PR 17). Aucune valeur de pays.
- **Performance (point 5), mesurée** : sous RLS, une borne sur `numeric` ne sert **pas** de condition
  d'index, car les comparaisons de `numeric` ne sont pas *leakproof* (`pg_proc.proleakproof = false` pour
  `numeric_ge` et `numeric_le`, `true` pour `int8ge` et `int8le`) : le plan faisait un parcours
  séquentiel de toutes les extractions. La migration `0632` ajoute la **partie entière du total**
  en colonne générée `extraction.total_unite` et l'index `(cabinet, dossier, total_unite)` ; la
  requête compare cette colonne (borne sûre pour toute échelle de devise), l'égalité exacte étant
  décidée par `compta-core`. Mesure : environ 2 à 3 ms pour une recherche sur 10 000 pièces et
  50 000 extractions (objectif : 200 ms), plan vérifié par `tests/doublon.rs` (jamais une durée).
- **Choix Sigma signalés** : (1) les candidats sont les **extractions** du dossier (ADR point 1, couche
  2 : « extractions liées à une écriture validée par les liens de pièces ») : une facture saisie à la main
  sans pièce lue n'a ni numéro ni émetteur comparables et n'est pas candidate ; (2) borne de lecture de 500
  candidats par pièce (`CANDIDATS_MAX`), lus **par pertinence** (même numéro d'abord, puis total le plus
  proche, la date n'entrant pas dans l'ordre) et dont le dépassement est **signalé** à l'audit
  (`doublons_candidats_tronques`, sans valeur) ; (3) une pièce dans une devise autre que la devise de tenue n'atteint pas
  l'étape (contrôle de devise bloquant, aucune table de cours) : elle n'est pas comparée ; (4) la couche 1
  (fichier) reste celle de l'ADR 0015 : elle n'écrit rien dans `doublon_piece` (la valeur 1 de `couche`
  est réservée pour ne pas rouvrir la contrainte).
- **Résidus documentés** : (a) après un **retraitement** (nouvelle tentative d'extraction), une
  proposition écrite pour l'ancienne tentative reste (ajout seul, `ON CONFLICT DO NOTHING`) même si la
  nouvelle lecture ne la justifierait plus : la décision humaine (PR 10b) l'arbitre, la ligne ne porte
  pas la tentative ; (b) la force d'une paire (probable ou possible) est celle du moment de la
  première écriture (la liste des tiers peut évoluer ensuite) ; (c) le paquet de pays embarqué illisible
  est une **erreur** du pipeline (reprise de la tâche), jamais un repli silencieux qui ignorerait
  l'identifiant légal.

## Amendement de la PR 12b-1 (2026-12-22) : couche 3, avis de virement et relevé ; mouvement provisoire
Le point 1.3 renvoyait à « l'ADR du rapprochement » ; la décision est prise **ici** (pas de nouvel ADR : elle précise cette couche, sans décision d'architecture nouvelle). Spec §9.3, lignes « avis de virement » ; plan L4 `:58` (le résultat est une **proposition**, la décision est **humaine** et journalisée) et C3 (`:196`).
- **Ce que fait le code** (`api/src/avis.rs`, `extraction/avis_virement.rs`, étape `proposition` d'un avis, sans appel au modèle) : sens et tiers **décidés par le code** (le bénéficiaire reconnu comme **fournisseur** fait un virement émis, le donneur d'ordre reconnu comme **client** un virement reçu ; reconnaissance exacte et unique, les deux côtés ou aucun : traitement manuel) ; compte de trésorerie **bancaire unique** du dossier (l'avis ne porte aucun numéro de compte : zéro ou plusieurs comptes bancaires, traitement manuel) ; recherche des **lignes de relevé déjà importées** de même montant exact, de même sens et de date à `± fenêtre` jours.
- **Une ou plusieurs lignes sont trouvées** (spec : « une seule écriture de trésorerie ; l'avis devient pièce complémentaire ») : **aucune écriture** proposée, et **aucun lien** écrit. Le rapprochement est une **proposition de couche 3** dans `doublon_piece` : la paire (pièce de l'avis, pièce du relevé de la ligne), proposition `lien`, `motif` = force (`avis_reference` ou `avis_montant_date`), une paire par pièce de relevé concernée (ajout seul, idempotent : `ON CONFLICT DO NOTHING`). L'avis reste une **pièce sans lien** tant qu'aucune décision n'est prise ; le lien définitif (l'avis devient pièce complémentaire, le pointage L3 relie la ligne à l'écriture existante, C3) naît de la **décision humaine** de la PR 10b, hors de cette PR. `avis_virement` garde l'issue (`suite = lien_propose`) et la force, jamais une ligne de relevé. La pièce du relevé est lue par les deux colonnes d'identifiants amendées à l'ADR 0037.
- **Force** (choix Sigma, sans prétendre aux niveaux du §9.4 : ils valent pour mouvement ↔ engagement et supposent un tiers, qu'une ligne de relevé n'a pas) : `avis_reference` quand la référence de l'avis, **d'au moins 6 caractères normalisés** (sans casse ni séparateurs ; réglable : `parametre_ia_dossier.rapprochement_reference_min`), figure dans le libellé ou la référence d'**une seule** ligne candidate ; `avis_montant_date` sinon, avec **toutes** les lignes candidates (une référence courte se retrouve par hasard dans un libellé, deux lignes qui citent la référence ne prouvent rien). Le code ne choisit jamais entre plusieurs lignes.
- **Aucune ligne** (spec : « mouvement provisoire ; confirmé au rapprochement, sans nouvelle écriture ») : un **brouillon d'origine `ia`** (niveau `faible`, jamais éligible à la validation par lot, alerte `mouvement_provisoire`) à deux lignes : virement émis, débit du compte collectif du fournisseur (ligne de tiers) et crédit du compte de trésorerie ; virement reçu, l'inverse. Comptes du **dossier** (compte de trésorerie, compte collectif du tiers), jamais du code (règle absolue 9). Ce n'est **pas** un mouvement bancaire : le cabinet le valide, le corrige ou le supprime (règle absolue 6). Sa confirmation avec la ligne de relevé qui arrive ensuite est la PR 12b-2.
- **Fenêtre** (**choix Sigma**) : `parametre_ia_dossier.rapprochement_fenetre_jours`, **30 jours** sans valeur ; la spec ne donne « ± 30 jours » que pour mouvement ↔ engagement (§9.4). Comme le seuil de référence, ce réglage n'a **aucune route d'écriture avant la PR 17** (colonne posée par `0657`, valeur NULL : défaut du code ; un exploitant la pose en base d'ici là).
- **Moteurs** (lus le 2026-12-22). Reprise : candidat **unique** et même signe (OCA `account_reconcile_oca/models/account_bank_statement_line.py:980-1059`, signe `:994-995`, `HAVING COUNT(*) = 1` à `:1059` ; Tryton `account_statement_rule/account.py:473-523`, `len(invoices) == 1` à `:521`). **Ces règles apparient une ligne de relevé à une FACTURE**, pas à un avis : OCA cherche la référence **du relevé** dans celle de la facture (sens inverse du nôtre, `:1040-1051`), sans montant ni date. « Montant exact et fenêtre de dates » est donc un **choix Sigma**, non une reprise. **Écart conditionnel** : Tryton `account_payment_clearing/payment.py:297-299` n'écrit sur un compte d'attente que **si le journal en configure un**, et Odoo `account/models/account_payment.py:623-627` prend le compte « paiements en cours » de la méthode de paiement ; la spec §9.3 ne mentionne aucun compte intermédiaire et dit « sans nouvelle écriture » : le mouvement provisoire porte directement sur le compte de trésorerie du dossier.
- **Choix Sigma** : type de compte **bancaire** seulement (ni caisse ni portefeuille) ; tout cas non tranché par le code (tiers, sens, compte) passe en traitement manuel ; le montant et la date de l'avis sont obligatoires.
- **Limite connue** : un même avis reçu deux fois sous deux formes donne deux mouvements provisoires (ou deux propositions vers le même relevé) ; la couche 2 pour les avis n'est pas traitée ici.

## Amendement de la PR 10b-1 (2026-12-22) : décision humaine, fusion et lien
La PR 10b est livrée en deux : **10b-1** (cet amendement : décisions, effet de la fusion, routes, droits ; migrations `0634` et `0635`) et **10b-2** (couche 4, reçu d'un achat déjà facturé). La spec §20 n'a pas de ligne pour « confirmer un doublon » : les rôles sont ceux de l'action Cedar `DecideDoublon` du plan (C14, déjà en place : administrateur, valideur, collaborateur ; ni l'auditeur ni le client), sans ré-authentification (le §21 n'en prévoit pas).

- **Moteurs relus le 2026-12-22.** Aucun ne garde une *décision* sur une paire de documents : Odoo n'a qu'un bandeau calculé (`_fetch_duplicate_reference`, `account_move.py:2105`, `duplicated_ref_ids`, `:2099-2205`) et un bouton qui **supprime** (`action_delete_duplicates`, `:6467-6469`, écarté) ; OCA écarte l'import (`account_invoice_import.py:797-816`) ; Tryton enregistre seulement qu'**un utilisateur** a passé outre l'avertissement, en ajout seul et sans effet sur les documents (`res.user.warning`, `trytond/res/user.py:987-1043`, `skip` à `:1002-1007`). Le seul précédent de **fusion** est celle des tiers de Tryton (`party/party.py:1182`, assistant `party.replace`) : la source est désactivée et marquée `replaced_by` (`:1238-1239`), les références sont réécrites vers la destination, et le module n'a **aucun assistant inverse** (`replaced_by` en lecture seule, `:76`) : non réversible. La table de décisions, son effet sur le brouillon et son caractère définitif sont des **choix Sigma**, encadrés par l'ADR 0015 et la spec §9.3 (qui ne disent rien de la réversibilité).
- **Table `decision_doublon`** (`0634`, ajout seul) : une ligne par proposition (même clé que `doublon_piece`, clé étrangère composite), donc **une seule décision** ; auteur, instant, motif saisi par l'humain, pièce conservée, **effet** (`brouillon_lie`, `ecriture_validee` ou `aucun`) et brouillons liés (pour le rejeu). Droits (`0635`) : le rôle applicatif lit `doublon_piece` et lit et ajoute `decision_doublon` ; `sigma_ia` n'a **aucun droit** sur les décisions (ADR 0037 non amendé : l'ajout de proposition est déjà idempotent sur la paire et la couche, une paire jugée distincte n'est pas reproposée).
- **Une décision est définitive** : **choix Sigma, comme le lettrage** (table en ajout seul) ; la spec §9.3 et §20 n'en disent rien. Un chemin de correction (rupture en ajout seul, sur le modèle de « rompre une fusion » de tiers, spec §20) est **à rouvrir sur demande du mainteneur**. En attendant, l'effet d'une fusion se corrige par les routes du brouillon (retrait du lien) ; une décision `distinct` posée à tort n'empêche pas de lier les pièces à la main.
- **Décisions simultanées et rejeu.** Les décisions d'un dossier sont sérialisées par le verrou du dossier (celui des dépôts). Une décision déjà prise est **rejouée** si c'est la même (même paire, même choix, même pièce conservée) : réponse initiale, `200`, rien d'écrit ; toute autre décision reçoit `409 doublon_deja_decide`, sans effet.
- **Trois décisions** : `fusion` (admise seulement pour une paire proposée en fusion), `lien`, `distinct` (admises pour toute proposition : confirmer moins que proposé est toujours possible). Le serveur met la paire en ordre canonique (le client la donne dans l'ordre qu'il veut).
- **Effet de la fusion.** L'humain **désigne la pièce conservée** (l'ordre canonique est celui des identifiants, il n'a aucun sens métier). L'autre pièce devient pièce **complémentaire** de chaque brouillon dont la pièce conservée est la pièce **principale** (même opération que la route de lien du brouillon : version + 1, contributeur, entrée d'audit `lien_piece`). Si la pièce conservée n'est que dans une **écriture validée**, le lien est **verrouillé** (ADR 0015, C3, règle absolue 5) : rien n'est modifié, la chaîne et les liens validés sont intacts, la relation se **lit** par la proposition et sa décision (`effet = ecriture_validee`). **Une fusion qui n'a rien à joindre** (pièce conservée ni dans un brouillon ni dans une écriture validée : proposition échouée, brouillon pas encore là) est **refusée** (`409 doublon_fusion_sans_effet`, rien n'est enregistré, `CHECK` en base) : la décision, définitive, laisserait croire à une fusion qui n'a rien fait ; `lien` et `distinct` restent possibles. Une pièce écartée ou un brouillon plein (200 pièces) refuse **toute** la décision (409, transaction annulée). Le brouillon créé pour l'autre pièce reste : le cabinet le rejette. Aucune pièce n'est supprimée ni écartée.
- **La fusion n'est pas transitive.** A absorbée par B puis B absorbée par C : A et C ne sont **jamais** reliées (aucun lien n'est copié d'un brouillon à l'autre, la relation de A à C n'est pas lue). Une pièce **déjà absorbée** ne peut plus être **conservée** (`409 piece_deja_absorbee`, test) ; elle peut en revanche être absorbée par une autre pièce, et chaque fusion se lit pour elle-même.
- **`lien` n'a aucun effet** sur les écritures (« relation lue sans modification »). Pour la couche 3, la phrase de l'amendement de la PR 12b-1 (« l'avis devient pièce complémentaire ») se réalise donc **par la lecture** de la décision et le pointage de L3 : une pièce de relevé n'est liée à aucun brouillon (aucune pièce liée à un brouillon de relevé, `base/releves`), il n'y a pas de brouillon où joindre l'avis. À rouvrir si la file de validation (PR 16) veut joindre l'avis au brouillon du mouvement provisoire.
- **Cloisonnement (F3.5).** L'autre pièce de la décision est cherchée sous la RLS du dossier : une paire inconnue, d'un autre dossier ou d'un autre cabinet donne le **même 404** (corps identique, test) ; les 400 ne portent que sur la forme du corps. Le motif reste dans la table (texte saisi par l'humain, **non effaçable en v1** : la table est en ajout seul et aucun chemin d'effacement n'est prévu), **jamais dans l'audit**, qui ne porte que des identifiants, la couche, la décision, la pièce conservée et l'effet.
- **Limite : attente du verrou du dossier.** La sérialisation des décisions emploie le verrou du dossier **déjà utilisé par le dépôt de pièces** (`FOR NO KEY UPDATE`, `pieces/base.rs`), bloquant et **sans `lock_timeout`** (pas de comportement divergent : les décisions sont des actes humains rares). L'attente n'est donc bornée que par le **délai de requête de 30 s** du serveur, et elle **occupe une connexion du pool** pendant ce temps ; au-delà, la requête échoue et la transaction est annulée sans effet.
- **Non repris** : la revérification à la validation (Tryton seul, `invoice.py:2040`, `:2106`) reste hors de `validation.rs`, comme décidé plus haut.
