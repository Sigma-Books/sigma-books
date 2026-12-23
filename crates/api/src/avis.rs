//! Avis de virement : sens, proposition de rapprochement avec un relevé et mouvement provisoire
//! (L4, PR 12b-1 ; spec §9.3 ; ADR 0040 point 1, couche 3 ; règle absolue 6).
//!
//! Ce module est **pur** : il ne lit ni la base, ni l'horloge, ni le réseau. Ce que le code décide,
//! jamais le modèle : le **sens** (émis ou reçu), le **tiers**, le **compte** et le **journal**, la
//! **proposition** de rapprochement. Le modèle ne fournit que les données lues sur le document,
//! validées avant.
//!
//! # Ce que dit la spec (§9.3), rien de plus
//! - « Avis de virement + ligne de relevé : une seule écriture de trésorerie ; l'avis devient pièce
//!   complémentaire » : si une ligne de relevé **déjà importée** semble décrire le même mouvement,
//!   **aucune écriture** n'est proposée et le rapprochement est une **proposition** de couche 3
//!   (`doublon_piece`, ADR 0040) ; le lien n'existe qu'après **décision humaine** (plan L4 `:58` et
//!   C3 `:196`, décisions = PR 10b) : tant qu'elle manque, l'avis reste une pièce sans lien.
//! - « Avis de virement reçu avant le relevé : mouvement provisoire ; confirmé au rapprochement avec
//!   le relevé, sans nouvelle écriture » : sans ligne, un **brouillon** d'origine `ia`, alerte
//!   [`ALERTE_MOUVEMENT_PROVISOIRE`], niveau `faible` (jamais éligible à la validation par lot), sur le
//!   compte de trésorerie du dossier ([`mouvement_provisoire`]). Ce n'est **pas** un mouvement
//!   bancaire : c'est une proposition que le cabinet valide, corrige ou supprime (règle absolue 6).
//!
//! # Choix Sigma (la spec ne les chiffre pas ; le §9.4 vaut pour mouvement ↔ engagement)
//! - **Critère avis ↔ ligne** : même montant exact (décimal), signe attendu (une sortie pour un
//!   virement émis), date de la ligne à `± fenêtre` jours de celle de l'avis. Ni OCA ni Tryton n'ont ce
//!   critère : leurs règles apparient un relevé à une **facture** (voir plus bas).
//! - **Fenêtre** : 30 jours par défaut ([`FENETRE_PAR_DEFAUT_JOURS`]), réglable par dossier
//!   (`parametre_ia_dossier.rapprochement_fenetre_jours`, **aucune route d'écriture avant la PR 17**).
//! - **Force** de la proposition ([`Force`], sans prétendre aux niveaux du §9.4 : une ligne de relevé n'a
//!   pas de tiers) : `avis_reference` si la référence de l'avis, **d'au moins
//!   [`REFERENCE_MIN_PAR_DEFAUT`] caractères normalisés** (réglable : `rapprochement_reference_min`),
//!   figure dans une seule des lignes candidates ; `avis_montant_date` sinon (une référence courte se
//!   retrouve par hasard dans un libellé). Plusieurs candidates sans preuve : toutes sont proposées au
//!   niveau `avis_montant_date`, l'humain tranche.
//! - **Tiers et sens** : le bénéficiaire reconnu comme **fournisseur** fait un virement émis, le donneur
//!   d'ordre reconnu comme **client** un virement reçu ; reconnaissance exacte et unique
//!   ([`crate::imputation::reconnaissance::reconnaitre`]) ; les deux, ou aucun : traitement manuel.
//!
//! # Références ouvertes (2026-12-22)
//! - OCA `account_reconcile_oca/models/account_bank_statement_line.py:980-1059` : rapprochement d'une
//!   ligne de relevé et d'une **facture** quand la référence de la ligne figure dans celle de la
//!   facture (sens inverse du nôtre), de même signe, candidat **unique** (`HAVING COUNT(*) = 1`,
//!   `:1059`) : repris (référence, signe, unicité) ; ni montant ni date dans ce critère ;
//! - Tryton `account_statement_rule/account.py:473-523` (`_get_invoice`) : candidat retenu seulement
//!   s'il est **unique** (`len(invoices) == 1`, `:521`), signe contrôlé ; relevé ↔ facture : repris
//!   (unicité, signe) ;
//! - Tryton `account_payment_clearing/payment.py:297-299` (compte d'attente de règlement utilisé
//!   **seulement si** le journal en configure un) et Odoo `account/models/account_payment.py:623-627`
//!   (compte « paiements en cours » issu de la méthode de paiement) : un règlement connu avant le
//!   relevé passe par un compte **intermédiaire** quand il est configuré. **Écart conditionnel** : la
//!   spec §9.3 ne mentionne aucun compte intermédiaire, elle dit « sans nouvelle écriture » ; le
//!   mouvement provisoire porte donc directement sur le compte de trésorerie désigné par le dossier
//!   (aucun numéro en dur : règle absolue 9).

