//! Pointage et état de rapprochement bancaire (spec §9.5 ; ADR 0034, points 2 et 9 ;
//! décisions B3 et D2 du plan L3).
//!
//! - Un **pointage** relie, en **N-N**, des lignes de relevé importées à des lignes d'écriture
//!   **validées** du compte de trésorerie ; chaque **lien** (une ligne dans un pointage) porte un
//!   **montant**, et la **somme signée des liens des deux côtés est égale**, sans tolérance
//!   (décimal exact : la tolérance de 0,01 en flottant de Bigcapital,
//!   `MatchTransactions.ts:111-118`, n'est pas reprise).
//! - **Pointage partiel** (ADR 0034, amendement du 2026-11-28) : une ligne peut se pointer en
//!   plusieurs fois ; le montant d'un lien est non nul, du signe de la ligne, et au plus son
//!   **résiduel** (montant moins les liens des pointages non rompus qui la citent), qui ne change
//!   jamais de signe : un pointage ne dépasse jamais une ligne. Tryton affecte une origine de
//!   relevé en plusieurs lignes et en calcule le reliquat (`account_statement/statement.py:1210-
//!   1226`, `pending_amount`, repris par défaut à `:953`, contrôlé à `:605`) ; Odoo, le résiduel
//!   d'une ligne de relevé (`account_bank_statement_line.py:286-313`,
//!   `amount_residual`) ; OCA rapproche une ligne pour un montant borné par ce qui reste
//!   (`account_reconcile_oca/models/account_bank_statement_line.py:209-238`, `max_amount`).
//! - Les pointages s'**ajoutent** ; la correction est une **rupture** ajoutée, jamais une
//!   suppression. Aucune ligne n'est modifiée : Dolibarr pose un drapeau sur la ligne
//!   (`account.class.php:2719-2762`), Odoo réécrit les lignes de l'écriture de la ligne de
//!   relevé (`account_bank_statement_line.py:459-476`, `action_undo_reconciliation`) et OCA les
//!   supprime et recrée (`account_reconcile_oca`, `account_bank_statement_line.py:764-806`) :
//!   écart nécessaire (plan L3, P3) ; Sigma garde une table de liens, comme Bigcapital
//!   (`MatchedBankTransaction.ts:3-6`). Le pointage ne fait pas de lettrage (ADR 0032).
//! - L'**état de rapprochement** à une date D est calculé sur le registre **tel qu'il est
//!   fourni** : un pointage non rompu dont toutes les lignes sont datées au plus tard D compte
//!   ([`RegistrePointage::etat`], module `etat` ; ADR 0034, amendement du 2026-11-27).
//! - Les **avertissements de solde** d'un compte de trésorerie (caisse ou portefeuille
//!   créditeur, plafond de caisse) ne refusent jamais rien (D2) : [`avertissements_solde`].
//!
//! **Signe.** Un montant de ligne de relevé est positif pour une entrée d'argent côté banque
//! (ADR 0034, point 5) ; une ligne d'écriture du compte de trésorerie compte positivement au
//! débit et négativement au crédit. Les deux côtés sont ainsi orientés de la même façon.
//!
//! **Opérations.** Chaque opération (pointage ou rupture) reçoit un **rang d'opération**
//! croissant par compte de trésorerie, qui identifie aussi le pointage ; la relecture de la
//! persistance ([`RegistrePointage::rejouer`]) suit ce rang. Les dates des opérations sont des
//! paramètres (crate pure) : la couche de persistance (PR 13a) y met le jour de l'opération.
//! Elles servent à l'audit seulement, **jamais au calcul de l'état** : un état de fin de mois
//! établi après coup compte les pointages faits après la fin du mois.
//!
//! **Résiduel** : une ligne entièrement pointée (résiduel nul) n'entre dans un autre pointage
//! qu'après la rupture d'un des siens, quelles que soient les dates. Une ligne de montant nul ne
//! se pointe pas (aucun lien de montant nul) ; elle n'est jamais un suspens.
//!
//! Le registre ne vérifie pas que les lignes qu'on lui confie sont validées ni qu'elles sont du
//! même dossier : comme pour [`EcritureValidee::reconstituer`], c'est le contrat de l'appelant.

