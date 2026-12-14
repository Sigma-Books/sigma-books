//! Contrôles déterministes d'une extraction validée (spec §8.4 ; ADR 0039 point 5) : traduction de
//! la sortie du modèle (`ia::Extraction`, **déjà validée par schéma**) en valeurs exactes pour les
//! contrôles **purs** de `compta-core`.
//!
//! Aucun contrôle n'est décidé ici : la règle, sa gravité et sa tolérance sont celles de
//! `compta_core::controles_piece`. Cette couche ne décide que **si un contrôle est applicable** :
//! une donnée absente ou illisible rend le contrôle `non_applicable` (il n'a pas été exécuté), ce
//! que `compta-core` traite comme « non passé » pour le score (échec fermé, PR 9), et non comme un
//! échec bloquant (un champ isolé illisible laisse le brouillon à relire, ADR 0038 point 2).
//!
//! Rien de propre à un pays : taux admis, tolérance, devise de tenue, exercices ouverts viennent
//! du paquet du pays, des paramètres de l'IA et du dossier.

use compta_core::controles_piece::{
    CodeControle, Issue, MontantsLus, ResultatControle, Tolerance, controler_arithmetique,
    controler_date, controler_devise, controler_releve, controler_taux,
};
use compta_core::etiquette::TauxTva;
use compta_core::{Devise, DeviseTenue};
use ia::schema::{AvisVirement, Extraction, Facture, Recu, Releve, Sens};
use ia::valeurs::{AvecDecimal, Champ, CodeDevise};
use rust_decimal::Decimal;
use time::Date;

/// Paramètres des contrôles, tous issus du dossier, du paquet de pays et des paramètres de l'IA.
#[derive(Clone, Copy)]
pub struct ParametresDossier<'a> {
    /// Tolérance d'arithmétique (paramètre du dossier, défaut du produit : plan L4 C9).
    pub tolerance: Tolerance,
    /// Taux de TVA admis par le paquet du pays **à une date** (celle du document) ; `None` : aucune
    /// version applicable, le contrôle ne s'applique pas.
    pub taux_admis: &'a dyn Fn(Date) -> Option<Vec<TauxTva>>,
    /// Devise de tenue du dossier.
    pub tenue: &'a DeviseTenue,
    /// Exercices ouverts, bornes incluses.
    pub exercices_ouverts: &'a [(Date, Date)],
    /// Date du jour (instant de l'étape, jamais lu ici).
    pub aujourdhui: Date,
}

fn non_applicable(controle: CodeControle) -> ResultatControle {
    ResultatControle {
        controle,
        issue: Issue::NonApplicable,
    }
}

fn valeur<M: AvecDecimal>(c: &Champ<M>) -> Option<Decimal> {
    c.valeur().map(AvecDecimal::decimal)
}

fn devise(champ: &Champ<CodeDevise>, p: &ParametresDossier<'_>) -> ResultatControle {
    // Une devise présente mais illisible (ou que le moteur ne lit pas) n'est jamais ignorée en
    // silence : échec bloquant, la pièce passe au traitement manuel.
    let echec = || ResultatControle {
        controle: CodeControle::Devise,
        issue: Issue::Echec,
    };
    match champ {
        Champ::Absent => non_applicable(CodeControle::Devise),
        Champ::Illisible => echec(),
        // Aucun cours n'est disponible à ce stade : une devise étrangère est un échec bloquant
        // (spec §8.4 : « cours requis »).
        Champ::Valeur(d) => Devise::parse(d.as_str())
            .map_or_else(|_| echec(), |d| controler_devise(d, p.tenue, None)),
    }
}

fn date(champ: &Champ<ia::valeurs::DateIso>, p: &ParametresDossier<'_>) -> ResultatControle {
    controler_date(
        champ.valeur().map(ia::valeurs::DateIso::date),
        p.exercices_ouverts,
        p.aujourdhui,
    )
}

