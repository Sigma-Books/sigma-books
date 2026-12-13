//! Contrôles déterministes d'une pièce lue (spec §8.4 ; L4, ADR 0039 point 5).
//!
//! Ce module reçoit des **valeurs déjà extraites** (décimales exactes) et des **paramètres**
//! (tolérance, taux admis, exercices ouverts, date du jour, règle d'identifiant fiscal) : il ne
//! lit ni horloge ni base ni configuration (règle absolue 3) et ne connaît aucune valeur de pays
//! (règle absolue 9) : les taux admis, la règle d'identifiant fiscal et les exercices viennent
//! du paquet de pays et du dossier.
//!
//! Gravité de chaque contrôle (spec §8.4, fixe) : arithmétique, devise et solde de relevé sont
//! **bloquants** (ils empêchent la *proposition*, jamais la validation d'une écriture saisie à la
//! main) ; taux, date et identifiant fiscal sont des **alertes**. Le doublon logique est dans
//! [`crate::doublon`] (effet : fusion proposée, jamais un blocage).
//!
//! Références (ouvertes le 2026-12-13) :
//! - solde de relevé, **égalité exacte** sans tolérance : Tryton
//!   `modules/account_statement/statement.py:405-420` (`validate_balance`, `amount != end_balance`) ;
//! - tolérance d'arithmétique : spec §8.4 et L4 C9 (paramètre du dossier) ; aucun des deux moteurs
//!   ne compare les totaux d'un document lu à la somme de ses lignes avec une tolérance : choix
//!   Sigma (borné par la spec).

use rust_decimal::Decimal;
use time::Date;

use crate::etiquette::TauxTva;
use crate::montant::{Cours, Devise, DeviseTenue};

/// Tolérance d'arithmétique (spec §8.4, L4 C9) : décimal positif ou nul, en unités de la devise
/// du document. Paramètre du dossier ; ce type ne porte aucune valeur par défaut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tolerance(Decimal);

/// Tolérance négative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("la tolérance ne peut pas être négative : {0}")]
pub struct ErreurTolerance(pub Decimal);

impl Tolerance {
    /// Aucune tolérance : égalité exacte.
    pub const NULLE: Self = Self(Decimal::ZERO);

    /// Construit une tolérance.
    ///
    /// # Errors
    /// [`ErreurTolerance`] si la valeur est négative.
    pub fn nouvelle(valeur: Decimal) -> Result<Self, ErreurTolerance> {
        if valeur.is_sign_negative() && !valeur.is_zero() {
            return Err(ErreurTolerance(valeur));
        }
        Ok(Self(valeur))
    }

    /// La valeur.
    #[must_use]
    pub fn valeur(self) -> Decimal {
        self.0
    }

    /// Vrai si `a` et `b` diffèrent d'au plus la tolérance. Un dépassement de capacité est un
    /// échec (prudence).
    fn admet(self, a: Decimal, b: Decimal) -> bool {
        a.checked_sub(b).is_some_and(|ecart| ecart.abs() <= self.0)
    }
}

/// Nom stable d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CodeControle {
    /// ∑ lignes = HT ; HT + TVA = TTC.
    Arithmetique,
    /// Taux de TVA ∈ taux admis du pays.
    TauxTva,
    /// Date dans un exercice ouvert, pas dans le futur.
    Date,
    /// Format de l'identifiant fiscal (quand le paquet du pays en porte une règle sourcée).
    IdentifiantFiscal,
    /// Devise ≠ devise de tenue : cours requis.
    Devise,
    /// Solde initial + mouvements = solde final.
    Releve,
    /// TTC recalculé par le moteur = TTC lu (choix Sigma, voir [`controler_ttc_recalcule`]).
    TtcRecalcule,
}

