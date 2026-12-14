//! Reconnaissance du tiers d'une pièce (spec §8.5, §8.7 : « tiers connu »). **Correspondance
//! exacte** : l'IA ne crée jamais de tiers et ne choisit jamais « le plus proche ».
//!
//! Ordre : identifiant légal d'un type du paquet du pays (valeur normalisée identique), puis nom
//! normalisé identique (`compta_core::normaliser_nom`, ADR 0040 point 2). Un résultat **unique** est
//! requis à chaque étape ; deux tiers ou plus : ambigu, donc inconnu. Le type du tiers doit être
//! celui que l'écriture type attend (fournisseur pour un achat, client pour une vente).
//!
//! Références ouvertes le 2026-12-14 : Tryton `modules/document_incoming_ocr/document.py:328-362`
//! (nom `ilike` unique `:342`, identifiant fiscal unique `:349-362`, sinon tiers inconnu) ; OCA
//! `base_business_document_import/models/business_document_import.py:305-420` (`_match_partner` :
//! référence, TVA exacte, contact, nom, `limit=1`). Sigma est **plus strict** sur un point : une
//! ambiguïté donne « inconnu » au lieu du premier résultat (choix Sigma : un tiers faux est une
//! erreur silencieuse de comptabilité, un tiers inconnu est une alerte).

use compta_core::normaliser_nom;
use uuid::Uuid;

use crate::base::imputation::TiersLu;

/// Valeur d'identifiant légal normalisée comme la colonne `valeur_normalisee` (majuscules, sans
/// blanc) ; `None` si elle est vide après normalisation. Plus stricte que la base si elle diffère
/// (caractères de format Unicode) : elle ne peut que manquer une correspondance, jamais en inventer.
#[must_use]
pub fn identifiant_normalise(valeur: &str) -> Option<String> {
    let v: String = valeur
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect();
    (!v.is_empty()).then_some(v)
}

/// Tiers reconnu, ou `None` (inconnu ou ambigu).
///
/// `par_identifiant` : tiers actifs portant l'identifiant lu (lecture de la base) ; `genre` : type
/// de tiers attendu.
#[must_use]
pub fn reconnaitre(
    nom: Option<&str>,
    genre: &str,
    tiers: &[TiersLu],
    par_identifiant: &[Uuid],
) -> Option<Uuid> {
    let du_genre = |id: &Uuid| tiers.iter().any(|t| t.id == *id && t.genre == genre);
    let mut ids: Vec<Uuid> = par_identifiant.iter().copied().filter(du_genre).collect();
    ids.sort();
    ids.dedup();
    match ids.as_slice() {
        [un] => return Some(*un),
        [] => {}
        _ => return None,
    }
    let cherche = normaliser_nom(nom?);
    if cherche.is_empty() {
        return None;
    }
    let mut trouves = tiers
        .iter()
        .filter(|t| t.genre == genre && normaliser_nom(&t.nom) == cherche)
        .map(|t| t.id);
    match (trouves.next(), trouves.next()) {
        (Some(un), None) => Some(un),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiers(n: u128, nom: &str, genre: &str) -> TiersLu {
        TiersLu {
            id: Uuid::from_u128(n),
            nom: nom.to_owned(),
            genre: genre.to_owned(),
            compte_collectif: "401".to_owned(),
        }
    }

    #[test]
    fn un_nom_identique_sans_casse_ni_accent_est_reconnu() {
        let t = [tiers(1, "Société Équipements", "fournisseur")];
        assert_eq!(
            reconnaitre(Some("SOCIETE   equipements"), "fournisseur", &t, &[]),
            Some(Uuid::from_u128(1))
        );
    }

    #[test]
    fn un_nom_voisin_n_est_jamais_reconnu() {
        let t = [tiers(1, "Société Équipements", "fournisseur")];
        assert_eq!(
            reconnaitre(Some("Société Equipement"), "fournisseur", &t, &[]),
            None
        );
    }

    #[test]
    fn deux_tiers_de_meme_nom_sont_ambigus() {
        let t = [
            tiers(1, "Dupont", "fournisseur"),
            tiers(2, "DUPONT", "fournisseur"),
        ];
        assert_eq!(reconnaitre(Some("dupont"), "fournisseur", &t, &[]), None);
    }

    #[test]
    fn le_type_du_tiers_doit_etre_celui_attendu() {
        let t = [tiers(1, "Dupont", "client")];
        assert_eq!(reconnaitre(Some("Dupont"), "fournisseur", &t, &[]), None);
    }

    #[test]
    fn l_identifiant_unique_l_emporte_sur_le_nom() {
        let t = [
            tiers(1, "Autre nom", "fournisseur"),
            tiers(2, "Dupont", "fournisseur"),
        ];
        assert_eq!(
            reconnaitre(Some("Dupont"), "fournisseur", &t, &[Uuid::from_u128(1)]),
            Some(Uuid::from_u128(1))
        );
    }

    #[test]
    fn deux_tiers_pour_un_identifiant_sont_ambigus_meme_si_le_nom_est_unique() {
        let t = [
            tiers(1, "A", "fournisseur"),
            tiers(2, "B", "fournisseur"),
            tiers(3, "Dupont", "fournisseur"),
        ];
        assert_eq!(
            reconnaitre(
                Some("Dupont"),
                "fournisseur",
                &t,
                &[Uuid::from_u128(1), Uuid::from_u128(2)]
            ),
            None
        );
    }

    #[test]
    fn sans_nom_ni_identifiant_le_tiers_est_inconnu() {
        let t = [tiers(1, "Dupont", "fournisseur")];
        assert_eq!(reconnaitre(None, "fournisseur", &t, &[]), None);
        assert_eq!(reconnaitre(Some("  "), "fournisseur", &t, &[]), None);
    }

    #[test]
    fn l_identifiant_se_normalise_comme_la_base() {
        assert_eq!(
            identifiant_normalise(" ab 123\u{a0}x ").as_deref(),
            Some("AB123X")
        );
        assert_eq!(identifiant_normalise(" \t "), None);
    }
}
