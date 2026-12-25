//! Évaluation de la **déduplication** (spec §22.2 : « doublons non détectés ≤ 1 % », « fusions à
//! tort ≤ 2 % » ; ADR 0043 point 2 ; ADR 0040 couches 2 à 4).
//!
//! # Ce qui est mesuré
//! L'unité est la **paire de pièces** (`docs/lots/L4.md`, « Évaluations » : « 299 paires de
//! doublons », « 149 paires distinctes »). Chaque pièce passe par le modèle (classification puis
//! extraction : [`Harnais::lire`]) ; la proposition est calculée par **les mêmes fonctions que le
//! pipeline** : `api::doublon::{cle_logique, proposer, cle_achat_recu, cle_achat_facture,
//! proposer_achats_payes}`, `api::avis::apparier`, `api::extraction::releve::construire`,
//! `api::imputation::reconnaissance::reconnaitre`. Seule la recherche des candidats (une requête
//! SQL dans le pipeline) est remplacée par la paire elle-même.
//! - **Doublon non détecté** : une paire qui est le même document (ou le même mouvement, ou le
//!   même achat) sans la proposition **attendue**. Couche 3 : le lien vers la bonne ligne du
//!   relevé existe, **quelle que soit la force** (la production écrit un lien dès qu'une ligne est
//!   retenue : `liens_proposes`) ; la **force** rendue par `apparier` (référence prouvée, ou
//!   montant et date seuls) est une mesure **séparée** (`force_avis`), sans seuil.
//! - **Fusion à tort** : une paire **distincte** pour laquelle une proposition est faite.
//! - Une paire **ambiguë** (deux lignes de relevé de même montant, toutes deux dans la fenêtre de
//!   dates de l'avis, aucune référence) est proposée **vers toutes les lignes** : le code ne
//!   tranche jamais (doc de `api::avis::apparier`). Elle est comptée à part, hors des deux
//!   seuils (choix Sigma : la proposition multiple est le comportement voulu, pas une fusion à
//!   tort), et sa **part** dans le jeu est plafonnée ([`AMBIGUS_MAX`], choix Sigma).
//!
//! # Limites déclarées
//! - **Paire isolée** : un seul candidat par pièce ; la sélection des candidats dans un dossier
//!   plein (borne `CANDIDATS_MAX`, tri par pertinence) n'est pas évaluée (elle est testée dans
//!   `api`).
//! - **Tiers reconnus par le nom** : la recherche d'un tiers par identifiant légal est une requête
//!   SQL de `api`, non rejouée ici (`reconnaitre` reçoit une liste d'identifiants vide).
//! - **Couche 1** (SHA-256 du fichier, ADR 0015) non mesurée : l'égalité de hachage de deux
//!   fichiers identiques serait une tautologie. Le « même fichier deux fois » est mesuré ici
//!   comme doublon **logique** (couche 2).
//! - **Un oracle ne mesure aucun modèle** : voir `docs/adr/0043` (amendement).
//!
//! # Sources de la règle (lues le 2026-12-23)
//! La clé de la couche 2 est « émetteur normalisé + numéro normalisé + **montant** » (spec §9.3,
//! `docs/lots/L4.md:58`, ADR 0040 point 2). Les paires « presque identiques » en découlent :
//! - **`montant_voisin`** (même numéro, montant décalé) : **distincte** ici parce que le montant
//!   fait partie de la clé de la spec. **Écart assumé avec les deux moteurs, qui la signalent** :
//!   Odoo (même référence et même année, `account/models/account_move.py:2155-2165`) et Tryton
//!   (même tiers et même référence, montant non comparé, `account_invoice/invoice.py:2226-2250`).
//!   Les deux convergent, mais la spec tranche : un numéro réutilisé pour un autre montant est une
//!   autre pièce (ou une erreur à corriger à la main), pas la même facture sous deux formes ;
//! - **`numero_different`** (même tiers, même montant, même date, numéros différents) : distincte
//!   ici (le numéro est exigé) ; Odoo la signale (`:2166-2176`), Tryton non (la référence doit être
//!   la même, `:2239`).
//!
use api::avis::{
    Appariement, AvisAApparier, FENETRE_PAR_DEFAUT_JOURS, Force, LigneCandidate,
    REFERENCE_MIN_PAR_DEFAUT, Sens2, apparier, liens_proposes, montant_et_date_lus, sens_et_tiers,
};
use api::base::imputation::TiersLu;
use api::doublon::{
    cle_achat_facture, cle_achat_recu, cle_logique, proposer, proposer_achats_payes,
};
use api::extraction::releve::construire;
use api::imputation::reconnaissance::reconnaitre;
use compta_core::{NatureDocument, NaturePiece};
use ia::schema::{Extraction, Partie};
use ia::valeurs::TexteCourt;
use ia::{FournisseurModele, TypeDocument};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::BTreeMap;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::alea::Alea;
use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::{
    DocumentSynthetique, NOMBRE_TIERS, fixe, generer, identifiant_tiers, manque, montant_tire,
    nom_du_dossier, nom_tiers,
};
use crate::harnais::Harnais;
use crate::mesure::{Mesure, NatureFournisseur};
use crate::pieces::{Piece, avis_de_reglement, generer_releve, recu_de_la_facture};
use crate::statistique::Echantillon;

