//! Signature du webhook du dépôt par courriel et secrets du relais (L4, PR 14b-2b-2 ; ADR 0044
//! amendements du 2026-12-23 point 4 et du 2026-12-27). Module **pur** : aucune entrée-sortie hors
//! la lecture d'un fichier de secret, aucune horloge.
//!
//! La signature authentifie le **relais** (l'appelant), jamais l'expéditeur du message ni
//! l'adresse : c'est une notion distincte de l'« échec d'authentification de l'expéditeur »
//! (SPF, DKIM, DMARC, `traitement.rs`), et son motif de refus porte un autre nom
//! ([`RefusRelais::code`]).
//!
//! Chaîne signée : `"sigma-books courriel v1\n" ‖ horodatage ‖ "\n" ‖ destinataire ‖ "\n" ‖ spf ‖
//! "\n" ‖ dkim ‖ "\n" ‖ dmarc ‖ "\n" ‖ corps brut`, chaque valeur d'en-tête **telle que reçue**.
//! Aucune valeur d'en-tête ne contient de saut de ligne (HTTP) : le découpage est sans ambiguïté.
//! Le HMAC-SHA-256 est comparé à temps constant par `Mac::verify_slice` (crate `hmac`, déjà
//! dépendance : aucune dépendance nouvelle).

use std::path::Path;

use base64ct::{Base64, Encoding};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

/// Taille minimale d'un secret du relais, en octets (ADR 0044 point 4).
pub const OCTETS_SECRET_MIN: usize = 32;
/// Taille maximale d'un secret du relais, en octets (borne la lecture du fichier).
pub const OCTETS_SECRET_MAX: usize = 1024;
/// Octets lus au plus dans un fichier de secret (base64 de 1024 octets : 1368 caractères).
const LECTURE_MAX: usize = 2048;
/// Préfixe de la chaîne signée (séparation de domaine).
const DOMAINE: &[u8] = b"sigma-books courriel v1\n";

/// Fichier de secret refusé. Aucun message ne recopie le contenu du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurSecret {
    /// Fichier absent ou illisible.
    #[error("fichier du secret du relais illisible")]
    Illisible,
    /// Fichier lisible par le groupe ou par les autres, ou qui n'est pas un fichier ordinaire.
    #[error("fichier du secret du relais : droits trop larges (attendu 0600)")]
    DroitsTropLarges,
    /// Contenu qui n'est pas du base64 de 32 à 1024 octets.
    #[error("fichier du secret du relais : base64 de 32 octets au moins attendu")]
    Format,
}

/// Un secret HMAC du relais. Ni `Display`, ni `Debug` lisible ; effacé de la mémoire à sa
/// libération ; comparé à temps constant.
pub struct SecretRelais(Zeroizing<Vec<u8>>);

impl SecretRelais {
    /// Secret à partir de ses octets (tests ; le binaire lit un fichier).
    ///
    /// # Errors
    /// [`ErreurSecret::Format`] hors de 32 à 1024 octets.
    pub fn depuis_octets(octets: Vec<u8>) -> Result<Self, ErreurSecret> {
        let octets = Zeroizing::new(octets);
        if !(OCTETS_SECRET_MIN..=OCTETS_SECRET_MAX).contains(&octets.len()) {
            return Err(ErreurSecret::Format);
        }
        Ok(Self(octets))
    }

    /// Lit le secret dans un fichier ordinaire, sans aucun droit pour le groupe ni pour les
    /// autres (0600 ou 0400), qui contient du base64 de 32 à 1024 octets **sur une seule ligne**
    /// (espaces de début et de fin ignorés). Le fichier est ouvert **une seule fois** : le type
    /// et les droits sont lus sur le **descripteur** ouvert (`fstat`), puis au plus
    /// [`LECTURE_MAX`] octets sont lus sur ce même descripteur : aucun intervalle où le chemin
    /// pourrait désigner autre chose entre le contrôle et la lecture. Même modèle que la clé de
    /// l'instance (`SIGMA_FICHIER_CLE_INSTANCE`).
    ///
    /// # Errors
    /// [`ErreurSecret`].
    pub fn lire_fichier(chemin: &Path) -> Result<Self, ErreurSecret> {
        use std::io::Read;
        let mut fichier = std::fs::File::open(chemin).map_err(|_| ErreurSecret::Illisible)?;
        verifier_droits(&fichier)?;
        let mut texte = Zeroizing::new(Vec::with_capacity(LECTURE_MAX));
        // Une lecture bornée : un octet de plus que le maximum révèle un fichier trop long.
        (&mut fichier)
            .take(LECTURE_MAX as u64 + 1)
            .read_to_end(&mut texte)
            .map_err(|_| ErreurSecret::Illisible)?;
        if texte.len() > LECTURE_MAX {
            return Err(ErreurSecret::Format);
        }
        let texte = std::str::from_utf8(&texte).map_err(|_| ErreurSecret::Format)?;
        let mut tampon = Zeroizing::new(vec![0u8; OCTETS_SECRET_MAX]);
        let lus = Base64::decode(texte.trim(), &mut tampon)
            .map_err(|_| ErreurSecret::Format)?
            .len();
        tampon.truncate(lus);
        Self::depuis_octets(std::mem::take(&mut *tampon))
    }

