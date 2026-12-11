//! Lancement du bac à sable : un **processus par tâche**, deux tubes, un message borné
//! (ADR 0035 points 1 et 4 ; menaces F4.1 à F4.8).
//!
//! Le superviseur ne passe au processus **que** :
//! - un **environnement vide** (`env_clear`) : aucun secret, aucune variable de la base, du
//!   stockage objet ou de la configuration ;
//! - **aucun argument** ;
//! - **deux tubes** (entrée et sortie standard) créés pour cette seule tâche ; l'erreur standard
//!   est fermée (`/dev/null`) : rien n'en est lu ni journalisé (F2.11) ;
//! - un répertoire courant sans valeur (`/`) ;
//! - un numéro de **corrélation opaque**, tiré au hasard, sans lien avec les identifiants du dépôt.
//!
//! Le **canal** créé ici est l'authentification du processus (ADR 0035 point 4 : une signature
//! n'authentifierait pas un processus compromis). Ce qui protège est la **validation** du message
//! ([`Reponse::decoder`]) : version, corrélation, taille avant décodage, schéma strict, nombre de
//! pages, signature et dimensions de chaque image revérifiées dans l'en-tête, **sans décoder un
//! pixel** (le superviseur n'interprète jamais les images).
//!
//! La **durée réelle** est bornée ici (le noyau borne le temps processeur et la mémoire, dans le
//! worker) ; un dépassement tue le processus. Le worker se confine **lui-même** avant de lire le
//! fichier (Landlock, seccomp, limites ; amendement de l'ADR 0035) : s'il n'y parvient pas, il sort
//! avec le code 78 sans avoir rien lu, et le superviseur le signale comme **bac à sable
//! indisponible** ([`ErreurBac::ConfinementIndisponible`]), jamais comme un fichier refusé. Aucun
//! mode dégradé.
//!
//! Un **fichier hors bornes** n'est pas lancé (taille) ; un document refusé par le worker rend un
//! code d'erreur de sa liste fermée ([`Issue::Refus`]) ; tout ce que le superviseur décide lui-même
//! (délai, mémoire, sortie invalide) est un [`Issue::Echec`] : les codes sont ceux de
//! [`CodeErreur`], stables.

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use uuid::Uuid;
use worker_documents::{
    CODE_SORTIE_CONFINEMENT_ECHOUE, CodeErreur, ErreurMessage, Limites, Reponse, Requete, Resultat,
    Succes, ecrire_requete, lire_message,
};

/// Signal `SIGXCPU` : temps processeur épuisé (`RLIMIT_CPU` du worker).
const SIGXCPU: i32 = 24;
/// Signal `SIGSYS` : appel système refusé par le filtre seccomp (le worker a tenté ce que son
/// confinement interdit : fichier piégé qui a pris la main, ou régression du worker).
const SIGSYS: i32 = 31;

/// Issue d'un traitement par le bac à sable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Pages rasterisées, message validé.
    Pages(Succes),
    /// Le bac à sable a **refusé le fichier** (code émis par le worker : type, pages, dimensions,
    /// document chiffré ou invalide…).
    Refus(CodeErreur),
    /// Le **superviseur** a arrêté le traitement ou refusé le message : délai, mémoire ou signal,
    /// sortie invalide ou trop grande, erreur interne.
    Echec(CodeErreur),
}

/// Le bac à sable n'a pas pu rendre de verdict sur **le fichier** : c'est le **bac à sable** qui
/// manque (infrastructure), pas la pièce qui est mauvaise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurBac {
    /// Le worker a sorti avec le code 78 : le confinement n'a pas pu être posé, rien n'a été lu
    /// (échec fermé, ADR 0035 point 3).
    #[error("bac à sable indisponible : confinement refusé par le noyau")]
    ConfinementIndisponible,
    /// Le binaire est introuvable ou n'a pas pu être lancé.
    #[error("bac à sable indisponible : lancement impossible")]
    Lancement,
}

