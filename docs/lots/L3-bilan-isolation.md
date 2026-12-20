# Lot L3 — Bilan des tests d'isolation entre tenants

> Établi le 2026-12-07 sur `main` au commit `2339549` (PR 18b fusionnée), pour le critère de fin du lot : « tests d'isolation des trois niveaux, test de catalogue et test « chaque route » verts en CI ; les tables « A » sont en ajout seul ; bilan chiffré dans `docs/lots/L3-bilan-isolation.md` (régénérable) » (`docs/lots/L3.md`, « Critères de fin »). Cadre : ADR 0011, F1.7, F1.8, F1.14, F2.7, F2.15. Modèle : `docs/lots/L2-bilan-isolation.md`.
>
> **Les tableaux des sections 3 et 4 sont générés par le code et vérifiés à chaque build** : le test `bilan_l3::le_bilan_d_isolation_de_l3_est_celui_du_code` (`crates/api/tests/isolation/bilan_l3.rs`) les recalcule à partir de la table `ROUTES`, des politiques Cedar, des fichiers de cas d'isolation et du catalogue de la base migrée, et échoue si le document diffère (il affiche alors les blocs à recopier entre les marqueurs). Ce document change donc avec toute route ou table de L3.

## 1. Les trois niveaux et ce qui les éprouve pour L3

Une requête franchit trois barrières indépendantes (`crates/api/CLAUDE.md`) : la décision **Cedar**, le **filtre de la requête** SQL, la **RLS** PostgreSQL. Pour L3 :

