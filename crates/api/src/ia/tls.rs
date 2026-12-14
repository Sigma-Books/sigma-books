//! Fournisseur cryptographique **`ring`** du client TLS sortant (ADR 0024, ADR 0036 point 4).
//!
//! `rustls::crypto::ring::default_provider()` est obsolète depuis rustls 0.23.48 (« no support for
//! post-quantum algorithms ») : le `CryptoProvider` est donc assemblé ici à la main, avec les seuls
//! éléments publics et non obsolètes du module `rustls::crypto::ring`. Il reprend **exactement**
//! les suites et les groupes d'échange de `default_provider()` de rustls 0.23.46 (aucune suite
//! faible ajoutée ; TLS 1.2 et 1.3), dans le même ordre de préférence. Un test fige cette liste.
//!
//! Résidu connu : pas d'échange de clés post-quantique avec `ring` (limite de rustls). Passer à
//! `aws-lc-rs` serait une décision d'ADR séparée (ADR 0024 l'exclut aujourd'hui).

use rustls::crypto::ring::{ALL_CIPHER_SUITES, kx_group, sign};
use rustls::crypto::{
    CryptoProvider, GetRandomFailed, KeyProvider, SecureRandom, SupportedKxGroup,
    WebPkiSupportedAlgorithms,
};
use rustls::pki_types::PrivateKeyDer;
use rustls::sign::SigningKey;
use rustls::{Error, SignatureScheme};
use std::sync::Arc;
use webpki::ring as algos;
use zeroize::Zeroizing;

/// Aléa du système d'exploitation (`getrandom`, déjà employé pour les jetons de session).
#[derive(Debug)]
struct AleaSysteme;

impl SecureRandom for AleaSysteme {
    fn fill(&self, tampon: &mut [u8]) -> Result<(), GetRandomFailed> {
        getrandom::fill(tampon).map_err(|_| GetRandomFailed)
    }
}

/// Chargement des clés privées par `ring`. Le client sortant n'a **pas** d'authentification du
/// client : ce chemin n'est pas atteint ; la copie de la clé est tout de même effacée de la
/// mémoire (`Zeroizing`), comme le fait rustls.
#[derive(Debug)]
struct CleRing;

impl KeyProvider for CleRing {
    fn load_private_key(
        &self,
        cle_der: PrivateKeyDer<'static>,
    ) -> Result<Arc<dyn SigningKey>, Error> {
        sign::any_supported_type(&Zeroizing::new(cle_der))
    }
}

/// Algorithmes de vérification des signatures : liste de rustls 0.23.46 pour `ring`
/// (`SUPPORTED_SIG_ALGS`, privée), à l'identique.
static ALGORITHMES_SIGNATURE: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[
        algos::ECDSA_P256_SHA256,
        algos::ECDSA_P256_SHA384,
        algos::ECDSA_P384_SHA256,
        algos::ECDSA_P384_SHA384,
        algos::ED25519,
        algos::RSA_PSS_2048_8192_SHA256_LEGACY_KEY,
        algos::RSA_PSS_2048_8192_SHA384_LEGACY_KEY,
        algos::RSA_PSS_2048_8192_SHA512_LEGACY_KEY,
        algos::RSA_PKCS1_2048_8192_SHA256,
        algos::RSA_PKCS1_2048_8192_SHA384,
        algos::RSA_PKCS1_2048_8192_SHA512,
        algos::RSA_PKCS1_2048_8192_SHA256_ABSENT_PARAMS,
        algos::RSA_PKCS1_2048_8192_SHA384_ABSENT_PARAMS,
        algos::RSA_PKCS1_2048_8192_SHA512_ABSENT_PARAMS,
    ],
    mapping: &[
        (
            SignatureScheme::ECDSA_NISTP384_SHA384,
            &[algos::ECDSA_P384_SHA384, algos::ECDSA_P256_SHA384],
        ),
        (
            SignatureScheme::ECDSA_NISTP256_SHA256,
            &[algos::ECDSA_P256_SHA256, algos::ECDSA_P384_SHA256],
        ),
        (SignatureScheme::ED25519, &[algos::ED25519]),
        (
            SignatureScheme::RSA_PSS_SHA512,
            &[algos::RSA_PSS_2048_8192_SHA512_LEGACY_KEY],
        ),
        (
            SignatureScheme::RSA_PSS_SHA384,
            &[algos::RSA_PSS_2048_8192_SHA384_LEGACY_KEY],
        ),
        (
            SignatureScheme::RSA_PSS_SHA256,
            &[algos::RSA_PSS_2048_8192_SHA256_LEGACY_KEY],
        ),
        (
            SignatureScheme::RSA_PKCS1_SHA512,
            &[algos::RSA_PKCS1_2048_8192_SHA512],
        ),
        (
            SignatureScheme::RSA_PKCS1_SHA384,
            &[algos::RSA_PKCS1_2048_8192_SHA384],
        ),
        (
            SignatureScheme::RSA_PKCS1_SHA256,
            &[algos::RSA_PKCS1_2048_8192_SHA256],
        ),
    ],
};

/// Groupes d'échange de clés, dans l'ordre de préférence de rustls 0.23.46 (rustls 0.23.48 a
/// réordonné les siens : on fige l'ordre d'origine, X25519 d'abord).
fn groupes_echange() -> Vec<&'static dyn SupportedKxGroup> {
    vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]
}

