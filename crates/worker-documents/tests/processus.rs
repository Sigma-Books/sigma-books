//! Le binaire du bac à sable de bout en bout, par ses deux tubes : une requête sur l'entrée
//! standard, **un** message sur la sortie standard, rien sur l'erreur standard, aucun
//! environnement (menaces F4.4, F4.5).

// Aides de test : `unwrap` et `expect` y sont permis (clippy.toml ne couvre que les `#[test]`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod commun;

use std::io::Write;
use std::process::Stdio;

use commun::fabrique::{Pdf, jpeg_valide, png_valide};
use commun::{LIMITES, jpeg, png};
use worker_documents::{
    CodeErreur, EnteteRequete, ErreurMessage, FormatImage, Limites, Reponse, Requete, Resultat,
    TypeReel, ecrire_requete, lire_message,
};

struct Sortie {
    succes: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Lance le binaire **sans environnement**, lui écrit `entree`, ferme son entrée.
fn lancer(entree: &[u8]) -> Sortie {
    let mut enfant = commun::processus::commande_worker()
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = enfant.stdin.take().unwrap();
    // Le processus peut se terminer avant d'avoir tout lu (requête refusée) : EPIPE toléré.
    let _ = stdin.write_all(entree);
    drop(stdin);
    let sortie = enfant.wait_with_output().unwrap();
    Sortie {
        succes: sortie.status.success(),
        stdout: sortie.stdout,
        stderr: sortie.stderr,
    }
}

fn requete(fichier: Vec<u8>) -> Vec<u8> {
    let mut tube = Vec::new();
    ecrire_requete(
        &mut tube,
        &Requete {
            correlation: 4242,
            limites: LIMITES,
            fichier,
        },
    )
    .unwrap();
    tube
}

/// Réponse du processus : un message borné, valide, de la corrélation attendue.
fn reponse(sortie: &Sortie) -> Reponse {
    assert!(sortie.succes);
    assert!(sortie.stderr.is_empty(), "rien sur l'erreur standard");
    let contenu = lire_message(&mut sortie.stdout.as_slice(), LIMITES.taille_sortie).unwrap();
    Reponse::decoder(&contenu, &LIMITES, 4242).unwrap()
}

fn code(fichier: Vec<u8>) -> CodeErreur {
    match reponse(&lancer(&requete(fichier))).resultat {
        Resultat::Erreur(code) => code,
        Resultat::Succes(_) => panic!("succès inattendu"),
    }
}

/// Les trois types admis sont rasterisés en PNG par le processus confiné.
#[test]
fn fichiers_admis_sont_rasterises() {
    exiger_confinement!();
    for (fichier, type_reel, pages) in [
        (Pdf::nouveau().octets(), TypeReel::Pdf, 1),
        (png_valide(64, 48, &[], &[]), TypeReel::Png, 1),
        (jpeg_valide(64, 48, &[], &[]), TypeReel::Jpeg, 1),
    ] {
        let sortie = lancer(&requete(fichier));
        let succes = match reponse(&sortie).resultat {
            Resultat::Succes(s) => s,
            Resultat::Erreur(c) => panic!("{type_reel:?} refusé : {c}"),
        };
        assert_eq!((succes.type_reel, succes.pages), (type_reel, pages));
        assert!(succes.images.iter().all(|i| i.format == FormatImage::Png));
    }
}

#[test]
fn type_reel_et_non_extension() {
    exiger_confinement!();
    assert_eq!(
        code(b"MZ\x90\0\x03 facture.pdf".to_vec()),
        CodeErreur::TypeNonAdmis
    );
    assert_eq!(
        code(b"<html><script>%PDF-</script>".to_vec()),
        CodeErreur::TypeNonAdmis
    );
    assert_eq!(code(Vec::new()), CodeErreur::TypeNonAdmis);
    assert_eq!(code(b"PK\x03\x04 zip".to_vec()), CodeErreur::TypeNonAdmis);
}

#[test]
fn image_geante_ou_en_tete_illisible() {
    exiger_confinement!();
    assert_eq!(code(png(4_001, 10)), CodeErreur::DimensionsExcessives);
    assert_eq!(code(png(4_000, 3_000)), CodeErreur::DimensionsExcessives);
    assert_eq!(
        code(png(0x7FFF_FFFF, 0x7FFF_FFFF)),
        CodeErreur::DimensionsExcessives
    );
    assert_eq!(code(jpeg(65_535, 65_535)), CodeErreur::DimensionsExcessives);
    assert_eq!(code(png(0, 5)), CodeErreur::DocumentInvalide);
    let mut tronque = png(10, 10);
    tronque.truncate(20);
    assert_eq!(code(tronque), CodeErreur::DocumentInvalide);
}

#[test]
fn requete_invalide_sans_reponse_ni_trace() {
    exiger_confinement!();
    let valide = requete(png(1, 1));
    let mut mauvaise_version = valide.clone();
    mauvaise_version[1] = 7;
    let mut en_trop = valide.clone();
    en_trop.push(0);
    let tronquee = valide[..valide.len() - 3].to_vec();
    // Fichier plus grand que la borne : refusé avant d'être lu.
    let mut geant = EnteteRequete {
        correlation: 1,
        limites: LIMITES,
        taille_fichier: LIMITES.taille_fichier + 1,
    }
    .encoder();
    geant.extend_from_slice(&vec![
        0u8;
        usize::try_from(LIMITES.taille_fichier).unwrap() + 1
    ]);
    let mut borne_nulle = valide.clone();
    borne_nulle[10..18].copy_from_slice(&0u64.to_be_bytes());
    for entree in [
        Vec::new(),
        b"n'importe quoi".to_vec(),
        mauvaise_version,
        en_trop,
        tronquee,
        geant,
        borne_nulle,
    ] {
        let sortie = lancer(&entree);
        assert!(!sortie.succes);
        assert!(sortie.stdout.is_empty(), "aucun message");
        assert!(sortie.stderr.is_empty(), "rien sur l'erreur standard");
    }
}

#[test]
fn la_sortie_respecte_la_borne_du_message() {
    exiger_confinement!();
    // Une borne de sortie plus petite que n'importe quelle réponse : le processus refuse
    // d'écrire plus que la borne.
    let petites = Limites {
        taille_sortie: 3,
        ..LIMITES
    };
    let mut tube = Vec::new();
    ecrire_requete(
        &mut tube,
        &Requete {
            correlation: 1,
            limites: petites,
            fichier: png(1, 1),
        },
    )
    .unwrap();
    let sortie = lancer(&tube);
    assert!(!sortie.succes);
    assert_eq!(sortie.stdout, Vec::<u8>::new());
}

#[test]
fn la_reponse_porte_la_correlation_de_la_requete() {
    exiger_confinement!();
    let sortie = lancer(&requete(png(1, 1)));
    let contenu = lire_message(&mut sortie.stdout.as_slice(), LIMITES.taille_sortie).unwrap();
    assert!(matches!(
        Reponse::decoder(&contenu, &LIMITES, 4243),
        Err(ErreurMessage::CorrelationInattendue)
    ));
}

/// Échec fermé, au niveau de `executer` : si `confiner` échoue, le fichier n'est **pas lu** (le
/// lecteur n'avance pas au-delà de l'en-tête), rien n'est écrit, et l'erreur est
/// `ErreurExecution::Confinement`.
#[test]
fn executer_ne_lit_pas_le_fichier_quand_le_confinement_echoue() {
    use std::io::Cursor;

    use worker_documents::{ErreurConfinement, ErreurExecution, LONGUEUR_ENTETE_REQUETE, executer};

    let octets = requete(png(1, 1));
    let mut entree = Cursor::new(octets.clone());
    let mut sortie = Vec::new();
    let mut appels = 0;
    let resultat = executer(&mut entree, &mut sortie, |_| {
        appels += 1;
        Err(ErreurConfinement::Seccomp)
    });
    assert_eq!(
        resultat,
        Err(ErreurExecution::Confinement(ErreurConfinement::Seccomp))
    );
    assert_eq!(appels, 1);
    assert_eq!(sortie, Vec::<u8>::new());
    let lus = usize::try_from(entree.position()).unwrap();
    assert!(
        lus <= LONGUEUR_ENTETE_REQUETE && lus < octets.len(),
        "{lus} octets lus sur {} : le fichier a été lu",
        octets.len()
    );
}
