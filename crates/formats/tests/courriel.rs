//! Analyseur MIME du courriel entrant (L4-29) : semences du fuzzing, propriétés et cas hostiles.
//! - toutes les semences `fuzz/seeds/courriel/*.eml` : `ok-*` acceptées, `refus-*` refusées ;
//! - aucune panique sur des octets quelconques ou des semences mutées, invariants respectés ;
//! - un message bien formé redonne exactement ses pièces jointes, dans l'ordre.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use proptest::prelude::*;

use formats::courriel::{
    Courriel, LIMITES_ESSAI as LIMITES, Limites, Motif, Refus, TypeContenu, analyser,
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

/// Premier segment réservé par Windows (`NUL`, `COM1`, `nul.a`…).
fn reserve(nom: &str) -> bool {
    let segment = nom
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(segment.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (segment.len() == 4
            && (segment.starts_with("COM") || segment.starts_with("LPT"))
            && segment.ends_with(|c: char| ('1'..='9').contains(&c)))
}

fn invariants(courriel: &Courriel) {
    assert!(courriel.parties <= LIMITES.parties);
    let normales = courriel.pieces.iter().filter(|p| !p.en_ligne).count();
    assert!(normales <= LIMITES.pieces);
    assert!(courriel.pieces.len() - normales <= LIMITES.pieces_en_ligne);
    let (mut total, mut total_en_ligne) = (0, 0);
    for piece in &courriel.pieces {
        if piece.en_ligne {
            total_en_ligne += piece.octets.len();
        } else {
            total += piece.octets.len();
        }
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
        assert!(!piece.nom.starts_with(['.', ' ', '=', '+', '-', '@']));
        assert!(
            !piece
                .nom
                .contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        );
        assert!(!piece.nom.chars().any(char::is_control));
        assert!(!reserve(&piece.nom), "{}", piece.nom);
    }
    assert!(total <= LIMITES.taille_pieces && total_en_ligne <= LIMITES.taille_pieces);
    // Les écarts ont des rangs uniques, dans les parties lues.
    let mut rangs: Vec<_> = courriel.ecarts.iter().map(|e| e.rang).collect();
    rangs.sort_unstable();
    rangs.dedup();
    assert_eq!(rangs.len(), courriel.ecarts.len());
    assert!(rangs.iter().all(|r| (1..=courriel.parties).contains(r)));
    for e in &courriel.ecarts {
        if let Some(nom) = &e.nom {
            assert!(!nom.contains(['/', '\\', '<', '>', '"', '|', '?', '*']));
            assert!(!nom.chars().any(char::is_control));
            assert!(!nom.starts_with(['.', ' ', '=', '+', '-', '@']));
            assert!(!reserve(nom), "{nom}");
        }
    }
}

#[test]
fn semences_ok_et_refus() {
    let semences = semences();
    assert!(semences.len() >= 25);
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

fn motifs(c: &Courriel) -> Vec<Motif> {
    c.ecarts.iter().map(|e| e.motif).collect()
}

fn noms(semence: &str) -> Vec<String> {
    charger(semence).pieces.into_iter().map(|p| p.nom).collect()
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

    assert_eq!(noms("ok-nom-rfc2231.eml"), ["reçu mars.pdf"]);
    assert_eq!(noms("ok-nom-rfc2047.eml"), ["facture été.pdf"]);
    // Dans une chaîne entre guillemets, `\.` est une paire échappée (RFC 5322) : `..` sans séparateur.
    assert_eq!(noms("ok-nom-traversee.eml"), ["x..win.pdf", "con_.pdf"]);
    assert_eq!(noms("ok-quoted-printable.eml"), ["q.pdf"]);
    // Formules de tableur et noms réservés neutralisés.
    assert_eq!(
        noms("ok-noms-formules-et-reserves.eml"),
        ["_=cmd_calc.pdf", "_@SUM(A1).pdf", "NUL_.a.pdf", "_-2+3.pdf"]
    );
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
    assert_eq!(motifs(&c), [Motif::TypeNonAdmis; 3]);
    // Le nom d'une partie écartée est consigné, assaini, avec son extension.
    assert_eq!(c.ecarts[0].nom.as_deref(), Some("facture.pdf"));

    // Corps actif (script, iframe, image distante) : jamais lu, aucune pièce.
    let c = charger("ok-html-actif.eml");
    assert_eq!((c.pieces.len(), c.ecarts.len()), (0, 0));
    assert_eq!(
        motifs(&charger("ok-message-joint.eml")),
        [Motif::TypeNonAdmis]
    );
    assert_eq!(
        motifs(&charger("ok-codage-inconnu.eml")),
        [Motif::CodageInconnu]
    );
    assert_eq!(
        motifs(&charger("ok-base64-illisible.eml")),
        [Motif::Illisible]
    );
    assert_eq!(charger("ok-from-ambigu.eml").expediteur, None);
}

/// Structures de messages des clients courants (courriels inventés, domaines `.invalid`) : de
/// nombreux en-têtes au niveau du message (Received, DKIM, ARC, X-*), `related`, `alternative`.
#[test]
fn structures_des_clients_courants() {
    let c = charger("ok-structure-outlook.eml");
    assert_eq!(
        c.expediteur.as_deref(),
        Some("compta@societe-exemple.invalid")
    );
    assert_eq!(c.pieces.len(), 2);
    assert_eq!(c.pieces[0].nom, "image001.png");
    assert!(c.pieces[0].en_ligne);
    assert_eq!(c.pieces[1].nom, "Facture 2029-001.pdf");
    assert!(!c.pieces[1].en_ligne);
    assert_eq!(c.ecarts, []);

    let c = charger("ok-structure-gmail.eml");
    assert_eq!(c.expediteur.as_deref(), Some("client@gmail.invalid"));
    assert_eq!(c.pieces.len(), 1);
    // `Content-ID` mais disposition « attachment » : une vraie pièce jointe, pas une image en ligne.
    assert!(!c.pieces[0].en_ligne);

    let c = charger("ok-structure-apple-mail.eml");
    assert_eq!(c.pieces.len(), 1);
    assert_eq!(c.pieces[0].nom, "IMG_0001.jpg");
    assert_eq!(c.pieces[0].type_contenu, TypeContenu::Jpeg);
    assert_eq!(c.parties, 6);
}

#[test]
fn logos_en_ligne_nombreux_ne_refusent_pas_le_message() {
    let c = charger("ok-logos-en-ligne-nombreux.eml");
    assert_eq!(c.pieces.iter().filter(|p| p.en_ligne).count(), 3);
    assert_eq!(c.pieces.iter().filter(|p| !p.en_ligne).count(), 1);
    assert_eq!(motifs(&c), [Motif::EnLignePlafond; 7]);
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
        refus("refus-entetes-partie.eml"),
        Some(Refus::EntetesTropGrands)
    );
    assert_eq!(
        refus("refus-piece-trop-grande.eml"),
        Some(Refus::PieceTropGrande)
    );
    assert_eq!(refus("refus-vide.eml"), Some(Refus::Vide));
}

// ---------------------------------------------------------------------------------------------
// Messages MIME structurés : arbre de parties engendré, rendu en texte, comparé à un modèle.
// ---------------------------------------------------------------------------------------------

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(octets: &[u8]) -> String {
    let mut sortie = String::new();
    for bloc in octets.chunks(3) {
        let n = bloc
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, o)| a | (u32::from(*o) << (16 - 8 * i)));
        for i in 0..4 {
            sortie.push(if i <= bloc.len() {
                char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize])
            } else {
                '='
            });
        }
    }
    sortie
        .as_bytes()
        .chunks(76)
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// Quoted-printable minimal : tout octet hors `[A-Za-z0-9]` en `=XX`, coupure douce toutes les
/// 60 positions.
fn quoted_printable(octets: &[u8]) -> String {
    let mut sortie = String::new();
    for (i, o) in octets.iter().enumerate() {
        if i > 0 && i % 20 == 0 {
            sortie.push_str("=\r\n");
        }
        if o.is_ascii_alphanumeric() {
            sortie.push(char::from(*o));
        } else {
            let _ = write!(sortie, "={o:02X}");
        }
    }
    sortie
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Genre {
    Pdf,
    Jpeg,
    Png,
    Autre,
}

#[derive(Debug, Clone)]
enum Noeud {
    Texte,
    Piece {
        genre: Genre,
        qp: bool,
        en_ligne: bool,
        taille: usize,
        octet: u8,
        nom: String,
    },
    Multi(Vec<Noeud>),
}

fn contenu(genre: Genre, taille: usize, octet: u8) -> Vec<u8> {
    let mut v = match genre {
        Genre::Pdf => b"%PDF-1.7\n".to_vec(),
        Genre::Jpeg => vec![0xFF, 0xD8, 0xFF, 0xE0],
        Genre::Png => vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        Genre::Autre => b"MZ".to_vec(),
    };
    v.extend(std::iter::repeat_n(octet, taille));
    v
}

fn noeud() -> impl Strategy<Value = Noeud> {
    let feuille = prop_oneof![
        1 => Just(Noeud::Texte),
        4 => (
            prop_oneof![Just(Genre::Pdf), Just(Genre::Jpeg), Just(Genre::Png), Just(Genre::Autre)],
            any::<bool>(),
            any::<bool>(),
            0usize..120,
            any::<u8>(),
            "[a-zA-Z0-9 ._=@+-]{0,20}",
        )
            .prop_map(|(genre, qp, en_ligne, taille, octet, nom)| Noeud::Piece {
                genre,
                qp,
                en_ligne,
                taille,
                octet,
                nom,
            }),
    ];
    feuille.prop_recursive(5, 24, 4, |interieur| {
        prop::collection::vec(interieur, 0..4).prop_map(Noeud::Multi)
    })
}

fn rendre(noeud: &Noeud, compteur: &mut usize) -> String {
    match noeud {
        Noeud::Texte => {
            "Content-Type: text/plain; charset=utf-8\r\n\r\nbonjour a tous\r\n".to_owned()
        }
        Noeud::Piece {
            genre,
            qp,
            en_ligne,
            taille,
            octet,
            nom,
        } => {
            let octets = contenu(*genre, *taille, *octet);
            let (codage, corps) = if *qp {
                ("quoted-printable", quoted_printable(&octets))
            } else {
                ("base64", base64(&octets))
            };
            // L'en-tête annoncé est faux exprès : seule la signature compte.
            let dispo = if *en_ligne {
                format!(
                    "Content-ID: <{nom}@x.invalid>\r\nContent-Disposition: inline; filename=\"{nom}\"\r\n"
                )
            } else {
                format!("Content-Disposition: attachment; filename=\"{nom}\"\r\n")
            };
            format!(
                "Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: {codage}\r\n{dispo}\r\n{corps}\r\n"
            )
        }
        Noeud::Multi(enfants) => {
            *compteur += 1;
            let frontiere = format!("FRONTIERE-{compteur}");
            let mut m = format!(
                "Content-Type: multipart/mixed; boundary=\"{frontiere}\"\r\n\r\npreambule\r\n"
            );
            for e in enfants {
                let _ = write!(m, "--{frontiere}\r\n");
                m.push_str(&rendre(e, compteur));
            }
            let _ = write!(m, "--{frontiere}--\r\nepilogue\r\n");
            m
        }
    }
}

const BORNES_MODELE: Limites = Limites {
    taille_message: 1 << 20,
    taille_entetes_message: 4096,
    nombre_entetes_message: 50,
    profondeur: 3,
    parties: 12,
    taille_entetes: 1024,
    nombre_entetes: 20,
    pieces: 3,
    pieces_en_ligne: 2,
    taille_piece: 80,
    taille_pieces: 150,
    longueur_nom: 40,
};

struct Etat {
    parties: usize,
    normales: usize,
    octets: usize,
    en_ligne: usize,
    octets_en_ligne: usize,
    gardees: Vec<(Genre, bool, Vec<u8>)>,
    ecartees: usize,
}

impl Default for Etat {
    fn default() -> Self {
        // Le message lui-même est la partie 1.
        Self {
            parties: 1,
            normales: 0,
            octets: 0,
            en_ligne: 0,
            octets_en_ligne: 0,
            gardees: Vec::new(),
            ecartees: 0,
        }
    }
}

/// Modèle de l'analyseur : le refus attendu, **dans l'ordre où les bornes sont appliquées**
/// (profondeur du conteneur, puis budget de parties de ce conteneur, puis ses enfants dans
/// l'ordre du document ; pour une pièce : nombre, taille, cumul).
fn simuler(n: &Noeud, profondeur: usize, e: &mut Etat) -> Result<(), Refus> {
    let l = &BORNES_MODELE;
    match n {
        Noeud::Texte => Ok(()),
        Noeud::Multi(enfants) => {
            if profondeur >= l.profondeur {
                return Err(Refus::TropProfond);
            }
            if enfants.len() > l.parties.saturating_sub(e.parties) {
                return Err(Refus::TropDeParties);
            }
            e.parties += enfants.len();
            for enfant in enfants {
                simuler(enfant, profondeur + 1, e)?;
            }
            Ok(())
        }
        Noeud::Piece {
            genre,
            en_ligne,
            taille,
            octet,
            ..
        } => {
            if *genre == Genre::Autre {
                e.ecartees += 1;
                return Ok(());
            }
            let octets = contenu(*genre, *taille, *octet);
            // Seule une image (JPEG, PNG) peut être « en ligne » ; un PDF est une pièce normale.
            let en_ligne = *en_ligne && *genre != Genre::Pdf;
            if en_ligne {
                if e.en_ligne >= l.pieces_en_ligne
                    || octets.len() > l.taille_piece
                    || e.octets_en_ligne + octets.len() > l.taille_pieces
                {
                    e.ecartees += 1;
                    return Ok(());
                }
                e.en_ligne += 1;
                e.octets_en_ligne += octets.len();
            } else {
                if e.normales >= l.pieces {
                    return Err(Refus::TropDePieces);
                }
                if octets.len() > l.taille_piece {
                    return Err(Refus::PieceTropGrande);
                }
                e.octets += octets.len();
                if e.octets > l.taille_pieces {
                    return Err(Refus::PiecesTropGrandes);
                }
                e.normales += 1;
            }
            e.gardees.push((*genre, en_ligne, octets));
            Ok(())
        }
    }
}

fn type_du_genre(g: Genre) -> TypeContenu {
    match g {
        Genre::Pdf => TypeContenu::Pdf,
        Genre::Jpeg => TypeContenu::Jpeg,
        _ => TypeContenu::Png,
    }
}

/// Le générateur exerce les deux issues (acceptés et refusés) en proportion utile.
#[test]
fn le_modele_exerce_acceptes_et_refus() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let (mut acceptes, mut refuses, mut ecartes) = (0, 0, 0);
    for _ in 0..400 {
        let racine = noeud().new_tree(&mut runner).unwrap().current();
        let mut etat = Etat::default();
        let ok = simuler(&racine, 0, &mut etat).is_ok();
        if ok {
            acceptes += 1;
            ecartes += usize::from(etat.ecartees > 0);
        } else {
            refuses += 1;
        }
    }
    assert!(
        acceptes >= 60 && refuses >= 60 && ecartes >= 20,
        "{acceptes} {refuses} {ecartes}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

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

    /// MIME structuré (conteneurs imbriqués, frontières, deux codages, en-têtes d'annonce faux,
    /// images en ligne) : le résultat est celui du modèle, dépassements de bornes compris.
    #[test]
    fn mime_structure_conforme_au_modele(racine in noeud(), lf in any::<bool>()) {
        let mut compteur = 0;
        let mut message = format!("From: p@exemple.invalid\r\nMessage-ID: <p@exemple.invalid>\r\n{}", rendre(&racine, &mut compteur));
        if matches!(racine, Noeud::Piece { .. }) {
            // Sans frontière, la fin de ligne finale appartient au corps (RFC 2045, quoted-printable).
            message.truncate(message.len() - 2);
        }
        if lf {
            message = message.replace("\r\n", "\n");
        }
        let mut etat = Etat::default();
        let attendu = simuler(&racine, 0, &mut etat);
        let resultat = analyser(message.as_bytes(), &BORNES_MODELE);
        match (attendu, resultat) {
            (Ok(()), Ok(c)) => {
                prop_assert_eq!(c.parties, etat.parties);
                prop_assert_eq!(c.pieces.len(), etat.gardees.len());
                prop_assert_eq!(c.ecarts.len(), etat.ecartees);
                for (rendue, (genre, en_ligne, octets)) in c.pieces.iter().zip(&etat.gardees) {
                    prop_assert_eq!(&rendue.octets, octets);
                    prop_assert_eq!(rendue.type_contenu, type_du_genre(*genre));
                    prop_assert_eq!(rendue.en_ligne, *en_ligne);
                    prop_assert!(rendue.nom.len() <= BORNES_MODELE.longueur_nom.max(9));
                }
                prop_assert_eq!(c.expediteur.as_deref(), Some("p@exemple.invalid"));
            }
            (attendu, resultat) => {
                // Même refus que le modèle, ou même succès : tout autre cas est un échec.
                prop_assert_eq!(attendu, resultat.map(|_| ()));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Échelle : temps linéaire sur des entrées de plusieurs mégaoctets (une régression quadratique
// prendrait bien plus que la borne, large pour une compilation de débogage en parallèle).
// ---------------------------------------------------------------------------------------------

const GRANDES: Limites = Limites {
    taille_message: 64 << 20,
    taille_entetes_message: 64 << 10,
    nombre_entetes_message: 500,
    profondeur: 16,
    parties: 1_000_000,
    taille_entetes: 4096,
    nombre_entetes: 50,
    pieces: 10,
    pieces_en_ligne: 10,
    taille_piece: 16 << 20,
    taille_pieces: 32 << 20,
    longueur_nom: 100,
};

/// Marge très large (une version quadratique prendrait des dizaines de minutes sur ces tailles) :
/// le test ne dépend pas de la charge de la machine d'intégration continue.
const BUDGET: Duration = Duration::from_secs(60);

fn chronometre<T>(f: impl FnOnce() -> T) -> T {
    let debut = Instant::now();
    let resultat = f();
    assert!(
        debut.elapsed() < BUDGET,
        "trop lent : {:?}",
        debut.elapsed()
    );
    resultat
}

#[test]
fn ordre_des_bornes() {
    let champs = |n: usize| {
        let mut texte = String::new();
        for i in 0..n {
            let _ = write!(texte, "X-{i}: v\r\n");
        }
        texte
    };
    // Vide, puis taille du message, avant toute lecture d'en-tête.
    assert_eq!(analyser(b"", &LIMITES).err(), Some(Refus::Vide));
    let trop_gros = format!("{}\r\n{}", champs(400), "x".repeat(70_000));
    assert_eq!(
        analyser(trop_gros.as_bytes(), &LIMITES).err(),
        Some(Refus::TropGrand)
    );
    // En-têtes du message avant toute partie.
    let parties = "--b\r\n\r\n".repeat(60);
    let m = format!(
        "{}Content-Type: multipart/mixed; boundary=b\r\n\r\n{parties}",
        champs(400)
    );
    assert_eq!(
        analyser(m.as_bytes(), &LIMITES).err(),
        Some(Refus::EntetesTropGrands)
    );
    // Profondeur du conteneur avant son budget de parties.
    let m = format!("Content-Type: multipart/mixed; boundary=b\r\n\r\n{parties}");
    let plat = Limites {
        profondeur: 0,
        ..LIMITES
    };
    assert_eq!(
        analyser(m.as_bytes(), &plat).err(),
        Some(Refus::TropProfond)
    );
    assert_eq!(
        analyser(m.as_bytes(), &LIMITES).err(),
        Some(Refus::TropDeParties)
    );
}

#[test]
fn un_million_de_received_est_refuse_vite() {
    let message = "Received: from a by b\r\n".repeat(1_000_000);
    let resultat = chronometre(|| analyser(message.as_bytes(), &GRANDES));
    assert_eq!(resultat.err(), Some(Refus::EntetesTropGrands));
}

#[test]
fn cent_mille_lignes_de_frontiere() {
    let entete = "Content-Type: multipart/mixed; boundary=b\r\n\r\n";
    let message = format!("{entete}{}--b--\r\n", "--b\r\n\r\n".repeat(100_000));
    // Budget de parties large : 200 000 parties vides lues en temps linéaire.
    let c =
        chronometre(|| analyser(message.as_bytes(), &GRANDES)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(c.parties, 100_001);
    // Budget serré : refus dès le dépassement.
    let resultat = chronometre(|| analyser(message.as_bytes(), &LIMITES_GRANDES_PARTIES_FAIBLES));
    assert_eq!(resultat.err(), Some(Refus::TropDeParties));
}

const LIMITES_GRANDES_PARTIES_FAIBLES: Limites = Limites {
    parties: 50,
    ..GRANDES
};

#[test]
fn base64_de_blancs_et_corps_sans_fin_de_ligne() {
    let blancs = " \r\n".repeat(3_000_000);
    let message = format!(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{blancs}\r\n--b--\r\n"
    );
    let c =
        chronometre(|| analyser(message.as_bytes(), &GRANDES)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((c.pieces.len(), motifs(&c)), (0, vec![Motif::TypeNonAdmis]));
    // Une seule ligne de 10 Mo, sans retour à la ligne, dans l'en-tête puis dans le corps.
    let ligne = "a".repeat(10 << 20);
    let en_tete = format!("X: {ligne}");
    assert_eq!(
        chronometre(|| analyser(en_tete.as_bytes(), &GRANDES)).err(),
        Some(Refus::EntetesTropGrands)
    );
    let corps = format!("Content-Type: text/plain\r\n\r\n{ligne}");
    assert!(chronometre(|| analyser(corps.as_bytes(), &GRANDES)).is_ok());
}

#[test]
fn imbrication_maximale_avec_un_gros_contenu() {
    let mut message = format!(
        "Content-Type: text/plain\r\n\r\n{}\r\n",
        "x\r\n".repeat(500_000)
    );
    for i in (0..16).rev() {
        message = format!(
            "Content-Type: multipart/mixed; boundary=\"B{i}\"\r\n\r\n--B{i}\r\n{message}\r\n--B{i}--\r\n"
        );
    }
    let c =
        chronometre(|| analyser(message.as_bytes(), &GRANDES)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(c.parties, 17);
}

#[test]
fn nom_aux_mots_codes_et_parametres_innombrables() {
    let mots = "=?".repeat(30_000);
    let mut continues = String::new();
    for i in 0..30_000 {
        let _ = write!(continues, "; filename*{i}=a");
    }
    let message = format!(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: application/pdf; name=\"{mots}\"{continues}\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0x\r\n--b--\r\n"
    );
    let resultat = chronometre(|| analyser(message.as_bytes(), &GRANDES));
    // L'en-tête de partie dépasse 4 Ko : refus, sans lenteur.
    assert_eq!(resultat.err(), Some(Refus::EntetesTropGrands));
    let large = Limites {
        taille_entetes: 1 << 20,
        nombre_entetes: 100,
        ..GRANDES
    };
    assert!(chronometre(|| analyser(message.as_bytes(), &large)).is_ok());
}
