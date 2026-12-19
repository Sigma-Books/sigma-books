//! Relevé PDF ou image : de la sortie validée du modèle aux lignes « en attente de revue »
//! (L4, PR 12a ; spec §8.3, §8.4, §9 ; ADR 0034 points 5 et 7, ADR 0038, ADR 0039).
//!
//! Fonctions **pures** (aucune base, aucun appel au modèle) : elles traduisent l'extraction
//! **revalidée** d'un relevé en [`NouveauReleveExtrait`]. Ce que le code décide, jamais le modèle :
//! - le **signe** du montant : `crédit` = entrée d'argent, `débit` = sortie, comme `ligne_releve`
//!   (ADR 0034 point 5) ; le modèle ne fournit qu'un montant positif et un sens ;
//! - le **contrôle du solde** (solde initial + mouvements = solde final), recalculé en `Decimal`
//!   par `compta_core::controles_piece::controler_releve` ; il n'est jamais repris d'une valeur
//!   déclarée. Il est **bloquant** (spec §8.4 ; `docs/lots/L4.md:57`, `:229` : Odoo ne fait que
//!   signaler, Tryton ne bloque que si `journal.validation == 'balance'`,
//!   `account_statement/statement.py:64`, `:209`, `:462` ; les moteurs divergent, la spec tranche) :
//!   un échec range la pièce en `manuelle` (`controle_bloquant`) **avant** d'arriver ici, et aucun
//!   relevé n'est proposé à la revue ; `releve:echec` reste consigné dans `extraction.controles`.
//!   Il est `non_applicable` quand un solde ou un montant manque (ADR 0034 point 7 : aucun contrôle
//!   sans soldes connus) ;
//! - un champ absent ou illisible n'est **pas inventé** : la ligne garde le champ vide et porte
//!   l'alerte (`date_manquante`, `montant_manquant`) ; la revue (PR 12a-2) le complète et aucune
//!   ligne incomplète ne s'importe.
//!
//! Rien n'est écrit dans le journal : le résultat va dans `releve_extrait*` (donnée dérivée) et
//! l'import dans le compte de trésorerie est un acte humain par la voie de L3 (règle absolue 6).

use compta_core::controles_piece::{Issue, controler_releve};
use ia::schema::{Mouvement, Releve, Sens};
use ia::valeurs::{AvecDecimal, DateIso};
use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::base::releve_extrait::{NouveauReleveExtrait, NouvelleLigneReleve};

/// Pourquoi un relevé lu ne peut pas être proposé à la revue (code de repli manuel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusReleve {
    /// Aucun mouvement lu : rien à relire ni à importer (`donnees_incompletes`).
    SansMouvement,
    /// Le type du document n'est pas un relevé (`schema`) : ne devrait pas arriver.
    TypeInattendu,
    /// Le solde ne concorde pas (`controle_bloquant`) : l'appelant l'a déjà rangé en traitement
    /// manuel ; garde de défense en profondeur.
    SoldeIncoherent,
}

impl RefusReleve {
    /// Code stable du repli manuel (liste fermée de `traitement.rs`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::SansMouvement => "donnees_incompletes",
            Self::TypeInattendu => "schema",
            Self::SoldeIncoherent => "controle_bloquant",
        }
    }
}

fn ligne(m: &Mouvement) -> NouvelleLigneReleve {
    let date = m.date.valeur().map(DateIso::date);
    let montant = match (m.montant.valeur(), m.sens) {
        (Some(v), Some(Sens::Credit)) => Some(v.decimal()),
        (Some(v), Some(Sens::Debit)) => Some(-v.decimal()),
        _ => None,
    };
    let mut alertes = Vec::new();
    if date.is_none() {
        alertes.push("date_manquante");
    }
    if montant.is_none() {
        alertes.push("montant_manquant");
    }
    NouvelleLigneReleve {
        date,
        date_valeur: m.date_valeur.valeur().map(DateIso::date),
        libelle: m.libelle.as_ref().map(|t| t.as_str().to_owned()),
        montant,
        solde: m.solde.valeur().map(AvecDecimal::decimal),
        alertes,
    }
}

