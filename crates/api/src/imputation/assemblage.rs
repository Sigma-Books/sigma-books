//! Assemblage de l'écriture proposée et calcul de la confiance (spec §8.6, §8.7 ; ADR 0039 point 6).
//!
//! Fonctions **pures** : l'extraction revalidée, l'imputation décidée par la cascade et les
//! lectures du dossier entrent ; une écriture **équilibrée par le type** (`compta_core`) et un
//! niveau de confiance avec ses raisons sortent, ou un code de repli manuel. Aucun montant du
//! modèle, aucun numéro de compte codé ici : les comptes viennent de l'imputation, des troncs des
//! écritures types et du compte d'écart que le dossier a désigné.

use compta_core::confiance::DERNIERES_ECRITURES;
use compta_core::controles_piece::controler_ttc_recalcule;
use compta_core::{
    AlerteModele, CodeJournal, ComparaisonCoordonnees, CompteTaxe, ControleMontant, Coordonnee,
    Cours, Devise, DeviseTenue, EntreeProposition, EntreesConfiance, ErreurProposition,
    EvaluationImage, IdTiers, Issue, Journaux, LigneImputee, NatureDocument, NaturePiece, Niveau,
    NumeroCompte, OrigineImputation, ParametresMontant, PlanComptes, PropositionEcriture,
    QualiteLecture, Raison, RapportControles, ResultatControle, Sens, TexteCourt, Tolerance,
    VersionParametres, alerte_immobilisation, calculer_confiance, comparer_coordonnees, construire,
    controler_montant, imputation_identique,
};
use compta_core::{CodeControle, TypeJournal};
use ia::schema::Facture;
use rust_decimal::Decimal;
use syscohada::{CategorieLigne, EcritureType};
use time::Date;
use uuid::Uuid;

use super::candidats::{premier_compte_sous, type_pour, types_du_document};
use super::historique::{montants_comparables, signature};
use super::lignes::{DONNEES_INCOMPLETES, LigneALire, date_de, libelle};
use super::{Donnees, Etage};
use crate::base::imputation::{EcritureHistorique, TiersLu};

/// Décision de la cascade d'imputation : un compte par ligne à imputer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choix {
    /// Étage qui a décidé.
    pub etage: Etage,
    /// Journal choisi ; `None` : le journal unique du type attendu, s'il n'y en a qu'un.
    pub journal: Option<CodeJournal>,
    /// Un compte par ligne à imputer, dans l'ordre des lignes.
    pub comptes: Vec<NumeroCompte>,
    /// Alertes du modèle (consultatives).
    pub alertes_modele: Vec<AlerteModele>,
    /// Compte de TVA imposé par une règle (il remplace celui de l'écriture type, pour tous les
    /// taux de la pièce) ; `None` : le défaut de l'écriture type.
    pub compte_tva: Option<NumeroCompte>,
    /// Règle appliquée (identifiant, version) si, et seulement si, l'étage est [`Etage::Regle`].
    pub regle: Option<(uuid::Uuid, i32)>,
}

/// Ce que l'assemblage reçoit du dossier et de la pièce.
pub struct Entree<'a> {
    /// Plan des comptes du dossier.
    pub plan: &'a PlanComptes,
    /// Journaux du dossier.
    pub journaux: &'a Journaux,
    /// Écritures types et comptes de TVA.
    pub donnees: &'a Donnees,
    /// Code du type de pièce (`facture_achat`, `facture_vente`, `avoir_achat`, `avoir_vente`).
    pub document: &'a str,
    /// Achat ou vente.
    pub nature: NatureDocument,
    /// Facture ou avoir.
    pub nature_piece: NaturePiece,
    /// Facture extraite (revalidée).
    pub facture: &'a Facture,
    /// Lignes à imputer (voir [`super::lignes::lignes_a_imputer`]).
    pub lignes: &'a [LigneALire],
    /// Tiers reconnu.
    pub tiers: &'a TiersLu,
    /// Devise de tenue du dossier.
    pub tenue: DeviseTenue,
    /// Cours de la devise du document, si le dossier en possède un.
    pub cours: Option<Cours>,
    /// Compte d'écart de change désigné par le dossier (rôle `ecart_change`), s'il y en a un.
    pub compte_ecart_change: Option<NumeroCompte>,
    /// Version des paramètres fiscaux de la date du document.
    pub version_parametres: Option<VersionParametres>,
    /// Décision d'imputation.
    pub choix: &'a Choix,
}

/// Écriture proposée et ce qui la décrit.
#[derive(Debug)]
pub struct Assemblee {
    /// L'écriture, équilibrée par le type.
    pub proposition: PropositionEcriture,
    /// Code de l'écriture type appliquée.
    pub type_code: String,
    /// Journal.
    pub journal: CodeJournal,
    /// Libellé.
    pub libelle: String,
    /// Date comptable.
    pub date: Date,
    /// Échéance à porter sur la ligne de tiers, si le document en donne une valable.
    pub echeance: Option<Date>,
    /// Une échéance lue a été écartée (antérieure à la date du document).
    pub echeance_ecartee: bool,
}

fn refus_construction(e: &ErreurProposition) -> &'static str {
    match e {
        ErreurProposition::AucuneLigne => DONNEES_INCOMPLETES,
        ErreurProposition::Compte(_) => "compte_hors_plan",
        ErreurProposition::TiersRequis(_) => "tiers_inconnu",
        ErreurProposition::CoursRequis(_) => "devise_sans_cours",
        ErreurProposition::CompteEcartManquant(_) => "ecart_change_absent",
        ErreurProposition::CompteEcartCollectif(_) | ErreurProposition::CompteEcartConfondu(_) => {
            "ecart_change_refuse"
        }
        _ => "proposition_refusee",
    }
}

fn journal_de(
    journaux: &Journaux,
    genre: TypeJournal,
    voulu: Option<&CodeJournal>,
) -> Result<CodeJournal, &'static str> {
    let du_type: Vec<&CodeJournal> = journaux
        .journaux()
        .filter(|j| j.genre() == genre)
        .map(compta_core::Journal::code)
        .collect();
    match voulu {
        Some(v) if du_type.contains(&v) => Ok(v.clone()),
        Some(_) => Err("journal_indetermine"),
        None => match du_type.as_slice() {
            [un] => Ok((*un).clone()),
            _ => Err("journal_indetermine"),
        },
    }
}

fn devise_du_document(facture: &Facture, tenue: DeviseTenue) -> Result<DeviseTenue, &'static str> {
    use ia::valeurs::Champ;
    match &facture.devise {
        Champ::Absent => Ok(tenue),
        Champ::Illisible => Err(DONNEES_INCOMPLETES),
        Champ::Valeur(d) if d.as_str() == tenue.devise().code() => Ok(tenue),
        // Devise étrangère : **jamais ramenée en silence à la devise de tenue**. Son échelle n'est
        // connue d'aucune donnée du dépôt ; le plafond ISO 4217 est pris, et sans cours le constructeur
        // refuse (code `devise_sans_cours`).
        Champ::Valeur(d) => {
            let devise = Devise::parse(d.as_str()).map_err(|_| DONNEES_INCOMPLETES)?;
            DeviseTenue::nouvelle(devise, DeviseTenue::DECIMALES_MAX)
                .map_err(|_| DONNEES_INCOMPLETES)
        }
    }
}

