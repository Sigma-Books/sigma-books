//! Valeurs typées d'une sortie du modèle.
//!
//! Deux niveaux d'échec (ADR 0038 point 2) :
//! - **structurel** : le type JSON est faux (un montant en nombre JSON, un objet là où un
//!   texte est attendu) : la désérialisation échoue, la sortie est refusée en entier ;
//! - **sémantique d'un champ isolé** : la chaîne est bien une chaîne mais ne se lit pas
//!   (date inexistante, montant mal formé, devise inconnue) : le champ devient
//!   [`Champ::Illisible`] et le validateur ajoute l'alerte `champ_illisible` (Tryton ignore la
//!   valeur inutilisable, `document_incoming_ocr/document.py:80-125`).
//!
//! **Montants : jamais de flottant** (règle absolue 2). Un montant est une **chaîne décimale**
//! `-?[0-9]+(\.[0-9]+)?` lue en [`Decimal`] exact (`from_str_exact` : aucun arrondi).

use std::fmt;
use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use time::{Date, Month};

/// Longueur maximale d'un nombre décimal en texte (choix Sigma ; `Decimal` en porte 28
/// chiffres au plus).
pub const LONGUEUR_DECIMAL_MAX: usize = 40;
/// Échelle maximale d'une quantité, d'un prix unitaire ou d'un taux (choix Sigma).
pub const ECHELLE_NOMBRE_MAX: u32 = 8;

/// Construction d'une valeur à partir d'un texte de la sortie ; `None` = illisible.
pub trait DepuisTexte: Sized {
    /// Lit le texte, ou renvoie `None` s'il ne se lit pas.
    fn depuis_texte(texte: &str) -> Option<Self>;
}

/// Champ typé d'une sortie : absent (`null` ou clé omise), lu, ou illisible.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Champ<T> {
    /// `null` ou clé omise.
    #[default]
    Absent,
    /// Valeur lue.
    Valeur(T),
    /// Chaîne présente mais inutilisable.
    Illisible,
}

impl<T> Champ<T> {
    /// La valeur lue, si elle existe.
    #[must_use]
    pub const fn valeur(&self) -> Option<&T> {
        match self {
            Self::Valeur(v) => Some(v),
            _ => None,
        }
    }

    /// Vrai si la chaîne était présente mais illisible.
    #[must_use]
    pub const fn est_illisible(&self) -> bool {
        matches!(self, Self::Illisible)
    }
}

struct VisiteurChamp<T>(PhantomData<T>);

impl<'de, T: DepuisTexte> Visitor<'de> for VisiteurChamp<T> {
    type Value = Champ<T>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("une chaîne ou null")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Champ::Absent)
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Champ::Absent)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_str<E: de::Error>(self, texte: &str) -> Result<Self::Value, E> {
        Ok(T::depuis_texte(texte).map_or(Champ::Illisible, Champ::Valeur))
    }
}

/// Réécriture : absent = `null`, valeur = sa forme texte, illisible = chaîne vide (qui se relit
/// « illisible » : aucune valeur ne se lit depuis une chaîne vide).
impl<T: fmt::Display> Serialize for Champ<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent => s.serialize_none(),
            Self::Valeur(v) => s.collect_str(v),
            Self::Illisible => s.serialize_str(""),
        }
    }
}

impl<'de, T: DepuisTexte> Deserialize<'de> for Champ<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(VisiteurChamp(PhantomData))
    }
}

/// Lit un nombre décimal en texte, sans arrondi : signe `-` facultatif (si `signe`), chiffres,
/// point et chiffres facultatifs. Ni `+`, ni espace, ni séparateur de milliers, ni exposant.
fn lire_decimal(texte: &str, signe: bool) -> Option<Decimal> {
    if texte.is_empty() || texte.len() > LONGUEUR_DECIMAL_MAX {
        return None;
    }
    let sans_signe = match texte.strip_prefix('-') {
        Some(reste) if signe => reste,
        Some(_) => return None,
        None => texte,
    };
    let (entier, fraction) = match sans_signe.split_once('.') {
        Some((e, f)) => (e, Some(f)),
        None => (sans_signe, None),
    };
    let chiffres = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !chiffres(entier) || fraction.is_some_and(|f| !chiffres(f)) {
        return None;
    }
    Decimal::from_str_exact(texte).ok()
}

/// Valeur qui porte un [`Decimal`] (contrôle d'échelle des montants).
pub trait AvecDecimal {
    /// Le nombre exact.
    fn decimal(&self) -> Decimal;
}

