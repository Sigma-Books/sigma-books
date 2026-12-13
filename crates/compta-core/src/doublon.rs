//! Règle d'unicité du doublon logique (ADR 0040 point 2 ; spec §8.4, §9.3).
//!
//! Deux factures sont un doublon logique quand elles ont le **même émetteur**, le **même numéro**
//! et le **même montant** (TTC, à l'échelle de la devise), dans la **même devise**. Le module est
//! pur : il compare deux clés déjà construites. Le **cloisonnement par dossier** (aucune
//! comparaison entre dossiers, ADR 0040 point 4) est l'affaire de l'appelant, qui ne charge que
//! les clés du dossier ; aucune empreinte comparable entre dossiers n'existe ici (pas de hachage).
//!
//! Références (ouvertes le 2026-12-13) :
//! - Tryton `modules/account_invoice/invoice.py:2226-2250` : même société, même type, **même
//!   tiers**, **même référence**, rien sans référence (`:2229`), fenêtre de ± 60 jours sur la date
//!   (`:2233-2234`, `:2241-2247`), **montant non comparé** ;
//! - Odoo `addons/account/models/account_move.py:2160-2176` et `:2187-2191` : même société, même
//!   type, même devise, même tiers (un brouillon sans tiers se compare aux brouillons), puis même
//!   référence (et même année ou date absente) **ou** même tiers, même montant non nul et même date ;
//! - convergence des deux : le tiers doit être le même quand il est connu ; **choix Sigma** :
//!   le montant est comparé (plus étroit que Tryton), le numéro est exigé (plus étroit qu'Odoo),
//!   la fenêtre de dates est facultative (paramètre du dossier, absente par défaut).
//!
//! La règle est **symétrique** et **indépendante de l'ordre de traitement** (propriétés testées).

use rust_decimal::Decimal;
use time::Date;

use crate::ecriture::IdTiers;
use crate::montant::{Devise, DeviseTenue};
use crate::proposition::NatureDocument;

/// Force d'un doublon logique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ForceDoublon {
    /// Même numéro et même montant, mais l'émetteur n'est pas établi (tiers inconnu d'au moins
    /// un côté et émetteurs différents) : ADR 0040 point 2, « possible ».
    Possible,
    /// Même numéro et même montant, et même tiers connu ou même émetteur normalisé.
    Probable,
}

/// Remplace une lettre accentuée courante par sa forme sans accent (minuscule). Les lettres hors
/// de cette table sont conservées telles quelles : la table couvre le français et les langues
/// latines usuelles de la zone ; l'ajout d'une lettre est un changement de la règle.
fn sans_accent(c: char) -> &'static str {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => "a",
        'ç' | 'ć' | 'č' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
        'ñ' | 'ń' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => "u",
        'ý' | 'ÿ' => "y",
        'œ' => "oe",
        'æ' => "ae",
        'ß' => "ss",
        _ => "",
    }
}

/// Lettres et chiffres d'un texte, sans casse ni accent ; ponctuation et symboles supprimés ;
/// chaque suite d'espaces devient un seul espace (`espaces == true`) ou disparaît.
fn normaliser(texte: &str, espaces: bool) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut separe = false;
    for c in texte.chars() {
        if c.is_whitespace() {
            separe = espaces && !sortie.is_empty();
            continue;
        }
        if !c.is_alphanumeric() {
            continue;
        }
        if separe {
            sortie.push(' ');
            separe = false;
        }
        for minuscule in c.to_lowercase().filter(|m| m.is_alphanumeric()) {
            match sans_accent(minuscule) {
                "" => sortie.push(minuscule),
                remplacement => sortie.push_str(remplacement),
            }
        }
    }
    sortie
}

/// Nom d'émetteur normalisé : sans casse, sans accents ni ponctuation, espaces réduits
/// (ADR 0040 point 2).
#[must_use]
pub fn normaliser_nom(nom: &str) -> String {
    normaliser(nom, true)
}

/// Numéro de pièce normalisé : sans casse, espaces et séparateurs retirés (OCA : comparaison
/// sans casse, `edi/account_invoice_import/wizard/account_invoice_import.py:762-774` ; ADR 0040).
#[must_use]
pub fn normaliser_numero(numero: &str) -> String {
    normaliser(numero, false)
}

/// Émetteur d'une facture, sous la forme que la règle compare.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Emetteur {
    /// Identifiant légal lu, **seulement si le paquet du pays en définit le type**.
    Legal(String),
    /// Nom normalisé.
    Nom(String),
}

