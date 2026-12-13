//! Constructeur de l'écriture **proposée** à partir d'une pièce lue (spec §8.1, §8.5, §8.9 ;
//! L4, ADR 0039 point 5).
//!
//! Le constructeur ne produit qu'une [`EcritureEquilibree`] (règle absolue 4) : il n'y a aucune
//! autre voie de sortie. Ce qu'il garantit :
//! - **comptes du plan** : chaque compte (charge ou produit, TVA, tiers) est un compte de
//!   mouvement **actif du plan du dossier** (`PlanComptes::compte_de_mouvement_actif`) ; aucun
//!   compte n'est créé (spec §8.9 : « comptes hors plan rejetés ») ;
//! - **montants recalculés** : les montants lus ne servent que de bases ; la TVA et le total du
//!   tiers sont **recalculés** ici, en décimal exact (règle absolue 2). Aucun total déclaré par
//!   la pièce ou par le modèle n'entre dans l'écriture (spec §2 principe 8) ;
//! - **aucune valeur de pays** : les comptes, les taux, les étiquettes fiscales et la devise sont
//!   des **paramètres** (ils viennent du plan du dossier, de l'imputation et du paquet de pays,
//!   règle absolue 9) ; le module ne contient aucun numéro de compte.
//!
//! Arrondi (références ouvertes le 2026-12-13) : la TVA est calculée **par taux**, sur la somme
//! des bases de ce taux, puis arrondie **une fois** à l'échelle de la devise. C'est la
//! configuration par défaut des deux moteurs : Tryton `modules/account/configuration.py:175-176`
//! (`tax_rounding` = `document`) appliquée par `modules/account/tax.py:1265-1287` et `:1322-1330` ;
//! Odoo `addons/account/models/company.py:129-132` (`tax_calculation_rounding_method` =
//! `round_globally`). La base de chaque ligne est arrondie ligne par ligne (Tryton `tax.py:1253-1256`).
//! **Choix Sigma** : pas de report du reste d'arrondi entre taux (Tryton `:1276-1287` en fait un) :
//! l'écriture est équilibrée par construction, le total du tiers étant la somme des lignes.
//!
//! Devise étrangère : chaque ligne est convertie au cours donné (`Ligne::en_devise`, arrondi par
//! ligne, spec §6.6). Si les arrondis par ligne rendent l'écriture déséquilibrée en devise de
//! tenue, [`construire`] **refuse** ([`ErreurProposition::Ecriture`]) : la pièce passe en
//! traitement manuel, le moteur ne fabrique pas de ligne d'écart.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use time::Date;

use crate::compte::NumeroCompte;
use crate::ecriture::{
    EcritureBrouillon, EcritureEquilibree, ErreurEcriture, IdTiers, Justification, Ligne,
    ReferencePiece, Sens, VersionParametres,
};
use crate::etiquette::{EtiquetteFiscale, TauxTva};
use crate::journal::CodeJournal;
use crate::montant::{Cours, Devise, DeviseTenue, ErreurMontant, Montant};
use crate::plan::{ErreurPlan, PlanComptes};
use crate::texte::TexteCourt;

/// Sens économique du document : décide du côté des lignes (spec §8.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NatureDocument {
    /// Facture d'achat : charges et TVA déductible au débit, tiers au crédit.
    Achat,
    /// Facture de vente : tiers au débit, produits et TVA collectée au crédit.
    Vente,
}

impl NatureDocument {
    fn sens_des_lignes(self) -> Sens {
        match self {
            Self::Achat => Sens::Debit,
            Self::Vente => Sens::Credit,
        }
    }
}

/// Une ligne imputée : la base hors taxes lue, le compte choisi et le taux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneImputee {
    /// Compte de charge ou de produit (jamais un numéro codé en dur : il vient de l'imputation).
    pub compte: NumeroCompte,
    /// Base hors taxes lue (strictement positive).
    pub base: Decimal,
    /// Taux de TVA, `None` pour une ligne sans TVA (exonérée ou hors champ).
    pub taux: Option<TauxTva>,
    /// Étiquette fiscale de la base, si le paquet du pays en prévoit une.
    pub etiquette_base: Option<EtiquetteFiscale>,
}

/// Compte et étiquette d'une ligne de TVA pour un taux, d'après les rôles de comptes du paquet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompteTaxe {
    /// Taux auquel s'applique ce compte.
    pub taux: TauxTva,
    /// Compte de TVA (collectée ou déductible selon la nature du document).
    pub compte: NumeroCompte,
    /// Étiquette fiscale de la ligne de taxe.
    pub etiquette: Option<EtiquetteFiscale>,
}