/// Résultat chronométré d'un traitement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traitement {
    /// Issue.
    pub issue: Issue,
    /// Durée réelle du processus.
    pub duree: Duration,
}

/// Le bac à sable : le binaire du worker et les bornes (réglages d'instance, passés au worker dans
/// chaque requête, jamais codés dans `worker-documents`).
#[derive(Debug, Clone)]
pub struct BacASable {
    binaire: PathBuf,
    limites: Limites,
}

impl BacASable {
    /// Bac à sable sur ce binaire (chemin absolu) avec ces bornes.
    ///
    /// # Errors
    /// [`ErreurMessage::ChampInvalide`] si une borne est nulle ou hors de sa plage
    /// ([`Limites::valider`]) ou si le chemin n'est pas absolu.
    pub fn new(binaire: PathBuf, limites: Limites) -> Result<Self, ErreurMessage> {
        limites.valider()?;
        if !binaire.is_absolute() {
            return Err(ErreurMessage::ChampInvalide("chemin du worker non absolu"));
        }
        Ok(Self { binaire, limites })
    }

    /// Les bornes passées au worker.
    #[must_use]
    pub const fn limites(&self) -> &Limites {
        &self.limites
    }

    /// Chemin du binaire.
    #[must_use]
    pub fn binaire(&self) -> &Path {
        &self.binaire
    }

    /// Fait traiter `fichier` par un processus confiné neuf.
    ///
    /// # Errors
    /// [`ErreurBac`] : le worker n'a pas pu se confiner (code 78) ou n'a pas pu être lancé. Tout
    /// autre échec est une [`Issue::Echec`] : il concerne ce fichier.
    pub async fn traiter(&self, fichier: &[u8]) -> Result<Traitement, ErreurBac> {
        let debut = Instant::now();
        let issue = self.executer(fichier).await?;
        Ok(Traitement {
            issue,
            duree: debut.elapsed(),
        })
    }

    async fn executer(&self, fichier: &[u8]) -> Result<Issue, ErreurBac> {
        let limites = self.limites;
        if limites.verifier_taille(fichier.len() as u64).is_err() {
            return Ok(Issue::Echec(CodeErreur::FichierTropGros));
        }
        // Corrélation opaque : huit octets d'un UUID v4, sans rapport avec un identifiant du dépôt.
        let correlation = Uuid::new_v4().as_u64_pair().0;
        let mut requete = Vec::new();
        ecrire_requete(
            &mut requete,
            &Requete {
                correlation,
                limites,
                fichier: fichier.to_vec(),
            },
        )
        .map_err(|_| ErreurBac::Lancement)?;

        let mut enfant = commande(&self.binaire)
            .spawn()
            .map_err(|_| ErreurBac::Lancement)?;
        let (Some(mut entree), Some(sortie)) = (enfant.stdin.take(), enfant.stdout.take()) else {
            return Err(ErreurBac::Lancement);
        };
        // Un octet de plus que la borne du message (4 octets de longueur + contenu) : un message
        // trop long se voit sans être lu en entier.
        let borne = u64::from(limites.taille_sortie) + 5;
        let ecriture = async move {
            // Le processus peut sortir avant d'avoir tout lu (requête refusée, confinement) :
            // un tube fermé n'est pas une erreur ici.
            let _ = entree.write_all(&requete).await;
            let _ = entree.shutdown().await;
        };
        let lecture = async move {
            let mut tampon = Vec::new();
            let _ = sortie.take(borne).read_to_end(&mut tampon).await;
            tampon
        };
        let delai = Duration::from_millis(u64::from(limites.delai_ms));
        let travail = async {
            let ((), tampon) = tokio::join!(ecriture, lecture);
            // Un message légitime tient en `taille_sortie + 4` octets au plus : atteindre la borne
            // est un message trop long, le processus n'est pas attendu.
            let trop_long = tampon.len() as u64 >= borne;
            if trop_long {
                let _ = enfant.start_kill();
            }
            let statut = enfant.wait().await;
            (tampon, trop_long, statut)
        };
        let Ok((tampon, trop_long, statut)) = tokio::time::timeout(delai, travail).await else {
            let _ = enfant.start_kill();
            let _ = enfant.wait().await;
            return Ok(Issue::Echec(CodeErreur::DelaiDepasse));
        };
        if trop_long {
            return Ok(Issue::Echec(CodeErreur::SortieTropGrande));
        }
        let Ok(statut) = statut else {
            return Ok(Issue::Echec(CodeErreur::ErreurInterne));
        };
        if let Some(signal) = statut.signal() {
            // L'épuisement de la mémoire se termine par un signal (ADR 0035, amendement D) ;
            // `SIGXCPU` est le temps processeur. `SIGSYS` est une **violation du filtre seccomp** :
            // le code rendu à la pièce reste celui d'un échec du bac à sable (`memoire_depassee`,
            // le tampon ne dit pas la cause et la pièce part en traitement manuel dans tous les
            // cas), mais l'événement est **journalisé à part** pour l'exploitant (code
            // `confinement_viole`, sans contenu) : un filtre qui tue le worker mérite une
            // enquête, il peut signaler un fichier hostile abouti ou une régression du worker.
            if signal == SIGSYS {
                tracing::error!(
                    target: crate::serveur::journal::CIBLE,
                    erreur = "confinement_viole",
                    "le bac à sable a violé son filtre seccomp (SIGSYS)"
                );
            }
            return Ok(Issue::Echec(if signal == SIGXCPU {
                CodeErreur::DelaiDepasse
            } else {
                CodeErreur::MemoireDepassee
            }));
        }
        match statut.code() {
            Some(code) if code == i32::from(CODE_SORTIE_CONFINEMENT_ECHOUE) => {
                Err(ErreurBac::ConfinementIndisponible)
            }
            Some(0) => Ok(valider(&tampon, &limites, correlation)),
            _ => Ok(Issue::Echec(CodeErreur::ErreurInterne)),
        }
    }