fn taux_lus(f: &Facture) -> Option<Vec<(Decimal, Decimal)>> {
    f.tva
        .iter()
        .map(|t| Some((valeur(&t.taux)?, valeur(&t.montant)?)))
        .collect()
}

fn controles_facture(f: &Facture, p: &ParametresDossier<'_>) -> Vec<ResultatControle> {
    let lignes: Option<Vec<Decimal>> = f.lignes.iter().map(|l| valeur(&l.montant_ht)).collect();
    let tva = taux_lus(f);
    let arithmetique = match (&lignes, valeur(&f.total_ht), &tva, valeur(&f.total_ttc)) {
        (Some(l), Some(ht), Some(t), Some(ttc)) if !l.is_empty() => controler_arithmetique(
            &MontantsLus {
                lignes_ht: l.clone(),
                total_ht: ht,
                tva: t.clone(),
                total_ttc: ttc,
            },
            p.tolerance,
        ),
        _ => non_applicable(CodeControle::Arithmetique),
    };
    let jour = f
        .date
        .valeur()
        .map_or(p.aujourdhui, ia::valeurs::DateIso::date);
    let taux = match (tva, (p.taux_admis)(jour)) {
        (Some(t), Some(admis)) => controler_taux(
            &MontantsLus {
                lignes_ht: Vec::new(),
                total_ht: Decimal::ZERO,
                tva: t,
                total_ttc: Decimal::ZERO,
            },
            &admis,
        ),
        _ => non_applicable(CodeControle::TauxTva),
    };
    vec![
        arithmetique,
        taux,
        date(&f.date, p),
        // Aucune règle d'identifiant fiscal sourcée n'est branchée à ce stade : sans règle, le
        // contrôle ne s'applique pas (spec §8.4, ADR 0027).
        non_applicable(CodeControle::IdentifiantFiscal),
        devise(&f.devise, p),
    ]
}

fn controles_recu(r: &Recu, p: &ParametresDossier<'_>) -> Vec<ResultatControle> {
    vec![date(&r.date, p), devise(&r.devise, p)]
}

fn controles_avis(a: &AvisVirement, p: &ParametresDossier<'_>) -> Vec<ResultatControle> {
    vec![date(&a.date, p), devise(&a.devise, p)]
}

fn controles_releve(r: &Releve, p: &ParametresDossier<'_>) -> Vec<ResultatControle> {
    let lus: Option<Vec<Decimal>> = r
        .mouvements
        .iter()
        .map(|m| {
            let montant = valeur(&m.montant)?;
            match m.sens? {
                Sens::Credit => Some(montant),
                Sens::Debit => Some(-montant),
            }
        })
        .collect();
    let solde = match (valeur(&r.solde_initial), lus, valeur(&r.solde_final)) {
        (Some(initial), Some(mouvements), Some(final_)) => {
            controler_releve(initial, &mouvements, final_)
        }
        _ => non_applicable(CodeControle::Releve),
    };
    vec![devise(&r.devise, p), solde]
}

/// Contrôles applicables au type de document extrait, dans un ordre stable.
#[must_use]
pub fn controler(extraction: &Extraction, p: &ParametresDossier<'_>) -> Vec<ResultatControle> {
    match extraction {
        Extraction::Facture(f) => controles_facture(f, p),
        Extraction::Recu(r) => controles_recu(r, p),
        Extraction::AvisVirement(a) => controles_avis(a, p),
        Extraction::Releve(r) => controles_releve(r, p),
    }
}

/// Forme stockée d'un résultat : `code:issue` (colonne `extraction.controles`).
#[must_use]
pub fn encoder(r: &ResultatControle) -> String {
    let issue = match r.issue {
        Issue::Reussi => "reussi",
        Issue::Echec => "echec",
        Issue::NonApplicable => "non_applicable",
    };
    format!("{}:{issue}", r.controle.code())
}