mod etat;
mod solde;

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use time::Date;

use crate::compte::NumeroCompte;
use crate::ecriture::{Ligne, Sens};
use crate::livre::EcritureValidee;

pub use etat::{EtatRapprochement, Ouverture, Suspens};
pub use solde::{AvertissementSolde, TypeTresorerie, avertissements_solde};

/// Erreurs du pointage et du rapprochement.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ErreurRapprochement {
    /// Rang de chaîne ou position de ligne nul.
    #[error("identifiant de ligne d'écriture invalide : rang {rang}, position {position}")]
    IdLigneInvalide {
        /// Rang de chaîne de l'écriture.
        rang: u64,
        /// Position de la ligne dans l'écriture.
        position: u16,
    },
    /// Ligne d'écriture d'un autre compte que celui du registre.
    #[error("la ligne {0} n'est pas sur le compte de trésorerie du registre")]
    AutreCompte(IdLigneEcriture),
    /// Ligne de relevé absente du registre.
    #[error("ligne de relevé inconnue : {0}")]
    LigneReleveInconnue(IdLigneReleve),
    /// Ligne d'écriture absente du registre ou de l'écriture.
    #[error("ligne d'écriture inconnue : {0}")]
    LigneComptableInconnue(IdLigneEcriture),
    /// Ligne de relevé citée deux fois (ou ajoutée deux fois au registre).
    #[error("ligne de relevé en double : {0}")]
    LigneReleveEnDouble(IdLigneReleve),
    /// Ligne d'écriture citée deux fois (ou ajoutée deux fois au registre).
    #[error("ligne d'écriture en double : {0}")]
    LigneComptableEnDouble(IdLigneEcriture),
    /// Pointage sans ligne de relevé (un lien relie une ligne de relevé à une ligne d'écriture).
    #[error("pointage sans ligne de relevé")]
    SansLigneReleve,
    /// Pointage sans ligne d'écriture.
    #[error("pointage sans ligne d'écriture")]
    SansLigneComptable,
    /// Ligne de relevé entièrement pointée (résiduel nul).
    #[error("ligne de relevé {0} déjà entièrement pointée")]
    ReleveDejaPointee(IdLigneReleve),
    /// Ligne d'écriture entièrement pointée (résiduel nul).
    #[error("ligne d'écriture {0} déjà entièrement pointée")]
    ComptableDejaPointee(IdLigneEcriture),
    /// Montant d'un lien de ligne de relevé nul ou de signe contraire à la ligne (une ligne de
    /// montant nul ne se pointe pas).
    #[error("montant du lien de la ligne de relevé {0} invalide")]
    ReleveMontantInvalide(IdLigneReleve),
    /// Montant d'un lien de ligne d'écriture nul ou de signe contraire à la ligne.
    #[error("montant du lien de la ligne d'écriture {0} invalide")]
    ComptableMontantInvalide(IdLigneEcriture),
    /// Montant d'un lien supérieur au résiduel de la ligne de relevé.
    #[error("le lien dépasse le résiduel de la ligne de relevé {0}")]
    ReleveResiduelDepasse(IdLigneReleve),
    /// Montant d'un lien supérieur au résiduel de la ligne d'écriture.
    #[error("le lien dépasse le résiduel de la ligne d'écriture {0}")]
    ComptableResiduelDepasse(IdLigneEcriture),
    /// Les sommes signées des liens des deux côtés diffèrent (ADR 0034, point 9).
    #[error("pointage déséquilibré : relevé {releve}, écritures {comptable}")]
    Desequilibre {
        /// Somme signée des liens de lignes de relevé.
        releve: Decimal,
        /// Somme signée des liens de lignes d'écriture.
        comptable: Decimal,
    },
    /// Rang de pointage inconnu.
    #[error("pointage inconnu : {0}")]
    PointageInconnu(u64),
    /// Pointage déjà rompu.
    #[error("pointage {0} déjà rompu")]
    DejaRompu(u64),
    /// Rang d'opération nul, en double ou qui ne suit pas le dernier rang du registre.
    #[error("rang d'opération invalide : {0}")]
    RangOperationInvalide(u64),
    /// Dépassement de capacité décimale.
    #[error("dépassement de capacité")]
    Depassement,
}

