//! Client `ClamAV` du superviseur (L4 PR 4b ; ADR 0035 point 5, menace F4.7), **sans base**.
//!
//! - **Faux `clamd`** (toujours exécuté) : protocole `INSTREAM` (blocs bornés, fin à longueur nulle,
//!   octets reçus identiques à la pièce), verdicts `OK` / `FOUND` / `ERROR`, réponses tronquées,
//!   trop longues ou lentes, service injoignable, contrôle de démarrage (`PING`, date des
//!   signatures).
//! - **Vrai `clamd`** (si `SIGMA_TEST_CLAMAV_ADRESSE` désigne un service, comme le service de CI du
//!   job `antivirus-clamav`) : fichier propre, fichier d'essai EICAR, gros fichier propre, signatures
//!   fraîches. Sans service, ces essais se sautent, sauf `SIGMA_TEST_CLAMAV_EXIGE` (la CI) : ils
//!   échouent alors. Le fichier d'essai EICAR est **recomposé à l'exécution** (jamais écrit tel
//!   quel dans le dépôt : un antivirus de poste le supprimerait).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::serveur::Horloge;
use api::superviseur::antivirus::{Antivirus, ErreurAntivirus, Verdict};
use api::superviseur::clamav::{Clamav, ReglagesClamav};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug)]
struct Fixe(OffsetDateTime);

impl Horloge for Fixe {
    fn maintenant(&self) -> OffsetDateTime {
        self.0
    }
}

/// 2026-12-11 12:00:00 UTC.
fn maintenant() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_796_990_400).unwrap()
}

fn client(adresse: String, delai: Duration) -> Clamav {
    Clamav::new(
        ReglagesClamav {
            adresse,
            delai,
            age_max: time::Duration::hours(48),
        },
        Arc::new(Fixe(maintenant())),
    )
}

/// Ce que le faux `clamd` a reçu : commande, octets du flux, taille de chaque bloc.
type Recu = (Vec<u8>, Vec<u8>, Vec<usize>);

/// Comportement du faux `clamd` pour une connexion.
#[derive(Clone)]
enum Reponse {
    /// Réponse complète (terminée par un octet nul).
    Complete(Vec<u8>),
    /// Réponse coupée avant l'octet nul.
    Tronquee(Vec<u8>),
    /// Attend plus longtemps que le délai du client.
    Lente,
    /// Ferme la connexion sans rien répondre.
    Fermee,
}

/// Lance un faux `clamd` ; rend l'adresse et les flux reçus (commande, puis octets de `INSTREAM`
/// avec la taille de chaque bloc).
async fn faux_clamd(reponse: Reponse) -> (String, Arc<Mutex<Vec<Recu>>>) {
    let ecouteur = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let adresse = ecouteur.local_addr().unwrap().to_string();
    let recus: Arc<Mutex<Vec<Recu>>> = Arc::default();
    let journal = Arc::clone(&recus);
    tokio::spawn(async move {
        loop {
            let Ok((mut flux, _)) = ecouteur.accept().await else {
                return;
            };
            let reponse = reponse.clone();
            let journal = Arc::clone(&journal);
            tokio::spawn(async move {
                let mut commande = Vec::new();
                let mut octet = [0u8; 1];
                while flux.read_exact(&mut octet).await.is_ok() {
                    commande.push(octet[0]);
                    if octet[0] == 0 {
                        break;
                    }
                }
                let (mut contenu, mut blocs) = (Vec::new(), Vec::new());
                if commande == b"zINSTREAM\0" {
                    loop {
                        let mut l = [0u8; 4];
                        if flux.read_exact(&mut l).await.is_err() {
                            break;
                        }
                        let l = u32::from_be_bytes(l) as usize;
                        if l == 0 {
                            break;
                        }
                        let mut bloc = vec![0u8; l];
                        if flux.read_exact(&mut bloc).await.is_err() {
                            break;
                        }
                        blocs.push(l);
                        contenu.extend_from_slice(&bloc);
                    }
                }
                journal.lock().unwrap().push((commande, contenu, blocs));
                match reponse {
                    Reponse::Complete(mut r) => {
                        r.push(0);
                        let _ = flux.write_all(&r).await;
                    }
                    Reponse::Tronquee(r) => {
                        let _ = flux.write_all(&r).await;
                    }
                    Reponse::Lente => tokio::time::sleep(Duration::from_secs(30)).await,
                    Reponse::Fermee => {}
                }
            });
        }
    });
    (adresse, recus)
}

