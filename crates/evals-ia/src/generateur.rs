//! Générateur **déterministe** de factures et d'avoirs factices avec vérité terrain exacte
//! (ADR 0043 point 1). Même graine et même index : même document, sur toute machine.
//!
//! # Ce qui est inventé, ce qui est lu
//! - Inventé : noms de tiers, identifiants (`SYNTH-nnnnnn`, jamais un format réel), numéros,
//!   dates (de 2026-01-01 à +179 jours), quantités et prix. Chaque nom porte le mot `SYNTH` et
//!   chaque identifiant le préfixe `SYNTH-` : le contrôle des cassettes s'appuie dessus (IA16).
//! - Lu des données du dépôt, **jamais écrit ici** (règle absolue 9) : l'écriture type du
//!   document, les troncs et les comptes du plan, les taux du paquet du pays, la devise.
//!   La désignation d'une ligne est l'**intitulé officiel** du tronc imputé (fait du plan, déjà
//!   dans `comptes.toml` avec sa source) : le bon compte se déduit donc du libellé, comme le fait
//!   un comptable ; ce n'est pas un jeu de devinettes.
//!
//! Montants : `Decimal` exact, jamais un flottant ; TVA par taux arrondie au document
//! (`DeviseTenue::arrondir`, même règle que le constructeur de `compta-core`) ; invariant
//! `HT + TVA = TTC` exact.

use std::collections::BTreeMap;

use api::imputation::candidats::{comptes_imputables, premier_compte_sous, types_du_document};
use compta_core::{CodeJournal, Compte, NumeroCompte, Sens};
use ia::{ImagePng, TypeDocument};
use rust_decimal::Decimal;
use syscohada::CategorieLigne;
use time::{Date, Duration, Month};

use crate::alea::Alea;
use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::rendu::png_page;

/// Version du générateur : à incrémenter à toute modification des tirages (cassettes périmées).
pub const VERSION_GENERATEUR: u32 = 1;
/// Nombre de tiers distincts du jeu (le plan exige au moins 20 : `docs/lots/L4.md`, « Évaluations »).
pub const NOMBRE_TIERS: usize = 24;
/// Lignes de texte par page (choix Sigma : un document de trois lignes ou plus tient sur deux pages).
pub const LIGNES_PAR_PAGE: usize = 16;

const MOTS_A: [&str; 6] = ["Alpha", "Bravo", "Cobalt", "Delta", "Ecume", "Fjord"];
const MOTS_B: [&str; 4] = ["Atelier", "Comptoir", "Maison", "Societe"];
const TYPES: [TypeDocument; 4] = [
    TypeDocument::FactureAchat,
    TypeDocument::FactureVente,
    TypeDocument::AvoirAchat,
    TypeDocument::AvoirVente,
];

/// Ligne vraie d'un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneVraie {
    /// Désignation imprimée (intitulé officiel du tronc).
    pub designation: String,
    /// Quantité.
    pub quantite: Decimal,
    /// Prix unitaire hors taxes.
    pub prix_unitaire: Decimal,
    /// Montant hors taxes de la ligne.
    pub montant_ht: Decimal,
    /// Taux de TVA en pourcent ; `None` : ligne sans TVA.
    pub taux: Option<Decimal>,
    /// Tronc que l'imputation doit retrouver (mesure « au tronc », spec §22.2, plan C7).
    pub tronc: NumeroCompte,
    /// Un compte du plan sous ce tronc (celui que répond un modèle parfait).
    pub compte: NumeroCompte,
}