    /// **Auto-test** du démarrage (ADR 0035 point 3) : lance le **vrai** worker sur un PNG de
    /// contrôle fabriqué ici et exige un message valide d'une page. Le worker ne lit un fichier
    /// qu'**après** avoir posé toutes ses couches (Landlock, limites, seccomp) et sort avec le code
    /// 78 s'il n'y parvient pas : un message valide prouve donc que le confinement est en place sur
    /// **cette** machine. Les propriétés elles-mêmes (aucun réseau, aucune base, aucun fichier,
    /// aucun processus fils…) sont prouvées par les essais de CI (`worker-documents`, sonde
    /// d'essai jamais livrée, et `tests/superviseur.rs` de ce crate), pas rejouées à chaque
    /// démarrage.
    ///
    /// # Errors
    /// [`ErreurBac`] si le worker ne peut pas être lancé ou se confiner ; [`ErreurBac::Lancement`]
    /// aussi si sa réponse au PNG de contrôle n'est pas un succès d'une page.
    pub async fn auto_test(&self) -> Result<(), ErreurBac> {
        let controle = png_de_controle();
        match self.traiter(&controle).await?.issue {
            Issue::Pages(s) if s.pages == 1 && s.images.len() == 1 => Ok(()),
            _ => Err(ErreurBac::Lancement),
        }
    }
}

/// Commande de lancement d'un processus du bac à sable : environnement vide, aucun argument,
/// deux tubes, erreur standard fermée, répertoire `/`, tué avec son propriétaire. **Seul** point
/// de lancement du superviseur ; les essais de confinement (`tests/superviseur_bac.rs`) lancent la
/// sonde d'essai par cette même commande, pour éprouver les conditions réelles.
#[doc(hidden)]
#[must_use]
pub fn commande(binaire: &Path) -> Command {
    let mut c = Command::new(binaire);
    c.env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    c
}

