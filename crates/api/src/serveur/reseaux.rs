//! Listes de réseaux (plages CIDR) : mandataires de confiance (`SIGMA_MANDATAIRES_CONFIANCE`) et
//! adresses du relais de courriel (`SIGMA_COURRIEL_ADRESSES_RELAIS`). Sans dépendance : une
//! plage est une base et un préfixe ; une liste vide est **« non configurée »**, jamais « tout ».

use std::net::IpAddr;

/// Nombre maximal de plages d'une liste (borne la longueur de la configuration).
const PLAGES_MAX: usize = 64;

/// Une plage d'adresses : `base/prefixe` (une adresse seule vaut `/32` ou `/128`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reseau {
    base: u128,
    masque: u128,
    v6: bool,
}

/// Erreur de lecture d'une liste de réseaux (sans écho de la valeur : elle vient de la
/// configuration, mais le texte n'a pas à sortir).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("liste de réseaux invalide (adresse ou plage CIDR attendue, séparées par des virgules)")]
pub struct ErreurReseau;

/// Représentation commune : IPv4 en 32 bits de poids faible, IPv6 en 128 bits.
fn valeur(ip: IpAddr) -> (u128, bool) {
    match ip {
        IpAddr::V4(v4) => (u128::from(u32::from(v4)), false),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(
            || (u128::from(v6), true),
            |v4| (u128::from(u32::from(v4)), false),
        ),
    }
}

impl Reseau {
    /// Lit `adresse` ou `adresse/préfixe`.
    ///
    /// # Errors
    /// [`ErreurReseau`] : adresse invalide, préfixe absent de la plage 0 à 32 (IPv4) ou 128.
    pub fn lire(texte: &str) -> Result<Self, ErreurReseau> {
        let (adresse, prefixe) = match texte.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (texte, None),
        };
        let ip: IpAddr = adresse.trim().parse().map_err(|_| ErreurReseau)?;
        let (valeur_ip, v6) = valeur(ip);
        let largeur: u32 = if v6 { 128 } else { 32 };
        let prefixe = match prefixe {
            None => largeur,
            Some(p) => p
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|p| *p <= largeur)
                .ok_or(ErreurReseau)?,
        };
        // Une adresse IPv4 écrite en IPv6 mappé (`::ffff:a.b.c.d/n`) n'a pas de préfixe en
        // 128 bits qui ait un sens : refusée si le préfixe dépasse l'IPv4.
        let masque = if prefixe == 0 {
            0
        } else {
            (u128::MAX << (128 - prefixe.min(128))) >> (128 - largeur)
        };
        Ok(Self {
            base: valeur_ip & masque,
            masque,
            v6,
        })
    }

    /// Les deux plages ont-elles une adresse en commun ? (Deux plages CIDR sont emboîtées ou
    /// disjointes : il suffit de tester la base de chacune dans l'autre.)
    #[must_use]
    pub fn recoupe(&self, autre: &Self) -> bool {
        self.v6 == autre.v6
            && (autre.base & self.masque == self.base || self.base & autre.masque == autre.base)
    }

    /// `ip` est-elle dans la plage ? (une IPv4 mappée en IPv6 compte comme l'IPv4.)
    #[must_use]
    pub fn contient(&self, ip: IpAddr) -> bool {
        let (v, v6) = valeur(ip);
        v6 == self.v6 && v & self.masque == self.base
    }
}

/// Liste de plages. Vide : **non configurée** ([`ListeReseaux::est_vide`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListeReseaux(Vec<Reseau>);

impl ListeReseaux {
    /// Lit une liste séparée par des virgules (au plus 64 plages).
    ///
    /// # Errors
    /// [`ErreurReseau`] : élément invalide, élément vide ou trop de plages.
    pub fn lire(texte: &str) -> Result<Self, ErreurReseau> {
        let plages = texte
            .split(',')
            .map(Reseau::lire)
            .collect::<Result<Vec<_>, _>>()?;
        if plages.len() > PLAGES_MAX {
            return Err(ErreurReseau);
        }
        Ok(Self(plages))
    }

