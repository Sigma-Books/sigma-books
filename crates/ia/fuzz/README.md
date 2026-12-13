# Fuzzing de `ia`

Une cible, `sortie`, attaque la **validation de la sortie du modèle**, non fiable (menace F5.2,
ADR 0038 point 2) :

- le premier octet choisit le validateur (classification, imputation, ou l'extraction d'un des
  six types livrés), les trois suivants les bornes (taille, profondeur, texte), le reste est la
  sortie ;
- aucune panique, aucun dépassement de pile ;
- une sortie acceptée respecte **toutes** les bornes, ses comptes, journal et étiquettes sont des
  candidats, ses lignes d'imputation existent et sont uniques, ses textes sont conformes.

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
cd crates/ia
mkdir -p fuzz/corpus/sortie
cargo +nightly fuzz run sortie fuzz/corpus/sortie fuzz/seeds/sortie -- -max_total_time=600
```

Les semences `fuzz/seeds/` sont **synthétiques** (sorties inventées, quatre octets de bornes en
tête) ; aucune donnée réelle. `fuzz/Cargo.lock` est versionné : le régénérer après un changement
des dépendances du crate (`cp ../../Cargo.lock fuzz/Cargo.lock && cargo +nightly metadata
--format-version 1 --manifest-path fuzz/Cargo.toml > /dev/null`, puis vérifier avec `--locked`).

**CI :** la cible n'est **pas** encore branchée sur le job `rust-fuzz-smoke` : le plan L4 ne
demande aucune modification de workflow pour la PR 6a (B5) ; l'ajout, autorisé par l'issue
concernée, suit la voie de `crates/worker-documents/fuzz/README.md`. Un plantage trouvé devient
un test de non-régression dans `tests/`.