/// Décode et valide le message : taille avant décodage, puis [`Reponse::decoder`].
fn valider(tampon: &[u8], limites: &Limites, correlation: u64) -> Issue {
    let contenu = match lire_message(&mut &tampon[..], limites.taille_sortie) {
        Ok(c) => c,
        Err(e) => return Issue::Echec(e.code_pour_la_piece()),
    };
    match Reponse::decoder(&contenu, limites, correlation) {
        Ok(Reponse {
            resultat: Resultat::Succes(s),
            ..
        }) => Issue::Pages(s),
        Ok(Reponse {
            resultat: Resultat::Erreur(c),
            ..
        }) => Issue::Refus(c),
        Err(e) => Issue::Echec(e.code_pour_la_piece()),
    }
}

/// CRC-32 (PNG, ISO 3309).
fn crc32(octets: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for o in octets {
        crc ^= u32::from(*o);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn bloc(type_bloc: [u8; 4], donnees: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(12 + donnees.len());
    let longueur = u32::try_from(donnees.len()).unwrap_or(0);
    o.extend_from_slice(&longueur.to_be_bytes());
    let mut corps = type_bloc.to_vec();
    corps.extend_from_slice(donnees);
    o.extend_from_slice(&corps);
    o.extend_from_slice(&crc32(&corps).to_be_bytes());
    o
}

/// PNG de contrôle : une image 1 × 1 en niveaux de gris, un seul bloc `IDAT` (zlib, bloc non
/// compressé). Fabriqué ici, jamais lu d'un fichier.
#[doc(hidden)]
#[must_use]
pub fn png_de_controle() -> Vec<u8> {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    // Largeur 1, hauteur 1, profondeur 8, gris, méthodes par défaut.
    png.extend(bloc(*b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]));
    // Ligne : octet de filtre 0, un pixel (0x80). Adler-32 de [0x00, 0x80] : 0x0082_0081.
    png.extend(bloc(
        *b"IDAT",
        &[
            0x78, 0x01, 0x01, 0x02, 0x00, 0xFD, 0xFF, 0x00, 0x80, 0x00, 0x82, 0x00, 0x81,
        ],
    ));
    png.extend(bloc(*b"IEND", &[]));
    png
}

#[cfg(test)]
mod tests {
    use super::*;
    use worker_documents::{TypeReel, detecter};

    #[test]
    fn le_png_de_controle_est_un_png() {
        let png = png_de_controle();
        assert_eq!(detecter(&png), Some(TypeReel::Png));
        // Signature (8), IHDR (25), IDAT (25), IEND (12).
        assert_eq!(png.len(), 8 + 25 + 25 + 12);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn un_chemin_relatif_ou_une_borne_nulle_est_refuse() {
        let limites = Limites {
            taille_fichier: 1000,
            pages: 1,
            largeur: 10,
            hauteur: 10,
            pixels: 100,
            taille_sortie: 1000,
            delai_ms: 1000,
            memoire_octets: 1 << 28,
            resolution_dpi: 72,
        };
        assert!(BacASable::new(PathBuf::from("worker"), limites).is_err());
        let nulle = Limites {
            pages: 0,
            ..limites
        };
        assert!(BacASable::new(PathBuf::from("/usr/bin/worker"), nulle).is_err());
        assert!(BacASable::new(PathBuf::from("/usr/bin/worker"), limites).is_ok());
    }

    #[test]
    fn un_message_trop_long_ou_vide_est_une_sortie_invalide() {
        let limites = Limites {
            taille_fichier: 1000,
            pages: 1,
            largeur: 10,
            hauteur: 10,
            pixels: 100,
            taille_sortie: 16,
            delai_ms: 1000,
            memoire_octets: 1 << 28,
            resolution_dpi: 72,
        };
        // Longueur annoncée au-delà de la borne.
        let mut trop = 1000u32.to_be_bytes().to_vec();
        trop.extend(vec![0; 1000]);
        assert_eq!(
            valider(&trop, &limites, 1),
            Issue::Echec(CodeErreur::SortieTropGrande)
        );
        assert_eq!(
            valider(&[], &limites, 1),
            Issue::Echec(CodeErreur::SortieInvalide)
        );
    }
}
