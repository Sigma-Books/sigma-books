//! Analyseur MIME du courriel entrant (L4-29) : semences du fuzzing, propriétés et cas hostiles.
//! - toutes les semences `fuzz/seeds/courriel/*.eml` : `ok-*` acceptées, `refus-*` refusées ;
//! - aucune panique sur des octets quelconques ou des semences mutées, invariants respectés ;
//! - un message bien formé redonne exactement ses pièces jointes, dans l'ordre.

use std::fs;
use std::path::Path;

use proptest::prelude::*;

use formats::courriel::{Courriel, Ecarts, Limites, Refus, TypeContenu, analyser};

/// Mêmes bornes que la cible de fuzzing.
const LIMITES: Limites = Limites {
    taille_message: 64 * 1024,
    profondeur: 6,
    parties: 32,
    taille_entetes: 2_048,
    nombre_entetes: 40,
    pieces: 4,
    taille_piece: 16 * 1024,
    taille_pieces: 32 * 1024,
    longueur_nom: 64,
};

fn semences() -> Vec<(String, Vec<u8>)> {
    let dossier = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds/courriel");
    let mut semences: Vec<_> = fs::read_dir(dossier)
        .unwrap_or_else(|e| panic!("dossier des semences : {e}"))
        .map(|entree| {
            let chemin = entree.unwrap_or_else(|e| panic!("entrée : {e}")).path();
            let nom = chemin
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let octets = fs::read(&chemin).unwrap_or_else(|e| panic!("{nom} : {e}"));
            (nom, octets)
        })
        .collect();
    semences.sort();
    semences
}

fn invariants(courriel: &Courriel) {
    assert!(courriel.parties <= LIMITES.parties);
    assert!(courriel.pieces.len() <= LIMITES.pieces);
    let mut total = 0;
    for piece in &courriel.pieces {
        total += piece.octets.len();
        assert!(piece.octets.len() <= LIMITES.taille_piece);
        assert_eq!(
            TypeContenu::reconnaitre(&piece.octets),
            Some(piece.type_contenu)
        );
        assert!(piece.nom.len() <= LIMITES.longueur_nom.max(9));
        assert!(
            piece
                .nom
                .ends_with(&format!(".{}", piece.type_contenu.extension()))
        );
        assert!(!piece.nom.starts_with(['.', ' ']));
        assert!(
            !piece
                .nom
                .contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        );
        assert!(!piece.nom.chars().any(char::is_control));
    }
    assert!(total <= LIMITES.taille_pieces);
}

#[test]
fn semences_ok_et_refus() {
    let semences = semences();
    assert!(semences.len() >= 20);
    for (nom, octets) in semences {
        let resultat = analyser(&octets, &LIMITES);
        if nom.starts_with("ok-") {
            invariants(&resultat.unwrap_or_else(|e| panic!("{nom} refusée : {e}")));
        } else {
            assert!(nom.starts_with("refus-"), "{nom}");
            assert!(resultat.is_err(), "{nom} acceptée");
        }
    }
}

fn lire(nom: &str) -> Vec<u8> {
    let chemin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fuzz/seeds/courriel")
        .join(nom);
    fs::read(chemin).unwrap_or_else(|e| panic!("{nom} : {e}"))
}

fn charger(nom: &str) -> Courriel {
    analyser(&lire(nom), &LIMITES).unwrap_or_else(|e| panic!("{nom} refusée : {e}"))
}

#[test]
fn semences_cas_hostiles_resultats_exacts() {
    let c = charger("ok-pdf-base64.eml");
    assert_eq!(c.expediteur.as_deref(), Some("client@exemple.invalid"));
    assert_eq!(
        c.identifiant_message.as_deref(),
        Some("graine-1@exemple.invalid")
    );
    assert_eq!(c.pieces.len(), 1);
    assert_eq!(c.pieces[0].nom, "facture.pdf");

    let noms = |s: &str| {
        charger(s)
            .pieces
            .into_iter()
            .map(|p| p.nom)
            .collect::<Vec<_>>()
    };
    assert_eq!(noms("ok-nom-rfc2231.eml"), ["reçu mars.pdf"]);
    assert_eq!(noms("ok-nom-rfc2047.eml"), ["facture été.pdf"]);
    // Dans une chaîne entre guillemets, `\.` est une paire échappée (RFC 5322) : `..` sans séparateur.
    assert_eq!(noms("ok-nom-traversee.eml"), ["x..win.pdf", "con_.pdf"]);
    assert_eq!(noms("ok-quoted-printable.eml"), ["q.pdf"]);
    // Texte bidirectionnel, retours à la ligne et NUL retirés : ni injection ni inversion.
    let bidi = noms("ok-nom-bidi-et-controles.eml");
    assert_eq!(bidi.len(), 1);
    assert!(
        !bidi[0].contains(['\u{202E}', '\r', '\n', '\0']),
        "{bidi:?}"
    );

    let c = charger("ok-type-deguise.eml");
    assert_eq!(c.pieces.len(), 1);
    assert_eq!(c.pieces[0].nom, "vrai.pdf");
    assert_eq!(
        c.ecarts,
        Ecarts {
            type_non_admis: 3,
            ..Ecarts::default()
        }
    );

    // Corps actif (script, iframe, image distante) : jamais lu, aucune pièce.
    let c = charger("ok-html-actif.eml");
    assert_eq!((c.pieces.len(), c.ecarts), (0, Ecarts::default()));
    assert_eq!(charger("ok-message-joint.eml").ecarts.type_non_admis, 1);
    assert_eq!(charger("ok-codage-inconnu.eml").ecarts.codage_inconnu, 1);
    assert_eq!(charger("ok-base64-illisible.eml").ecarts.illisibles, 1);
    assert_eq!(charger("ok-from-ambigu.eml").expediteur, None);
}

