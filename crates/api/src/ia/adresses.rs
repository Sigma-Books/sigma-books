//! Adresses de destination admises (ADR 0036 point 4, menace F5.7 : sortie réseau détournée).
//!
//! Une adresse n'est admise que si elle est **publique** : toute adresse de bouclage, privée, de
//! lien local, partagée, réservée, de diffusion, de documentation ou multidiffusion est refusée,
//! ainsi que celles qui **embarquent** une adresse IPv4 (IPv4 mappée, NAT64, 6to4). Seul un hôte
//! listé explicitement pour une région en mode `instance` (modèle auto-hébergé, souvent sur un
//! réseau interne) échappe à ce refus, **sauf les adresses de lien local** (`169.254.0.0/16`, `fe80::/10` :
//! services de métadonnées des hébergeurs), refusées dans tous les modes : voir
//! [`crate::ia::http::Terminaison`] et [`est_lien_local`].

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn v4_publique(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

fn v6_publique(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4() {
        return v4_publique(v4);
    }
    let s = ip.segments();
    // NAT64 (64:ff9b::/96) : l'adresse IPv4 est dans les 32 derniers bits.
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6].iter().all(|x| *x == 0) {
        let o = ip.octets();
        return v4_publique(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    // 6to4 (2002::/16) : l'adresse IPv4 suit le préfixe.
    if s[0] == 0x2002 {
        let o = ip.octets();
        return v4_publique(Ipv4Addr::new(o[2], o[3], o[4], o[5]));
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        // Documentation (2001:db8::/32), Teredo (2001::/32), « discard » (100::/64), site-local
        // obsolète (fec0::/10).
        || (s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] == 0))
        || (s[0] == 0x0100 && s[1..4].iter().all(|x| *x == 0))
        || (s[0] & 0xffc0 == 0xfec0))
}

fn v4_integree(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4() {
        return Some(v4);
    }
    let s = ip.segments();
    let o = ip.octets();
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6].iter().all(|x| *x == 0) {
        return Some(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    (s[0] == 0x2002).then(|| Ipv4Addr::new(o[2], o[3], o[4], o[5]))
}

/// Vrai si l'adresse est de **lien local** (`169.254.0.0/16`, `fe80::/10`, y compris IPv4 embarquée) :
/// c'est l'adresse des **services de métadonnées** des hébergeurs (169.254.169.254) et des voisins
/// du segment. **Refusée dans tous les modes**, y compris pour un hôte déclaré en mode `instance`.
#[must_use]
pub fn est_lien_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_unicast_link_local() || v4_integree(v6).is_some_and(|v4| v4.is_link_local())
        }
    }
}

/// Vrai si l'adresse est publique (admise sans condition).
#[must_use]
pub fn est_publique(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_publique(v4),
        IpAddr::V6(v6) => v6_publique(v6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(t: &str) -> IpAddr {
        t.parse().unwrap()
    }

    #[test]
    fn le_lien_local_est_reconnu_y_compris_embarque() {
        for t in [
            "169.254.169.254",
            "169.254.0.1",
            "fe80::1",
            "febf::1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "2002:a9fe:a9fe::1",
        ] {
            assert!(est_lien_local(ip(t)), "{t}");
        }
        for t in [
            "127.0.0.1",
            "10.0.0.1",
            "8.8.8.8",
            "::1",
            "fc00::1",
            "2606:4700::1",
        ] {
            assert!(!est_lien_local(ip(t)), "{t}");
        }
    }

    #[test]
    fn les_adresses_internes_sont_refusees() {
        for t in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "0.1.2.3",
            "100.64.0.1",
            "198.18.0.1",
            "192.0.0.8",
            "192.0.2.1",
            "224.0.0.1",
            "255.255.255.255",
            "240.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
            "100::1",
            "fec0::1",
            // IPv4 embarquée dans une adresse IPv6.
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a00:1",
            "2002:7f00:1::1",
            "2002:c0a8:101::1",
        ] {
            assert!(!est_publique(ip(t)), "{t}");
        }
    }

    #[test]
    fn les_adresses_publiques_sont_admises() {
        for t in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.32.0.1",
            "100.63.255.255",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
        ] {
            assert!(est_publique(ip(t)), "{t}");
        }
    }
}
