//! Aides de test du module de routes `tiers` (lot L3, PR 7a ; ADR 0031).

use std::sync::OnceLock;

/// Corps d'exemple des mutations du module `tiers` (`commun::serveur::corps_de`). Joués dans
/// l'ordre de la table sur le tiers fixe d'un dossier (isolation, audit), ils réussissent tous :
/// création d'un client, renommage, archivage, désarchivage, une coordonnée bancaire.
pub fn corps(cas: api::serveur::routes::tiers::Cas) -> &'static str {
    use api::serveur::routes::tiers::Cas;
    static CREATION: OnceLock<String> = OnceLock::new();
    match cas {
        Cas::Creer => CREATION.get_or_init(|| {
            format!(
                r#"{{"nom":"Client du test","type":"client","compte_collectif":"{}"}}"#,
                super::referentiel::comptes().collectif
            )
        }),
        Cas::Modifier => r#"{"nom":"Tiers renommé"}"#,
        Cas::Archiver => r#"{"motif":"Plus de relation commerciale"}"#,
        Cas::ModifierComptesBancaires => {
            r#"{"comptes":[{"type":"RIB","numero":"SN000 00000 000000000000 00"}]}"#
        }
        // Fusion, rupture, anonymisation (administrateur, session fraîche). Dans le harnais
        // d'isolation, le corps d'exemple est refusé par le cas d'usage, après Cedar et le rôle
        // relu en base, sans rien changer : cible absente (404), aucune fusion à rompre (409),
        // tiers fixe actif (409 `tiers_non_archive`). `tests/audit.rs` fusionne réellement le
        // tiers fixe (cible : le client créé) ; la rupture et l'anonymisation y réussissent avec
        // ces corps. Les cas métier sont dans `tests/tiers_fusion.rs`.
        Cas::Fusionner => r#"{"cible":"00000000-0000-4000-8000-000000000000","motif":"Doublon"}"#,
        Cas::RompreFusion => r#"{"motif":"Fusion par erreur"}"#,
        Cas::Desarchiver => "{}",
        Cas::Anonymiser => r#"{"etape":"contact"}"#,
        Cas::Lister | Cas::Lire | Cas::LireComptesBancaires | Cas::ApercevoirFusion => "",
    }
}
