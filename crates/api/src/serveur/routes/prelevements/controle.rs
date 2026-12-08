//! Contrôle du calcul d'un prélèvement sur une opération (ADR 0034 point 10 ; L3-24) : **pur**,
//! sans base ni horloge. Le montant lu sur le relevé n'est **jamais recalculé** : le calcul sert
//! de contrôle, un écart est signalé, jamais bloquant.
//!
//! Toutes les valeurs fiscales (taux, plafond par transaction, assiette légale, exonérations,
//! seuils, devise) viennent de la **version des paramètres fiscaux** de la date de l'opération
//! ([`fiscal::ParametresFiscaux`], ADR 0030) : aucune n'est écrite ici (règle absolue 9).
//!
//! Mécanisme générique de taxe des moteurs : taux en pourcentage appliqué à une base (Odoo
//! `account/models/account_tax.py:83-84`, type `percent` ; Tryton `account/tax.py:977-984`,
//! `_process_tax`, type `percentage`), taxe valide entre deux dates (Tryton `:1003-1006`,
//! `start_date`, `end_date`). Ni l'un ni l'autre n'a de **plafond par transaction** ni de
//! prélèvement à la source : le plafond (CGI art. 399 al. 2) est appliqué **avant l'arrondi** par
//! [`fiscal::Prelevement::montant_avant_arrondi`].
//!
//! **Arrondi** : à l'échelle de la devise de tenue, au plus près, la moitié s'éloignant de zéro
//! (`compta_core::DeviseTenue::arrondir`) : **choix Sigma** (convention de `docs/lots/L1.md`).
//! Le défaut d'Odoo n'est **pas vérifiable** : `res.currency` arrondit par `float_round` sans
//! méthode (`odoo/odoo/addons/base/models/res_currency.py:216-223`), dont le défaut est dans
//! `odoo/tools`, absent du clone ; le test n'exerce `HALF-UP` que passé explicitement
//! (`odoo/odoo/addons/base/tests/test_float.py:16-17`, moitié éloignée de zéro `:27-28`). Tryton
//! arrondit la moitié au pair par défaut (`currency/currency.py:152`, `ROUND_HALF_EVEN`). Le texte
//! ne dit rien : question au fiscaliste (B5) ; le montant **avant arrondi** est rendu avec le montant
//! arrondi, pour que l'écart dû à la seule règle d'arrondi se voie.
//!
//! **Exonération** : déclarée par le paramétrage de la règle (code d'une exonération de la
//! version, CGI art. 397), retenue si la version la connaît et si l'assiette ne dépasse pas son
//! seuil (inclus). La **fenêtre de temps** d'un seuil (art. 397 2 : 20 000 F « en vingt-quatre
//! heures ») n'est pas contrôlée (cumul de plusieurs opérations) : elle est signalée.

use compta_core::{DeviseTenue, Montant};
use fiscal::{Assiette, ParametresFiscaux};
use rust_decimal::Decimal;
use time::Date;

/// Statut d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Statut {
    /// Aperçu : montant attendu calculé, aucun montant lu.
    Calcule,
    /// Montant lu égal au montant attendu.
    Conforme,
    /// Montant lu différent du montant attendu (signalé, jamais bloquant).
    Ecart,
    /// Exonération retenue ; aucun montant lu (ou aperçu).
    Exonere,
    /// Montant attendu non calculable (voir [`Motif`]).
    NonCalculable,
}

impl Statut {
    /// Code stable.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Calcule => "calcule",
            Self::Conforme => "conforme",
            Self::Ecart => "ecart",
            Self::Exonere => "exonere",
            Self::NonCalculable => "non_calculable",
        }
    }
}

/// Motif d'un contrôle non calculable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motif {
    /// Aucune version de paramètres fiscaux à la date de l'opération.
    SansVersion,
    /// La version de la date ne porte pas ce prélèvement (date antérieure à la loi, autre pays).
    AbsentDeLaVersion,
    /// Prélèvement hors de sa validité propre à cette date.
    HorsValidite,
    /// Devise du prélèvement différente de la devise de tenue du dossier.
    DeviseDifferente,
    /// Assiette non trouvée dans le texte (paquet `a_valider`).
    AssietteNonTrouvee,
    /// Assiette hors des bornes du calcul décimal (dépassement de capacité).
    AssietteHorsBornes,
}

impl Motif {
    /// Code stable.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::SansVersion => "sans_version",
            Self::AbsentDeLaVersion => "absent_de_la_version",
            Self::HorsValidite => "hors_validite",
            Self::DeviseDifferente => "devise_differente",
            Self::AssietteNonTrouvee => "assiette_non_trouvee",
            Self::AssietteHorsBornes => "assiette_hors_bornes",
        }
    }
}