| Niveau | Où (`crates/…/tests/`) | Ce qu'il prouve |
|---|---|---|
| Cedar | `authz/tests/politiques.rs` : matrices `MATRICE_TIERS`, `MATRICE_LETTRAGE`, `MATRICE_TRESORERIE` (`la_matrice_generee_est_celle_attendue`, `chaque_action_de_l3_est_autorisee_a_un_role_et_refusee_aux_autres`, `les_actions_de_l3_portent_sur_le_dossier_jamais_sur_une_ecriture`, `les_actions_de_l3_sont_refusees_dans_un_dossier_etranger`, `l_auditeur_lit_les_tiers_sans_leurs_coordonnees_bancaires`, `fusion_et_anonymisation_d_un_tiers_exigent_l_administrateur_en_session_fraiche`) ; refus par rôle de chaque route : section 3 | Aucune action de L3 ouverte au client ; aucune écriture ouverte à l'auditeur ; dossier étranger refusé ; un rôle refusé par Cedar a son cas 403 sur chaque route qui porte l'action. |
| Requête | `api/tests/isolation/main.rs` (`la_requete_et_la_rls_tiennent_quand_cedar_se_trompe`, sur **toutes** les routes d'un cabinet, L3 comprises) ; `tiers.rs` et `tiers_fusion.rs` (`la_requete_tient_quand_cedar_se_trompe`, `apercu_de_fusion_isole_quand_cedar_se_trompe`) ; `echeancier.rs` (`les_roles_relus_en_base_suivent_cedar`) ; `lettrage.rs` (`echeancier_d_un_tiers_isole_par_la_requete_et_la_rls`) | Décision Cedar forcée à « autorisé » : la ressource de l'autre cabinet reste absente (404 identique) ; le rôle relu en base refuse la fusion, la rupture et l'anonymisation hors administrateur. |
| RLS | Un test par voie, avec le **rôle applicatif** : `tiers.rs` (`rls_des_tables_de_la_fiche`), `tiers_fusion.rs` (`rls_ajout_seul_et_profondeur_en_base`), `lettrage.rs` et `rapprochement.rs` (`rls_et_seconde_barriere_avec_le_role_applicatif`), `rapprochement_etat.rs` (`rls_seconde_barriere_et_ajout_seul_avec_le_role_applicatif`), `releves.rs` (`rls_et_ecritures_croisees_refusees`, `cles_etrangeres_composites_et_versions`), `releves_import.rs` et `prelevements.rs` (`rls_ajout_seul_et_cles_composites`), `tresorerie.rs` (`rls_et_ajout_seul_des_tables_de_tresorerie`), `editions_tiers.rs` (`rls_sans_contexte_ne_voit_rien`), `alertes_l3.rs` (`la_file_reste_sous_rls_un_tenant_ne_voit_ni_ne_cree_l_alerte_d_un_autre_dossier`) ; et, **pour chaque table de L3** remplie par le scénario, la démonstration (section 5) | Sans contexte, aucune ligne ; aucune ligne d'un autre cabinet ; insertion croisée refusée ; clé étrangère composite : une ligne ne cite pas celle d'un autre dossier ; ajout seul. |
| Les trois ensemble | `isolation/main.rs` : `chaque_route_a_son_cas_d_isolation_et_le_respecte`, `une_appartenance_suspendue_vaut_non_membre_sur_chaque_route`, `les_journaux_d_un_scenario_complet_restent_en_liste_blanche` | Voir section 3. |

## 2. Test de catalogue

Le test de catalogue de L2 (`tests/catalogue.rs`, règles en tête du fichier) couvre les tables de L3 sans règle nouvelle : RLS activée **et** forcée, politique de forme exacte « cabinet ET dossier », rôle applicatif non propriétaire, ni `UPDATE` ni `DELETE` sur une table de la liste `ajout_seul`, aucune fonction `SECURITY DEFINER`, aucune colonne `real`, `double precision` ou `money`. Les tables de L3 sont déclarées dans les fichiers de leur voie (`crates/api/catalogue/{tiers,echeancier,lettrage,tresorerie,releves,rapprochement,prelevements}.toml`), chaque exception avec sa justification. Le tableau de la section 4 ajoute ce que ce test ne relève pas : **toute clé étrangère vers une table d'un dossier inclut `dossier_id`** (clé composite).

## 3. Chaque route de L3

`chaque_route_a_son_cas_d_isolation_et_le_respecte` parcourt `api::serveur::routes::ROUTES` et échoue si une route n'a pas ses attentes dans le fichier de son module (`tests/isolation/<module>.rs`). Pour **chaque** route ci-dessous sont vérifiés, de façon générique : une ressource de l'autre cabinet donne **404 avec le même corps** qu'un identifiant inexistant (F1.8) ; un dossier non affecté donne 404 au collaborateur ; sans authentification, 401 ; et, quand le chemin porte une sous-ressource (`{tiers}`, `{lettrage}`, `{compte_tresorerie}`…), celle d'un autre dossier (de B, ou non affecté de A) placée sous un dossier visible de A donne le même 404, sans rien modifier. Puis les attentes propres au module : rôles admis (lecture réelle ou création effective, inscrite à l'audit) et rôles refusés (403).

Colonnes : rôles **autorisés par Cedar** (décision réelle des politiques : appartenance active, dossier affecté, session fraîche ; le client n'a aucune action de L3, matrices de `crates/authz`) ; rôles dont le **refus 403 est éprouvé** par le fichier de cas ; rôles refusés par Cedar **sans** cas 403 (écart à signaler : aucun) ; présence d'une **sous-ressource** éprouvée avec celle d'un autre dossier. Toute route de L3 porte une action Cedar (le type `Route` l'exige ; `portees_actions_et_natures_coherentes`).

<!-- routes-l3:debut -->
| Module | Méthode | Chemin (après `/api/cabinets/{cabinet}/dossiers/{dossier}`) | Action Cedar | Rôles autorisés (Cedar) | Refus 403 éprouvés | Refusés sans cas | Sous-ressource d'autrui |
|---|---|---|---|---|---|---|---|
| `tiers` | `GET` | `/tiers` | `ConsulterTiers` | adm., val., coll., aud. | — | — | — |
| `tiers` | `POST` | `/tiers` | `CreerTiers` | adm., val., coll. | aud. | — | — |
| `tiers` | `GET` | `/tiers/{tiers}` | `ConsulterTiers` | adm., val., coll., aud. | — | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/modification` | `ModifierTiers` | adm., val., coll. | aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/archivage` | `ArchiverTiers` | adm., val., coll. | aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/desarchivage` | `ArchiverTiers` | adm., val., coll. | aud. | — | oui |
| `tiers` | `GET` | `/tiers/{tiers}/comptes-bancaires` | `ConsulterCoordonneesBancairesTiers` | adm., val., coll. | aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/comptes-bancaires` | `ModifierTiers` | adm., val., coll. | aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/fusion` | `FusionnerTiers` | adm. | val., coll., aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/fusion/rupture` | `RompreFusionTiers` | adm. | val., coll., aud. | — | oui |
| `tiers` | `POST` | `/tiers/{tiers}/anonymisation` | `AnonymiserTiers` | adm. | val., coll., aud. | — | oui |
| `tiers` | `GET` | `/tiers/{tiers}/fusion/apercu` | `ApercevoirFusionTiers` | adm. | val., coll., aud. | — | oui |
| `echeancier` | `GET` | `/conditions-reglement` | `ConsulterTiers` | adm., val., coll., aud. | — | — | — |
| `echeancier` | `POST` | `/conditions-reglement` | `ParametrerConditionsReglement` | adm., val. | coll., aud. | — | — |
| `echeancier` | `GET` | `/conditions-reglement/{condition}` | `ConsulterTiers` | adm., val., coll., aud. | — | — | oui |
| `echeancier` | `POST` | `/conditions-reglement/{condition}/modification` | `ParametrerConditionsReglement` | adm., val. | coll., aud. | — | oui |
| `echeancier` | `GET` | `/conditions-reglement/{condition}/echeances` | `SaisirBrouillard` | adm., val., coll. | aud. | — | oui |
| `echeancier` | `GET` | `/echeances/{ecriture}` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | oui |
| `echeancier` | `POST` | `/echeances/{ecriture}/revisions` | `ReviserEcheance` | adm., val., coll. | aud. | — | oui |
| `echeancier` | `GET` | `/echeances/tiers/{tiers}` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | oui |
| `lettrage` | `POST` | `/lettrage/lettrages` | `Lettrer` | adm., val., coll. | aud. | — | — |
| `lettrage` | `POST` | `/lettrage/lettrages/{lettrage}/rupture` | `Delettrer` | adm., val., coll. | aud. | — | oui |
| `lettrage` | `GET` | `/lettrage/tiers/{tiers}` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | oui |
| `lettrage` | `GET` | `/lettrage/comptes/{compte}` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | oui |
| `lettrage` | `GET` | `/lettrage/regles` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | — |
| `lettrage` | `POST` | `/lettrage/regles` | `ParametrerLettrage` | adm., val. | coll., aud. | — | — |
| `lettrage` | `GET` | `/lettrage/comptes/{compte}/propositions` | `Lettrer` | adm., val., coll. | aud. | — | oui |
| `lettrage` | `POST` | `/lettrage/comptes/{compte}/application` | `Lettrer` | adm., val., coll. | aud. | — | oui |
| `editions_tiers` | `GET` | `/editions-tiers/balance-agee` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | — |
| `editions_tiers` | `GET` | `/editions-tiers/grand-livre` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | — |
| `editions_tiers` | `GET` | `/editions-tiers/balance` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | — |
| `editions_tiers` | `GET` | `/editions-tiers/releves/{tiers}` | `ConsulterEditionsTiers` | adm., val., coll., aud. | — | — | oui |
| `tresorerie` | `GET` | `/tresorerie/comptes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `tresorerie` | `POST` | `/tresorerie/comptes` | `ParametrerTresorerie` | adm., val. | coll., aud. | — | — |
| `tresorerie` | `GET` | `/tresorerie/comptes/{compte_tresorerie}` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `tresorerie` | `POST` | `/tresorerie/comptes/{compte_tresorerie}/modification` | `ParametrerTresorerie` | adm., val. | coll., aud. | — | oui |
| `tresorerie` | `GET` | `/tresorerie/virements-internes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `tresorerie` | `POST` | `/tresorerie/comptes/{compte_tresorerie}/arretes` | `ArreterCaisse` | adm., val., coll. | aud. | — | oui |
| `tresorerie` | `GET` | `/tresorerie/comptes/{compte_tresorerie}/arretes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `GET` | `/releves/profils` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `POST` | `/releves/profils` | `ParametrerReleves` | adm., val. | coll., aud. | — | — |
| `releves` | `GET` | `/releves/profils/{profil}` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `POST` | `/releves/profils/{profil}/versions` | `ParametrerReleves` | adm., val. | coll., aud. | — | oui |
| `releves` | `POST` | `/releves/comptes/{compte_tresorerie}/depots` | `DeposerReleve` | adm., val., coll. | aud. | — | oui |
| `releves` | `GET` | `/releves/depots` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `GET` | `/releves/depots/{depot}` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `GET` | `/releves/depots/{depot}/analyse/{profil}` | `ImporterReleve` | adm., val., coll. | aud. | — | oui |
| `releves` | `GET` | `/releves/extraits` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `GET` | `/releves/extraits/{extrait}` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `POST` | `/releves/extraits/{extrait}/corrections` | `ImporterReleve` | adm., val., coll. | aud. | — | oui |
| `releves` | `POST` | `/releves/comptes/{compte_tresorerie}/extraits/{extrait}/import` | `ImporterReleve` | adm., val., coll. | aud. | — | oui |
| `releves` | `GET` | `/releves/regles` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `POST` | `/releves/regles` | `ParametrerReleves` | adm., val. | coll., aud. | — | — |
| `releves` | `POST` | `/releves/regles/{regle}/versions` | `ParametrerReleves` | adm., val. | coll., aud. | — | oui |
| `releves` | `GET` | `/releves/compte-attente` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `POST` | `/releves/compte-attente` | `ParametrerTresorerie` | adm., val. | coll., aud. | — | — |
| `releves` | `POST` | `/releves/depots/{depot}/imports/{profil}` | `ImporterReleve` | adm., val., coll. | aud. | — | oui |
| `releves` | `GET` | `/releves/imports` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `releves` | `GET` | `/releves/imports/{import}` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `GET` | `/releves/imports/{import}/lignes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `releves` | `POST` | `/releves/imports/{import}/propositions` | `ImporterReleve` | adm., val., coll. | aud. | — | oui |
| `rapprochement` | `POST` | `/rapprochement/comptes/{compte_tresorerie}/pointages` | `PointerReleve` | adm., val., coll. | aud. | — | oui |
| `rapprochement` | `POST` | `/rapprochement/comptes/{compte_tresorerie}/pointages/propositions` | `PointerReleve` | adm., val., coll. | aud. | — | oui |
| `rapprochement` | `POST` | `/rapprochement/pointages/{pointage}/rupture` | `RomprePointage` | adm., val., coll. | aud. | — | oui |
| `rapprochement` | `GET` | `/rapprochement/comptes/{compte_tresorerie}/pointages` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `rapprochement` | `GET` | `/rapprochement/comptes/{compte_tresorerie}/suggestions` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `rapprochement` | `GET` | `/rapprochement/comptes/{compte_tresorerie}/lignes-comptables` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `rapprochement` | `GET` | `/rapprochement/comptes/{compte_tresorerie}/etat` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `rapprochement` | `POST` | `/rapprochement/comptes/{compte_tresorerie}/etats` | `FigerRapprochement` | adm., val. | coll., aud. | — | oui |
| `rapprochement` | `GET` | `/rapprochement/comptes/{compte_tresorerie}/etats` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `prelevements` | `GET` | `/prelevements/regles` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `prelevements` | `POST` | `/prelevements/regles/{regle}` | `ParametrerReleves` | adm., val. | coll., aud. | — | oui |
| `prelevements` | `GET` | `/prelevements/codes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `prelevements` | `GET` | `/prelevements/comptes` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |
| `prelevements` | `POST` | `/prelevements/comptes` | `ParametrerTresorerie` | adm., val. | coll., aud. | — | — |
| `prelevements` | `GET` | `/prelevements/imports/{import}/reconnaissance` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | oui |
| `prelevements` | `POST` | `/prelevements/imports/{import}/propositions` | `ProposerPrelevement` | adm., val., coll. | aud. | — | oui |
| `prelevements` | `GET` | `/prelevements/propositions` | `ConsulterTresorerie` | adm., val., coll., aud. | — | — | — |

Routes de L3 : **78** ; routes dont un rôle refusé par Cedar n'a pas de cas 403 : **0**.
<!-- routes-l3:fin -->

**Alertes de L3** : elles n'ajoutent pas de route. Les huit sujets de dossier (`SujetNotification::DOSSIER_L3`) passent par la route `GET …/alertes` du module `editions` de L2 (cas d'isolation dans `isolation/editions.rs`) et par la file `tache` (table d'instance, ADR 0022), dont la surveillance lit un dossier à la fois sous RLS (`alertes_l3.rs` : `le_constat_d_un_dossier_ignore_les_autres_dossiers_et_cabinets`, `la_file_reste_sous_rls_un_tenant_ne_voit_ni_ne_cree_l_alerte_d_un_autre_dossier`) ; les destinataires sont ceux que Cedar autorise à agir (`les_destinataires_sont_ceux_que_cedar_autorise_a_agir_sur_le_dossier`).

## 4. Chaque table de L3

Tables créées par les migrations `0500` à `0599`, lues dans le catalogue de la base migrée. « Clés étrangères vers un dossier » : clés vers une table qui porte `dossier_id` (hors `dossier` et `cabinet`), la table elle-même comprise (chaîne des versions). Droits : ceux du rôle `sigma_application` ; `UPDATE (colonnes)` = droit limité à ces colonnes (compteurs `D`, configuration `C` du modèle de données de `docs/lots/L3.md`, effacement du motif d'une fusion par l'anonymisation).

<!-- tables-l3:debut -->
| Table | RLS activée et forcée | Politiques | `USING` et `WITH CHECK` | Clés étrangères vers un dossier (composites / total) | Droits du rôle applicatif |
|---|---|---|---|---|---|
| `arrete_caisse` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `compte_role_dossier` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `compte_tresorerie` | oui | ALL ×1 | oui | 4 / 4 | SELECT, INSERT, UPDATE (archive, compte_excedent_id, compte_manquant_id, devise, nom, plafond) |
| `compteur_lettrage` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, UPDATE (dernier_rang, derniere_lettre) |
| `compteur_pointage` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, UPDATE (dernier_rang, imports) |
| `condition_reglement` | oui | ALL ×1 | oui | 0 / 0 | SELECT, INSERT, UPDATE (actif, libelle) |
| `condition_reglement_terme` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, DELETE |
| `depot_releve` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `echeance_ligne` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `echeance_report` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `etat_rapprochement` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `lettrage` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `lettrage_lien` | oui | ALL ×1 | oui | 3 / 3 | SELECT, INSERT |
| `lettrage_rupture` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `ligne_releve` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `pointage` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `pointage_ecriture` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `pointage_releve` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `pointage_rupture` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `profil_releve` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `proposition_prelevement` | oui | ALL ×1 | oui | 3 / 3 | SELECT, INSERT |
| `proposition_prelevement_controle` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `proposition_prelevement_ligne` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `proposition_releve` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `regle_lettrage` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `regle_prelevement` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT |
| `regle_releve` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `releve_import` | oui | ALL ×1 | oui | 3 / 3 | SELECT, INSERT |
| `tiers_adresse` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, DELETE, UPDATE (code_postal, libelle, pays, region, rue, ville) |
| `tiers_anonymisation` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT |
| `tiers_compte_bancaire` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, DELETE, UPDATE (devise, etablissement, numero, type) |
| `tiers_contact` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, DELETE, UPDATE (nom, type, valeur) |
| `tiers_fusion` | oui | ALL ×1 | oui | 2 / 2 | SELECT, INSERT, UPDATE (motif) |
| `tiers_fusion_rupture` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, UPDATE (motif) |
| `tiers_identifiant` | oui | ALL ×1 | oui | 1 / 1 | SELECT, INSERT, DELETE, UPDATE (valeur) |

Tables de L3 : **35** ; fonctions `SECURITY DEFINER` du schéma : **0**.
<!-- tables-l3:fin -->

Colonnes ajoutées à des tables existantes (hors de ce tableau, couvertes par le test de catalogue) : `tiers` (fiche ; migrations `0500`, `0511`, `0591`) et `brouillon_ligne.date_echeance` (`0512`, date non comptable déclarée).

**Écarts au modèle de données du plan, relevés ici** :
- `tiers_fusion` et `tiers_fusion_rupture` (« A » au plan) ne sont pas en ajout seul strict : `UPDATE (motif)`, que seul l'effacement de l'anonymisation exerce, un déclencheur n'admettant que la mise à `NULL` (`crates/api/catalogue/tiers.toml`). La fusion et sa rupture restent des lignes ajoutées, jamais supprimées.
- Les tables de la fiche de tiers (`tiers_adresse`, `tiers_compte_bancaire`, `tiers_contact`, `tiers_identifiant`) et `condition_reglement_terme` sont de la configuration (« C ») : `DELETE` admis (une liste remplace la liste), chaque changement journalisé.

## 5. Démonstration de bout en bout (`crates/api/tests/demonstration_l3.rs`)

Le test du critère de fin du lot tient un dossier **fictif** un mois (novembre 2025, horloge de l'application figée au 15 décembre 2025, jamais la date du jour) et le rejoue pour deux pays : le **Sénégal** (paquet officiel) et un **pays factice** (paquet de test `crates/fiscal/tests/fixtures/zz` rattaché au code `CD`, devise à deux décimales) ; seuls changent les paramètres. À **chacune de ses étapes** (0 à 15), l'administrateur d'un second cabinet présente chaque chemin connu du premier : chez le premier, 404 **identique** à celui d'un cabinet inexistant ; transposé dans son propre dossier, aucune réponse ne contient un identifiant du premier ; ses mutations (renommer un tiers, fusionner, lettrer, rompre un lettrage ou un pointage, pointer, figer, anonymiser) échouent, et le nombre de lignes du premier dossier dans chaque table de L3, ses écritures validées et son audit sont inchangés.

Avant l'anonymisation (qui efface la fiche), **chaque table de L3 remplie par le scénario** (toutes sauf `arrete_caisse`, `echeance_report`, `pointage_rupture` et `tiers_fusion_rupture`, éprouvées par leurs tests propres) est relue avec le **rôle applicatif** : sans contexte, 0 ligne ; dans le contexte du second cabinet, 0 ligne du premier ; dans celui du premier, toutes ; une copie d'une de ses lignes insérée depuis le second cabinet est **refusée** (politique `WITH CHECK`, 42501, ou seconde barrière d'un déclencheur ordinaire sous RLS, 23514 ou P0001) ; la même copie recâblée sur le dossier du second cabinet est refusée par la **clé étrangère composite** dès qu'elle cite une ligne d'un dossier (23503). `tiers_anonymisation` est éprouvée de même après l'anonymisation.

## 6. Ce que ces tests ne couvrent pas (résidus, voir le modèle de menaces v0.6)

- Comme en L2 : aucun rôle d'exploitation n'est exercé (L9) ; la conformité de la base de production relève du déploiement (L9) ; aucun test de charge (les tests de concurrence de chaque voie éprouvent les verrous).
- Le refus du rôle **client** n'a pas de cas par route : le client n'a aucune action de L3 (`chaque_action_de_l3_est_autorisee_a_un_role_et_refusee_aux_autres`) ; son portail est en L4.
- Le tableau de la section 3 ne relève pas les refus que le cas d'usage ajoute à Cedar (rôle relu en base, session fraîche) ; ils sont éprouvés par les tests de chaque voie.
- Les **courriels** d'alerte sont éprouvés sur la ligne de la file (destinataires), pas sur leur réception (`alertes_l3.rs`, `tiers.rs`).

## Régénérer

```sh
# Tableaux des sections 3 et 4 : le test échoue en affichant les blocs à recopier entre les marqueurs.
cargo test -p api --features tests-postgres --test isolation bilan_l3
# Démonstration (section 5), deux pays.
cargo test -p api --features tests-postgres --test demonstration_l3
# Liste des tests de chaque niveau :
cargo test -p api --all-features --test isolation --test catalogue --test rls --test requete -- --list
cargo test -p authz --test politiques -- --list
```
