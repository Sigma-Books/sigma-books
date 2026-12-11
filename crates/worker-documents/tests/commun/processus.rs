//! Lancement du **vrai binaire** du bac à sable (donc confiné) pour les tests de bout en bout.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use worker_documents::{
    CODE_SORTIE_CONFINEMENT_ECHOUE, Limites, Reponse, Requete, Resultat, Succes, ecrire_requete,
    lire_message,
};

pub const CORRELATION: u64 = 4242;

/// Ce que le superviseur observe d'un processus.
#[derive(Debug)]
pub enum Issue {
    /// Message valide du processus.
    Reponse(Reponse),
    /// Sortie normale sans message valide (requête refusée, message trop long…).
    Sortie {
        code: i32,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// Tué par un signal (SIGSYS : seccomp ; SIGXCPU, SIGKILL : limites ; SIGSEGV, SIGABRT).
    Signal(i32),
    /// Délai du test dépassé : le processus a été tué par le test (échec attendu des tests).
    Delai,
}

impl Issue {
    pub fn code_erreur(&self) -> Option<worker_documents::CodeErreur> {
        match self {
            Self::Reponse(Reponse {
                resultat: Resultat::Erreur(c),
                ..
            }) => Some(*c),
            _ => None,
        }
    }

    pub fn succes(&self) -> Option<&Succes> {
        match self {
            Self::Reponse(Reponse {
                resultat: Resultat::Succes(s),
                ..
            }) => Some(s),
            _ => None,
        }
    }
}

/// Commande qui lance le binaire du worker. Si `SIGMA_WORKER_PREFIXE` est posée, le worker est
/// lancé **dans** cette enveloppe (par exemple `bwrap --unshare-all …`, workflow
/// `bac-a-sable.yml`) : le confinement natif et une couche d'espaces de noms se superposent, et
/// les mêmes essais doivent passer.
pub fn commande_worker() -> Command {
    let binaire = env!("CARGO_BIN_EXE_worker-documents");
    match std::env::var("SIGMA_WORKER_PREFIXE") {
        Ok(prefixe) if !prefixe.trim().is_empty() => {
            let mut mots = prefixe.split_whitespace();
            let mut c = Command::new(mots.next().unwrap());
            c.args(mots).arg(binaire);
            c
        }
        _ => Command::new(binaire),
    }
}

/// Lance le binaire sans environnement, avec un plafond de durée réelle pour le test.
pub fn lancer_brut(entree: &[u8], limites: &Limites, delai: Duration) -> Issue {
    let mut enfant = commande_worker()
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = enfant.stdin.take().unwrap();
    let mut stdout = enfant.stdout.take().unwrap();
    let mut stderr = enfant.stderr.take().unwrap();
    let entree = entree.to_vec();
    let ecrivain = thread::spawn(move || {
        let _ = stdin.write_all(&entree);
    });
    let lecteur_sortie = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stdout.read_to_end(&mut v);
        v
    });
    let lecteur_erreur = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stderr.read_to_end(&mut v);
        v
    });
    let debut = Instant::now();
    let statut = loop {
        if let Some(s) = enfant.try_wait().unwrap() {
            break Some(s);
        }
        if debut.elapsed() > delai {
            let _ = enfant.kill();
            let _ = enfant.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let _ = ecrivain.join();
    let sortie = lecteur_sortie.join().unwrap();
    let erreur = lecteur_erreur.join().unwrap();
    let Some(statut) = statut else {
        return Issue::Delai;
    };
    if let Some(signal) = statut.signal() {
        return Issue::Signal(signal);
    }
    let code = statut.code().unwrap();
    if code == 0
        && erreur.is_empty()
        && let Ok(contenu) = lire_message(&mut sortie.as_slice(), limites.taille_sortie)
        && let Ok(reponse) = Reponse::decoder(&contenu, limites, CORRELATION)
    {
        return Issue::Reponse(reponse);
    }
    Issue::Sortie {
        code,
        stdout: sortie,
        stderr: erreur,
    }
}

pub fn requete(fichier: &[u8], limites: &Limites) -> Vec<u8> {
    let mut tube = Vec::new();
    ecrire_requete(
        &mut tube,
        &Requete {
            correlation: CORRELATION,
            limites: *limites,
            fichier: fichier.to_vec(),
        },
    )
    .unwrap();
    tube
}

/// Lance le worker sur `fichier` avec `limites`, durée de test de 60 s. Échoue si le confinement
/// n'a pas pu être appliqué (les tests sont précédés de [`confinement_disponible`]).
pub fn lancer(fichier: &[u8], limites: &Limites) -> Issue {
    let issue = lancer_brut(&requete(fichier, limites), limites, Duration::from_secs(60));
    if let Issue::Sortie { code, .. } = &issue {
        assert_ne!(
            *code,
            i32::from(CODE_SORTIE_CONFINEMENT_ECHOUE),
            "confinement refusé"
        );
    }
    issue
}

/// Le noyau de cette machine permet-il le confinement ? Sinon le worker **refuse de
/// s'exécuter** (aucun mode dégradé) et les essais qui exigent un worker confiné ne peuvent pas
/// avoir lieu. Sur l'intégration continue (`SIGMA_BAC_A_SABLE_EXIGE=1`), ce cas **échoue** : un
/// essai de confinement qui ne tourne pas ne prouve rien.
pub fn confinement_disponible() -> bool {
    static ETAT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ETAT.get_or_init(|| {
        let limites = crate::commun::LIMITES;
        let issue = lancer_brut(
            &requete(&crate::commun::png(1, 1), &limites),
            &limites,
            Duration::from_secs(30),
        );
        let dispo = !matches!(
            issue,
            Issue::Sortie { code, .. } if code == i32::from(CODE_SORTIE_CONFINEMENT_ECHOUE)
        );
        assert!(
            dispo || std::env::var_os("SIGMA_BAC_A_SABLE_EXIGE").is_none(),
            "SIGMA_BAC_A_SABLE_EXIGE est posée mais le confinement est indisponible sur cette machine"
        );
        if !dispo {
            eprintln!("confinement indisponible sur cette machine : essais ignorés (hors CI)");
        }
        dispo
    })
}

/// À placer en tête d'un test : sort du test si le confinement est indisponible hors CI.
#[macro_export]
macro_rules! exiger_confinement {
    () => {
        if !$crate::commun::processus::confinement_disponible() {
            return;
        }
    };
}
