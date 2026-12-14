//! Comptes candidats d'une imputation (spec §8.5 étage 3 : « filtrés par tronc plausible »).
//!
//! Les **troncs** viennent des écritures types de `syscohada` ; un tronc couvre ses descendants du
//! plan du dossier. Or un tronc peut couvrir des comptes de **sens normal inverse** de sa famille
//! (`601` couvre `6019`, rabais obtenus créditeur ; `701` couvre `7019`). Le filtre est donc
//! celui du **sens normal du compte d'après le plan du dossier** : on ne garde sous un tronc que
//! les comptes dont le sens normal est celui du tronc (ou « variable »). Aucune règle « les comptes
//! à terminaison 9 » n'est codée (règle absolue 9, multi-pays) ; un compte à sens inverse n'est
//! offert que par l'écriture type dont **le tronc** est lui-même de ce sens (le type « non
//! ventilé » des avoirs, décision D3 du plan L4).

use std::collections::BTreeSet;

use compta_core::{NumeroCompte, PlanComptes, SensNormal};
use syscohada::{CategorieLigne, EcritureType, EcrituresTypes};

/// Catégories de lignes d'une écriture type qui portent l'imputation (le reste : TVA, tiers).
pub const CATEGORIES_IMPUTEES: [CategorieLigne; 3] = [
    CategorieLigne::Charge,
    CategorieLigne::Produit,
    CategorieLigne::Immobilisation,
];

/// Deux sens normaux sont compatibles s'ils sont égaux ou si l'un est « variable ».
#[must_use]
pub fn sens_compatibles(a: SensNormal, b: SensNormal) -> bool {
    a == b || a == SensNormal::Variable || b == SensNormal::Variable
}

/// Écritures types **complètes** d'un type de pièce (`facture_achat`, `avoir_vente`…) qui se
/// passent dans un journal d'un type donné, dans l'ordre des données (ordre de préférence).
#[must_use]
pub fn types_du_document<'a>(types: &'a EcrituresTypes, document: &str) -> Vec<&'a EcritureType> {
    types
        .types()
        .iter()
        .filter(|t| {
            t.est_complete()
                && t.type_journal().is_some()
                && t.documents().iter().any(|d| d == document)
        })
        .collect()
}

/// Comptes de **mouvement actifs** du plan sous `tronc` (lui compris) dont le sens normal est
/// compatible avec celui du tronc, par numéro croissant. Vide si le tronc n'est pas au plan.
#[must_use]
pub fn comptes_sous_tronc(plan: &PlanComptes, tronc: &NumeroCompte) -> Vec<NumeroCompte> {
    let Some(racine) = plan.compte(tronc) else {
        return Vec::new();
    };
    let sens = racine.sens();
    plan.comptes()
        .filter(|c| {
            tronc.est_ascendant_ou_egal(c.numero())
                && sens_compatibles(sens, c.sens())
                && plan.compte_de_mouvement_actif(c.numero()).is_ok()
        })
        .map(|c| c.numero().clone())
        .collect()
}

/// Comptes **imputables** sous `tronc` : de mouvement, actifs, de sens compatible (voir
/// [`comptes_sous_tronc`]) et **non collectifs** (un compte collectif exige un tiers : il n'est
/// jamais un compte de charge, de produit ni d'immobilisation à proposer).
#[must_use]
pub fn comptes_imputables(plan: &PlanComptes, tronc: &NumeroCompte) -> Vec<NumeroCompte> {
    comptes_sous_tronc(plan, tronc)
        .into_iter()
        .filter(|c| plan.compte(c).is_some_and(|x| !x.est_collectif()))
        .collect()
}

/// Comptes candidats de l'imputation pour des écritures types : la réunion, sans doublon et dans
/// l'ordre de première apparition, des comptes sous les troncs des lignes de charge, de produit
/// et d'immobilisation.
#[must_use]
pub fn comptes_candidats(plan: &PlanComptes, types: &[&EcritureType]) -> Vec<NumeroCompte> {
    let mut vus = BTreeSet::new();
    let mut comptes = Vec::new();
    for t in types {
        for ligne in t
            .lignes()
            .iter()
            .filter(|l| CATEGORIES_IMPUTEES.contains(&l.categorie()))
        {
            for tronc in ligne.troncs() {
                for c in comptes_imputables(plan, tronc) {
                    if vus.insert(c.clone()) {
                        comptes.push(c);
                    }
                }
            }
        }
    }
    comptes
}