/// Identifiant d'une ligne de relevé importée (`ligne_releve`, ADR 0034, point 5), attribué par
/// la persistance et opaque pour le moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdLigneReleve(u64);

impl IdLigneReleve {
    /// Construit un identifiant.
    #[must_use]
    pub fn nouveau(valeur: u64) -> Self {
        Self(valeur)
    }

    /// La valeur.
    #[must_use]
    pub fn valeur(&self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for IdLigneReleve {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "R{}", self.0)
    }
}

/// Identifiant d'une ligne d'écriture **validée** : rang de chaîne de l'écriture (unique par
/// dossier, ADR 0020) et position de la ligne (à partir de 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdLigneEcriture {
    rang: u64,
    position: u16,
}

impl IdLigneEcriture {
    /// Construit un identifiant.
    ///
    /// # Errors
    /// [`ErreurRapprochement::IdLigneInvalide`] si le rang ou la position est nul.
    pub fn nouveau(rang: u64, position: u16) -> Result<Self, ErreurRapprochement> {
        if rang == 0 || position == 0 {
            return Err(ErreurRapprochement::IdLigneInvalide { rang, position });
        }
        Ok(Self { rang, position })
    }

    /// Rang de chaîne de l'écriture.
    #[must_use]
    pub fn rang(&self) -> u64 {
        self.rang
    }

    /// Position de la ligne dans l'écriture.
    #[must_use]
    pub fn position(&self) -> u16 {
        self.position
    }
}

impl std::fmt::Display for IdLigneEcriture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.rang, self.position)
    }
}

/// Ligne de relevé vue par le rapprochement : immuable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneReleve {
    id: IdLigneReleve,
    date: Date,
    montant: Decimal,
}

impl LigneReleve {
    /// Ligne relue de la persistance : `date` est la date d'opération du relevé, `montant` le
    /// montant signé (positif = entrée d'argent côté banque).
    #[must_use]
    pub fn nouvelle(id: IdLigneReleve, date: Date, montant: Decimal) -> Self {
        Self { id, date, montant }
    }

    /// Identifiant.
    #[must_use]
    pub fn id(&self) -> IdLigneReleve {
        self.id
    }

    /// Date d'opération.
    #[must_use]
    pub fn date(&self) -> Date {
        self.date
    }

    /// Montant signé (positif = entrée d'argent).
    #[must_use]
    pub fn montant(&self) -> Decimal {
        self.montant
    }
}

/// Ligne d'écriture validée du compte de trésorerie : immuable, construite à partir d'une
/// [`Ligne`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneComptable {
    id: IdLigneEcriture,
    compte: NumeroCompte,
    date: Date,
    montant: Decimal,
}

impl LigneComptable {
    /// Ligne relue d'une écriture validée : `ligne` est la ligne `id.position()` de l'écriture
    /// **validée** de rang de chaîne `id.rang()`, `date` sa date comptable (contrat de
    /// l'appelant, comme [`EcritureValidee::reconstituer`]). Le montant retenu est celui en
    /// devise de tenue, signé selon le sens (débit positif).
    #[must_use]
    pub fn nouvelle(id: IdLigneEcriture, ligne: &Ligne, date: Date) -> Self {
        let valeur = ligne.montant().valeur();
        let montant = match ligne.sens() {
            Sens::Debit => valeur,
            Sens::Credit => -valeur,
        };
        Self {
            id,
            compte: ligne.compte().clone(),
            date,
            montant,
        }
    }

