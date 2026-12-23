# crate `formats` — formats d'échange

**Rôle :** lecture et écriture des formats externes : FEC (18 colonnes), profils d'import/export déclaratifs (Sage 100, Odoo, CSV/Excel générique), relevés bancaires CSV, relevés mobile money (Wave, Orange Money), analyseur MIME du courriel entrant (`courriel`).

**Spec :** §7.4, §8.2, §9, §18. **ADR :** 0034 (relevés importés, §4, §6 à §8), 0042 §6 et 0044 (courriel).

## Règles propres
- **Toute entrée est hostile** : limites de taille, de nombre de lignes, d'encodage ; erreurs explicites, jamais de `panic`/`unwrap` sur une donnée d'entrée.
- **Pur** : les analyseurs travaillent sur `&[u8]` ou `&str` ; aucune lecture de fichier, aucune base, aucun réseau, aucune horloge (une année absente n'est jamais complétée), aucune locale du serveur (dates et nombres sont lus par le profil).
- **Limites reçues de l'appelant** (`releve::Limites`, `motif::BornesMotif`, `courriel::Limites` ; `courriel::LIMITES_ESSAI` = tests et fuzzing seulement) : leurs valeurs sont des paramètres de l'instance lus par `api`, jamais codées ici (ADR 0034 §6).
- `courriel` : un dépassement de borne refuse **tout** le message ; le corps, l'objet et les en-têtes non listés ne sont jamais rendus ; le type d'une pièce vient de sa signature, jamais de l'en-tête ; le nom est assaini ; les images en ligne (`Content-ID`) sont comptées à part et ne refusent jamais le message ; les bornes d'en-têtes du message et d'une partie sont distinctes ; `From` et `Message-ID` sont indicatifs (jamais une autorisation) ; aucune dépendance de parseur MIME (ADR 0044).
- Les erreurs ne portent que des positions (ligne, champ), jamais un libellé ni un montant (F2.11).
- Une **cible de fuzzing** (`cargo-fuzz`) par analyseur (`fuzz/`).
- Tests « golden files » : une entrée canonique donnée produit, octet pour octet, le fichier attendu pour chaque profil.
- Aucune dépendance à la base de données ni au réseau.

## Dépendances admises
`rust_decimal`, `thiserror`, `time`, `serde` (derive) et `toml` (profils), `sha2` (empreintes, RustCrypto), `encoding_rs` (jeux de caractères : relevés à un octet, en-têtes et noms de courriel dans tous les jeux du WHATWG), `regex` (motifs en temps linéaire, taille bornée). Toute autre dépendance est justifiée dans la PR.