    fn mac(&self) -> Option<Hmac<Sha256>> {
        <Hmac<Sha256> as KeyInit>::new_from_slice(&self.0).ok()
    }
}

impl std::fmt::Debug for SecretRelais {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretRelais(<masqué>)")
    }
}

impl PartialEq for SecretRelais {
    /// Temps constant (à longueur égale) : jamais un `==` d'octets.
    fn eq(&self, autre: &Self) -> bool {
        self.0.len() == autre.0.len()
            && self
                .0
                .iter()
                .zip(autre.0.iter())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    }
}

impl Eq for SecretRelais {}

#[cfg(unix)]
fn verifier_droits(fichier: &std::fs::File) -> Result<(), ErreurSecret> {
    use std::os::unix::fs::PermissionsExt;
    // `fstat` sur le descripteur ouvert ; un lien symbolique a déjà été suivi à l'ouverture : ce
    // sont les droits du fichier lu qui comptent.
    let meta = fichier.metadata().map_err(|_| ErreurSecret::Illisible)?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return Err(ErreurSecret::DroitsTropLarges);
    }
    Ok(())
}

#[cfg(not(unix))]
fn verifier_droits(_fichier: &std::fs::File) -> Result<(), ErreurSecret> {
    // Droits non vérifiables : refus (l'instance tourne sous Linux, Fondations §3.3).
    Err(ErreurSecret::DroitsTropLarges)
}

/// Secret courant et, pendant une rotation, secret précédent : les deux sont acceptés
/// (ADR 0044 point 4). `Debug` ne montre rien.
#[derive(Debug, PartialEq, Eq)]
pub struct SecretsRelais {
    courant: SecretRelais,
    precedent: Option<SecretRelais>,
}

impl SecretsRelais {
    /// Une rotation est-elle en cours (un secret précédent est-il accepté) ?
    #[must_use]
    pub fn a_un_precedent(&self) -> bool {
        self.precedent.is_some()
    }
}

/// Secret sous lequel une signature valide a été reconnue (compteurs `secret_courant` et
/// `secret_precedent` : la rotation se vérifie sans valeur).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretUtilise {
    /// Le secret courant.
    Courant,
    /// Le secret précédent (rotation en cours).
    Precedent,
}

/// Valeurs d'en-tête signées, **telles que reçues**.
#[derive(Debug, Clone, Copy)]
pub struct EnTetesSignes<'a> {
    /// `X-Sigma-Horodatage`.
    pub horodatage: &'a str,
    /// `X-Sigma-Destinataire`.
    pub destinataire: &'a str,
    /// `X-Sigma-Spf`.
    pub spf: &'a str,
    /// `X-Sigma-Dkim`.
    pub dkim: &'a str,
    /// `X-Sigma-Dmarc`.
    pub dmarc: &'a str,
}

fn calculer(mac: &mut Hmac<Sha256>, e: &EnTetesSignes<'_>, corps: &[u8]) {
    mac.update(DOMAINE);
    for valeur in [e.horodatage, e.destinataire, e.spf, e.dkim, e.dmarc] {
        mac.update(valeur.as_bytes());
        mac.update(b"\n");
    }
    mac.update(corps);
}

impl SecretsRelais {
    /// Secrets du relais.
    ///
    /// # Errors
    /// [`ErreurSecret::Format`] si le secret précédent est identique au courant (la rotation
    /// ne se vérifierait plus).
    pub fn new(
        courant: SecretRelais,
        precedent: Option<SecretRelais>,
    ) -> Result<Self, ErreurSecret> {
        if precedent.as_ref() == Some(&courant) {
            return Err(ErreurSecret::Format);
        }
        Ok(Self { courant, precedent })
    }

