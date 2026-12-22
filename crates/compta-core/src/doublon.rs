//! Règle d'unicité du doublon logique (ADR 0040 point 2 ; spec §8.4, §9.3).
//!
//! Deux pièces sont un doublon logique quand elles ont la **même nature** (facture ou avoir, achat
//! ou vente), le **même émetteur**, le **même numéro** et le **même montant** (TTC, à l'échelle de
//! la devise), dans la **même devise**. Une facture et son avoir ne le sont jamais. Le module est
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
//! - **avoirs** (L4-40, D5 ; ouvert le 2026-12-14) : Odoo exige le **même `move_type`** (`:2187`),
//!   et `in_refund` n'est pas `in_invoice` (`:59-67`) ; OCA filtre sur `("move_type", "=", type)`
//!   (`edi/account_invoice_import/wizard/account_invoice_import.py:769`) avec `in_refund` pour un
//!   avoir (`:678`) : facture et avoir ne sont jamais comparés. Tryton ne le peut pas : l'avoir y a
//!   le **même** `type` que la facture (`:2237`, `_credit` copie `type`, `:1956-1966`), donc seul
//!   Odoo et OCA convergent ; Sigma suit leur effet (la nature de pièce est dans la clé) ;
//! - convergence des deux : le tiers doit être le même quand il est connu ; **choix Sigma** :
//!   le montant est comparé (plus étroit que Tryton), le numéro est exigé (plus étroit qu'Odoo),
//!   la fenêtre de dates est facultative (paramètre du dossier, absente par défaut).
//!
//! La règle est **symétrique** et **indépendante de l'ordre de traitement** (propriétés testées).

use rust_decimal::Decimal;
use time::Date;

use crate::ecriture::IdTiers;
use crate::montant::{Devise, DeviseTenue};
use crate::proposition::{NatureDocument, NaturePiece};

/// Force d'un doublon logique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ForceDoublon {
    /// Même numéro et même montant, mais l'émetteur n'est pas établi (tiers inconnu d'au moins
    /// un côté et émetteurs différents) : ADR 0040 point 2, « possible ».
    Possible,
    /// Même numéro et même montant, et même tiers connu ou même émetteur normalisé.
    Probable,
}

impl ForceDoublon {
    /// Code stable du motif (`doublon_piece.motif`, couche 2 de l'ADR 0040).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Possible => "logique_possible",
            Self::Probable => "logique_probable",
        }
    }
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
    nature_piece: NaturePiece,
    tiers: Option<IdTiers>,
    emetteur: Emetteur,
    numero: String,
    montant: Decimal,
    devise: Devise,
    date: Option<Date>,
}