use compta_core::{
    CodeJournal, DeviseTenue, EcritureBrouillon, EcritureEquilibree, IdTiers, Ligne, Montant,
    NumeroCompte, Sens, TexteCourt, normaliser_numero,
};
use rust_decimal::Decimal;
use time::Date;
use uuid::Uuid;

use crate::base::brouillard::LigneStockee;
use crate::doublon::{COUCHE_AVIS_RELEVE, DoublonPropose, PROPOSITION_LIEN};

/// Alerte du brouillon d'un avis de virement reçu avant sa ligne de relevé (L4, plan « Ce que l'IA
/// lit et écrit »).
pub const ALERTE_MOUVEMENT_PROVISOIRE: &str = "mouvement_provisoire";

/// Raison du niveau de confiance du mouvement provisoire.
pub const RAISON_MOUVEMENT_PROVISOIRE: &str = "mouvement_provisoire";

/// Fenêtre par défaut du rapprochement, en jours. **Choix Sigma** : la spec ne donne « ± 30 jours »
/// que pour le rapprochement mouvement ↔ engagement (§9.4).
pub const FENETRE_PAR_DEFAUT_JOURS: u32 = 30;

/// Longueur minimale par défaut, en caractères après normalisation, d'une référence d'avis pour
/// qu'elle serve de preuve. **Choix Sigma** (réglable : `rapprochement_reference_min`).
pub const REFERENCE_MIN_PAR_DEFAUT: usize = 6;

/// Libellé du mouvement provisoire quand l'avis ne porte pas de référence.
const LIBELLE_SANS_REFERENCE: &str = "Avis de virement";

/// Nombre maximal de caractères de la référence reprise dans le libellé du brouillon (le libellé est
/// borné à 200 caractères par la table).
const REFERENCE_LIBELLE_MAX: usize = 120;

/// Sens d'un avis de virement, **décidé par le code** d'après les tiers du dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensAvis {
    /// Sortie d'argent : le bénéficiaire est un fournisseur du dossier.
    Emis,
    /// Entrée d'argent : le donneur d'ordre est un client du dossier.
    Recu,
}

impl SensAvis {
    /// Code stocké (`avis_virement.sens`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Emis => "emis",
            Self::Recu => "recu",
        }
    }

    /// Genre de tiers de la contrepartie.
    #[must_use]
    pub const fn genre_tiers(self) -> &'static str {
        match self {
            Self::Emis => "fournisseur",
            Self::Recu => "client",
        }
    }

    /// Montant d'une ligne de relevé de ce mouvement : positif pour une entrée d'argent, négatif
    /// pour une sortie (ADR 0034 point 5).
    #[must_use]
    pub fn montant_releve(self, montant: Decimal) -> Decimal {
        match self {
            Self::Emis => -montant,
            Self::Recu => montant,
        }
    }
}

