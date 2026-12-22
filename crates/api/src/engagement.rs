//! Rapprochement d'un mouvement avec un engagement : niveaux du spec §9.4 (L4, PR 12b-2 ; plan L4
//! A'6, D6 ; règle absolue 6).
//!
//! Ce module est **pur** : il ne lit ni la base, ni l'horloge, ni le réseau, et **n'écrit rien**. Il
//! classe des lignes de tiers ouvertes d'écritures validées (les **engagements**, déjà filtrées par
//! la base : même tiers, sens contraire, devise de tenue) par rapport à un **mouvement** (avis de
//! virement) et rend des **propositions** ; ce que le code ne peut pas trancher reste à l'humain
//! (`compta-core` lettre, une route de L3 le demande, jamais ce module).
//!
//! # Ce que dit la spec (§9.4), rien de plus
//! 1. « Référence de facture présente dans le libellé » : **certain**.
//! 2. « Même montant + même tiers + date ± 30 jours » : **probable**.
//! 3. « Montant ± 1 % ou écart égal aux frais de l'opérateur + même tiers » : **possible**.
//! 4. « Aucun candidat » : **à justifier** (résultat vide).
//!
//! Le « même tiers » est garanti par l'appelant (la base ne rend que les lignes du tiers reconnu).
//!
//! # Références ouvertes (2026-12-22) et ce qui est choix Sigma
//! - **Référence** (niveau 1), repris des moteurs : un candidat « certain » doit être **unique**
//!   (OCA `account_reconcile_oca/models/account_bank_statement_line.py:980-1059`, `COUNT(*) = 1`
//!   à `:1059` ; Tryton `account_statement_rule/account.py:473-523`, `len(invoices) == 1` à `:521`),
//!   de **même sens** (OCA `:994-995` ; Tryton `:501-512`), la référence étant cherchée sans casse
//!   dans le libellé et le nom de l'écriture (OCA `:1035-1054` : la référence **du mouvement** est
//!   cherchée dans la facture, comme ici pour la référence de l'avis). Deux candidats qui citent la
//!   référence ne prouvent rien : chacun retombe à son niveau de montant (précédent de L3,
//!   `serveur/routes/rapprochement/suggestions.rs`).
//! - **Montant et date** (niveaux 2 et 3) : **choix Sigma**, la spec les chiffre et **aucun moteur
//!   lu** ne les applique : OCA et Tryton n'apparient que par référence ; Odoo, dans ce clone, n'a pas
//!   d'appariement de facture (celui de `account.reconcile.model` est réservé à l'édition Enterprise ;
//!   `account_reconcile_model.py:95-150` ne porte que des conditions de libellé et de montant sur la
//!   ligne de relevé). Les écarts de paiement restent ouverts ou sont soldés **par un humain** (Odoo
//!   `account/wizard/account_payment_register.py:134-142`, `payment_difference_handling` = « garder
//!   ouvert » ou « marquer payé » ; Tryton `account_statement/statement.py:1219-1223`,
//!   `pending_amount`) : ces lignes montrent seulement qu'un écart n'est jamais soldé par le code.
//!   **Choix Sigma** (aucun des deux ne le fonde) : le montant proposé est le **plus petit** du montant
//!   de l'avis et du résiduel ; la spec §10.1 admet le lettrage partiel (« acompte, règlement partiel »).
//! - **Une référence occupe des mots entiers** : « FA-2026-001 » n'est pas trouvée dans
//!   « FA-2026-0012 » (le chiffre qui suit n'est pas séparé), mais l'est dans « FA2026001 » ou
//!   « fa 2026 001 » (casse, accents et séparateurs ignorés). Même règle pour le numéro d'écriture
//!   cité dans le texte de l'avis (**sens inverse** de celui d'OCA, repris de L3 : choix Sigma).
//! - **Une référence prouve par un jeton**, pas par un mot : la référence de l'avis (au moins
//!   `reference_min` caractères normalisés) ou chaque mot du motif **qui contient un chiffre** (un
//!   mot comme « facture » se retrouve dans tout libellé), contenu dans le libellé normalisé de
//!   l'écriture ; ou bien le numéro de l'écriture figure dans le texte de l'avis. Normalisation de
//!   `compta-core` (`normaliser_numero` : sans casse, accents ni séparateurs).
//! - **Date** : la date comptable de l'écriture de la facture (précédent de L3 ; l'échéance n'est pas
//!   lue : choix Sigma).
//! - **Frais d'opérateur** : montants **fixes** déclarés par le dossier
//!   (`parametre_ia_dossier.engagement_frais_montants`) ; aucun barème n'est sourcé : **vide par
//!   défaut**. Un taux se règle par l'écart en pour cent.
//! - **Au plus [`PROPOSITIONS_MAX`] propositions** (choix Sigma : borne de présentation, l'humain
//!   tranche).
//!
//! **Paramétrable** : fenêtre de dates, écart en pour cent, frais fixes, longueur minimale d'une
//! référence (dossier, `0657` et `0659`) ; les chiffres de la spec sont les **défauts** du code.
//! Aucune valeur de pays, aucun numéro de compte.