/// Contrôle du solde d'un relevé, **recalculé par le code** (jamais repris d'une valeur déclarée) :
/// solde initial + somme des mouvements signés = solde final, en `Decimal`, par
/// `compta_core::controles_piece::controler_releve`. Rend le code (`reussi`, `echec`,
/// `non_applicable`) et l'écart (solde final lu moins solde initial lu moins mouvements lus) en cas
/// d'échec. `non_applicable` si un solde ou un montant manque (ADR 0034 point 7). Un dépassement
/// de capacité est un **échec** sans écart (aucun écart faux n'est inscrit). Sert la lecture
/// (étape `proposition`) comme la revue (corrections, PR 12a-2).
#[must_use]
pub fn controler_solde(
    initial: Option<Decimal>,
    final_: Option<Decimal>,
    montants: &[Option<Decimal>],
) -> (&'static str, Option<Decimal>) {
    let (Some(initial), Some(final_)) = (initial, final_) else {
        return ("non_applicable", None);
    };
    let Some(mouvements) = montants.iter().copied().collect::<Option<Vec<Decimal>>>() else {
        return ("non_applicable", None);
    };
    match controler_releve(initial, &mouvements, final_).issue {
        Issue::Reussi => ("reussi", None),
        Issue::NonApplicable => ("non_applicable", None),
        Issue::Echec => {
            let attendu = mouvements
                .iter()
                .try_fold(initial, |somme, m| somme.checked_add(*m));
            match attendu.and_then(|a| final_.checked_sub(a)) {
                Some(ecart) if !ecart.is_zero() => ("echec", Some(ecart)),
                _ => ("echec", None),
            }
        }
    }
}

