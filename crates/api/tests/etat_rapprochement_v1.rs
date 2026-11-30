//! Vecteurs de l'état de rapprochement figé, forme canonique v1
//! (`docs/integrite/etat-rapprochement-v1.md`).
//!
//! Les fichiers de `tests/vecteurs/etat-rapprochement-v1/` et leurs SHA-256 ont été produits
//! indépendamment du code (Python, `hashlib`). Chaque état admis est relu, resérialisé à
//! l'identique et haché ; chaque `rejet-*` est refusé, pour la cause attendue.
// Fichier de test : les `expect`/`unwrap` y sont voulus.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use api::pieces::etat_rapprochement::{ErreurEtatFige, EtatFige};
use integrite::Empreinte;

fn repertoire() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vecteurs/etat-rapprochement-v1")
}

fn lire(nom: &str) -> String {
    std::fs::read_to_string(repertoire().join(nom)).unwrap()
}

#[test]
fn les_etats_admis_se_relisent_et_se_hachent_a_l_identique() {
    for nom in ["etat", "etat-sans-releve"] {
        let texte = lire(&format!("{nom}.txt"));
        let etat = EtatFige::lire(&texte).unwrap_or_else(|e| panic!("{nom} : {e}"));
        assert_eq!(etat.serialiser(), texte, "{nom}");
        let attendue = lire(&format!("{nom}.sha256"));
        assert_eq!(
            Empreinte::calculer(texte.as_bytes()).to_string(),
            attendue.trim_end(),
            "{nom}"
        );
    }
    assert!(EtatFige::lire(&lire("etat.txt")).unwrap().ecart_nul());
    assert!(
        !EtatFige::lire(&lire("etat-sans-releve.txt"))
            .unwrap()
            .ecart_nul()
    );
}

/// Cause attendue de chaque rejet : la variante d'erreur, pas seulement un refus.
fn cause(nom: &str) -> ErreurEtatFige {
    use ErreurEtatFige::{ChampInvalide, Incoherent, ListeInvalide, NonCanonique};
    match nom {
        "rejet-ecart-faux.txt"
        | "rejet-total-faux.txt"
        | "rejet-identite.txt"
        | "rejet-non-pointe-de-signe-contraire.txt"
        | "rejet-ouverture-lue-sans-releve.txt" => Incoherent,
        "rejet-releves-desordre.txt"
        | "rejet-suspens-apres-la-date.txt"
        | "rejet-avertissements-desordre.txt" => ListeInvalide,
        "rejet-devise-minuscule.txt" | "rejet-tabulation.txt" => ChampInvalide,
        // Forme : fin de ligne, UUID, montant (zéro final, `-0`, 29 chiffres), qualité ou
        // `calcule_le=` absents, groupes en désordre, clé inconnue, date, instant, CRLF.
        _ => NonCanonique,
    }
}

#[test]
fn les_rejets_sont_refuses_pour_leur_cause() {
    let mut rejets: Vec<(String, String)> = std::fs::read_dir(repertoire())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("rejet-"))
        .map(|n| (n.clone(), lire(&n)))
        .collect();
    assert!(rejets.len() >= 21, "vecteurs de rejet introuvables");
    // Fins de ligne CRLF : construites ici (le dépôt normalise les fins de ligne des fichiers).
    rejets.push(("crlf".to_owned(), lire("etat.txt").replace('\n', "\r\n")));
    for (nom, texte) in rejets {
        assert_eq!(EtatFige::lire(&texte), Err(cause(&nom)), "{nom}");
    }
}