use compta_core::normaliser_numero;
use rust_decimal::Decimal;
use time::Date;
use uuid::Uuid;

/// Fenêtre de dates par défaut d'un candidat « probable », en jours (spec §9.4 ; réglable par dossier).
pub const JOURS_PAR_DEFAUT: u32 = 30;

/// Écart de montant par défaut d'un candidat « possible », en pour cent du montant du mouvement
/// (spec §9.4 ; réglable par dossier).
pub const ECART_POURCENT_PAR_DEFAUT: Decimal = Decimal::ONE;

/// Nombre maximal de propositions rendues pour un mouvement (choix Sigma).
pub const PROPOSITIONS_MAX: usize = 5;

/// Niveau d'une proposition (spec §9.4). L'ordre est celui de la présentation : le meilleur d'abord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Niveau {
    /// Référence de facture trouvée, candidat unique.
    Certain,
    /// Même montant, même tiers, date dans la fenêtre.
    Probable,
    /// Écart de montant toléré ou égal à des frais déclarés.
    Possible,
}

impl Niveau {
    /// Code stocké (`proposition_rapprochement.niveau`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Certain => "certain",
            Self::Probable => "probable",
            Self::Possible => "possible",
        }
    }
}

/// Ce qui fonde un niveau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Critere {
    /// Référence de la facture présente dans le texte de l'avis (ou l'inverse).
    Reference,
    /// Montant égal, date dans la fenêtre.
    MontantDate,
    /// Montant égal, date **hors** de la fenêtre (niveau « possible » : seule la date manque).
    MontantHorsFenetre,
    /// Écart de montant dans la tolérance en pour cent du dossier.
    EcartPourcentage,
    /// Écart de montant égal à des frais d'opérateur déclarés.
    EcartFrais,
    /// L'avoir cite la facture d'origine (lien proposé par numéro exact, décision D4).
    FactureOrigine,
}

impl Critere {
    /// Code stocké (`proposition_rapprochement.critere`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::MontantDate => "montant_date",
            Self::MontantHorsFenetre => "montant_hors_fenetre",
            Self::EcartPourcentage => "ecart_pourcentage",
            Self::EcartFrais => "ecart_frais",
            Self::FactureOrigine => "facture_origine",
        }
    }
}

/// Mouvement à rapprocher : ce que l'avis de virement dit, déjà validé (données non fiables
/// comprises : ce module ne les interprète jamais autrement que par comparaison de texte).
#[derive(Debug, Clone, Copy)]
pub struct Mouvement<'a> {
    /// Montant strictement positif.
    pub montant: Decimal,
    /// Date de l'avis.
    pub date: Date,
    /// Référence lue sur l'avis.
    pub reference: Option<&'a str>,
    /// Motif lu sur l'avis.
    pub motif: Option<&'a str>,
}

/// Ligne de tiers ouverte d'une écriture validée, candidate au règlement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engagement {
    /// Écriture validée.
    pub ecriture: Uuid,
    /// Position de la ligne dans l'écriture.
    pub position: i16,
    /// Numéro de l'écriture dans la chaîne du journal.
    pub numero: String,
    /// Libellé de l'écriture.
    pub libelle: String,
    /// Date comptable de l'écriture.
    pub date: Date,
    /// Résiduel de la ligne (valeur absolue ; positif pour un engagement ouvert).
    pub residuel: Decimal,
}