/// Sort d'une exonération déclarée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SortExoneration {
    /// Code déclaré.
    pub(crate) code: String,
    /// Retenue.
    pub(crate) retenue: bool,
    /// Motif du refus : `inconnue` (absente de la version) ou `seuil_depasse`.
    pub(crate) motif: Option<&'static str>,
    /// Le seuil s'apprécie sur une fenêtre de temps non contrôlée (cumul).
    pub(crate) fenetre_non_controlee: bool,
}

/// Entrée d'un contrôle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entree<'a> {
    /// Version des paramètres fiscaux de la date de l'opération.
    pub(crate) version: Option<&'a ParametresFiscaux>,
    /// Date de l'opération.
    pub(crate) jour: Date,
    /// Code générique du prélèvement.
    pub(crate) code: &'a str,
    /// Assiette : valeur absolue du montant de la ligne de paiement.
    pub(crate) assiette: Decimal,
    /// Exonération déclarée par la règle.
    pub(crate) exoneration: Option<&'a str>,
    /// Montant lu (valeur absolue de la somme des lignes de ce prélèvement) ; `None` : aperçu.
    pub(crate) lu: Option<Decimal>,
    /// Devise de tenue du dossier.
    pub(crate) tenue: &'a DeviseTenue,
}

/// Résultat d'un contrôle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Controle {
    /// Code générique du prélèvement.
    pub(crate) code: String,
    /// Identifiant de la version appliquée.
    pub(crate) version: Option<String>,
    /// Statut.
    pub(crate) statut: Statut,
    /// Motif d'un contrôle non calculable.
    pub(crate) motif: Option<Motif>,
    /// Taux (pourcent), plafond par transaction, valeurs à faire valider.
    pub(crate) taux: Option<Decimal>,
    /// Plafond par transaction.
    pub(crate) plafond: Option<Decimal>,
    /// Valeurs à faire valider par le fiscaliste (`a_valider` du paquet).
    pub(crate) a_valider: bool,
    /// Assiette.
    pub(crate) assiette: Decimal,
    /// Exonération déclarée et son sort.
    pub(crate) exoneration: Option<SortExoneration>,
    /// Montant attendu avant arrondi (plafond appliqué).
    pub(crate) attendu_avant_arrondi: Option<Decimal>,
    /// Montant attendu à l'échelle de la devise de tenue.
    pub(crate) attendu: Option<Decimal>,
    /// Montant lu.
    pub(crate) lu: Option<Decimal>,
    /// Écart : lu − attendu.
    pub(crate) ecart: Option<Decimal>,
}

/// Contrôle d'un prélèvement sur une opération.
pub(crate) fn controler(e: &Entree<'_>) -> Controle {
    let mut c = Controle {
        code: e.code.to_owned(),
        version: e.version.map(|v| v.identifiant().to_owned()),
        statut: Statut::NonCalculable,
        motif: None,
        taux: None,
        plafond: None,
        a_valider: false,
        assiette: e.assiette.abs(),
        exoneration: None,
        attendu_avant_arrondi: None,
        attendu: None,
        lu: e.lu.map(|l| l.abs()),
        ecart: None,
    };
    let non_calculable = |mut c: Controle, motif| {
        c.motif = Some(motif);
        c
    };
    let Some(version) = e.version else {
        return non_calculable(c, Motif::SansVersion);
    };
    let Some(p) = version.prelevement(e.code) else {
        return non_calculable(c, Motif::AbsentDeLaVersion);
    };
    c.taux = Some(p.taux().valeur());
    c.plafond = p.plafond().map(Montant::valeur);
    c.a_valider = p.a_valider();
    if !p.valide_le(e.jour) {
        return non_calculable(c, Motif::HorsValidite);
    }
    if p.devise() != e.tenue.devise() {
        return non_calculable(c, Motif::DeviseDifferente);
    }
    if p.assiette() == Assiette::NonTrouve {
        return non_calculable(c, Motif::AssietteNonTrouvee);
    }
    let exoneration =
        e.exoneration.map(
            |code| match p.exonerations().iter().find(|x| x.code() == code) {
                None => SortExoneration {
                    code: code.to_owned(),
                    retenue: false,
                    motif: Some("inconnue"),
                    fenetre_non_controlee: false,
                },
                Some(x) => {
                    let depasse = x.seuil().is_some_and(|s| c.assiette > s.valeur());
                    SortExoneration {
                        code: code.to_owned(),
                        retenue: !depasse,
                        motif: depasse.then_some("seuil_depasse"),
                        fenetre_non_controlee: !depasse && x.fenetre_heures().is_some(),
                    }
                }
            },
        );
    let exonere = exoneration.as_ref().is_some_and(|x| x.retenue);
    c.exoneration = exoneration;
    let avant = if exonere {
        Decimal::ZERO
    } else {
        match p.montant_avant_arrondi(&Montant::nouveau(c.assiette, p.devise())) {
            Ok(m) => m.valeur(),
            // Assiette hors bornes du décimal : rien n'est calculé.
            Err(_) => return non_calculable(c, Motif::AssietteHorsBornes),
        }
    };
    let attendu = e.tenue.arrondir(avant);
    c.attendu_avant_arrondi = Some(avant.normalize());
    c.attendu = Some(attendu.normalize());
    c.statut = match c.lu {
        None if exonere => Statut::Exonere,
        None => Statut::Calcule,
        Some(lu) => {
            let ecart = lu - attendu;
            c.ecart = Some(ecart.normalize());
            match (exonere, ecart.is_zero()) {
                (true, true) => Statut::Exonere,
                (false, true) => Statut::Conforme,
                (_, false) => Statut::Ecart,
            }
        }
    };
    c
}