/// Seuil de la spec §22.2 : doublons non détectés, au plus, en pourcent.
pub const NON_DETECTES_MAX: u32 = 1;
/// Seuil de la spec §22.2 : fusions à tort, au plus, en pourcent.
pub const FUSIONS_A_TORT_MAX: u32 = 2;
/// Plafond de la part de paires ambiguës dans le jeu, en pourcent : **choix Sigma**, sans source
/// (ni spec ni plan). Les paires ambiguës sont hors des deux seuils ci-dessus ; sans plafond, un
/// jeu pourrait y ranger ses cas difficiles. Au-delà, le rapport l'indique en tête.
pub const AMBIGUS_MAX: u32 = 5;

/// Couche de l'ADR 0040 mesurée ici.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Couche {
    /// Couche 2 : doublon logique (émetteur, numéro, montant).
    Logique,
    /// Couche 3 : avis de virement et ligne de relevé.
    AvisReleve,
    /// Couche 4 : reçu d'un achat déjà facturé.
    RecuFacture,
}

/// Vérité d'une paire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attendu {
    /// Le même document, mouvement ou achat : une proposition est attendue.
    Doublon,
    /// Deux pièces distinctes : aucune proposition.
    Distinct,
    /// Plusieurs lignes également plausibles (couche 3) : toutes proposées, aucune choisie.
    Ambigu,
}

/// Une paire à évaluer.
#[derive(Debug, Clone)]
pub struct Cas {
    /// Couche visée.
    pub couche: Couche,
    /// Nom de la variante (voir la table de ce module).
    pub variante: &'static str,
    /// Vérité.
    pub attendu: Attendu,
    /// Position de la première pièce dans [`JeuDedup::pieces`] (avis, reçu ou facture).
    pub a: usize,
    /// Position de la seconde (relevé, facture).
    pub b: usize,
    /// Couche 3 : rangs des lignes du relevé qui doivent être proposées (vide hors couche 3).
    pub lignes: Vec<usize>,
    /// Couche 3, paires doublons et ambiguës : force que `apparier` doit rendre (la référence de
    /// l'avis figure dans une seule ligne, ou seulement montant et date).
    pub force: Option<Force>,
}

/// Jeu de paires : toutes les pièces à plat (l'ordre est celui de l'évaluation, l'oracle le suit)
/// et les paires qui y renvoient.
#[derive(Debug, Clone, Default)]
pub struct JeuDedup {
    /// Pièces, index = position.
    pub pieces: Vec<Piece>,
    /// Paires.
    pub cas: Vec<Cas>,
}

/// Mesures d'une couche : paires doublons détectées, paires distinctes laissées seules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MesureCouche {
    /// Doublons : `reussis` = proposition attendue faite.
    pub doublons: Mesure,
    /// Distincts : `reussis` = aucune proposition.
    pub distincts: Mesure,
}

impl MesureCouche {
    fn somme(self, autre: Self) -> Self {
        let plus = |a: Mesure, b: Mesure| Mesure {
            reussis: a.reussis + b.reussis,
            total: a.total + b.total,
        };
        Self {
            doublons: plus(self.doublons, autre.doublons),
            distincts: plus(self.distincts, autre.distincts),
        }
    }
}

/// Résultat de l'évaluation de la déduplication.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RapportDedup {
    /// Fournisseur mesuré (`oracle-fictif` : aucun modèle n'est mesuré).
    pub fournisseur: String,
    /// Nature du fournisseur.
    pub nature: NatureFournisseur,
    /// Couche 2.
    pub logique: MesureCouche,
    /// Couche 3.
    pub avis_releve: MesureCouche,
    /// Couche 4.
    pub recu_facture: MesureCouche,
    /// Paires ambiguës : `reussis` = toutes les lignes plausibles proposées, aucune choisie.
    pub ambigus: Mesure,
    /// Couche 3, parmi les liens **détectés** (doublons et ambiguës) : `reussis` = la force
    /// rendue par `apparier` est celle attendue (référence prouvée, ou montant et date seuls).
    /// Mesure rapportée à part : sans seuil dans la spec §22.2 (le lien est proposé quelle que
    /// soit la force).
    pub force_avis: Mesure,
    /// Paires **doublons** par variante (la structure, l'unité indépendante) : `reussis` =
    /// détectées. Les ambiguës n'y figurent pas (hors seuil, comme `ambigus`).
    pub variantes_doublons: BTreeMap<String, Mesure>,
    /// Paires **distinctes** par variante : `reussis` = aucune proposition.
    pub variantes_distinctes: BTreeMap<String, Mesure>,
}