/// Critères du dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Criteres {
    /// Fenêtre de dates d'un candidat « probable », en jours.
    pub jours: u32,
    /// Écart de montant d'un candidat « possible », en pour cent du montant du mouvement.
    pub ecart_pourcent: Decimal,
    /// Montants fixes de frais d'opérateur (devise de tenue).
    pub frais: Vec<Decimal>,
    /// Longueur minimale (caractères normalisés) d'une référence qui prouve.
    pub reference_min: usize,
}

impl Default for Criteres {
    fn default() -> Self {
        Self {
            jours: JOURS_PAR_DEFAUT,
            ecart_pourcent: ECART_POURCENT_PAR_DEFAUT,
            frais: Vec::new(),
            reference_min: 6,
        }
    }
}

/// Proposition : une ligne d'engagement, son niveau, ce qui le fonde et le montant à lettrer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposition {
    /// Écriture de la ligne d'engagement.
    pub ecriture: Uuid,
    /// Position de la ligne.
    pub position: i16,
    /// Niveau.
    pub niveau: Niveau,
    /// Critère.
    pub critere: Critere,
    /// Plus petit du montant du mouvement et du résiduel de la ligne.
    pub montant: Decimal,
}

fn ecart_jours(a: Date, b: Date) -> i64 {
    (a - b).whole_days().abs()
}

/// Texte normalisé **avec ses frontières de mots** : la suite des lettres et chiffres (sans casse,
/// accents ni séparateurs, comme [`normaliser_numero`]) et les décalages où un mot d'origine
/// commence ou finit. Une référence ne prouve que si elle occupe des mots **entiers** : « FA-2026-001 »
/// ne se retrouve pas dans « FA-2026-0012 » (le chiffre qui suit n'est pas séparé), tout en restant
/// retrouvée dans « FA2026001 » ou « fa 2026 001 » (les séparateurs ne comptent pas).
struct Normalise {
    colle: String,
    bornes: std::collections::BTreeSet<usize>,
}

impl Normalise {
    fn de(texte: &str) -> Self {
        let mut colle = String::new();
        let mut bornes = std::collections::BTreeSet::from([0]);
        for mot in texte.split(|c: char| !c.is_alphanumeric()) {
            let n = normaliser_numero(mot);
            if n.is_empty() {
                continue;
            }
            colle.push_str(&n);
            bornes.insert(colle.len());
        }
        Self { colle, bornes }
    }

    /// `motif` (déjà normalisé) occupe des mots entiers du texte.
    fn contient(&self, motif: &str) -> bool {
        if motif.is_empty() {
            return false;
        }
        self.colle.char_indices().any(|(debut, _)| {
            self.colle[debut..].starts_with(motif)
                && self.bornes.contains(&debut)
                && self.bornes.contains(&(debut + motif.len()))
        })
    }
}

/// Textes de l'avis, normalisés une seule fois : tout le texte (pour y chercher un numéro d'écriture)
/// et les jetons qui peuvent prouver une référence.
struct Textes {
    tout: Normalise,
    jetons: Vec<String>,
}

fn textes(m: &Mouvement<'_>, reference_min: usize) -> Textes {
    let min = reference_min.max(1);
    let mut jetons = Vec::new();
    // La référence de l'avis est un seul identifiant : elle se compare entière.
    if let Some(r) = m.reference {
        let n = normaliser_numero(r);
        if n.chars().count() >= min {
            jetons.push(n);
        }
    }
    // Le motif est un texte libre : chaque mot qui porte un chiffre peut être un numéro de facture.
    if let Some(motif) = m.motif {
        for mot in motif.split_whitespace() {
            let n = normaliser_numero(mot);
            if n.chars().count() >= min && n.chars().any(|c| c.is_ascii_digit()) {
                jetons.push(n);
            }
        }
    }
    jetons.sort();
    jetons.dedup();
    let tout = Normalise::de(&format!(
        "{} {}",
        m.reference.unwrap_or_default(),
        m.motif.unwrap_or_default()
    ));
    Textes { tout, jetons }
}

fn reference_trouvee(t: &Textes, e: &Engagement, reference_min: usize) -> bool {
    let libelle = Normalise::de(&e.libelle);
    if t.jetons.iter().any(|j| libelle.contient(j)) {
        return true;
    }
    let numero = normaliser_numero(&e.numero);
    numero.chars().count() >= reference_min.max(1) && t.tout.contient(&numero)
}