/// Vérité terrain : tout ce que le harnais compare, produit **en même temps** que le document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verite {
    /// Type du document.
    pub type_document: TypeDocument,
    /// Numéro.
    pub numero: String,
    /// Numéro de la facture d'origine (avoir seulement).
    pub facture_origine: Option<String>,
    /// Date.
    pub date: Date,
    /// Échéance.
    pub echeance: Date,
    /// Nom de l'émetteur.
    pub emetteur: String,
    /// Identifiant de l'émetteur.
    pub identifiant_emetteur: String,
    /// Nom du destinataire.
    pub destinataire: String,
    /// Nom du tiers du dossier (fournisseur ou client).
    pub contrepartie: String,
    /// Rang du tiers dans le pool de [`NOMBRE_TIERS`].
    pub rang_tiers: usize,
    /// Compte collectif du tiers (d'après l'écriture type).
    pub compte_tiers: NumeroCompte,
    /// Sens attendu de la ligne du tiers (d'après la ligne de tiers de l'écriture type : crédit
    /// pour une facture d'achat ou un avoir de vente, débit pour les deux autres). Les lignes
    /// d'imputation sont au sens opposé.
    pub sens_tiers: Sens,
    /// Lignes.
    pub lignes: Vec<LigneVraie>,
    /// Total hors taxes.
    pub total_ht: Decimal,
    /// TVA par taux : (taux, montant), par taux croissant.
    pub tva: Vec<(Decimal, Decimal)>,
    /// Total toutes taxes comprises.
    pub total_ttc: Decimal,
    /// Devise.
    pub devise: String,
    /// Code de l'écriture type visée.
    pub type_ecriture: String,
    /// Journal attendu.
    pub journal: CodeJournal,
}

impl Verite {
    /// Achat (émetteur = tiers) ou vente (émetteur = le dossier).
    #[must_use]
    pub const fn est_achat(&self) -> bool {
        matches!(
            self.type_document,
            TypeDocument::FactureAchat | TypeDocument::AvoirAchat
        )
    }
}

/// Document synthétique : vérité terrain et texte des pages.
#[derive(Debug, Clone)]
pub struct DocumentSynthetique {
    /// Index dans le jeu.
    pub index: u64,
    /// Graine du jeu.
    pub graine: u64,
    /// Vérité terrain.
    pub verite: Verite,
    /// Texte imprimé, page par page.
    pub pages: Vec<Vec<String>>,
}

impl DocumentSynthetique {
    /// Pages rendues en PNG. `bruit_pour_mille` : part des pixels inversés (dégradation
    /// contrôlée, tirée de la graine du document : reproductible).
    ///
    /// # Errors
    /// [`ErreurEvals::Requete`] si une page n'est pas un PNG valide (ne se produit pas).
    pub fn images(&self, bruit_pour_mille: u16) -> Result<Vec<ImagePng>, ErreurEvals> {
        rendre(&self.pages, self.graine, self.index, bruit_pour_mille)
    }

    /// Même document **modifié** : `f` change la vérité, les totaux sont recalculés (échelle de la
    /// devise du dossier) et les pages réimprimées. Sert aux paires « presque identiques » de la
    /// déduplication (L4 PR 15b) ; la vérité d'imputation (écriture type, journal) n'est pas
    /// réexaminée : un document modifié ne sert pas aux métriques d'imputation.
    #[must_use]
    pub fn modifie(&self, dossier: &Dossier, f: impl FnOnce(&mut Verite)) -> Self {
        let mut verite = self.verite.clone();
        f(&mut verite);
        let (total_ht, tva, total_ttc) = totaux(dossier, &verite.lignes);
        verite.total_ht = total_ht;
        verite.tva = tva;
        verite.total_ttc = total_ttc;
        let pages = pages_de(&verite);
        Self {
            verite,
            pages,
            ..self.clone()
        }
    }
}

/// Pages rendues en PNG ; bruit tiré de la graine et de l'index (reproductible).
pub(crate) fn rendre(
    pages: &[Vec<String>],
    graine: u64,
    index: u64,
    bruit_pour_mille: u16,
) -> Result<Vec<ImagePng>, ErreurEvals> {
    let mut alea = Alea::pour_document(graine ^ 0x5EED, index);
    pages
        .iter()
        .map(|p| {
            ImagePng::new(png_page(p, bruit_pour_mille, &mut alea))
                .map_err(|e| ErreurEvals::Requete(e.to_string()))
        })
        .collect()
}