/// Ce que reçoit le constructeur. Tout est paramètre (pas d'horloge, pas de configuration).
#[derive(Debug, Clone)]
pub struct EntreeProposition {
    /// Achat ou vente.
    pub nature: NatureDocument,
    /// Journal choisi par l'imputation.
    pub journal: CodeJournal,
    /// Date comptable.
    pub date: Date,
    /// Libellé.
    pub libelle: TexteCourt,
    /// Devise de tenue du dossier et son échelle.
    pub tenue: DeviseTenue,
    /// Devise du document et son échelle (égale à la tenue pour un document en devise de tenue).
    pub devise_document: DeviseTenue,
    /// Cours (unités de devise de tenue pour une unité de la devise du document), exigé si la
    /// devise du document diffère de la tenue.
    pub cours: Option<Cours>,
    /// Compte du tiers (collectif ou auxiliaire du plan).
    pub compte_tiers: NumeroCompte,
    /// Tiers **connu** du dossier : le constructeur n'en crée jamais.
    pub tiers: Option<IdTiers>,
    /// Lignes imputées.
    pub lignes: Vec<LigneImputee>,
    /// Comptes de TVA par taux (au moins ceux des taux présents dans les lignes).
    pub taxes: Vec<CompteTaxe>,
    /// Pièce justificative (empreinte).
    pub piece: Option<ReferencePiece>,
    /// Version des paramètres fiscaux utilisée.
    pub version_parametres: Option<VersionParametres>,
}

/// Refus du constructeur.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ErreurProposition {
    /// Aucune ligne imputée.
    #[error("aucune ligne imputée")]
    AucuneLigne,
    /// Compte absent du plan, inactif ou de regroupement.
    #[error("compte refusé : {0}")]
    Compte(#[from] ErreurPlan),
    /// Compte collectif sans tiers (spec §6.2, invariant 4 ; `livre.rs`).
    #[error("le compte collectif {0} exige un tiers connu")]
    TiersRequis(NumeroCompte),
    /// Base nulle ou négative (les avoirs ne sont pas construits par cette version).
    #[error("la base de la ligne sur {0} doit être strictement positive")]
    BaseNonPositive(NumeroCompte),
    /// Aucun compte de TVA pour ce taux.
    #[error("aucun compte de TVA pour le taux {0}")]
    CompteDeTaxeManquant(TauxTva),
    /// Deux comptes de TVA pour le même taux.
    #[error("deux comptes de TVA pour le taux {0}")]
    TauxEnDouble(TauxTva),
    /// Devise étrangère sans cours.
    #[error("cours requis pour la devise {0}")]
    CoursRequis(Devise),
    /// Calcul de montant.
    #[error("montant : {0}")]
    Montant(#[from] ErreurMontant),
    /// L'écriture n'a pas pu être construite ou équilibrée.
    #[error("écriture : {0}")]
    Ecriture(#[from] ErreurEcriture),
}

/// Totaux **recalculés** par le moteur (jamais repris du document), dans la devise du document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TotauxRecalcules {
    /// Total hors taxes (somme des bases arrondies).
    pub ht: Decimal,
    /// Total de TVA (somme des TVA par taux, arrondies).
    pub tva: Decimal,
    /// Total toutes taxes comprises.
    pub ttc: Decimal,
}

/// Écriture proposée : toujours équilibrée, par le type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionEcriture {
    ecriture: EcritureEquilibree,
    totaux: TotauxRecalcules,
}

impl PropositionEcriture {
    /// L'écriture équilibrée, à porter au brouillard (jamais validée par le code de l'IA).
    #[must_use]
    pub fn ecriture(&self) -> &EcritureEquilibree {
        &self.ecriture
    }

    /// Totaux recalculés.
    #[must_use]
    pub fn totaux(&self) -> TotauxRecalcules {
        self.totaux
    }

    /// Cède l'écriture.
    #[must_use]
    pub fn into_ecriture(self) -> EcritureEquilibree {
        self.ecriture
    }
}

/// Montants recalculés : bases arrondies, lignes de TVA non nulles et totaux.
struct Recalcul<'a> {
    bases: Vec<Decimal>,
    taxes: Vec<(&'a CompteTaxe, Decimal)>,
    totaux: TotauxRecalcules,
}

