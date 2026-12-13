//! Interface neutre d'un fournisseur de modèle (ADR 0036 point 1, B1).
//!
//! Le trait est dans la crate **pure** : aucune dépendance à une base, à un client HTTP ni à un
//! exécuteur. L'implémentation HTTP (derrière le proxy sortant en liste blanche, TLS vérifié,
//! délai et taille bornés, clé lue des secrets d'exécution) est dans `api` (PR 7) ; l'enregistreur
//! et le fictif sont ici. **Aucun fournisseur, aucun modèle, aucune URL n'est codé en dur.**
//!
//! Le futur retourné est `Send` pour être attendu dans le pipeline de `api`. Le trait n'est pas
//! utilisable en objet (`dyn`) : `api` l'emploie en paramètre générique (choix Sigma, noté dans
//! la PR).

use std::future::Future;

use crate::erreur::ErreurFournisseur;
use crate::requete::{ReponseBrute, RequeteModele};

/// Fournisseur de modèle : requête typée, réponse brute bornée.
///
/// Contrat de toute implémentation :
/// - **ne jamais dépasser** `requete.bornes()` (délai, taille de réponse) ;
/// - n'envoyer **rien d'autre** que ce que la requête porte ; aucun outil, aucune URL suivie ;
/// - ne jamais renvoyer au fournisseur de correction, d'écriture validée ni de règle ;
/// - ne journaliser **aucun contenu** (menace F2.11) ;
/// - ne pas rejouer d'elle-même : seule une erreur de transport est rejouée, par l'appelant
///   et de façon bornée.
pub trait FournisseurModele: Send + Sync {
    /// Envoie la requête et rend la réponse brute.
    ///
    /// # Errors
    /// [`ErreurFournisseur`] : codes stables, jamais un contenu.
    fn appeler(
        &self,
        requete: &RequeteModele,
    ) -> impl Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send;
}