fn echantillon_de(variantes: &BTreeMap<String, Mesure>) -> Echantillon {
    Echantillon {
        unites: variantes.len() as u64,
        echecs: variantes.values().filter(|m| m.echecs() > 0).count() as u64,
    }
}

impl RapportDedup {
    /// Échantillon de « Doublons non détectés » : l'unité est la **variante** (12 structures
    /// répétées 25 fois : les répétitions ne sont pas indépendantes).
    #[must_use]
    pub fn echantillon_non_detectes(&self) -> Echantillon {
        echantillon_de(&self.variantes_doublons)
    }

    /// Échantillon de « Fusions à tort » : l'unité est la variante de paires distinctes.
    #[must_use]
    pub fn echantillon_fusions_a_tort(&self) -> Echantillon {
        echantillon_de(&self.variantes_distinctes)
    }

    /// Couches 2 à 4 réunies : la mesure du §22.2.
    #[must_use]
    pub fn total(&self) -> MesureCouche {
        self.logique
            .somme(self.avis_releve)
            .somme(self.recu_facture)
    }

    /// Vrai si le fournisseur est un vrai modèle.
    #[must_use]
    pub fn mesure_un_modele(&self) -> bool {
        self.nature == NatureFournisseur::ModeleReel
    }

    /// Paires du rapport, ambiguës comprises.
    #[must_use]
    pub fn paires(&self) -> u64 {
        let t = self.total();
        t.doublons.total + t.distincts.total + self.ambigus.total
    }

    /// Part des paires ambiguës dans le jeu, en pourcent ; `None` sans aucune paire.
    #[must_use]
    pub fn part_ambigus(&self) -> Option<Decimal> {
        (self.paires() > 0).then(|| {
            Decimal::from(self.ambigus.total) * Decimal::ONE_HUNDRED / Decimal::from(self.paires())
        })
    }

    /// Seuils du §22.2 dépassés (estimation seulement : le protocole statistique est celui de la
    /// PR 15b-2) ; une mesure sans cas n'est pas atteinte.
    #[must_use]
    pub fn seuils_depasses(&self) -> Vec<&'static str> {
        let t = self.total();
        let mut v = Vec::new();
        if t.doublons
            .pourcent_echecs()
            .is_none_or(|p| p > Decimal::from(NON_DETECTES_MAX))
        {
            v.push("Doublons non détectés");
        }
        if t.distincts
            .pourcent_echecs()
            .is_none_or(|p| p > Decimal::from(FUSIONS_A_TORT_MAX))
        {
            v.push("Fusions à tort");
        }
        if self
            .part_ambigus()
            .is_some_and(|p| p > Decimal::from(AMBIGUS_MAX))
        {
            v.push("Part de paires ambiguës (plafond choix Sigma)");
        }
        v
    }
}

// ---------------------------------------------------------------------------------------------
// Jeu de paires
// ---------------------------------------------------------------------------------------------

/// Variantes de la couche 2 : (nom, attendu).
pub const VARIANTES_LOGIQUE: [(&str, Attendu); 11] = [
    ("meme_fichier_deux_fois", Attendu::Doublon),
    ("numero_autre_forme", Attendu::Doublon),
    ("emetteur_autre_forme", Attendu::Doublon),
    ("date_differente", Attendu::Doublon),
    ("avoir_deux_fois", Attendu::Doublon),
    ("numero_voisin", Attendu::Distinct),
    ("montant_voisin", Attendu::Distinct),
    ("autre_tiers", Attendu::Distinct),
    ("facture_et_son_avoir", Attendu::Distinct),
    ("numero_different", Attendu::Distinct),
    ("achat_et_vente", Attendu::Distinct),
];
/// Variantes de la couche 3.
pub const VARIANTES_AVIS: [(&str, Attendu); 10] = [
    ("reference_unique", Attendu::Doublon),
    ("reference_avec_leurre", Attendu::Doublon),
    ("montant_date", Attendu::Doublon),
    ("avis_recu", Attendu::Doublon),
    ("ambigu", Attendu::Ambigu),
    ("date_hors_fenetre", Attendu::Distinct),
    ("montant_voisin", Attendu::Distinct),
    ("montant_plus_un", Attendu::Distinct),
    ("sens_inverse", Attendu::Distinct),
    ("autre_releve", Attendu::Distinct),
];
/// Force attendue d'une variante de la couche 3 : la référence de l'avis est dans **une seule**
/// ligne, ou seulement le montant et la date concordent.
fn force_attendue(variante: &str) -> Option<Force> {
    match variante {
        "reference_unique" | "reference_avec_leurre" | "avis_recu" => Some(Force::Reference),
        "montant_date" | "ambigu" => Some(Force::MontantDate),
        _ => None,
    }
}

