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
//! ligne, spec §6.6). Les arrondis par ligne peuvent laisser un écart en devise de tenue ; le
//! constructeur le porte alors sur **une ligne d'écart de change explicite**, comme les deux
//! moteurs : Tryton `modules/account_invoice/invoice.py:1289-1317` (`_get_exchange_move_line`),
//! appelée en `:1355-1357` quand la devise de la facture diffère de celle de la société et qu'il
//! reste un écart ; Odoo `addons/account/models/account_move.py:3226-3262` (« Automatic
//! Balancing Line » sur `_get_automatic_balancing_account`, `:3218`, `:3261`). Garanties :
//! - le **compte d'écart est un paramètre** ([`EntreeProposition::compte_ecart_change`]) : aucune
//!   donnée de `crates/syscohada` ne désigne de compte d'écart d'arrondi ou de change (les rôles
//!   de `roles-comptes.toml` n'en contiennent pas), donc **aucun numéro n'est codé ici** (règle
//!   absolue 9) ; il doit être un compte de mouvement actif du plan. Sans lui, un écart non nul
//!   refuse la proposition ([`ErreurProposition::CompteEcartManquant`], comme `AccountMissing`
//!   de Tryton) ;
//! - le compte d'écart est refusé s'il est **collectif** (la ligne d'écart n'a pas de tiers) ou
//!   s'il **se confond** avec le compte du tiers ou un compte de TVA de la proposition (**choix
//!   Sigma**, aucun des deux moteurs ne le contrôle : un écart noyé dans ces comptes fausserait
//!   le solde du tiers ou la déclaration de TVA) ;
//! - **écart borné par construction** : les montants en devise étrangère s'équilibrent exactement
//!   (le tiers est la somme des lignes) ; chaque contre-valeur n'est arrondie qu'à ± la moitié de
//!   l'unité de la devise de tenue ; l'écart est donc au plus `n × unité / 2` pour `n` lignes
//!   (contrôlé ici, [`ErreurProposition::EcartHorsBorne`] sinon) ;
//! - **aucun centime perdu ni créé** : la ligne d'écart reprend exactement la différence des
//!   lignes arrondies, l'écriture reste une [`EcritureEquilibree`] exacte, et l'écart est rendu
//!   par [`PropositionEcriture::ecart_de_change`] pour que l'appelant le signale : le score de
//!   confiance ne peut alors pas être « élevé » (`EntreesConfiance::ecart_de_change`) ;
//! - un document en devise de tenue n'a jamais d'écart (calcul exact).
//!
//! **Choix Sigma** : un seul compte d'écart pour les deux sens (Odoo) plutôt que deux comptes
//! (Tryton `currency_exchange_debit_account` / `_credit_account`), et seulement en devise
//! étrangère (Odoo équilibre aussi en devise de société quand des taxes sont en jeu ; ici le
//! calcul exact l'exclut).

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

/// Sens économique du document : achat ou vente (spec §8.6). Associé à la [`NaturePiece`], il
/// décide du côté des lignes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NatureDocument {
    /// Achat : pour une facture, charges et TVA récupérable au débit, tiers au crédit.
    Achat,
    /// Vente : pour une facture, tiers au débit, produits et TVA facturée au crédit.
    Vente,
}

/// Nature de la pièce : facture ou avoir (note de crédit), L4-40.
///
/// Un avoir (retour, rabais, remise, ristourne) est la **contre-passation** de la facture : mêmes
/// comptes, **sens inversé**, TVA inversée sur le même compte, **montants positifs**. Ce n'est
/// pas une facture à montants négatifs. Références (ouvertes le 2026-12-14) : Odoo
/// `addons/account/models/account_move.py:59-67` (`TYPE_REVERSE_MAP`, type distinct) et `:1162-1167`
/// (`direction_sign`), `:6647-6657` (`in_refund` est « inbound », `out_refund` « outbound ») ;
/// OCA `edi/account_invoice_import/wizard/account_invoice_import.py:69-80` et `:666-684` (un total
/// négatif est converti en `in_refund` à montants positifs) ; Tryton
/// `modules/account_invoice/invoice.py:3192-3210` et `:3494-3503` (`_credit` : quantités et bases
/// opposées, même compte) et `:1265-1275`, `:3171-3180` (un montant négatif inverse débit et
/// crédit sur le même compte) : forme différente, **même effet**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NaturePiece {
    /// Facture (défaut).
    #[default]
    Facture,
    /// Avoir : mêmes comptes que la facture, sens inversé.
    Avoir,
}