/// Compte du tiers : **celui du tiers**, qui doit être un compte collectif de mouvement actif sous
/// les troncs de la ligne de tiers du type. Aucune substitution : un tiers dont le compte ne
/// convient pas à ce type d'écriture (autre compte collectif, compte archivé ou de regroupement)
/// se range en traitement manuel (`compte_tiers_absent`). Le type du tiers doit être celui que
/// l'écriture type attend.
fn compte_du_tiers(
    plan: &PlanComptes,
    tiers: &TiersLu,
    t: &EcritureType,
) -> Result<NumeroCompte, &'static str> {
    let ligne_tiers = t
        .lignes()
        .iter()
        .find(|l| l.categorie() == CategorieLigne::Tiers)
        .ok_or("compte_tiers_absent")?;
    if ligne_tiers.tiers() != Some(tiers.genre.as_str()) {
        return Err("tiers_inconnu");
    }
    let propre = NumeroCompte::parse(&tiers.compte_collectif).map_err(|_| "compte_tiers_absent")?;
    let sous_les_troncs = ligne_tiers
        .troncs()
        .iter()
        .any(|tr| tr.est_ascendant_ou_egal(&propre));
    let collectif_actif = plan
        .compte_de_mouvement_actif(&propre)
        .is_ok_and(compta_core::Compte::est_collectif);
    if sous_les_troncs && collectif_actif {
        Ok(propre)
    } else {
        Err("compte_tiers_absent")
    }
}

/// Comptes de TVA : un par taux présent, tous sous les troncs de la ligne de TVA du type.
fn comptes_de_tva(
    plan: &PlanComptes,
    donnees: &Donnees,
    lignes: &[LigneALire],
    t: &EcritureType,
    impose: Option<&NumeroCompte>,
) -> Result<Vec<CompteTaxe>, &'static str> {
    let mut taux: Vec<_> = lignes.iter().filter_map(|l| l.taux).collect();
    taux.sort_by_key(|t| t.valeur());
    taux.dedup();
    if taux.is_empty() {
        return Ok(Vec::new());
    }
    let ligne_tva = t
        .lignes()
        .iter()
        .find(|l| l.categorie() == CategorieLigne::Tva)
        .ok_or("compte_tva_absent")?;
    let compte = match impose {
        Some(c) => c.clone(),
        None => premier_compte_sous(plan, ligne_tva.troncs(), |c| {
            donnees.comptes_tva.role(c).is_some()
        })
        .ok_or("compte_tva_absent")?,
    };
    Ok(taux
        .iter()
        .map(|t| CompteTaxe {
            taux: *t,
            compte: compte.clone(),
            etiquette: None,
        })
        .collect())
}

/// Écritures types de la pièce dont le tiers, les comptes de TVA et le journal sont disponibles
/// **sans le choix d'imputation**. Aucune ne convient : le code de repli de la première.
fn types_compatibles<'a>(e: &Entree<'a>) -> Result<Vec<&'a EcritureType>, &'static str> {
    let mut premiere_erreur: Option<&'static str> = None;
    let mut compatibles = Vec::new();
    for t in types_du_document(&e.donnees.ecritures, e.document) {
        let resultat = compte_du_tiers(e.plan, e.tiers, t)
            .and_then(|_| {
                comptes_de_tva(e.plan, e.donnees, e.lignes, t, e.choix.compte_tva.as_ref())
            })
            .and_then(|_| {
                let genre = t.type_journal().ok_or("journal_indetermine")?;
                if e.journaux.journaux().any(|j| j.genre() == genre) {
                    Ok(())
                } else {
                    Err("journal_indetermine")
                }
            });
        match resultat {
            Ok(()) => compatibles.push(t),
            Err(code) => {
                premiere_erreur.get_or_insert(code);
            }
        }
    }
    if compatibles.is_empty() {
        Err(premiere_erreur.unwrap_or("imputation_absente"))
    } else {
        Ok(compatibles)
    }
}

/// Contrôles **indépendants du modèle**, à faire **avant** tout appel payant : devise du document
/// (jamais ramenée en silence à la devise de tenue, et sans cours le constructeur refuserait),
/// compte du tiers, comptes de TVA et journal du type. Le choix d'imputation (`e.choix`) n'est pas
/// lu.
///
/// # Errors
/// Code de repli manuel : `donnees_incompletes`, `devise_sans_cours`, `tiers_inconnu`,
/// `compte_tiers_absent`, `compte_tva_absent`, `journal_indetermine` ou `imputation_absente`.
pub fn controles_prealables(e: &Entree<'_>) -> Result<(), &'static str> {
    date_de(e.facture)?;
    let devise = devise_du_document(e.facture, e.tenue)?;
    if devise.devise() != e.tenue.devise() && e.cours.is_none() {
        return Err("devise_sans_cours");
    }
    types_compatibles(e).map(|_| ())
}

/// Construit l'écriture proposée.
///
/// # Errors
/// Code de repli manuel (liste fermée de [`crate::base::traitement::CODES_MANUELS_PIPELINE`]).
pub fn assembler(e: &Entree<'_>) -> Result<Assemblee, &'static str> {
    let date = date_de(e.facture)?;
    if e.choix.comptes.len() != e.lignes.len() || e.lignes.is_empty() {
        return Err("imputation_incompatible");
    }
    let types = types_compatibles(e)?;
    let t = type_pour(e.plan, &types, &e.choix.comptes).ok_or("imputation_incompatible")?;
    let genre = t.type_journal().ok_or("journal_indetermine")?;
    let journal = journal_de(e.journaux, genre, e.choix.journal.as_ref())?;

    let compte_tiers = compte_du_tiers(e.plan, e.tiers, t)?;
    let taxes = comptes_de_tva(e.plan, e.donnees, e.lignes, t, e.choix.compte_tva.as_ref())?;

    let libelle = libelle(
        &e.tiers.nom,
        e.facture
            .numero
            .as_ref()
            .map(ia::valeurs::TexteCourt::as_str),
    );
    let entree = EntreeProposition {
        nature: e.nature,
        nature_piece: e.nature_piece,
        journal: journal.clone(),
        date,
        libelle: TexteCourt::parse(&libelle).map_err(|_| DONNEES_INCOMPLETES)?,
        tenue: e.tenue,
        devise_document: devise_du_document(e.facture, e.tenue)?,
        cours: e.cours,
        compte_tiers,
        tiers: Some(IdTiers::parse(&e.tiers.id.to_string()).map_err(|_| "tiers_inconnu")?),
        lignes: e
            .lignes
            .iter()
            .zip(&e.choix.comptes)
            .map(|(l, c)| LigneImputee {
                compte: c.clone(),
                base: l.base,
                taux: l.taux,
                etiquette_base: None,
            })
            .collect(),
        taxes,
        compte_ecart_change: e.compte_ecart_change.clone(),
        piece: None,
        version_parametres: e.version_parametres.clone(),
    };
    let proposition = construire(e.plan, &entree).map_err(|er| refus_construction(&er))?;
    let (echeance, echeance_ecartee) = match e.facture.echeance.valeur() {
        Some(d) if d.date() >= date => (Some(d.date()), false),
        Some(_) => (None, true),
        None => (None, false),
    };
    Ok(Assemblee {
        proposition,
        type_code: t.code().to_owned(),
        journal,
        libelle,
        date,
        echeance,
        echeance_ecartee,
    })
}

/// Rapport des contrôles de la pièce : les contrôles exécutés à l'extraction, plus le TTC
/// **recalculé** comparé au TTC lu (`ttc_recalcule` ; requis pour une facture, absent donc « non
/// passé » si la pièce ne porte pas de TTC).
#[must_use]
pub fn rapport(
    mut resultats: Vec<ResultatControle>,
    ttc_lu: Option<Decimal>,
    ttc_recalcule: Decimal,
    tolerance: Tolerance,
) -> RapportControles {
    resultats.retain(|r| r.controle != CodeControle::TtcRecalcule);
    resultats.push(ttc_lu.map_or(
        ResultatControle {
            controle: CodeControle::TtcRecalcule,
            issue: Issue::NonApplicable,
        },
        |lu| controler_ttc_recalcule(ttc_recalcule, lu, tolerance),
    ));
    let mut rapport = RapportControles::vide();
    for r in resultats {
        rapport.ajouter(r);
    }
    rapport
}

/// Ce que le score reçoit en plus de l'écriture.
pub struct EntreeScore<'a> {
    /// Écriture assemblée.
    pub assemblee: &'a Assemblee,
    /// Contrôles de la pièce ([`rapport`]).
    pub controles: &'a RapportControles,
    /// Qualité de lecture annoncée par la classification.
    pub lecture: QualiteLecture,
    /// Un champ a été jugé illisible par la validation de la sortie.
    pub champ_illisible: bool,
    /// Le document ne porte aucune devise : celle de tenue est supposée (alerte `devise_absente`).
    pub devise_absente: bool,
    /// Pièce déclarée facture lue comme un avoir d'après un total négatif : jamais « élevé ».
    pub avoir_deduit_du_total: bool,
    /// Qualité d'image mesurée par le code du bac à sable, classée par les seuils d'instance
    /// ([`compta_core::evaluer_image`]) : la classe alimente le score, les indicateurs fautifs
    /// s'ajoutent aux raisons retournées.
    pub qualite_image: &'a EvaluationImage,
    /// Étage de l'imputation.
    pub choix: &'a Choix,
    /// Tiers reconnu.
    pub tiers: Uuid,
    /// Historique validé du tiers (le plus récent d'abord).
    pub historique: &'a [EcritureHistorique],
    /// Paramètres du contrôle d'anomalie de montant.
    pub parametres_montant: ParametresMontant,
    /// Seuil d'immobilisation du dossier (sans seuil, l'alerte est inactive).
    pub seuil_immobilisation: Option<Decimal>,
    /// Bases hors taxes des lignes.
    pub bases: &'a [Decimal],
    /// Coordonnées bancaires lues sur le document.
    pub coordonnees_lues: &'a [Coordonnee],
    /// Coordonnées bancaires enregistrées du tiers.
    pub coordonnees_tiers: &'a [Coordonnee],
}

/// Niveau de confiance, raisons et alertes **calculés par le code**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    /// Niveau.
    pub niveau: Niveau,
    /// Raisons (codes stables), au moins une.
    pub raisons: Vec<&'static str>,
    /// Alertes (codes stables), triées et sans doublon.
    pub alertes: Vec<String>,
}

