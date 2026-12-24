//! Pièces autres que les factures : **reçus, relevés, avis de virement** (L4 PR 15b-1, ADR 0043
//! amendement 15a : « reçus, relevés, avis de virement … : PR 15b »). Même règles que
//! [`crate::generateur`] : graine explicite, aucune horloge, noms `… SYNTH`, identifiants
//! `SYNTH-nnnnnn`, montants `Decimal` à l'échelle de la devise, taux lu du paquet du pays
//! (règle absolue 9), vérité terrain produite avec le document.
//!
//! Les pièces **liées** (le reçu d'une facture d'achat, l'avis de son règlement, le relevé qui
//! porte le mouvement) servent aux paires de la déduplication ([`crate::dedup`]).

use ia::TypeDocument;
use ia::schema::Sens;
use rust_decimal::Decimal;
use time::{Date, Duration, Month};

use crate::alea::Alea;
use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::{
    DocumentSynthetique, LIGNES_PAR_PAGE, NOMBRE_TIERS, fixe, identifiant_tiers, manque,
    montant_tire, nom_du_dossier, nom_tiers, rendre,
};

/// Pièce synthétique : vérité terrain `V` et texte des pages.
#[derive(Debug, Clone)]
pub struct PieceSimple<V> {
    /// Index dans le jeu.
    pub index: u64,
    /// Graine du jeu.
    pub graine: u64,
    /// Vérité terrain.
    pub verite: V,
    /// Texte imprimé, page par page.
    pub pages: Vec<Vec<String>>,
}

/// Vérité d'un reçu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeriteRecu {
    /// Commerçant.
    pub commercant: String,
    /// Identifiant du commerçant.
    pub identifiant: String,
    /// Rang du commerçant dans le pool de tiers.
    pub rang_tiers: usize,
    /// Date.
    pub date: Date,
    /// Total toutes taxes comprises.
    pub total_ttc: Decimal,
    /// TVA totale mentionnée.
    pub montant_tva: Decimal,
    /// Nature de la dépense.
    pub nature: String,
    /// Moyen de paiement.
    pub moyen_paiement: String,
    /// Devise.
    pub devise: String,
}

/// Mouvement d'un relevé : montant **positif** et sens, comme le schéma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouvementVrai {
    /// Date d'opération.
    pub date: Date,
    /// Libellé.
    pub libelle: String,
    /// Montant, positif.
    pub montant: Decimal,
    /// Sens.
    pub sens: Sens,
    /// Solde après le mouvement.
    pub solde: Decimal,
}

impl MouvementVrai {
    /// Montant signé : crédit positif, débit négatif (ADR 0034 point 5).
    #[must_use]
    pub fn signe(&self) -> Decimal {
        match self.sens {
            Sens::Credit => self.montant,
            Sens::Debit => -self.montant,
        }
    }
}

/// Vérité d'un relevé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeriteReleve {
    /// `ReleveBancaire` ou `ReleveMobileMoney`.
    pub type_document: TypeDocument,
    /// Établissement.
    pub etablissement: String,
    /// Numéro de compte.
    pub numero_compte: String,
    /// Début de la période.
    pub periode_debut: Date,
    /// Fin de la période.
    pub periode_fin: Date,
    /// Solde initial.
    pub solde_initial: Decimal,
    /// Solde final.
    pub solde_final: Decimal,
    /// Devise.
    pub devise: String,
    /// Mouvements, dans l'ordre du document.
    pub mouvements: Vec<MouvementVrai>,
}

/// Vérité d'un avis de virement. Le sens (émis ou reçu) est décidé par le code d'après les tiers,
/// jamais lu : il n'est pas un champ du document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeriteAvis {
    /// Donneur d'ordre.
    pub donneur_ordre: String,
    /// Bénéficiaire.
    pub beneficiaire: String,
    /// Montant, positif.
    pub montant: Decimal,
    /// Date.
    pub date: Date,
    /// Référence.
    pub reference: String,
    /// Motif.
    pub motif: String,
    /// Devise.
    pub devise: String,
}

