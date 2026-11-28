# Reprises depuis Tryton

Tryton est publié sous GPL-3.0-or-later (fichiers `LICENSE` et `COPYRIGHT` à la racine du dépôt et de chaque module), donc portable dans Sigma Books (AGPL-3.0-or-later) avec attribution (voir `README.md`).

## move-cancel — scénario de contre-passation (« Cancel reversal Move »)

| Champ | Valeur |
|---|---|
| Projet | Tryton (module `account`) |
| Dépôt | https://github.com/tryton/tryton (miroir du dépôt officiel https://foss.heptapod.net/tryton/tryton) |
| Fichier(s) d'origine | `modules/account/tests/scenario_move_cancel.rst` (sections « Create Move to cancel » et « Cancel reversal Move ») |
| Commit ou version | `f5354ccd9231703470611d7ebf1c9cdc65e952bc` |
| Licence | GPL-3.0-or-later (fichier `modules/account/COPYRIGHT` vérifié ; le scénario n'a pas d'en-tête propre) |
| Auteurs / titulaires | © 2008-2026 Cédric Krier, © 2008-2013 Bertrand Chenal, © 2008-2026 B2CK SRL, © 2004-2008 Tiny SPRL |
| Nature de la reprise | cas de test repris (données et résultats attendus), réécrit en Rust |
| Destination | `crates/compta-core/tests/reference_tryton.rs` |
| Modifications | comptes du dossier de test au lieu du plan Tryton ; ligne en seconde devise (30 EUR pour 32) exprimée par un cours (1.0667), dont Sigma Books calcule la contre-valeur ; variante « Cancel Move » par montants négatifs non reprise (spec §6.2, inv. 2) ; lettrage automatique de l'origine et du miroir non repris (lettrage : lot L3) |
| PR | PR 4 du lot L1 (#64, #59, #63) |

## syscohada-collectifs — comptes collectifs et transcription des intitulés du plan SYSCOHADA

| Champ | Valeur |
|---|---|
| Projet | Tryton (module `account_syscohada`) |
| Dépôt | https://github.com/tryton/tryton |
| Fichier(s) d'origine | `modules/account_syscohada/account_syscohada_2016_fr.xml` (enregistrements `account.account.template` : champs `code`, `name`, `party_required`) |
| Commit ou version | `f5354ccd9231703470611d7ebf1c9cdc65e952bc` |
| Licence | GPL-3.0-or-later (en-tête du fichier : « This file is part of Tryton », renvoi au fichier COPYRIGHT du module, vérifié) |
| Auteurs / titulaires | © 2022-2026 B2CK SRL ; © 2022-2026 Cédric Krier (fichier `modules/account_syscohada/COPYRIGHT`) |
| Nature de la reprise | Jeu de données. (1) Liste des comptes marqués `party_required`, reprise comme comptes collectifs de tiers. (2) Accents et graphie des intitulés, repris seulement lorsque le texte coïncidait exactement, à la casse et aux accents près, avec l'OCR de la liste officielle. Chaque intitulé a ensuite été relu sur le PDF officiel, qui fait foi. |
| Destination | `crates/syscohada/data/comptes.toml` (champs `collectif` et `intitule`) |
| Modifications | Comptes absents de la liste officielle écartés (4126…). Ajout de 404, 413 et 467 comme collectifs. Intitulés alignés sur le texte officiel du JO OHADA du 15/02/2017. Détail dans `crates/syscohada/README.md`. |
| PR | voir la PR de l'issue #53 |

## syscohada-lettrables — comptes lettrables du plan SYSCOHADA

| Champ | Valeur |
|---|---|
| Projet | Tryton (module `account_syscohada`) |
| Dépôt | https://github.com/tryton/tryton |
| Fichier(s) d'origine | `modules/account_syscohada/account_syscohada_2016_fr.xml` (enregistrements `account.account.template` : champs `code`, `reconcile`) |
| Commit ou version | `f5354ccd9231703470611d7ebf1c9cdc65e952bc` |
| Licence | GPL-3.0-or-later (en-tête du fichier : « This file is part of Tryton », renvoi au fichier COPYRIGHT du module, vérifié) |
| Auteurs / titulaires | © 2022-2026 B2CK SRL ; © 2022-2026 Cédric Krier (fichier `modules/account_syscohada/COPYRIGHT`) |
| Nature de la reprise | Jeu de données : liste des comptes marqués `reconcile`, l'une des deux sources (avec Odoo, `odoo.md`, `syscohada-lettrables`) de la marque `lettrable` des comptes collectifs. |
| Destination | `crates/syscohada/data/comptes.toml` (champs `lettrable`, `page_lettrable`) |
| Modifications | Marque posée sur le compte de la liste officielle le plus court qui couvre les comptes de Tryton (40, 41, 421, 451, 452, 461 à 463, 465, 466), avec la page de la fiche de fonctionnement relue sur le PDF officiel. Détail dans `crates/syscohada/README.md`. |
| PR | PR 5a du lot L3 (L3-12) |

## payment-term — répartition d'un total selon une condition de règlement

| Champ | Valeur |
|---|---|
| Projet | Tryton (module `account_invoice`) |
| Dépôt | https://github.com/tryton/tryton |
| Fichier(s) d'origine | `modules/account_invoice/payment_term.py` (`PaymentTerm.compute`, `check_remainder`) ; `modules/account_invoice/tests/test_module.py` (`test_payment_term`, `test_negative_amount`) |
| Commit ou version | `f5354ccd9231703470611d7ebf1c9cdc65e952bc` |
| Licence | GPL-3.0-or-later (en-tête des fichiers : « This file is part of Tryton », renvoi au fichier COPYRIGHT, vérifié) |
| Auteurs / titulaires | © 2008-2026 Cédric Krier, © 2008-2013 Bertrand Chenal, © 2008-2026 B2CK SRL, © 2004-2008 Tiny SPRL (fichier `modules/account_invoice/COPYRIGHT`) |
| Nature de la reprise | Algorithme adapté (reste décroissant, terme plafonné au reste, terme nul omis, total nul donnant un terme nul, signe reporté) et cas de test repris (montants et dates attendus), réécrits en Rust |
| Destination | `crates/compta-core/src/echeance/condition.rs`, `crates/compta-core/src/echeance/tests.rs` |
| Modifications | Pourcentage du total seulement (pas de « pourcentage du reste » : ADR 0033) ; premier terme du test exprimé en pourcentage du total (même montant) et délais `relativedelta` exprimés en jours (mêmes dates) ; arrondi demi éloigné de zéro (Tryton : au pair) ; résultat trié par date ; solde non arrondi (comme Odoo) : la somme des termes est exactement le total, même plus précis que la devise (Tryton arrondit le reste et perd l’écart sous l’unité) |
| PR | PR 3b du lot L3 (L3-08) |

## party-replace-erase — avertissements de fusion et conditions d'anonymisation d'un tiers

| Champ | Valeur |
|---|---|
| Projet | Tryton (modules `party` et `account`) |
| Dépôt | https://github.com/tryton/tryton |
| Fichier(s) d'origine | `modules/party/party.py` (`Replace.check_similarity`, l. 1191-1216 ; `Erase.transition_erase`, `check_erase`, `to_erase`, l. 1311-1417) ; `modules/account/party.py` (`PartyErase.check_erase_company`, l. 364-370) ; `modules/account_invoice/party.py` (l. 80-97) et `modules/account_payment/party.py` (l. 208-222) (factures et paiements en cours) |
| Commit ou version | `f5354ccd9231703470611d7ebf1c9cdc65e952bc` |
| Licence | GPL-3.0-or-later (en-tête des fichiers : « This file is part of Tryton », renvoi au fichier COPYRIGHT, vérifié) |
| Auteurs / titulaires | © 2008-2026 Cédric Krier, © 2008-2013 Bertrand Chenal, © 2008-2026 B2CK SRL, © 2008-2025 Udo Spallek, © 2008-2026 Korbinian Preisler, © 2008-2011 virtual things, © 2004-2008 Tiny SPRL (fichier `modules/party/COPYRIGHT`) |
| Nature de la reprise | Règles reprises, réécrites en Rust et en SQL (aucun code copié) : avertissement non bloquant si les noms ou les identifiants légaux de la source et de la cible d'une fusion diffèrent ; anonymisation d'un tiers inactif, de solde nul, sans facture ni paiement en cours, étendue aux tiers qu'il remplace, qui vide nom, identifiants, adresses et moyens de contact |
| Destination | `crates/api/src/serveur/routes/tiers.rs` (`avertissements_fusion`, `anonymiser`), `crates/api/src/base/tiers.rs` (`effacer_contacts`, `effacer_identite`, `comptes_non_soldes`, `echeances_ouvertes`) |
| Modifications | Fusion par **lien** sans réécriture des lignes (Tryton réécrit `account.move.line.party` : écart nécessaire, règle absolue 5) ; tous les identifiants légaux comparés par type (Tryton : l'identifiant fiscal seul) ; solde nul apprécié par compte sur l'ensemble « tiers et sources » ; identifiants, adresses, contacts et coordonnées bancaires **supprimés** (Tryton masque les identifiants `****`) ; deux étapes (ADR 0031 point 7, amendement du 2026-11-28) : contacts tout de suite, nom et identifiants légaux après la rétention du pack du pays ; « facture en cours » lue comme une échéance saisie encore ouverte |
| PR | PR 7b du lot L3 (L3-16) |