/// Résultat de la reconnaissance du sens et du tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sens2 {
    /// Un seul des deux côtés est un tiers connu du bon genre.
    Decide(SensAvis, Uuid),
    /// Ni l'un ni l'autre : tiers inconnu.
    Inconnu,
    /// Les deux côtés sont reconnus : sens indéterminé.
    Ambigu,
}

/// Sens et tiers d'après la reconnaissance du bénéficiaire (comme **fournisseur**) et du donneur
/// d'ordre (comme **client**).
#[must_use]
pub fn sens_et_tiers(fournisseur: Option<Uuid>, client: Option<Uuid>) -> Sens2 {
    match (fournisseur, client) {
        (Some(t), None) => Sens2::Decide(SensAvis::Emis, t),
        (None, Some(t)) => Sens2::Decide(SensAvis::Recu, t),
        (None, None) => Sens2::Inconnu,
        (Some(_), Some(_)) => Sens2::Ambigu,
    }
}

/// Ligne de relevé importée, candidate à l'appariement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneCandidate {
    /// Identifiant de la ligne.
    pub id: Uuid,
    /// Date de la ligne.
    pub date: Date,
    /// Montant signé (positif : entrée d'argent).
    pub montant: Decimal,
    /// Libellé du relevé (donnée non fiable, jamais interprétée).
    pub libelle: String,
    /// Référence du relevé, si elle existe.
    pub reference: Option<String>,
    /// Pièce du relevé dont la ligne est issue (le doublon proposé est une paire de pièces).
    pub piece_releve: Uuid,
}

/// Force de la proposition avis ↔ relevé. Ce ne sont **pas** les niveaux du §9.4 (mouvement ↔
/// engagement) : le code stocké est le `motif` de la proposition de couche 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Force {
    /// La référence de l'avis, assez longue, figure dans le libellé ou la référence d'une seule ligne.
    Reference,
    /// Même montant, même sens, date dans la fenêtre, sans preuve par la référence.
    MontantDate,
}

impl Force {
    /// Code stocké (`doublon_piece.motif`, `avis_virement.force_rapprochement`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Reference => "avis_reference",
            Self::MontantDate => "avis_montant_date",
        }
    }

    /// Valeur de la colonne `avis_virement.force_rapprochement`.
    #[must_use]
    pub const fn colonne(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::MontantDate => "montant_date",
        }
    }
}

/// Issue de la recherche de lignes de relevé pour un avis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Appariement {
    /// Aucune ligne ne décrit ce mouvement : mouvement provisoire.
    Aucun,
    /// Une ou plusieurs lignes à proposer, toutes à la même force.
    Lignes(Force, Vec<Uuid>),
}

/// Données de l'avis utiles à l'appariement.
#[derive(Debug, Clone, Copy)]
pub struct AvisAApparier<'a> {
    /// Sens décidé par le code.
    pub sens: SensAvis,
    /// Montant positif lu sur l'avis.
    pub montant: Decimal,
    /// Date de l'avis.
    pub date: Date,
    /// Référence lue sur l'avis, si elle existe.
    pub reference: Option<&'a str>,
}

fn ecart_jours(a: Date, b: Date) -> i64 {
    (a - b).whole_days().abs()
}

fn contient_la_reference(reference_normalisee: &str, candidate: &LigneCandidate) -> bool {
    if reference_normalisee.is_empty() {
        return false;
    }
    normaliser_numero(&candidate.libelle).contains(reference_normalisee)
        || candidate
            .reference
            .as_deref()
            .is_some_and(|r| normaliser_numero(r).contains(reference_normalisee))
}