#[tokio::test]
async fn le_flux_est_envoye_par_blocs_bornes_et_le_verdict_est_lu() {
    let piece: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    for (reponse, attendu) in [
        (&b"stream: OK"[..], Verdict::Sain),
        (b"stream: Eicar-Signature FOUND", Verdict::Infecte),
        (b"INSTREAM size limit exceeded. ERROR", Verdict::Indetermine),
        (b"stream: Heuristics.Limit.Exceeded FOUND", Verdict::Infecte),
        (b"n'importe quoi", Verdict::Indetermine),
    ] {
        let (adresse, recus) = faux_clamd(Reponse::Complete(reponse.to_vec())).await;
        let v = client(adresse, Duration::from_secs(5))
            .analyser(&piece)
            .await
            .unwrap();
        assert_eq!(v, attendu, "{}", String::from_utf8_lossy(reponse));
        let recus = recus.lock().unwrap();
        let (commande, contenu, blocs) = &recus[0];
        assert_eq!(commande, b"zINSTREAM\0");
        assert_eq!(contenu, &piece, "octets reçus identiques à la pièce");
        assert!(
            blocs.iter().all(|b| *b <= 64 * 1024),
            "blocs bornés : {blocs:?}"
        );
        assert_eq!(blocs.len(), 200_000usize.div_ceil(64 * 1024));
    }
}

#[tokio::test]
async fn une_piece_vide_est_envoyee_comme_un_flux_vide() {
    let (adresse, recus) = faux_clamd(Reponse::Complete(b"stream: OK".to_vec())).await;
    let v = client(adresse, Duration::from_secs(5))
        .analyser(b"")
        .await
        .unwrap();
    assert_eq!(v, Verdict::Sain);
    assert_eq!(recus.lock().unwrap()[0].2.len(), 0);
}

#[tokio::test]
async fn une_panne_n_est_pas_un_verdict() {
    // Réponse tronquée, trop longue, lente, connexion fermée, service injoignable.
    for reponse in [
        Reponse::Tronquee(b"stream: OK".to_vec()),
        Reponse::Complete(vec![b'x'; 10_000]),
        Reponse::Lente,
        Reponse::Fermee,
    ] {
        let (adresse, _) = faux_clamd(reponse).await;
        let r = client(adresse, Duration::from_millis(500))
            .analyser(b"contenu")
            .await;
        assert_eq!(r, Err(ErreurAntivirus::Indisponible));
    }
    let adresse = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().to_string()
    };
    assert_eq!(
        client(adresse, Duration::from_millis(500))
            .analyser(b"contenu")
            .await,
        Err(ErreurAntivirus::Indisponible)
    );
}

/// Faux `clamd` qui répond `PONG` puis une version datée de `date`.
async fn clamd_de_version(date: &str, ping: &str) -> String {
    let ecouteur = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let adresse = ecouteur.local_addr().unwrap().to_string();
    let (date, ping) = (date.to_owned(), ping.to_owned());
    tokio::spawn(async move {
        loop {
            let Ok((mut flux, _)) = ecouteur.accept().await else {
                return;
            };
            let (date, ping) = (date.clone(), ping.clone());
            tokio::spawn(async move {
                let mut commande = Vec::new();
                let mut octet = [0u8; 1];
                while flux.read_exact(&mut octet).await.is_ok() {
                    commande.push(octet[0]);
                    if octet[0] == 0 {
                        break;
                    }
                }
                let mut r = if commande == b"zPING\0" {
                    ping.into_bytes()
                } else {
                    format!("ClamAV 1.4.2/27456/{date}").into_bytes()
                };
                r.push(0);
                let _ = flux.write_all(&r).await;
            });
        }
    });
    adresse
}