/// `CryptoProvider` du client sortant : `ring`, sans la fonction obsolète `default_provider()`.
pub(crate) fn fournisseur_ring() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: ALL_CIPHER_SUITES.to_vec(),
        kx_groups: groupes_echange(),
        signature_verification_algorithms: ALGORITHMES_SIGNATURE,
        secure_random: &AleaSysteme,
        key_provider: &CleRing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::{AlgorithmIdentifier, SignatureVerificationAlgorithm};
    use rustls::{CipherSuite, NamedGroup};
    use std::fmt::Write as _;

    #[test]
    fn suites_et_groupes_identiques_a_rustls_0_23_46() {
        let f = fournisseur_ring();
        let suites: Vec<CipherSuite> = f
            .cipher_suites
            .iter()
            .map(rustls::SupportedCipherSuite::suite)
            .collect();
        assert_eq!(
            suites,
            [
                CipherSuite::TLS13_AES_256_GCM_SHA384,
                CipherSuite::TLS13_AES_128_GCM_SHA256,
                CipherSuite::TLS13_CHACHA20_POLY1305_SHA256,
                CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
                CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
                CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
                CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
                CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
                CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
            ]
        );
        let groupes: Vec<NamedGroup> = f.kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(
            groupes,
            [
                NamedGroup::X25519,
                NamedGroup::secp256r1,
                NamedGroup::secp384r1
            ]
        );
    }

    /// Empreinte stable d'un algorithme : identifiants DER de la clé publique et de la signature.
    fn empreinte(a: &dyn SignatureVerificationAlgorithm) -> String {
        let hex = |id: AlgorithmIdentifier| {
            let mut texte = String::new();
            for octet in id.as_ref() {
                write!(texte, "{octet:02x}").unwrap();
            }
            texte
        };
        format!(
            "{}/{}",
            hex(a.public_key_alg_id()),
            hex(a.signature_alg_id())
        )
    }

    // Empreintes « clé publique/signature » (DER, hexadécimal) des algorithmes de rustls 0.23.46.
    const RSA: &str = "06092a864886f70d0101010500";
    const P256: &str = "06072a8648ce3d020106082a8648ce3d030107";
    const P384: &str = "06072a8648ce3d020106052b81040022";
    const ECDSA_SHA256: &str = "06082a8648ce3d040302";
    const ECDSA_SHA384: &str = "06082a8648ce3d040303";
    const PSS: &str = "06092a864886f70d01010a3034a00f300d06096086480165030402";
    const PSS_SUITE: [&str; 3] = [
        "010500a11c301a06092a864886f70d010108300d06096086480165030402010500a203020120",
        "020500a11c301a06092a864886f70d010108300d06096086480165030402020500a203020130",
        "030500a11c301a06092a864886f70d010108300d06096086480165030402030500a203020140",
    ];

    fn pss(i: usize) -> String {
        format!("{RSA}/{PSS}{}", PSS_SUITE[i])
    }

    #[test]
    fn algorithmes_de_signature_de_rustls_0_23_46() {
        let a = fournisseur_ring().signature_verification_algorithms;
        let tous: Vec<String> = a.all.iter().map(|x| empreinte(*x)).collect();
        let attendus_tous = vec![
            format!("{P256}/{ECDSA_SHA256}"),
            format!("{P256}/{ECDSA_SHA384}"),
            format!("{P384}/{ECDSA_SHA256}"),
            format!("{P384}/{ECDSA_SHA384}"),
            "06032b6570/06032b6570".to_owned(),
            pss(0),
            pss(1),
            pss(2),
            format!("{RSA}/06092a864886f70d01010b0500"),
            format!("{RSA}/06092a864886f70d01010c0500"),
            format!("{RSA}/06092a864886f70d01010d0500"),
            format!("{RSA}/06092a864886f70d01010b"),
            format!("{RSA}/06092a864886f70d01010c"),
            format!("{RSA}/06092a864886f70d01010d"),
        ];
        assert_eq!(tous, attendus_tous);

        let obtenue: Vec<(SignatureScheme, Vec<String>)> = a
            .mapping
            .iter()
            .map(|(s, v)| (*s, v.iter().map(|x| empreinte(*x)).collect()))
            .collect();
        let attendue_table = vec![
            (
                SignatureScheme::ECDSA_NISTP384_SHA384,
                vec![
                    format!("{P384}/{ECDSA_SHA384}"),
                    format!("{P256}/{ECDSA_SHA384}"),
                ],
            ),
            (
                SignatureScheme::ECDSA_NISTP256_SHA256,
                vec![
                    format!("{P256}/{ECDSA_SHA256}"),
                    format!("{P384}/{ECDSA_SHA256}"),
                ],
            ),
            (
                SignatureScheme::ED25519,
                vec!["06032b6570/06032b6570".to_owned()],
            ),
            (SignatureScheme::RSA_PSS_SHA512, vec![pss(2)]),
            (SignatureScheme::RSA_PSS_SHA384, vec![pss(1)]),
            (SignatureScheme::RSA_PSS_SHA256, vec![pss(0)]),
            (
                SignatureScheme::RSA_PKCS1_SHA512,
                vec![format!("{RSA}/06092a864886f70d01010d0500")],
            ),
            (
                SignatureScheme::RSA_PKCS1_SHA384,
                vec![format!("{RSA}/06092a864886f70d01010c0500")],
            ),
            (
                SignatureScheme::RSA_PKCS1_SHA256,
                vec![format!("{RSA}/06092a864886f70d01010b0500")],
            ),
        ];
        assert_eq!(obtenue, attendue_table);
    }

    #[test]
    fn alea_systeme_remplit_le_tampon() {
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        AleaSysteme.fill(&mut a).unwrap();
        AleaSysteme.fill(&mut b).unwrap();
        assert_ne!(a, [0u8; 32]);
        assert_ne!(a, b);
    }
}