/// Un contrôle **bloquant** est en échec : la proposition est empêchée (ADR 0039 point 5).
///
/// **Exception : le solde d'un relevé** (`CodeControle::Releve`). Il bloque l'**import**, pas la
/// lecture ni la revue : Tryton ne lève l'erreur qu'à la validation du relevé
/// (`account_statement/statement.py:405-420`, `:462`) et Odoo ne calcule qu'un indicateur
/// (`account_bank_statement.py:190-194`). Un relevé au solde incohérent passe donc en revue avec
/// son écart (PR 12a, ADR 0039, amendement) ; le repli manuel reste réservé aux échecs de lecture.
#[must_use]
pub fn bloquant_en_echec(resultats: &[ResultatControle]) -> bool {
    resultats
        .iter()
        .filter(|r| r.controle != CodeControle::Releve)
        .any(ResultatControle::est_bloquant_en_echec)
}

/// Total TTC et devise lus, pour les colonnes `NUMERIC` et `devise` de `extraction`.
#[must_use]
pub fn total_et_devise(extraction: &Extraction) -> (Option<Decimal>, Option<String>) {
    let (total, devise) = match extraction {
        Extraction::Facture(f) => (valeur(&f.total_ttc), &f.devise),
        Extraction::Recu(r) => (valeur(&r.total_ttc), &r.devise),
        Extraction::AvisVirement(a) => (valeur(&a.montant), &a.devise),
        Extraction::Releve(r) => (None, &r.devise),
    };
    (total, devise.valeur().map(|d| d.as_str().to_owned()))
}

#[cfg(test)]
mod tests {
    use ia::{ContexteSortie, DeviseConnue, LimitesSortie, TypeDocument, valider_extraction};
    use serde_json::{Value, json};

    use super::*;

    fn limites() -> LimitesSortie {
        LimitesSortie {
            taille_max_octets: 64 * 1024,
            profondeur_max: 8,
            lignes_max: 20,
            mouvements_max: 50,
            lignes_tva_max: 5,
            retenues_max: 5,
            coordonnees_max: 3,
            alertes_max: 7,
            texte_max: 80,
            justification_max: 200,
        }
    }

    /// Devise de tenue fictive « ZZD » (deux décimales), pays fictif ZZ : aucune valeur réelle.
    fn contexte() -> ContexteSortie {
        let d = |code: &str, decimales| DeviseConnue {
            code: CodeDevise::new(code).unwrap(),
            decimales,
        };
        ContexteSortie::new(
            CodeDevise::new("ZZD").unwrap(),
            vec![d("ZZD", 2), d("ZZE", 0)],
        )
        .unwrap()
    }

    fn facture(total_ttc: &str, taux: &str, devise: &str) -> Value {
        json!({
            "version": 1, "type_document": "facture_achat",
            "numero": "F-1", "date": "2026-03-10",
            "lignes": [{"designation": "A", "quantite": "1", "prix_unitaire": "100.00",
                        "montant_ht": "100.00", "taux_tva": taux}],
            "total_ht": "100.00", "tva": [{"taux": taux, "montant": "10.00"}],
            "total_ttc": total_ttc, "devise": devise
        })
    }

    fn extraire(v: &Value, t: TypeDocument) -> Extraction {
        valider_extraction(v.to_string().as_bytes(), t, &limites(), &contexte())
            .unwrap()
            .into_parts()
            .0
    }

    fn jour(m: u8, j: u8) -> Date {
        Date::from_calendar_date(2026, time::Month::try_from(m).unwrap(), j).unwrap()
    }

    /// Lance les contrôles avec des taux fictifs du pays ZZ (10 %) et un exercice 2026 ouvert.
    fn lancer(e: &Extraction, taux: Option<&'static str>) -> Vec<ResultatControle> {
        let tenue = DeviseTenue::nouvelle(Devise::parse("ZZD").unwrap(), 2).unwrap();
        let admis = move |_: Date| taux.map(|t| vec![TauxTva::parse(t).unwrap()]);
        let exercices = [(jour(1, 1), jour(12, 31))];
        controler(
            e,
            &ParametresDossier {
                tolerance: Tolerance::NULLE,
                taux_admis: &admis,
                tenue: &tenue,
                exercices_ouverts: &exercices,
                aujourdhui: jour(6, 1),
            },
        )
    }