/// Une pièce du jeu, de n'importe quel type.
#[derive(Debug, Clone)]
pub enum Piece {
    /// Facture ou avoir.
    Facture(DocumentSynthetique),
    /// Reçu.
    Recu(PieceSimple<VeriteRecu>),
    /// Relevé.
    Releve(PieceSimple<VeriteReleve>),
    /// Avis de virement.
    Avis(PieceSimple<VeriteAvis>),
}

impl Piece {
    /// Type de document **vrai**.
    #[must_use]
    pub fn type_document(&self) -> TypeDocument {
        match self {
            Self::Facture(d) => d.verite.type_document,
            Self::Recu(_) => TypeDocument::Recu,
            Self::Releve(p) => p.verite.type_document,
            Self::Avis(_) => TypeDocument::AvisVirement,
        }
    }

    /// Index dans le jeu (rythme des défauts de l'oracle, bruit des images).
    #[must_use]
    pub const fn index(&self) -> u64 {
        match self {
            Self::Facture(d) => d.index,
            Self::Recu(p) => p.index,
            Self::Releve(p) => p.index,
            Self::Avis(p) => p.index,
        }
    }

    /// Même pièce sous un autre index du jeu.
    #[must_use]
    pub fn avec_index(mut self, index: u64) -> Self {
        match &mut self {
            Self::Facture(d) => d.index = index,
            Self::Recu(p) => p.index = index,
            Self::Releve(p) => p.index = index,
            Self::Avis(p) => p.index = index,
        }
        self
    }

    /// Pages rendues en PNG (voir [`DocumentSynthetique::images`]).
    ///
    /// # Errors
    /// [`ErreurEvals::Requete`] si une page n'est pas un PNG valide (ne se produit pas).
    pub fn images(&self, bruit_pour_mille: u16) -> Result<Vec<ia::ImagePng>, ErreurEvals> {
        match self {
            Self::Facture(d) => d.images(bruit_pour_mille),
            Self::Recu(p) => rendre(&p.pages, p.graine, p.index, bruit_pour_mille),
            Self::Releve(p) => rendre(&p.pages, p.graine, p.index, bruit_pour_mille),
            Self::Avis(p) => rendre(&p.pages, p.graine, p.index, bruit_pour_mille),
        }
    }
}

fn debut_du_jeu() -> Result<Date, ErreurEvals> {
    Date::from_calendar_date(2026, Month::January, 1).map_err(ErreurEvals::reference)
}

fn jours(n: u64) -> Duration {
    Duration::days(i64::try_from(n).unwrap_or(0))
}

fn paginer(lignes: &[String]) -> Vec<Vec<String>> {
    lignes
        .chunks(LIGNES_PAR_PAGE)
        .map(<[String]>::to_vec)
        .collect()
}

/// Reçu d'un commerçant (tiers de rang `rang_tiers`) : total et TVA à l'échelle de la devise, taux
/// du paquet du pays à cette date (aucun taux écrit ici ; sans taux, TVA nulle).
fn recu(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    rang_tiers: usize,
    date: Date,
    total: Option<(Decimal, Decimal)>,
    alea: &mut Alea,
) -> PieceSimple<VeriteRecu> {
    let tenue = dossier.pays.tenue();
    let decimales = u32::from(tenue.decimales());
    let (total_ttc, montant_tva) = total.unwrap_or_else(|| {
        let ht = montant_tire(alea, decimales);
        let taux = dossier.pays.taux_non_nuls(date);
        let tva = taux.first().map_or(Decimal::ZERO, |t| {
            tenue.arrondir(ht * *t / Decimal::ONE_HUNDRED)
        });
        (fixe(ht + tva, decimales), fixe(tva, decimales))
    });
    let verite = VeriteRecu {
        commercant: nom_tiers(rang_tiers),
        identifiant: identifiant_tiers(rang_tiers),
        rang_tiers,
        date,
        total_ttc,
        montant_tva,
        nature: "ACHAT COMPTANT".to_owned(),
        moyen_paiement: "ESPECES".to_owned(),
        devise: tenue.devise().code().to_owned(),
    };
    let pages = paginer(&[
        "RECU".to_owned(),
        format!("COMMERCANT : {}", verite.commercant),
        format!("IDENTIFIANT : {}", verite.identifiant),
        format!("DATE : {}", verite.date),
        format!("NATURE : {}", verite.nature),
        format!("MOYEN DE PAIEMENT : {}", verite.moyen_paiement),
        format!("TOTAL TTC : {}", verite.total_ttc),
        format!("TVA : {}", verite.montant_tva),
        format!("DEVISE : {}", verite.devise),
    ]);
    PieceSimple {
        index,
        graine,
        verite,
        pages,
    }
}

