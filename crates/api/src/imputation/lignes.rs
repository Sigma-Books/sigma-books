//! Lecture des lignes d'une facture extraite pour l'imputation : bases hors taxes, taux de TVA,
//! date, devise. **Aucun montant n'est repris du document pour l'écriture** : seules les bases
//! lignes par ligne servent d'entrée au constructeur, qui recalcule la TVA et les totaux
//! (`compta_core::proposition`, principe 8 de la spec §2).

use compta_core::TauxTva;
use ia::schema::Facture;
use ia::valeurs::{AvecDecimal, Champ};
use rust_decimal::Decimal;
use time::Date;

/// Code de repli manuel : une donnée requise de la pièce manque ou est illisible.
pub const DONNEES_INCOMPLETES: &str = "donnees_incompletes";

/// Ligne de la facture à imputer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneALire {
    /// Désignation lue (donnée non fiable, jamais un montant).
    pub libelle: Option<String>,
    /// Base hors taxes lue.
    pub base: Decimal,
    /// Taux de TVA ; `None` : ligne sans TVA (absent ou nul).
    pub taux: Option<TauxTva>,
}

fn taux_depuis(champ: &Champ<ia::valeurs::Taux>) -> Result<Option<TauxTva>, &'static str> {
    match champ {
        Champ::Absent => Ok(None),
        Champ::Illisible => Err(DONNEES_INCOMPLETES),
        Champ::Valeur(t) => {
            let d = t.decimal();
            if d.is_zero() {
                return Ok(None);
            }
            TauxTva::parse(&d.normalize().to_string())
                .map(Some)
                .map_err(|_| DONNEES_INCOMPLETES)
        }
    }
}

/// Lignes à imputer d'une facture. Sans ligne détaillée, une ligne **synthétique** porte le
/// total hors taxes (et l'unique taux de TVA lu, s'il y en a un seul).
///
/// # Errors
/// [`DONNEES_INCOMPLETES`] : base illisible ou absente, taux illisible, plusieurs taux sans ligne.
pub fn lignes_a_imputer(f: &Facture) -> Result<Vec<LigneALire>, &'static str> {
    if f.lignes.is_empty() {
        let base = f
            .total_ht
            .valeur()
            .map(AvecDecimal::decimal)
            .ok_or(DONNEES_INCOMPLETES)?;
        let taux = match f.tva.as_slice() {
            [] => None,
            [une] => taux_depuis(&une.taux)?,
            _ => return Err(DONNEES_INCOMPLETES),
        };
        return Ok(vec![LigneALire {
            libelle: None,
            base,
            taux,
        }]);
    }
    f.lignes
        .iter()
        .map(|l| {
            Ok(LigneALire {
                libelle: l.designation.as_ref().map(|d| d.as_str().to_owned()),
                base: l
                    .montant_ht
                    .valeur()
                    .map(AvecDecimal::decimal)
                    .ok_or(DONNEES_INCOMPLETES)?,
                taux: taux_depuis(&l.taux_tva)?,
            })
        })
        .collect()
}

/// Date de la facture, requise (un brouillon a une date comptable).
///
/// # Errors
/// [`DONNEES_INCOMPLETES`] si elle est absente ou illisible.
pub fn date_de(f: &Facture) -> Result<Date, &'static str> {
    f.date
        .valeur()
        .map(ia::valeurs::DateIso::date)
        .ok_or(DONNEES_INCOMPLETES)
}

/// Libellé du brouillon : le nom du tiers **du dossier** puis le numéro lu, sans caractère de
/// contrôle, borné à 200 caractères (borne de la colonne).
#[must_use]
pub fn libelle(nom_tiers: &str, numero: Option<&str>) -> String {
    let brut = match numero {
        Some(n) => format!("{nom_tiers} {n}"),
        None => nom_tiers.to_owned(),
    };
    let propre: String = brut
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let court: String = propre.trim().chars().take(200).collect();
    if court.trim().is_empty() {
        "Facture".to_owned()
    } else {
        court
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facture(json: &str) -> Facture {
        crate::imputation::essais::facture(json, "ZZD")
    }

    const AVEC_LIGNES: &str = r#"{"version":1,"type_document":"facture_achat","numero":"F-1",
        "date":"2026-03-10","lignes":[
          {"designation":"A","quantite":"1","prix_unitaire":"100.00","montant_ht":"100.00","taux_tva":"10"},
          {"designation":"B","quantite":"1","prix_unitaire":"50.00","montant_ht":"50.00","taux_tva":"0"}],
        "total_ht":"150.00","tva":[{"taux":"10","montant":"10.00"}],"total_ttc":"160.00","devise":"ZZD"}"#;

    #[test]
    fn des_lignes_detaillees_donnent_bases_et_taux_et_un_taux_nul_est_sans_tva() {
        let l = lignes_a_imputer(&facture(AVEC_LIGNES)).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].base, Decimal::new(10000, 2));
        assert_eq!(l[0].taux.map(TauxTva::valeur), Some(Decimal::from(10)));
        assert_eq!(l[1].taux, None);
    }

    #[test]
    fn sans_ligne_le_total_hors_taxes_porte_une_ligne_synthetique() {
        let f = facture(
            r#"{"version":1,"type_document":"facture_achat","date":"2026-03-10","lignes":[],
                "total_ht":"100.00","tva":[{"taux":"10","montant":"10.00"}],
                "total_ttc":"110.00","devise":"ZZD"}"#,
        );
        let l = lignes_a_imputer(&f).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].libelle, None);
        assert_eq!(l[0].base, Decimal::new(10000, 2));
        assert_eq!(l[0].taux.map(TauxTva::valeur), Some(Decimal::from(10)));
    }

    #[test]
    fn plusieurs_taux_sans_ligne_ou_un_montant_absent_replient_en_manuel() {
        let f = facture(
            r#"{"version":1,"type_document":"facture_achat","date":"2026-03-10","lignes":[],
                "total_ht":"100.00","tva":[{"taux":"10","montant":"5.00"},{"taux":"18","montant":"9.00"}],
                "devise":"ZZD"}"#,
        );
        assert_eq!(lignes_a_imputer(&f), Err(DONNEES_INCOMPLETES));
        let g = facture(
            r#"{"version":1,"type_document":"facture_achat","date":"2026-03-10",
                "lignes":[{"designation":"A","taux_tva":"10"}],"devise":"ZZD"}"#,
        );
        assert_eq!(lignes_a_imputer(&g), Err(DONNEES_INCOMPLETES));
    }

    #[test]
    fn la_date_est_requise() {
        let f = facture(r#"{"version":1,"type_document":"facture_achat","devise":"ZZD"}"#);
        assert_eq!(date_de(&f), Err(DONNEES_INCOMPLETES));
    }

    #[test]
    fn le_libelle_est_propre_et_borne() {
        assert_eq!(libelle("Dupont", Some("F-1")), "Dupont F-1");
        assert_eq!(libelle("Dup\nont", None), "Dup ont");
        assert_eq!(libelle("é", Some(&"x".repeat(400))).chars().count(), 200);
        assert_eq!(libelle("  ", None), "Facture");
    }
}
