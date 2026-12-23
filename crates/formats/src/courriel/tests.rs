use super::*;

pub(super) const PDF: &[u8] = b"%PDF-1.4\n% piece synthetique\n";
pub(super) const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

pub(super) fn limites() -> Limites {
    Limites {
        taille_message: 1 << 20,
        profondeur: 4,
        parties: 20,
        taille_entetes: 4096,
        nombre_entetes: 40,
        pieces: 5,
        taille_piece: 1 << 16,
        taille_pieces: 1 << 17,
        longueur_nom: 60,
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 de test, lignes de 60 caractères.
pub(super) fn en_base64(octets: &[u8]) -> String {
    let mut sortie = String::new();
    for bloc in octets.chunks(3) {
        let b = [
            bloc[0],
            *bloc.get(1).unwrap_or(&0),
            *bloc.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= bloc.len() {
                sortie.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                sortie.push('=');
            }
        }
    }
    sortie
        .as_bytes()
        .chunks(60)
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

pub(super) fn jointe(nom: &str, type_: &str, octets: &[u8]) -> String {
    format!(
        "Content-Type: {type_}; name=\"{nom}\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"{nom}\"\r\n\r\n{}\r\n",
        en_base64(octets)
    )
}

pub(super) fn mixte(entetes: &str, parties: &[String]) -> Vec<u8> {
    let mut m = format!(
        "{entetes}MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"FR\"\r\n\r\npreambule\r\n"
    );
    for p in parties {
        m.push_str("--FR\r\n");
        m.push_str(p);
    }
    m.push_str("--FR--\r\nepilogue\r\n");
    m.into_bytes()
}

const CORPS: &str = "Content-Type: text/html; charset=utf-8\r\n\r\n<img src=\"http://exemple.invalid/x.png\"><script>alert(1)</script>\r\n";

#[test]
fn pieces_jointes_admises_et_corps_ignore() {
    let m = mixte(
        "From: Jean <Jean@Exemple.org>\r\nMessage-ID: <m1@exemple.org>\r\nSubject: =?utf-8?B?ZmFjdHVyZQ==?=\r\n",
        &[
            CORPS.to_owned(),
            jointe("facture.pdf", "application/pdf", PDF),
            jointe("photo.png", "image/png", PNG),
        ],
    );
    let c = analyser(&m, &limites()).unwrap();
    assert_eq!(c.expediteur.as_deref(), Some("jean@exemple.org"));
    assert_eq!(c.identifiant_message.as_deref(), Some("m1@exemple.org"));
    assert_eq!(c.parties, 4);
    assert_eq!(c.ecarts, Ecarts::default());
    assert_eq!(c.pieces.len(), 2);
    assert_eq!(
        c.pieces[0],
        PieceJointe {
            nom: "facture.pdf".into(),
            type_contenu: TypeContenu::Pdf,
            octets: PDF.to_vec()
        }
    );
    assert_eq!(c.pieces[1].type_contenu, TypeContenu::Png);
    assert_eq!(c.empreinte, <[u8; 32]>::from(Sha256::digest(&m)));
}

#[test]
fn le_type_vient_de_la_signature_pas_de_l_en_tete() {
    // Un exécutable annoncé « application/pdf » nommé « .pdf », et un PDF annoncé « text/plain ».
    let m = mixte(
        "",
        &[
            jointe("virus.pdf", "application/pdf", b"MZ\x90\x00 programme"),
            jointe("polyglotte.pdf", "application/pdf", b"<html>%PDF-1.4"),
            jointe("vrai.exe", "text/plain", PDF),
        ],
    );
    let c = analyser(&m, &limites()).unwrap();
    assert_eq!(c.ecarts.type_non_admis, 2);
    assert_eq!(c.pieces.len(), 1);
    assert_eq!(c.pieces[0].nom, "vrai.pdf");
    assert_eq!(c.pieces[0].type_contenu, TypeContenu::Pdf);
}

#[test]
fn noms_hostiles_assainis() {
    let m = mixte(
        "",
        &[
            jointe("../../etc/passwd", "application/pdf", PDF),
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename*=utf-8''%E2%80%AEfdp.exe\r\n\r\n%PDF-1.4\r\n".to_owned(),
            "Content-Type: application/pdf; name=\"=?utf-8?Q?fact=C3=A9=2Epdf?=\"\r\n\r\n%PDF-1.4\r\n".to_owned(),
        ],
    );
    let c = analyser(&m, &limites()).unwrap();
    let noms: Vec<_> = c.pieces.iter().map(|p| p.nom.as_str()).collect();
    assert_eq!(noms, ["passwd.pdf", "fdp.pdf", "facté.pdf"]);
}

#[test]
fn imbrication_alternative_et_message_joint() {
    let interne = "Content-Type: multipart/alternative; boundary=\"IN\"\r\n\r\n--IN\r\nContent-Type: text/plain\r\n\r\nbonjour\r\n--IN\r\nContent-Type: text/html\r\n\r\n<p>bonjour</p>\r\n--IN--\r\n".to_owned();
    let joint = "Content-Type: message/rfc822\r\n\r\nSubject: x\r\n\r\n%PDF-1.4\r\n".to_owned();
    let m = mixte(
        "",
        &[interne, joint, jointe("a.pdf", "application/pdf", PDF)],
    );
    let c = analyser(&m, &limites()).unwrap();
    assert_eq!(c.pieces.len(), 1);
    // Un message joint n'est pas ouvert : écarté, jamais analysé en profondeur.
    assert_eq!(c.ecarts.type_non_admis, 1);
}

#[test]
fn quoted_printable_et_encodages_simples() {
    let qp = "Content-Type: application/pdf; name=\"q.pdf\"\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n%PDF-1.4=0A=\r\nsuite=3D\r\n".to_owned();
    let brut = "Content-Type: application/pdf; name=\"b.pdf\"\r\nContent-Transfer-Encoding: 8bit\r\n\r\n%PDF-1.4 brut\r\n".to_owned();
    let inconnu = "Content-Type: application/pdf; name=\"u.pdf\"\r\nContent-Transfer-Encoding: x-uuencode\r\n\r\nbegin 644 a\r\n".to_owned();
    let c = analyser(&mixte("", &[qp, brut, inconnu]), &limites()).unwrap();
    assert_eq!(c.pieces[0].octets, b"%PDF-1.4\nsuite=");
    assert_eq!(c.pieces[1].octets, b"%PDF-1.4 brut");
    assert_eq!(c.ecarts.codage_inconnu, 1);
}

#[test]
fn contenu_illisible_ecarte_sans_refus() {
    let m = mixte(
        "",
        &[jointe("a.pdf", "application/pdf", PDF).replace("JVBERi", "JV*BERi")],
    );
    let c = analyser(&m, &limites()).unwrap();
    assert_eq!(c.pieces, []);
    assert_eq!(c.ecarts.illisibles, 1);
}

#[test]
fn expediteur_ambigu_ou_invalide_est_absent() {
    let c = analyser(
        &mixte("From: a@x.org\r\nFrom: b@x.org\r\n", &[]),
        &limites(),
    )
    .unwrap();
    assert_eq!(c.expediteur, None);
    let c = analyser(&mixte("From: \"a@x.org\"\r\n", &[]), &limites()).unwrap();
    assert_eq!(c.expediteur, None);
}

fn refus(m: &[u8], l: &Limites) -> Refus {
    analyser(m, l).unwrap_err()
}

#[test]
fn bornes_de_taille_de_nombre_et_de_profondeur() {
    let petit = Limites {
        taille_message: 100,
        ..limites()
    };
    assert_eq!(
        refus(&mixte("", &[CORPS.to_owned()]), &petit),
        Refus::TropGrand
    );
    assert_eq!(refus(b"", &limites()), Refus::Vide);

    let parties: Vec<String> = (0..6)
        .map(|i| jointe(&format!("{i}.pdf"), "application/pdf", PDF))
        .collect();
    assert_eq!(refus(&mixte("", &parties), &limites()), Refus::TropDePieces);
    let peu = Limites {
        parties: 5,
        ..limites()
    };
    assert_eq!(refus(&mixte("", &parties[..5]), &peu), Refus::TropDeParties);
    assert!(analyser(&mixte("", &parties[..4]), &peu).is_ok());

    let grosse = vec![b'%'; 1 << 12];
    let mut contenu = PDF.to_vec();
    contenu.extend_from_slice(&grosse);
    let m = mixte("", &[jointe("g.pdf", "application/pdf", &contenu)]);
    assert_eq!(
        refus(
            &m,
            &Limites {
                taille_piece: 1000,
                ..limites()
            }
        ),
        Refus::PieceTropGrande
    );
    let deux = mixte(
        "",
        &[
            jointe("1.pdf", "application/pdf", &contenu),
            jointe("2.pdf", "application/pdf", &contenu),
        ],
    );
    assert_eq!(
        refus(
            &deux,
            &Limites {
                taille_pieces: 5000,
                ..limites()
            }
        ),
        Refus::PiecesTropGrandes
    );

    // Boîtes russes : au-delà de la profondeur admise, refus ; jamais de récursion non bornée.
    let mut m = String::from("Content-Type: text/plain\r\n\r\nfond\r\n");
    for i in (0..20).rev() {
        m = format!(
            "Content-Type: multipart/mixed; boundary=\"B{i}\"\r\n\r\n--B{i}\r\n{m}\r\n--B{i}--\r\n"
        );
    }
    assert_eq!(refus(m.as_bytes(), &limites()), Refus::TropProfond);
    assert_eq!(
        refus(
            m.as_bytes(),
            &Limites {
                profondeur: 1000,
                parties: 1000,
                ..limites()
            }
        ),
        Refus::TropProfond
    );
}

#[test]
fn bornes_des_entetes() {
    let m = format!(
        "{}\r\n\r\ncorps",
        (0..41)
            .map(|i| format!("X-{i}: v"))
            .collect::<Vec<_>>()
            .join("\r\n")
    );
    assert_eq!(refus(m.as_bytes(), &limites()), Refus::EntetesTropGrands);
    let m = format!("X: {}\r\n\r\n", "a".repeat(5000));
    assert_eq!(refus(m.as_bytes(), &limites()), Refus::EntetesTropGrands);
}

#[test]
fn frontiere_absente_ou_fausse_ne_plante_pas() {
    for m in [
        "Content-Type: multipart/mixed\r\n\r\n--x\r\n\r\ny",
        "Content-Type: multipart/mixed; boundary=\"\"\r\n\r\n--\r\n",
        "Content-Type: multipart/mixed; boundary=zz\r\n\r\n--zz\r\nContent-Type: application/pdf\r\n\r\n%PDF-1.4\r\n",
        "Content-Type: multipart/mixed; boundary=zz\r\n\r\n--zzz\r\n--zz-\r\n",
    ] {
        assert!(analyser(m.as_bytes(), &limites()).is_ok(), "{m:?}");
    }
}

#[test]
fn message_sans_multipart_avec_une_seule_piece() {
    let m = format!(
        "From: a@x.org\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        en_base64(PNG)
    );
    let c = analyser(m.as_bytes(), &limites()).unwrap();
    assert_eq!(c.pieces[0].nom, "piece.png");
    assert_eq!(c.parties, 1);
}