pub(crate) fn manque(quoi: &str) -> ErreurEvals {
    ErreurEvals::Reference(format!("génération impossible : {quoi}"))
}

/// Montant à l'échelle de la devise (`18.50` et non `18.5`), comme sur un document imprimé.
pub(crate) fn fixe(mut d: Decimal, decimales: u32) -> Decimal {
    d.rescale(decimales);
    d
}

/// Nom inventé du tiers de rang `rang` (pool de [`NOMBRE_TIERS`]).
#[must_use]
pub fn nom_tiers(rang: usize) -> String {
    format!(
        "{} {} SYNTH",
        MOTS_A[rang % MOTS_A.len()],
        MOTS_B[(rang / MOTS_A.len()) % MOTS_B.len()]
    )
}

/// Identifiant inventé du tiers de rang `rang`.
#[must_use]
pub fn identifiant_tiers(rang: usize) -> String {
    format!("SYNTH-{:06}", 100_000 + rang)
}

/// Nom du dossier lui-même (émetteur d'une vente, destinataire d'un achat).
#[must_use]
pub fn nom_du_dossier(dossier: &Dossier) -> String {
    format!("DOSSIER {} SYNTH", dossier.pays.code())
}

/// Montant tiré à l'échelle de la devise (une seule tirée : même suite de tirages qu'avant).
pub(crate) fn montant_tire(alea: &mut Alea, decimales: u32) -> Decimal {
    if decimales == 0 {
        Decimal::from(alea.entre(1, 500) * 100)
    } else {
        Decimal::new(
            i64::try_from(alea.entre(1000, 500_000)).unwrap_or(1000),
            decimales,
        )
    }
}

/// Génère le document `index` du jeu de graine `graine`.
///
/// # Errors
/// [`ErreurEvals::Reference`] si les données du dépôt ne permettent pas de bâtir le document
/// (aucune écriture type utilisable, aucun compte sous un tronc…).
pub fn generer(
    dossier: &Dossier,
    graine: u64,
    index: u64,
) -> Result<DocumentSynthetique, ErreurEvals> {
    let mut alea = Alea::pour_document(graine, index);
    let type_document = TYPES[usize::try_from(index % 4).unwrap_or(0)];
    let types = types_du_document(&dossier.donnees.ecritures, type_document.code());
    if types.is_empty() {
        return Err(manque("aucune écriture type pour ce document"));
    }
    let tenue = dossier.pays.tenue();
    let debut =
        Date::from_calendar_date(2026, Month::January, 1).map_err(ErreurEvals::reference)?;
    let date = debut + Duration::days(i64::try_from(alea.borne(180)).unwrap_or(0));
    let echeance = date + Duration::days(i64::try_from(15 * alea.entre(1, 3)).unwrap_or(30));
    let taux_pays = dossier.pays.taux_non_nuls(date);

    // Écriture type : la première, à partir d'un rang tiré, qui a un compte imputable sous chacun
    // de ses troncs d'imputation.
    let depart = alea.indice(types.len());
    let t = (0..types.len())
        .map(|k| types[(depart + k) % types.len()])
        .find(|t| !imputables(dossier, t).is_empty())
        .ok_or_else(|| manque("écriture type sans compte imputable"))?;
    let choix = imputables(dossier, t);
    let a_tva = t
        .lignes()
        .iter()
        .any(|l| l.categorie() == CategorieLigne::Tva);

    let genre_journal = t.type_journal().ok_or_else(|| manque("journal du type"))?;
    let journal = dossier
        .journaux
        .journaux()
        .find(|j| j.genre() == genre_journal)
        .map(|j| j.code().clone())
        .ok_or_else(|| manque("journal du dossier"))?;
    let troncs_tiers: Vec<NumeroCompte> = t
        .lignes()
        .iter()
        .filter(|l| l.categorie() == CategorieLigne::Tiers)
        .flat_map(|l| l.troncs().to_vec())
        .collect();
    let compte_tiers = premier_compte_sous(&dossier.plan, &troncs_tiers, |c| {
        dossier.plan.compte(c).is_some_and(Compte::est_collectif)
    })
    .ok_or_else(|| manque("compte collectif du tiers"))?;

    let sens_tiers = t
        .lignes()
        .iter()
        .find(|l| l.categorie() == CategorieLigne::Tiers)
        .map(syscohada::LigneType::sens)
        .ok_or_else(|| manque("ligne de tiers de l'écriture type"))?;
    let lignes = lignes_vraies(dossier, &mut alea, &choix, a_tva.then_some(&taux_pays[..]))?;
    let (total_ht, tva, total_ttc) = totaux(dossier, &lignes);

    let rang_tiers = alea.indice(NOMBRE_TIERS);
    let contrepartie = nom_tiers(rang_tiers);
    let identifiant_tiers = identifiant_tiers(rang_tiers);
    let propre = nom_du_dossier(dossier);
    let achat = matches!(
        type_document,
        TypeDocument::FactureAchat | TypeDocument::AvoirAchat
    );
    let (emetteur, identifiant_emetteur, destinataire) = if achat {
        (contrepartie.clone(), identifiant_tiers, propre)
    } else {
        (propre, "SYNTH-000001".to_owned(), contrepartie.clone())
    };
    let prefixe = if type_document.est_avoir() { "A" } else { "F" };
    let numero = format!("{prefixe}-{:05}", alea.entre(1, 99_999));
    let facture_origine = type_document
        .est_avoir()
        .then(|| format!("F-{:05}", alea.entre(1, 99_999)));

    let verite = Verite {
        type_document,
        numero,
        facture_origine,
        date,
        echeance,
        emetteur,
        identifiant_emetteur,
        destinataire,
        contrepartie,
        rang_tiers,
        compte_tiers,
        sens_tiers,
        lignes,
        total_ht,
        tva,
        total_ttc,
        devise: tenue.devise().code().to_owned(),
        type_ecriture: t.code().to_owned(),
        journal,
    };
    let pages = pages_de(&verite);
    Ok(DocumentSynthetique {
        index,
        graine,
        verite,
        pages,
    })
}

