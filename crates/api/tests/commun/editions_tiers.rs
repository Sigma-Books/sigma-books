//! Aides de test du module de routes `editions_tiers` (lot L3, PR 10) : corps d'exemple des routes
//! (toutes en lecture, `GET` sans corps).

/// Corps d'exemple des routes du module `editions_tiers` (`commun::serveur::corps_de`) : aucune
/// mutation, aucun corps.
pub fn corps(cas: api::serveur::routes::editions_tiers::Cas) -> &'static str {
    use api::serveur::routes::editions_tiers::Cas;
    match cas {
        Cas::BalanceAgee | Cas::GrandLivre | Cas::Balance | Cas::Releve => "",
    }
}