/// Cherche, parmi les lignes de relevé candidates, celles qui peuvent décrire le même mouvement que
/// l'avis (montant signé exact, date dans la fenêtre). La force est [`Force::Reference`] quand la
/// référence de l'avis (au moins `reference_min` caractères normalisés) figure dans **une seule**
/// ligne (unicité : OCA `:1059`, Tryton `:521`) ; sinon [`Force::MontantDate`] avec **toutes** les
/// lignes retenues : le code ne choisit jamais entre elles. Ordre des candidates sans effet.
#[must_use]
pub fn apparier(
    avis: &AvisAApparier<'_>,
    candidates: &[LigneCandidate],
    fenetre_jours: u32,
    reference_min: usize,
) -> Appariement {
    let attendu = avis.sens.montant_releve(avis.montant);
    let fenetre = i64::from(fenetre_jours);
    let retenues: Vec<&LigneCandidate> = candidates
        .iter()
        .filter(|c| c.montant == attendu && ecart_jours(c.date, avis.date) <= fenetre)
        .collect();
    if retenues.is_empty() {
        return Appariement::Aucun;
    }
    let reference = avis.reference.map_or_else(String::new, normaliser_numero);
    if reference.chars().count() >= reference_min.max(1) {
        let prouvees: Vec<&&LigneCandidate> = retenues
            .iter()
            .filter(|c| contient_la_reference(&reference, c))
            .collect();
        if let [une] = prouvees.as_slice() {
            return Appariement::Lignes(Force::Reference, vec![une.id]);
        }
    }
    let mut ids: Vec<Uuid> = retenues.iter().map(|c| c.id).collect();
    ids.sort();
    Appariement::Lignes(Force::MontantDate, ids)
}

/// Montant (strictement positif) et date lus d'un avis, ou `None` : la pièce passe en traitement
/// manuel (`donnees_incompletes`). Appelée par l'étape `proposition` **et** par le harnais
/// d'évaluation (`evals-ia`), qui ne recopie donc pas cette garde.
#[must_use]
pub fn montant_et_date_lus(avis: &ia::schema::AvisVirement) -> Option<(Decimal, Date)> {
    let montant = avis
        .montant
        .valeur()
        .map(ia::valeurs::AvecDecimal::decimal)?;
    let date = avis.date.valeur().map(ia::valeurs::DateIso::date)?;
    (montant > Decimal::ZERO).then_some((montant, date))
}

/// Propositions de lien de la couche 3 pour un avis dont `apparier` a retenu `lignes` : **une par
/// pièce de relevé distincte** (paire en ordre canonique), de motif la force de l'appariement.
/// Appelée par l'étape `proposition` **et** par le harnais d'évaluation.
#[must_use]
pub fn liens_proposes(
    piece_avis: Uuid,
    candidates: &[LigneCandidate],
    lignes: &[Uuid],
    force: Force,
) -> Vec<DoublonPropose> {
    let mut pieces: Vec<Uuid> = candidates
        .iter()
        .filter(|c| lignes.contains(&c.id))
        .map(|c| c.piece_releve)
        .collect();
    pieces.sort();
    pieces.dedup();
    pieces
        .into_iter()
        .map(|p| {
            DoublonPropose::paire(
                piece_avis,
                p,
                COUCHE_AVIS_RELEVE,
                force.code(),
                PROPOSITION_LIEN,
            )
        })
        .collect()
}

/// Ce qui manque pour écrire le mouvement provisoire : le code ne l'invente jamais.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusMouvement {
    /// Compte, journal, libellé ou montant refusé par `compta-core` (échelle, compte mal formé).
    Proposition,
}

/// Brouillon du mouvement provisoire, prêt à écrire : lignes, libellé, alertes et raisons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouvementProvisoire {
    /// Journal de trésorerie (code).
    pub journal: CodeJournal,
    /// Libellé (au plus 200 caractères, sans caractère de contrôle).
    pub libelle: String,
    /// Lignes stockées, dans l'ordre.
    pub lignes: Vec<LigneStockee>,
}