#[test]
fn refus_precis_des_semences() {
    let refus = |s: &str| analyser(&lire(s), &LIMITES).err();
    assert_eq!(refus("refus-trop-profond.eml"), Some(Refus::TropProfond));
    assert_eq!(
        refus("refus-trop-de-parties.eml"),
        Some(Refus::TropDeParties)
    );
    assert_eq!(refus("refus-trop-de-pieces.eml"), Some(Refus::TropDePieces));
    assert_eq!(
        refus("refus-entetes-nombreux.eml"),
        Some(Refus::EntetesTropGrands)
    );
    assert_eq!(
        refus("refus-piece-trop-grande.eml"),
        Some(Refus::PieceTropGrande)
    );
    assert_eq!(refus("refus-vide.eml"), Some(Refus::Vide));
}

/// Message `multipart/mixed` bien formé : une pièce jointe par élément, en base64.
fn construire(pieces: &[(Vec<u8>, String)]) -> Vec<u8> {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut m = String::from(
        "From: p@exemple.invalid\r\nContent-Type: multipart/mixed; boundary=\"PROP\"\r\n\r\n",
    );
    for (octets, nom) in pieces {
        let mut b64 = String::new();
        for bloc in octets.chunks(3) {
            let n = bloc
                .iter()
                .enumerate()
                .fold(0u32, |a, (i, o)| a | (u32::from(*o) << (16 - 8 * i)));
            for i in 0..4 {
                b64.push(if i <= bloc.len() {
                    char::from(A[((n >> (18 - 6 * i)) & 63) as usize])
                } else {
                    '='
                });
            }
        }
        m.extend([
            "--PROP\r\nContent-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\n",
            "Content-Disposition: attachment; filename=\"",
            nom,
            "\"\r\n\r\n",
            &b64,
            "\r\n",
        ]);
    }
    m.push_str("--PROP--\r\n");
    m.into_bytes()
}

fn piece_strategie() -> impl Strategy<Value = (Vec<u8>, String)> {
    let signature = prop_oneof![
        Just(b"%PDF-1.7\n".to_vec()),
        Just(vec![0xFF, 0xD8, 0xFF, 0xE0]),
        Just(vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
    ];
    (
        signature,
        prop::collection::vec(any::<u8>(), 0..600),
        "[a-zA-Z0-9 ._()-]{1,40}",
    )
        .prop_map(|(mut tete, queue, nom)| {
            tete.extend(queue);
            (tete, nom)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn octets_quelconques_sans_panique(octets in prop::collection::vec(any::<u8>(), 0..3000)) {
        if let Ok(c) = analyser(&octets, &LIMITES) {
            invariants(&c);
        }
    }

    #[test]
    fn semences_mutees_sans_panique(
        indice in any::<prop::sample::Index>(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0u8..3), 0..12),
    ) {
        let semences = semences();
        let mut octets = semences[indice.index(semences.len())].1.clone();
        for (position, valeur, genre) in edits {
            if octets.is_empty() { break; }
            let p = position.index(octets.len());
            match genre {
                0 => octets[p] = valeur,
                1 => octets.insert(p, valeur),
                _ => { octets.remove(p); }
            }
        }
        if let Ok(c) = analyser(&octets, &LIMITES) {
            invariants(&c);
        }
    }

    #[test]
    fn message_bien_forme_redonne_ses_pieces(pieces in prop::collection::vec(piece_strategie(), 0..=4)) {
        let message = construire(&pieces);
        let c = analyser(&message, &LIMITES).map_err(|e| TestCaseError::fail(e.to_string()))?;
        invariants(&c);
        prop_assert_eq!(c.pieces.len(), pieces.len());
        for (rendue, (octets, _)) in c.pieces.iter().zip(&pieces) {
            prop_assert_eq!(&rendue.octets, octets);
        }
        prop_assert_eq!(c.expediteur.as_deref(), Some("p@exemple.invalid"));
    }
}