    /// Ligne `position` (à partir de 1) d'une écriture validée de rang de chaîne `rang`.
    ///
    /// # Errors
    /// Identifiant invalide ou position hors de l'écriture.
    pub fn depuis_validee(
        ecriture: &EcritureValidee,
        rang: u64,
        position: u16,
    ) -> Result<Self, ErreurRapprochement> {
        let id = IdLigneEcriture::nouveau(rang, position)?;
        let ligne = ecriture
            .lignes()
            .get(usize::from(position) - 1)
            .ok_or(ErreurRapprochement::LigneComptableInconnue(id))?;
        Ok(Self::nouvelle(id, ligne, ecriture.date()))
    }

    /// Identifiant.
    #[must_use]
    pub fn id(&self) -> IdLigneEcriture {
        self.id
    }

    /// Compte.
    #[must_use]
    pub fn compte(&self) -> &NumeroCompte {
        &self.compte
    }

    /// Date comptable.
    #[must_use]
    pub fn date(&self) -> Date {
        self.date
    }

    /// Montant signé en devise de tenue (débit positif, crédit négatif).
    #[must_use]
    pub fn montant(&self) -> Decimal {
        self.montant
    }
}

/// Pointage : une opération, immuable une fois inscrite. Chaque ligne citée y porte le montant
/// de son **lien** (signé comme la ligne).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointage {
    rang: u64,
    date: Date,
    releve: BTreeMap<IdLigneReleve, Decimal>,
    comptables: BTreeMap<IdLigneEcriture, Decimal>,
    montant: Decimal,
}

impl Pointage {
    /// Rang d'opération, qui identifie le pointage dans le compte de trésorerie.
    #[must_use]
    pub fn rang(&self) -> u64 {
        self.rang
    }

    /// Date de l'opération.
    #[must_use]
    pub fn date(&self) -> Date {
        self.date
    }

    /// Liens des lignes de relevé (ligne, montant signé), dans l'ordre des identifiants.
    #[must_use]
    pub fn releve(&self) -> &BTreeMap<IdLigneReleve, Decimal> {
        &self.releve
    }

    /// Liens des lignes d'écriture (ligne, montant signé), dans l'ordre des identifiants.
    #[must_use]
    pub fn comptables(&self) -> &BTreeMap<IdLigneEcriture, Decimal> {
        &self.comptables
    }

    /// Vrai si une ligne au moins n'y entre que pour une partie de son montant.
    #[must_use]
    pub fn est_partiel(&self, registre: &RegistrePointage) -> bool {
        self.releve
            .iter()
            .any(|(id, m)| registre.releve.get(id).is_some_and(|l| l.montant != *m))
            || self
                .comptables
                .iter()
                .any(|(id, m)| registre.comptables.get(id).is_some_and(|l| l.montant != *m))
    }

    /// Montant signé pointé (somme des liens, égale des deux côtés).
    #[must_use]
    pub fn montant(&self) -> Decimal {
        self.montant
    }
}

/// Rupture d'un pointage : ajoutée, jamais supprimée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rupture {
    rang: u64,
    pointage: u64,
    date: Date,
}

impl Rupture {
    /// Rang d'opération.
    #[must_use]
    pub fn rang(&self) -> u64 {
        self.rang
    }

    /// Rang du pointage rompu.
    #[must_use]
    pub fn pointage(&self) -> u64 {
        self.pointage
    }

    /// Date de l'opération (audit) ; sans effet sur le calcul de l'état.
    #[must_use]
    pub fn date(&self) -> Date {
        self.date
    }
}

/// Opération relue de la persistance, à rejouer par [`RegistrePointage::rejouer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    /// Pointage.
    Pointage {
        /// Date de l'opération.
        date: Date,
        /// Liens des lignes de relevé : (ligne, montant signé).
        releve: Vec<(IdLigneReleve, Decimal)>,
        /// Liens des lignes d'écriture : (ligne, montant signé).
        comptables: Vec<(IdLigneEcriture, Decimal)>,
    },
    /// Rupture d'un pointage.
    Rupture {
        /// Rang du pointage rompu.
        pointage: u64,
        /// Date de l'opération.
        date: Date,
    },
}

