# Décisions d'architecture (ADR)

Chaque décision structurante est consignée dans un fichier `NNNN-titre.md` : contexte, décision, conséquences. Une décision n'est jamais modifiée après acceptation : on la remplace par un nouvel ADR qui la déclare caduque.

| N° | Décision | Statut |
|---|---|---|
| 0001 | Rust pour le backend et le moteur comptable | Acceptée |
| 0002 | Interface SvelteKit statique, site public Astro | Acceptée |
| 0003 | Monolithe modulaire et workers isolés pour les documents | Acceptée |
| 0004 | PostgreSQL : RLS, rôles séparés, file de tâches intégrée | Acceptée |
| 0005 | Autorisation par politiques Cedar, refus par défaut | Acceptée |
| 0006 | Authentification par passkeys, TOTP en secours, jamais de SMS | Acceptée |
| 0007 | Écriture validée = définitive ; intégrité par chaîne de hachage | Acceptée |
| 0008 | L'IA propose, l'humain valide | Acceptée |
| 0009 | Licence AGPL-3.0-or-later, CLA, marque réservée | Acceptée |
| 0010 | Horodatage RFC 3161 de la tête de chaîne : DigiCert, Sectigo en secours | Acceptée |
| 0011 | Persistance et multi-tenant : rôles PostgreSQL, RLS forcée, isolation à trois niveaux | Acceptée |
| 0012 | Sessions, secours, récupération de compte et création des cabinets | Acceptée |
| 0013 | Chiffrement : disques des serveurs obligatoire, chiffrement par cabinet facultatif | Acceptée |
| 0014 | Journal d'audit chaîné | Acceptée |
| 0015 | Pièces justificatives en L2 (amendé par l'ADR 0034 : type texte pour les relevés CSV) | Acceptée |
| 0016 | Consultation de l'audit : la portée cabinet est réservée à l'administrateur (précise l'ADR 0014) | Acceptée |
| 0017 | Événements d'authentification hors cabinet et conservation des sessions (complète les ADR 0012 et 0014) | Acceptée |
| 0018 | Passkeys : copie corrigée de `crypto-glue` en attendant sa version 0.2.3 | Acceptée |
| 0019 | Étiquette fiscale de la ligne d'écriture : dans le contenu haché, régimes et motifs sourcés (écriture v3, export v4) | Proposée |
| 0020 | Validation unitaire : ordre des verrous, séparation des tâches relue, échelle des montants du XOF (point 6 amendé par l'ADR 0027) | Proposée |
| 0021 | Validation par lot et contre-passation : tout ou rien, contre-passations multiples d'une origine (point 4 révisé le 2026-11-25) | Acceptée |
| 0022 | File de tâches de l'instance : table d'instance, travailleur sans cabinet, horodatage planifié par la validation | Acceptée |
| 0023 | Administration du cabinet, liens à usage unique et réinitialisation d'accès | Proposée |
| 0024 | Courriels : relais SMTP en TLS obligatoire, envoi par la file de tâches | Proposée |
| 0025 | Alertes par courriel aux administrateurs du cabinet | Proposée |
| 0026 | Comptes de TVA désignés ; pas de contrôle bloquant étiquettes et comptes à la validation (rapport d'écarts en L5) | Proposée |
| 0027 | Pays, devise de tenue et paramètres du dossier : contexte du dossier, pack pays, format haché v4 (export v5), fuseau, modification du contexte avant la première écriture | Proposée |
| 0028 | Séparation des tâches : activée par défaut, appliquée tant que le paramètre du cabinet est actif (clarifie les ADR 0014 et 0020) | Proposée |
| 0029 | Règles de gestion alignées sur Odoo et Tryton : échéance de clôture, date de contre-passation, compte de trésorerie sans blocage, motif de contre-passation facultatif ; ligne à zéro et numéro à largeur variable renvoyés (format canonique figé) | Proposée |
| 0030 | Paramètres fiscaux par pays et codes de régime génériques : crate `fiscal`, versions datées immuables, version enregistrée à la validation, surcharge par dossier, régimes `TAXABLE_*`/`EXO_*` | Proposée |
| 0031 | Tiers : fiche, identifiants typés par pays, fusion par lien, archivage, anonymisation sous délai de rétention et protection des données | Proposée |
| 0032 | Lettrage en ajout seul : liens partiels, lettres, ruptures, écarts, règles automatiques, verrou par compte et ordre des verrous | Proposée |
| 0033 | Échéancier hors du contenu haché : échéance copiée à la validation, révisions, conditions de règlement, balance âgée à une date | Proposée |
| 0034 | Trésorerie, relevés importés (amende l'ADR 0015) et rapprochement : empreinte de doublon, pointage en ajout seul, état figé, prélèvements du pack | Proposée |
| 0035 | Bac à sable du worker et remise des tâches : propriétés exigées, un processus par tâche, ClamAV confiné, dérivés, refus de démarrer sans confinement (technologie retenue par amendement en PR 3b) | Proposée |
| 0036 | Fournisseur et hébergement du modèle : interface neutre, politique de localisation des traitements paramétrable (instance, dossier), données légales du paquet de pays | Proposée |
| 0037 | Acteur IA : principal Cedar `AgentIA`, rôle PostgreSQL `sigma_ia`, audit `audit-v2`, utilisateurs techniques | Proposée |
| 0038 | Sorties non fiables et injection de prompt : images seulement, données délimitées, schéma strict, aucun outil, contexte minimal | Proposée |
| 0039 | Pipeline IA : tâches par étape, états en ajout seul, repli manuel, coût et plafonds obligatoires, score de confiance en règles ordonnées | Proposée |
| 0040 | Déduplication : quatre couches dans le dossier, règle d'unicité, fusion proposée jamais imposée, aucun canal de fuite | Proposée |
| 0041 | Règles apprises et leur contrôle humain : données versionnées, corrections observées, activation par un valideur, suspension automatique | Proposée |
| 0042 | Portail client : identité et isolement, dépôt idempotent, PWA hors ligne, demandes et réponses, indicateurs, dépôt par courriel | Proposée |
| 0043 | Évaluations de l'IA : jeux synthétiques, cassettes, protocole statistique (seuils du §22.2), vérification en CI, données réelles privées | Proposée |
| 0044 | Analyseur MIME du dépôt par courriel : analyseur maison borné (`formats::courriel`), sans dépendance nouvelle, type par la signature, noms assainis | Proposée |

Modèle : copier `0000-modele.md`.