/// Émetteur lu sur la pièce, avec le tiers du dossier auquel il a été rapproché s'il y en a un.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmetteurLu<'a> {
    /// Tiers connu du dossier (rapprochement fait **avant** la recherche, précédent OCA).
    pub tiers: Option<IdTiers>,
    /// Identifiant légal lu, à fournir **seulement si le paquet du pays en définit le type**
    /// (ADR 0027, 0031).
    pub identifiant_legal: Option<&'a str>,
    /// Nom lu.
    pub nom: &'a str,
}

/// Clé de comparaison d'une facture, dans **un** dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleLogique {
    nature: NatureDocument,
    tiers: Option<IdTiers>,
    emetteur: Emetteur,
    numero: String,
    montant: Decimal,
    devise: Devise,
    date: Option<Date>,
}

impl CleLogique {
    /// Construit la clé. `nature` : achat ou vente, **même type exigé** (Tryton `:2237`, Odoo
    /// `:2187`) : une facture d'achat et une facture de vente ne sont jamais des doublons. Sans
    /// identifiant légal, le nom sert. Le montant est le **TTC**, arrondi à l'échelle de la devise
    /// du document (`echelle`).
    ///
    /// **Avoirs : hors périmètre.** La clé ne distingue pas facture et avoir (Tryton `:2237` et
    /// Odoo `:2187` ont un type distinct pour l'avoir) ; le constructeur de proposition refuse
    /// d'ailleurs toute base négative. **Aucune PR du plan L4 ne traite les avoirs** (aucune
    /// mention dans `docs/lots/L4.md`) : à planifier, signalé dans la description de la PR.
    ///
    /// Retourne `None` si le numéro est vide après normalisation : **sans numéro lisible, pas de
    /// doublon logique** (Tryton `:2229` ; ADR 0040), seulement la couche 3 de l'ADR.
    #[must_use]
    pub fn nouvelle(
        nature: NatureDocument,
        emetteur: EmetteurLu<'_>,
        numero: &str,
        montant_ttc: Decimal,
        echelle: &DeviseTenue,
        date: Option<Date>,
    ) -> Option<Self> {
        let numero = normaliser_numero(numero);
        if numero.is_empty() {
            return None;
        }
        let legal = emetteur.identifiant_legal.map(normaliser_numero);
        let emetteur_normalise = match legal {
            Some(id) if !id.is_empty() => Emetteur::Legal(id),
            _ => Emetteur::Nom(normaliser_nom(emetteur.nom)),
        };
        Some(Self {
            nature,
            tiers: emetteur.tiers,
            emetteur: emetteur_normalise,
            numero,
            montant: echelle.arrondir(montant_ttc),
            devise: echelle.devise(),
            date,
        })
    }

    fn emetteur_etabli_identique(&self, autre: &Self) -> bool {
        let vide = matches!(&self.emetteur, Emetteur::Nom(n) if n.is_empty());
        !vide && self.emetteur == autre.emetteur
    }
}

