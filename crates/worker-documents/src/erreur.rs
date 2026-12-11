//! Codes d'erreur stables et erreurs de protocole.
//!
//! Aucune erreur ne porte un octet du fichier ni du message : seulement des positions, des
//! tailles et des identifiants fixes (F2.11).

use std::fmt;
use std::io::ErrorKind;

use thiserror::Error;

/// Code d'erreur d'un traitement : liste **fermée**, valeurs numériques et identifiants
/// **stables** (ils sont stockés par le superviseur et affichés à l'utilisateur).
///
/// Les premiers sont ceux du bac à sable (un fichier refusé) ; les derniers sont décidés
/// par le **superviseur** quand le processus est tué ou que son message est refusé : un message
/// du worker qui porterait l'un d'eux est refusé ([`CodeErreur::emis_par_le_worker`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CodeErreur {
    /// Le type réel (signature) n'est ni PDF, ni JPEG, ni PNG.
    TypeNonAdmis = 1,
    /// Le fichier dépasse la taille maximale.
    FichierTropGros = 2,
    /// Le document dépasse le nombre maximal de pages.
    TropDePages = 3,
    /// Une image dépasse la largeur, la hauteur ou le nombre de pixels maximaux.
    DimensionsExcessives = 4,
    /// Le document est chiffré ou protégé par un mot de passe (ADR 0035 point 1.9).
    DocumentChiffre = 5,
    /// Le document est illisible : structure invalide, en-tête tronqué, hors bornes.
    DocumentInvalide = 6,
    // 7 : réservé (ancien code provisoire « rasterisation indisponible », retiré par la PR 3b,
    // jamais déployé) ; ne pas le réutiliser.
    /// Erreur interne du worker.
    ErreurInterne = 8,
    /// Délai dépassé : processus tué par le superviseur.
    DelaiDepasse = 9,
    /// Mémoire dépassée : processus tué par le noyau.
    MemoireDepassee = 10,
    /// Message de sortie refusé (version, schéma, borne, image invalide).
    SortieInvalide = 11,
    /// Les pages rasterisées ne tiennent pas dans le message de sortie (la borne `taille_sortie`) :
    /// émis par le worker quand il le sait avant d'écrire, décidé par le superviseur quand un
    /// message plus long que la borne se présente.
    SortieTropGrande = 12,
}

impl CodeErreur {
    /// Tous les codes, dans l'ordre numérique.
    pub const TOUS: [Self; 11] = [
        Self::TypeNonAdmis,
        Self::FichierTropGros,
        Self::TropDePages,
        Self::DimensionsExcessives,
        Self::DocumentChiffre,
        Self::DocumentInvalide,
        Self::ErreurInterne,
        Self::DelaiDepasse,
        Self::MemoireDepassee,
        Self::SortieInvalide,
        Self::SortieTropGrande,
    ];

    /// Valeur numérique, stable.
    #[must_use]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Code d'après sa valeur numérique ; `None` hors de la liste.
    #[must_use]
    pub fn depuis_code(code: u8) -> Option<Self> {
        Self::TOUS.into_iter().find(|c| c.code() == code)
    }

    /// Identifiant textuel, stable.
    #[must_use]
    pub const fn identifiant(self) -> &'static str {
        match self {
            Self::TypeNonAdmis => "type_non_admis",
            Self::FichierTropGros => "fichier_trop_gros",
            Self::TropDePages => "trop_de_pages",
            Self::DimensionsExcessives => "dimensions_excessives",
            Self::DocumentChiffre => "document_chiffre",
            Self::DocumentInvalide => "document_invalide",
            Self::ErreurInterne => "erreur_interne",
            Self::DelaiDepasse => "delai_depasse",
            Self::MemoireDepassee => "memoire_depassee",
            Self::SortieInvalide => "sortie_invalide",
            Self::SortieTropGrande => "sortie_trop_grande",
        }
    }

    /// Le worker peut-il émettre ce code dans son message ? Non pour ceux que seul le
    /// superviseur décide (taille avant lancement, délai, mémoire, sortie refusée).
    #[must_use]
    pub const fn emis_par_le_worker(self) -> bool {
        matches!(
            self,
            Self::TypeNonAdmis
                | Self::TropDePages
                | Self::DimensionsExcessives
                | Self::DocumentChiffre
                | Self::DocumentInvalide
                | Self::SortieTropGrande
                | Self::ErreurInterne
        )
    }
}

impl fmt::Display for CodeErreur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.identifiant())
    }
}

/// Code de sortie du processus quand le confinement échoue (`EX_CONFIG` de `sysexits.h`) : le
/// fichier n'a **pas** été lu, aucun message n'est écrit (le superviseur traite la pièce en
/// manuel et signale le bac à sable indisponible).
pub const CODE_SORTIE_CONFINEMENT_ECHOUE: u8 = 78;

/// Erreur de lecture d'un en-tête d'image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ErreurEntete {
    /// L'en-tête s'arrête avant les dimensions.
    #[error("en-tête d'image tronqué")]
    Tronque,
    /// L'en-tête est mal formé (signature, longueur, dimension nulle ou hors plage).
    #[error("en-tête d'image invalide")]
    Invalide,
}

/// Erreur de lecture, d'écriture ou de validation d'un message du protocole.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErreurMessage {
    /// Erreur d'entrée-sortie sur le tube (seul le genre est conservé).
    #[error("erreur d'entrée-sortie sur le tube ({0:?})")]
    Es(ErrorKind),
    /// Le message s'arrête avant sa fin.
    #[error("message tronqué")]
    Tronque,
    /// Des octets suivent la fin du message (message unique exigé).
    #[error("octets après la fin du message")]
    OctetsEnTrop,
    /// Le message annonce ou atteint une longueur supérieure à la borne.
    #[error("message plus long que la borne ({annonce} > {borne})")]
    TropLong {
        /// Longueur annoncée ou atteinte, en octets.
        annonce: u64,
        /// Borne, en octets.
        borne: u64,
    },
    /// Version du protocole inconnue.
    #[error("version de protocole inconnue : {0}")]
    VersionInconnue(u16),
    /// Le numéro de corrélation n'est pas celui de la tâche.
    #[error("numéro de corrélation inattendu")]
    CorrelationInattendue,
    /// Un champ est hors de sa liste, de sa plage ou incohérent avec un autre.
    #[error("champ invalide : {0}")]
    ChampInvalide(&'static str),
    /// Une image du message est refusée (rang à partir de 0, motif).
    #[error("image {rang} refusée : {code}")]
    Image {
        /// Rang de l'image dans le message.
        rang: u32,
        /// Motif.
        code: CodeErreur,
    },
}

impl ErreurMessage {
    /// Code d'erreur que le superviseur attache à la pièce quand le message est refusé.
    #[must_use]
    pub const fn code_pour_la_piece(&self) -> CodeErreur {
        match self {
            Self::TropLong { .. } => CodeErreur::SortieTropGrande,
            _ => CodeErreur::SortieInvalide,
        }
    }
}

impl From<std::io::Error> for ErreurMessage {
    fn from(erreur: std::io::Error) -> Self {
        if erreur.kind() == ErrorKind::UnexpectedEof {
            Self::Tronque
        } else {
            Self::Es(erreur.kind())
        }
    }
}