/// Niveau d'un candidat d'après le seul montant et la date (sans la référence).
fn niveau_de_montant(m: &Mouvement<'_>, e: &Engagement, k: &Criteres) -> Option<(Niveau, Critere)> {
    if e.residuel <= Decimal::ZERO || m.montant <= Decimal::ZERO {
        return None;
    }
    let ecart = (e.residuel - m.montant).abs();
    if ecart.is_zero() {
        // Même montant : probable dans la fenêtre, sinon possible, **étiqueté comme tel** (seule la
        // date manque ; ce n'est pas un écart toléré).
        return Some(if ecart_jours(m.date, e.date) <= i64::from(k.jours) {
            (Niveau::Probable, Critere::MontantDate)
        } else {
            (Niveau::Possible, Critere::MontantHorsFenetre)
        });
    }
    if k.frais.contains(&ecart) {
        return Some((Niveau::Possible, Critere::EcartFrais));
    }
    // ± p % du montant du mouvement, en décimal exact : 100 × |écart| ≤ p × montant.
    if ecart.checked_mul(Decimal::ONE_HUNDRED)? <= m.montant.checked_mul(k.ecart_pourcent)? {
        return Some((Niveau::Possible, Critere::EcartPourcentage));
    }
    None
}

/// Propositions pour `m` parmi `candidats` : au plus [`PROPOSITIONS_MAX`], dans l'ordre de
/// présentation (niveau, puis écart de dates, puis ordre de la chaîne). **Vide** : « à justifier »
/// (spec §9.4, point 4). Le résultat ne dépend pas de l'ordre des candidats.
#[must_use]
pub fn rapprocher(m: &Mouvement<'_>, candidats: &[Engagement], k: &Criteres) -> Vec<Proposition> {
    let t = textes(m, k.reference_min);
    let valides: Vec<&Engagement> = candidats
        .iter()
        .filter(|e| e.residuel > Decimal::ZERO)
        .collect();
    let citent: Vec<&Engagement> = valides
        .iter()
        .copied()
        .filter(|e| reference_trouvee(&t, e, k.reference_min))
        .collect();
    // Unicité : une seule facture cite la référence (OCA `:1059`, Tryton `:521`).
    let unique = match citent.as_slice() {
        [une] => Some((une.ecriture, une.position)),
        _ => None,
    };
    let mut retenus: Vec<(Niveau, Critere, &Engagement)> = valides
        .iter()
        .copied()
        .filter_map(|e| {
            if unique == Some((e.ecriture, e.position)) {
                Some((Niveau::Certain, Critere::Reference, e))
            } else {
                niveau_de_montant(m, e, k).map(|(n, c)| (n, c, e))
            }
        })
        .collect();
    retenus.sort_by(|(na, _, a), (nb, _, b)| {
        na.cmp(nb)
            .then_with(|| ecart_jours(m.date, a.date).cmp(&ecart_jours(m.date, b.date)))
            .then_with(|| (a.ecriture, a.position).cmp(&(b.ecriture, b.position)))
    });
    retenus
        .into_iter()
        .take(PROPOSITIONS_MAX)
        .map(|(niveau, critere, e)| Proposition {
            ecriture: e.ecriture,
            position: e.position,
            niveau,
            critere,
            montant: m.montant.min(e.residuel),
        })
        .collect()
}

