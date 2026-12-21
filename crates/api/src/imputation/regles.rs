//! Règles d'imputation apprises : imputation observée, correction, regroupement des corrections
//! identiques (L4, PR 11a ; ADR 0041 points 1 et 2 ; spec §8.8). Module **pur** : ni base, ni
//! horloge, ni réseau.
//!
//! # Définitions (plan C5 ; ADR 0041 point 2)
//! - **Imputation** d'une écriture : son journal, ses comptes d'imputation (lignes sans tiers qui ne
//!   sont pas des lignes de TVA désignées par le paquet) et ses comptes de TVA. Une seule fonction
//!   ([`imputation_de_lignes`]) la calcule pour l'écriture **proposée** (instantané de
//!   `proposition_ia`) comme pour l'écriture **validée** : les deux côtés de la comparaison ne
//!   peuvent pas diverger.
//! - Une proposition est **corrigée** si l'écriture validée diffère d'elle sur le journal, les
//!   comptes d'imputation ou les comptes de TVA ([`champs_corriges`]).
//! - Deux corrections sont **identiques** si elles ont le même tiers et les mêmes journal, comptes
//!   et TVA finaux ([`CleCorrection`]) ; une règle est proposée quand **au moins `n`** corrections
//!   identiques n'ont pas encore fondé de règle (`n` : paramètre du dossier, défaut du paquet).
//!
//! Aucun numéro de compte n'est écrit ici (règle absolue 9) : les rôles de TVA viennent des
//! données du paquet ([`syscohada::ComptesTva`]).
//!
//! # Moteurs de référence
//! Aucun moteur (Tryton, Odoo, OCA) n'apprend de corrections : la définition ci-dessus est un
//! **choix Sigma** (spec §8.8, plan C5). Ils s'accordent seulement sur le fait qu'une règle est une
//! donnée ordonnée dont la première qui correspond l'emporte (Tryton
//! `account_statement_rule/account.py:46-57` ; Odoo `account_reconcile_model.py:98`).

use std::collections::{BTreeMap, BTreeSet};

use compta_core::NumeroCompte;
use syscohada::ComptesTva;
use uuid::Uuid;

/// Imputation d'une écriture : codes et numéros de comptes, triés et sans doublon.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImputationObservee {
    /// Code du journal.
    pub journal: String,
    /// Numéros des comptes d'imputation, triés.
    pub comptes: Vec<String>,
    /// Numéros des comptes de TVA, triés.
    pub tva: Vec<String>,
}

/// Imputation d'après les lignes d'une écriture : `(numéro de compte, la ligne porte un tiers)`.
/// Une ligne dont le numéro n'est pas un numéro de compte valide est ignorée (elle ne peut pas
/// venir d'une écriture enregistrée).
#[must_use]
pub fn imputation_de_lignes<'a>(
    comptes_tva: &ComptesTva,
    journal: &str,
    lignes: impl IntoIterator<Item = (&'a str, bool)>,
) -> ImputationObservee {
    let mut comptes = BTreeSet::new();
    let mut tva = BTreeSet::new();
    for (numero, a_tiers) in lignes {
        let Ok(compte) = NumeroCompte::parse(numero) else {
            continue;
        };
        if comptes_tva.role(&compte).is_some() {
            tva.insert(compte.as_str().to_owned());
        } else if !a_tiers {
            comptes.insert(compte.as_str().to_owned());
        }
    }
    ImputationObservee {
        journal: journal.to_owned(),
        comptes: comptes.into_iter().collect(),
        tva: tva.into_iter().collect(),
    }
}

/// Champs sur lesquels l'écriture validée diffère de la proposition (`compte`, `journal`, `tva`,
/// dans cet ordre) ; vide si la proposition a été validée telle quelle.
#[must_use]
pub fn champs_corriges(
    propose: &ImputationObservee,
    valide: &ImputationObservee,
) -> Vec<&'static str> {
    let mut champs = Vec::new();
    if propose.comptes != valide.comptes {
        champs.push("compte");
    }
    if propose.journal != valide.journal {
        champs.push("journal");
    }
    if propose.tva != valide.tva {
        champs.push("tva");
    }
    champs
}

/// Clé d'identité de deux corrections (plan C5) : tiers, journal, comptes et TVA **finaux**.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CleCorrection {
    /// Tiers de la pièce.
    pub tiers: Uuid,
    /// Imputation finale.
    pub finale: ImputationObservee,
}

/// Une correction enregistrée, telle que le regroupement la lit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionLue {
    /// Identifiant.
    pub id: Uuid,
    /// Clé d'identité.
    pub cle: CleCorrection,
    /// Valideur de l'écriture (auteur de la correction).
    pub auteur: Uuid,
}

/// Règle à proposer : une clé et ses corrections d'origine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegleAProposer {
    /// Clé commune des corrections.
    pub cle: CleCorrection,
    /// Corrections d'origine, dans l'ordre de la lecture.
    pub corrections: Vec<Uuid>,
}

