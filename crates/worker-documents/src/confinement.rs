//! Confinement **natif** du processus, sans privilège (ADR 0035 point 2, amendé par la PR 3b).
//!
//! Le worker se confine **lui-même**, avant de lire le premier octet du fichier : il ne dépend
//! ni d'un binaire externe, ni d'un espace de noms utilisateur, ni de `root`. Les couches sont
//! indépendantes (la défaillance d'une seule ne suffit pas à sortir) :
//!
//! 1. **`no_new_privs` et non-vidage** : aucun gain de privilège, ni vidage mémoire du fichier,
//!    ni lecture de la mémoire du processus par un autre processus du même utilisateur ;
//! 2. **Landlock** : aucun accès au système de fichiers (ensemble de règles vide) et aucune
//!    connexion TCP, aucun signal ni socket abstrait hors du processus (selon la version du
//!    noyau) ;
//! 3. **limites du noyau** (`setrlimit`) : mémoire, temps processeur, descripteurs, processus,
//!    taille de fichier, vidage mémoire ;
//! 4. **seccomp** : liste blanche **minimale** d'appels système (lire l'entrée standard, écrire
//!    la sortie standard, gérer la mémoire, se terminer) ; tout autre appel tue le processus
//!    (`SECCOMP_RET_KILL_PROCESS`). Pas d'ouverture de fichier, pas de socket, pas de création
//!    de processus ni de fil, pas d'exécution, pas de signal, pas de `ptrace`, pas de
//!    projection mémoire exécutable.
//!
//! Choix Sigma (aucun moteur de référence ne confine un document : ADR 0035). **Limites
//! connues** (dites dans l'ADR) : pas d'espace de noms (le processus voit les identifiants des
//! autres processus, sans pouvoir les lire ni les signaler), pas de cgroup (les plafonds sont
//! ceux de `setrlimit` ; le superviseur borne en outre la durée réelle) ; le déploiement peut
//! ajouter ces couches (bubblewrap, nsjail, gVisor, utilisateur dédié, `systemd`).
//!
//! Hors Linux, [`appliquer`] échoue : le worker **refuse de s'exécuter** (aucun mode dégradé).

use thiserror::Error;

use crate::limites::Limites;

/// Couches à appliquer. Le worker applique [`Couches::TOUTES`] ; les essais de
/// `tests/confinement.rs` en isolent une pour prouver qu'elle protège seule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Couches {
    /// Landlock (système de fichiers, réseau, signaux).
    pub landlock: bool,
    /// Limites du noyau (`setrlimit`).
    pub limites: bool,
    /// Filtre seccomp.
    pub seccomp: bool,
}

impl Couches {
    /// Toutes les couches : le seul réglage du worker livré.
    pub const TOUTES: Self = Self {
        landlock: true,
        limites: true,
        seccomp: true,
    };
}

/// Pourquoi le confinement n'a pas pu être appliqué. Aucune variante ne porte de donnée du
/// fichier ni de l'environnement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ErreurConfinement {
    /// Le système n'est pas Linux.
    #[error("confinement indisponible : système non pris en charge")]
    Plateforme,
    /// `no_new_privs` ou le non-vidage n'a pas pu être posé.
    #[error("confinement : privilèges ou vidage mémoire")]
    Privileges,
    /// Landlock est absent ou n'a rien appliqué.
    #[error("confinement : Landlock indisponible")]
    Landlock,
    /// Une limite du noyau n'a pas pu être posée.
    #[error("confinement : limite du noyau")]
    Limite,
    /// Le filtre seccomp n'a pas pu être construit ou installé.
    #[error("confinement : filtre seccomp")]
    Seccomp,
}

/// Code de sortie du processus quand le confinement échoue (`EX_CONFIG` de `sysexits.h`) : le
/// fichier n'a **pas** été lu, aucun message n'est écrit (le superviseur traite la pièce en
/// manuel et signale le bac à sable indisponible).
pub const CODE_SORTIE_CONFINEMENT_ECHOUE: u8 = 78;