/// Reçu autonome `index` du jeu de graine `graine`.
///
/// # Errors
/// [`ErreurEvals::Reference`] si la date de départ est invalide (ne se produit pas).
pub fn generer_recu(
    dossier: &Dossier,
    graine: u64,
    index: u64,
) -> Result<PieceSimple<VeriteRecu>, ErreurEvals> {
    let mut alea = Alea::pour_document(graine ^ 0x5EC0, index);
    let date = debut_du_jeu()? + jours(alea.borne(180));
    let rang = alea.indice(NOMBRE_TIERS);
    Ok(recu(dossier, graine, index, rang, date, None, &mut alea))
}

/// Reçu **de cette facture d'achat** : même commerçant, même TTC (et TVA), date décalée de
/// `ecart_jours` (négatif : le reçu précède la facture).
///
/// # Errors
/// [`ErreurEvals::Reference`] si `facture` n'est pas une facture d'achat.
pub fn recu_de_la_facture(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    facture: &DocumentSynthetique,
    ecart_jours: i64,
) -> Result<PieceSimple<VeriteRecu>, ErreurEvals> {
    let v = &facture.verite;
    if v.type_document != TypeDocument::FactureAchat {
        return Err(manque("le reçu d'une facture d'achat"));
    }
    let tva = v.tva.iter().map(|(_, m)| *m).sum();
    let mut alea = Alea::pour_document(graine ^ 0x5EC1, index);
    Ok(recu(
        dossier,
        graine,
        index,
        v.rang_tiers,
        v.date + Duration::days(ecart_jours),
        Some((v.total_ttc, tva)),
        &mut alea,
    ))
}

/// Un avis de virement à partir de ses éléments ; `reference` tirée si absente.
#[allow(clippy::too_many_arguments)] // Les champs d'un avis : les regrouper n'éclairerait rien.
fn avis(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    (donneur_ordre, beneficiaire): (String, String),
    montant: Decimal,
    date: Date,
    reference: String,
    motif: String,
) -> PieceSimple<VeriteAvis> {
    let verite = VeriteAvis {
        donneur_ordre,
        beneficiaire,
        montant,
        date,
        reference,
        motif,
        devise: dossier.pays.tenue().devise().code().to_owned(),
    };
    let pages = paginer(&[
        "AVIS DE VIREMENT".to_owned(),
        format!("DONNEUR D ORDRE : {}", verite.donneur_ordre),
        format!("BENEFICIAIRE : {}", verite.beneficiaire),
        format!("MONTANT : {}", verite.montant),
        format!("DATE : {}", verite.date),
        format!("REFERENCE : {}", verite.reference),
        format!("MOTIF : {}", verite.motif),
        format!("DEVISE : {}", verite.devise),
    ]);
    PieceSimple {
        index,
        graine,
        verite,
        pages,
    }
}

