//! Implémentation HTTP de [`FournisseurModele`] (ADR 0036 point 1) : une destination (une
//! région), un modèle, une clé. L'adaptateur de protocole est [`super::protocole`] ; le transport
//! est [`super::http`]. Aucun fournisseur ni modèle n'est connu du code : ils viennent des
//! déclarations de l'exploitant.

use std::time::Instant;

use ia::{ErreurFournisseur, FournisseurModele, ReponseBrute, RequeteModele};

use super::http::{ClientHttps, Secret, Terminaison};
use super::protocole;

/// Fournisseur joignable par HTTPS pour une région.
#[derive(Debug, Clone)]
pub struct FournisseurHttp {
    client: ClientHttps,
    terminaison: Terminaison,
    cle: Option<Secret>,
    modele_distant: String,
}

impl FournisseurHttp {
    /// Fournisseur pour une destination, un modèle distant et une clé (absente : aucune
    /// authentification, admise seulement en mode `instance` : contrôlé à la déclaration).
    #[must_use]
    pub fn new(
        client: ClientHttps,
        terminaison: Terminaison,
        cle: Option<Secret>,
        modele_distant: String,
    ) -> Self {
        Self {
            client,
            terminaison,
            cle,
            modele_distant,
        }
    }
}

impl FournisseurModele for FournisseurHttp {
    async fn appeler(&self, requete: &RequeteModele) -> Result<ReponseBrute, ErreurFournisseur> {
        let bornes = *requete.bornes();
        let corps = protocole::corps_requete(requete, &self.modele_distant)?;
        let debut = Instant::now();
        let reponse = self
            .client
            .poster(
                &self.terminaison,
                self.cle.as_ref(),
                corps,
                bornes.delai_max,
                bornes.octets_reponse_max,
            )
            .await?;
        let lecture = protocole::lire_reponse(&reponse.corps)?;
        ReponseBrute::new(
            lecture.texte,
            lecture.jetons_entrants,
            lecture.jetons_sortants,
            debut.elapsed(),
            bornes.octets_reponse_max,
        )
    }
}