    /// Vérifie la signature sur le corps **brut**, contre **tous** les secrets actifs, sans
    /// sortie anticipée : le calcul et la comparaison (`verify_slice`, temps constant) ont lieu
    /// pour chacun, le résultat n'étant lu qu'à la fin.
    #[must_use]
    pub fn verifier(
        &self,
        e: &EnTetesSignes<'_>,
        corps: &[u8],
        signature: &[u8; 32],
    ) -> Option<SecretUtilise> {
        let ok = |secret: &SecretRelais| {
            secret.mac().is_some_and(|mut mac| {
                calculer(&mut mac, e, corps);
                mac.verify_slice(signature).is_ok()
            })
        };
        let courant = ok(&self.courant);
        let precedent = self.precedent.as_ref().is_some_and(ok);
        match (courant, precedent) {
            (true, _) => Some(SecretUtilise::Courant),
            (false, true) => Some(SecretUtilise::Precedent),
            (false, false) => None,
        }
    }

    /// Signature d'une requête sous le secret courant (le relais de test ; un vrai relais la
    /// calcule de son côté avec le même contrat).
    #[must_use]
    pub fn signer(&self, e: &EnTetesSignes<'_>, corps: &[u8]) -> [u8; 32] {
        let mut sortie = [0u8; 32];
        if let Some(mut mac) = self.courant.mac() {
            calculer(&mut mac, e, corps);
            sortie.copy_from_slice(&mac.finalize().into_bytes());
        }
        sortie
    }
}

/// Lit `X-Sigma-Signature` : préfixe `v1=` puis **exactement 64 chiffres hexadécimaux en
/// minuscules**. Majuscules, autre longueur ou autre version : `None`, sans normalisation.
#[must_use]
pub fn lire_signature(valeur: &str) -> Option<[u8; 32]> {
    let hex = valeur.strip_prefix("v1=")?;
    let octets = hex.as_bytes();
    if octets.len() != 64 {
        return None;
    }
    let (paires, _) = octets.as_chunks::<2>();
    let mut sortie = [0u8; 32];
    for (case, [haut, bas]) in sortie.iter_mut().zip(paires) {
        *case = (chiffre(*haut)? << 4) | chiffre(*bas)?;
    }
    Some(sortie)
}

fn chiffre(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Lit `X-Sigma-Horodatage` : secondes Unix en **chiffres décimaux seuls**, forme canonique
/// `[1-9][0-9]{9}` (ni signe, ni espace, ni zéro de tête, ni fraction).
#[must_use]
pub fn lire_horodatage(valeur: &str) -> Option<i64> {
    let o = valeur.as_bytes();
    if o.len() != 10 || o.first() == Some(&b'0') || !o.iter().all(u8::is_ascii_digit) {
        return None;
    }
    valeur.parse().ok()
}

/// Pourquoi une requête est refusée **avant** de consulter l'adresse : l'authentification du
/// relais, pas celle de l'expéditeur. Liste fermée, codes du journal technique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusRelais {
    /// En-tête `X-Sigma-*` absent, dupliqué ou mal formé, signature mal formée.
    Forme,
    /// Signature qui ne correspond à aucun secret actif.
    Signature,
    /// Horodatage hors de la fenêtre (passé ou futur).
    Horodatage,
}

impl RefusRelais {
    /// Code du journal technique. **Distinct** de tout motif d'échec d'authentification de
    /// l'expéditeur (`verdict_rejete`, SPF, DKIM, DMARC).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Forme => "relais_forme",
            Self::Signature => "relais_signature",
            Self::Horodatage => "relais_horodatage",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(octet: u8) -> SecretRelais {
        SecretRelais::depuis_octets(vec![octet; 32]).unwrap()
    }

