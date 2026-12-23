//! Dossier d'évaluation : pays (devise, taux), plan des comptes, journaux, écritures types.
//!
//! **Aucune valeur de pays n'est écrite ici** (règle absolue 9, ADR 0043 point 1) : un pays réel
//! (le Sénégal pour le cas de référence) prend sa devise dans `syscohada/data/pays.toml` et ses
//! taux dans son paquet fiscal ; le pays **factice `ZZ`** (inexistant) a des valeurs inventées,
//! alignées sur la fixture `crates/fiscal/tests/fixtures/zz/2026.1/version.toml` (taux normal
//! 16, réduit 5, marquée « FACTICE ») et sur la devise `ZZD` à deux décimales des tests de `api`.

use api::imputation::Donnees;
use compta_core::{
    CodeJournal, Devise, DeviseTenue, Journal, Journaux, PlanComptes, TauxTva, TexteCourt,
    TypeJournal,
};
use fiscal::Registre;
use rust_decimal::Decimal;
use syscohada::Referentiel;
use time::Date;

use crate::erreur::ErreurEvals;

/// Devise du pays factice (celle des tests de `api`, deux décimales).
pub const ZZ_DEVISE: &str = "ZZD";
/// Taux du pays factice : normal et réduit, de `crates/fiscal/tests/fixtures/zz/2026.1/version.toml`
/// (`tests/pays_zz.rs` vérifie l'alignement).
pub const ZZ_TAUX: [&str; 2] = ["16", "5"];

/// Pays d'un dossier d'évaluation.
pub struct ParametresPays {
    code: String,
    tenue: DeviseTenue,
    taux: SourceTaux,
}

enum SourceTaux {
    /// Paquet fiscal officiel du pays.
    Paquet(Registre),
    /// Taux inventés (pays factice).
    Fixes(Vec<TauxTva>),
}

impl ParametresPays {
    /// Pays **réel** : devise du paquet de pays (`pays.toml`), taux du paquet fiscal.
    ///
    /// # Errors
    /// [`ErreurEvals::Reference`] si le pays ou sa devise sont inconnus des données embarquées.
    pub fn depuis_paquet(code: &str) -> Result<Self, ErreurEvals> {
        let pack = syscohada::PackPays::officiel().map_err(ErreurEvals::reference)?;
        let pays = pack
            .pays_par_code(code)
            .ok_or_else(|| ErreurEvals::Reference(format!("pays {code} absent du paquet")))?;
        let tenue = pack
            .devise(pays.devise())
            .and_then(syscohada::InfoDevise::tenue)
            .ok_or_else(|| ErreurEvals::Reference(format!("devise du pays {code}")))?;
        Ok(Self {
            code: code.to_owned(),
            tenue,
            taux: SourceTaux::Paquet(Registre::officiel().map_err(ErreurEvals::reference)?),
        })
    }

    /// Pays **factice `ZZ`** : [`ZZ_DEVISE`] à deux décimales, taux [`ZZ_TAUX`] (inventés).
    ///
    /// # Errors
    /// [`ErreurEvals::Reference`] si une valeur inventée est refusée (ne se produit pas).
    pub fn zz() -> Result<Self, ErreurEvals> {
        let devise = Devise::parse(ZZ_DEVISE).map_err(ErreurEvals::reference)?;
        let taux = ZZ_TAUX
            .iter()
            .map(|t| TauxTva::parse(t).map_err(ErreurEvals::reference))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            code: "ZZ".to_owned(),
            tenue: DeviseTenue::nouvelle(devise, 2).map_err(ErreurEvals::reference)?,
            taux: SourceTaux::Fixes(taux),
        })
    }

    /// Code du pays.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Devise de tenue du dossier.
    #[must_use]
    pub const fn tenue(&self) -> DeviseTenue {
        self.tenue
    }

    /// Taux de TVA admis ce jour-là ; `None` : aucune version applicable (le contrôle de taux
    /// n'est alors pas exécuté, comme dans le pipeline).
    #[must_use]
    pub fn taux_a(&self, jour: Date) -> Option<Vec<TauxTva>> {
        match &self.taux {
            SourceTaux::Fixes(t) => Some(t.clone()),
            SourceTaux::Paquet(registre) => {
                let dossier = api::parametres_fiscaux::ParametresDuDossier::nouveau(
                    registre,
                    &self.code,
                    &[],
                );
                dossier
                    .applicable(jour)
                    .map(|v| v.taux().iter().map(|t| t.valeur).collect())
            }
        }
    }

    /// Taux non nuls de ce jour-là, en pourcent.
    #[must_use]
    pub fn taux_non_nuls(&self, jour: Date) -> Vec<Decimal> {
        self.taux_a(jour)
            .unwrap_or_default()
            .iter()
            .map(|t| t.valeur())
            .filter(|t| !t.is_zero())
            .collect()
    }
}

/// Tout ce que le jeu et le harnais lisent d'un dossier.
pub struct Dossier {
    /// Pays.
    pub pays: ParametresPays,
    /// Plan des comptes (liste officielle embarquée).
    pub plan: PlanComptes,
    /// Un journal d'achats et un de ventes (codes propres au dossier de test).
    pub journaux: Journaux,
    /// Écritures types et comptes de TVA.
    pub donnees: Donnees,
}

impl Dossier {
    /// Monte le dossier d'un pays.
    ///
    /// # Errors
    /// [`ErreurEvals::Reference`] si une donnée embarquée est invalide.
    pub fn nouveau(pays: ParametresPays) -> Result<Self, ErreurEvals> {
        let comptes = Referentiel::officiel()
            .map_err(ErreurEvals::reference)?
            .comptes_reference()
            .map_err(ErreurEvals::reference)?;
        let plan = PlanComptes::depuis_referentiel(comptes).map_err(ErreurEvals::reference)?;
        let mut journaux = Journaux::new();
        for (code, genre) in [("AC", TypeJournal::Achats), ("VT", TypeJournal::Ventes)] {
            let journal = Journal::nouveau(
                CodeJournal::parse(code).map_err(ErreurEvals::reference)?,
                TexteCourt::parse(code).map_err(ErreurEvals::reference)?,
                genre,
                None,
                &plan,
            )
            .map_err(ErreurEvals::reference)?;
            journaux.ajouter(journal).map_err(ErreurEvals::reference)?;
        }
        Ok(Self {
            pays,
            plan,
            journaux,
            donnees: Donnees::officielles().map_err(ErreurEvals::reference)?,
        })
    }
}
