//! Mesure de l'extraction des reçus, relevés et avis de virement (L4 PR 15b-1) : mêmes règles que
//! pour les factures (`harnais::mesurer_extraction`) : une extraction absente rend **faux** chaque
//! champ et chaque montant de la vérité (le dénominateur ne dépend jamais du modèle) ; numéros,
//! références et identifiants se comparent **exactement**, noms et libellés après la
//! normalisation de la page (`rendu::normaliser_texte`, limite de lisibilité de l'ADR 0043).

use ia::schema::{Extraction, Partie};
use ia::valeurs::{AvecDecimal, TexteCourt};
use rust_decimal::Decimal;
use time::Date;

use crate::mesure::{Mesure, Rapport};
use crate::pieces::{Piece, VeriteAvis, VeriteRecu, VeriteReleve};
use crate::rendu::normaliser_texte;

fn texte(lu: Option<&TexteCourt>, attendu: &str) -> bool {
    lu.is_some_and(|t| normaliser_texte(t.as_str()) == normaliser_texte(attendu))
}

fn exact(lu: Option<&TexteCourt>, attendu: &str) -> bool {
    lu.is_some_and(|t| t.as_str() == attendu)
}

fn nom(p: Option<&Partie>) -> Option<&TexteCourt> {
    p.and_then(|p| p.nom.as_ref())
}

fn date(lue: Option<Date>, attendue: Date) -> bool {
    lue == Some(attendue)
}

fn mesurer_recu(
    v: &VeriteRecu,
    e: Option<&Extraction>,
    champs: &mut Mesure,
    montants: &mut Mesure,
) {
    let nombre = |lu: Option<Decimal>, attendu: Decimal| lu == Some(attendu);
    let r = match e {
        Some(Extraction::Recu(r)) => Some(r),
        _ => None,
    };
    let c = r.and_then(|r| r.commercant.as_ref());
    champs.ajouter(texte(nom(c), &v.commercant));
    champs.ajouter(exact(
        c.and_then(|c| c.identifiant_fiscal.as_ref()),
        &v.identifiant,
    ));
    champs.ajouter(date(
        r.and_then(|r| r.date.valeur())
            .map(ia::valeurs::DateIso::date),
        v.date,
    ));
    champs.ajouter(texte(r.and_then(|r| r.nature.as_ref()), &v.nature));
    champs.ajouter(texte(
        r.and_then(|r| r.moyen_paiement.as_ref()),
        &v.moyen_paiement,
    ));
    champs.ajouter(
        r.and_then(|r| r.devise.valeur())
            .map(ia::valeurs::CodeDevise::as_str)
            == Some(v.devise.as_str()),
    );
    montants.ajouter(nombre(
        r.and_then(|r| r.total_ttc.valeur())
            .map(AvecDecimal::decimal),
        v.total_ttc,
    ));
    montants.ajouter(nombre(
        r.and_then(|r| r.montant_tva.valeur())
            .map(AvecDecimal::decimal),
        v.montant_tva,
    ));
}

fn mesurer_avis(
    v: &VeriteAvis,
    e: Option<&Extraction>,
    champs: &mut Mesure,
    montants: &mut Mesure,
) {
    let nombre = |lu: Option<Decimal>, attendu: Decimal| lu == Some(attendu);
    let a = match e {
        Some(Extraction::AvisVirement(a)) => Some(a),
        _ => None,
    };
    champs.ajouter(texte(
        nom(a.and_then(|a| a.donneur_ordre.as_ref())),
        &v.donneur_ordre,
    ));
    champs.ajouter(texte(
        nom(a.and_then(|a| a.beneficiaire.as_ref())),
        &v.beneficiaire,
    ));
    champs.ajouter(date(
        a.and_then(|a| a.date.valeur())
            .map(ia::valeurs::DateIso::date),
        v.date,
    ));
    champs.ajouter(exact(a.and_then(|a| a.reference.as_ref()), &v.reference));
    champs.ajouter(texte(a.and_then(|a| a.motif.as_ref()), &v.motif));
    champs.ajouter(
        a.and_then(|a| a.devise.valeur())
            .map(ia::valeurs::CodeDevise::as_str)
            == Some(v.devise.as_str()),
    );
    montants.ajouter(nombre(
        a.and_then(|a| a.montant.valeur()).map(AvecDecimal::decimal),
        v.montant,
    ));
}

fn mesurer_releve(
    v: &VeriteReleve,
    e: Option<&Extraction>,
    champs: &mut Mesure,
    montants: &mut Mesure,
) {
    let nombre = |lu: Option<Decimal>, attendu: Decimal| lu == Some(attendu);
    let r = match e {
        Some(Extraction::Releve(r)) => Some(r),
        _ => None,
    };
    champs.ajouter(texte(
        r.and_then(|r| r.etablissement.as_ref()),
        &v.etablissement,
    ));
    champs.ajouter(exact(
        r.and_then(|r| r.numero_compte.as_ref()),
        &v.numero_compte,
    ));
    champs.ajouter(date(
        r.and_then(|r| r.periode_debut.valeur())
            .map(ia::valeurs::DateIso::date),
        v.periode_debut,
    ));
    champs.ajouter(date(
        r.and_then(|r| r.periode_fin.valeur())
            .map(ia::valeurs::DateIso::date),
        v.periode_fin,
    ));
    champs.ajouter(
        r.and_then(|r| r.devise.valeur())
            .map(ia::valeurs::CodeDevise::as_str)
            == Some(v.devise.as_str()),
    );
    champs.ajouter(r.is_some_and(|r| r.mouvements.len() == v.mouvements.len()));
    montants.ajouter(nombre(
        r.and_then(|r| r.solde_initial.valeur())
            .map(AvecDecimal::decimal),
        v.solde_initial,
    ));
    montants.ajouter(nombre(
        r.and_then(|r| r.solde_final.valeur())
            .map(AvecDecimal::decimal),
        v.solde_final,
    ));
    for (rang, vrai) in v.mouvements.iter().enumerate() {
        let lu = r.and_then(|r| r.mouvements.get(rang));
        champs.ajouter(date(
            lu.and_then(|m| m.date.valeur())
                .map(ia::valeurs::DateIso::date),
            vrai.date,
        ));
        champs.ajouter(texte(lu.and_then(|m| m.libelle.as_ref()), &vrai.libelle));
        champs.ajouter(lu.and_then(|m| m.sens) == Some(vrai.sens));
        montants.ajouter(nombre(
            lu.and_then(|m| m.montant.valeur())
                .map(AvecDecimal::decimal),
            vrai.montant,
        ));
        montants.ajouter(nombre(
            lu.and_then(|m| m.solde.valeur()).map(AvecDecimal::decimal),
            vrai.solde,
        ));
    }
}

/// Ajoute au rapport les champs et montants de la pièce (reçu, relevé, avis). Une facture n'est
/// pas mesurée ici.
pub fn mesurer(piece: &Piece, extraction: Option<&Extraction>, rapport: &mut Rapport) {
    let (champs, montants) = (&mut rapport.champs, &mut rapport.montants);
    match piece {
        Piece::Recu(p) => mesurer_recu(&p.verite, extraction, champs, montants),
        Piece::Avis(p) => mesurer_avis(&p.verite, extraction, champs, montants),
        Piece::Releve(p) => mesurer_releve(&p.verite, extraction, champs, montants),
        Piece::Facture(_) => {}
    }
}