impl CleLogique {
    /// Construit la clé. `nature` : achat ou vente, **même type exigé** (Tryton `:2237`, Odoo
    /// `:2187`) : une facture d'achat et une facture de vente ne sont jamais des doublons.
    /// `nature_piece` : facture ou avoir, **même nature exigée** (Odoo `:2187`, OCA `:769`) : une
    /// facture et son avoir de mêmes émetteur, numéro et montant ne sont pas des doublons (deux
    /// avoirs identiques le restent). Sans identifiant légal, le nom sert. Le montant est le
    /// **TTC**, **positif** pour un avoir comme pour une facture, arrondi à l'échelle de la devise
    /// du document (`echelle`).
    ///
    /// Retourne `None` si le numéro est vide après normalisation : **sans numéro lisible, pas de
    /// doublon logique** (Tryton `:2229` ; ADR 0040), seulement la couche 3 de l'ADR.
    #[must_use]
    pub fn nouvelle(
        nature: NatureDocument,
        nature_piece: NaturePiece,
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
            nature_piece,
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
/// - nature (achat ou vente), nature de pièce (facture ou avoir), devise, numéro et montant
///   identiques exigés ;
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
        || a.nature_piece != b.nature_piece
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

/// Compare une clé à celles des **autres pièces du même dossier** (l'appelant ne charge que
/// celles-là, ADR 0040 point 4) et rend les doublons trouvés, du plus fort au plus faible, puis
/// par identifiant croissant : **le résultat ne dépend ni de l'ordre des candidats ni de l'ordre de
/// traitement des pièces** (propriété testée). Une proposition, jamais une action : la décision de
/// fusionner ou de rejeter est humaine (règle absolue 6).
#[must_use]
pub fn chercher_doublons<I: Ord + Copy>(
    cle: &CleLogique,
    candidats: &[(I, CleLogique)],
    fenetre_jours: Option<u32>,
) -> Vec<(I, ForceDoublon)> {
    let mut trouves: Vec<(I, ForceDoublon)> = candidats
        .iter()
        .filter_map(|(id, autre)| doublon_logique(cle, autre, fenetre_jours).map(|f| (*id, f)))
        .collect();
    trouves.sort_by(|(ia, fa), (ib, fb)| fb.cmp(fa).then(ia.cmp(ib)));
    trouves.dedup_by_key(|(id, _)| *id);
    trouves
}

/// Un achat vu par l'une de ses deux pièces, facture d'achat ou reçu, sous la forme que compare la
/// couche 4 de l'ADR 0040 (reçu d'un achat déjà facturé, payé comptant).
///
/// **Choix Sigma par analogie avec la spec §9.4** (mouvement et engagement : même tiers, même
/// montant, ± 30 jours), **à confirmer par l'expert-comptable** : la spec §9.3 dit seulement
/// « écriture d'achat (facture) + écriture de caisse (reçu comme preuve du règlement), jamais deux
/// achats » ; aucun critère n'y est donné. Aucun moteur ne compare un reçu à une facture : Odoo
/// exige le même `move_type` pour son bandeau de doublon (`account_move.py:2187` ; `in_receipt`
/// est distinct de `in_invoice`, `:151`) ; **Tryton n'a pas de reçu** (son `type` ne dit que le
/// sens, `out` ou `in`, `account_invoice/invoice.py:98-101`). Les deux rapprochent un **règlement**
/// d'une facture : Odoo regroupe les factures à payer ensemble par tiers, compte, devise **et
/// compte bancaire** (`account_payment_register.py:266-283`), Tryton propose pour le paiement la
/// devise et le montant à payer de la facture de ce tiers (`invoice.py:4054-4057`, `:1806-1830`).
/// Même tiers et même devise sont donc un point commun ; montant exact et fenêtre sont un choix Sigma.
///
/// Les quatre éléments sont **obligatoires** : un tiers inconnu, un montant nul, une devise ou une
/// date absentes ne donnent pas de clé, donc aucune proposition (sans tiers connu, un montant
/// voisin ne prouve rien). Le montant est comparé **exactement** (décimal, sans arrondi : la sortie
/// du modèle est déjà validée à l'échelle de la devise).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleAchatPaye {
    tiers: IdTiers,
    montant: Decimal,
    devise: Devise,
    date: Date,
}

impl CleAchatPaye {
    /// Construit la clé, ou `None` si le tiers (rapproché **avant** la recherche), la date ou un
    /// montant strictement positif manquent.
    #[must_use]
    pub fn nouvelle(
        tiers: Option<IdTiers>,
        montant_ttc: Decimal,
        devise: Devise,
        date: Option<Date>,
    ) -> Option<Self> {
        if montant_ttc <= Decimal::ZERO {
            return None;
        }
        Some(Self {
            tiers: tiers?,
            montant: montant_ttc.normalize(),
            devise,
            date: date?,
        })
    }

    /// Montant TTC, positif.
    #[must_use]
    pub const fn montant(&self) -> Decimal {
        self.montant
    }

