//! Tubes : bornes appliquées avant lecture, message unique, mémoire réservée au rythme des
//! octets reçus (ADR 0035 points 1.8 et 4 ; menace F4.8).

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::io::{self, Cursor, Read};

use commun::LIMITES;
use worker_documents::{
    ErreurMessage, Limites, Requete, ecrire_message, ecrire_requete, lire_message, lire_requete,
};

/// Lecteur qui compte les octets réellement servis.
struct Compteur<R> {
    interne: R,
    lus: usize,
}

impl<R: Read> Read for Compteur<R> {
    fn read(&mut self, tampon: &mut [u8]) -> io::Result<usize> {
        let n = self.interne.read(tampon)?;
        self.lus += n;
        Ok(n)
    }
}

/// Lecteur qui répond d'abord `Interrupted`, puis sert les octets un par un.
struct Capricieux {
    octets: Vec<u8>,
    position: usize,
    interrompu: bool,
}

impl Read for Capricieux {
    fn read(&mut self, tampon: &mut [u8]) -> io::Result<usize> {
        self.interrompu = !self.interrompu;
        if self.interrompu {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match (self.octets.get(self.position), tampon.first_mut()) {
            (Some(octet), Some(case)) => {
                *case = *octet;
                self.position += 1;
                Ok(1)
            }
            _ => Ok(0),
        }
    }
}

fn message(contenu: &[u8]) -> Vec<u8> {
    let mut m = u32::try_from(contenu.len()).unwrap().to_be_bytes().to_vec();
    m.extend_from_slice(contenu);
    m
}

#[test]
fn message_aller_retour() {
    let mut tube = Vec::new();
    ecrire_message(&mut tube, b"bonjour", 100).unwrap();
    assert_eq!(tube, b"\0\0\0\x07bonjour");
    assert_eq!(
        lire_message(&mut Cursor::new(&tube), 100),
        Ok(b"bonjour".to_vec())
    );
    assert_eq!(
        lire_message(&mut Cursor::new(message(b"")), 0),
        Ok(Vec::new())
    );
}

#[test]
fn lecture_tolerante_aux_interruptions_et_aux_lectures_courtes() {
    let mut tube = Capricieux {
        octets: message(b"abc"),
        position: 0,
        interrompu: false,
    };
    assert_eq!(lire_message(&mut tube, 10), Ok(b"abc".to_vec()));
}

#[test]
fn longueur_annoncee_trop_grande_refusee_sans_lire_le_reste() {
    let mut entree = Compteur {
        interne: Cursor::new(message(&[7u8; 5_000])),
        lus: 0,
    };
    let erreur = lire_message(&mut entree, 4_999).unwrap_err();
    assert_eq!(
        erreur,
        ErreurMessage::TropLong {
            annonce: 5_000,
            borne: 4_999
        }
    );
    assert_eq!(entree.lus, 4, "seule la longueur a été lue");
}

#[test]
fn annonce_mensongere_ne_reserve_rien_et_est_tronquee() {
    // 4 Gio annoncés, 10 octets reçus : refus par troncature (aucune réservation de 4 Gio).
    let mut tube = u32::MAX.to_be_bytes().to_vec();
    tube.extend_from_slice(&[1u8; 10]);
    assert_eq!(
        lire_message(&mut Cursor::new(tube), u32::MAX),
        Err(ErreurMessage::Tronque)
    );
}

#[test]
fn message_tronque_ou_absent() {
    assert_eq!(
        lire_message(&mut Cursor::new(Vec::new()), 10),
        Err(ErreurMessage::Tronque)
    );
    assert_eq!(
        lire_message(&mut Cursor::new(vec![0, 0]), 10),
        Err(ErreurMessage::Tronque)
    );
    let mut m = message(b"abcdef");
    m.truncate(8);
    assert_eq!(
        lire_message(&mut Cursor::new(m), 10),
        Err(ErreurMessage::Tronque)
    );
}

#[test]
fn un_seul_message() {
    let mut deux = message(b"a");
    deux.extend_from_slice(&message(b"b"));
    assert_eq!(
        lire_message(&mut Cursor::new(deux), 10),
        Err(ErreurMessage::OctetsEnTrop)
    );
    let mut un_octet = message(b"a");
    un_octet.push(0);
    assert_eq!(
        lire_message(&mut Cursor::new(un_octet), 10),
        Err(ErreurMessage::OctetsEnTrop)
    );
}

#[test]
fn ecriture_trop_longue_refusee_sans_rien_ecrire() {
    let mut tube = Vec::new();
    assert_eq!(
        ecrire_message(&mut tube, &[0u8; 11], 10),
        Err(ErreurMessage::TropLong {
            annonce: 11,
            borne: 10
        })
    );
    assert_eq!(tube, Vec::<u8>::new());
}

#[test]
fn erreur_d_ecriture_signalee() {
    struct Casse;
    impl io::Write for Casse {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        ecrire_message(&mut Casse, b"x", 10),
        Err(ErreurMessage::Es(io::ErrorKind::BrokenPipe))
    );
}

fn requete(fichier: Vec<u8>) -> Requete {
    Requete {
        correlation: 0xDEAD_BEEF,
        limites: LIMITES,
        fichier,
    }
}

#[test]
fn requete_aller_retour() {
    for fichier in [Vec::new(), b"%PDF-1.7 corps".to_vec(), vec![9u8; 100_000]] {
        let r = requete(fichier);
        let mut tube = Vec::new();
        ecrire_requete(&mut tube, &r).unwrap();
        assert_eq!(lire_requete(&mut Cursor::new(tube)), Ok(r));
    }
}

#[test]
fn requete_au_dela_de_la_borne_refusee_des_les_deux_cotes() {
    let trop = requete(vec![0u8; 100_001]);
    let mut tube = Vec::new();
    assert_eq!(
        ecrire_requete(&mut tube, &trop),
        Err(ErreurMessage::TropLong {
            annonce: 100_001,
            borne: 100_000
        })
    );
    assert_eq!(tube, Vec::<u8>::new());

    // Un superviseur défaillant qui enverrait quand même 100 001 octets : refus avant lecture.
    let mut brut = worker_documents::EnteteRequete {
        correlation: 1,
        limites: LIMITES,
        taille_fichier: 100_001,
    }
    .encoder();
    brut.extend_from_slice(&vec![0u8; 100_001]);
    let mut entree = Compteur {
        interne: Cursor::new(brut),
        lus: 0,
    };
    assert_eq!(
        lire_requete(&mut entree),
        Err(ErreurMessage::TropLong {
            annonce: 100_001,
            borne: 100_000
        })
    );
    assert_eq!(entree.lus, worker_documents::LONGUEUR_ENTETE_REQUETE);
}

#[test]
fn requete_invalide_refusee() {
    let mut tube = Vec::new();
    ecrire_requete(&mut tube, &requete(b"abc".to_vec())).unwrap();

    // Tronquée (dans l'en-tête, puis dans le fichier), octets en trop.
    assert_eq!(
        lire_requete(&mut Cursor::new(&tube[..10])),
        Err(ErreurMessage::Tronque)
    );
    assert_eq!(
        lire_requete(&mut Cursor::new(&tube[..tube.len() - 1])),
        Err(ErreurMessage::Tronque)
    );
    let mut en_trop = tube.clone();
    en_trop.push(0);
    assert_eq!(
        lire_requete(&mut Cursor::new(en_trop)),
        Err(ErreurMessage::OctetsEnTrop)
    );

    // Version inconnue.
    let mut version = tube.clone();
    version[1] = 9;
    assert_eq!(
        lire_requete(&mut Cursor::new(version)),
        Err(ErreurMessage::VersionInconnue(9))
    );

    // Borne nulle : refusée (et refusée aussi à l'écriture).
    let nulle = Limites {
        pixels: 0,
        ..LIMITES
    };
    let mauvaise = Requete {
        correlation: 1,
        limites: nulle,
        fichier: Vec::new(),
    };
    assert!(matches!(
        ecrire_requete(&mut Vec::new(), &mauvaise),
        Err(ErreurMessage::ChampInvalide(_))
    ));
}