/// Référence inventée d'un virement (assez longue pour servir de preuve : au moins six caractères
/// normalisés, `REFERENCE_MIN_PAR_DEFAUT` de `api`).
fn reference_tiree(alea: &mut Alea) -> String {
    format!("VIR-{:06}", alea.entre(1, 999_999))
}

/// Avis **émis** (règlement d'un fournisseur du dossier) autonome.
///
/// # Errors
/// [`ErreurEvals::Reference`] si la date de départ est invalide (ne se produit pas).
pub fn generer_avis(
    dossier: &Dossier,
    graine: u64,
    index: u64,
) -> Result<PieceSimple<VeriteAvis>, ErreurEvals> {
    let mut alea = Alea::pour_document(graine ^ 0x5EA0, index);
    let date = debut_du_jeu()? + jours(alea.borne(180));
    let rang = alea.indice(NOMBRE_TIERS);
    let montant = fixe(
        montant_tire(&mut alea, u32::from(dossier.pays.tenue().decimales())),
        u32::from(dossier.pays.tenue().decimales()),
    );
    let reference = reference_tiree(&mut alea);
    Ok(avis(
        dossier,
        graine,
        index,
        (nom_du_dossier(dossier), nom_tiers(rang)),
        montant,
        date,
        reference,
        "REGLEMENT DE FACTURE".to_owned(),
    ))
}

/// Avis **de règlement de cette facture d'achat** : le dossier paie l'émetteur, du TTC, à la date
/// `date` ; avis **reçu** (`recu = true`) : le tiers du rang donné paie le dossier de ce montant.
///
/// # Errors
/// Aucune en pratique ; la signature suit [`generer_avis`].
pub fn avis_de_reglement(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    (rang_tiers, montant, date): (usize, Decimal, Date),
    recu: bool,
) -> Result<PieceSimple<VeriteAvis>, ErreurEvals> {
    let mut alea = Alea::pour_document(graine ^ 0x5EA1, index);
    let (propre, tiers) = (nom_du_dossier(dossier), nom_tiers(rang_tiers));
    let parties = if recu {
        (tiers, propre)
    } else {
        (propre, tiers)
    };
    let reference = reference_tiree(&mut alea);
    Ok(avis(
        dossier,
        graine,
        index,
        parties,
        montant,
        date,
        reference,
        "REGLEMENT DE FACTURE".to_owned(),
    ))
}

/// Texte imprimé d'un relevé : en-tête, un mouvement par ligne (sens en toutes lettres), pied.
fn pages_du_releve(verite: &VeriteReleve) -> Vec<Vec<String>> {
    let mut l = vec![
        "RELEVE DE COMPTE".to_owned(),
        format!("ETABLISSEMENT : {}", verite.etablissement),
        format!("COMPTE : {}", verite.numero_compte),
        format!(
            "PERIODE : {} AU {}",
            verite.periode_debut, verite.periode_fin
        ),
        format!("SOLDE INITIAL : {}", verite.solde_initial),
        "DATE | LIBELLE | SENS | MONTANT | SOLDE".to_owned(),
    ];
    for m in &verite.mouvements {
        let sens = if m.sens == Sens::Debit {
            "DEBIT"
        } else {
            "CREDIT"
        };
        l.push(format!(
            "{} | {} | {} | {} | {}",
            m.date, m.libelle, sens, m.montant, m.solde
        ));
    }
    l.push(format!("SOLDE FINAL : {}", verite.solde_final));
    l.push(format!("DEVISE : {}", verite.devise));
    paginer(&l)
}

/// Mouvement que le relevé doit porter : date, libellé, montant **signé**.
pub type MouvementImpose = (Date, String, Decimal);