macro_rules! decimal_texte {
    ($(#[$meta:meta])* $nom:ident, $signe:expr, $verifier:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $nom(Decimal);

        impl $nom {
            /// Le nombre exact.
            #[must_use]
            pub const fn valeur(&self) -> Decimal {
                self.0
            }
        }

        impl AvecDecimal for $nom {
            fn decimal(&self) -> Decimal {
                self.0
            }
        }

        impl DepuisTexte for $nom {
            fn depuis_texte(texte: &str) -> Option<Self> {
                let d = lire_decimal(texte, $signe)?;
                let verifier: fn(&Decimal) -> bool = $verifier;
                verifier(&d).then_some(Self(d))
            }
        }

        impl fmt::Display for $nom {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

decimal_texte!(
    /// Montant **positif ou nul**, en devise du document. L'échelle (nombre de décimales de la
    /// devise) est contrôlée par le validateur, qui connaît la devise.
    Montant,
    false,
    |_| true
);
decimal_texte!(
    /// Montant **signé** (solde d'un relevé : un compte peut être débiteur).
    MontantSigne,
    true,
    |_| true
);
decimal_texte!(
    /// Quantité ou prix unitaire : positif ou nul, échelle bornée (une quantité ou un prix
    /// unitaire n'a pas l'échelle de la devise).
    NombreDecimal,
    false,
    |d| d.normalize().scale() <= ECHELLE_NOMBRE_MAX
);
decimal_texte!(
    /// Taux en pourcentage, de 0 à 100, échelle bornée. Sa conformité au paquet du pays est un
    /// contrôle de `compta-core`, pas d'ici.
    Taux,
    false,
    |d| d.normalize().scale() <= ECHELLE_NOMBRE_MAX && *d <= Decimal::ONE_HUNDRED
);

/// Date ISO 8601 `AAAA-MM-JJ`, **strictement** (dix caractères, calendrier grégorien réel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateIso(Date);

impl DateIso {
    /// La date.
    #[must_use]
    pub const fn date(&self) -> Date {
        self.0
    }
}

impl fmt::Display for DateIso {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day()
        )
    }
}

impl DepuisTexte for DateIso {
    fn depuis_texte(texte: &str) -> Option<Self> {
        let o = texte.as_bytes();
        if o.len() != 10 || o[4] != b'-' || o[7] != b'-' {
            return None;
        }
        let nombre = |plage: &[u8]| -> Option<u32> {
            plage.iter().try_fold(0_u32, |acc, b| {
                b.is_ascii_digit().then(|| acc * 10 + u32::from(b - b'0'))
            })
        };
        let annee = i32::try_from(nombre(&o[0..4])?).ok()?;
        let mois = Month::try_from(u8::try_from(nombre(&o[5..7])?).ok()?).ok()?;
        let jour = u8::try_from(nombre(&o[8..10])?).ok()?;
        Date::from_calendar_date(annee, mois, jour).ok().map(Self)
    }
}

/// Code de devise : trois lettres majuscules ASCII (forme de l'ISO 4217). Sa **connaissance**
/// (est-elle une devise gérée ?) est contrôlée contre la liste du contexte.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CodeDevise(String);

impl CodeDevise {
    /// Construit un code, ou `None` si la forme n'est pas trois lettres majuscules ASCII.
    #[must_use]
    pub fn new(code: &str) -> Option<Self> {
        Self::depuis_texte(code)
    }

    /// Le code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CodeDevise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl DepuisTexte for CodeDevise {
    fn depuis_texte(texte: &str) -> Option<Self> {
        (texte.len() == 3 && texte.bytes().all(|b| b.is_ascii_uppercase()))
            .then(|| Self(texte.to_owned()))
    }
}

/// Texte court tiré d'un document ou écrit par le modèle. **Jamais interprété** : affiché comme
/// du texte (ADR 0038 point 3). La longueur, les caractères de contrôle et les caractères
/// bidirectionnels sont contrôlés par le validateur, qui connaît la borne.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TexteCourt(String);

impl TexteCourt {
    /// Le texte.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Liste qui tolère `null` (un modèle écrit souvent `null` pour une liste vide).
pub(crate) fn liste<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimaux_stricts() {
        for bon in ["0", "12", "12.5", "0.001", "007.50", "1500.00"] {
            assert!(Montant::depuis_texte(bon).is_some(), "{bon}");
        }
        for mauvais in [
            "", "-1", "+1", " 1", "1 ", "1,5", "1 500", "1e3", "1.", ".5", "NaN", "0x10", "１２",
            "1.2.3", "--1",
        ] {
            assert!(Montant::depuis_texte(mauvais).is_none(), "{mauvais:?}");
        }
        assert!(MontantSigne::depuis_texte("-12.5").is_some());
        assert!(MontantSigne::depuis_texte("--12").is_none());
    }

    #[test]
    fn aucun_arrondi_silencieux() {
        // 29 décimales : `from_str` arrondirait, `from_str_exact` refuse.
        assert!(Montant::depuis_texte("0.12345678901234567890123456789").is_none());
    }

    #[test]
    fn taux_et_nombres_bornes() {
        assert!(Taux::depuis_texte("100").is_some());
        assert!(Taux::depuis_texte("100.01").is_none());
        assert!(Taux::depuis_texte("18.000000000").is_some());
        assert!(NombreDecimal::depuis_texte("0.123456789").is_none());
    }

    #[test]
    fn dates_strictes() {
        assert!(DateIso::depuis_texte("2024-02-29").is_some());
        for mauvaise in [
            "2023-02-29",
            "2024-13-01",
            "2024-00-10",
            "2024-1-1",
            "24-01-01",
            "2024/01/01",
            "2024-01-01T00:00:00Z",
            " 2024-01-01",
            "2024-01-3１",
        ] {
            assert!(DateIso::depuis_texte(mauvaise).is_none(), "{mauvaise:?}");
        }
    }

    #[test]
    fn devise_forme() {
        assert!(CodeDevise::new("EUR").is_some());
        for mauvais in ["eur", "EU", "EURO", "E1R", "ÉUR", ""] {
            assert!(CodeDevise::new(mauvais).is_none(), "{mauvais:?}");
        }
    }
}