/// Totaux d'un document : HT, TVA par taux (arrondie au document, comme le constructeur de
/// `compta-core`) et TTC, à l'échelle de la devise.
pub(crate) fn totaux(
    dossier: &Dossier,
    lignes: &[LigneVraie],
) -> (Decimal, Vec<(Decimal, Decimal)>, Decimal) {
    let tenue = dossier.pays.tenue();
    let decimales = u32::from(tenue.decimales());
    let total_ht = fixe(lignes.iter().map(|l| l.montant_ht).sum(), decimales);
    let mut bases: BTreeMap<Decimal, Decimal> = BTreeMap::new();
    for l in lignes {
        if let Some(t) = l.taux {
            *bases.entry(t.normalize()).or_default() += l.montant_ht;
        }
    }
    let tva: Vec<(Decimal, Decimal)> = bases
        .into_iter()
        .map(|(t, base)| {
            let m = tenue.arrondir(base * t / Decimal::ONE_HUNDRED);
            (t, fixe(m, decimales))
        })
        .collect();
    let total_ttc = fixe(
        total_ht + tva.iter().map(|(_, m)| *m).sum::<Decimal>(),
        decimales,
    );
    (total_ht, tva, total_ttc)
}

/// Une à trois lignes : tronc et compte tirés parmi ceux de l'écriture type, désignation = intitulé
/// officiel du tronc, montants décimaux exacts. `taux` : taux admis du paquet si le type a une
/// ligne de TVA (une ligne sur six est sans TVA), `None` : aucune TVA.
fn lignes_vraies(
    dossier: &Dossier,
    alea: &mut Alea,
    choix: &[(NumeroCompte, Vec<NumeroCompte>)],
    taux: Option<&[Decimal]>,
) -> Result<Vec<LigneVraie>, ErreurEvals> {
    let tenue = dossier.pays.tenue();
    let decimales = u32::from(tenue.decimales());
    let mut lignes = Vec::new();
    for _ in 0..alea.entre(1, 3) {
        let (tronc, comptes) = &choix[alea.indice(choix.len())];
        let compte = comptes[alea.indice(comptes.len())].clone();
        let designation = dossier
            .plan
            .compte(tronc)
            .map(|c| c.intitule().as_str().to_owned())
            .ok_or_else(|| manque("tronc hors plan"))?;
        let quantite = Decimal::from(alea.entre(1, 5));
        let prix_unitaire = montant_tire(alea, decimales);
        let montant_ht = fixe(tenue.arrondir(quantite * prix_unitaire), decimales);
        let taux = taux
            .filter(|t| !t.is_empty() && alea.borne(6) != 0)
            .map(|t| t[alea.indice(t.len())]);
        lignes.push(LigneVraie {
            designation,
            quantite,
            prix_unitaire: prix_unitaire.round_dp(decimales),
            montant_ht,
            taux,
            tronc: tronc.clone(),
            compte,
        });
    }
    Ok(lignes)
}