/// Propositions d'imputation d'un **avoir** de `montant` sur les lignes ouvertes de sa facture
/// d'origine, **littéralement** la décision D6 du plan L4 : même tiers, même devise, **montant au plus
/// égal au solde** (les candidats sont déjà ceux de la facture citée, du même tiers et de la devise de
/// tenue). **Certain** : le lien vient d'un numéro de facture cité et exact. Un avoir qui dépasse le
/// solde n'est **pas** proposé : l'humain lettre à la main ; D7 (« aucun contrôle bloquant, au plus une
/// alerte d'information ») ne vaut que pour la **création** de l'avoir. Le montant proposé est celui de
/// l'avoir. Les moteurs lettrent l'avoir avec sa facture d'origine quand le lien existe (Odoo
/// `account_move.py:5777`, Tryton `account_invoice/invoice.py:1973-1993`) : ici, un humain valide, par
/// la voie de L3.
#[must_use]
pub fn imputer_avoir(montant: Decimal, candidats: &[Engagement]) -> Vec<Proposition> {
    if montant <= Decimal::ZERO {
        return Vec::new();
    }
    let mut v: Vec<&Engagement> = candidats.iter().filter(|e| e.residuel >= montant).collect();
    v.sort_by_key(|e| (e.ecriture, e.position));
    v.into_iter()
        .take(PROPOSITIONS_MAX)
        .map(|e| Proposition {
            ecriture: e.ecriture,
            position: e.position,
            niveau: Niveau::Certain,
            critere: Critere::FactureOrigine,
            montant,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use time::macros::date;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn facture(n: u128, libelle: &str, jour: Date, residuel: &str) -> Engagement {
        Engagement {
            ecriture: id(n),
            position: 1,
            numero: format!("AC-2026-{n:06}"),
            libelle: libelle.to_owned(),
            date: jour,
            residuel: d(residuel),
        }
    }

    fn avis<'a>(
        montant: &str,
        reference: Option<&'a str>,
        motif: Option<&'a str>,
    ) -> Mouvement<'a> {
        Mouvement {
            montant: d(montant),
            date: date!(2026 - 03 - 20),
            reference,
            motif,
        }
    }

    #[test]
    fn une_reference_unique_est_certaine_meme_sans_le_montant() {
        let c = [
            facture(
                1,
                "Fournisseur Alpha FA2026-001",
                date!(2026 - 03 - 01),
                "1000",
            ),
            facture(
                2,
                "Fournisseur Alpha FA2026-002",
                date!(2026 - 03 - 02),
                "500",
            ),
        ];
        let p = rapprocher(
            &avis("300", None, Some("Paiement facture FA2026-001 acompte")),
            &c,
            &Criteres::default(),
        );
        assert_eq!(p.len(), 1);
        assert_eq!(
            (p[0].niveau, p[0].critere),
            (Niveau::Certain, Critere::Reference)
        );
        assert_eq!((p[0].ecriture, p[0].montant), (id(1), d("300")));
    }

    #[test]
    fn un_mot_sans_chiffre_ne_prouve_rien() {
        // « facture » (7 caractères) figure dans le libellé, mais ce n'est pas une référence.
        let c = [facture(
            1,
            "Alpha facture mensuelle",
            date!(2026 - 03 - 01),
            "1000",
        )];
        let p = rapprocher(
            &avis("999", None, Some("Paiement facture mensuelle")),
            &c,
            &Criteres::default(),
        );
        assert!(p.iter().all(|x| x.niveau != Niveau::Certain));
    }

    #[test]
    fn deux_factures_qui_citent_la_reference_retombent_au_niveau_du_montant() {
        let c = [
            facture(1, "Alpha FA2026-001", date!(2026 - 03 - 10), "1000"),
            facture(2, "Alpha FA2026-001 (copie)", date!(2026 - 03 - 12), "700"),
        ];
        let p = rapprocher(
            &avis("1000", Some("FA2026-001"), None),
            &c,
            &Criteres::default(),
        );
        // Aucune n'est certaine ; la première a le même montant et une date voisine.
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].ecriture, p[0].niveau), (id(1), Niveau::Probable));
    }

    #[test]
    fn le_numero_de_l_ecriture_cite_dans_l_avis_est_une_reference() {
        let c = [facture(
            7,
            "Libellé sans numéro",
            date!(2026 - 01 - 01),
            "42",
        )];
        let p = rapprocher(
            &avis("10", Some("règlement AC-2026-000007"), None),
            &c,
            &Criteres::default(),
        );
        assert_eq!(
            (p[0].niveau, p[0].critere),
            (Niveau::Certain, Critere::Reference)
        );
    }

    #[test]
    fn probable_exige_le_meme_montant_et_la_fenetre() {
        let proche = facture(1, "x", date!(2026 - 02 - 18), "250"); // 30 jours avant le 20 mars
        let loin = facture(2, "x", date!(2026 - 02 - 17), "250"); // 31 jours
        let k = Criteres::default();
        let p = rapprocher(
            &avis("250", None, None),
            &[proche.clone(), loin.clone()],
            &k,
        );
        assert_eq!((p[0].ecriture, p[0].niveau), (id(1), Niveau::Probable));
        // Hors fenêtre, un montant égal reste « possible », sous son vrai nom : seule la date manque.
        assert_eq!(
            (p[1].ecriture, p[1].niveau, p[1].critere),
            (id(2), Niveau::Possible, Critere::MontantHorsFenetre)
        );
        // La fenêtre est celle du dossier.
        let large = Criteres { jours: 31, ..k };
        let p = rapprocher(&avis("250", None, None), &[loin], &large);
        assert_eq!(p[0].niveau, Niveau::Probable);
    }

    #[test]
    fn possible_dans_la_tolerance_en_pour_cent_et_pas_au_dela() {
        let c = [facture(1, "x", date!(2026 - 03 - 19), "10100")];
        let k = Criteres::default();
        // 10 000 contre 10 100 : écart de 1 % exactement, retenu.
        let p = rapprocher(&avis("10000", None, None), &c, &k);
        assert_eq!(
            (p[0].niveau, p[0].critere),
            (Niveau::Possible, Critere::EcartPourcentage)
        );
        assert_eq!(p[0].montant, d("10000"));
        // 10 000 contre 10 100,01 : au-delà.
        let c = [facture(1, "x", date!(2026 - 03 - 19), "10100.01")];
        assert_eq!(rapprocher(&avis("10000", None, None), &c, &k).len(), 0);
        // Tolérance du dossier à 2 %.
        let k2 = Criteres {
            ecart_pourcent: d("2"),
            ..k
        };
        assert_eq!(rapprocher(&avis("10000", None, None), &c, &k2).len(), 1);
    }

    #[test]
    fn un_ecart_egal_aux_frais_declares_est_possible() {
        // Facture de 10 000 payée 9 800 : 200 de frais, déclarés par le dossier ; 2 % > 1 %.
        let c = [facture(1, "x", date!(2026 - 03 - 19), "10000")];
        let sans = Criteres::default();
        assert_eq!(rapprocher(&avis("9800", None, None), &c, &sans).len(), 0);
        let avec = Criteres {
            frais: vec![d("100"), d("200")],
            ..sans
        };
        let p = rapprocher(&avis("9800", None, None), &c, &avec);
        assert_eq!(
            (p[0].niveau, p[0].critere),
            (Niveau::Possible, Critere::EcartFrais)
        );
        // Montant à lettrer : le plus petit des deux.
        assert_eq!(p[0].montant, d("9800"));
    }

    #[test]
    fn frais_en_devise_a_decimales_aucun_arrondi() {
        // Échelle à deux décimales (pays factice) : l'égalité est exacte, jamais flottante.
        let c = [facture(1, "x", date!(2026 - 03 - 19), "100.10")];
        let k = Criteres {
            ecart_pourcent: Decimal::ZERO,
            frais: vec![d("0.10")],
            ..Criteres::default()
        };
        let p = rapprocher(&avis("100.00", None, None), &c, &k);
        assert_eq!(p[0].critere, Critere::EcartFrais);
        let p = rapprocher(&avis("100.01", None, None), &c, &k);
        assert_eq!(p.len(), 0);
    }

    #[test]
    fn aucun_candidat_est_a_justifier() {
        assert_eq!(
            rapprocher(&avis("100", None, None), &[], &Criteres::default()).len(),
            0
        );
        // Un résiduel nul ou négatif n'est pas un engagement ouvert.
        let c = [facture(1, "x", date!(2026 - 03 - 19), "0")];
        assert_eq!(
            rapprocher(&avis("100", None, None), &c, &Criteres::default()).len(),
            0
        );
    }

    #[test]
    fn l_ordre_est_niveau_puis_proximite_puis_chaine_et_borne() {
        let c: Vec<Engagement> = (1..=8)
            .map(|n| facture(n, "x", date!(2026 - 03 - 20), "100"))
            .collect();
        let p = rapprocher(&avis("100", None, None), &c, &Criteres::default());
        assert_eq!(p.len(), PROPOSITIONS_MAX);
        let ids: Vec<Uuid> = p.iter().map(|x| x.ecriture).collect();
        assert_eq!(ids, (1..=5).map(id).collect::<Vec<_>>());
    }

    #[test]
    fn un_avoir_s_impute_sur_sa_facture_dans_la_limite_du_solde() {
        let c = [facture(1, "Alpha FA-1", date!(2026 - 03 - 01), "1000")];
        for montant in ["400", "1000"] {
            let p = imputer_avoir(d(montant), &c);
            assert_eq!(
                (p[0].niveau, p[0].critere, p[0].montant),
                (Niveau::Certain, Critere::FactureOrigine, d(montant))
            );
        }
        // D6 à la lettre : un avoir supérieur au solde n'est pas proposé (l'humain lettre à la main).
        assert_eq!(imputer_avoir(d("1000.01"), &c).len(), 0);
        // Facture soldée ou avoir nul : rien.
        assert_eq!(
            imputer_avoir(d("1"), &[facture(2, "x", date!(2026 - 03 - 01), "0")]).len(),
            0
        );
        assert_eq!(imputer_avoir(Decimal::ZERO, &c).len(), 0);
    }

    #[test]
    fn une_reference_est_un_mot_entier_pas_un_debut_de_numero() {
        let c = [facture(
            1,
            "Alpha FA-2026-0012",
            date!(2026 - 03 - 01),
            "1000",
        )];
        let k = Criteres::default();
        // « FA-2026-001 » n'est pas « FA-2026-0012 » : aucune preuve (et aucun montant ne convient).
        for reference in ["FA-2026-001", "FA2026001"] {
            let p = rapprocher(&avis("10", Some(reference), None), &c, &k);
            assert_eq!(p.len(), 0, "{reference}");
        }
        // Dans le motif aussi.
        let p = rapprocher(&avis("10", None, Some("solde FA-2026-001 merci")), &c, &k);
        assert_eq!(p.len(), 0);
        // Le numéro exact se retrouve, avec ou sans séparateurs, en fin ou au milieu du libellé.
        for (libelle, reference) in [
            ("Alpha FA-2026-001", "FA2026001"),
            ("Alpha FA-2026-001 solde", "FA-2026-001"),
            ("Alpha FA2026001", "fa 2026 001"),
        ] {
            let c = [facture(1, libelle, date!(2026 - 03 - 01), "1000")];
            let p = rapprocher(&avis("10", Some(reference), None), &c, &k);
            assert_eq!(p[0].niveau, Niveau::Certain, "{libelle} / {reference}");
        }
        // Le numéro d'écriture cité dans l'avis suit la même règle.
        let c = [facture(7, "x", date!(2026 - 01 - 01), "42")];
        let p = rapprocher(&avis("10", Some("règlement AC-2026-0000071"), None), &c, &k);
        assert_eq!(p.len(), 0);
    }

    proptest! {
        #[test]
        fn le_resultat_ne_depend_pas_de_l_ordre_des_candidats(
            residuels in proptest::collection::vec(1_u32..20_000, 1..10),
            montant in 1_u32..20_000,
            tourne in 0_usize..10,
        ) {
            let c: Vec<Engagement> = residuels
                .iter()
                .enumerate()
                .map(|(i, r)| facture(i as u128 + 1, "Alpha", date!(2026 - 03 - 10), &r.to_string()))
                .collect();
            let mut b = c.clone();
            let n = b.len();
            b.rotate_left(tourne % n);
            b.reverse();
            let k = Criteres::default();
            let m = avis(&montant.to_string(), None, None);
            prop_assert_eq!(rapprocher(&m, &c, &k), rapprocher(&m, &b, &k));
        }

        #[test]
        fn le_montant_propose_ne_depasse_ni_le_montant_ni_le_residuel(
            residuel in 1_u32..1_000_000,
            montant in 1_u32..1_000_000,
            pourcent in 0_u32..50,
        ) {
            let c = [facture(1, "x", date!(2026 - 03 - 10), &residuel.to_string())];
            let k = Criteres { ecart_pourcent: Decimal::from(pourcent), ..Criteres::default() };
            for p in rapprocher(&avis(&montant.to_string(), None, None), &c, &k) {
                prop_assert!(p.montant > Decimal::ZERO);
                prop_assert!(p.montant <= Decimal::from(montant));
                prop_assert!(p.montant <= Decimal::from(residuel));
            }
        }
    }
}