/// Recalcule les bases (arrondies ligne par ligne) et la TVA (par taux, arrondie une fois),
/// en contrôlant chaque compte contre le plan.
fn recalculer<'a>(
    plan: &PlanComptes,
    entree: &'a EntreeProposition,
    echelle: DeviseTenue,
) -> Result<Recalcul<'a>, ErreurProposition> {
    // Comptes de TVA par taux (un seul compte par taux).
    let mut taxe_par_taux: BTreeMap<TauxTva, &CompteTaxe> = BTreeMap::new();
    for taxe in &entree.taxes {
        if taxe_par_taux.insert(taxe.taux, taxe).is_some() {
            return Err(ErreurProposition::TauxEnDouble(taxe.taux));
        }
    }

    // Bases arrondies ligne par ligne, puis TVA par taux sur la somme des bases.
    let mut bases = Vec::with_capacity(entree.lignes.len());
    let mut base_par_taux: BTreeMap<TauxTva, Decimal> = BTreeMap::new();
    let mut ht = Decimal::ZERO;
    for ligne in &entree.lignes {
        plan.compte_de_mouvement_actif(&ligne.compte)?;
        let base = echelle.arrondir(ligne.base);
        if base <= Decimal::ZERO {
            return Err(ErreurProposition::BaseNonPositive(ligne.compte.clone()));
        }
        ht = ht.checked_add(base).ok_or(ErreurMontant::Depassement)?;
        if let Some(taux) = ligne.taux {
            let cumul = base_par_taux.entry(taux).or_insert(Decimal::ZERO);
            *cumul = cumul.checked_add(base).ok_or(ErreurMontant::Depassement)?;
        }
        bases.push(base);
    }
    let mut taxes = Vec::new();
    let mut total_tva = Decimal::ZERO;
    for (taux, base_cumulee) in &base_par_taux {
        let reglage_taxe = taxe_par_taux
            .get(taux)
            .ok_or(ErreurProposition::CompteDeTaxeManquant(*taux))?;
        plan.compte_de_mouvement_actif(&reglage_taxe.compte)?;
        let montant = base_cumulee
            .checked_mul(taux.valeur())
            .ok_or(ErreurMontant::Depassement)?
            / Decimal::ONE_HUNDRED;
        let montant = echelle.arrondir(montant);
        if montant > Decimal::ZERO {
            total_tva = total_tva
                .checked_add(montant)
                .ok_or(ErreurMontant::Depassement)?;
            taxes.push((*reglage_taxe, montant));
        }
    }
    let ttc = ht
        .checked_add(total_tva)
        .ok_or(ErreurMontant::Depassement)?;
    Ok(Recalcul {
        bases,
        taxes,
        totaux: TotauxRecalcules {
            ht,
            tva: total_tva,
            ttc,
        },
    })
}

