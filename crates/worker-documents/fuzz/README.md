# Fuzzing de `worker-documents`

Les quatre cibles attaquent ce que le superviseur et le bac à sable lisent d'octets non fiables
(menaces F4.1, F4.2, F4.4, F4.5, F4.8 ; ADR 0035) :

- Cible `type_reel` : détection du type réel et lecture des en-têtes PNG et JPEG sur des octets
  quelconques (deux octets choisissent les bornes de dimensions). Aucune panique ; dimensions
  toujours non nulles ; un fichier admis par `analyser_entree` respecte les bornes.
- Cible `reponse` : le décodeur du message de sortie du bac à sable (quatre octets choisissent
  les bornes : pages, dimensions, taille de sortie ; corrélation attendue 7). Aucune panique ;
  un message accepté respecte toutes les bornes, ses images ont la signature et les dimensions
  annoncées, et il se réécrit à l'identique (format canonique).
- Cible `rasterisation` : rasterisation (`hayro`, `png`, `zune-jpeg`) sur des octets quelconques, sans le confinement du processus (la cible fuzze le code), avec des bornes petites (4 pages, 256 × 256, 20 000 pixels) ; un succès respecte les bornes et se valide par le décodeur du superviseur.
- Cible `requete` : la requête lue sur le tube (en-tête puis fichier). Aucune panique, la
  mémoire ne suit pas la taille annoncée ; une requête acceptée se réécrit à l'identique.

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
cd crates/worker-documents
for c in type_reel reponse requete rasterisation; do mkdir -p fuzz/corpus/$c; done
cargo +nightly fuzz run type_reel fuzz/corpus/type_reel fuzz/seeds/type_reel -- -max_total_time=600
cargo +nightly fuzz run reponse fuzz/corpus/reponse fuzz/seeds/reponse -- -max_total_time=600
cargo +nightly fuzz run requete fuzz/corpus/requete fuzz/seeds/requete -- -max_total_time=600
cargo +nightly fuzz run rasterisation fuzz/corpus/rasterisation fuzz/seeds/rasterisation -- -max_total_time=600
```

Les semences `fuzz/seeds/` sont **synthétiques** : en-têtes PNG et JPEG minimaux fabriqués,
quelques octets de PDF inventés, messages valides et invalides construits à la main (aucun
document réel, aucun fichier de test d'antivirus). Elles portent leurs octets de bornes en tête
(deux pour `type_reel`, quatre pour `reponse`, aucun pour `rasterisation` : le fichier seul ; `requete` : en-tête de 66 octets, version 3 ; `tests/graines.rs` vérifie la version des semences), puis le fichier ou le message.

`fuzz/Cargo.lock` est **versionné** (comme pour `crates/formats/fuzz`) : le régénérer à partir de
celui du workspace après un changement des dépendances du crate :
`cp ../../Cargo.lock fuzz/Cargo.lock && cargo +nightly metadata --format-version 1
--manifest-path fuzz/Cargo.toml > /dev/null`, puis vérifier avec `--locked`.

**CI :** le job `rust-fuzz-smoke` de `.github/workflows/rust.yml` lance aussi ces trois cibles
(60 secondes chacune, sur changement de `crates/worker-documents/` seulement ; ajout fait avec
l'autorisation du mainteneur du 2026-12-11, plan L4 B5, sans toucher aux étapes de `formats`).
Les plantages sont conservés en artefact `fuzz-plantages-worker-documents`. Le corpus et les plantages
(`corpus/`, `artifacts/`) ne sont pas versionnés ; un plantage trouvé devient un test de
non-régression dans `tests/`.