impl CodeControle {
    /// Code stable (affiché à l'utilisateur, stocké).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Arithmetique => "arithmetique",
            Self::TauxTva => "taux_tva",
            Self::Date => "date",
            Self::IdentifiantFiscal => "identifiant_fiscal",
            Self::Devise => "devise",
            Self::Releve => "releve",
            Self::TtcRecalcule => "ttc_recalcule",
        }
    }

    /// Gravité fixée par la spec §8.4.
    #[must_use]
    pub const fn gravite(self) -> Gravite {
        match self {
            Self::Arithmetique | Self::Devise | Self::Releve => Gravite::Bloquant,
            Self::TauxTva | Self::Date | Self::IdentifiantFiscal | Self::TtcRecalcule => {
                Gravite::Alerte
            }
        }
    }
}

/// Nature de la pièce lue : décide des contrôles **requis** pour qu'un score de confiance soit
/// calculable (spec §8.7 : « contrôles bloquants tous passés », sinon « faible »). Un contrôle
/// requis qui n'a pas été exécuté ne vaut pas « passé » : le score échoue fermé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NaturePieceLue {
    /// Facture ou reçu : arithmétique, devise et TTC recalculé.
    Facture,
    /// Relevé : devise et solde.
    Releve,
}

impl NaturePieceLue {
    /// Contrôles qui doivent avoir été exécutés pour cette nature de pièce : les contrôles
    /// bloquants de la spec §8.4 qui s'y appliquent et, pour une facture, le TTC recalculé
    /// (**choix Sigma** : sans lui, un TTC divergent pourrait rester « élevé » si l'appelant
    /// oubliait la comparaison).
    #[must_use]
    pub const fn controles_requis(self) -> &'static [CodeControle] {
        match self {
            Self::Facture => &[
                CodeControle::Arithmetique,
                CodeControle::Devise,
                CodeControle::TtcRecalcule,
            ],
            Self::Releve => &[CodeControle::Devise, CodeControle::Releve],
        }
    }
}

/// Effet d'un échec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gravite {
    /// Empêche la proposition d'écriture (la pièce passe en traitement manuel).
    Bloquant,
    /// Signale ; la proposition reste possible (le niveau de confiance ne peut pas être « élevé »).
    Alerte,
}

/// Issue d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Issue {
    /// Le contrôle passe.
    Reussi,
    /// Le contrôle échoue.
    Echec,
    /// Le contrôle ne s'applique pas (par exemple identifiant fiscal sans règle sourcée).
    NonApplicable,
}

/// Résultat d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultatControle {
    /// Contrôle.
    pub controle: CodeControle,
    /// Issue.
    pub issue: Issue,
}

impl ResultatControle {
    const fn nouveau(controle: CodeControle, passe: bool) -> Self {
        Self {
            controle,
            issue: if passe { Issue::Reussi } else { Issue::Echec },
        }
    }

    /// Gravité du contrôle.
    #[must_use]
    pub const fn gravite(&self) -> Gravite {
        self.controle.gravite()
    }

    /// Échec d'un contrôle bloquant.
    #[must_use]
    pub fn est_bloquant_en_echec(&self) -> bool {
        self.issue == Issue::Echec && self.gravite() == Gravite::Bloquant
    }

    /// Échec d'un contrôle d'alerte.
    #[must_use]
    pub fn est_alerte_en_echec(&self) -> bool {
        self.issue == Issue::Echec && self.gravite() == Gravite::Alerte
    }
}

/// Ensemble des résultats d'une pièce.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RapportControles(Vec<ResultatControle>);

impl RapportControles {
    /// Rapport vide (aucun contrôle exécuté).
    #[must_use]
    pub fn vide() -> Self {
        Self::default()
    }

    /// Ajoute un résultat.
    pub fn ajouter(&mut self, resultat: ResultatControle) {
        self.0.push(resultat);
    }

    /// Résultats, dans l'ordre d'exécution.
    #[must_use]
    pub fn resultats(&self) -> &[ResultatControle] {
        &self.0
    }

