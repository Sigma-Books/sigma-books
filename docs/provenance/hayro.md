# Données embarquées par `hayro` (rastériseur PDF du worker de documents)

Entrée de registre pour des **données de tiers** livrées dans le binaire par des dépendances
(aucun code n'est copié dans le dépôt). Dépendance ajoutée par la PR 3b du lot L4 (ADR 0035,
amendement du 2026-12-11, section G). `cargo deny` couvre les licences des **crates** (Apache-2.0
ou MIT) ; il ne voit pas les licences des **données** qu'elles embarquent, d'où cette entrée.

| Donnée | Crate (version) | Fichiers | Origine | Licence | Obligation |
|---|---|---|---|---|---|
| 14 polices PDF standard | `hayro-font` 0.6.0 (fonctionnalité `embed-fonts`) | `assets/*.pfb`, `assets/LICENSE_FOXIT` | PDFium (Foxit Software, Google) | BSD-3-Clause | reproduire l'avis en distribution binaire |
| Tables CMap | `hayro-cmap` 0.1.2 (fonctionnalité `embed-cmaps`) | `assets/cmaps.brotli`, `assets/LICENSE.txt` | Adobe (cmap-resources) | BSD-3-Clause | reproduire l'avis en distribution binaire |
| Profils ICC (CMJN, LAB) | `hayro-interpret` 0.10.0 | `assets/CGATS001Compat-v2-micro.icc`, `assets/LAB.icc` | Compact-ICC-Profiles (saucecontrol), LittleCMS 2 | CC0-1.0 | aucune |

Compatibilité : BSD-3-Clause et CC0-1.0 sont compatibles avec l'AGPL-3.0-or-later (tableau du
`README.md` de ce dossier). Le nom de Google, de Foxit et d'Adobe n'est pas utilisé pour
promouvoir Sigma Books.

**Avis à distribuer** : `crates/worker-documents/AVIS-TIERS.md` (texte des avis reproduit).
Il doit accompagner toute image ou archive qui contient `worker-documents` (déploiement, L9).
Les versions ci-dessus sont celles de `Cargo.lock` ; une mise à jour des crates `hayro-*` relit
les fichiers `assets/` de la nouvelle version et corrige cette entrée si une licence change.

PR : #324 (PR 3b du lot L4).
