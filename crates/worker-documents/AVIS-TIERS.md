# Avis de tiers — données embarquées par le worker de documents

Le binaire `worker-documents` embarque, via les crates `hayro-font`, `hayro-interpret` et
`hayro-cmap` (fonctionnalités `embed-fonts` et `embed-cmaps`), des **données** distribuées sous
des licences propres, en plus du code des crates (Apache-2.0 ou MIT). **Toute distribution du
binaire** (image de conteneur, archive) doit reproduire les avis ci-dessous. Registre :
`docs/provenance/hayro.md` ; justification : ADR 0035, amendement du 2026-12-11, section G.

## 1. Polices Foxit (14 polices PDF standard) — `hayro-font` 0.6.0, `assets/*.pfb`
Extraites de PDFium (`Copyright 2014 PDFium Authors`, code d'origine `Copyright 2014 Foxit
Software Inc.`), licence BSD-3-Clause. Texte reproduit du fichier `assets/LICENSE_FOXIT` de la
crate :

```
Copyright 2014 PDFium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## 2. Ressources CMap d'Adobe — `hayro-cmap` 0.1.2, `assets/cmaps.brotli`
Table de correspondance de codes de caractères (polices CJK et à encodage composite), licence
BSD-3-Clause. Texte reproduit du fichier `assets/LICENSE.txt` de la crate :

```
Copyright 1990-2023 Adobe. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

Redistributions of source code must retain the above copyright notice,
this list of conditions and the following disclaimer.

Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

Neither the name of Adobe nor the names of its contributors may be
used to endorse or promote products derived from this software without
specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## 3. Profils colorimétriques ICC — `hayro-interpret` 0.10.0, `assets/*.icc`
- `CGATS001Compat-v2-micro.icc` : profil CMJN du projet `Compact-ICC-Profiles` (saucecontrol),
  **CC0-1.0** (renonciation, aucun avis à reproduire ; texte dans `assets/CGATS_LICENSE.txt` de
  la crate).
- `LAB.icc` : produit avec LittleCMS 2, **CC0-1.0**.