/// Compare deux clés du **même dossier**. `fenetre_jours` : fenêtre facultative sur les dates
/// (paramètre du dossier ; aucune valeur par défaut) ; une date absente d'un côté ne limite rien
/// (Tryton `:2242`).
///
/// - nature (achat ou vente), devise, numéro et montant identiques exigés ;
/// - deux tiers connus **différents** : pas de doublon (Tryton `:2238`, Odoo `:2190`) ;
/// - même tiers connu, ou même émetteur normalisé : [`ForceDoublon::Probable`] ;
/// - sinon : [`ForceDoublon::Possible`] (tiers inconnu d'au moins un côté, Odoo `:2190-2191`).
///
/// La fonction est symétrique.
#[must_use]
pub fn doublon_logique(
    a: &CleLogique,
    b: &CleLogique,
    fenetre_jours: Option<u32>,
) -> Option<ForceDoublon> {
    if a.nature != b.nature
        || a.devise != b.devise
        || a.numero != b.numero
        || a.montant != b.montant
    {
        return None;
    }
    if let (Some(limite), Some(da), Some(db)) = (fenetre_jours, a.date, b.date)
        && (da - db).whole_days().unsigned_abs() > u64::from(limite)
    {
        return None;
    }
    match (&a.tiers, &b.tiers) {
        (Some(ta), Some(tb)) if ta != tb => None,
        (Some(_), Some(_)) => Some(ForceDoublon::Probable),
        _ if a.emetteur_etabli_identique(b) => Some(ForceDoublon::Probable),
        _ => Some(ForceDoublon::Possible),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use time::macros::date;

    fn dec(texte: &str) -> Decimal {
        texte.parse().unwrap()
    }

    fn echelle() -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("ZZZ").unwrap(), 0).unwrap()
    }

    fn tiers(id: &str) -> IdTiers {
        IdTiers::parse(id).unwrap()
    }

    fn cle(
        t: Option<IdTiers>,
        nom: &str,
        numero: &str,
        montant: &str,
        d: Option<Date>,
    ) -> Option<CleLogique> {
        CleLogique::nouvelle(
            NatureDocument::Achat,
            EmetteurLu {
                tiers: t,
                identifiant_legal: None,
                nom,
            },
            numero,
            dec(montant),
            &echelle(),
            d,
        )
    }

    #[test]
    fn normalisation() {
        assert_eq!(
            normaliser_nom("  Société  Générale, S.A. "),
            "societe generale sa"
        );
        assert_eq!(normaliser_nom("ŒUVRE Æther"), "oeuvre aether");
        assert_eq!(normaliser_numero("FA-2026/0042 "), "fa20260042");
        assert_eq!(normaliser_numero("fa 2026 0042"), "fa20260042");
        assert_eq!(normaliser_numero("--- /"), "");
    }

    #[test]
    fn sans_numero_pas_de_doublon_logique() {
        assert!(cle(None, "X", " - ", "100", None).is_none());
    }

    #[test]
    fn meme_tiers_meme_numero_meme_montant_est_probable() {
        let a = cle(Some(tiers("T1")), "Dupont SA", "FA-1", "1000", None).unwrap();
        let b = cle(Some(tiers("T1")), "DUPONT S.A.", "fa 1", "1000", None).unwrap();
        assert_eq!(doublon_logique(&a, &b, None), Some(ForceDoublon::Probable));
    }

    #[test]
    fn tiers_differents_ne_sont_pas_un_doublon() {
        let a = cle(Some(tiers("T1")), "Dupont", "FA-1", "1000", None).unwrap();
        let b = cle(Some(tiers("T2")), "Dupont", "FA-1", "1000", None).unwrap();
        assert_eq!(doublon_logique(&a, &b, None), None);
    }

    #[test]
    fn tiers_inconnu_donne_un_doublon_possible_ou_probable_selon_l_emetteur() {
        let a = cle(None, "Dupont", "FA-1", "1000", None).unwrap();
        let b = cle(Some(tiers("T1")), "Autre nom", "FA-1", "1000", None).unwrap();
        assert_eq!(doublon_logique(&a, &b, None), Some(ForceDoublon::Possible));
        let c = cle(None, "dupont", "FA-1", "1000", None).unwrap();
        assert_eq!(doublon_logique(&a, &c, None), Some(ForceDoublon::Probable));
    }

    #[test]
    fn emetteur_vide_ne_rend_pas_probable() {
        let a = cle(None, "", "FA-1", "1000", None).unwrap();
        let b = cle(None, "", "FA-1", "1000", None).unwrap();
        assert_eq!(doublon_logique(&a, &b, None), Some(ForceDoublon::Possible));
    }

    #[test]
    fn identifiant_legal_prime_sur_le_nom() {
        let echelle = echelle();
        let legal = |id, nom| {
            let emetteur = EmetteurLu {
                tiers: None,
                identifiant_legal: Some(id),
                nom,
            };
            CleLogique::nouvelle(
                NatureDocument::Achat,
                emetteur,
                "N1",
                dec("10"),
                &echelle,
                None,
            )
            .unwrap()
        };
        let a = legal("123 456", "A");
        let b = legal("123456", "B");
        assert_eq!(doublon_logique(&a, &b, None), Some(ForceDoublon::Probable));
    }

    #[test]
    fn montant_ou_devise_ou_numero_differents() {
        let a = cle(Some(tiers("T1")), "D", "FA-1", "1000", None).unwrap();
        assert_eq!(
            doublon_logique(
                &a,
                &cle(Some(tiers("T1")), "D", "FA-1", "1001", None).unwrap(),
                None
            ),
            None
        );
        assert_eq!(
            doublon_logique(
                &a,
                &cle(Some(tiers("T1")), "D", "FA-2", "1000", None).unwrap(),
                None
            ),
            None
        );
        let autre_devise = DeviseTenue::nouvelle(Devise::parse("YYY").unwrap(), 0).unwrap();
        let emetteur = EmetteurLu {
            tiers: Some(tiers("T1")),
            identifiant_legal: None,
            nom: "D",
        };
        let b = CleLogique::nouvelle(
            NatureDocument::Achat,
            emetteur,
            "FA-1",
            dec("1000"),
            &autre_devise,
            None,
        )
        .unwrap();
        assert_eq!(doublon_logique(&a, &b, None), None);
    }

    #[test]
    fn achat_et_vente_ne_sont_jamais_des_doublons() {
        let emetteur = || EmetteurLu {
            tiers: Some(tiers("T1")),
            identifiant_legal: None,
            nom: "D",
        };
        let echelle = echelle();
        let nouvelle = |nature| {
            CleLogique::nouvelle(nature, emetteur(), "FA-1", dec("1000"), &echelle, None).unwrap()
        };
        let achat = nouvelle(NatureDocument::Achat);
        let vente = nouvelle(NatureDocument::Vente);
        assert_eq!(doublon_logique(&achat, &vente, None), None);
        assert_eq!(doublon_logique(&vente, &achat, None), None);
        assert!(doublon_logique(&vente, &vente, None).is_some());
    }

    #[test]
    fn montant_compare_a_l_echelle_de_la_devise() {
        let a = cle(Some(tiers("T1")), "D", "FA-1", "1000.2", None).unwrap();
        let b = cle(Some(tiers("T1")), "D", "FA-1", "999.8", None).unwrap();
        assert_eq!(doublon_logique(&a, &b, None), Some(ForceDoublon::Probable));
    }

    #[test]
    fn fenetre_de_dates_facultative() {
        let a = cle(
            Some(tiers("T1")),
            "D",
            "FA-1",
            "10",
            Some(date!(2026 - 01 - 01)),
        )
        .unwrap();
        let b = cle(
            Some(tiers("T1")),
            "D",
            "FA-1",
            "10",
            Some(date!(2026 - 03 - 15)),
        )
        .unwrap();
        assert!(doublon_logique(&a, &b, None).is_some());
        assert!(doublon_logique(&a, &b, Some(60)).is_none());
        assert!(doublon_logique(&a, &b, Some(74)).is_some());
        let sans_date = cle(Some(tiers("T1")), "D", "FA-1", "10", None).unwrap();
        assert!(doublon_logique(&a, &sans_date, Some(1)).is_some());
    }

    fn cle_quelconque() -> impl Strategy<Value = CleLogique> {
        (
            prop::option::of(0u8..3),
            "[a-cA-C é.-]{0,6}",
            "[a-bA-B0-2 /-]{0,5}",
            0i64..3,
            prop::option::of(0i64..200),
            any::<bool>(),
        )
            .prop_filter_map("numéro vide", |(t, nom, num, montant, jours, achat)| {
                let t = t.map(|i| IdTiers::parse(&format!("T{i}")).unwrap());
                let d = jours.map(|j| date!(2026 - 01 - 01) + time::Duration::days(j));
                let nature = if achat {
                    NatureDocument::Achat
                } else {
                    NatureDocument::Vente
                };
                let emetteur = EmetteurLu {
                    tiers: t,
                    identifiant_legal: None,
                    nom: &nom,
                };
                CleLogique::nouvelle(
                    nature,
                    emetteur,
                    &num,
                    Decimal::from(montant),
                    &echelle(),
                    d,
                )
            })
    }

    proptest! {
        /// Symétrie : le résultat ne dépend pas de l'ordre de traitement.
        #[test]
        fn symetrique(a in cle_quelconque(), b in cle_quelconque(), f in prop::option::of(0u32..100)) {
            prop_assert_eq!(doublon_logique(&a, &b, f), doublon_logique(&b, &a, f));
        }

        /// Une clé est toujours un doublon d'elle-même (réflexivité) avec une fenêtre quelconque.
        #[test]
        fn reflexive(a in cle_quelconque(), f in prop::option::of(0u32..100)) {
            prop_assert!(doublon_logique(&a, &a, f).is_some());
        }

        /// Réduire la fenêtre ne peut que retirer des doublons, jamais en créer.
        #[test]
        fn fenetre_monotone(a in cle_quelconque(), b in cle_quelconque(), f in 0u32..100) {
            if doublon_logique(&a, &b, Some(f)).is_some() {
                prop_assert!(doublon_logique(&a, &b, Some(f + 1)).is_some());
                prop_assert!(doublon_logique(&a, &b, None).is_some());
            }
        }

        /// La normalisation est idempotente.
        #[test]
        fn normalisation_idempotente(texte in "\\PC{0,20}") {
            let n = normaliser_nom(&texte);
            prop_assert_eq!(normaliser_nom(&n), n);
            let m = normaliser_numero(&texte);
            prop_assert_eq!(normaliser_numero(&m), m);
        }
    }
}