/// Relevé qui porte les mouvements `imposes` parmi quelques mouvements de remplissage (tirés
/// **sans jamais valoir** un des montants de `eviter` : aucune ambiguïté fortuite avec l'avis
/// comparé). Rend le relevé et le **rang** (dans l'ordre du document) de chaque mouvement imposé.
///
/// # Errors
/// [`ErreurEvals::Reference`] si le dossier est inutilisable (devise).
pub fn generer_releve(
    dossier: &Dossier,
    graine: u64,
    index: u64,
    imposes: &[MouvementImpose],
    eviter: &[Decimal],
) -> Result<(PieceSimple<VeriteReleve>, Vec<usize>), ErreurEvals> {
    let tenue = dossier.pays.tenue();
    let decimales = u32::from(tenue.decimales());
    let mut alea = Alea::pour_document(graine ^ 0x5E70, index);
    let base = imposes
        .first()
        .map_or(debut_du_jeu()? + jours(alea.borne(150)), |(d, _, _)| *d);
    let mut bruts: Vec<(Date, String, Decimal, Option<usize>)> = imposes
        .iter()
        .enumerate()
        .map(|(k, (d, l, m))| (*d, l.clone(), *m, Some(k)))
        .collect();
    for n in 0..alea.entre(2, 5) {
        let mut montant = fixe(montant_tire(&mut alea, decimales), decimales);
        while eviter.contains(&montant) {
            montant += Decimal::new(1, decimales);
        }
        let signe = if alea.borne(2) == 0 {
            Decimal::ONE
        } else {
            -Decimal::ONE
        };
        let date = base + Duration::days(i64::try_from(alea.borne(10)).unwrap_or(0) - 5);
        bruts.push((
            date,
            format!("OPERATION DIVERSE SYNTH {n}"),
            signe * montant,
            None,
        ));
    }
    bruts.sort_by_key(|(d, _, _, _)| *d); // tri stable : l'ordre d'insertion départage
    let solde_initial = fixe(montant_tire(&mut alea, decimales), decimales);
    let mut solde = solde_initial;
    let mut mouvements = Vec::new();
    let mut rangs = vec![0; imposes.len()];
    for (rang, (date, libelle, signe, impose)) in bruts.into_iter().enumerate() {
        solde += signe;
        if let Some(k) = impose {
            rangs[k] = rang;
        }
        mouvements.push(MouvementVrai {
            date,
            libelle,
            montant: signe.abs(),
            sens: if signe.is_sign_negative() {
                Sens::Debit
            } else {
                Sens::Credit
            },
            solde,
        });
    }
    let (Some(premier), Some(dernier)) = (mouvements.first(), mouvements.last()) else {
        return Err(manque("relevé sans mouvement"));
    };
    let type_document = if index.is_multiple_of(2) {
        TypeDocument::ReleveBancaire
    } else {
        TypeDocument::ReleveMobileMoney
    };
    let verite = VeriteReleve {
        type_document,
        etablissement: "ETABLISSEMENT SYNTH".to_owned(),
        numero_compte: format!("SYNTH-{:06}", 500_000 + alea.borne(1000)),
        periode_debut: premier.date,
        periode_fin: dernier.date,
        solde_initial,
        solde_final: dernier.solde,
        devise: tenue.devise().code().to_owned(),
        mouvements,
    };
    let pages = pages_du_releve(&verite);
    let piece = PieceSimple {
        index,
        graine,
        verite,
        pages,
    };
    Ok((piece, rangs))
}

/// Jeu de `n` pièces **autres que des factures** : reçu, relevé, avis à tour de rôle (un relevé
/// de mouvements de remplissage seulement, un avis autonome).
///
/// # Errors
/// Voir [`generer_recu`], [`generer_avis`], [`generer_releve`].
pub fn generer_autres(dossier: &Dossier, graine: u64, n: u64) -> Result<Vec<Piece>, ErreurEvals> {
    (0..n)
        .map(|i| match i % 3 {
            0 => generer_recu(dossier, graine, i).map(Piece::Recu),
            1 => generer_releve(dossier, graine, i, &[], &[]).map(|(p, _)| Piece::Releve(p)),
            _ => generer_avis(dossier, graine, i).map(Piece::Avis),
        })
        .collect()
}