    /// Aucune plage : liste non configurée.
    #[must_use]
    pub fn est_vide(&self) -> bool {
        self.0.is_empty()
    }

    /// Une plage de cette liste en recoupe-t-elle une de `autre` ?
    #[must_use]
    pub fn recoupe(&self, autre: &Self) -> bool {
        self.0.iter().any(|a| autre.0.iter().any(|b| a.recoupe(b)))
    }

    /// `ip` appartient-elle à l'une des plages ?
    #[must_use]
    pub fn contient(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|r| r.contient(ip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(t: &str) -> IpAddr {
        t.parse().unwrap()
    }

    #[test]
    fn une_plage_contient_ses_adresses_et_seulement_elles() {
        let l = ListeReseaux::lire("192.0.2.0/24, 2001:db8:1::/48, 198.51.100.7").unwrap();
        assert!(l.contient(ip("192.0.2.200")));
        assert!(!l.contient(ip("192.0.3.1")));
        assert!(l.contient(ip("2001:db8:1:ffff::1")));
        assert!(!l.contient(ip("2001:db8:2::1")));
        assert!(l.contient(ip("198.51.100.7")));
        assert!(!l.contient(ip("198.51.100.8")));
        // IPv4 mappée en IPv6 (écouteur à double pile) : comptée comme l'IPv4.
        assert!(l.contient(ip("::ffff:192.0.2.9")));
        // Pas de confusion entre familles : `::c000:200` n'est pas 192.0.2.0.
        assert!(!l.contient(ip("::c000:201")));
    }

    #[test]
    fn deux_listes_se_recoupent_quand_une_plage_en_contient_une_autre_ou_l_egale() {
        let l = |t: &str| ListeReseaux::lire(t).unwrap();
        assert!(l("10.0.0.0/8").recoupe(&l("10.1.2.0/24")));
        assert!(l("10.1.2.0/24").recoupe(&l("10.0.0.0/8")));
        assert!(l("192.0.2.7").recoupe(&l("192.0.2.7/32")));
        assert!(l("192.0.2.0/24, 10.0.0.0/8").recoupe(&l("198.51.100.0/24, 10.9.0.0/16")));
        assert!(!l("10.0.0.0/8").recoupe(&l("192.0.2.0/24")));
        assert!(!l("192.0.2.0/25").recoupe(&l("192.0.2.128/25")));
        assert!(l("2001:db8::/32").recoupe(&l("2001:db8:1::/48")));
        assert!(!l("2001:db8::/32").recoupe(&l("2001:db9::/32")));
        // Familles distinctes : jamais.
        assert!(!l("0.0.0.0/0").recoupe(&l("::/0")));
        assert!(!l("10.0.0.0/8").recoupe(&ListeReseaux::default()));
    }

    #[test]
    fn les_extremes_et_les_erreurs() {
        assert!(
            Reseau::lire("0.0.0.0/0")
                .unwrap()
                .contient(ip("203.0.113.9"))
        );
        assert!(
            !Reseau::lire("0.0.0.0/0")
                .unwrap()
                .contient(ip("2001:db8::1"))
        );
        assert!(Reseau::lire("::/0").unwrap().contient(ip("2001:db8::1")));
        for mauvais in [
            "",
            "x",
            "192.0.2.0/33",
            "2001:db8::/129",
            "192.0.2.0/",
            "192.0.2.0/-1",
            ",",
            "192.0.2.0,",
        ] {
            assert!(ListeReseaux::lire(mauvais).is_err(), "{mauvais:?}");
        }
        let trop = vec!["192.0.2.1"; 65].join(",");
        assert!(ListeReseaux::lire(&trop).is_err());
        assert!(ListeReseaux::default().est_vide());
        assert!(!ListeReseaux::default().contient(ip("192.0.2.1")));
    }
}