/// Variantes de la couche 4.
pub const VARIANTES_RECU: [(&str, Attendu); 7] = [
    ("meme_jour", Attendu::Doublon),
    ("dans_la_fenetre", Attendu::Doublon),
    ("avant_la_facture", Attendu::Doublon),
    ("montant_voisin", Attendu::Distinct),
    ("autre_commercant", Attendu::Distinct),
    ("hors_fenetre", Attendu::Distinct),
    ("recu_et_avoir", Attendu::Distinct),
];

fn jour(base: time::Date, n: i64) -> time::Date {
    base + Duration::days(n)
}

/// Une unité de la devise (échelle du dossier).
fn unite(dossier: &Dossier) -> Decimal {
    Decimal::new(1, u32::from(dossier.pays.tenue().decimales()))
}

/// Même nom, ponctuation autrement (`ALPHA ATELIER SYNTH` devient `ALPHA ATELIER, SYNTH`).
fn nom_autre_forme(nom: &str) -> String {
    nom.strip_suffix(" SYNTH")
        .map_or_else(|| nom.to_owned(), |debut| format!("{debut}, SYNTH"))
}

/// Même numéro, séparateur autrement (`F-00042` devient `F 00042`).
fn numero_autre_forme(numero: &str) -> String {
    numero.replace('-', " ")
}

/// Numéro d'une autre pièce, `delta` plus loin (`F-00042` devient `F-00043`).
fn numero_decale(numero: &str, delta: u64) -> String {
    let (prefixe, n) = numero.split_once('-').unwrap_or((numero, "0"));
    let n: u64 = n.parse().unwrap_or(0);
    format!("{prefixe}-{:05}", n + delta)
}

/// Change le tiers d'un document (achat : l'émetteur ; vente : le destinataire).
fn autre_tiers(v: &mut crate::generateur::Verite) {
    let rang = (v.rang_tiers + 1) % NOMBRE_TIERS;
    v.rang_tiers = rang;
    v.contrepartie = nom_tiers(rang);
    if v.est_achat() {
        v.emetteur = nom_tiers(rang);
        v.identifiant_emetteur = identifiant_tiers(rang);
    } else {
        v.destinataire = nom_tiers(rang);
    }
}

fn en_avoir_achat(v: &mut crate::generateur::Verite) {
    v.type_document = TypeDocument::AvoirAchat;
    v.facture_origine = Some(numero_decale(&v.numero, 1));
}

/// Monte la couche 2. `a` et `b` : deux factures ou avoirs.
fn paire_logique(
    dossier: &Dossier,
    graine: u64,
    variante: &str,
    k: u64,
) -> Result<(DocumentSynthetique, DocumentSynthetique), ErreurEvals> {
    // 0 : facture d'achat, 1 : facture de vente, 2 : avoir d'achat.
    let rang = match variante {
        "avoir_deux_fois" => 2,
        "emetteur_autre_forme" | "autre_tiers" | "facture_et_son_avoir" | "achat_et_vente" => 0,
        _ => k % 2,
    };
    let a = generer(dossier, graine, 4 * k + rang)?;
    let tenue = dossier.pays.tenue();
    let b = match variante {
        "meme_fichier_deux_fois" | "avoir_deux_fois" => a.clone(),
        "numero_autre_forme" => a.modifie(dossier, |v| v.numero = numero_autre_forme(&v.numero)),
        "emetteur_autre_forme" => a.modifie(dossier, |v| {
            v.emetteur = nom_autre_forme(&v.emetteur);
            v.contrepartie = nom_autre_forme(&v.contrepartie);
        }),
        "date_differente" => a.modifie(dossier, |v| {
            v.date = jour(v.date, 3);
            v.echeance = jour(v.echeance, 3);
        }),
        "numero_voisin" => a.modifie(dossier, |v| v.numero = numero_decale(&v.numero, 1)),
        "numero_different" => a.modifie(dossier, |v| v.numero = numero_decale(&v.numero, 500)),
        "montant_voisin" => a.modifie(dossier, |v| {
            if let Some(l) = v.lignes.first_mut() {
                l.prix_unitaire += unite(dossier);
                l.montant_ht = fixe(
                    tenue.arrondir(l.quantite * l.prix_unitaire),
                    u32::from(tenue.decimales()),
                );
            }
        }),
        "autre_tiers" => a.modifie(dossier, autre_tiers),
        "facture_et_son_avoir" => a.modifie(dossier, en_avoir_achat),
        "achat_et_vente" => a.modifie(dossier, |v| {
            v.type_document = TypeDocument::FactureVente;
            v.destinataire = v.contrepartie.clone();
            v.emetteur = nom_du_dossier(dossier);
            "SYNTH-000001".clone_into(&mut v.identifiant_emetteur);
        }),
        _ => return Err(manque("variante de la couche 2")),
    };
    Ok((a, b))
}