/// Construit l'écriture proposée.
///
/// # Errors
/// [`ErreurProposition`] : compte hors plan, tiers manquant sur un compte collectif, base non
/// positive, taux sans compte de TVA, cours manquant, déséquilibre d'arrondi en devise étrangère.
pub fn construire(
    plan: &PlanComptes,
    entree: &EntreeProposition,
) -> Result<PropositionEcriture, ErreurProposition> {
    if entree.lignes.is_empty() {
        return Err(ErreurProposition::AucuneLigne);
    }
    let en_tenue = entree.devise_document.devise() == entree.tenue.devise();
    let echelle = if en_tenue {
        entree.tenue
    } else {
        entree.devise_document
    };
    if !en_tenue && entree.cours.is_none() {
        return Err(ErreurProposition::CoursRequis(echelle.devise()));
    }

    let Recalcul {
        bases,
        taxes,
        totaux,
    } = recalculer(plan, entree, echelle)?;
    let ttc = totaux.ttc;

    // Compte du tiers.
    let compte = plan.compte_de_mouvement_actif(&entree.compte_tiers)?;
    if compte.est_collectif() && entree.tiers.is_none() {
        return Err(ErreurProposition::TiersRequis(entree.compte_tiers.clone()));
    }

    let sens_lignes = entree.nature.sens_des_lignes();
    let ligne = |compte: &NumeroCompte, sens: Sens, valeur: Decimal| {
        let montant = Montant::nouveau(valeur, echelle.devise());
        match entree.cours {
            Some(cours) if !en_tenue => {
                Ligne::en_devise(compte.clone(), sens, montant, cours, &entree.tenue)
            }
            _ => Ligne::en_devise_tenue(compte.clone(), sens, montant, &entree.tenue),
        }
    };

    let mut brouillon =
        EcritureBrouillon::nouvelle(entree.journal.clone(), entree.date, entree.libelle.clone());
    for (imputee, base) in entree.lignes.iter().zip(&bases) {
        let mut l = ligne(&imputee.compte, sens_lignes, *base)?;
        if let Some(etiquette) = &imputee.etiquette_base {
            l = l.avec_etiquette(etiquette.clone());
        }
        brouillon.ajouter_ligne(l);
    }
    for (reglage_taxe, montant) in taxes {
        let mut l = ligne(&reglage_taxe.compte, sens_lignes, montant)?;
        if let Some(etiquette) = &reglage_taxe.etiquette {
            l = l.avec_etiquette(etiquette.clone());
        }
        brouillon.ajouter_ligne(l);
    }
    let mut ligne_tiers = ligne(&entree.compte_tiers, sens_lignes.inverse(), ttc)?;
    if let Some(tiers) = entree.tiers.clone() {
        ligne_tiers = ligne_tiers.avec_tiers(tiers);
    }
    brouillon.ajouter_ligne(ligne_tiers);
    if let Some(piece) = entree.piece.clone() {
        brouillon.justifier(Justification::pieces([piece])?);
    }
    if let Some(version) = entree.version_parametres.clone() {
        brouillon.utiliser_parametres(version);
    }
    let ecriture = brouillon
        .valider_equilibre()
        .map_err(|refus| refus.decomposer().1)?;
    Ok(PropositionEcriture { ecriture, totaux })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::etiquette::{CodeRegime, NatureEtiquette, ProfilRegime, ReferentielFiscal, SensTva};
    use crate::plan::{CompteReference, SensNormal};
    use proptest::prelude::*;
    use time::macros::date;

    fn dec(texte: &str) -> Decimal {
        texte.parse().unwrap()
    }

    fn n(texte: &str) -> NumeroCompte {
        NumeroCompte::parse(texte).unwrap()
    }

    fn taux(texte: &str) -> TauxTva {
        TauxTva::parse(texte).unwrap()
    }

    /// Plan fictif : numéros arbitraires de test (aucune donnée de pays).
    fn plan() -> PlanComptes {
        let compte = |numero: &str, collectif: bool| {
            CompteReference::nouveau(
                n(numero),
                TexteCourt::parse(&format!("Compte {numero}")).unwrap(),
                SensNormal::Variable,
                collectif,
            )
            .unwrap()
        };
        let mut racine = vec![
            compte("40", false),
            compte("401", true),
            compte("44", false),
            compte("445", false),
            compte("4452", false),
            compte("60", false),
            compte("601", false),
            compte("602", false),
            compte("604", false),
        ];
        racine.sort_by_key(|c| c.numero().as_str().len());
        PlanComptes::depuis_referentiel(racine).unwrap()
    }

    fn tenue() -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("ZZZ").unwrap(), 0).unwrap()
    }

    struct Ref;
    impl ReferentielFiscal for Ref {
        fn profil_regime(&self, code: &CodeRegime) -> Option<ProfilRegime> {
            (code.as_str() == "NORMAL")
                .then(|| ProfilRegime::nouveau(false, true, vec![taux("18"), taux("10")], vec![]))
        }
        fn motif_admis(&self, _: &CodeRegime, _: &crate::etiquette::CodeMotif) -> bool {
            false
        }
    }

    fn etiquette(nature: NatureEtiquette, t: &str) -> EtiquetteFiscale {
        EtiquetteFiscale::nouvelle(
            nature,
            SensTva::Deductible,
            CodeRegime::parse("NORMAL").unwrap(),
            Some(taux(t)),
            None,
            None,
            &Ref,
        )
        .unwrap()
    }

    fn entree(lignes: Vec<LigneImputee>) -> EntreeProposition {
        EntreeProposition {
            nature: NatureDocument::Achat,
            journal: CodeJournal::parse("AC").unwrap(),
            date: date!(2026 - 06 - 01),
            libelle: TexteCourt::parse("Facture").unwrap(),
            tenue: tenue(),
            devise_document: tenue(),
            cours: None,
            compte_tiers: n("401"),
            tiers: Some(IdTiers::parse("T1").unwrap()),
            lignes,
            taxes: vec![
                CompteTaxe {
                    taux: taux("18"),
                    compte: n("4452"),
                    etiquette: Some(etiquette(NatureEtiquette::Taxe, "18")),
                },
                CompteTaxe {
                    taux: taux("10"),
                    compte: n("4452"),
                    etiquette: None,
                },
            ],
            piece: Some(ReferencePiece::parse(&"a".repeat(64)).unwrap()),
            version_parametres: None,
        }
    }

    fn imputee(compte: &str, base: &str, t: Option<&str>) -> LigneImputee {
        LigneImputee {
            compte: n(compte),
            base: dec(base),
            taux: t.map(taux),
            etiquette_base: t.map(|t| etiquette(NatureEtiquette::Base, t)),
        }
    }

    #[test]
    fn achat_normal() {
        let p = construire(
            &plan(),
            &entree(vec![
                imputee("601", "1000", Some("18")),
                imputee("602", "500", Some("18")),
            ]),
        )
        .unwrap();
        assert_eq!(p.totaux().ht, dec("1500"));
        assert_eq!(p.totaux().tva, dec("270"));
        assert_eq!(p.totaux().ttc, dec("1770"));
        let e = p.ecriture();
        assert_eq!(e.lignes().len(), 4);
        assert_eq!(e.total(), dec("1770"));
        let tiers = e.lignes().last().unwrap();
        assert_eq!(tiers.sens(), Sens::Credit);
        assert_eq!(tiers.montant().valeur(), dec("1770"));
        assert!(tiers.tiers().is_some());
        assert!(e.justification().is_some());
    }

    #[test]
    fn vente_inverse_les_sens() {
        let mut en = entree(vec![imputee("601", "100", Some("18"))]);
        en.nature = NatureDocument::Vente;
        let p = construire(&plan(), &en).unwrap();
        let lignes = p.ecriture().lignes();
        assert_eq!(lignes[0].sens(), Sens::Credit);
        assert_eq!(lignes.last().unwrap().sens(), Sens::Debit);
    }

    #[test]
    fn tva_arrondie_une_fois_par_taux() {
        // 3 lignes de 5 à 10 % : par ligne 0,5 → 1 chacune = 3 ; par taux 15 × 10 % = 1,5 → 2.
        let p = construire(
            &plan(),
            &entree(vec![
                imputee("601", "5", Some("10")),
                imputee("602", "5", Some("10")),
                imputee("604", "5", Some("10")),
            ]),
        )
        .unwrap();
        assert_eq!(p.totaux().tva, dec("2"));
    }

    #[test]
    fn ligne_sans_taux_pas_de_ligne_de_tva() {
        let p = construire(&plan(), &entree(vec![imputee("601", "100", None)])).unwrap();
        assert_eq!(p.ecriture().lignes().len(), 2);
        assert_eq!(p.totaux().tva, Decimal::ZERO);
    }

    #[test]
    fn compte_hors_plan_refuse() {
        let r = construire(&plan(), &entree(vec![imputee("609", "100", None)]));
        assert!(matches!(
            r,
            Err(ErreurProposition::Compte(ErreurPlan::Inconnu(_)))
        ));
        // Compte de regroupement : refusé aussi.
        let r = construire(&plan(), &entree(vec![imputee("60", "100", None)]));
        assert!(matches!(
            r,
            Err(ErreurProposition::Compte(ErreurPlan::Regroupement(_)))
        ));
    }

    #[test]
    fn compte_de_tva_hors_plan_refuse() {
        let mut en = entree(vec![imputee("601", "100", Some("18"))]);
        en.taxes[0].compte = n("4459");
        assert!(matches!(
            construire(&plan(), &en),
            Err(ErreurProposition::Compte(_))
        ));
    }

    #[test]
    fn taux_sans_compte_de_tva() {
        let mut en = entree(vec![imputee("601", "100", Some("18"))]);
        en.taxes.clear();
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::CompteDeTaxeManquant(taux("18")))
        );
    }

    #[test]
    fn taux_en_double_refuse() {
        let mut en = entree(vec![imputee("601", "100", None)]);
        en.taxes.push(en.taxes[0].clone());
        assert!(matches!(
            construire(&plan(), &en),
            Err(ErreurProposition::TauxEnDouble(_))
        ));
    }

    #[test]
    fn compte_collectif_sans_tiers_refuse() {
        let mut en = entree(vec![imputee("601", "100", None)]);
        en.tiers = None;
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::TiersRequis(n("401")))
        );
    }

    #[test]
    fn base_non_positive_et_aucune_ligne() {
        assert!(matches!(
            construire(&plan(), &entree(vec![imputee("601", "0", None)])),
            Err(ErreurProposition::BaseNonPositive(_))
        ));
        assert!(matches!(
            construire(&plan(), &entree(vec![imputee("601", "-5", None)])),
            Err(ErreurProposition::BaseNonPositive(_))
        ));
        assert_eq!(
            construire(&plan(), &entree(vec![])),
            Err(ErreurProposition::AucuneLigne)
        );
    }

    #[test]
    fn devise_etrangere_exige_un_cours_et_convertit() {
        let usd = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
        let mut en = entree(vec![imputee("601", "100", None)]);
        en.devise_document = usd;
        assert!(matches!(
            construire(&plan(), &en),
            Err(ErreurProposition::CoursRequis(_))
        ));
        en.cours = Some(Cours::nouveau(dec("600")).unwrap());
        let p = construire(&plan(), &en).unwrap();
        let tiers = p.ecriture().lignes().last().unwrap();
        assert_eq!(tiers.montant().valeur(), dec("60000"));
        assert!(tiers.devise().is_some());
    }

    #[test]
    fn desequilibre_d_arrondi_en_devise_refuse() {
        // Cours 0,5 vers une tenue sans décimale : chaque ligne de 3 vaut 1,5 soit 2, les deux
        // lignes font 4 ; le tiers (6 × 0,5 = 3) fait 3 : écriture déséquilibrée, refusée.
        let usd = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
        let mut en = entree(vec![imputee("601", "3", None), imputee("602", "3", None)]);
        en.devise_document = usd;
        en.cours = Some(Cours::nouveau(dec("0.5")).unwrap());
        let r = construire(&plan(), &en);
        assert!(
            matches!(
                r,
                Err(ErreurProposition::Ecriture(
                    ErreurEcriture::DesequilibreTenue { .. }
                ))
            ),
            "{r:?}"
        );
    }

    #[test]
    fn totaux_declares_sans_effet() {
        // Le constructeur n'a aucun paramètre « total déclaré » : la TVA est recalculée.
        let p = construire(&plan(), &entree(vec![imputee("601", "1000", Some("18"))])).unwrap();
        assert_eq!(p.totaux().tva, dec("180"));
    }

    proptest! {
        /// Toute proposition construite est une écriture équilibrée dont tous les comptes sont
        /// des comptes de mouvement actifs du plan ; ses totaux sont ceux recalculés.
        #[test]
        fn proposition_equilibree_sur_comptes_du_plan(
            bases in proptest::collection::vec((0usize..3, 1i64..10_000_000, 0usize..3), 1..8),
            nature_achat in any::<bool>(),
        ) {
            let comptes = ["601", "602", "604"];
            let taux_possibles = [Some("18"), Some("10"), None];
            let lignes: Vec<LigneImputee> = bases
                .iter()
                .map(|(c, b, t)| imputee(comptes[*c], &b.to_string(), taux_possibles[*t]))
                .collect();
            let mut en = entree(lignes);
            en.nature = if nature_achat { NatureDocument::Achat } else { NatureDocument::Vente };
            let plan = plan();
            let p = construire(&plan, &en).unwrap();
            let e = p.ecriture();
            let (debit, credit): (Decimal, Decimal) = e
                .lignes()
                .iter()
                .fold((Decimal::ZERO, Decimal::ZERO), |(d, c), l| (d + l.debit(), c + l.credit()));
            prop_assert_eq!(debit, credit);
            prop_assert_eq!(debit, p.totaux().ttc);
            prop_assert_eq!(p.totaux().ttc, p.totaux().ht + p.totaux().tva);
            for l in e.lignes() {
                prop_assert!(plan.compte_de_mouvement_actif(l.compte()).is_ok());
            }
        }

        /// Un compte hors plan n'est jamais accepté, où qu'il soit dans les lignes.
        #[test]
        fn compte_hors_plan_toujours_refuse(position in 0usize..4, base in 1i64..1000) {
            let mut lignes = vec![
                imputee("601", &base.to_string(), None),
                imputee("602", &base.to_string(), None),
                imputee("604", &base.to_string(), None),
                imputee("601", &base.to_string(), None),
            ];
            lignes[position] = imputee("699", &base.to_string(), None);
            prop_assert!(construire(&plan(), &entree(lignes)).is_err());
        }
    }
}
