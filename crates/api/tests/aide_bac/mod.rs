//! Aides des essais du superviseur : recherche du worker et de la sonde de confinement, bac à
//! sable réel (ou saut motivé), fichiers de contrôle et faux « workers » (scripts), tous synthétiques.
//!
//! Le worker est cherché dans `SIGMA_WORKER_DOCUMENTS`, sinon à côté de l'exécutable de test
//! (`target/<profil>/worker-documents`, construit par `cargo test --all`). Sans lui, ou si le noyau
//! ne permet pas le confinement, un essai qui exige le vrai bac à sable **se saute** avec un
//! message, sauf si `SIGMA_BAC_A_SABLE_EXIGE` est définie (la CI) : il **échoue** alors.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use api::superviseur::bac_a_sable::{BacASable, ErreurBac};
use worker_documents::Limites;

/// `SIGMA_BAC_A_SABLE_EXIGE` est définie : un bac à sable absent est un échec, jamais un saut.
pub fn exige() -> bool {
    std::env::var_os("SIGMA_BAC_A_SABLE_EXIGE").is_some()
}

fn voisin(nom: &str) -> Option<PathBuf> {
    // L'exécutable de test est sous `target/<profil>/…` (à une profondeur qui dépend de la
    // disposition des répertoires de construction de cargo) : on remonte jusqu'au binaire.
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .take(8)
        .map(|d| d.join(nom))
        .find(|p| p.is_file())
}

pub fn binaire_worker() -> Option<PathBuf> {
    std::env::var_os("SIGMA_WORKER_DOCUMENTS")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| voisin("worker-documents"))
}

pub fn binaire_sonde() -> Option<PathBuf> {
    voisin("sonde-confinement")
}

/// Bornes de test (valeurs d'essai, pas des recommandations).
pub fn limites() -> Limites {
    Limites {
        taille_fichier: 4 * 1024 * 1024,
        pages: 5,
        largeur: 2_000,
        hauteur: 2_000,
        pixels: 4_000_000,
        taille_sortie: 32 * 1024 * 1024,
        delai_ms: 20_000,
        memoire_octets: 1024 * 1024 * 1024,
        resolution_dpi: 72,
    }
}

/// Bac à sable sur le **vrai** worker, auto-test passé ; `None` (saut motivé) s'il n'est pas
/// disponible, sauf `SIGMA_BAC_A_SABLE_EXIGE`.
pub async fn bac_reel() -> Option<BacASable> {
    let Some(binaire) = binaire_worker() else {
        assert!(
            !exige(),
            "worker-documents introuvable (SIGMA_WORKER_DOCUMENTS) alors que SIGMA_BAC_A_SABLE_EXIGE est définie"
        );
        eprintln!("SAUT : worker-documents introuvable");
        return None;
    };
    let bac = BacASable::new(binaire, limites()).expect("bac à sable");
    match bac.auto_test().await {
        Ok(()) => Some(bac),
        Err(e) => {
            assert!(
                !exige(),
                "bac à sable indisponible ({e}) alors que SIGMA_BAC_A_SABLE_EXIGE est définie"
            );
            eprintln!("SAUT : {e}");
            None
        }
    }
}

/// Bac à sable sur un faux worker (script), bornes de test, délai `delai_ms`.
pub fn bac_script(nom: &str, delai_ms: u32) -> BacASable {
    let limites = Limites {
        delai_ms,
        ..limites()
    };
    BacASable::new(script(nom), limites).expect("bac à sable de script")
}

/// Chemin d'un faux worker : tous sont écrits **une fois**, avant le premier lancement (évite
/// « Text file busy » quand un autre fil lance un processus pendant l'écriture).
pub fn script(nom: &str) -> PathBuf {
    static SCRIPTS: OnceLock<PathBuf> = OnceLock::new();
    let dossier = SCRIPTS.get_or_init(|| {
        let dossier = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("faux-workers-{}", std::process::id()));
        std::fs::create_dir_all(&dossier).expect("dossier des faux workers");
        let mut scripts: Vec<(&str, String)> = vec![
            ("confinement_refuse", "exit 78\n".to_owned()),
            ("lent", "exec sleep 30\n".to_owned()),
            ("sortie_vide", "exit 0\n".to_owned()),
            ("sortie_incoherente", "printf 'incoherent'\nexit 0\n".to_owned()),
            ("sortie_infinie", "exec yes\n".to_owned()),
            ("code_3", "exit 3\n".to_owned()),
            ("signal", "kill -9 $$\n".to_owned()),
            // Conditions de lancement : sort 78 (« confinement refusé ») si elles sont toutes
            // remplies, un autre code sinon. Environnement vide, répertoire `/`, descripteurs
            // limités aux tubes, `/dev/null` et au script lui-même (ni socket, ni fichier hérité).
            (
                "conditions",
                "[ \"$(pwd)\" = / ] || exit 8\n\
                 /usr/bin/env | /usr/bin/grep -qE '^(HOME|PATH|DATABASE_URL|SIGMA_[A-Z_]+|AWS_[A-Z_]+)=' && exit 9\n\
                 for f in /proc/$$/fd/*; do\n\
                   t=$(/usr/bin/readlink \"$f\")\n\
                   case \"$t\" in pipe:*|/dev/null|/proc/*|*/conditions) ;; *) exit 7 ;; esac\n\
                 done\nexit 78\n"
                    .to_owned(),
            ),
        ];
        if let (Some(worker), Some(sonde)) = (binaire_worker(), binaire_sonde()) {
            // Se comporte comme le vrai worker tant que le drapeau existe ; sinon sort 78.
            scripts.push((
                "bascule",
                format!(
                    "[ -e {} ] && exec {}\nexit 78\n",
                    dossier.join("drapeau-bascule").display(),
                    worker.display()
                ),
            ));
            scripts.push((
                "sans_landlock",
                format!("exec {} sans_landlock x {}\n", sonde.display(), worker.display()),
            ));
        }
        for (nom, corps) in scripts {
            let chemin = dossier.join(nom);
            std::fs::write(&chemin, format!("#!/bin/sh\n{corps}")).expect("script");
            std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o755))
                .expect("droits");
        }
        // Un autre fil a pu lancer un processus pendant l'écriture : il en garde un instant le
        // descripteur ouvert (« Text file busy » à l'exécution). On lui laisse le temps d'exécuter.
        std::thread::sleep(std::time::Duration::from_millis(200));
        dossier
    });
    dossier.join(nom)
}