/// Jeu de paires : chaque variante des trois couches, `par_variante` fois. Déterministe (graine
/// explicite). Taille de mise en production : `par_variante = 25` donne 300 paires doublons et
/// 375 paires distinctes (couches 2 à 4 représentées, ADR 0043 point 2).
///
/// # Errors
/// [`ErreurEvals`] si les données du dépôt ne permettent pas de bâtir une paire.
pub fn jeu_dedup(
    dossier: &Dossier,
    graine: u64,
    par_variante: u64,
) -> Result<JeuDedup, ErreurEvals> {
    let mut jeu = JeuDedup::default();
    let pousser = |jeu: &mut JeuDedup,
                   couche,
                   variante: &'static str,
                   attendu,
                   a: Piece,
                   b: Piece,
                   lignes: Vec<usize>| {
        let (ia, ib) = (jeu.pieces.len(), jeu.pieces.len() + 1);
        jeu.pieces.push(a.avec_index(ia as u64));
        jeu.pieces.push(b.avec_index(ib as u64));
        jeu.cas.push(Cas {
            couche,
            variante,
            attendu,
            a: ia,
            b: ib,
            lignes,
            force: if couche == Couche::AvisReleve && attendu != Attendu::Distinct {
                force_attendue(variante)
            } else {
                None
            },
        });
    };
    for (v, (nom, attendu)) in VARIANTES_LOGIQUE.iter().enumerate() {
        for k in 0..par_variante {
            let g = graine ^ (0x100 + v as u64);
            let (a, b) = paire_logique(dossier, g, nom, k)?;
            pousser(
                &mut jeu,
                Couche::Logique,
                nom,
                *attendu,
                Piece::Facture(a),
                Piece::Facture(b),
                Vec::new(),
            );
        }
    }
    for (v, (nom, attendu)) in VARIANTES_AVIS.iter().enumerate() {
        for k in 0..par_variante {
            let g = graine ^ (0x200 + v as u64);
            let (avis, releve, lignes) = paire_avis(dossier, g, nom, k)?;
            pousser(
                &mut jeu,
                Couche::AvisReleve,
                nom,
                *attendu,
                avis,
                releve,
                lignes,
            );
        }
    }
    for (v, (nom, attendu)) in VARIANTES_RECU.iter().enumerate() {
        for k in 0..par_variante {
            let g = graine ^ (0x300 + v as u64);
            let (recu, facture) = paire_recu(dossier, g, nom, k)?;
            pousser(
                &mut jeu,
                Couche::RecuFacture,
                nom,
                *attendu,
                recu,
                facture,
                Vec::new(),
            );
        }
    }
    Ok(jeu)
}

fn paire_recu(
    dossier: &Dossier,
    graine: u64,
    variante: &str,
    k: u64,
) -> Result<(Piece, Piece), ErreurEvals> {
    let facture = generer(dossier, graine, 4 * k)?; // facture d'achat
    let fenetre = i64::from(FENETRE_PAR_DEFAUT_JOURS);
    let ecart = i64::try_from(1 + k % 10).unwrap_or(1);
    let tenue = dossier.pays.tenue();
    let (source, ecart, facture_b) = match variante {
        "meme_jour" => (facture.clone(), 0, facture),
        "dans_la_fenetre" => (facture.clone(), ecart, facture),
        "avant_la_facture" => (facture.clone(), -ecart, facture),
        "hors_fenetre" => (facture.clone(), fenetre + 15, facture),
        "montant_voisin" => {
            let b = facture.modifie(dossier, |v| {
                if let Some(l) = v.lignes.first_mut() {
                    l.prix_unitaire += unite(dossier);
                    l.montant_ht = fixe(
                        tenue.arrondir(l.quantite * l.prix_unitaire),
                        u32::from(tenue.decimales()),
                    );
                }
            });
            (facture, 0, b)
        }
        "autre_commercant" => (facture.modifie(dossier, autre_tiers), 0, facture),
        "recu_et_avoir" => {
            let b = facture.modifie(dossier, en_avoir_achat);
            (facture, 0, b)
        }
        _ => return Err(manque("variante de la couche 4")),
    };
    let recu = recu_de_la_facture(dossier, graine, 0, &source, ecart)?;
    Ok((Piece::Recu(recu), Piece::Facture(facture_b)))
}