/// Regroupe les corrections **pas encore rattachées à une règle** par clé et rend, dans l'ordre
/// des clés, celles qui atteignent `seuil` corrections identiques. Un `seuil` de 0 est traité
/// comme 1 (une règle n'est jamais proposée sans correction).
#[must_use]
pub fn regles_a_proposer(libres: &[CorrectionLue], seuil: u32) -> Vec<RegleAProposer> {
    let seuil = usize::try_from(seuil.max(1)).unwrap_or(usize::MAX);
    let mut groupes: BTreeMap<&CleCorrection, Vec<Uuid>> = BTreeMap::new();
    for c in libres {
        groupes.entry(&c.cle).or_default().push(c.id);
    }
    groupes
        .into_iter()
        .filter(|(_, ids)| ids.len() >= seuil)
        .map(|(cle, corrections)| RegleAProposer {
            cle: cle.clone(),
            corrections,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tva() -> ComptesTva {
        syscohada::Referentiel::officiel()
            .unwrap()
            .comptes_de_tva()
            .unwrap()
    }

    /// Numéros pris dans le plan du paquet (aucun n'est écrit en dur) : trois comptes sans rôle de
    /// TVA, puis un compte de TVA.
    fn numeros() -> ([String; 3], String) {
        let tva = tva();
        let tous: Vec<NumeroCompte> = syscohada::Referentiel::officiel()
            .unwrap()
            .comptes()
            .map(|c| c.numero().clone())
            .collect();
        let mut neutres = tous
            .iter()
            .filter(|n| tva.role(n).is_none())
            .map(|n| n.as_str().to_owned());
        let trois = [
            neutres.next().unwrap(),
            neutres.next().unwrap(),
            neutres.next().unwrap(),
        ];
        let un_tva = tous
            .iter()
            .find(|n| tva.role(n).is_some())
            .expect("le paquet désigne au moins un compte de TVA")
            .as_str()
            .to_owned();
        (trois, un_tva)
    }

    fn imp(journal: &str, comptes: &[&str], tva: &[&str]) -> ImputationObservee {
        ImputationObservee {
            journal: journal.into(),
            comptes: comptes.iter().map(|s| (*s).into()).collect(),
            tva: tva.iter().map(|s| (*s).into()).collect(),
        }
    }

    #[test]
    fn les_lignes_de_tiers_et_de_tva_ne_sont_pas_des_comptes_d_imputation() {
        let ([charge, _, tiers], taxe) = numeros();
        let lignes = [
            (charge.as_str(), false),
            (tiers.as_str(), true),
            (taxe.as_str(), false),
        ];
        let i = imputation_de_lignes(&tva(), "AC", lignes);
        assert_eq!(i.comptes, vec![charge]);
        assert_eq!(i.tva, vec![taxe]);
        assert_eq!(i.journal, "AC");
    }

    #[test]
    fn l_ordre_et_les_doublons_ne_changent_pas_l_imputation() {
        let ([a, b, _], _) = numeros();
        let x = imputation_de_lignes(
            &tva(),
            "AC",
            [
                (a.as_str(), false),
                (b.as_str(), false),
                (a.as_str(), false),
            ],
        );
        let y = imputation_de_lignes(&tva(), "AC", [(b.as_str(), false), (a.as_str(), false)]);
        assert_eq!(x, y);
    }

    #[test]
    fn un_numero_invalide_est_ignore() {
        let i = imputation_de_lignes(&tva(), "AC", [("pas un compte", false)]);
        assert!(i.comptes.is_empty() && i.tva.is_empty());
    }

    #[test]
    fn une_proposition_validee_telle_quelle_n_est_pas_corrigee() {
        let ([a, _, _], t) = numeros();
        let i = imp("AC", &[&a], &[&t]);
        assert_eq!(champs_corriges(&i, &i.clone()).len(), 0);
    }

    #[test]
    fn les_champs_corriges_sont_exactement_ceux_qui_different() {
        let ([a, b, _], t) = numeros();
        let p = imp("AC", &[&a], &[&t]);
        assert_eq!(champs_corriges(&p, &imp("AC", &[&b], &[&t])), ["compte"]);
        assert_eq!(champs_corriges(&p, &imp("OD", &[&a], &[&t])), ["journal"]);
        assert_eq!(champs_corriges(&p, &imp("AC", &[&a], &[])), ["tva"]);
        assert_eq!(
            champs_corriges(&p, &imp("OD", &[&b], &[])),
            ["compte", "journal", "tva"]
        );
    }

    fn lue(tiers: u128, finale: &ImputationObservee, id: u128) -> CorrectionLue {
        CorrectionLue {
            id: Uuid::from_u128(id),
            cle: CleCorrection {
                tiers: Uuid::from_u128(tiers),
                finale: finale.clone(),
            },
            auteur: Uuid::from_u128(900),
        }
    }

    #[test]
    fn la_regle_n_est_proposee_qu_au_seuil_et_par_cle_identique() {
        let ([a, b, _], _) = numeros();
        let (ia, ib) = (imp("AC", &[&a], &[]), imp("AC", &[&b], &[]));
        let libres = [
            lue(1, &ia, 10),
            lue(1, &ia, 11),
            lue(1, &ib, 12),
            lue(2, &ia, 13),
        ];
        assert_eq!(regles_a_proposer(&libres, 3).len(), 0);
        let deux = regles_a_proposer(&libres, 2);
        assert_eq!(deux.len(), 1);
        assert_eq!(deux[0].cle.tiers, Uuid::from_u128(1));
        assert_eq!(
            deux[0].corrections,
            [Uuid::from_u128(10), Uuid::from_u128(11)]
        );
    }

    #[test]
    fn un_seuil_nul_ne_propose_jamais_sans_correction() {
        let ([a, _, _], _) = numeros();
        assert_eq!(regles_a_proposer(&[], 0).len(), 0);
        assert_eq!(
            regles_a_proposer(&[lue(1, &imp("AC", &[&a], &[]), 1)], 0).len(),
            1
        );
    }
}