#[cfg(test)]
mod tests {
    //! Cas chiffrés **calculés à la main**, indépendamment du code : 0,5 % (CGI art. 220 ter 3 et
    //! art. 399 al. 1), plafond de 2 000 F par transaction (art. 399 al. 2), exonérations de
    //! l'art. 397 (seuil de 20 000 F inclus), JO n° 7853, p. PDF 15. Paquet factice (pays ZZ,
    //! valeurs inventées : 1,25 %, plafond 1 500,50 CDF) pour l'arrondi à deux décimales.
    use super::*;
    use compta_core::Devise;
    use fiscal::{Portee, Registre, Socle};
    use proptest::prelude::*;
    use std::str::FromStr;
    use time::macros::date;

    const MARCHAND: &str = "PRELEVEMENT_PAIEMENT_RECU";
    const TTA: &str = "TAXE_TRANSFERT_ARGENT";

    fn d(t: &str) -> Decimal {
        Decimal::from_str(t).unwrap()
    }

    fn xof() -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("XOF").unwrap(), 0).unwrap()
    }

    fn sn(jour: Date) -> &'static ParametresFiscaux {
        static REGISTRE: std::sync::OnceLock<Registre> = std::sync::OnceLock::new();
        REGISTRE
            .get_or_init(|| Registre::officiel().unwrap())
            .versions_du_dossier("SN", &[])
            .applicable(jour)
            .unwrap()
    }

    fn factice() -> ParametresFiscaux {
        let lire = |f: &str| {
            std::fs::read_to_string(format!(
                "{}/../fiscal/tests/fixtures/zz/2026.1/{f}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        let texte = [
            "version.toml",
            "regimes-tva.toml",
            "motifs-exoneration.toml",
            "prelevements.toml",
        ]
        .map(lire)
        .join("\n");
        ParametresFiscaux::depuis_texte(&Socle::officiel().unwrap(), Portee::Pack, &texte).unwrap()
    }

    const JOUR: Date = date!(2026 - 03 - 15);

    fn controle(code: &str, assiette: &str, exo: Option<&str>, lu: Option<&str>) -> Controle {
        controler(&Entree {
            version: Some(sn(JOUR)),
            jour: JOUR,
            code,
            assiette: d(assiette),
            exoneration: exo,
            lu: lu.map(d),
            tenue: &xof(),
        })
    }

    #[test]
    fn prelevement_de_0_5_pour_cent_sans_plafond() {
        // 10 000 × 0,5 % = 50.
        let c = controle(MARCHAND, "10000", None, Some("50"));
        assert_eq!(c.statut, Statut::Conforme);
        assert_eq!(c.version.as_deref(), Some("sn-2025.2"));
        assert_eq!(c.attendu, Some(d("50")));
        assert_eq!(c.ecart, Some(Decimal::ZERO));
        assert!(c.a_valider);
        // Aucun plafond à l'art. 220 ter : 1 000 000 × 0,5 % = 5 000.
        let c = controle(MARCHAND, "1000000", None, None);
        assert_eq!(c.statut, Statut::Calcule);
        assert_eq!(c.attendu, Some(d("5000")));
        assert_eq!(c.plafond, None);
    }

    #[test]
    fn arrondi_demi_eloigne_de_zero_a_l_echelle_de_la_tenue() {
        // 12 500 × 0,5 % = 62,5 → 63 (la moitié s'éloigne de zéro ; au pair : 62).
        let c = controle(MARCHAND, "12500", None, Some("62"));
        assert_eq!(c.attendu_avant_arrondi, Some(d("62.5")));
        assert_eq!(c.attendu, Some(d("63")));
        assert_eq!(c.statut, Statut::Ecart);
        assert_eq!(c.ecart, Some(d("-1")));
        // 12 345 × 0,5 % = 61,725 → 62.
        assert_eq!(
            controle(MARCHAND, "12345", None, None).attendu,
            Some(d("62"))
        );
        // 12 300 × 0,5 % = 61,5 → 62.
        assert_eq!(
            controle(MARCHAND, "12300", None, None).attendu,
            Some(d("62"))
        );
        // 99 × 0,5 % = 0,495 → 0.
        assert_eq!(controle(MARCHAND, "99", None, None).attendu, Some(d("0")));
    }

    #[test]
    fn taxe_sur_les_transferts_plafonnee_a_2000_avant_arrondi() {
        // 1 000 000 × 0,5 % = 5 000, plafonné à 2 000.
        let c = controle(TTA, "1000000", None, Some("2000"));
        assert_eq!(c.plafond, Some(d("2000")));
        assert_eq!(c.attendu_avant_arrondi, Some(d("2000")));
        assert_eq!(c.statut, Statut::Conforme);
        // 400 000 × 0,5 % = 2 000 : à la borne.
        assert_eq!(controle(TTA, "400000", None, None).attendu, Some(d("2000")));
        // 400 100 × 0,5 % = 2 000,5 : plafonné avant l'arrondi, donc 2 000 (et non 2 001).
        let c = controle(TTA, "400100", None, None);
        assert_eq!(c.attendu_avant_arrondi, Some(d("2000")));
        assert_eq!(c.attendu, Some(d("2000")));
        // 399 900 × 0,5 % = 1 999,5 : sous le plafond, arrondi à 2 000.
        let c = controle(TTA, "399900", None, None);
        assert_eq!(c.attendu_avant_arrondi, Some(d("1999.5")));
        assert_eq!(c.attendu, Some(d("2000")));
        // Une taxe lue au-delà du plafond est un écart.
        let c = controle(TTA, "1000000", None, Some("5000"));
        assert_eq!((c.statut, c.ecart), (Statut::Ecart, Some(d("3000"))));
    }

    #[test]
    fn exonerations_de_l_article_397() {
        let retrait = format!("{TTA}-2");
        // Retrait de 20 000 : seuil inclus, exonéré ; fenêtre de 24 h signalée.
        let c = controle(TTA, "20000", Some(&retrait), Some("0"));
        assert_eq!(c.statut, Statut::Exonere);
        assert_eq!(c.attendu, Some(Decimal::ZERO));
        let x = c.exoneration.unwrap();
        assert!(x.retenue && x.fenetre_non_controlee);
        // 20 001 : seuil dépassé, 100,005 → 100.
        let c = controle(TTA, "20001", Some(&retrait), Some("100"));
        assert_eq!(c.statut, Statut::Conforme);
        assert_eq!(c.attendu_avant_arrondi, Some(d("100.005")));
        assert_eq!(c.exoneration.unwrap().motif, Some("seuil_depasse"));
        // Virement bancaire (point 3), sans seuil : exonéré ; une taxe lue est un écart.
        let c = controle(TTA, "5000000", Some(&format!("{TTA}-3")), Some("2000"));
        assert_eq!((c.statut, c.ecart), (Statut::Ecart, Some(d("2000"))));
        assert!(!c.exoneration.unwrap().fenetre_non_controlee);
        // Exonération inconnue de la version : non retenue, calcul normal.
        let c = controle(TTA, "10000", Some(&format!("{TTA}-9")), None);
        assert_eq!(c.attendu, Some(d("50")));
        assert_eq!(c.exoneration.unwrap().motif, Some("inconnue"));
    }

    #[test]
    fn non_calculable_sans_valeur_de_repli() {
        // Avant la loi n° 2025-17 (version 2025.1, sans prélèvement) : aucun montant attendu.
        let jour = date!(2025 - 06 - 30);
        let c = controler(&Entree {
            version: Some(sn(jour)),
            jour,
            code: MARCHAND,
            assiette: d("10000"),
            exoneration: None,
            lu: Some(d("50")),
            tenue: &xof(),
        });
        assert_eq!(
            (c.statut, c.motif, c.version.as_deref(), c.attendu),
            (
                Statut::NonCalculable,
                Some(Motif::AbsentDeLaVersion),
                Some("sn-2025.1"),
                None
            )
        );
        // Aucune version.
        let c = controler(&Entree {
            version: None,
            ..Entree {
                version: None,
                jour,
                code: MARCHAND,
                assiette: d("1"),
                exoneration: None,
                lu: None,
                tenue: &xof(),
            }
        });
        assert_eq!(c.motif, Some(Motif::SansVersion));
        // Dossier tenu dans une autre devise que celle du prélèvement.
        let cdf = DeviseTenue::nouvelle(Devise::parse("CDF").unwrap(), 2).unwrap();
        let c = controler(&Entree {
            version: Some(sn(JOUR)),
            jour: JOUR,
            code: MARCHAND,
            assiette: d("10000"),
            exoneration: None,
            lu: None,
            tenue: &cdf,
        });
        assert_eq!(c.motif, Some(Motif::DeviseDifferente));
    }

    #[test]
    fn un_autre_pays_s_applique_sans_toucher_au_code() {
        // Paquet factice ZZ (valeurs inventées) : 1,25 %, plafond 1 500,50 CDF, deux décimales,
        // validité propre jusqu'au 31/12/2026.
        let zz = factice();
        let cdf = DeviseTenue::nouvelle(Devise::parse("CDF").unwrap(), 2).unwrap();
        let jour = date!(2026 - 09 - 01);
        let c = |assiette: &str, lu: Option<&str>, jour: Date| {
            controler(&Entree {
                version: Some(&zz),
                jour,
                code: TTA,
                assiette: d(assiette),
                exoneration: None,
                lu: lu.map(d),
                tenue: &cdf,
            })
        };
        // 2,00 × 1,25 % = 0,025 → 0,03 (la moitié s'éloigne de zéro).
        assert_eq!(c("2.00", None, jour).attendu, Some(d("0.03")));
        // 1 234,56 × 1,25 % = 15,432 → 15,43.
        assert_eq!(c("1234.56", Some("15.43"), jour).statut, Statut::Conforme);
        // 200 000 × 1,25 % = 2 500 → plafond 1 500,50.
        assert_eq!(c("200000", None, jour).attendu, Some(d("1500.5")));
        // Hors de la validité propre du prélèvement factice.
        assert_eq!(
            c("100", None, date!(2027 - 01 - 01)).motif,
            Some(Motif::HorsValidite)
        );
        // Assiette non trouvée dans le texte : non calculable.
        let m = controler(&Entree {
            version: Some(&zz),
            jour,
            code: MARCHAND,
            assiette: d("100"),
            exoneration: None,
            lu: None,
            tenue: &cdf,
        });
        assert_eq!(m.motif, Some(Motif::AssietteNonTrouvee));
        // Assiette dont le produit par le taux dépasse le décimal : erreur distincte.
        let hors = controler(&Entree {
            version: Some(&zz),
            jour,
            code: TTA,
            assiette: Decimal::MAX,
            exoneration: None,
            lu: None,
            tenue: &cdf,
        });
        assert_eq!(hors.motif, Some(Motif::AssietteHorsBornes));
        assert_eq!(hors.attendu, None);
    }

    proptest! {
        /// Invariants : l'attendu est positif ou nul, ne dépasse jamais le plafond, croît avec
        /// l'assiette, et l'écart est exactement lu − attendu.
        #[test]
        fn invariants_du_controle(a in 0u64..10_000_000_000, b in 0u64..10_000_000_000,
                                  lu in 0u64..100_000) {
            let (petit, grand) = (a.min(b), a.max(b));
            let tta = |x: u64, lu: Option<u64>| controler(&Entree {
                version: Some(sn(JOUR)),
                jour: JOUR,
                code: TTA,
                assiette: Decimal::from(x),
                exoneration: None,
                lu: lu.map(Decimal::from),
                tenue: &xof(),
            });
            let p = tta(petit, None).attendu.unwrap();
            let g = tta(grand, Some(lu));
            let ga = g.attendu.unwrap();
            prop_assert!(p >= Decimal::ZERO && p <= ga);
            prop_assert!(ga <= d("2000"));
            prop_assert_eq!(g.ecart, Some(Decimal::from(lu) - ga));
            prop_assert_eq!(g.statut == Statut::Conforme, Decimal::from(lu) == ga);
        }
    }
}