    /// Un contrôle bloquant est en échec : la proposition est **impossible**.
    #[must_use]
    pub fn a_un_bloquant_en_echec(&self) -> bool {
        self.0.iter().any(ResultatControle::est_bloquant_en_echec)
    }

    /// Un contrôle d'alerte est en échec.
    #[must_use]
    pub fn a_une_alerte(&self) -> bool {
        self.0.iter().any(ResultatControle::est_alerte_en_echec)
    }

    /// Le contrôle a été exécuté (un résultat, réussi ou en échec, existe ; « non applicable »
    /// ne compte pas).
    #[must_use]
    pub fn a_ete_execute(&self, controle: CodeControle) -> bool {
        self.0
            .iter()
            .any(|r| r.controle == controle && r.issue != Issue::NonApplicable)
    }

    /// La proposition d'écriture est permise (aucun bloquant en échec).
    #[must_use]
    pub fn permet_la_proposition(&self) -> bool {
        !self.a_un_bloquant_en_echec()
    }
}

/// Règle de format d'un identifiant fiscal, fournie par le paquet du pays **si** celui-ci en
/// porte une règle sourcée (ADR 0027). `compta-core` n'en connaît aucune.
pub trait RegleIdentifiantFiscal {
    /// Vrai si l'identifiant est au format attendu.
    fn est_valide(&self, identifiant: &str) -> bool;
}

/// Montants lus sur une facture, décimaux exacts (jamais de flottant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MontantsLus {
    /// Total hors taxes de chaque ligne.
    pub lignes_ht: Vec<Decimal>,
    /// Total hors taxes déclaré.
    pub total_ht: Decimal,
    /// TVA déclarée par taux : `(taux en pourcent, montant)`.
    pub tva: Vec<(Decimal, Decimal)>,
    /// Total toutes taxes comprises déclaré.
    pub total_ttc: Decimal,
}

/// Paramètres des contrôles : tous viennent du dossier, du paquet du pays ou de l'appelant.
#[derive(Clone, Copy)]
pub struct ParametresControles<'a> {
    /// Tolérance d'arithmétique (paramètre du dossier).
    pub tolerance: Tolerance,
    /// Taux de TVA admis par le paquet du pays.
    pub taux_admis: &'a [TauxTva],
    /// Devise de tenue du dossier.
    pub tenue: DeviseTenue,
    /// Exercices ouverts, bornes incluses `(début, fin)`.
    pub exercices_ouverts: &'a [(Date, Date)],
    /// Date du jour, passée en paramètre (jamais lue).
    pub aujourdhui: Date,
    /// Règle d'identifiant fiscal du pays, s'il y en a une sourcée.
    pub regle_identifiant: Option<&'a dyn RegleIdentifiantFiscal>,
}

/// Ce que la pièce lue apporte aux contrôles.
#[derive(Debug, Clone, Copy)]
pub struct PieceLue<'a> {
    /// Montants lus.
    pub montants: &'a MontantsLus,
    /// Date du document, si elle a été lue.
    pub date: Option<Date>,
    /// Devise du document.
    pub devise: Devise,
    /// Cours disponible pour la date du document, si le dossier en possède un.
    pub cours: Option<Cours>,
    /// Identifiant fiscal de l'émetteur, s'il a été lu.
    pub identifiant_fiscal: Option<&'a str>,
}