    fn en_tetes() -> EnTetesSignes<'static> {
        EnTetesSignes {
            horodatage: "1792065615",
            destinataire: "x@depot.exemple.invalid",
            spf: "pass",
            dkim: "pass",
            dmarc: "pass",
        }
    }

    fn hex(o: &[u8]) -> String {
        o.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    /// **Vecteur de test du contrat** (ADR 0044) : secret d'exemple évident et non réaliste (les
    /// 32 octets 0x00 à 0x1f), calculé indépendamment (Python, `hmac` de la bibliothèque
    /// standard). Un relais doit retrouver exactement cette signature.
    #[cfg(unix)]
    #[test]
    fn le_vecteur_de_test_du_contrat_est_reproduit() {
        use std::os::unix::fs::PermissionsExt;
        const FICHIER: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        const ATTENDU: &str = "c0df958dc58582bfc2cbed65ee58dc88e91d7367085e9668366367e3dce0bf90";
        let e = EnTetesSignes {
            horodatage: "1700000000",
            destinataire: "destinataire@depot.exemple.invalid",
            spf: "pass",
            dkim: "pass",
            dmarc: "pass",
        };
        let corps = b"From: a@exemple.invalid\r\n\r\nbonjour\r\n";
        // La clé HMAC est le contenu **décodé** du fichier (32 octets), pas la chaîne.
        let cle: Vec<u8> = (0..32).collect();
        let direct = SecretsRelais::new(SecretRelais::depuis_octets(cle).unwrap(), None).unwrap();
        assert_eq!(hex(&direct.signer(&e, corps)), ATTENDU);
        // Lu dans un fichier, le même contenu donne le même secret.
        let dossier = std::env::temp_dir().join(format!("sigma-vecteur-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dossier).unwrap();
        let chemin = dossier.join("secret");
        std::fs::write(&chemin, format!("{FICHIER}\n")).unwrap();
        std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o600)).unwrap();
        let lu = SecretRelais::lire_fichier(&chemin).unwrap();
        let _ = std::fs::remove_dir_all(&dossier);
        let depuis_fichier = SecretsRelais::new(lu, None).unwrap();
        assert_eq!(hex(&depuis_fichier.signer(&e, corps)), ATTENDU);
        // Un relais qui prendrait la **chaîne** du fichier comme clé signerait autrement : refusé.
        let chaine = SecretRelais::depuis_octets(FICHIER.as_bytes().to_vec()).unwrap();
        let chaine = SecretsRelais::new(chaine, None).unwrap();
        assert_ne!(hex(&chaine.signer(&e, corps)), ATTENDU);
        assert_eq!(
            depuis_fichier.verifier(&e, corps, &chaine.signer(&e, corps)),
            None
        );
    }

    #[test]
    fn la_signature_est_reconnue_sous_chaque_secret_actif() {
        let s = SecretsRelais::new(secret(1), Some(secret(2))).unwrap();
        let e = en_tetes();
        let courant = SecretsRelais::new(secret(1), None)
            .unwrap()
            .signer(&e, b"m");
        let ancien = SecretsRelais::new(secret(2), None)
            .unwrap()
            .signer(&e, b"m");
        let tiers = SecretsRelais::new(secret(3), None)
            .unwrap()
            .signer(&e, b"m");
        assert_eq!(s.verifier(&e, b"m", &courant), Some(SecretUtilise::Courant));
        assert_eq!(
            s.verifier(&e, b"m", &ancien),
            Some(SecretUtilise::Precedent)
        );
        assert_eq!(s.verifier(&e, b"m", &tiers), None);
        // Sans secret précédent, l'ancien n'est plus accepté.
        let seul = SecretsRelais::new(secret(1), None).unwrap();
        assert_eq!(seul.verifier(&e, b"m", &ancien), None);
    }

    #[test]
    fn chaque_octet_signe_compte() {
        let s = SecretsRelais::new(secret(1), None).unwrap();
        let e = en_tetes();
        let sig = s.signer(&e, b"message");
        assert!(s.verifier(&e, b"message", &sig).is_some());
        assert!(s.verifier(&e, b"messagf", &sig).is_none());
        for modifie in [
            EnTetesSignes {
                horodatage: "1792065616",
                ..e
            },
            EnTetesSignes {
                destinataire: "y@depot.exemple.invalid",
                ..e
            },
            EnTetesSignes { spf: "fail", ..e },
            EnTetesSignes { dkim: "fail", ..e },
            EnTetesSignes { dmarc: "fail", ..e },
        ] {
            assert!(s.verifier(&modifie, b"message", &sig).is_none());
        }
    }

    #[test]
    fn le_decoupage_des_champs_est_sans_ambiguite() {
        // Déplacer une frontière entre deux champs ne donne pas la même chaîne signée.
        let s = SecretsRelais::new(secret(1), None).unwrap();
        let a = EnTetesSignes {
            spf: "pass",
            dkim: "fail",
            ..en_tetes()
        };
        let b = EnTetesSignes {
            spf: "pass\nfail",
            dkim: "",
            ..en_tetes()
        };
        assert_ne!(s.signer(&a, b""), s.signer(&b, b""));
    }

    #[test]
    fn la_signature_est_strictement_v1_et_64_hexadecimaux_minuscules() {
        let sig = [0xab; 32];
        let bonne = format!("v1={}", hex(&sig));
        assert_eq!(lire_signature(&bonne), Some(sig));
        for mauvaise in [
            bonne.to_uppercase(),
            format!("v1={}", hex(&sig).to_uppercase()),
            format!("V1={}", hex(&sig)),
            format!("v2={}", hex(&sig)),
            format!("v1={}0", hex(&sig)),
            format!("v1={}", &hex(&sig)[..62]),
            format!(" v1={}", hex(&sig)),
            format!("v1={} ", hex(&sig)),
            hex(&sig),
            "v1=".to_owned(),
            format!("v1={}", "g".repeat(64)),
            format!("v1={}", "é".repeat(32)),
        ] {
            assert_eq!(lire_signature(&mauvaise), None, "{mauvaise}");
        }
    }

    #[test]
    fn l_horodatage_est_canonique() {
        assert_eq!(lire_horodatage("1792065615"), Some(1_792_065_615));
        for mauvais in [
            "",
            "0792065615",
            "179206561",
            "17920656150",
            "+792065615",
            "-792065615",
            "1792065.15",
            " 792065615",
            "1792065615 ",
            "1792065615\n",
            "١٧٩٢٠٦٥٦١٥",
            "1e9206561",
            "0x92065615",
        ] {
            assert_eq!(lire_horodatage(mauvais), None, "{mauvais:?}");
        }
    }

    #[test]
    fn les_secrets_ne_sortent_pas_dans_debug() {
        let s = SecretsRelais::new(secret(0x41), Some(secret(0x42))).unwrap();
        let t = format!("{s:?} {s:#?}");
        assert!(!t.contains("[65") && !t.contains("AAAA"), "{t}");
        assert!(t.contains("<masqué>"));
    }

    #[test]
    fn un_secret_trop_court_ou_deux_secrets_egaux_sont_refuses() {
        assert_eq!(
            SecretRelais::depuis_octets(vec![1; 31]).err(),
            Some(ErreurSecret::Format)
        );
        assert!(SecretRelais::depuis_octets(vec![1; 32]).is_ok());
        assert_eq!(
            SecretRelais::depuis_octets(vec![1; 1025]).err(),
            Some(ErreurSecret::Format)
        );
        assert_eq!(
            SecretsRelais::new(secret(1), Some(secret(1))).err(),
            Some(ErreurSecret::Format)
        );
    }

    #[cfg(unix)]
    #[test]
    fn le_fichier_exige_des_droits_stricts_et_du_base64_assez_long() {
        use std::os::unix::fs::PermissionsExt;
        let dossier = std::env::temp_dir().join(format!("sigma-secret-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dossier).unwrap();
        let ecrire = |nom: &str, contenu: &str, mode: u32| {
            let chemin = dossier.join(nom);
            std::fs::write(&chemin, contenu).unwrap();
            std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(mode)).unwrap();
            chemin
        };
        let b64 = Base64::encode_string(&[7u8; 32]);
        assert!(SecretRelais::lire_fichier(&ecrire("ok", &format!("{b64}\n"), 0o600)).is_ok());
        assert!(SecretRelais::lire_fichier(&ecrire("lecture", &b64, 0o400)).is_ok());
        assert_eq!(
            SecretRelais::lire_fichier(&ecrire("groupe", &b64, 0o640)).err(),
            Some(ErreurSecret::DroitsTropLarges)
        );
        assert_eq!(
            SecretRelais::lire_fichier(&ecrire("court", &Base64::encode_string(&[7u8; 31]), 0o600))
                .err(),
            Some(ErreurSecret::Format)
        );
        assert_eq!(
            SecretRelais::lire_fichier(&ecrire("pasb64", "!!!!", 0o600)).err(),
            Some(ErreurSecret::Format)
        );
        assert_eq!(
            SecretRelais::lire_fichier(&ecrire("gros", &"A".repeat(5000), 0o600)).err(),
            Some(ErreurSecret::Format)
        );
        assert_eq!(
            SecretRelais::lire_fichier(&dossier.join("absent")).err(),
            Some(ErreurSecret::Illisible)
        );
        std::fs::remove_dir_all(&dossier).unwrap();
    }
}