fn paire_avis(
    dossier: &Dossier,
    graine: u64,
    variante: &str,
    k: u64,
) -> Result<(Piece, Piece, Vec<usize>), ErreurEvals> {
    let tenue = dossier.pays.tenue();
    let decimales = u32::from(tenue.decimales());
    let mut alea = Alea::pour_document(graine, k);
    let rang = alea.indice(NOMBRE_TIERS);
    let montant = fixe(montant_tire(&mut alea, decimales), decimales);
    let d0 = jour(
        time::Date::from_calendar_date(2026, time::Month::January, 1)
            .map_err(ErreurEvals::reference)?,
        i64::try_from(alea.borne(150)).unwrap_or(0),
    );
    let recu = variante == "avis_recu";
    let avis = avis_de_reglement(dossier, graine, k, (rang, montant, d0), recu)?;
    let reference = avis.verite.reference.clone();
    let nom = nom_tiers(rang);
    // Montant signé d'une ligne du mouvement : sortie d'argent pour un règlement émis.
    let signe = if recu { Decimal::ONE } else { -Decimal::ONE };
    let ligne = |jours: i64, libelle: String, m: Decimal| (jour(d0, jours), libelle, signe * m);
    let avec_ref = format!("VIREMENT {reference} {nom}");
    let sans_ref = format!("VIREMENT {nom}");
    let hors = i64::from(FENETRE_PAR_DEFAUT_JOURS) + 15;
    let (imposes, eviter, vraies) = match variante {
        "reference_unique" | "avis_recu" => {
            (vec![ligne(2, avec_ref, montant)], vec![montant], vec![0])
        }
        "reference_avec_leurre" => (
            vec![
                ligne(1, "PAIEMENT DIVERS SYNTH".to_owned(), montant),
                ligne(2, avec_ref, montant),
            ],
            vec![montant],
            vec![1],
        ),
        "montant_date" => (vec![ligne(3, sans_ref, montant)], vec![montant], vec![0]),
        "ambigu" => (
            vec![
                ligne(1, format!("{sans_ref} A"), montant),
                ligne(2, format!("{sans_ref} B"), montant),
            ],
            vec![montant],
            vec![0, 1],
        ),
        "date_hors_fenetre" => (vec![ligne(hors, avec_ref, montant)], vec![montant], vec![]),
        "montant_voisin" => (
            vec![ligne(1, avec_ref, montant + unite(dossier))],
            vec![montant, montant + unite(dossier)],
            vec![],
        ),
        // Une unité entière de la devise (`Decimal::ONE`) : l'écart du défaut `MontantFaux`.
        "montant_plus_un" => (
            vec![ligne(1, avec_ref, montant + Decimal::ONE)],
            vec![montant, montant + Decimal::ONE],
            vec![],
        ),
        "sens_inverse" => (
            vec![(jour(d0, 1), avec_ref, -signe * montant)],
            vec![montant],
            vec![],
        ),
        "autre_releve" => (Vec::new(), vec![montant], vec![]),
        _ => return Err(manque("variante de la couche 3")),
    };
    let (releve, rangs) = generer_releve(dossier, graine, k, &imposes, &eviter)?;
    // Les rangs « attendus » sont ceux, dans le document, des mouvements imposés désignés.
    let lignes = vraies.iter().map(|i| rangs[*i]).collect();
    Ok((Piece::Avis(avis), Piece::Releve(releve), lignes))
}

// ---------------------------------------------------------------------------------------------
// Évaluation
// ---------------------------------------------------------------------------------------------

struct Contexte {
    tiers: Vec<TiersLu>,
    identifiants_definis: bool,
    tenue: compta_core::DeviseTenue,
}

/// Les tiers du dossier d'évaluation : un fournisseur et un client par rang du pool.
#[must_use]
pub fn tiers_du_dossier() -> Vec<TiersLu> {
    let mut tiers = Vec::with_capacity(2 * NOMBRE_TIERS);
    for (genre, decalage) in [("fournisseur", 1_u128), ("client", 1001)] {
        for rang in 0..NOMBRE_TIERS {
            tiers.push(TiersLu {
                id: Uuid::from_u128(decalage + rang as u128),
                nom: nom_tiers(rang),
                genre: genre.to_owned(),
                compte_collectif: String::new(),
            });
        }
    }
    tiers
}