/// Arithmétique : ∑ lignes = HT et HT + ∑ TVA = TTC, à la tolérance près (spec §8.4).
///
/// La tolérance ne porte que sur la cohérence interne du document lu ; le montant de l'écriture
/// est toujours recalculé (L4 C9).
#[must_use]
pub fn controler_arithmetique(montants: &MontantsLus, tolerance: Tolerance) -> ResultatControle {
    let somme = |valeurs: &[Decimal]| {
        valeurs
            .iter()
            .try_fold(Decimal::ZERO, |s, v| s.checked_add(*v))
    };
    let somme_lignes = somme(&montants.lignes_ht);
    let montants_tva: Vec<Decimal> = montants.tva.iter().map(|(_, m)| *m).collect();
    let somme_tva = somme(&montants_tva);
    let passe = match (somme_lignes, somme_tva) {
        (Some(lignes), Some(tva)) => {
            tolerance.admet(lignes, montants.total_ht)
                && montants
                    .total_ht
                    .checked_add(tva)
                    .is_some_and(|ttc| tolerance.admet(ttc, montants.total_ttc))
        }
        _ => false,
    };
    ResultatControle::nouveau(CodeControle::Arithmetique, passe)
}

/// Taux de TVA : chaque taux lu appartient aux taux admis du pays (spec §8.4, alerte).
#[must_use]
pub fn controler_taux(montants: &MontantsLus, taux_admis: &[TauxTva]) -> ResultatControle {
    let passe = montants
        .tva
        .iter()
        .all(|(taux, _)| taux_admis.iter().any(|admis| admis.valeur() == *taux));
    ResultatControle::nouveau(CodeControle::TauxTva, passe)
}

/// Date : lue, dans un exercice ouvert et pas dans le futur (spec §8.4, alerte).
#[must_use]
pub fn controler_date(
    date: Option<Date>,
    exercices_ouverts: &[(Date, Date)],
    aujourdhui: Date,
) -> ResultatControle {
    let passe = date.is_some_and(|d| {
        d <= aujourdhui
            && exercices_ouverts
                .iter()
                .any(|(debut, fin)| *debut <= d && d <= *fin)
    });
    ResultatControle::nouveau(CodeControle::Date, passe)
}

/// Identifiant fiscal : sans règle sourcée du pays, le contrôle ne s'applique pas ; avec une
/// règle, l'identifiant doit être lu et conforme (spec §8.4, alerte).
#[must_use]
pub fn controler_identifiant_fiscal(
    identifiant: Option<&str>,
    regle: Option<&dyn RegleIdentifiantFiscal>,
) -> ResultatControle {
    match regle {
        None => ResultatControle {
            controle: CodeControle::IdentifiantFiscal,
            issue: Issue::NonApplicable,
        },
        Some(regle) => ResultatControle::nouveau(
            CodeControle::IdentifiantFiscal,
            identifiant.is_some_and(|i| regle.est_valide(i)),
        ),
    }
}

/// Devise : une devise autre que la devise de tenue exige un cours (spec §8.4, bloquant).
#[must_use]
pub fn controler_devise(
    devise: Devise,
    tenue: &DeviseTenue,
    cours: Option<Cours>,
) -> ResultatControle {
    ResultatControle::nouveau(
        CodeControle::Devise,
        devise == tenue.devise() || cours.is_some(),
    )
}

/// TTC **recalculé** par le moteur contre TTC **lu** sur la pièce, à la tolérance près (alerte).
///
/// **Choix Sigma** : la spec §8.4 ne prévoit pas cette comparaison ; elle s'appuie sur le
/// principe 8 de la spec §2 (« les montants sont recalculés par le moteur ») et sur L4 C9 (la
/// tolérance est un paramètre du dossier). Elle signale à l'utilisateur que l'écriture proposée
/// ne reprend pas exactement le total de la pièce (par exemple TVA lue différente de la TVA
/// recalculée) ; elle ne bloque pas : le montant de l'écriture est toujours le recalculé.
/// L'appelant ajoute le résultat au rapport après [`crate::proposition::construire`] ; il est
/// **requis** pour une facture ([`NaturePieceLue::controles_requis`]) : son absence donne « faible ».
#[must_use]
pub fn controler_ttc_recalcule(
    ttc_recalcule: Decimal,
    ttc_lu: Decimal,
    tolerance: Tolerance,
) -> ResultatControle {
    ResultatControle::nouveau(
        CodeControle::TtcRecalcule,
        tolerance.admet(ttc_recalcule, ttc_lu),
    )
}