/// Troncs d'imputation de l'écriture type avec leurs comptes imputables (données du dépôt).
fn imputables(
    dossier: &Dossier,
    t: &syscohada::EcritureType,
) -> Vec<(NumeroCompte, Vec<NumeroCompte>)> {
    t.lignes()
        .iter()
        .filter(|l| {
            matches!(
                l.categorie(),
                CategorieLigne::Charge | CategorieLigne::Produit | CategorieLigne::Immobilisation
            )
        })
        .flat_map(|l| l.troncs().to_vec())
        .map(|tronc| {
            let comptes = comptes_imputables(&dossier.plan, &tronc);
            (tronc, comptes)
        })
        .filter(|(_, comptes)| !comptes.is_empty())
        .collect()
}

/// Jeu de `n` documents.
///
/// # Errors
/// Voir [`generer`].
pub fn generer_jeu(
    dossier: &Dossier,
    graine: u64,
    n: u64,
) -> Result<Vec<DocumentSynthetique>, ErreurEvals> {
    (0..n).map(|i| generer(dossier, graine, i)).collect()
}

pub(crate) fn pages_de(v: &Verite) -> Vec<Vec<String>> {
    let titre = match v.type_document {
        TypeDocument::FactureAchat => "FACTURE D ACHAT",
        TypeDocument::FactureVente => "FACTURE DE VENTE",
        TypeDocument::AvoirAchat => "AVOIR FOURNISSEUR",
        _ => "AVOIR CLIENT",
    };
    let mut l = vec![titre.to_owned(), format!("NUMERO : {}", v.numero)];
    if let Some(o) = &v.facture_origine {
        l.push(format!("FACTURE D ORIGINE : {o}"));
    }
    l.extend([
        format!("DATE : {}", v.date),
        format!("ECHEANCE : {}", v.echeance),
        format!("EMETTEUR : {}", v.emetteur),
        format!("IDENTIFIANT : {}", v.identifiant_emetteur),
        format!("DESTINATAIRE : {}", v.destinataire),
        "DESIGNATION | QTE | PU | MONTANT HT | TVA %".to_owned(),
    ]);
    for x in &v.lignes {
        l.push(format!(
            "{} | {} | {} | {} | {}",
            x.designation,
            x.quantite,
            x.prix_unitaire,
            x.montant_ht,
            x.taux
                .map_or_else(|| "0".to_owned(), |t| t.normalize().to_string())
        ));
    }
    l.push(format!("TOTAL HT : {}", v.total_ht));
    for (t, m) in &v.tva {
        l.push(format!("TVA {t} % : {m}"));
    }
    l.push(format!("TOTAL TTC : {}", v.total_ttc));
    l.push(format!("DEVISE : {}", v.devise));
    l.chunks(LIGNES_PAR_PAGE).map(<[String]>::to_vec).collect()
}