fn nature_de(type_lu: TypeDocument) -> Option<(NatureDocument, NaturePiece)> {
    match type_lu {
        TypeDocument::FactureAchat => Some((NatureDocument::Achat, NaturePiece::Facture)),
        TypeDocument::AvoirAchat => Some((NatureDocument::Achat, NaturePiece::Avoir)),
        TypeDocument::FactureVente => Some((NatureDocument::Vente, NaturePiece::Facture)),
        TypeDocument::AvoirVente => Some((NatureDocument::Vente, NaturePiece::Avoir)),
        _ => None,
    }
}

impl Contexte {
    fn tiers_de(&self, partie: Option<&Partie>, genre: &str) -> Option<Uuid> {
        let nom = partie.and_then(|p| p.nom.as_ref()).map(TexteCourt::as_str);
        reconnaitre(nom, genre, &self.tiers, &[])
    }
}

type Lu = (Option<TypeDocument>, Option<Extraction>);

/// Couche 2 : la paire est-elle proposée en fusion ?
fn propose_logique(c: &Contexte, a: &Lu, b: &Lu) -> bool {
    let cle = |lu: &Lu| {
        let (Some(type_lu), Some(Extraction::Facture(f))) = (lu.0, &lu.1) else {
            return None;
        };
        let (nature, nature_piece) = nature_de(type_lu)?;
        let (partie, genre) = match nature {
            NatureDocument::Achat => (f.emetteur.as_ref(), "fournisseur"),
            NatureDocument::Vente => (f.destinataire.as_ref(), "client"),
        };
        cle_logique(
            f,
            nature,
            nature_piece,
            c.tiers_de(partie, genre),
            c.identifiants_definis,
            &c.tenue,
        )
    };
    let (Some(ka), Some(kb)) = (cle(a), cle(b)) else {
        return false;
    };
    !proposer(Uuid::from_u128(1), &ka, &[(Uuid::from_u128(2), kb)], None).is_empty()
}

/// Couche 4 : le reçu est-il proposé en lien avec cette facture **d'achat** ? Comme le pipeline,
/// seule une pièce lue comme facture d'achat est présentée (jamais un avoir ni une vente).
fn propose_recu(c: &Contexte, recu: &Lu, facture: &Lu) -> bool {
    let (
        Some(Extraction::Recu(r)),
        (Some(TypeDocument::FactureAchat), Some(Extraction::Facture(f))),
    ) = (&recu.1, (facture.0, &facture.1))
    else {
        return false;
    };
    let kr = cle_achat_recu(
        r,
        c.tiers_de(r.commercant.as_ref(), "fournisseur"),
        &c.tenue,
    );
    let kf = cle_achat_facture(f, c.tiers_de(f.emetteur.as_ref(), "fournisseur"), &c.tenue);
    let (Some(kr), Some(kf)) = (kr, kf) else {
        return false;
    };
    !proposer_achats_payes(
        Uuid::from_u128(1),
        &kr,
        &[(Uuid::from_u128(2), kf)],
        FENETRE_PAR_DEFAUT_JOURS,
    )
    .is_empty()
}

/// Couche 3 : force et rangs des lignes du relevé proposées pour cet avis ; `None` : aucun lien
/// (garde-fou refusé, aucune ligne : mouvement provisoire). Les gardes et les liens écrits sont
/// ceux de la production (`montant_et_date_lus`, `liens_proposes`).
fn lignes_proposees(
    h: &Harnais<'_>,
    c: &Contexte,
    avis: &Lu,
    releve: &Lu,
) -> Option<(Force, Vec<usize>)> {
    let (Some(ext_avis @ Extraction::AvisVirement(a)), Some(Extraction::Releve(r))) =
        (&avis.1, &releve.1)
    else {
        return None;
    };
    // Contrôles bloquants du pipeline (`controler` sur l'extraction), puis montant et date lus.
    if !h.controles_passent(ext_avis) {
        return None;
    }
    let (montant, date) = montant_et_date_lus(a)?;
    let fournisseur = c.tiers_de(a.beneficiaire.as_ref(), "fournisseur");
    let client = c.tiers_de(a.donneur_ordre.as_ref(), "client");
    let Sens2::Decide(sens, _) = sens_et_tiers(fournisseur, client) else {
        return None;
    };
    let extrait = construire(r, Uuid::from_u128(2), 1, OffsetDateTime::UNIX_EPOCH).ok()?;
    let candidates: Vec<LigneCandidate> = extrait
        .lignes
        .iter()
        .enumerate()
        .filter_map(|(rang, l)| {
            Some(LigneCandidate {
                id: Uuid::from_u128(rang as u128 + 1),
                date: l.date?,
                montant: l.montant?,
                libelle: l.libelle.clone().unwrap_or_default(),
                reference: None,
                piece_releve: Uuid::from_u128(2),
            })
        })
        .collect();
    let reference = a.reference.as_ref().map(TexteCourt::as_str);
    let Appariement::Lignes(force, ids) = apparier(
        &AvisAApparier {
            sens,
            montant,
            date,
            reference,
        },
        &candidates,
        FENETRE_PAR_DEFAUT_JOURS,
        REFERENCE_MIN_PAR_DEFAUT,
    ) else {
        return None;
    };
    // Un lien par pièce de relevé : aucun si aucune ligne n'est retenue.
    if liens_proposes(Uuid::from_u128(1), &candidates, &ids, force).is_empty() {
        return None;
    }
    let mut rangs: Vec<usize> = ids
        .iter()
        .filter_map(|id| usize::try_from(id.as_u128()).ok().map(|n| n - 1))
        .collect();
    rangs.sort_unstable();
    Some((force, rangs))
}