/// Relevé à proposer à la revue, tiré de l'extraction **revalidée**.
///
/// # Errors
/// [`RefusReleve`] : pas de mouvement, type inattendu ou solde qui ne concorde pas.
pub fn construire(
    r: &Releve,
    piece: Uuid,
    tentative: i32,
    instant: OffsetDateTime,
) -> Result<NouveauReleveExtrait, RefusReleve> {
    let type_document = match r.type_document {
        ia::TypeDocument::ReleveBancaire => "releve_bancaire",
        ia::TypeDocument::ReleveMobileMoney => "releve_mobile_money",
        _ => return Err(RefusReleve::TypeInattendu),
    };
    if r.mouvements.is_empty() {
        return Err(RefusReleve::SansMouvement);
    }
    let lignes: Vec<NouvelleLigneReleve> = r.mouvements.iter().map(ligne).collect();
    let initial = r.solde_initial.valeur().map(AvecDecimal::decimal);
    let final_ = r.solde_final.valeur().map(AvecDecimal::decimal);
    let montants: Vec<Option<Decimal>> = lignes.iter().map(|l| l.montant).collect();
    let (controle_solde, _) = controler_solde(initial, final_, &montants);
    if controle_solde == "echec" {
        return Err(RefusReleve::SoldeIncoherent);
    }
    Ok(NouveauReleveExtrait {
        piece,
        tentative,
        type_document,
        etablissement: r.etablissement.as_ref().map(|t| t.as_str().to_owned()),
        numero_compte: r.numero_compte.as_ref().map(|t| t.as_str().to_owned()),
        periode_debut: r.periode_debut.valeur().map(DateIso::date),
        periode_fin: r.periode_fin.valeur().map(DateIso::date),
        solde_initial: initial,
        solde_final: final_,
        devise: r.devise.valeur().map(|d| d.as_str().to_owned()),
        controle_solde,
        lignes,
        instant,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn releve(corps: &str) -> Releve {
        serde_json::from_str(&format!(
            r#"{{"version":1,"type_document":"releve_bancaire",{corps}}}"#
        ))
        .unwrap()
    }

    fn dec(t: &str) -> Decimal {
        Decimal::from_str(t).unwrap()
    }

    fn instant() -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH
    }

    #[test]
    fn le_credit_entre_et_le_debit_sort_et_le_modele_ne_signe_rien() {
        let r = releve(
            r#""solde_initial":"1000","solde_final":"1070.50","devise":"XOF","mouvements":[
            {"date":"2026-12-01","libelle":"A","montant":"100","sens":"credit"},
            {"date":"2026-12-02","libelle":"B","montant":"29.50","sens":"debit","solde":"1070.50"}]"#,
        );
        let x = construire(&r, Uuid::nil(), 1, instant()).unwrap();
        assert_eq!(x.controle_solde, "reussi");
        assert_eq!(x.lignes[0].montant, Some(dec("100")));
        assert_eq!(x.lignes[1].montant, Some(dec("-29.50")));
        assert_eq!(x.lignes[1].solde, Some(dec("1070.50")));
        assert!(x.lignes.iter().all(|l| l.alertes.is_empty()));
        assert_eq!(x.devise.as_deref(), Some("XOF"));
    }

    #[test]
    fn un_champ_absent_ou_illisible_n_est_jamais_invente() {
        // Date absente, montant illisible (non décimal), sens absent.
        let r = releve(
            r#""mouvements":[
            {"libelle":"A","montant":"10","sens":"credit"},
            {"date":"2026-12-02","montant":"dix","sens":"debit"},
            {"date":"2026-12-03","montant":"5"}]"#,
        );
        let x = construire(&r, Uuid::nil(), 1, instant()).unwrap();
        assert_eq!(x.controle_solde, "non_applicable");
        assert_eq!(x.lignes[0].alertes, vec!["date_manquante"]);
        assert_eq!(x.lignes[0].montant, Some(dec("10")));
        assert_eq!(x.lignes[1].alertes, vec!["montant_manquant"]);
        assert_eq!(x.lignes[2].alertes, vec!["montant_manquant"]);
        assert!(x.lignes[1..].iter().all(|l| l.montant.is_none()));
    }

    #[test]
    fn un_solde_incoherent_est_bloquant_et_son_ecart_est_exact() {
        // 1000 + 100 - 29.50 = 1070.50 attendu ; le relevé annonce 1070.25 : écart -0.25.
        let r = releve(
            r#""solde_initial":"1000","solde_final":"1070.25","mouvements":[
            {"date":"2026-12-01","montant":"100","sens":"credit"},
            {"date":"2026-12-02","montant":"29.50","sens":"debit"}]"#,
        );
        // Bloquant (spec §8.4) : aucun relevé n'est proposé à la revue.
        let e = construire(&r, Uuid::nil(), 1, instant()).unwrap_err();
        assert_eq!(e, RefusReleve::SoldeIncoherent);
        assert_eq!(e.code(), "controle_bloquant");
        let (c, ecart) = controler_solde(
            Some(dec("1000")),
            Some(dec("1070.25")),
            &[Some(dec("100")), Some(dec("-29.50"))],
        );
        assert_eq!((c, ecart), ("echec", Some(dec("-0.25"))));
        // Corrigé à 1070.50 : le contrôle réussit, sans écart.
        let (c, e) = controler_solde(
            Some(dec("1000")),
            Some(dec("1070.50")),
            &[Some(dec("100")), Some(dec("-29.50"))],
        );
        assert_eq!((c, e), ("reussi", None));
        // Un montant ou un solde manquant : non applicable.
        assert_eq!(
            controler_solde(Some(dec("1")), None, &[Some(dec("1"))]),
            ("non_applicable", None)
        );
        assert_eq!(
            controler_solde(Some(dec("1")), Some(dec("2")), &[None]),
            ("non_applicable", None)
        );
        // Dépassement de capacité : un échec sans écart (aucun écart faux), jamais de panique.
        assert_eq!(
            controler_solde(Some(Decimal::MAX), Some(dec("1")), &[Some(Decimal::MAX)]),
            ("echec", None)
        );
    }

    #[test]
    fn un_releve_vide_est_refuse() {
        let vide = releve(r#""mouvements":[]"#);
        let e = construire(&vide, Uuid::nil(), 1, instant()).unwrap_err();
        assert_eq!(e, RefusReleve::SansMouvement);
        assert_eq!(e.code(), "donnees_incompletes");
    }

    #[test]
    fn chaque_repli_est_un_code_de_la_liste_fermee() {
        for r in [RefusReleve::SansMouvement, RefusReleve::TypeInattendu] {
            assert!(crate::base::traitement::CODES_MANUELS_PIPELINE.contains(&r.code()));
        }
    }

    #[test]
    fn un_type_qui_n_est_pas_un_releve_est_refuse() {
        let mut r = releve(r#""mouvements":[{"date":"2026-12-01","montant":"1","sens":"credit"}]"#);
        r.type_document = ia::TypeDocument::Recu;
        assert_eq!(
            construire(&r, Uuid::nil(), 1, instant()),
            Err(RefusReleve::TypeInattendu)
        );
    }
}