/// Libellé du mouvement provisoire : constante, plus la référence de l'avis (texte non fiable, nettoyé
/// des caractères de contrôle et borné).
#[must_use]
pub fn libelle(reference: Option<&str>) -> String {
    let ref_propre: String = reference.map_or_else(String::new, |r| {
        r.chars()
            .filter(|c| !c.is_control())
            .take(REFERENCE_LIBELLE_MAX)
            .collect::<String>()
    });
    let ref_propre = ref_propre.trim();
    if ref_propre.is_empty() {
        LIBELLE_SANS_REFERENCE.to_owned()
    } else {
        format!("{LIBELLE_SANS_REFERENCE} {ref_propre}")
    }
}

/// Écriture du mouvement provisoire, **équilibrée par le type** (règle absolue 4) : pour un virement
/// émis, débit du compte collectif du fournisseur (ligne de tiers) et crédit du compte de trésorerie ;
/// pour un virement reçu, débit du compte de trésorerie et crédit du compte collectif du client. Les
/// numéros de compte viennent du dossier (compte de trésorerie, compte collectif du tiers), jamais du
/// code (règle absolue 9).
///
/// # Errors
/// [`RefusMouvement::Proposition`] : numéro, journal, libellé ou montant refusé par `compta-core`.
#[allow(clippy::too_many_arguments)] // Une écriture de deux lignes : chaque donnée a son rôle.
pub fn mouvement_provisoire(
    sens: SensAvis,
    montant: Decimal,
    date: Date,
    reference: Option<&str>,
    compte_tresorerie: &str,
    journal: &str,
    compte_tiers: &str,
    tiers: Uuid,
    tenue: &DeviseTenue,
) -> Result<MouvementProvisoire, RefusMouvement> {
    let montant = Montant::parse_tenue(&montant.to_string(), tenue)
        .map_err(|_| RefusMouvement::Proposition)?;
    let journal = CodeJournal::parse(journal).map_err(|_| RefusMouvement::Proposition)?;
    let libelle = libelle(reference);
    let texte = TexteCourt::parse(&libelle).map_err(|_| RefusMouvement::Proposition)?;
    let tresorerie =
        NumeroCompte::parse(compte_tresorerie).map_err(|_| RefusMouvement::Proposition)?;
    let collectif = NumeroCompte::parse(compte_tiers).map_err(|_| RefusMouvement::Proposition)?;
    let id_tiers = IdTiers::parse(&tiers.to_string()).map_err(|_| RefusMouvement::Proposition)?;
    let (sens_tiers, sens_tresorerie) = match sens {
        SensAvis::Emis => (Sens::Debit, Sens::Credit),
        SensAvis::Recu => (Sens::Credit, Sens::Debit),
    };
    let ligne_tiers = Ligne::en_devise_tenue(collectif, sens_tiers, montant, tenue)
        .map_err(|_| RefusMouvement::Proposition)?
        .avec_tiers(id_tiers);
    let ligne_tresorerie = Ligne::en_devise_tenue(tresorerie, sens_tresorerie, montant, tenue)
        .map_err(|_| RefusMouvement::Proposition)?;
    let mut brouillon = EcritureBrouillon::nouvelle(journal.clone(), date, texte);
    brouillon.ajouter_ligne(ligne_tiers);
    brouillon.ajouter_ligne(ligne_tresorerie);
    let equilibree: EcritureEquilibree = brouillon
        .valider_equilibre()
        .map_err(|_| RefusMouvement::Proposition)?;
    let lignes = equilibree
        .lignes()
        .iter()
        .map(LigneStockee::depuis)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RefusMouvement::Proposition)?;
    Ok(MouvementProvisoire {
        journal,
        libelle,
        lignes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use compta_core::Devise;

    fn jour(j: u8) -> Date {
        Date::from_calendar_date(2026, time::Month::December, j).unwrap()
    }

    fn d(n: i64) -> Decimal {
        Decimal::from(n)
    }

    fn ligne(n: u128, j: u8, montant: i64, libelle: &str) -> LigneCandidate {
        LigneCandidate {
            id: Uuid::from_u128(n),
            date: jour(j),
            montant: d(montant),
            libelle: libelle.to_owned(),
            reference: None,
            piece_releve: Uuid::from_u128(1000 + n),
        }
    }

    fn avis(sens: SensAvis, reference: Option<&str>) -> AvisAApparier<'_> {
        AvisAApparier {
            sens,
            montant: d(50_000),
            date: jour(10),
            reference,
        }
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    const MIN: usize = REFERENCE_MIN_PAR_DEFAUT;

    fn tenue() -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("XOF").unwrap(), 0).unwrap()
    }

    fn avis_lu(montant: &str, date: &str) -> ia::schema::AvisVirement {
        serde_json::from_str(&format!(
            r#"{{"version":1,"type_document":"avis_virement","montant":"{montant}","date":"{date}"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn le_montant_et_la_date_doivent_etre_lus_et_le_montant_positif() {
        assert_eq!(
            montant_et_date_lus(&avis_lu("50000", "2026-12-10")),
            Some((d(50_000), jour(10)))
        );
        assert_eq!(montant_et_date_lus(&avis_lu("0", "2026-12-10")), None);
        let sans_montant: ia::schema::AvisVirement = serde_json::from_str(
            r#"{"version":1,"type_document":"avis_virement","date":"2026-12-10"}"#,
        )
        .unwrap();
        assert_eq!(montant_et_date_lus(&sans_montant), None);
    }

    #[test]
    fn un_lien_par_piece_de_releve_en_ordre_canonique() {
        // Deux lignes de la même pièce de relevé, une d'une autre : deux paires, pas trois.
        let mut c = vec![
            ligne(1, 10, 50_000, "A"),
            ligne(2, 10, 50_000, "B"),
            ligne(3, 10, 50_000, "C"),
        ];
        c[1].piece_releve = c[0].piece_releve;
        let avis_piece = id(7);
        let liens = liens_proposes(avis_piece, &c, &[id(1), id(2), id(3)], Force::MontantDate);
        assert_eq!(liens.len(), 2);
        assert!(liens.iter().all(|l| l.piece_a < l.piece_b
            && l.couche == COUCHE_AVIS_RELEVE
            && l.motif == "avis_montant_date"
            && l.proposition == PROPOSITION_LIEN));
        // Ligne non retenue : aucune paire.
        assert_eq!(
            liens_proposes(avis_piece, &c, &[], Force::Reference),
            vec![]
        );
    }

    #[test]
    fn le_sens_vient_du_tiers_reconnu() {
        let t = Uuid::from_u128(7);
        assert_eq!(
            sens_et_tiers(Some(t), None),
            Sens2::Decide(SensAvis::Emis, t)
        );
        assert_eq!(
            sens_et_tiers(None, Some(t)),
            Sens2::Decide(SensAvis::Recu, t)
        );
        assert_eq!(sens_et_tiers(None, None), Sens2::Inconnu);
        assert_eq!(sens_et_tiers(Some(t), Some(t)), Sens2::Ambigu);
    }

    #[test]
    fn un_virement_emis_attend_une_sortie_et_un_recu_une_entree() {
        assert_eq!(SensAvis::Emis.montant_releve(d(5)), d(-5));
        assert_eq!(SensAvis::Recu.montant_releve(d(5)), d(5));
    }

    #[test]
    fn sans_ligne_au_meme_montant_et_au_meme_sens_aucun_appariement() {
        let a = avis(SensAvis::Emis, None);
        // Même montant mais entrée d'argent : ce n'est pas le même mouvement.
        let c = [ligne(1, 10, 50_000, "VIR")];
        assert_eq!(apparier(&a, &c, 30, MIN), Appariement::Aucun);
        // Bon sens, autre montant.
        let c = [ligne(1, 10, -49_999, "VIR")];
        assert_eq!(apparier(&a, &c, 30, MIN), Appariement::Aucun);
        assert_eq!(apparier(&a, &[], 30, MIN), Appariement::Aucun);
    }

    #[test]
    fn une_ligne_unique_sans_preuve_est_proposee_au_montant_et_a_la_date() {
        let a = avis(SensAvis::Emis, None);
        let c = [ligne(1, 12, -50_000, "VIR EMIS")];
        assert_eq!(
            apparier(&a, &c, 30, MIN),
            Appariement::Lignes(Force::MontantDate, vec![id(1)])
        );
    }

    #[test]
    fn la_fenetre_est_bornee_au_jour_pres() {
        let a = avis(SensAvis::Recu, None);
        let c = [ligne(1, 31, 50_000, "x")]; // 21 jours après le 10
        assert_eq!(
            apparier(&a, &c, 21, MIN),
            Appariement::Lignes(Force::MontantDate, vec![id(1)])
        );
        assert_eq!(apparier(&a, &c, 20, MIN), Appariement::Aucun);
        // Avant la date de l'avis aussi.
        let c = [ligne(1, 1, 50_000, "x")]; // 9 jours avant
        assert_eq!(
            apparier(&a, &c, 9, MIN),
            Appariement::Lignes(Force::MontantDate, vec![id(1)])
        );
        assert_eq!(apparier(&a, &c, 8, MIN), Appariement::Aucun);
    }

    #[test]
    fn une_reference_assez_longue_dans_le_libelle_prouve_sans_casse_ni_separateurs() {
        let a = avis(SensAvis::Emis, Some("fa-2026/0042"));
        let c = [ligne(1, 10, -50_000, "VIR SEPA REF FA 2026 0042 ALPHA")];
        assert_eq!(
            apparier(&a, &c, 30, MIN),
            Appariement::Lignes(Force::Reference, vec![id(1)])
        );
    }

    #[test]
    fn la_reference_departage_deux_lignes_identiques() {
        let a = avis(SensAvis::Emis, Some("REF-0009"));
        let c = [
            ligne(1, 10, -50_000, "VIR AUTRE"),
            ligne(2, 11, -50_000, "VIR REF0009"),
        ];
        assert_eq!(
            apparier(&a, &c, 30, MIN),
            Appariement::Lignes(Force::Reference, vec![id(2)])
        );
    }

    #[test]
    fn une_reference_courte_ne_prouve_jamais_meme_si_elle_n_est_que_dans_une_ligne() {
        let a = avis(SensAvis::Emis, Some("REF9"));
        let c = [
            ligne(1, 10, -50_000, "VIR AUTRE"),
            ligne(2, 11, -50_000, "VIR REF9"),
        ];
        // Les deux lignes sont proposées, au niveau le plus faible : le code ne choisit pas.
        assert_eq!(
            apparier(&a, &c, 30, MIN),
            Appariement::Lignes(Force::MontantDate, vec![id(1), id(2)])
        );
        // Réglée à 4 caractères, la même référence prouve.
        assert_eq!(
            apparier(&a, &c, 30, 4),
            Appariement::Lignes(Force::Reference, vec![id(2)])
        );
    }

    #[test]
    fn deux_lignes_sans_preuve_discriminante_sont_toutes_proposees_sans_ordre() {
        let a = avis(SensAvis::Emis, None);
        let c = [ligne(2, 11, -50_000, "B"), ligne(1, 10, -50_000, "A")];
        let attendu = Appariement::Lignes(Force::MontantDate, vec![id(1), id(2)]);
        assert_eq!(apparier(&a, &c, 30, MIN), attendu);
        let inverse = [c[1].clone(), c[0].clone()];
        assert_eq!(apparier(&a, &inverse, 30, MIN), attendu);
        // Deux lignes qui citent la référence : aucune preuve, les deux sont proposées.
        let a = avis(SensAvis::Emis, Some("REF-0009"));
        let c = [
            ligne(1, 10, -50_000, "VIR REF0009"),
            ligne(2, 11, -50_000, "REF0009 bis"),
        ];
        assert_eq!(
            apparier(&a, &c, 30, MIN),
            Appariement::Lignes(Force::MontantDate, vec![id(1), id(2)])
        );
    }

    #[test]
    fn la_reference_cherchee_aussi_dans_la_reference_de_la_ligne() {
        let a = avis(SensAvis::Recu, Some("ABC12345"));
        let mut l = ligne(1, 10, 50_000, "x");
        l.reference = Some("abc-12345".to_owned());
        assert_eq!(
            apparier(&a, &[l], 30, MIN),
            Appariement::Lignes(Force::Reference, vec![id(1)])
        );
    }

    #[test]
    fn une_reference_vide_apres_normalisation_ne_prouve_jamais() {
        let a = avis(SensAvis::Recu, Some(" -/ "));
        let c = [ligne(1, 10, 50_000, "libellé")];
        assert_eq!(
            apparier(&a, &c, 30, 1),
            Appariement::Lignes(Force::MontantDate, vec![id(1)])
        );
    }

    #[test]
    fn le_libelle_est_borne_et_sans_caractere_de_controle() {
        assert_eq!(libelle(None), "Avis de virement");
        assert_eq!(libelle(Some("  \n ")), "Avis de virement");
        assert_eq!(libelle(Some("FA\n001")), "Avis de virement FA001");
        let long = "x".repeat(500);
        let l = libelle(Some(&long));
        assert!(l.chars().count() <= 200, "{}", l.chars().count());
        assert!(TexteCourt::parse(&l).is_ok());
    }

    #[test]
    fn un_virement_emis_debite_le_fournisseur_et_credite_la_tresorerie() {
        let t = Uuid::from_u128(9);
        let m = mouvement_provisoire(
            SensAvis::Emis,
            d(50_000),
            jour(10),
            Some("FA1"),
            "5210-A",
            "BQ1",
            "4010-F1",
            t,
            &tenue(),
        )
        .unwrap();
        assert_eq!(m.journal.as_str(), "BQ1");
        assert_eq!(m.libelle, "Avis de virement FA1");
        assert_eq!(m.lignes.len(), 2);
        let tiers = m.lignes.iter().find(|l| l.tiers.is_some()).unwrap();
        assert_eq!(
            (tiers.compte.as_str(), tiers.sens, tiers.montant.as_str()),
            ("4010-F1", "debit", "50000")
        );
        assert_eq!(tiers.tiers, Some(t));
        let banque = m.lignes.iter().find(|l| l.tiers.is_none()).unwrap();
        assert_eq!((banque.compte.as_str(), banque.sens), ("5210-A", "credit"));
    }

    #[test]
    fn un_virement_recu_debite_la_tresorerie_et_credite_le_client() {
        let m = mouvement_provisoire(
            SensAvis::Recu,
            d(1_000),
            jour(1),
            None,
            "5210-A",
            "BQ1",
            "4110-C1",
            Uuid::from_u128(1),
            &tenue(),
        )
        .unwrap();
        let banque = m.lignes.iter().find(|l| l.tiers.is_none()).unwrap();
        assert_eq!(banque.sens, "debit");
        let tiers = m.lignes.iter().find(|l| l.tiers.is_some()).unwrap();
        assert_eq!(tiers.sens, "credit");
    }

    #[test]
    fn un_compte_ou_un_montant_invalide_est_refuse_sans_ecriture() {
        let essai = |montant: Decimal, compte: &str, journal: &str| {
            mouvement_provisoire(
                SensAvis::Emis,
                montant,
                jour(10),
                None,
                compte,
                journal,
                "4010-F1",
                Uuid::from_u128(9),
                &tenue(),
            )
        };
        assert!(essai(d(0), "5210-A", "BQ1").is_err());
        assert!(essai(d(5), "", "BQ1").is_err());
        assert!(essai(d(5), "5210-A", "bq 1").is_err());
        // Échelle de la devise de tenue : XOF sans décimale.
        assert!(essai(Decimal::new(55, 1), "5210-A", "BQ1").is_err());
    }
}