/// Code stable d'une alerte du modèle.
#[must_use]
pub const fn code_alerte_modele(a: AlerteModele) -> &'static str {
    match a {
        AlerteModele::ImmobilisationProbable => "immobilisation_probable",
        AlerteModele::CcaProbable => "cca_probable",
        AlerteModele::TvaNonRecuperablePossible => "tva_non_recuperable_possible",
        AlerteModele::TiersNouveau => "tiers_nouveau",
        AlerteModele::CompteACreer => "compte_a_creer",
        AlerteModele::Devise => "devise",
        AlerteModele::RetenueALaSource => "retenue_a_la_source",
    }
}

/// Codes des raisons ; les indicateurs d'image fautifs suivent la raison de classe qui les motive
/// (jamais seuls : la classe fait foi).
fn raisons_avec_indicateurs(raisons: &[Raison], image: &EvaluationImage) -> Vec<&'static str> {
    let mut codes = Vec::new();
    for r in raisons {
        codes.push(r.code());
        if matches!(
            r,
            Raison::QualiteImageBasse | Raison::QualiteImageIntermediaire
        ) {
            codes.extend(image.defauts.iter().map(|d| d.code()));
        }
    }
    codes
}

/// Calcule le niveau de confiance (spec §8.7).
#[must_use]
pub fn evaluer(e: &EntreeScore<'_>) -> Evaluation {
    let proposition = &e.assemblee.proposition;
    let totaux = proposition.totaux();
    let montant = if proposition.en_devise_etrangere() {
        ControleMontant::NonVerifiable
    } else {
        controler_montant(
            totaux.ttc,
            &montants_comparables(e.historique, e.tiers),
            e.parametres_montant,
        )
    };
    let coordonnees = comparer_coordonnees(e.coordonnees_lues, e.coordonnees_tiers);
    let immobilisation = alerte_immobilisation(e.seuil_immobilisation, e.bases);
    let imputation = match e.choix.etage {
        Etage::Regle => OrigineImputation::RegleValidee,
        Etage::Modele => OrigineImputation::Modele,
        Etage::Historique => {
            let lignes: Vec<(NumeroCompte, Sens)> = proposition
                .ecriture()
                .lignes()
                .iter()
                .map(|l| (l.compte().clone(), l.sens()))
                .collect();
            let dernieres: Vec<_> = e.historique.iter().map(signature).collect();
            OrigineImputation::Historique {
                identique_aux_dernieres: imputation_identique(
                    &lignes,
                    &dernieres,
                    DERNIERES_ECRITURES,
                ),
            }
        }
    };
    let confiance = calculer_confiance(&EntreesConfiance {
        controles: e.controles,
        piece: compta_core::controles_piece::NaturePieceLue::Facture,
        proposition,
        lecture: e.lecture,
        champ_illisible: e.champ_illisible,
        qualite_image: e.qualite_image.classe,
        // `construire` n'accepte que des comptes de mouvement actifs du plan.
        comptes_au_plan: true,
        imputation,
        tiers_connu: true,
        montant,
        coordonnees,
        immobilisation,
        avoir_deduit_du_total: e.avoir_deduit_du_total,
        alertes_modele: &e.choix.alertes_modele,
    });
    let mut alertes: Vec<String> = e
        .choix
        .alertes_modele
        .iter()
        .map(|a| code_alerte_modele(*a).to_owned())
        .collect();
    let mut ajoute = |code: &str| alertes.push(code.to_owned());
    if immobilisation {
        ajoute("immobilisation_probable");
    }
    for r in e
        .controles
        .resultats()
        .iter()
        .filter(|r| r.est_alerte_en_echec())
    {
        ajoute(r.controle.code());
    }
    match coordonnees {
        ComparaisonCoordonnees::Differentes => ajoute("coordonnees_differentes"),
        ComparaisonCoordonnees::TiersSansCoordonnee => ajoute("coordonnees_inconnues"),
        _ => {}
    }
    if montant == ControleMontant::Anormal {
        ajoute("montant_anormal");
    }
    if proposition.en_devise_etrangere() {
        ajoute("devise");
    }
    if e.devise_absente {
        ajoute("devise_absente");
    }
    if proposition.ecart_de_change().is_some() {
        ajoute("ecart_de_change");
    }
    if e.assemblee.echeance_ecartee {
        ajoute("echeance_ecartee");
    }
    alertes.sort();
    alertes.dedup();
    Evaluation {
        niveau: confiance.niveau(),
        raisons: raisons_avec_indicateurs(confiance.raisons(), e.qualite_image),
        alertes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imputation::candidats::comptes_candidats;
    use crate::imputation::essais::{donnees, facture, journaux, plan};
    use crate::imputation::lignes::lignes_a_imputer;
    use compta_core::{ParametresMontant, TauxTva};

    /// Pays réel (taux normal du paquet) et pays fictif `ZZ` (taux inventé, devise `ZZD`).
    struct Cas {
        taux: &'static str,
        devise: &'static str,
    }
    const SENEGAL: Cas = Cas {
        taux: "18",
        devise: "XOF",
    };
    const ZZ: Cas = Cas {
        taux: "7.5",
        devise: "ZZD",
    };

    fn json(cas: &Cas, devise_doc: &str, base: &str, tva: &str, ttc: &str) -> String {
        format!(
            r#"{{"version":1,"type_document":"facture_achat","numero":"F-1","date":"2026-03-10",
            "echeance":"2026-04-10","emetteur":{{"nom":"Dupont SARL"}},
            "lignes":[{{"designation":"Lot","quantite":"1","prix_unitaire":"{base}",
                        "montant_ht":"{base}","taux_tva":"{t}"}}],
            "total_ht":"{base}","tva":[{{"taux":"{t}","montant":"{tva}"}}],
            "total_ttc":"{ttc}","devise":"{devise_doc}"}}"#,
            t = cas.taux
        )
    }

    fn tiers(plan: &PlanComptes) -> TiersLu {
        // Compte collectif des données : premier compte collectif sous les troncs de la ligne de
        // tiers de l'écriture type d'achat (aucun numéro écrit ici).
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let troncs = types[0]
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Tiers)
            .map(|l| l.troncs().to_vec())
            .unwrap();
        let collectif = premier_compte_sous(plan, &troncs, |c| {
            plan.compte(c)
                .is_some_and(compta_core::Compte::est_collectif)
        })
        .unwrap()
        .to_string();
        TiersLu {
            id: Uuid::from_u128(7),
            nom: "Dupont SARL".to_owned(),
            genre: "fournisseur".to_owned(),
            compte_collectif: collectif,
        }
    }

    fn compte_de(code_type: &str) -> NumeroCompte {
        let d = donnees();
        let types = types_du_document(&d.ecritures, "facture_achat");
        let t = types.iter().find(|t| t.code() == code_type).unwrap();
        comptes_candidats(&plan(), &[t])[0].clone()
    }

    #[allow(clippy::too_many_arguments)] // Montage d'un cas de test : une ligne par dépendance.
    fn entree<'a>(
        cas: &Cas,
        plan: &'a PlanComptes,
        journaux: &'a Journaux,
        donnees: &'a Donnees,
        facture: &'a Facture,
        lignes: &'a [LigneALire],
        tiers: &'a TiersLu,
        choix: &'a Choix,
    ) -> Entree<'a> {
        Entree {
            plan,
            journaux,
            donnees,
            document: "facture_achat",
            nature: NatureDocument::Achat,
            nature_piece: NaturePiece::Facture,
            facture,
            lignes,
            tiers,
            tenue: DeviseTenue::nouvelle(Devise::parse(cas.devise).unwrap(), 2).unwrap(),
            cours: None,
            compte_ecart_change: None,
            version_parametres: None,
            choix,
        }
    }

    fn choix(etage: Etage, comptes: Vec<NumeroCompte>) -> Choix {
        Choix {
            etage,
            journal: None,
            comptes,
            alertes_modele: Vec::new(),
            compte_tva: None,
            regle: None,
        }
    }

    fn assembler_cas(
        cas: &Cas,
        doc: &str,
        comptes: Vec<NumeroCompte>,
    ) -> Result<Assemblee, &'static str> {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let f = facture(doc, cas.devise);
        let lignes = lignes_a_imputer(&f).unwrap();
        let tiers = tiers(&plan);
        let c = choix(Etage::Modele, comptes);
        assembler(&entree(
            cas, &plan, &journaux, &donnees, &f, &lignes, &tiers, &c,
        ))
    }

    #[test]
    fn une_facture_d_achat_donne_une_ecriture_equilibree_recalculee_pour_chaque_pays() {
        for cas in [&SENEGAL, &ZZ] {
            let base = "100000.00";
            let tva = if cas.taux == "18" {
                "18000.00"
            } else {
                "7500.00"
            };
            let ttc = if cas.taux == "18" {
                "118000.00"
            } else {
                "107500.00"
            };
            // Le TTC du document est volontairement faux : le montant de l'écriture est recalculé.
            let a = assembler_cas(
                cas,
                &json(cas, cas.devise, base, "1.00", "999.00"),
                vec![compte_de("achat_marchandises")],
            )
            .unwrap();
            assert_eq!(a.type_code, "achat_marchandises");
            assert_eq!(a.journal.as_str(), "AC");
            assert_eq!(
                a.proposition.totaux().ht,
                Decimal::from_str_exact(base).unwrap()
            );
            assert_eq!(
                a.proposition.totaux().tva,
                Decimal::from_str_exact(tva).unwrap()
            );
            assert_eq!(
                a.proposition.totaux().ttc,
                Decimal::from_str_exact(ttc).unwrap()
            );
            let lignes = a.proposition.ecriture().lignes();
            assert_eq!(lignes.len(), 3);
            let debit: Decimal = lignes.iter().map(compta_core::Ligne::debit).sum();
            let credit: Decimal = lignes.iter().map(compta_core::Ligne::credit).sum();
            assert_eq!(debit, credit);
            assert!(
                lignes
                    .iter()
                    .any(|l| l.tiers().is_some() && l.sens() == Sens::Credit)
            );
            assert_eq!(
                a.echeance.map(|d| d.to_string()),
                Some("2026-04-10".to_owned())
            );
            assert!(!a.echeance_ecartee);
        }
    }

    #[test]
    fn deux_comptes_de_types_differents_ne_font_pas_une_ecriture() {
        let doc = r#"{"version":1,"type_document":"facture_achat","date":"2026-03-10",
            "emetteur":{"nom":"Dupont SARL"},
            "lignes":[{"designation":"A","montant_ht":"100.00","taux_tva":"18"},
                      {"designation":"B","montant_ht":"50.00","taux_tva":"18"}],
            "devise":"XOF"}"#;
        let r = assembler_cas(
            &SENEGAL,
            doc,
            vec![
                compte_de("achat_marchandises"),
                compte_de("services_exterieurs"),
            ],
        );
        assert_eq!(r.err(), Some("imputation_incompatible"));
    }

    #[test]
    fn un_tiers_d_un_autre_type_que_celui_de_l_ecriture_type_replie_en_manuel() {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let f = facture(&json(&SENEGAL, "XOF", "100.00", "18.00", "118.00"), "XOF");
        let lignes = lignes_a_imputer(&f).unwrap();
        let mut t = tiers(&plan);
        t.genre = "client".to_owned();
        let c = choix(Etage::Modele, vec![compte_de("achat_marchandises")]);
        let r = assembler(&entree(
            &SENEGAL, &plan, &journaux, &donnees, &f, &lignes, &t, &c,
        ));
        assert_eq!(r.err(), Some("tiers_inconnu"));
    }

    #[test]
    fn un_journal_inconnu_ou_d_un_autre_type_n_est_jamais_devine() {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let f = facture(&json(&SENEGAL, "XOF", "100.00", "18.00", "118.00"), "XOF");
        let lignes = lignes_a_imputer(&f).unwrap();
        let t = tiers(&plan);
        let mut c = choix(Etage::Modele, vec![compte_de("achat_marchandises")]);
        c.journal = Some(CodeJournal::parse("VT").unwrap());
        let r = assembler(&entree(
            &SENEGAL, &plan, &journaux, &donnees, &f, &lignes, &t, &c,
        ));
        assert_eq!(r.err(), Some("journal_indetermine"));
    }

    #[test]
    fn une_devise_etrangere_sans_cours_n_est_ni_effacee_ni_convertie() {
        // Devise ZZE déclarée, devise de tenue ZZD : le constructeur refuse (cours requis), la
        // pièce est repliée avec un code explicite ; la devise n'est jamais ramenée à celle de
        // tenue.
        let r = assembler_cas(
            &ZZ,
            &json(&ZZ, "ZZE", "100.00", "7.50", "107.50"),
            vec![compte_de("achat_marchandises")],
        );
        assert_eq!(r.err(), Some("devise_sans_cours"));
    }

    fn cours_demi() -> Cours {
        Cours::nouveau(Decimal::new(5, 1)).unwrap()
    }

    #[test]
    fn un_ecart_de_change_exige_le_compte_du_dossier_et_jamais_un_numero_invente() {
        // Tenue sans décimale, devise du document à deux décimales, cours 0,5 : les arrondis par
        // ligne laissent un écart (cas de `compta_core::proposition`).
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let doc = r#"{"version":1,"type_document":"facture_achat","date":"2026-03-10",
            "emetteur":{"nom":"Dupont SARL"},
            "lignes":[{"designation":"A","montant_ht":"3.00"},{"designation":"B","montant_ht":"3.00"}],
            "devise":"ZZE"}"#;
        let document = facture(doc, "ZZD");
        let lignes = lignes_a_imputer(&document).unwrap();
        let fournisseur = tiers(&plan);
        let compte = compte_de("achat_marchandises");
        let selection = choix(Etage::Modele, vec![compte.clone(), compte]);
        let tenue = DeviseTenue::nouvelle(Devise::parse("ZZD").unwrap(), 0).unwrap();
        let mut e = entree(
            &ZZ,
            &plan,
            &journaux,
            &donnees,
            &document,
            &lignes,
            &fournisseur,
            &selection,
        );
        e.tenue = tenue;
        e.cours = Some(cours_demi());
        assert_eq!(assembler(&e).err(), Some("ecart_change_absent"));
        // Le dossier désigne un compte d'écart : l'écriture est construite, avec sa ligne d'écart.
        let ecart = plan
            .comptes()
            .find(|c| {
                !c.est_collectif()
                    && plan.compte_de_mouvement_actif(c.numero()).is_ok()
                    && c.numero() != &compte_de("achat_marchandises")
            })
            .unwrap()
            .numero()
            .clone();
        e.compte_ecart_change = Some(ecart.clone());
        let a = assembler(&e).unwrap();
        assert!(a.proposition.en_devise_etrangere());
        assert_eq!(
            a.proposition.ecart_de_change().map(|x| x.compte.clone()),
            Some(ecart)
        );
    }

    #[test]
    fn une_echeance_anterieure_a_la_date_du_document_est_ecartee_avec_alerte() {
        let doc =
            json(&SENEGAL, "XOF", "100.00", "18.00", "118.00").replace("2026-04-10", "2026-03-01");
        let a = assembler_cas(&SENEGAL, &doc, vec![compte_de("achat_marchandises")]).unwrap();
        assert_eq!(a.echeance, None);
        assert!(a.echeance_ecartee);
    }

    fn collectif_sous_les_troncs_de(
        document: &str,
        plan: &PlanComptes,
    ) -> (Vec<NumeroCompte>, NumeroCompte) {
        let d = donnees();
        let types = types_du_document(&d.ecritures, document);
        let troncs = types[0]
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Tiers)
            .map(|l| l.troncs().to_vec())
            .unwrap();
        let compte = premier_compte_sous(plan, &troncs, |c| {
            plan.compte(c)
                .is_some_and(compta_core::Compte::est_collectif)
        })
        .unwrap();
        (troncs, compte)
    }

    fn assembler_avec_tiers(
        plan: &PlanComptes,
        tiers: &TiersLu,
    ) -> Result<Assemblee, &'static str> {
        let journaux = journaux(plan);
        let donnees = donnees();
        let f = facture(&json(&SENEGAL, "XOF", "100.00", "18.00", "118.00"), "XOF");
        let lignes = lignes_a_imputer(&f).unwrap();
        let c = choix(Etage::Modele, vec![compte_de("achat_marchandises")]);
        assembler(&entree(
            &SENEGAL, plan, &journaux, &donnees, &f, &lignes, tiers, &c,
        ))
    }

    #[test]
    fn le_compte_collectif_d_un_autre_type_de_tiers_n_est_jamais_substitue() {
        // Le collectif d'un client sur une facture d'achat : refus, pas de repli sur un autre compte.
        let plan = plan();
        let (_, client) = collectif_sous_les_troncs_de("facture_vente", &plan);
        let mut tiers = tiers(&plan);
        tiers.compte_collectif = client.to_string();
        assert_eq!(
            assembler_avec_tiers(&plan, &tiers).err(),
            Some("compte_tiers_absent")
        );
        // Un compte inconnu ou mal formé : même refus.
        tiers.compte_collectif = "pas un compte".to_owned();
        assert_eq!(
            assembler_avec_tiers(&plan, &tiers).err(),
            Some("compte_tiers_absent")
        );
    }

    #[test]
    fn un_compte_de_tiers_archive_ou_de_regroupement_est_refuse() {
        let mut plan = plan();
        let tiers = tiers(&plan);
        assert!(assembler_avec_tiers(&plan, &tiers).is_ok());
        // Un compte de regroupement (il a des comptes enfants) : le tronc lui-même.
        let (troncs, collectif) = collectif_sous_les_troncs_de("facture_achat", &plan);
        let mut regroupement = tiers.clone();
        regroupement.compte_collectif = troncs[0].to_string();
        assert!(plan.compte_de_mouvement_actif(&troncs[0]).is_err());
        assert_eq!(
            assembler_avec_tiers(&plan, &regroupement).err(),
            Some("compte_tiers_absent")
        );
        // Archivé : refusé aussi.
        plan.desactiver(&collectif).unwrap();
        assert_eq!(
            assembler_avec_tiers(&plan, &tiers).err(),
            Some("compte_tiers_absent")
        );
    }

    #[test]
    fn les_controles_prealables_ne_lisent_pas_le_choix_et_refusent_avant_l_appel() {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let vide = choix(Etage::Modele, Vec::new());
        let f = facture(&json(&SENEGAL, "XOF", "100.00", "18.00", "118.00"), "XOF");
        let lignes = lignes_a_imputer(&f).unwrap();
        let fournisseur = tiers(&plan);
        let e = entree(
            &SENEGAL,
            &plan,
            &journaux,
            &donnees,
            &f,
            &lignes,
            &fournisseur,
            &vide,
        );
        assert_eq!(controles_prealables(&e), Ok(()));
        // Tiers d'un autre type que celui de l'écriture type.
        let mut client = fournisseur.clone();
        client.genre = "client".to_owned();
        let e = entree(
            &SENEGAL, &plan, &journaux, &donnees, &f, &lignes, &client, &vide,
        );
        assert_eq!(controles_prealables(&e), Err("tiers_inconnu"));
        // Compte du tiers hors des troncs.
        let (_, vente) = collectif_sous_les_troncs_de("facture_vente", &plan);
        let mut hors = fournisseur.clone();
        hors.compte_collectif = vente.to_string();
        let e = entree(
            &SENEGAL, &plan, &journaux, &donnees, &f, &lignes, &hors, &vide,
        );
        assert_eq!(controles_prealables(&e), Err("compte_tiers_absent"));
        // Devise étrangère sans cours : refus avant tout appel ; avec cours, la devise passe.
        let etrangere = facture(&json(&ZZ, "ZZE", "100.00", "7.50", "107.50"), "ZZD");
        let lignes_e = lignes_a_imputer(&etrangere).unwrap();
        let mut e = entree(
            &ZZ,
            &plan,
            &journaux,
            &donnees,
            &etrangere,
            &lignes_e,
            &fournisseur,
            &vide,
        );
        assert_eq!(controles_prealables(&e), Err("devise_sans_cours"));
        e.cours = Some(cours_demi());
        assert_eq!(controles_prealables(&e), Ok(()));
        // Aucun journal du type attendu : refus avant l'appel.
        let sans_journal = Journaux::new();
        let e = entree(
            &SENEGAL,
            &plan,
            &sans_journal,
            &donnees,
            &f,
            &lignes,
            &fournisseur,
            &vide,
        );
        assert_eq!(controles_prealables(&e), Err("journal_indetermine"));
    }

    #[test]
    fn une_devise_absente_du_document_leve_l_alerte_devise_absente() {
        let mut score = None;
        for absente in [false, true] {
            let plan = plan();
            let journaux = journaux(&plan);
            let donnees = donnees();
            let f = facture(&json(&SENEGAL, "XOF", "100.00", "18.00", "118.00"), "XOF");
            let lignes = lignes_a_imputer(&f).unwrap();
            let fournisseur = tiers(&plan);
            let c = choix(Etage::Modele, vec![compte_de("achat_marchandises")]);
            let a = assembler(&entree(
                &SENEGAL,
                &plan,
                &journaux,
                &donnees,
                &f,
                &lignes,
                &fournisseur,
                &c,
            ))
            .unwrap();
            let evaluation = evaluer(&EntreeScore {
                assemblee: &a,
                controles: &controles_reussis(),
                lecture: QualiteLecture::Lisible,
                champ_illisible: false,
                devise_absente: absente,
                avoir_deduit_du_total: false,
                qualite_image: &image_suffisante(),
                choix: &c,
                tiers: fournisseur.id,
                historique: &[],
                parametres_montant: ParametresMontant::DE_DEPART,
                seuil_immobilisation: None,
                bases: &[Decimal::from(100)],
                coordonnees_lues: &[],
                coordonnees_tiers: &[],
            });
            score = Some(evaluation.alertes.contains(&"devise_absente".to_owned()));
            assert_eq!(score, Some(absente));
        }
        assert_eq!(score, Some(true));
    }

    fn evaluer_cas(
        etage: Etage,
        historique: &[EcritureHistorique],
        controles: &RapportControles,
        alertes_modele: Vec<AlerteModele>,
        seuil: Option<Decimal>,
    ) -> Evaluation {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let f = facture(
            &json(&SENEGAL, "XOF", "100000.00", "18000.00", "118000.00"),
            "XOF",
        );
        let lignes = lignes_a_imputer(&f).unwrap();
        let t = tiers(&plan);
        let mut c = choix(etage, vec![compte_de("achat_marchandises")]);
        c.alertes_modele = alertes_modele;
        let a = assembler(&entree(
            &SENEGAL, &plan, &journaux, &donnees, &f, &lignes, &t, &c,
        ))
        .unwrap();
        evaluer(&EntreeScore {
            assemblee: &a,
            controles,
            lecture: QualiteLecture::Lisible,
            champ_illisible: false,
            devise_absente: false,
            avoir_deduit_du_total: false,
            qualite_image: &image_suffisante(),
            choix: &c,
            tiers: t.id,
            historique,
            parametres_montant: ParametresMontant::DE_DEPART,
            seuil_immobilisation: seuil,
            bases: &[Decimal::from(100_000)],
            coordonnees_lues: &[],
            coordonnees_tiers: &[],
        })
    }

    fn image_suffisante() -> EvaluationImage {
        EvaluationImage {
            classe: compta_core::QualiteImage::Suffisante,
            defauts: Vec::new(),
        }
    }

    fn controles_reussis() -> RapportControles {
        let mut r = RapportControles::vide();
        for c in [
            CodeControle::Arithmetique,
            CodeControle::Devise,
            CodeControle::TtcRecalcule,
        ] {
            r.ajouter(ResultatControle {
                controle: c,
                issue: Issue::Reussi,
            });
        }
        r
    }

    #[test]
    fn le_modele_seul_ne_donne_jamais_un_niveau_eleve() {
        let e = evaluer_cas(Etage::Modele, &[], &controles_reussis(), vec![], None);
        assert_ne!(e.niveau, Niveau::Eleve);
        assert_ne!(e.raisons.len(), 0);
    }

    #[test]
    fn l_alerte_du_modele_figure_dans_les_alertes_et_abaisse_le_niveau() {
        let sans = evaluer_cas(Etage::Regle, &[], &controles_reussis(), vec![], None);
        let avec = evaluer_cas(
            Etage::Regle,
            &[],
            &controles_reussis(),
            vec![AlerteModele::CcaProbable],
            None,
        );
        assert!(avec.niveau <= sans.niveau);
        assert!(avec.alertes.contains(&"cca_probable".to_owned()));
        // Une alerte du modèle ne relève jamais le niveau.
        let refus = evaluer_cas(
            Etage::Modele,
            &[],
            &controles_reussis(),
            vec![AlerteModele::CompteACreer],
            None,
        );
        assert_eq!(refus.niveau, Niveau::Faible);
    }

    #[test]
    fn le_seuil_d_immobilisation_du_dossier_declenche_l_alerte_du_code_et_sans_seuil_elle_est_inactive()
     {
        let sans = evaluer_cas(Etage::Regle, &[], &controles_reussis(), vec![], None);
        assert!(!sans.alertes.contains(&"immobilisation_probable".to_owned()));
        let avec = evaluer_cas(
            Etage::Regle,
            &[],
            &controles_reussis(),
            vec![],
            Some(Decimal::from(50_000)),
        );
        assert!(avec.alertes.contains(&"immobilisation_probable".to_owned()));
        assert_ne!(avec.niveau, Niveau::Eleve);
    }

    #[test]
    fn un_controle_requis_non_execute_donne_faible() {
        let e = evaluer_cas(Etage::Regle, &[], &RapportControles::vide(), vec![], None);
        assert_eq!(e.niveau, Niveau::Faible);
    }

    #[test]
    fn le_rapport_ajoute_le_ttc_recalcule_et_signale_une_divergence() {
        let r = rapport(
            vec![],
            Some(Decimal::from(100)),
            Decimal::from(120),
            Tolerance::NULLE,
        );
        assert!(
            r.resultats()
                .iter()
                .any(|x| x.controle == CodeControle::TtcRecalcule && x.issue == Issue::Echec)
        );
        let sans = rapport(vec![], None, Decimal::from(120), Tolerance::NULLE);
        assert!(
            sans.resultats().iter().any(
                |x| x.controle == CodeControle::TtcRecalcule && x.issue == Issue::NonApplicable
            )
        );
    }

    #[test]
    fn les_taux_se_lisent_en_forme_canonique() {
        assert!(TauxTva::parse("7.5").is_ok());
    }

    // --- Avoirs (L4-40, PR 9b) : contre-passation de la facture, mêmes comptes, sens inversé ---

    /// Opération d'un cas d'avoir : codes de document, type d'écriture, genre du tiers.
    struct Operation {
        facture: &'static str,
        avoir: &'static str,
        type_facture: &'static str,
        type_avoir: &'static str,
        genre: &'static str,
        nature: NatureDocument,
        emetteur_ou_destinataire: &'static str,
    }
    const ACHAT: Operation = Operation {
        facture: "facture_achat",
        avoir: "avoir_achat",
        type_facture: "achat_marchandises",
        type_avoir: "avoir_achat_marchandises",
        genre: "fournisseur",
        nature: NatureDocument::Achat,
        emetteur_ou_destinataire: "emetteur",
    };
    const VENTE: Operation = Operation {
        facture: "facture_vente",
        avoir: "avoir_vente",
        type_facture: "vente_marchandises",
        type_avoir: "avoir_vente_marchandises",
        genre: "client",
        nature: NatureDocument::Vente,
        emetteur_ou_destinataire: "destinataire",
    };

    fn type_de(t: &Operation, avoir: bool) -> ia::TypeDocument {
        match (t.nature, avoir) {
            (NatureDocument::Achat, false) => ia::TypeDocument::FactureAchat,
            (NatureDocument::Achat, true) => ia::TypeDocument::AvoirAchat,
            (NatureDocument::Vente, false) => ia::TypeDocument::FactureVente,
            (NatureDocument::Vente, true) => ia::TypeDocument::AvoirVente,
        }
    }

    fn json_piece(
        t: &Operation,
        avoir: bool,
        cas: &Cas,
        base: &str,
        tva: &str,
        ttc: &str,
    ) -> String {
        let code = if avoir { t.avoir } else { t.facture };
        format!(
            r#"{{"version":1,"type_document":"{code}","numero":"X-1","date":"2026-03-10",
            "{partie}":{{"nom":"Dupont SARL"}},
            "lignes":[{{"designation":"Lot","quantite":"1","prix_unitaire":"{base}",
                        "montant_ht":"{base}","taux_tva":"{t}"}}],
            "total_ht":"{base}","tva":[{{"taux":"{t}","montant":"{tva}"}}],
            "total_ttc":"{ttc}","devise":"{d}"}}"#,
            partie = t.emetteur_ou_destinataire,
            t = cas.taux,
            d = cas.devise,
        )
    }

    fn tiers_de(plan: &PlanComptes, t: &Operation) -> TiersLu {
        let d = donnees();
        let types = types_du_document(&d.ecritures, t.facture);
        let troncs = types[0]
            .lignes()
            .iter()
            .find(|l| l.categorie() == CategorieLigne::Tiers)
            .map(|l| l.troncs().to_vec())
            .unwrap();
        let collectif = premier_compte_sous(plan, &troncs, |c| {
            plan.compte(c)
                .is_some_and(compta_core::Compte::est_collectif)
        })
        .unwrap()
        .to_string();
        TiersLu {
            id: Uuid::from_u128(7),
            nom: "Dupont SARL".to_owned(),
            genre: t.genre.to_owned(),
            compte_collectif: collectif,
        }
    }

    /// Compte offert par l'écriture type `code_type` du document `document`.
    fn compte_du_type(document: &str, code_type: &str) -> NumeroCompte {
        let d = donnees();
        let types = types_du_document(&d.ecritures, document);
        let t = types.iter().find(|t| t.code() == code_type).unwrap();
        comptes_candidats(&plan(), &[t])[0].clone()
    }

    /// Assemble la facture ou l'avoir de l'opération, sur le compte donné.
    fn assembler_piece(
        t: &Operation,
        avoir: bool,
        cas: &Cas,
        base: &str,
        compte: NumeroCompte,
    ) -> Result<Assemblee, &'static str> {
        let plan = plan();
        let journaux = journaux(&plan);
        let donnees = donnees();
        let tva = "0.00";
        let f = crate::imputation::essais::piece(
            &json_piece(t, avoir, cas, base, tva, base),
            type_de(t, avoir),
            cas.devise,
        );
        let lignes = lignes_a_imputer(&f).unwrap();
        let tiers = tiers_de(&plan, t);
        let c = choix(Etage::Modele, vec![compte]);
        let mut e = entree(cas, &plan, &journaux, &donnees, &f, &lignes, &tiers, &c);
        e.document = if avoir { t.avoir } else { t.facture };
        e.nature = t.nature;
        e.nature_piece = if avoir {
            NaturePiece::Avoir
        } else {
            NaturePiece::Facture
        };
        assembler(&e)
    }

    /// (compte, sens, montant) de chaque ligne, triées.
    fn lignes_de(a: &Assemblee) -> Vec<(String, Sens, Decimal)> {
        let mut v: Vec<_> = a
            .proposition
            .ecriture()
            .lignes()
            .iter()
            .map(|l| (l.compte().to_string(), l.sens(), l.debit().max(l.credit())))
            .collect();
        v.sort();
        v
    }

    fn inverse(s: Sens) -> Sens {
        match s {
            Sens::Debit => Sens::Credit,
            Sens::Credit => Sens::Debit,
        }
    }

    #[test]
    fn un_avoir_est_la_contre_passation_de_la_facture_pour_chaque_operation_et_chaque_pays() {
        for cas in [&SENEGAL, &ZZ] {
            for t in [&ACHAT, &VENTE] {
                let compte = compte_du_type(t.facture, t.type_facture);
                // Le compte offert par l'avoir est celui de la facture (D3 : contre-passer le compte
                // de la facture).
                assert_eq!(compte_du_type(t.avoir, t.type_avoir), compte, "{}", t.avoir);
                let facture = assembler_piece(t, false, cas, "100000.00", compte.clone()).unwrap();
                let avoir = assembler_piece(t, true, cas, "100000.00", compte).unwrap();
                assert_eq!(avoir.type_code, t.type_avoir);
                assert_eq!(facture.type_code, t.type_facture);
                assert_eq!(avoir.journal, facture.journal);
                let (f, a) = (lignes_de(&facture), lignes_de(&avoir));
                assert_eq!(f.len(), a.len());
                // Mêmes comptes, mêmes montants, sens inversé sur chaque ligne.
                let mut miroir: Vec<_> = f
                    .iter()
                    .map(|(c, s, m)| (c.clone(), inverse(*s), *m))
                    .collect();
                miroir.sort();
                assert_eq!(a, miroir, "{} {}", t.avoir, cas.devise);
                // Équilibrée, montants positifs.
                let debit: Decimal = avoir
                    .proposition
                    .ecriture()
                    .lignes()
                    .iter()
                    .map(compta_core::Ligne::debit)
                    .sum();
                let credit: Decimal = avoir
                    .proposition
                    .ecriture()
                    .lignes()
                    .iter()
                    .map(compta_core::Ligne::credit)
                    .sum();
                assert_eq!(debit, credit);
                assert!(a.iter().all(|(_, _, m)| *m > Decimal::ZERO));
                // Compte du tiers : 401x au débit (avoir d'achat), 411x au crédit (avoir de vente).
                let tiers: Vec<_> = avoir
                    .proposition
                    .ecriture()
                    .lignes()
                    .iter()
                    .filter(|l| l.tiers().is_some())
                    .collect();
                assert_eq!(tiers.len(), 1);
                let attendu = if t.nature == NatureDocument::Achat {
                    Sens::Debit
                } else {
                    Sens::Credit
                };
                assert_eq!(tiers[0].sens(), attendu, "{}", t.avoir);
            }
        }
    }

    #[test]
    fn une_tva_d_avoir_est_sur_le_meme_compte_que_celle_de_la_facture_sens_inverse() {
        for cas in [&SENEGAL, &ZZ] {
            for t in [&ACHAT, &VENTE] {
                let compte = compte_du_type(t.facture, t.type_facture);
                let plan = plan();
                let journaux = journaux(&plan);
                let donnees = donnees();
                let ligne_tva = |avoir: bool| {
                    let f = crate::imputation::essais::piece(
                        &json_piece(t, avoir, cas, "1000.00", "0.00", "1000.00"),
                        type_de(t, avoir),
                        cas.devise,
                    );
                    let lignes = lignes_a_imputer(&f).unwrap();
                    let tiers = tiers_de(&plan, t);
                    let c = choix(Etage::Modele, vec![compte.clone()]);
                    let mut e = entree(cas, &plan, &journaux, &donnees, &f, &lignes, &tiers, &c);
                    e.document = if avoir { t.avoir } else { t.facture };
                    e.nature = t.nature;
                    e.nature_piece = if avoir {
                        NaturePiece::Avoir
                    } else {
                        NaturePiece::Facture
                    };
                    let a = assembler(&e).unwrap();
                    let tva: Vec<_> = a
                        .proposition
                        .ecriture()
                        .lignes()
                        .iter()
                        .filter(|l| donnees.comptes_tva.role(l.compte()).is_some())
                        .map(|l| (l.compte().to_string(), l.sens()))
                        .collect();
                    tva
                };
                let (f, a) = (ligne_tva(false), ligne_tva(true));
                assert_eq!(f.len(), 1, "taux {} : une ligne de TVA", cas.taux);
                assert_eq!(a.len(), 1);
                assert_eq!(a[0].0, f[0].0, "même compte de TVA");
                assert_eq!(a[0].1, inverse(f[0].1), "sens inversé");
            }
        }
    }

    #[test]
    fn un_avoir_non_ventile_est_le_seul_a_offrir_un_compte_a_sens_inverse() {
        // Le compte de la facture est refusé par le type « non ventilé », et réciproquement : un
        // choix qui mélange les deux familles ne fait pas une écriture (D3).
        let ventile = compte_du_type("avoir_achat", "avoir_achat_marchandises");
        let non_ventile = compte_du_type("avoir_achat", "avoir_achat_non_ventile");
        assert_ne!(ventile, non_ventile);
        let a = assembler_piece(&ACHAT, true, &SENEGAL, "1000.00", non_ventile.clone()).unwrap();
        assert_eq!(a.type_code, "avoir_achat_non_ventile");
        // Une facture d'achat ne peut jamais imputer ce compte : aucun type de facture ne l'admet.
        assert_eq!(
            assembler_piece(&ACHAT, false, &SENEGAL, "1000.00", non_ventile.clone()).err(),
            Some("imputation_incompatible")
        );
        // Deux lignes de familles différentes : aucun type ne les admet toutes les deux.
        let plan = plan();
        let d = donnees();
        let types = types_du_document(&d.ecritures, "avoir_achat");
        assert!(type_pour(&plan, &types, &[ventile, non_ventile]).is_none());
    }

    /// Exigence de la PR 6d : un tronc couvre ses descendants du plan (le tronc des achats de
    /// marchandises couvre le compte des rabais obtenus, de sens normal inverse ; celui des
    /// ventes, le compte des rabais accordés). Un avoir n'impute jamais l'un de ces comptes par
    /// un type ventilé, et une facture ne l'impute jamais : seul le type « non ventilé » l'admet
    /// (D3). Le filtre vient du sens normal d'après le plan, jamais d'un numéro codé.
    #[test]
    fn un_avoir_ne_confond_jamais_le_compte_de_rabais_avec_celui_de_son_tronc() {
        let plan = plan();
        let d = donnees();
        for t in [&ACHAT, &VENTE] {
            let types = types_du_document(&d.ecritures, t.avoir);
            let (non_ventile, ventiles): (Vec<_>, Vec<_>) = types
                .iter()
                .copied()
                .partition(|x| x.code().ends_with("non_ventile"));
            assert_eq!(non_ventile.len(), 1, "{}", t.avoir);
            let par_ventile = comptes_candidats(&plan, &ventiles);
            let rabais = comptes_candidats(&plan, &non_ventile);
            assert_ne!(rabais.len(), 0);
            // Le plan couvre bien ces comptes par un tronc de charge ou de produit ventilé : sans
            // le filtre par le sens, ils seraient offerts deux fois.
            let troncs: Vec<String> = ventiles
                .iter()
                .flat_map(|x| x.lignes())
                .flat_map(syscohada::LigneType::troncs)
                .map(ToString::to_string)
                .collect();
            assert!(
                rabais
                    .iter()
                    .any(|c| troncs.iter().any(|tr| c.to_string().starts_with(tr))),
                "{} : un compte de rabais est sous un tronc ventilé",
                t.avoir
            );
            for c in &rabais {
                assert!(
                    !par_ventile.contains(c),
                    "{} : {c} offert deux fois",
                    t.avoir
                );
                for cas in [&SENEGAL, &ZZ] {
                    // Facture : jamais ; avoir : par le seul type « non ventilé ».
                    assert_eq!(
                        assembler_piece(t, false, cas, "1000.00", c.clone()).err(),
                        Some("imputation_incompatible"),
                        "{} sur {c}",
                        t.facture
                    );
                    let a = assembler_piece(t, true, cas, "1000.00", c.clone()).unwrap();
                    assert!(a.type_code.ends_with("non_ventile"), "{}", a.type_code);
                }
            }
            // Chaque compte ventilé (des types dont le compte de tiers est celui du tiers du test :
            // l'immobilisation passe par un autre collectif) est contre-passé par un type ventilé,
            // jamais par le type « non ventilé », et l'écriture reste équilibrée.
            let tiers = tiers_de(&plan, t);
            let du_tiers: Vec<&EcritureType> = ventiles
                .iter()
                .copied()
                .filter(|x| compte_du_tiers(&plan, &tiers, x).is_ok())
                .collect();
            assert_ne!(du_tiers.len(), 0);
            for c in &comptes_candidats(&plan, &du_tiers) {
                for cas in [&SENEGAL, &ZZ] {
                    let a = assembler_piece(t, true, cas, "1000.00", c.clone())
                        .unwrap_or_else(|e| panic!("{} sur {c} : {e}", t.avoir));
                    assert!(!a.type_code.ends_with("non_ventile"), "{c}");
                    let l = lignes_de(&a);
                    let somme =
                        |s: Sens| l.iter().filter(|x| x.1 == s).map(|x| x.2).sum::<Decimal>();
                    assert_eq!(somme(Sens::Debit), somme(Sens::Credit));
                }
            }
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

        /// Pour des bases quelconques, l'avoir d'une opération est le miroir exact de la facture :
        /// équilibré, mêmes comptes et mêmes montants, sens inversé sur chaque ligne.
        #[test]
        fn l_avoir_est_toujours_le_miroir_equilibre_de_la_facture(
            centimes in 1_i64..10_000_000_000,
            achat in proptest::prelude::any::<bool>(),
            sn in proptest::prelude::any::<bool>(),
        ) {
            let t = if achat { &ACHAT } else { &VENTE };
            let cas = if sn { &SENEGAL } else { &ZZ };
            let base = Decimal::new(centimes, 2).to_string();
            let compte = compte_du_type(t.facture, t.type_facture);
            let facture = assembler_piece(t, false, cas, &base, compte.clone()).unwrap();
            let avoir = assembler_piece(t, true, cas, &base, compte).unwrap();
            let mut miroir: Vec<_> = lignes_de(&facture)
                .into_iter()
                .map(|(c, s, m)| (c, inverse(s), m))
                .collect();
            miroir.sort();
            proptest::prop_assert_eq!(lignes_de(&avoir), miroir);
            let lignes = avoir.proposition.ecriture().lignes();
            let debit: Decimal = lignes.iter().map(compta_core::Ligne::debit).sum();
            let credit: Decimal = lignes.iter().map(compta_core::Ligne::credit).sum();
            proptest::prop_assert_eq!(debit, credit);
        }
    }
}