/// Solde d'un relevé : `solde initial + ∑ mouvements = solde final`, **égalité exacte**
/// (Tryton `account_statement/statement.py:405-420`, spec §8.4, bloquant). Les mouvements sont
/// signés (crédits positifs, débits négatifs).
#[must_use]
pub fn controler_releve(
    solde_initial: Decimal,
    mouvements: &[Decimal],
    solde_final: Decimal,
) -> ResultatControle {
    let calcule = mouvements
        .iter()
        .try_fold(solde_initial, |somme, m| somme.checked_add(*m));
    ResultatControle::nouveau(CodeControle::Releve, calcule == Some(solde_final))
}

/// Exécute les cinq contrôles d'une facture (arithmétique, taux, date, identifiant fiscal,
/// devise). Le doublon logique et le solde de relevé ont leurs propres fonctions.
#[must_use]
pub fn controler_facture(
    piece: &PieceLue<'_>,
    parametres: &ParametresControles<'_>,
) -> RapportControles {
    let mut rapport = RapportControles::vide();
    rapport.ajouter(controler_arithmetique(piece.montants, parametres.tolerance));
    rapport.ajouter(controler_taux(piece.montants, parametres.taux_admis));
    rapport.ajouter(controler_date(
        piece.date,
        parametres.exercices_ouverts,
        parametres.aujourdhui,
    ));
    rapport.ajouter(controler_identifiant_fiscal(
        piece.identifiant_fiscal,
        parametres.regle_identifiant,
    ));
    rapport.ajouter(controler_devise(
        piece.devise,
        &parametres.tenue,
        piece.cours,
    ));
    rapport
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    fn dec(texte: &str) -> Decimal {
        texte.parse().unwrap()
    }

    use time::macros::date;

    fn montants() -> MontantsLus {
        MontantsLus {
            lignes_ht: vec![dec("1000"), dec("500")],
            total_ht: dec("1500"),
            tva: vec![(dec("18"), dec("270"))],
            total_ttc: dec("1770"),
        }
    }

    fn tenue() -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("ZZZ").unwrap(), 0).unwrap()
    }

    fn taux(texte: &str) -> TauxTva {
        TauxTva::parse(texte).unwrap()
    }

    struct Regle;
    impl RegleIdentifiantFiscal for Regle {
        fn est_valide(&self, identifiant: &str) -> bool {
            identifiant.len() == 5 && identifiant.bytes().all(|b| b.is_ascii_digit())
        }
    }

    #[test]
    fn arithmetique_exacte_passe() {
        let r = controler_arithmetique(&montants(), Tolerance::NULLE);
        assert_eq!(r.issue, Issue::Reussi);
        assert_eq!(r.gravite(), Gravite::Bloquant);
    }

    #[test]
    fn arithmetique_ecart_hors_tolerance_est_bloquant() {
        let mut m = montants();
        m.total_ttc = dec("1771");
        let r = controler_arithmetique(&m, Tolerance::NULLE);
        assert!(r.est_bloquant_en_echec());
        let souple = Tolerance::nouvelle(dec("1")).unwrap();
        assert_eq!(controler_arithmetique(&m, souple).issue, Issue::Reussi);
        m.total_ttc = dec("1772");
        assert!(controler_arithmetique(&m, souple).est_bloquant_en_echec());
    }

    #[test]
    fn arithmetique_somme_des_lignes_differente_du_ht() {
        let mut m = montants();
        m.lignes_ht = vec![dec("1000"), dec("400")];
        assert!(controler_arithmetique(&m, Tolerance::NULLE).est_bloquant_en_echec());
    }

    #[test]
    fn depassement_de_capacite_est_un_echec() {
        let m = MontantsLus {
            lignes_ht: vec![Decimal::MAX, Decimal::MAX],
            total_ht: Decimal::ZERO,
            tva: vec![],
            total_ttc: Decimal::ZERO,
        };
        assert!(controler_arithmetique(&m, Tolerance::NULLE).est_bloquant_en_echec());
    }

    #[test]
    fn tolerance_negative_refusee() {
        assert!(Tolerance::nouvelle(dec("-1")).is_err());
        assert!(Tolerance::nouvelle(dec("0")).is_ok());
    }

    #[test]
    fn taux_hors_pack_donne_une_alerte_et_pas_un_blocage() {
        let admis = [taux("18"), taux("10")];
        assert_eq!(controler_taux(&montants(), &admis).issue, Issue::Reussi);
        let mut m = montants();
        m.tva = vec![(dec("19"), dec("285"))];
        let r = controler_taux(&m, &admis);
        assert!(r.est_alerte_en_echec());
        assert!(!r.est_bloquant_en_echec());
        // 18.0 et 18 sont le même taux.
        m.tva = vec![(dec("18.0"), dec("270"))];
        assert_eq!(controler_taux(&m, &admis).issue, Issue::Reussi);
    }

    #[test]
    fn date_dans_exercice_ouvert_et_pas_dans_le_futur() {
        let ex = [(date!(2026 - 01 - 01), date!(2026 - 12 - 31))];
        let jour = date!(2026 - 06 - 15);
        assert_eq!(
            controler_date(Some(date!(2026 - 06 - 01)), &ex, jour).issue,
            Issue::Reussi
        );
        assert!(controler_date(Some(date!(2026 - 07 - 01)), &ex, jour).est_alerte_en_echec());
        assert!(controler_date(Some(date!(2025 - 12 - 31)), &ex, jour).est_alerte_en_echec());
        assert!(controler_date(None, &ex, jour).est_alerte_en_echec());
        assert!(controler_date(Some(date!(2026 - 06 - 01)), &[], jour).est_alerte_en_echec());
    }

    #[test]
    fn identifiant_fiscal_sans_regle_non_applicable() {
        assert_eq!(
            controler_identifiant_fiscal(Some("xx"), None).issue,
            Issue::NonApplicable
        );
        let regle: &dyn RegleIdentifiantFiscal = &Regle;
        assert_eq!(
            controler_identifiant_fiscal(Some("12345"), Some(regle)).issue,
            Issue::Reussi
        );
        assert!(controler_identifiant_fiscal(Some("1234"), Some(regle)).est_alerte_en_echec());
        assert!(controler_identifiant_fiscal(None, Some(regle)).est_alerte_en_echec());
    }

    #[test]
    fn devise_etrangere_exige_un_cours() {
        let usd = Devise::parse("YYY").unwrap();
        let r = controler_devise(usd, &tenue(), None);
        assert!(r.est_bloquant_en_echec());
        let cours = Cours::nouveau(dec("600")).unwrap();
        assert_eq!(
            controler_devise(usd, &tenue(), Some(cours)).issue,
            Issue::Reussi
        );
        assert_eq!(
            controler_devise(tenue().devise(), &tenue(), None).issue,
            Issue::Reussi
        );
    }

    #[test]
    fn releve_egalite_exacte() {
        let m = [dec("100.50"), dec("-40.25")];
        assert_eq!(
            controler_releve(dec("1000"), &m, dec("1060.25")).issue,
            Issue::Reussi
        );
        assert!(controler_releve(dec("1000"), &m, dec("1060.26")).est_bloquant_en_echec());
    }

    #[test]
    fn rapport_complet() {
        let ex = [(date!(2026 - 01 - 01), date!(2026 - 12 - 31))];
        let admis = [taux("18")];
        let m = montants();
        let params = ParametresControles {
            tolerance: Tolerance::NULLE,
            taux_admis: &admis,
            tenue: tenue(),
            exercices_ouverts: &ex,
            aujourdhui: date!(2026 - 06 - 15),
            regle_identifiant: None,
        };
        let piece = PieceLue {
            montants: &m,
            date: Some(date!(2026 - 06 - 01)),
            devise: tenue().devise(),
            cours: None,
            identifiant_fiscal: None,
        };
        let rapport = controler_facture(&piece, &params);
        assert_eq!(rapport.resultats().len(), 5);
        assert!(rapport.permet_la_proposition());
        assert!(!rapport.a_une_alerte());

        let mauvais = PieceLue {
            date: Some(date!(2027 - 01 - 01)),
            ..piece
        };
        let rapport = controler_facture(&mauvais, &params);
        assert!(rapport.a_une_alerte());
        assert!(rapport.permet_la_proposition());
    }

    #[test]
    fn ttc_recalcule_contre_ttc_lu() {
        let r = controler_ttc_recalcule(dec("1770"), dec("1770"), Tolerance::NULLE);
        assert_eq!(r.issue, Issue::Reussi);
        let r = controler_ttc_recalcule(dec("1770"), dec("1771"), Tolerance::NULLE);
        assert!(r.est_alerte_en_echec());
        assert!(!r.est_bloquant_en_echec());
        let souple = Tolerance::nouvelle(dec("1")).unwrap();
        assert_eq!(
            controler_ttc_recalcule(dec("1770"), dec("1771"), souple).issue,
            Issue::Reussi
        );
    }

    #[test]
    fn controles_requis_et_executes() {
        assert_eq!(
            NaturePieceLue::Facture.controles_requis(),
            &[
                CodeControle::Arithmetique,
                CodeControle::Devise,
                CodeControle::TtcRecalcule
            ]
        );
        assert!(
            NaturePieceLue::Releve
                .controles_requis()
                .contains(&CodeControle::Releve)
        );
        let mut r = RapportControles::vide();
        assert!(!r.a_ete_execute(CodeControle::Devise));
        r.ajouter(ResultatControle {
            controle: CodeControle::IdentifiantFiscal,
            issue: Issue::NonApplicable,
        });
        assert!(!r.a_ete_execute(CodeControle::IdentifiantFiscal));
        r.ajouter(controler_releve(dec("0"), &[], dec("1")));
        assert!(r.a_ete_execute(CodeControle::Releve));
    }

    #[test]
    fn codes_stables() {
        assert_eq!(CodeControle::TauxTva.code(), "taux_tva");
        assert_eq!(CodeControle::IdentifiantFiscal.code(), "identifiant_fiscal");
    }

    proptest! {
        /// Des totaux construits par le calcul passent toujours à tolérance nulle ; un écart
        /// strictement supérieur à la tolérance échoue toujours.
        #[test]
        fn arithmetique_coherente(
            lignes in proptest::collection::vec(1i64..1_000_000, 1..8),
            pct in 1i64..40,
            ecart in 1i64..1000,
        ) {
            let lignes_ht: Vec<Decimal> = lignes.iter().map(|v| Decimal::from(*v)).collect();
            let ht: Decimal = lignes_ht.iter().sum();
            let tva = ht * Decimal::from(pct) / Decimal::ONE_HUNDRED;
            let m = MontantsLus {
                lignes_ht,
                total_ht: ht,
                tva: vec![(Decimal::from(pct), tva)],
                total_ttc: ht + tva,
            };
            prop_assert_eq!(controler_arithmetique(&m, Tolerance::NULLE).issue, Issue::Reussi);
            let faux = MontantsLus { total_ttc: m.total_ttc + Decimal::from(ecart), ..m };
            let tol = Tolerance::nouvelle(Decimal::from(ecart - 1)).unwrap();
            prop_assert_eq!(controler_arithmetique(&faux, tol).issue, Issue::Echec);
            let tol = Tolerance::nouvelle(Decimal::from(ecart)).unwrap();
            prop_assert_eq!(controler_arithmetique(&faux, tol).issue, Issue::Reussi);
        }
    }
}