impl NaturePiece {
    /// Sens des lignes de charge, de produit et de TVA, selon le sens économique : débit pour une
    /// facture d'achat, crédit pour une facture de vente ; l'inverse pour un avoir.
    fn sens_des_lignes(self, document: NatureDocument) -> Sens {
        let facture = match document {
            NatureDocument::Achat => Sens::Debit,
            NatureDocument::Vente => Sens::Credit,
        };
        match self {
            Self::Facture => facture,
            Self::Avoir => facture.inverse(),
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
    /// Facture ou avoir : un avoir porte des montants positifs et inverse le sens des lignes.
    pub nature_piece: NaturePiece,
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
    /// Compte recevant l'écart d'arrondi de change (devise étrangère seulement), d'après les
    /// données du dossier ou du paquet de pays. Aucun défaut.
    pub compte_ecart_change: Option<NumeroCompte>,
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
    /// Base nulle ou négative (un avoir porte des montants positifs : sa nature l'inverse).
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
    /// Les arrondis par ligne laissent un écart de change et aucun compte d'écart n'est donné.
    #[error("écart de change de {0} et aucun compte d'écart paramétré")]
    CompteEcartManquant(Decimal),
    /// Le compte d'écart est un compte collectif : la ligne d'écart n'a pas de tiers.
    #[error("le compte d'écart {0} est un compte collectif")]
    CompteEcartCollectif(NumeroCompte),
    /// Le compte d'écart est le compte du tiers ou un compte de TVA de la proposition.
    #[error("le compte d'écart {0} est aussi le compte du tiers ou d'une TVA de la proposition")]
    CompteEcartConfondu(NumeroCompte),
    /// Écart supérieur à la borne `n × unité / 2` : ne peut pas se produire (défense).
    #[error("écart de change {ecart} hors de la borne {borne}")]
    EcartHorsBorne {
        /// Écart constaté.
        ecart: Decimal,
        /// Borne théorique.
        borne: Decimal,
    },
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

/// Ligne d'écart de change ajoutée pour équilibrer une écriture en devise étrangère.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcartDeChange {
    /// Compte d'écart (paramètre de l'appelant).
    pub compte: NumeroCompte,
    /// Sens de la ligne d'écart.
    pub sens: Sens,
    /// Montant (strictement positif) en devise de tenue.
    pub montant: Decimal,
}

/// Écriture proposée : toujours équilibrée, par le type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropositionEcriture {
    ecriture: EcritureEquilibree,
    totaux: TotauxRecalcules,
    ecart: Option<EcartDeChange>,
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

    /// Écriture en devise étrangère : au moins une ligne conserve son montant d'origine.
    #[must_use]
    pub fn en_devise_etrangere(&self) -> bool {
        self.ecriture.lignes().iter().any(|l| l.devise().is_some())
    }

    /// Ligne d'écart de change, s'il y en a une : **alerte obligatoire** pour l'utilisateur et le
    /// score de confiance (jamais « élevé »).
    #[must_use]
    pub fn ecart_de_change(&self) -> Option<&EcartDeChange> {
        self.ecart.as_ref()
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

/// Ligne d'écart de change : différence des lignes arrondies en devise de tenue, portée sur le
/// compte d'écart paramétré. `None` si les lignes s'équilibrent déjà.
fn ligne_d_ecart(
    plan: &PlanComptes,
    entree: &EntreeProposition,
    lignes: &[Ligne],
) -> Result<Option<(Ligne, EcartDeChange)>, ErreurProposition> {
    let (mut debit, mut credit) = (Decimal::ZERO, Decimal::ZERO);
    for l in lignes {
        debit = debit
            .checked_add(l.debit())
            .ok_or(ErreurMontant::Depassement)?;
        credit = credit
            .checked_add(l.credit())
            .ok_or(ErreurMontant::Depassement)?;
    }
    let difference = debit
        .checked_sub(credit)
        .ok_or(ErreurMontant::Depassement)?;
    if difference.is_zero() {
        return Ok(None);
    }
    let montant = difference.abs();
    // Borne : chaque contre-valeur est arrondie à ± une demi-unité de la devise de tenue.
    let demi_unite = Decimal::new(5, u32::from(entree.tenue.decimales()) + 1);
    let borne = demi_unite
        .checked_mul(Decimal::from(lignes.len()))
        .ok_or(ErreurMontant::Depassement)?;
    if montant > borne {
        return Err(ErreurProposition::EcartHorsBorne {
            ecart: montant,
            borne,
        });
    }
    let compte = entree
        .compte_ecart_change
        .clone()
        .ok_or(ErreurProposition::CompteEcartManquant(montant))?;
    if plan.compte_de_mouvement_actif(&compte)?.est_collectif() {
        return Err(ErreurProposition::CompteEcartCollectif(compte));
    }
    if compte == entree.compte_tiers || entree.taxes.iter().any(|t| t.compte == compte) {
        return Err(ErreurProposition::CompteEcartConfondu(compte));
    }
    // Trop de débit : la ligne d'écart est au crédit, et inversement.
    let sens = if difference.is_sign_positive() {
        Sens::Credit
    } else {
        Sens::Debit
    };
    let ligne = Ligne::en_devise_tenue(
        compte.clone(),
        sens,
        Montant::nouveau(montant, entree.tenue.devise()),
        &entree.tenue,
    )?;
    Ok(Some((
        ligne,
        EcartDeChange {
            compte,
            sens,
            montant,
        },
    )))
}

/// Construit l'écriture proposée.
///
/// # Errors
/// [`ErreurProposition`] : compte hors plan, tiers manquant sur un compte collectif, base non
/// positive, taux sans compte de TVA, cours manquant, écart de change sans compte d'écart.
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

    let sens_lignes = entree.nature_piece.sens_des_lignes(entree.nature);
    let ligne = |compte: &NumeroCompte, sens: Sens, valeur: Decimal| {
        let montant = Montant::nouveau(valeur, echelle.devise());
        match entree.cours {
            Some(cours) if !en_tenue => {
                Ligne::en_devise(compte.clone(), sens, montant, cours, &entree.tenue)
            }
            _ => Ligne::en_devise_tenue(compte.clone(), sens, montant, &entree.tenue),
        }
    };

    let mut lignes: Vec<Ligne> = Vec::with_capacity(entree.lignes.len() + taxes.len() + 2);
    for (imputee, base) in entree.lignes.iter().zip(&bases) {
        let mut l = ligne(&imputee.compte, sens_lignes, *base)?;
        if let Some(etiquette) = &imputee.etiquette_base {
            l = l.avec_etiquette(etiquette.clone());
        }
        lignes.push(l);
    }
    for (reglage_taxe, montant) in taxes {
        let mut l = ligne(&reglage_taxe.compte, sens_lignes, montant)?;
        if let Some(etiquette) = &reglage_taxe.etiquette {
            l = l.avec_etiquette(etiquette.clone());
        }
        lignes.push(l);
    }
    let mut ligne_tiers = ligne(&entree.compte_tiers, sens_lignes.inverse(), ttc)?;
    if let Some(tiers) = entree.tiers.clone() {
        ligne_tiers = ligne_tiers.avec_tiers(tiers);
    }
    lignes.push(ligne_tiers);

    let ecart = ligne_d_ecart(plan, entree, &lignes)?;
    let mut brouillon =
        EcritureBrouillon::nouvelle(entree.journal.clone(), entree.date, entree.libelle.clone());
    for l in lignes {
        brouillon.ajouter_ligne(l);
    }
    if let Some((ligne_ecart, _)) = &ecart {
        brouillon.ajouter_ligne(ligne_ecart.clone());
    }
    if let Some(piece) = entree.piece.clone() {
        brouillon.justifier(Justification::pieces([piece])?);
    }
    if let Some(version) = entree.version_parametres.clone() {
        brouillon.utiliser_parametres(version);
    }
    let ecriture = brouillon
        .valider_equilibre()
        .map_err(|refus| refus.decomposer().1)?;
    let ecart = ecart.map(|(_, ecart)| ecart);
    Ok(PropositionEcriture {
        ecriture,
        totaux,
        ecart,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::etiquette::{CodeRegime, NatureEtiquette, ProfilRegime, ReferentielFiscal, SensTva};
    use crate::plan::{CompteReference, SensNormal};
    use proptest::prelude::*;
    use time::macros::date;

    pub(crate) fn dec(texte: &str) -> Decimal {
        texte.parse().unwrap()
    }

    pub(crate) fn n(texte: &str) -> NumeroCompte {
        NumeroCompte::parse(texte).unwrap()
    }

    fn taux(texte: &str) -> TauxTva {
        TauxTva::parse(texte).unwrap()
    }

    /// Plan fictif : numéros arbitraires de test (aucune donnée de pays).
    pub(crate) fn plan() -> PlanComptes {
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
            compte("65", false),
            compte("656", false),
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

    pub(crate) fn entree(lignes: Vec<LigneImputee>) -> EntreeProposition {
        EntreeProposition {
            nature: NatureDocument::Achat,
            nature_piece: NaturePiece::Facture,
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
            compte_ecart_change: Some(n("656")),
            piece: Some(ReferencePiece::parse(&"a".repeat(64)).unwrap()),
            version_parametres: None,
        }
    }

    pub(crate) fn imputee(compte: &str, base: &str, t: Option<&str>) -> LigneImputee {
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

    /// Lignes sous la forme (compte, sens, montant en devise de tenue) pour comparer deux écritures.
    fn forme(p: &PropositionEcriture) -> Vec<(NumeroCompte, Sens, Decimal)> {
        p.ecriture()
            .lignes()
            .iter()
            .map(|l| (l.compte().clone(), l.sens(), l.debit() + l.credit()))
            .collect()
    }

    /// L4-40 : l'avoir est le miroir exact de la facture (mêmes comptes, mêmes montants
    /// positifs, sens inversé), équilibré, pour l'achat comme pour la vente.
    #[test]
    fn avoir_est_le_miroir_de_la_facture() {
        for nature in [NatureDocument::Achat, NatureDocument::Vente] {
            let mut en = entree(vec![
                imputee("601", "1000", Some("18")),
                imputee("602", "500", Some("10")),
            ]);
            en.nature = nature;
            let facture = construire(&plan(), &en).unwrap();
            en.nature_piece = NaturePiece::Avoir;
            let avoir = construire(&plan(), &en).unwrap();
            assert_eq!(avoir.totaux(), facture.totaux());
            let attendu: Vec<_> = forme(&facture)
                .into_iter()
                .map(|(c, s, m)| (c, s.inverse(), m))
                .collect();
            assert_eq!(forme(&avoir), attendu);
            assert!(forme(&avoir).iter().all(|(_, _, m)| *m > Decimal::ZERO));
            assert_eq!(avoir.ecriture().total(), facture.ecriture().total());
            // Les étiquettes fiscales sont reprises telles quelles : les totaux de TVA sont nets
            // (crédit - débit), l'avoir diminue donc la base et la taxe de la déclaration.
            let etiquettes = |p: &PropositionEcriture| {
                p.ecriture()
                    .lignes()
                    .iter()
                    .map(|l| l.etiquette().cloned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(etiquettes(&avoir), etiquettes(&facture));
            // Le tiers porte toujours le tiers connu, du côté opposé aux charges ou produits.
            let tiers = avoir.ecriture().lignes().last().unwrap();
            assert!(tiers.tiers().is_some());
            let premiere = &avoir.ecriture().lignes()[0];
            assert_ne!(tiers.sens(), premiere.sens());
        }
    }

    #[test]
    fn avoir_d_achat_debite_le_fournisseur_et_credite_la_charge() {
        let mut en = entree(vec![imputee("601", "100", Some("18"))]);
        en.nature_piece = NaturePiece::Avoir;
        let p = construire(&plan(), &en).unwrap();
        let lignes = p.ecriture().lignes();
        assert_eq!(lignes[0].sens(), Sens::Credit);
        assert_eq!(lignes[1].sens(), Sens::Credit);
        assert_eq!(lignes.last().unwrap().sens(), Sens::Debit);
        assert_eq!(lignes.last().unwrap().compte(), &n("401"));
    }

    #[test]
    fn avoir_en_devise_etrangere_inverse_aussi_la_ligne_d_ecart() {
        let mut en = entree_avec_ecart();
        let facture = construire(&plan(), &en).unwrap();
        en.nature_piece = NaturePiece::Avoir;
        let avoir = construire(&plan(), &en).unwrap();
        assert_eq!(forme(&avoir).len(), forme(&facture).len());
        let (ecart_f, ecart_a) = (
            facture.ecart_de_change().unwrap(),
            avoir.ecart_de_change().unwrap(),
        );
        assert_eq!(ecart_a.montant, ecart_f.montant);
        assert_eq!(ecart_a.sens, ecart_f.sens.inverse());
        let attendu: Vec<_> = forme(&facture)
            .into_iter()
            .map(|(c, s, m)| (c, s.inverse(), m))
            .collect();
        assert_eq!(forme(&avoir), attendu);
    }

    #[test]
    fn avoir_a_montants_negatifs_refuse() {
        let mut en = entree(vec![imputee("601", "-100", None)]);
        en.nature_piece = NaturePiece::Avoir;
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::BaseNonPositive(n("601")))
        );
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

    /// Cours 0,5 vers une tenue sans décimale : chaque ligne de 3 vaut 1,5 soit 2, les deux
    /// lignes font 4 ; le tiers (6 × 0,5 = 3) fait 3.
    pub(crate) fn entree_avec_ecart() -> EntreeProposition {
        let usd = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
        let mut en = entree(vec![imputee("601", "3", None), imputee("602", "3", None)]);
        en.devise_document = usd;
        en.cours = Some(Cours::nouveau(dec("0.5")).unwrap());
        en
    }

    #[test]
    fn ecart_d_arrondi_en_devise_porte_par_une_ligne_d_ecart() {
        let p = construire(&plan(), &entree_avec_ecart()).unwrap();
        let ecart = p.ecart_de_change().unwrap();
        assert_eq!(ecart.compte, n("656"));
        assert_eq!(ecart.montant, dec("1"));
        // Trop de débit (4 contre 3) : la ligne d'écart est au crédit.
        assert_eq!(ecart.sens, Sens::Credit);
        let lignes = p.ecriture().lignes();
        assert_eq!(lignes.len(), 4);
        let derniere = lignes.last().unwrap();
        assert_eq!(derniere.compte(), &n("656"));
        assert!(derniere.devise().is_none());
        assert_eq!(p.ecriture().total(), dec("4"));
    }

    /// Trois propositions pour les tests du score : en devise de tenue, en devise étrangère
    /// sans écart (cours 1), en devise étrangère avec ligne d'écart.
    pub(crate) fn propositions_de_test() -> [PropositionEcriture; 3] {
        let plan = plan();
        let tenue_seule = construire(&plan, &entree(vec![imputee("601", "1000", None)])).unwrap();
        let mut sans_ecart = entree(vec![imputee("601", "1000", None)]);
        sans_ecart.devise_document =
            DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
        sans_ecart.cours = Some(Cours::nouveau(dec("1")).unwrap());
        let sans_ecart = construire(&plan, &sans_ecart).unwrap();
        let avec_ecart = construire(&plan, &entree_avec_ecart()).unwrap();
        [tenue_seule, sans_ecart, avec_ecart]
    }

    #[test]
    fn proposition_indique_devise_etrangere_et_ecart() {
        let [tenue_seule, sans_ecart, avec_ecart] = propositions_de_test();
        assert!(!tenue_seule.en_devise_etrangere() && tenue_seule.ecart_de_change().is_none());
        assert!(sans_ecart.en_devise_etrangere() && sans_ecart.ecart_de_change().is_none());
        assert!(avec_ecart.en_devise_etrangere() && avec_ecart.ecart_de_change().is_some());
    }

    #[test]
    fn compte_d_ecart_collectif_ou_confondu_refuse() {
        let mut en = entree_avec_ecart();
        en.compte_ecart_change = Some(n("401"));
        // 401 est aussi le compte du tiers (et un compte collectif) : le collectif est testé d'abord.
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::CompteEcartCollectif(n("401")))
        );
        // Compte du tiers non collectif : refusé comme confondu.
        let mut en = entree_avec_ecart();
        en.compte_tiers = n("604");
        en.tiers = None;
        en.compte_ecart_change = Some(n("604"));
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::CompteEcartConfondu(n("604")))
        );
        // Compte de TVA.
        let mut en = entree_avec_ecart();
        en.compte_ecart_change = Some(n("4452"));
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::CompteEcartConfondu(n("4452")))
        );
        // Un compte distinct, de mouvement, non collectif : accepté.
        assert!(construire(&plan(), &entree_avec_ecart()).is_ok());
    }

    #[test]
    fn ecart_de_change_sens_inverse() {
        // Vente : les lignes sont au crédit (4) et le tiers au débit (3) : l'écart est au débit.
        let mut en = entree_avec_ecart();
        en.nature = NatureDocument::Vente;
        let p = construire(&plan(), &en).unwrap();
        let ecart = p.ecart_de_change().unwrap();
        assert_eq!(ecart.sens, Sens::Debit);
        assert_eq!(ecart.montant, dec("1"));
    }

    #[test]
    fn ecart_de_change_sans_compte_d_ecart_refuse() {
        let mut en = entree_avec_ecart();
        en.compte_ecart_change = None;
        assert_eq!(
            construire(&plan(), &en),
            Err(ErreurProposition::CompteEcartManquant(dec("1")))
        );
        // Un compte d'écart hors plan est refusé aussi.
        en.compte_ecart_change = Some(n("659"));
        assert!(matches!(
            construire(&plan(), &en),
            Err(ErreurProposition::Compte(_))
        ));
    }

    #[test]
    fn pas_d_ecart_en_devise_de_tenue_ni_sans_arrondi() {
        let p = construire(&plan(), &entree(vec![imputee("601", "1000", Some("18"))])).unwrap();
        assert!(p.ecart_de_change().is_none());
        // Compte d'écart absent mais inutile : aucune erreur.
        let mut en = entree(vec![imputee("601", "1000", Some("18"))]);
        en.compte_ecart_change = None;
        assert!(construire(&plan(), &en).is_ok());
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

        /// Devise étrangère (cours 655,957) : l'écriture est toujours équilibrée (par le type) ;
        /// l'écart est borné par `n × unité / 2` par construction ; la ligne d'écart reprend
        /// exactement la différence des autres lignes (aucun centime perdu ni créé) ; le tiers
        /// vaut la contre-valeur arrondie du TTC en devise.
        #[test]
        fn devise_etrangere_toujours_equilibree_et_ecart_borne(
            bases in proptest::collection::vec((0usize..3, 1i64..100_000_000, 0usize..3), 1..4),
            decimales_tenue in 0u8..3,
            nature_achat in any::<bool>(),
        ) {
            let comptes = ["601", "602", "604"];
            let taux_possibles = [Some("18"), Some("10"), None];
            let lignes: Vec<LigneImputee> = bases
                .iter()
                .map(|(c, b, t)| LigneImputee {
                    compte: n(comptes[*c]),
                    base: Decimal::new(*b, 2),
                    taux: taux_possibles[*t].map(taux),
                    etiquette_base: None,
                })
                .collect();
            let mut en = entree(lignes);
            en.nature = if nature_achat { NatureDocument::Achat } else { NatureDocument::Vente };
            en.tenue = DeviseTenue::nouvelle(Devise::parse("ZZZ").unwrap(), decimales_tenue).unwrap();
            en.devise_document = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
            en.cours = Some(Cours::nouveau(dec("655.957")).unwrap());
            let p = construire(&plan(), &en).unwrap();
            let e = p.ecriture();
            let (debit, credit): (Decimal, Decimal) = e
                .lignes()
                .iter()
                .fold((Decimal::ZERO, Decimal::ZERO), |(d, c), l| (d + l.debit(), c + l.credit()));
            prop_assert_eq!(debit, credit);
            let nb_hors_ecart = e.lignes().len() - usize::from(p.ecart_de_change().is_some());
            let borne = Decimal::new(5, u32::from(decimales_tenue) + 1) * Decimal::from(nb_hors_ecart);
            // Le tiers est la dernière ligne avant l'éventuelle ligne d'écart.
            let tiers = &e.lignes()[nb_hors_ecart - 1];
            let attendu = en
                .tenue
                .arrondir(p.totaux().ttc * dec("655.957"));
            prop_assert_eq!(tiers.montant().valeur(), attendu);
            if let Some(ecart) = p.ecart_de_change() {
                prop_assert!(ecart.montant > Decimal::ZERO);
                prop_assert!(ecart.montant <= borne);
                let derniere = e.lignes().last().unwrap();
                prop_assert_eq!(derniere.montant().valeur(), ecart.montant);
                prop_assert_eq!(derniere.sens(), ecart.sens);
                // Sans la ligne d'écart, la différence est exactement l'écart.
                let (d0, c0): (Decimal, Decimal) = e.lignes()[..nb_hors_ecart]
                    .iter()
                    .fold((Decimal::ZERO, Decimal::ZERO), |(d, c), l| (d + l.debit(), c + l.credit()));
                prop_assert_eq!((d0 - c0).abs(), ecart.montant);
            } else {
                prop_assert_eq!(e.lignes().len(), nb_hors_ecart);
            }
        }

        /// L4-40 : pour toute facture, devise de tenue ou étrangère, l'avoir de mêmes lignes est
        /// son miroir exact (mêmes comptes et montants, sens inversé) et reste équilibré.
        #[test]
        fn avoir_toujours_miroir_et_equilibre(
            bases in proptest::collection::vec((0usize..3, 1i64..100_000_000, 0usize..3), 1..5),
            nature_achat in any::<bool>(),
            etrangere in any::<bool>(),
        ) {
            let comptes = ["601", "602", "604"];
            let taux_possibles = [Some("18"), Some("10"), None];
            let lignes: Vec<LigneImputee> = bases
                .iter()
                .map(|(c, b, t)| LigneImputee {
                    compte: n(comptes[*c]),
                    base: Decimal::new(*b, 2),
                    taux: taux_possibles[*t].map(taux),
                    etiquette_base: None,
                })
                .collect();
            let mut en = entree(lignes);
            en.nature = if nature_achat { NatureDocument::Achat } else { NatureDocument::Vente };
            if etrangere {
                en.devise_document = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 2).unwrap();
                en.cours = Some(Cours::nouveau(dec("655.957")).unwrap());
            }
            let facture = construire(&plan(), &en).unwrap();
            en.nature_piece = NaturePiece::Avoir;
            let avoir = construire(&plan(), &en).unwrap();
            let attendu: Vec<_> = forme(&facture)
                .into_iter()
                .map(|(c, s, m)| (c, s.inverse(), m))
                .collect();
            prop_assert_eq!(forme(&avoir), attendu);
            prop_assert_eq!(avoir.totaux(), facture.totaux());
            let (debit, credit): (Decimal, Decimal) = avoir
                .ecriture()
                .lignes()
                .iter()
                .fold((Decimal::ZERO, Decimal::ZERO), |(d, c), l| (d + l.debit(), c + l.credit()));
            prop_assert_eq!(debit, credit);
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
