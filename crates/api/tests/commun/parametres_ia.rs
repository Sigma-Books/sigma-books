//! Corps d'exemple du module `parametres_ia` (L4, PR 17-2) pour les harnais génériques.

use api::serveur::routes::parametres_ia::Cas;

/// Corps de la mutation du module : allume l'interrupteur d'un dossier sans réglage (version 0).
/// Rejoué par un autre administrateur sur le même dossier, il ne change rien (200 `inchange`).
pub fn corps(cas: Cas) -> &'static str {
    match cas {
        Cas::Ecrire => r#"{"version":0,"ia_active_dossier":true}"#,
        Cas::Lire => "",
    }
}