    fn issue(r: &[ResultatControle], c: CodeControle) -> Issue {
        r.iter().find(|x| x.controle == c).unwrap().issue
    }

    #[test]
    fn une_facture_coherente_reussit_tous_les_controles_applicables() {
        let e = extraire(&facture("110.00", "10", "ZZD"), TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Arithmetique), Issue::Reussi);
        assert_eq!(issue(&r, CodeControle::TauxTva), Issue::Reussi);
        assert_eq!(issue(&r, CodeControle::Date), Issue::Reussi);
        assert_eq!(issue(&r, CodeControle::Devise), Issue::Reussi);
        // Aucune règle d'identifiant fiscal sourcée : jamais « réussi » sans exécution.
        assert_eq!(
            issue(&r, CodeControle::IdentifiantFiscal),
            Issue::NonApplicable
        );
        assert!(!bloquant_en_echec(&r));
    }

    #[test]
    fn un_total_incoherent_est_un_echec_bloquant() {
        let e = extraire(&facture("150.00", "10", "ZZD"), TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Arithmetique), Issue::Echec);
        assert!(bloquant_en_echec(&r));
    }

    #[test]
    fn un_taux_hors_paquet_echoue_sans_bloquer_et_sans_paquet_il_n_est_pas_execute() {
        let e = extraire(&facture("110.00", "10", "ZZD"), TypeDocument::FactureAchat);
        // Le paquet n'admet que 7 % : échec d'alerte, non bloquant.
        let r = lancer(&e, Some("7"));
        assert_eq!(issue(&r, CodeControle::TauxTva), Issue::Echec);
        assert!(!bloquant_en_echec(&r));
        // Aucune version applicable (pays sans paquet) : le contrôle n'est pas exécuté.
        let r = lancer(&e, None);
        assert_eq!(issue(&r, CodeControle::TauxTva), Issue::NonApplicable);
    }

    #[test]
    fn une_devise_etrangere_sans_cours_est_bloquante() {
        let e = extraire(&facture("110.00", "10", "ZZE"), TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Devise), Issue::Echec);
        assert!(bloquant_en_echec(&r));
    }

    #[test]
    fn une_devise_illisible_est_bloquante_jamais_ignoree() {
        let mut v = facture("110.00", "10", "ZZD");
        v["devise"] = json!("zzd");
        let e = extraire(&v, TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Devise), Issue::Echec);
        assert!(bloquant_en_echec(&r));
        // Devise absente : non applicable, non bloquant.
        v.as_object_mut().unwrap().remove("devise");
        let e = extraire(&v, TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Devise), Issue::NonApplicable);
    }

    #[test]
    fn un_champ_absent_rend_le_controle_non_applicable() {
        let mut v = facture("110.00", "10", "ZZD");
        v.as_object_mut().unwrap().remove("total_ttc");
        v.as_object_mut().unwrap().remove("date");
        let e = extraire(&v, TypeDocument::FactureAchat);
        let r = lancer(&e, Some("10"));
        assert_eq!(issue(&r, CodeControle::Arithmetique), Issue::NonApplicable);
        assert!(!bloquant_en_echec(&r));
    }

    #[test]
    fn total_et_devise_viennent_du_champ_valide() {
        let e = extraire(&facture("110.00", "10", "ZZD"), TypeDocument::FactureAchat);
        let (total, devise) = total_et_devise(&e);
        assert_eq!(total, Some(Decimal::new(11000, 2)));
        assert_eq!(devise.as_deref(), Some("ZZD"));
    }

    #[test]
    fn l_encodage_est_stable() {
        let e = extraire(&facture("110.00", "10", "ZZD"), TypeDocument::FactureAchat);
        let codes: Vec<String> = lancer(&e, Some("10")).iter().map(encoder).collect();
        assert!(
            codes.contains(&"arithmetique:reussi".to_owned()),
            "{codes:?}"
        );
        assert!(codes.iter().all(|c| c.contains(':')));
    }
}