/// Pointages d'un compte de trésorerie : lignes, pointages et ruptures, en ajout seul.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrePointage {
    compte: NumeroCompte,
    releve: BTreeMap<IdLigneReleve, LigneReleve>,
    comptables: BTreeMap<IdLigneEcriture, LigneComptable>,
    pointages: BTreeMap<u64, Pointage>,
    /// Ruptures, par rang du pointage rompu (au plus une par pointage).
    ruptures: BTreeMap<u64, Rupture>,
    /// Index dérivé : pointages (rompus compris) qui citent chaque ligne.
    index_releve: BTreeMap<IdLigneReleve, Vec<u64>>,
    index_comptables: BTreeMap<IdLigneEcriture, Vec<u64>>,
    /// Dernier rang d'opération (0 : aucune).
    dernier_rang: u64,
}

impl RegistrePointage {
    /// Ouvre le registre du compte comptable d'un compte de trésorerie.
    #[must_use]
    pub fn ouvrir(compte: NumeroCompte) -> Self {
        Self {
            compte,
            releve: BTreeMap::new(),
            comptables: BTreeMap::new(),
            pointages: BTreeMap::new(),
            ruptures: BTreeMap::new(),
            index_releve: BTreeMap::new(),
            index_comptables: BTreeMap::new(),
            dernier_rang: 0,
        }
    }

    /// Compte du registre.
    #[must_use]
    pub fn compte(&self) -> &NumeroCompte {
        &self.compte
    }

    /// Ajoute une ligne de relevé du compte de trésorerie.
    ///
    /// # Errors
    /// [`ErreurRapprochement::LigneReleveEnDouble`].
    pub fn ajouter_releve(&mut self, ligne: LigneReleve) -> Result<(), ErreurRapprochement> {
        if self.releve.contains_key(&ligne.id) {
            return Err(ErreurRapprochement::LigneReleveEnDouble(ligne.id));
        }
        self.releve.insert(ligne.id, ligne);
        Ok(())
    }

    /// Ajoute une ligne d'écriture validée du compte.
    ///
    /// # Errors
    /// Ligne d'un autre compte ou déjà présente.
    pub fn ajouter_comptable(&mut self, ligne: LigneComptable) -> Result<(), ErreurRapprochement> {
        if ligne.compte != self.compte {
            return Err(ErreurRapprochement::AutreCompte(ligne.id));
        }
        if self.comptables.contains_key(&ligne.id) {
            return Err(ErreurRapprochement::LigneComptableEnDouble(ligne.id));
        }
        self.comptables.insert(ligne.id, ligne);
        Ok(())
    }

    /// Lignes de relevé, dans l'ordre des identifiants.
    pub fn lignes_releve(&self) -> impl Iterator<Item = &LigneReleve> {
        self.releve.values()
    }

    /// Lignes d'écriture, dans l'ordre des identifiants.
    pub fn lignes_comptables(&self) -> impl Iterator<Item = &LigneComptable> {
        self.comptables.values()
    }

    /// Pointages, rompus compris, dans l'ordre des rangs.
    pub fn pointages(&self) -> impl Iterator<Item = &Pointage> {
        self.pointages.values()
    }

    /// Pointage d'un rang.
    #[must_use]
    pub fn pointage(&self, rang: u64) -> Option<&Pointage> {
        self.pointages.get(&rang)
    }

    /// Rupture d'un pointage, s'il est rompu.
    #[must_use]
    pub fn rupture(&self, pointage: u64) -> Option<&Rupture> {
        self.ruptures.get(&pointage)
    }

    /// Pointages non rompus qui citent la ligne de relevé, par rang.
    #[must_use]
    pub fn pointages_releve(&self, id: IdLigneReleve) -> Vec<&Pointage> {
        self.actifs(self.index_releve.get(&id))
    }

    /// Pointages non rompus qui citent la ligne d'écriture, par rang.
    #[must_use]
    pub fn pointages_comptable(&self, id: IdLigneEcriture) -> Vec<&Pointage> {
        self.actifs(self.index_comptables.get(&id))
    }

