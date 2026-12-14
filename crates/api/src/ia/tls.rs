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

/// Aléa du système d'exploitation (`getrandom`, déjà employé pour les jetons de session).
#[derive(Debug)]
struct AleaSysteme;

impl SecureRandom for AleaSysteme {
    fn fill(&self, tampon: &mut [u8]) -> Result<(), GetRandomFailed> {
        getrandom::fill(tampon).map_err(|_| GetRandomFailed)
    }
}

/// Chargement des clés privées par `ring` (le client sortant n'en présente aucune : pas
/// d'authentification du client).
#[derive(Debug)]
struct CleRing;

impl KeyProvider for CleRing {
    fn load_private_key(
        &self,
        cle_der: PrivateKeyDer<'static>,
    ) -> Result<Arc<dyn SigningKey>, Error> {
        sign::any_supported_type(&cle_der)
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
    use rustls::{CipherSuite, NamedGroup};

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

    #[test]
    fn algorithmes_de_signature_de_rustls_0_23_46() {
        let a = fournisseur_ring().signature_verification_algorithms;
        assert_eq!(a.all.len(), 14);
        assert_eq!(a.mapping.len(), 9);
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