impl Harnais<'_> {
    /// Évalue la déduplication : chaque pièce du jeu est lue par le fournisseur, puis chaque paire
    /// passe par les fonctions de proposition du pipeline. Voir le module pour les définitions.
    ///
    /// # Errors
    /// Voir [`Harnais::executer`] ; [`ErreurEvals::Reference`] si le paquet de pays est illisible.
    pub async fn evaluer_dedup<F: FournisseurModele>(
        &self,
        fournisseur: &F,
        nom_du_fournisseur: &str,
        nature: NatureFournisseur,
        jeu: &JeuDedup,
    ) -> Result<RapportDedup, ErreurEvals> {
        let dossier = self.dossier();
        let pack = syscohada::PackPays::officiel().map_err(ErreurEvals::reference)?;
        let contexte = Contexte {
            tiers: tiers_du_dossier(),
            identifiants_definis: pack
                .pays_par_code(dossier.pays.code())
                .is_some_and(|p| !p.identifiants().is_empty()),
            tenue: dossier.pays.tenue(),
        };
        let mut lus: Vec<Lu> = Vec::with_capacity(jeu.pieces.len());
        for piece in &jeu.pieces {
            lus.push(self.lire(fournisseur, piece).await?);
        }
        let mut rapport = RapportDedup {
            fournisseur: nom_du_fournisseur.to_owned(),
            nature,
            ..RapportDedup::default()
        };
        for cas in &jeu.cas {
            let (a, b) = (&lus[cas.a], &lus[cas.b]);
            // Lignes proposées (couche 3) ou 0 = « proposée » (couches 2 et 4), et la force lue.
            let (proposees, force): (Vec<usize>, Option<Force>) = match cas.couche {
                Couche::Logique => (vec![0; usize::from(propose_logique(&contexte, a, b))], None),
                Couche::RecuFacture => (vec![0; usize::from(propose_recu(&contexte, a, b))], None),
                Couche::AvisReleve => lignes_proposees(self, &contexte, a, b)
                    .map_or((Vec::new(), None), |(f, r)| (r, Some(f))),
            };
            // Doublon : la proposition vers la bonne ligne existe, peu importe la force (la
            // production écrit un lien dès qu'une ligne est retenue ; la force se mesure à part).
            // Ambigu : toutes les lignes plausibles, aucune choisie. Distinct : aucune proposition.
            let ok = match (cas.couche, cas.attendu) {
                (_, Attendu::Distinct) => proposees.is_empty(),
                (Couche::AvisReleve, Attendu::Doublon) => {
                    cas.lignes.iter().all(|l| proposees.contains(l))
                }
                (Couche::AvisReleve, Attendu::Ambigu) => proposees == cas.lignes,
                _ => proposees == [0],
            };
            if cas.couche == Couche::AvisReleve && ok && cas.attendu != Attendu::Distinct {
                rapport.force_avis.ajouter(force == cas.force);
            }
            let couche = match cas.couche {
                Couche::Logique => &mut rapport.logique,
                Couche::AvisReleve => &mut rapport.avis_releve,
                Couche::RecuFacture => &mut rapport.recu_facture,
            };
            match cas.attendu {
                Attendu::Doublon => {
                    couche.doublons.ajouter(ok);
                    rapport
                        .variantes_doublons
                        .entry(cas.variante.to_owned())
                        .or_default()
                        .ajouter(ok);
                }
                Attendu::Distinct => {
                    couche.distincts.ajouter(ok);
                    rapport
                        .variantes_distinctes
                        .entry(cas.variante.to_owned())
                        .or_default()
                        .ajouter(ok);
                }
                Attendu::Ambigu => rapport.ambigus.ajouter(ok),
            }
        }
        Ok(rapport)
    }
}
