//! Aides de test du module de routes `prelevements` (lot L3, PR 14) : corps d'exemple des
//! mutations. Aucun numéro de compte écrit en dur : le compte désigné est le sous-compte fixe du
//! référentiel de test ; aucun taux ni plafond (paquet du pays).

/// Paramétrage d'exemple : le prélèvement sur paiements reçus, supporté par le dossier.
pub const PARAMETRAGE: &str =
    r#"{"prelevements":[{"code":"PRELEVEMENT_PAIEMENT_RECU","role":"charge_prelevement"}]}"#;

/// Corps de désignation du rôle `role` sur le compte `compte`.
pub fn corps_designation(role: &str, compte: &str) -> String {
    format!(r#"{{"role":"{role}","compte":"{compte}"}}"#)
}

/// Corps d'exemple des mutations du module `prelevements` (`commun::serveur::corps_de`). Le
/// paramétrage publie une version à chaque appel ; la désignation reprend le sous-compte fixe
/// (version 1 au premier appel, puis aucun changement) ; les propositions n'ont pas de corps
/// (lignes reconnues sans proposition en cours).
pub fn corps(cas: api::serveur::routes::prelevements::Cas) -> &'static str {
    use api::serveur::routes::prelevements::Cas;
    use std::sync::OnceLock;
    static DESIGNATION: OnceLock<String> = OnceLock::new();
    match cas {
        Cas::PublierParametrage => PARAMETRAGE,
        Cas::DesignerCompte => DESIGNATION.get_or_init(|| {
            corps_designation(
                "charge_prelevement",
                &super::referentiel::sous_compte_fixe().to_string(),
            )
        }),
        Cas::ListerParametrages
        | Cas::ListerCodes
        | Cas::LireComptes
        | Cas::Reconnaissance
        | Cas::Proposer
        | Cas::ListerPropositions => "",
    }
}