/// Vrai si l'écriture type admet ce compte pour une ligne d'imputation : sous un tronc d'une de
/// ses lignes de charge, de produit ou d'immobilisation, avec un sens normal compatible.
#[must_use]
pub fn type_admet(plan: &PlanComptes, t: &EcritureType, compte: &NumeroCompte) -> bool {
    t.lignes()
        .iter()
        .filter(|l| CATEGORIES_IMPUTEES.contains(&l.categorie()))
        .flat_map(syscohada::LigneType::troncs)
        .any(|tronc| comptes_imputables(plan, tronc).contains(compte))
}

/// Première écriture type (ordre des données) qui admet **tous** les comptes : l'écriture d'une
/// pièce n'a qu'un compte de TVA par taux, donc un seul type.
#[must_use]
pub fn type_pour<'a>(
    plan: &PlanComptes,
    types: &[&'a EcritureType],
    comptes: &[NumeroCompte],
) -> Option<&'a EcritureType> {
    types
        .iter()
        .find(|t| comptes.iter().all(|c| type_admet(plan, t, c)))
        .copied()
}

/// Premier compte de mouvement actif (sens compatible avec son tronc) sous l'un des `troncs`,
/// dans l'ordre des troncs, qui satisfait `convient`.
#[must_use]
pub fn premier_compte_sous(
    plan: &PlanComptes,
    troncs: &[NumeroCompte],
    convient: impl Fn(&NumeroCompte) -> bool,
) -> Option<NumeroCompte> {
    troncs
        .iter()
        .flat_map(|t| comptes_sous_tronc(plan, t))
        .find(|c| convient(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imputation::essais::{donnees, plan};

    fn candidats_de(document: &str) -> Vec<NumeroCompte> {
        let d = donnees();
        let types = types_du_document(&d.ecritures, document);
        comptes_candidats(&plan(), &types)
    }

    fn sens(plan: &PlanComptes, c: &NumeroCompte) -> SensNormal {
        plan.compte(c).unwrap().sens()
    }

    #[test]
    fn un_compte_a_sens_inverse_sous_un_tronc_n_est_jamais_offert_par_ce_tronc() {
        // Les troncs de la charge d'un achat de marchandises couvrent un compte de sens inverse
        // (rabais obtenus) : le filtre par sens normal d'après le plan l'écarte, sans règle de
        // terminaison.
        let plan = plan();
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let t = types
            .iter()
            .find(|t| t.code() == "achat_marchandises")
            .unwrap();
        let tronc = &t
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Charge)
            .unwrap()
            .troncs()[0];
        let sous_tronc: Vec<_> = plan
            .comptes()
            .filter(|c| tronc.est_ascendant_ou_egal(c.numero()))
            .collect();
        let inverses: Vec<_> = sous_tronc
            .iter()
            .filter(|c| c.sens() != sens(&plan, tronc))
            .map(|c| c.numero().clone())
            .collect();
        assert!(
            !inverses.is_empty(),
            "le plan officiel porte un compte inverse sous le tronc"
        );
        let offerts = comptes_sous_tronc(&plan, tronc);
        assert_ne!(offerts.len(), 0);
        for i in &inverses {
            assert!(!offerts.contains(i), "{i} ne doit pas être offert");
        }
        assert!(
            offerts
                .iter()
                .all(|c| sens_compatibles(sens(&plan, tronc), sens(&plan, c)))
        );
    }

    #[test]
    fn une_facture_ne_propose_aucun_compte_a_sens_inverse_de_sa_famille() {
        let plan = plan();
        for document in ["facture_achat", "facture_vente"] {
            let comptes = candidats_de(document);
            assert!(!comptes.is_empty(), "{document}");
            let attendu = if document == "facture_achat" {
                SensNormal::Debiteur
            } else {
                SensNormal::Crediteur
            };
            for c in &comptes {
                assert!(
                    sens_compatibles(attendu, sens(&plan, c)),
                    "{document} : {c} de sens {:?}",
                    sens(&plan, c)
                );
            }
        }
    }

    #[test]
    fn un_avoir_n_offre_un_compte_a_sens_inverse_que_par_le_type_non_ventile() {
        let plan = plan();
        let d = donnees();
        let types = types_du_document(&d.ecritures, "avoir_achat");
        let ventile: Vec<&EcritureType> = types
            .iter()
            .copied()
            .filter(|t| !t.code().ends_with("non_ventile"))
            .collect();
        let non_ventile: Vec<&EcritureType> = types
            .iter()
            .copied()
            .filter(|t| t.code().ends_with("non_ventile"))
            .collect();
        assert_eq!(non_ventile.len(), 1);
        let par_ventile = comptes_candidats(&plan, &ventile);
        let par_non_ventile = comptes_candidats(&plan, &non_ventile);
        // Les types ventilés ne donnent que des comptes de sens débiteur (contre-passation du
        // compte de la facture), le type non ventilé que des comptes créditeurs.
        assert!(
            par_ventile
                .iter()
                .all(|c| sens_compatibles(SensNormal::Debiteur, sens(&plan, c)))
        );
        assert_ne!(par_non_ventile.len(), 0);
        assert!(
            par_non_ventile
                .iter()
                .all(|c| sens_compatibles(SensNormal::Crediteur, sens(&plan, c)))
        );
        assert!(par_non_ventile.iter().all(|c| !par_ventile.contains(c)));
        // Réunion : l'avoir offre les deux familles, dans l'ordre de préférence des données.
        let tous = comptes_candidats(&plan, &types);
        assert_eq!(tous.len(), par_ventile.len() + par_non_ventile.len());
    }

    #[test]
    fn un_compte_n_est_admis_que_par_le_type_dont_un_tronc_le_couvre() {
        let plan = plan();
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let marchandises = types
            .iter()
            .find(|t| t.code() == "achat_marchandises")
            .unwrap();
        let tronc = &marchandises
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Charge)
            .unwrap()
            .troncs()[0];
        let compte = comptes_sous_tronc(&plan, tronc)[0].clone();
        assert!(type_admet(&plan, marchandises, &compte));
        let services = types
            .iter()
            .find(|t| t.code() == "services_exterieurs")
            .unwrap();
        assert!(!type_admet(&plan, services, &compte));
        assert_eq!(
            type_pour(&plan, &types, std::slice::from_ref(&compte)).map(EcritureType::code),
            Some("achat_marchandises")
        );
        // Deux comptes de types différents : aucun type ne les admet tous les deux.
        let autre = comptes_candidats(&plan, &[services])[0].clone();
        assert!(type_pour(&plan, &types, &[compte, autre]).is_none());
    }

    #[test]
    fn un_compte_archive_ou_collectif_n_est_jamais_candidat() {
        use compta_core::CompteReference;
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let candidats = comptes_candidats(&plan(), &types);
        assert_ne!(candidats.len(), 0);
        // Archivé : retiré des candidats, et de ce que le type admet.
        let archive = candidats[0].clone();
        let mut p = plan();
        p.desactiver(&archive).unwrap();
        assert!(!comptes_candidats(&p, &types).contains(&archive));
        assert!(!types.iter().any(|t| type_admet(&p, t, &archive)));
        // Collectif : un compte marqué collectif au référentiel n'est jamais offert (il exigerait
        // un tiers sur une ligne de charge ou de produit).
        let collectif = candidats[1].clone();
        let references: Vec<CompteReference> = syscohada::Referentiel::officiel()
            .unwrap()
            .comptes()
            .map(|c| {
                CompteReference::nouveau(
                    c.numero().clone(),
                    c.intitule().clone(),
                    c.sens(),
                    c.est_collectif() || c.numero() == &collectif,
                )
                .unwrap()
            })
            .collect();
        let p = PlanComptes::depuis_referentiel(references).unwrap();
        assert!(p.compte(&collectif).unwrap().est_collectif());
        assert!(!comptes_candidats(&p, &types).contains(&collectif));
        assert!(!types.iter().any(|t| type_admet(&p, t, &collectif)));
    }
}