    fn actifs(&self, rangs: Option<&Vec<u64>>) -> Vec<&Pointage> {
        rangs
            .into_iter()
            .flatten()
            .filter(|r| !self.ruptures.contains_key(r))
            .filter_map(|r| self.pointages.get(r))
            .collect()
    }

    /// Résiduel d'une ligne de relevé : son montant moins les liens des pointages non rompus qui
    /// la citent (nul, ou du signe de la ligne) ; `None` si la ligne est inconnue.
    #[must_use]
    pub fn residuel_releve(&self, id: IdLigneReleve) -> Option<Decimal> {
        let ligne = self.releve.get(&id)?;
        let lie: Decimal = self
            .pointages_releve(id)
            .iter()
            .filter_map(|p| p.releve.get(&id))
            .sum();
        Some(ligne.montant - lie)
    }

    /// Résiduel d'une ligne d'écriture (même définition) ; `None` si la ligne est inconnue.
    #[must_use]
    pub fn residuel_comptable(&self, id: IdLigneEcriture) -> Option<Decimal> {
        let ligne = self.comptables.get(&id)?;
        let lie: Decimal = self
            .pointages_comptable(id)
            .iter()
            .filter_map(|p| p.comptables.get(&id))
            .sum();
        Some(ligne.montant - lie)
    }

    /// Pointe des lignes de relevé avec des lignes d'écriture du compte (N-N), chacune pour
    /// **tout son résiduel** : les sommes signées des deux côtés doivent être égales. L'ordre
    /// des sélections est indifférent.
    ///
    /// # Errors
    /// Ceux de [`Self::pointer_partiel`] ; une ligne de montant nul a un montant de lien invalide.
    pub fn pointer(
        &mut self,
        releve: &[IdLigneReleve],
        comptables: &[IdLigneEcriture],
        date: Date,
    ) -> Result<&Pointage, ErreurRapprochement> {
        let releve: Vec<(IdLigneReleve, Decimal)> = releve
            .iter()
            .map(|id| {
                self.residuel_releve(*id)
                    .map(|r| (*id, r))
                    .ok_or(ErreurRapprochement::LigneReleveInconnue(*id))
            })
            .collect::<Result<_, _>>()?;
        let comptables: Vec<(IdLigneEcriture, Decimal)> = comptables
            .iter()
            .map(|id| {
                self.residuel_comptable(*id)
                    .map(|r| (*id, r))
                    .ok_or(ErreurRapprochement::LigneComptableInconnue(*id))
            })
            .collect::<Result<_, _>>()?;
        self.pointer_partiel(&releve, &comptables, date)
    }

    /// Pointe des lignes avec, pour chacune, le **montant de son lien** (signé comme la ligne,
    /// non nul, au plus son résiduel) : les sommes signées des liens des deux côtés doivent être
    /// égales (ADR 0034, amendement du 2026-11-28 : pointage partiel).
    ///
    /// # Errors
    /// Sélection vide d'un côté, ligne inconnue ou en double, montant de lien nul ou de signe
    /// contraire, ligne entièrement pointée, lien au-delà du résiduel, sommes différentes
    /// ([`ErreurRapprochement::Desequilibre`]), dépassement de capacité.
    pub fn pointer_partiel(
        &mut self,
        releve: &[(IdLigneReleve, Decimal)],
        comptables: &[(IdLigneEcriture, Decimal)],
        date: Date,
    ) -> Result<&Pointage, ErreurRapprochement> {
        let rang = self.prochain_rang()?;
        self.inscrire(rang, date, releve, comptables)
    }

    /// Rompt un pointage : ajoute une rupture datée du jour de l'opération. Ses lignes peuvent
    /// être pointées à nouveau, et il ne compte plus dans les états calculés ensuite ; un état
    /// déjà figé reste tel quel. Rompre un pointage pris dans un état figé n'est pas refusé
    /// (ADR 0034, B3) : l'appelant avertit s'il figure dans
    /// [`EtatRapprochement::pointages`] d'un état figé.
    ///
    /// # Errors
    /// Pointage inconnu ou déjà rompu.
    pub fn rompre(&mut self, pointage: u64, date: Date) -> Result<&Rupture, ErreurRapprochement> {
        let rang = self.prochain_rang()?;
        self.inscrire_rupture(rang, pointage, date)
    }