#[tokio::test]
async fn le_controle_de_demarrage_exige_pong_et_des_signatures_recentes() {
    // 2026-12-11 12:00 : signatures du matin (fraîches), de la veille (admises, 48 h), de la
    // semaine précédente (périmées), du futur lointain (horloge fausse), illisibles.
    for (date, ping, attendu) in [
        ("Thu Dec 11 07:25:01 2026", "PONG", true),
        ("Wed Dec 10 07:25:01 2026", "PONG", true),
        ("Thu Dec 04 07:25:01 2026", "PONG", false),
        ("Fri Dec 11 07:25:01 2027", "PONG", false),
        ("pas une date", "PONG", false),
        ("Thu Dec 11 07:25:01 2026", "AUTRE", false),
    ] {
        let adresse = clamd_de_version(date, ping).await;
        let r = client(adresse, Duration::from_secs(5)).verifier().await;
        assert_eq!(r.is_ok(), attendu, "{date} / {ping}");
    }
}

// --- Vrai clamd ---------------------------------------------------------------------------------

/// Fichier d'essai EICAR, recomposé à l'exécution.
fn eicar() -> Vec<u8> {
    let morceaux = [
        "X5O!P%@AP[4\\PZX54(P^)7CC)7}$",
        "EICAR-STANDARD-",
        "ANTIVIRUS-TEST-FILE!$H+H*",
    ];
    morceaux.concat().into_bytes()
}

fn vrai_clamd() -> Option<Clamav> {
    let Ok(adresse) = std::env::var("SIGMA_TEST_CLAMAV_ADRESSE") else {
        assert!(
            std::env::var_os("SIGMA_TEST_CLAMAV_EXIGE").is_none(),
            "SIGMA_TEST_CLAMAV_ADRESSE absente alors que SIGMA_TEST_CLAMAV_EXIGE est définie"
        );
        eprintln!("SAUT : aucun service clamd (SIGMA_TEST_CLAMAV_ADRESSE)");
        return None;
    };
    Some(Clamav::new(
        ReglagesClamav {
            adresse,
            delai: Duration::from_secs(60),
            age_max: time::Duration::hours(24 * 14),
        },
        Arc::new(api::serveur::HorlogeSysteme),
    ))
}

/// Réponse brute de `zVERSION` (diagnostic d'un échec : le texte du service, jamais un secret).
async fn version_brute(adresse: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(mut flux) = tokio::net::TcpStream::connect(adresse).await else {
        return "connexion impossible".to_owned();
    };
    let _ = flux.write_all(b"zVERSION\0").await;
    let mut tampon = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), flux.read_to_end(&mut tampon)).await;
    String::from_utf8_lossy(&tampon).into_owned()
}

/// Le service de CI démarre `clamd` avec les signatures de l'image, puis `freshclam` les met à jour
/// et `clamd` les recharge : un contrôle trop précoce voit des signatures anciennes. L'essai
/// **attend** (au plus 5 minutes) que le contrôle réussisse ; un service qui ne devient jamais sain
/// échoue, avec la réponse brute de `zVERSION` pour diagnostic.
#[tokio::test]
async fn le_vrai_clamd_repond_et_ses_signatures_sont_recentes() {
    let Some(c) = vrai_clamd() else { return };
    let adresse = std::env::var("SIGMA_TEST_CLAMAV_ADRESSE").unwrap();
    let fin = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        match c.verifier().await {
            Ok(()) => return,
            Err(e) if tokio::time::Instant::now() >= fin => {
                panic!(
                    "clamd répond, signatures récentes : {e:?} ; zVERSION = {:?}",
                    version_brute(&adresse).await
                );
            }
            Err(_) => tokio::time::sleep(Duration::from_secs(5)).await,
        }
    }
}

#[tokio::test]
async fn le_vrai_clamd_distingue_le_fichier_propre_du_fichier_d_essai() {
    let Some(c) = vrai_clamd() else { return };
    assert_eq!(
        c.analyser(b"%PDF-1.7\nun document propre\n").await.unwrap(),
        Verdict::Sain
    );
    assert_eq!(c.analyser(&eicar()).await.unwrap(), Verdict::Infecte);
    // Un gros fichier propre passe (flux de plusieurs blocs).
    assert_eq!(
        c.analyser(&vec![b'a'; 5 * 1024 * 1024]).await.unwrap(),
        Verdict::Sain
    );
}