/// Drapeau du faux worker `bascule` : présent, il lance le vrai worker ; absent, il sort 78.
pub fn drapeau_bascule() -> PathBuf {
    let _ = script("confinement_refuse");
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("faux-workers-{}", std::process::id()))
        .join("drapeau-bascule")
}

/// Le bac à sable n'est pas disponible : erreur attendue d'un worker qui ne se confine pas.
pub fn est_confinement_indisponible(
    r: &Result<api::superviseur::bac_a_sable::Traitement, ErreurBac>,
) -> bool {
    matches!(r, Err(ErreurBac::ConfinementIndisponible))
}

/// PDF d'une page, construit à la main (xref exacte), sans donnée réelle.
pub fn pdf_une_page() -> Vec<u8> {
    let objets: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>".to_vec(),
        {
            let contenu = b"0 0 1 rg 20 20 100 50 re f";
            let mut flux = format!("<< /Length {} >>\nstream\n", contenu.len()).into_bytes();
            flux.extend_from_slice(contenu);
            flux.extend_from_slice(b"\nendstream");
            flux
        },
    ];
    let mut o = b"%PDF-1.7\n".to_vec();
    let mut positions = Vec::new();
    for (i, contenu) in objets.iter().enumerate() {
        positions.push(o.len());
        o.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        o.extend_from_slice(contenu);
        o.extend_from_slice(b"\nendobj\n");
    }
    let debut = o.len();
    o.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objets.len() + 1).as_bytes());
    for p in positions {
        o.extend_from_slice(format!("{p:010} 00000 n \n").as_bytes());
    }
    o.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{debut}\n%%EOF\n",
            objets.len() + 1
        )
        .as_bytes(),
    );
    o
}

/// Traite `fichier` avec le bac à sable d'un faux worker, en réessayant quelques fois si le
/// lancement échoue (« Text file busy » : un autre fil a lancé un processus pendant l'écriture du
/// script). Le chemin de production, lui, ne réessaie pas : l'échec de lancement y est une issue.
pub async fn traiter_script(
    bac: &BacASable,
    fichier: &[u8],
) -> Result<api::superviseur::bac_a_sable::Traitement, ErreurBac> {
    let mut essai = bac.traiter(fichier).await;
    for _ in 0..10 {
        if !matches!(essai, Err(ErreurBac::Lancement)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        essai = bac.traiter(fichier).await;
    }
    essai
}

/// Compartiment des dérivés **en mémoire**, avec pannes réglables (écriture, suppression).
#[derive(Debug, Clone, Default)]
pub struct DerivesMemoire {
    pub objets: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>,
    pub panne_ecriture: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub panne_suppression: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl DerivesMemoire {
    pub fn nombre(&self) -> usize {
        self.objets.lock().unwrap().len()
    }

    pub fn contient(&self, cle: &str) -> bool {
        self.objets.lock().unwrap().contains_key(cle)
    }

    pub fn contenu(&self, cle: &str) -> Option<Vec<u8>> {
        self.objets.lock().unwrap().get(cle).cloned()
    }
}

impl api::pieces::StockageDerives for DerivesMemoire {
    fn deposer<'a>(
        &'a self,
        cle: &'a api::pieces::CleDerive,
        png: &'a [u8],
    ) -> api::pieces::stockage::Futur<'a, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async move {
            if self
                .panne_ecriture
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(api::pieces::ErreurStockage::Injoignable);
            }
            let mut objets = self.objets.lock().unwrap();
            if objets.contains_key(cle.as_str()) {
                return Err(api::pieces::ErreurStockage::Refus(412));
            }
            objets.insert(cle.as_str().to_owned(), png.to_vec());
            Ok(())
        })
    }

    fn lire<'a>(
        &'a self,
        cle: &'a api::pieces::CleDerive,
        taille_max: usize,
    ) -> api::pieces::stockage::Futur<'a, Result<Vec<u8>, api::pieces::ErreurStockage>> {
        Box::pin(async move {
            let c = self
                .contenu(cle.as_str())
                .ok_or(api::pieces::ErreurStockage::Absent)?;
            if c.len() > taille_max {
                return Err(api::pieces::ErreurStockage::TropGrand);
            }
            Ok(c)
        })
    }

    fn supprimer<'a>(
        &'a self,
        cle: &'a api::pieces::CleDerive,
    ) -> api::pieces::stockage::Futur<'a, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async move {
            if self
                .panne_suppression
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(api::pieces::ErreurStockage::Injoignable);
            }
            self.objets.lock().unwrap().remove(cle.as_str());
            Ok(())
        })
    }

    fn verifier(
        &self,
    ) -> api::pieces::stockage::Futur<'_, Result<(), api::pieces::ErreurStockage>> {
        Box::pin(async { Ok(()) })
    }
}