    /// Vrai si le pointage existe et n'est pas rompu.
    #[must_use]
    pub fn est_actif(&self, pointage: u64) -> bool {
        self.pointages.contains_key(&pointage) && !self.ruptures.contains_key(&pointage)
    }

    /// Rejoue des opérations relues de la persistance, **dans l'ordre de leur rang** (l'ordre
    /// de l'itérateur est indifférent), avec les contrôles de [`Self::pointer`] et de
    /// [`Self::rompre`]. Tout ou rien : en cas d'erreur, le registre est inchangé.
    ///
    /// # Errors
    /// [`ErreurRapprochement::RangOperationInvalide`] (rang nul, en double, ou pas au-delà du
    /// dernier rang du registre) ; contrôles de [`Self::pointer`] et de [`Self::rompre`].
    pub fn rejouer(
        &mut self,
        operations: impl IntoIterator<Item = (u64, Operation)>,
    ) -> Result<(), ErreurRapprochement> {
        let mut operations: Vec<(u64, Operation)> = operations.into_iter().collect();
        operations.sort_by_key(|(rang, _)| *rang);
        let mut copie = self.clone();
        for (rang, operation) in operations {
            if rang <= copie.dernier_rang {
                return Err(ErreurRapprochement::RangOperationInvalide(rang));
            }
            match operation {
                Operation::Pointage {
                    date,
                    releve,
                    comptables,
                } => {
                    copie.inscrire(rang, date, &releve, &comptables)?;
                }
                Operation::Rupture { pointage, date } => {
                    copie.inscrire_rupture(rang, pointage, date)?;
                }
            }
        }
        *self = copie;
        Ok(())
    }

    /// Historique des opérations, par rang : ce que [`Self::rejouer`] relit.
    #[must_use]
    pub fn historique(&self) -> Vec<(u64, Operation)> {
        let pointages = self.pointages.values().map(|p| {
            (
                p.rang,
                Operation::Pointage {
                    date: p.date,
                    releve: p.releve.iter().map(|(id, m)| (*id, *m)).collect(),
                    comptables: p.comptables.iter().map(|(id, m)| (*id, *m)).collect(),
                },
            )
        });
        let ruptures = self.ruptures.values().map(|r| {
            (
                r.rang,
                Operation::Rupture {
                    pointage: r.pointage,
                    date: r.date,
                },
            )
        });
        let mut historique: Vec<(u64, Operation)> = pointages.chain(ruptures).collect();
        historique.sort_by_key(|(rang, _)| *rang);
        historique
    }

    fn prochain_rang(&self) -> Result<u64, ErreurRapprochement> {
        self.dernier_rang
            .checked_add(1)
            .ok_or(ErreurRapprochement::RangOperationInvalide(
                self.dernier_rang,
            ))
    }