/// Applique le confinement. **Irréversible** pour le processus.
///
/// À appeler avant de lire le fichier. Les limites de mémoire et de temps viennent de la
/// requête (réglages d'instance).
///
/// # Errors
/// [`ErreurConfinement`] : la couche qui a échoué ; aucune ne doit être ignorée.
pub fn appliquer(limites: &Limites, couches: Couches) -> Result<(), ErreurConfinement> {
    #[cfg(target_os = "linux")]
    {
        linux::appliquer(limites, couches)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (limites, couches);
        Err(ErreurConfinement::Plateforme)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::BTreeMap;

    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
        RulesetStatus, Scope,
    };
    use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule, TargetArch,
    };

    use super::{Couches, ErreurConfinement};
    use crate::limites::Limites;

    pub(super) fn appliquer(limites: &Limites, couches: Couches) -> Result<(), ErreurConfinement> {
        // 1. Aucun gain de privilège, aucun vidage mémoire, mémoire illisible par un autre
        //    processus du même utilisateur (le superviseur, par exemple).
        rustix::thread::set_no_new_privs(true).map_err(|_| ErreurConfinement::Privileges)?;
        set_dumpable_behavior(DumpableBehavior::NotDumpable)
            .map_err(|_| ErreurConfinement::Privileges)?;
        // 2. Landlock d'abord : il a besoin de descripteurs, que les limites suivantes retirent.
        if couches.landlock {
            landlock()?;
        }
        // 3. Limites du noyau, avant seccomp (qui interdira `setrlimit`).
        if couches.limites {
            limites_noyau(limites)?;
        }
        // 4. seccomp en dernier : après lui, plus rien ne se règle.
        if couches.seccomp {
            seccomp()?;
        }
        Ok(())
    }

    /// Landlock : ensemble de règles **vide** (aucun chemin autorisé), tous les droits gérés.
    /// Le système de fichiers est exigé (ABI 1 au moins) ; le réseau TCP, les signaux et les
    /// sockets abstraits le sont si le noyau les connaît (seccomp couvre le reste).
    fn landlock() -> Result<(), ErreurConfinement> {
        let abi = ABI::V6;
        let etat = Ruleset::default()
            .set_compatibility(CompatLevel::BestEffort)
            .handle_access(AccessFs::from_all(abi))
            .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
            .and_then(|r| r.scope(Scope::from_all(abi)))
            .and_then(landlock::Ruleset::create)
            .and_then(landlock::RulesetCreated::restrict_self)
            .map_err(|_| ErreurConfinement::Landlock)?;
        // Un noyau sans Landlock applique « au mieux » : rien. Ce serait un mode dégradé.
        if etat.ruleset == RulesetStatus::NotEnforced {
            return Err(ErreurConfinement::Landlock);
        }
        Ok(())
    }

    fn poser(ressource: Resource, valeur: u64) -> Result<(), ErreurConfinement> {
        setrlimit(
            ressource,
            Rlimit {
                current: Some(valeur),
                maximum: Some(valeur),
            },
        )
        .map_err(|_| ErreurConfinement::Limite)
    }

    /// Limites du noyau : mémoire virtuelle, temps processeur (arrondi à la seconde au-dessus,
    /// `SIGXCPU` puis `SIGKILL`), plus de fichier créé, de vidage, de processus, de verrou
    /// mémoire, de file de messages ; trois descripteurs au plus (entrée, sortie, erreur).
    fn limites_noyau(limites: &Limites) -> Result<(), ErreurConfinement> {
        poser(Resource::As, limites.memoire_octets)?;
        let secondes = u64::from(limites.delai_ms).div_ceil(1000).max(1);
        setrlimit(
            Resource::Cpu,
            Rlimit {
                current: Some(secondes),
                maximum: Some(secondes + 1),
            },
        )
        .map_err(|_| ErreurConfinement::Limite)?;
        poser(Resource::Core, 0)?;
        poser(Resource::Fsize, 0)?;
        poser(Resource::Nproc, 0)?;
        poser(Resource::Memlock, 0)?;
        poser(Resource::Msgqueue, 0)?;
        poser(Resource::Nofile, 3)?;
        Ok(())
    }

    fn condition(
        argument: u8,
        operateur: SeccompCmpOp,
        valeur: u64,
    ) -> Result<SeccompCondition, ErreurConfinement> {
        SeccompCondition::new(argument, SeccompCmpArgLen::Dword, operateur, valeur)
            .map_err(|_| ErreurConfinement::Seccomp)
    }

    fn regle(conditions: Vec<SeccompCondition>) -> Result<SeccompRule, ErreurConfinement> {
        SeccompRule::new(conditions).map_err(|_| ErreurConfinement::Seccomp)
    }

    /// Liste blanche. Un appel absent de la liste tue le processus.
    fn filtre() -> Result<BpfProgram, ErreurConfinement> {
        let mut regles: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
        let sans_condition = |regles: &mut BTreeMap<i64, Vec<SeccompRule>>, appel: i64| {
            regles.insert(appel, Vec::new());
        };
        // Entrée standard seulement (lecture), sortie standard seulement (écriture) : le worker
        // n'écrit jamais sur l'erreur standard.
        regles.insert(
            libc::SYS_read,
            vec![regle(vec![condition(0, SeccompCmpOp::Eq, 0)?])?],
        );
        regles.insert(
            libc::SYS_write,
            vec![regle(vec![condition(0, SeccompCmpOp::Eq, 1)?])?],
        );
        // Mémoire : jamais exécutable (aucune génération de code à l'exécution).
        let sans_exec = || -> Result<Vec<SeccompRule>, ErreurConfinement> {
            let exec = u64::try_from(libc::PROT_EXEC).map_err(|_| ErreurConfinement::Seccomp)?;
            Ok(vec![regle(vec![condition(
                2,
                SeccompCmpOp::MaskedEq(exec),
                0,
            )?])?])
        };
        // `mmap` : de plus **anonyme seulement** (aucune projection d'un descripteur hérité).
        let anonyme = u64::try_from(libc::MAP_ANONYMOUS).map_err(|_| ErreurConfinement::Seccomp)?;
        let exec = u64::try_from(libc::PROT_EXEC).map_err(|_| ErreurConfinement::Seccomp)?;
        regles.insert(
            libc::SYS_mmap,
            vec![regle(vec![
                condition(2, SeccompCmpOp::MaskedEq(exec), 0)?,
                condition(3, SeccompCmpOp::MaskedEq(anonyme), anonyme)?,
            ])?],
        );
        regles.insert(libc::SYS_mprotect, sans_exec()?);
        for appel in [
            libc::SYS_brk,
            libc::SYS_munmap,
            libc::SYS_mremap,
            libc::SYS_madvise,
            libc::SYS_getrandom,
            libc::SYS_rt_sigprocmask,
            libc::SYS_rt_sigreturn,
            libc::SYS_exit,
            libc::SYS_exit_group,
        ] {
            sans_condition(&mut regles, appel);
        }
        let arch = if cfg!(target_arch = "x86_64") {
            TargetArch::x86_64
        } else if cfg!(target_arch = "aarch64") {
            TargetArch::aarch64
        } else if cfg!(target_arch = "riscv64") {
            TargetArch::riscv64
        } else {
            return Err(ErreurConfinement::Seccomp);
        };
        SeccompFilter::new(
            regles,
            SeccompAction::KillProcess,
            SeccompAction::Allow,
            arch,
        )
        .and_then(BpfProgram::try_from)
        .map_err(|_| ErreurConfinement::Seccomp)
    }

    fn seccomp() -> Result<(), ErreurConfinement> {
        let programme = filtre()?;
        seccompiler::apply_filter_all_threads(&programme).map_err(|_| ErreurConfinement::Seccomp)
    }
}