    /// Devise du document.
    #[must_use]
    pub const fn devise(&self) -> Devise {
        self.devise
    }
}

/// Un reçu et une facture d'achat sont-ils le même achat payé comptant ? Même tiers connu, même
/// TTC exact, même devise, dates à `fenetre_jours` jours au plus l'une de l'autre. La fonction est
/// **symétrique**. L'appelant ne compare que **une facture d'achat** (jamais un avoir, D5 ; jamais
/// une vente) et **un reçu**, tous **du même dossier**.
#[must_use]
pub fn meme_achat_paye(a: &CleAchatPaye, b: &CleAchatPaye, fenetre_jours: u32) -> bool {
    a.tiers == b.tiers
        && a.montant == b.montant
        && a.devise == b.devise
        && (a.date - b.date).whole_days().unsigned_abs() <= u64::from(fenetre_jours)
}

/// Identifiants des candidats qui sont le même achat que `cle`, par identifiant croissant, sans
/// doublon : le résultat ne dépend ni de l'ordre des candidats ni de l'ordre de traitement.
#[must_use]
pub fn chercher_achats_payes<I: Ord + Copy>(
    cle: &CleAchatPaye,
    candidats: &[(I, CleAchatPaye)],
    fenetre_jours: u32,
) -> Vec<I> {
    let mut trouves: Vec<I> = candidats
        .iter()
        .filter(|(_, autre)| meme_achat_paye(cle, autre, fenetre_jours))
        .map(|(id, _)| *id)
        .collect();
    trouves.sort();
    trouves.dedup();
    trouves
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
            NaturePiece::Facture,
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
                NaturePiece::Facture,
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
            NaturePiece::Facture,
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
            CleLogique::nouvelle(
                nature,
                NaturePiece::Facture,
                emetteur(),
                "FA-1",
                dec("1000"),
                &echelle,
                None,
            )
            .unwrap()
        };
        let achat = nouvelle(NatureDocument::Achat);
        let vente = nouvelle(NatureDocument::Vente);
        assert_eq!(doublon_logique(&achat, &vente, None), None);
        assert_eq!(doublon_logique(&vente, &achat, None), None);
        assert!(doublon_logique(&vente, &vente, None).is_some());
    }

    /// Clé d'une pièce de nature donnée, mêmes émetteur, numéro et montant.
    fn cle_de_nature(
        nature: NatureDocument,
        nature_piece: NaturePiece,
        montant: &str,
    ) -> CleLogique {
        let emetteur = EmetteurLu {
            tiers: Some(tiers("T1")),
            identifiant_legal: None,
            nom: "D",
        };
        CleLogique::nouvelle(
            nature,
            nature_piece,
            emetteur,
            "FA-1",
            dec(montant),
            &echelle(),
            None,
        )
        .unwrap()
    }

    /// L4-40, critère 1 : une facture et un avoir de mêmes émetteur, numéro et montant ne sont
    /// pas un doublon (achat comme vente) ; deux avoirs identiques le sont.
    #[test]
    fn facture_et_avoir_ne_sont_jamais_des_doublons() {
        for nature in [NatureDocument::Achat, NatureDocument::Vente] {
            let facture = cle_de_nature(nature, NaturePiece::Facture, "1000");
            let avoir = cle_de_nature(nature, NaturePiece::Avoir, "1000");
            assert_eq!(doublon_logique(&facture, &avoir, None), None);
            assert_eq!(doublon_logique(&avoir, &facture, None), None);
            assert_eq!(
                doublon_logique(&avoir, &avoir.clone(), None),
                Some(ForceDoublon::Probable)
            );
            assert!(doublon_logique(&facture, &facture.clone(), None).is_some());
        }
        // Un avoir d'achat et un avoir de vente ne sont pas non plus des doublons.
        let achat = cle_de_nature(NatureDocument::Achat, NaturePiece::Avoir, "1000");
        let vente = cle_de_nature(NatureDocument::Vente, NaturePiece::Avoir, "1000");
        assert_eq!(doublon_logique(&achat, &vente, None), None);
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

    #[test]
    fn la_recherche_classe_les_doublons_et_ignore_les_autres() {
        let a = cle(Some(tiers("T1")), "Dupont", "FA-1", "1000", None).unwrap();
        let candidats = vec![
            (3u32, cle(None, "Autre", "FA-1", "1000", None).unwrap()),
            (
                2,
                cle(Some(tiers("T1")), "Dupont SA", "fa 1", "1000", None).unwrap(),
            ),
            (
                1,
                cle(Some(tiers("T2")), "Dupont", "FA-1", "1000", None).unwrap(),
            ),
            (
                4,
                cle(Some(tiers("T1")), "Dupont", "FA-2", "1000", None).unwrap(),
            ),
        ];
        assert_eq!(
            chercher_doublons(&a, &candidats, None),
            vec![(2, ForceDoublon::Probable), (3, ForceDoublon::Possible)]
        );
        assert_eq!(ForceDoublon::Probable.code(), "logique_probable");
        assert_eq!(ForceDoublon::Possible.code(), "logique_possible");
    }

    fn cle_quelconque() -> impl Strategy<Value = CleLogique> {
        (
            prop::option::of(0u8..3),
            "[a-cA-C é.-]{0,6}",
            "[a-bA-B0-2 /-]{0,5}",
            0i64..3,
            prop::option::of(0i64..200),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_filter_map(
                "numéro vide",
                |(t, nom, num, montant, jours, achat, avoir)| {
                    let t = t.map(|i| IdTiers::parse(&format!("T{i}")).unwrap());
                    let d = jours.map(|j| date!(2026 - 01 - 01) + time::Duration::days(j));
                    let nature = if achat {
                        NatureDocument::Achat
                    } else {
                        NatureDocument::Vente
                    };
                    let nature_piece = if avoir {
                        NaturePiece::Avoir
                    } else {
                        NaturePiece::Facture
                    };
                    let emetteur = EmetteurLu {
                        tiers: t,
                        identifiant_legal: None,
                        nom: &nom,
                    };
                    CleLogique::nouvelle(
                        nature,
                        nature_piece,
                        emetteur,
                        &num,
                        Decimal::from(montant),
                        &echelle(),
                        d,
                    )
                },
            )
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

        /// PR 10 : la recherche dans un dossier ne dépend pas de l'ordre des candidats, ne rend
        /// que des candidats réellement comparables, du plus fort au plus faible, sans répétition.
        #[test]
        fn la_recherche_ne_depend_pas_de_l_ordre_des_candidats(
            cle in cle_quelconque(),
            candidats in prop::collection::vec(cle_quelconque(), 0..8),
            f in prop::option::of(0u32..100),
            tour in 0usize..8,
        ) {
            let liste: Vec<(u32, CleLogique)> = (0u32..).zip(candidats).collect();
            let mut tournee = liste.clone();
            if !tournee.is_empty() {
                let n = tournee.len();
                tournee.rotate_left(tour % n);
                tournee.reverse();
            }
            let trouves = chercher_doublons(&cle, &liste, f);
            prop_assert_eq!(&trouves, &chercher_doublons(&cle, &tournee, f));
            for (id, force) in &trouves {
                prop_assert_eq!(doublon_logique(&cle, &liste[*id as usize].1, f), Some(*force));
            }
            prop_assert!(trouves.windows(2).all(|w| w[0].1 > w[1].1 || (w[0].1 == w[1].1 && w[0].0 < w[1].0)));
        }

        /// L4-40 : quels que soient émetteur, numéro, montant, devise et date, une facture et un
        /// avoir de même sens ne sont jamais un doublon, et le résultat ne dépend que de la nature
        /// de pièce : deux pièces de même nature restent comparées comme avant.
        #[test]
        fn facture_et_avoir_jamais_comparables(
            t in prop::option::of(0u8..3),
            nom in "[a-cA-C é.-]{0,6}",
            num in "[a-bA-B0-2 /-]{1,5}",
            montant in 0i64..100_000,
            achat in any::<bool>(),
            f in prop::option::of(0u32..100),
        ) {
            let nature = if achat { NatureDocument::Achat } else { NatureDocument::Vente };
            let t = t.map(|i| IdTiers::parse(&format!("T{i}")).unwrap());
            let fabrique = |piece| {
                let emetteur = EmetteurLu { tiers: t.clone(), identifiant_legal: None, nom: &nom };
                CleLogique::nouvelle(nature, piece, emetteur, &num, Decimal::from(montant), &echelle(), None)
            };
            if let (Some(facture), Some(avoir)) = (fabrique(NaturePiece::Facture), fabrique(NaturePiece::Avoir)) {
                prop_assert_eq!(doublon_logique(&facture, &avoir, f), None);
                prop_assert_eq!(doublon_logique(&avoir, &facture, f), None);
                prop_assert!(doublon_logique(&avoir, &avoir, f).is_some());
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

    fn achat(
        t: Option<&str>,
        montant: &str,
        devise: &str,
        d: Option<Date>,
    ) -> Option<CleAchatPaye> {
        CleAchatPaye::nouvelle(
            t.map(tiers),
            dec(montant),
            Devise::parse(devise).unwrap(),
            d,
        )
    }

    #[test]
    fn achat_paye_meme_tiers_montant_devise_et_fenetre() {
        let facture = achat(Some("T1"), "118.00", "ZZD", Some(date!(2026 - 12 - 01))).unwrap();
        let recu = achat(Some("T1"), "118", "ZZD", Some(date!(2026 - 12 - 31))).unwrap();
        assert!(meme_achat_paye(&facture, &recu, 30));
        assert!(meme_achat_paye(&recu, &facture, 30));
        // Un jour de plus que la fenêtre : plus le même achat ; la fenêtre est celle de l'appelant.
        let tard = achat(Some("T1"), "118", "ZZD", Some(date!(2027 - 01 - 01))).unwrap();
        assert!(!meme_achat_paye(&facture, &tard, 30));
        assert!(meme_achat_paye(&facture, &tard, 31));
        assert!(!meme_achat_paye(&facture, &recu, 29));
    }

    #[test]
    fn achat_paye_exige_tiers_connu_date_et_montant_positif() {
        let jour = Some(date!(2026 - 12 - 01));
        assert!(achat(None, "118", "ZZD", jour).is_none());
        assert!(achat(Some("T1"), "118", "ZZD", None).is_none());
        assert!(achat(Some("T1"), "0", "ZZD", jour).is_none());
        assert!(achat(Some("T1"), "-5", "ZZD", jour).is_none());
    }

    #[test]
    fn achat_paye_differences_de_tiers_de_montant_ou_de_devise() {
        let jour = Some(date!(2026 - 12 - 01));
        let base = achat(Some("T1"), "118.50", "ZZD", jour).unwrap();
        for autre in [
            achat(Some("T2"), "118.50", "ZZD", jour),
            achat(Some("T1"), "118.51", "ZZD", jour),
            achat(Some("T1"), "118.50", "YYD", jour),
        ] {
            assert!(!meme_achat_paye(&base, &autre.unwrap(), 30));
        }
        // Fenêtre nulle : le même jour seulement.
        assert!(meme_achat_paye(&base, &base.clone(), 0));
    }

    #[test]
    fn chercher_achats_payes_est_trie_et_sans_doublon() {
        let jour = Some(date!(2026 - 12 - 01));
        let cle = achat(Some("T1"), "10", "ZZD", jour).unwrap();
        let bon = achat(Some("T1"), "10", "ZZD", jour).unwrap();
        let mauvais = achat(Some("T2"), "10", "ZZD", jour).unwrap();
        let trouves = chercher_achats_payes(
            &cle,
            &[(3, bon.clone()), (1, mauvais), (2, bon.clone()), (3, bon)],
            30,
        );
        assert_eq!(trouves, vec![2, 3]);
    }

    proptest! {
        #[test]
        fn achat_paye_symetrique(
            ma in 1_i64..1000, mb in 1_i64..1000, ja in 0_i64..120, jb in 0_i64..120,
            ta in 0_u8..3, tb in 0_u8..3, fenetre in 0_u32..90,
        ) {
            let base = date!(2026 - 01 - 01);
            let cle = |m: i64, j: i64, t: u8| {
                CleAchatPaye::nouvelle(
                    Some(tiers(&format!("T{t}"))),
                    Decimal::from(m),
                    Devise::parse("ZZD").unwrap(),
                    Some(base + time::Duration::days(j)),
                )
                .unwrap()
            };
            let (a, b) = (cle(ma, ja, ta), cle(mb, jb, tb));
            prop_assert_eq!(meme_achat_paye(&a, &b, fenetre), meme_achat_paye(&b, &a, fenetre));
            prop_assert_eq!(
                meme_achat_paye(&a, &b, fenetre),
                ta == tb && ma == mb && (ja - jb).unsigned_abs() <= u64::from(fenetre)
            );
        }
    }
}