    fn inscrire(
        &mut self,
        rang: u64,
        date: Date,
        releve: &[(IdLigneReleve, Decimal)],
        comptables: &[(IdLigneEcriture, Decimal)],
    ) -> Result<&Pointage, ErreurRapprochement> {
        if releve.is_empty() {
            return Err(ErreurRapprochement::SansLigneReleve);
        }
        if comptables.is_empty() {
            return Err(ErreurRapprochement::SansLigneComptable);
        }
        let mut liens_releve = BTreeMap::new();
        let mut total_releve = Decimal::ZERO;
        for (id, montant) in releve {
            if liens_releve.contains_key(id) {
                return Err(ErreurRapprochement::LigneReleveEnDouble(*id));
            }
            let ligne = self
                .releve
                .get(id)
                .ok_or(ErreurRapprochement::LigneReleveInconnue(*id))?;
            let residuel = self
                .residuel_releve(*id)
                .ok_or(ErreurRapprochement::LigneReleveInconnue(*id))?;
            match controler_lien(ligne.montant, residuel, *montant) {
                Lien::Admis => {}
                Lien::MontantInvalide => {
                    return Err(ErreurRapprochement::ReleveMontantInvalide(*id));
                }
                Lien::Soldee => return Err(ErreurRapprochement::ReleveDejaPointee(*id)),
                Lien::Depasse => return Err(ErreurRapprochement::ReleveResiduelDepasse(*id)),
            }
            total_releve = ajouter(total_releve, *montant)?;
            liens_releve.insert(*id, *montant);
        }
        let mut liens_comptables = BTreeMap::new();
        let mut total_comptable = Decimal::ZERO;
        for (id, montant) in comptables {
            if liens_comptables.contains_key(id) {
                return Err(ErreurRapprochement::LigneComptableEnDouble(*id));
            }
            let ligne = self
                .comptables
                .get(id)
                .ok_or(ErreurRapprochement::LigneComptableInconnue(*id))?;
            let residuel = self
                .residuel_comptable(*id)
                .ok_or(ErreurRapprochement::LigneComptableInconnue(*id))?;
            match controler_lien(ligne.montant, residuel, *montant) {
                Lien::Admis => {}
                Lien::MontantInvalide => {
                    return Err(ErreurRapprochement::ComptableMontantInvalide(*id));
                }
                Lien::Soldee => return Err(ErreurRapprochement::ComptableDejaPointee(*id)),
                Lien::Depasse => {
                    return Err(ErreurRapprochement::ComptableResiduelDepasse(*id));
                }
            }
            total_comptable = ajouter(total_comptable, *montant)?;
            liens_comptables.insert(*id, *montant);
        }
        if total_releve != total_comptable {
            return Err(ErreurRapprochement::Desequilibre {
                releve: total_releve,
                comptable: total_comptable,
            });
        }
        for id in liens_releve.keys() {
            self.index_releve.entry(*id).or_default().push(rang);
        }
        for id in liens_comptables.keys() {
            self.index_comptables.entry(*id).or_default().push(rang);
        }
        self.dernier_rang = rang;
        Ok(self.pointages.entry(rang).or_insert(Pointage {
            rang,
            date,
            releve: liens_releve,
            comptables: liens_comptables,
            montant: total_releve,
        }))
    }

    fn inscrire_rupture(
        &mut self,
        rang: u64,
        pointage: u64,
        date: Date,
    ) -> Result<&Rupture, ErreurRapprochement> {
        if !self.pointages.contains_key(&pointage) {
            return Err(ErreurRapprochement::PointageInconnu(pointage));
        }
        if self.ruptures.contains_key(&pointage) {
            return Err(ErreurRapprochement::DejaRompu(pointage));
        }
        self.dernier_rang = rang;
        Ok(self.ruptures.entry(pointage).or_insert(Rupture {
            rang,
            pointage,
            date,
        }))
    }
}

/// Issue du contrôle d'un lien.
enum Lien {
    Admis,
    MontantInvalide,
    Soldee,
    Depasse,
}

/// Contrôle d'un lien de montant `montant` sur une ligne de montant `ligne` et de résiduel
/// `residuel` (nul ou du signe de la ligne) : ligne non nulle et non soldée, lien non nul, du
/// signe de la ligne, au plus le résiduel.
fn controler_lien(ligne: Decimal, residuel: Decimal, montant: Decimal) -> Lien {
    if ligne.is_zero() {
        Lien::MontantInvalide
    } else if residuel.is_zero() {
        Lien::Soldee
    } else if montant.is_zero() || montant.is_sign_negative() != ligne.is_sign_negative() {
        Lien::MontantInvalide
    } else if montant.abs() > residuel.abs() {
        Lien::Depasse
    } else {
        Lien::Admis
    }
}

/// Addition contrôlée : erreur au lieu d'une panique en cas de dépassement.
fn ajouter(a: Decimal, b: Decimal) -> Result<Decimal, ErreurRapprochement> {
    a.checked_add(b).ok_or(ErreurRapprochement::Depassement)
}

#[cfg(test)]
mod tests;
