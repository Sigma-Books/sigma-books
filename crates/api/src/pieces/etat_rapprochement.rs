//! Pièce interne : état de rapprochement figé (spec §9.5 ; ADR 0034 point 9 et précisions de la
//! PR 13b), sous forme canonique **figée**, version 1 : `docs/integrite/etat-rapprochement-v1.md`.
//!
//! L'état est un **instantané** de ce qui a été calculé à `calcule_le`, sur les opérations,
//! imports et écritures de rang au plus ses bornes (`rang_registre`, `rang_imports`,
//! `rang_chaine`) : il n'est pas promis au rejeu. Le serveur le sérialise ([`EtatFige::serialiser`]), en calcule la SHA-256 et le stocke
//! comme toute pièce interne (stockage WORM, ADR 0015). La lecture ([`EtatFige::lire`]) est
//! stricte : un texte n'est admis que s'il est **exactement** la sérialisation de l'état qu'il
//! décrit, et que ses montants sont **cohérents** (totaux des suspens, formule de l'écart et
//! identité du rapprochement : `écart = ouverture comptable − ouverture du relevé`). Fonctions
//! pures : ni horloge, ni aléa (instant du calcul et identifiants en paramètre). Les formats `v1` à `v5` du
//! journal et `piece-interne-v1` ne changent pas.

use std::fmt::Write as _;

use integrite::Empreinte;
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use super::interne::{date, instant, lire_date, lire_instant};

/// Marqueur de version, première ligne du texte (il entre dans le contenu haché).
pub const MARQUEUR: &str = "sigma-books etat-rapprochement v1";
/// Qualité des relevés pris en compte (ADR 0034 point 4, décision D3) : toujours écrite.
pub const QUALITE_RELEVE: &str = "importe-non-certifie";
/// Suspens au plus de chaque côté (borne du format ; le réglage d'instance peut être plus bas).
pub const SUSPENS_MAX: usize = 500_000;
/// Relevés (empreintes de fichier) au plus.
pub const RELEVES_MAX: usize = 100_000;
/// Avertissements au plus.
pub const AVERTISSEMENTS_MAX: usize = 64;

/// État refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurEtatFige {
    /// Champ hors de son alphabet ou de ses bornes (compte, devise, date, instant, symbole).
    #[error("champ invalide")]
    ChampInvalide,
    /// Suspens, relevés ou avertissements : hors bornes, en désordre ou en double.
    #[error("liste invalide")]
    ListeInvalide,
    /// Montants incohérents (totaux, écart, identité du rapprochement, partie non pointée).
    #[error("montants incohérents")]
    Incoherent,
    /// Texte qui n'est pas la sérialisation canonique d'un état.
    #[error("texte non canonique")]
    NonCanonique,
}

/// Origine du solde d'ouverture du relevé (`releve_import.source_soldes` du premier relevé).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceOuverture {
    /// Solde de début déclaré par l'utilisateur à l'import.
    Declare,
    /// Solde de début lu dans la colonne de solde du fichier.
    Lu,
    /// Inconnu (aucun relevé, ou premier relevé sans solde) : l'ouverture du relevé vaut 0.
    Inconnu,
}

impl SourceOuverture {
    /// Valeur canonique.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Declare => "declare",
            Self::Lu => "lu",
            Self::Inconnu => "inconnu",
        }
    }

    fn depuis_nom(nom: &str) -> Option<Self> {
        [Self::Declare, Self::Lu, Self::Inconnu]
            .into_iter()
            .find(|s| s.nom() == nom)
    }
}

/// Ligne de relevé en suspens : ligne, date, montant et partie non pointée (signés).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuspensReleveFige {
    /// Ligne de relevé.
    pub ligne: Uuid,
    /// Date d'opération.
    pub date: Date,
    /// Montant signé (positif = entrée d'argent).
    pub montant: Decimal,
    /// Partie non pointée à la date de l'état.
    pub non_pointe: Decimal,
}

/// Ligne d'écriture en suspens : écriture, position, date, montant et partie non pointée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuspensComptableFige {
    /// Écriture validée.
    pub ecriture: Uuid,
    /// Position de la ligne (à partir de 1).
    pub position: u16,
    /// Date comptable.
    pub date: Date,
    /// Montant signé (débit positif).
    pub montant: Decimal,
    /// Partie non pointée à la date de l'état.
    pub non_pointe: Decimal,
}

/// Contenu d'un état figé, avant contrôle ([`EtatFige::new`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContenuEtat {
    /// Cabinet.
    pub cabinet: Uuid,
    /// Dossier.
    pub dossier: Uuid,
    /// Compte de trésorerie.
    pub compte_tresorerie: Uuid,
    /// Numéro du compte général du compte de trésorerie.
    pub compte: String,
    /// Devise du compte (code ISO 4217).
    pub devise: String,
    /// Date de l'état.
    pub date: Date,
    /// Date de départ du rapprochement (première date du premier relevé), si un relevé existe.
    pub depart: Option<Date>,
    /// Dernier rang d'opération du registre de pointage pris en compte (0 : aucune opération).
    pub rang_registre: u64,
    /// Dernier rang d'import de relevé du compte pris en compte (0 : aucun).
    pub rang_imports: u64,
    /// Dernier rang de la chaîne des écritures validées du dossier pris en compte (0 : aucune).
    pub rang_chaine: u64,
    /// Auteur du figement.
    pub auteur: Uuid,
    /// Instant UTC du calcul (et du figement), à la microseconde.
    pub calcule_le: OffsetDateTime,
    /// Solde d'ouverture du relevé.
    pub ouverture_releve: Decimal,
    /// Origine du solde d'ouverture du relevé.
    pub source_ouverture: SourceOuverture,
    /// Solde d'ouverture comptable (lignes non confiées au registre).
    pub ouverture_comptable: Decimal,
    /// Solde du relevé à la date.
    pub solde_releve: Decimal,
    /// Solde comptable à la date.
    pub solde_comptable: Decimal,
    /// Somme des parties non pointées des lignes de relevé.
    pub non_pointe_releve: Decimal,
    /// Somme des parties non pointées des lignes d'écriture.
    pub non_pointe_comptable: Decimal,
    /// Écart.
    pub ecart: Decimal,
    /// Empreintes des fichiers de relevé pris en compte.
    pub releves: Vec<Empreinte>,
    /// Lignes de relevé en suspens, par date puis identifiant.
    pub suspens_releve: Vec<SuspensReleveFige>,
    /// Lignes d'écriture en suspens, par date puis (écriture, position).
    pub suspens_comptable: Vec<SuspensComptableFige>,
    /// Codes d'avertissement, croissants.
    pub avertissements: Vec<String>,
}

/// État de rapprochement figé, contrôlé : sa sérialisation est canonique et ses montants sont
/// cohérents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatFige(ContenuEtat);

/// Symbole : 1 à 64 caractères parmi `A-Z a-z 0-9 . _ -`.
fn symbole(t: &str) -> bool {
    (1..=64).contains(&t.len())
        && t.bytes()
            .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'.' | b'_' | b'-'))
}

/// Chiffres au plus d'un montant (mantisse normalisée : partie entière et décimales ensemble,
/// sans les zéros de tête) ; le décimal de `rust_decimal` en porterait 29.
pub const CHIFFRES_MAX: usize = 28;

/// Décimal canonique : `-?(0|[1-9][0-9]*)(\.[0-9]*[1-9])?`, sans `-0`.
#[must_use]
pub fn decimal(d: Decimal) -> String {
    d.normalize().to_string()
}

/// Montant d'au plus [`CHIFFRES_MAX`] chiffres.
fn chiffres_admis(d: Decimal) -> bool {
    d.normalize().mantissa().unsigned_abs().to_string().len() <= CHIFFRES_MAX
}

fn lire_decimal(t: &str) -> Result<Decimal, ErreurEtatFige> {
    let d: Decimal = t.parse().map_err(|_| ErreurEtatFige::NonCanonique)?;
    if decimal(d) == t && chiffres_admis(d) {
        Ok(d)
    } else {
        Err(ErreurEtatFige::NonCanonique)
    }
}

/// Entier décimal sans signe ni zéro de tête (`0` admis).
fn lire_entier(t: &str) -> Result<u64, ErreurEtatFige> {
    let n: u64 = if !t.is_empty() && t.bytes().all(|o| o.is_ascii_digit()) {
        t.parse().map_err(|_| ErreurEtatFige::NonCanonique)?
    } else {
        return Err(ErreurEtatFige::NonCanonique);
    };
    if n.to_string() == t {
        Ok(n)
    } else {
        Err(ErreurEtatFige::NonCanonique)
    }
}

fn uuid_canonique(t: &str) -> Result<Uuid, ErreurEtatFige> {
    let u = Uuid::try_parse(t).map_err(|_| ErreurEtatFige::NonCanonique)?;
    if u.hyphenated().to_string() == t {
        Ok(u)
    } else {
        Err(ErreurEtatFige::NonCanonique)
    }
}

fn somme<'a>(mut montants: impl Iterator<Item = &'a Decimal>) -> Result<Decimal, ErreurEtatFige> {
    montants.try_fold(Decimal::ZERO, |s, m| {
        s.checked_add(*m).ok_or(ErreurEtatFige::Incoherent)
    })
}

/// Partie non pointée admise : non nulle, du signe du montant, au plus le montant.
fn non_pointe_admis(montant: Decimal, non_pointe: Decimal) -> bool {
    !non_pointe.is_zero()
        && montant.is_sign_negative() == non_pointe.is_sign_negative()
        && non_pointe.abs() <= montant.abs()
}

fn dans_les_bornes(d: Date) -> bool {
    (0..=9999).contains(&d.year())
}

impl EtatFige {
    /// Contrôle un contenu : alphabets, bornes, ordre strict des listes, cohérence des montants.
    ///
    /// # Errors
    /// [`ErreurEtatFige`] si un contrôle échoue.
    pub fn new(mut c: ContenuEtat) -> Result<Self, ErreurEtatFige> {
        c.calcule_le = c.calcule_le.to_offset(UtcOffset::UTC);
        if !(0..=9999).contains(&c.calcule_le.year())
            || !c.calcule_le.nanosecond().is_multiple_of(1000)
        {
            return Err(ErreurEtatFige::ChampInvalide);
        }
        let montants = [
            c.ouverture_releve,
            c.ouverture_comptable,
            c.solde_releve,
            c.solde_comptable,
            c.non_pointe_releve,
            c.non_pointe_comptable,
            c.ecart,
        ];
        if !montants.into_iter().all(chiffres_admis)
            || !c
                .suspens_releve
                .iter()
                .all(|l| chiffres_admis(l.montant) && chiffres_admis(l.non_pointe))
            || !c
                .suspens_comptable
                .iter()
                .all(|l| chiffres_admis(l.montant) && chiffres_admis(l.non_pointe))
        {
            return Err(ErreurEtatFige::ChampInvalide);
        }
        if !symbole(&c.compte)
            || c.devise.len() != 3
            || !c.devise.bytes().all(|o| o.is_ascii_uppercase())
            || !dans_les_bornes(c.date)
            || c.depart.is_some_and(|d| !dans_les_bornes(d))
            || i64::try_from(c.rang_registre).is_err()
            || i64::try_from(c.rang_imports).is_err()
            || i64::try_from(c.rang_chaine).is_err()
            || !c.avertissements.iter().all(|a| symbole(a))
        {
            return Err(ErreurEtatFige::ChampInvalide);
        }
        // Listes : bornées, strictement croissantes (donc sans doublon), datées au plus tard D.
        let croissant = |a: &[u8; 32], b: &[u8; 32]| a < b;
        if c.releves.len() > RELEVES_MAX
            || !c
                .releves
                .windows(2)
                .all(|w| croissant(w[0].octets(), w[1].octets()))
            || c.suspens_releve.len() > SUSPENS_MAX
            || !c
                .suspens_releve
                .windows(2)
                .all(|w| (w[0].date, w[0].ligne) < (w[1].date, w[1].ligne))
            || c.suspens_comptable.len() > SUSPENS_MAX
            || !c.suspens_comptable.windows(2).all(|w| {
                (w[0].date, w[0].ecriture, w[0].position)
                    < (w[1].date, w[1].ecriture, w[1].position)
            })
            || c.suspens_releve.iter().any(|s| s.date > c.date)
            || c.suspens_comptable
                .iter()
                .any(|s| s.date > c.date || s.position == 0 || i16::try_from(s.position).is_err())
            || c.avertissements.len() > AVERTISSEMENTS_MAX
            || !c.avertissements.windows(2).all(|w| w[0] < w[1])
        {
            return Err(ErreurEtatFige::ListeInvalide);
        }
        // Montants : partie non pointée admise, totaux, formule de l'écart, identité.
        let suspens_admis = c
            .suspens_releve
            .iter()
            .all(|s| non_pointe_admis(s.montant, s.non_pointe))
            && c.suspens_comptable
                .iter()
                .all(|s| non_pointe_admis(s.montant, s.non_pointe));
        let total_r = somme(c.suspens_releve.iter().map(|s| &s.non_pointe))?;
        let total_c = somme(c.suspens_comptable.iter().map(|s| &s.non_pointe))?;
        let ecart = c
            .solde_comptable
            .checked_sub(c.non_pointe_comptable)
            .zip(c.solde_releve.checked_sub(c.non_pointe_releve))
            .and_then(|(a, b)| a.checked_sub(b));
        let identite = c.ouverture_comptable.checked_sub(c.ouverture_releve);
        // Ouverture inconnue : 0 ; sans départ (aucun relevé) : ni ouverture connue, ni relevé.
        let ouverture_admise = (c.source_ouverture != SourceOuverture::Inconnu
            || c.ouverture_releve.is_zero())
            && (c.depart.is_some()
                || (c.source_ouverture == SourceOuverture::Inconnu && c.releves.is_empty()));
        if !suspens_admis
            || total_r != c.non_pointe_releve
            || total_c != c.non_pointe_comptable
            || ecart != Some(c.ecart)
            || identite != Some(c.ecart)
            || !ouverture_admise
        {
            return Err(ErreurEtatFige::Incoherent);
        }
        Ok(Self(c))
    }

    /// Contenu contrôlé.
    #[must_use]
    pub fn contenu(&self) -> &ContenuEtat {
        &self.0
    }

    /// Vrai si l'écart est nul (à lire avec les listes de suspens).
    #[must_use]
    pub fn ecart_nul(&self) -> bool {
        self.0.ecart.is_zero()
    }

    /// Forme canonique (`docs/integrite/etat-rapprochement-v1.md` §2) : le contenu stocké et
    /// haché.
    #[must_use]
    pub fn serialiser(&self) -> String {
        let c = &self.0;
        let mut s = String::new();
        // `write!` sur une `String` n'échoue jamais.
        let _ = writeln!(s, "{MARQUEUR}");
        let _ = writeln!(s, "cabinet={}", c.cabinet.hyphenated());
        let _ = writeln!(s, "dossier={}", c.dossier.hyphenated());
        let _ = writeln!(s, "compte_tresorerie={}", c.compte_tresorerie.hyphenated());
        let _ = writeln!(s, "compte={}", c.compte);
        let _ = writeln!(s, "devise={}", c.devise);
        let _ = writeln!(s, "date={}", date(c.date));
        if let Some(d) = c.depart {
            let _ = writeln!(s, "depart={}", date(d));
        }
        let _ = writeln!(s, "rang_registre={}", c.rang_registre);
        let _ = writeln!(s, "rang_imports={}", c.rang_imports);
        let _ = writeln!(s, "rang_chaine={}", c.rang_chaine);
        let _ = writeln!(s, "auteur={}", c.auteur.hyphenated());
        let _ = writeln!(s, "calcule_le={}", instant(c.calcule_le));
        let _ = writeln!(s, "ouverture_releve={}", decimal(c.ouverture_releve));
        let _ = writeln!(s, "ouverture_releve_source={}", c.source_ouverture.nom());
        let _ = writeln!(s, "ouverture_comptable={}", decimal(c.ouverture_comptable));
        let _ = writeln!(s, "solde_releve={}", decimal(c.solde_releve));
        let _ = writeln!(s, "solde_comptable={}", decimal(c.solde_comptable));
        let _ = writeln!(s, "non_pointe_releve={}", decimal(c.non_pointe_releve));
        let _ = writeln!(
            s,
            "non_pointe_comptable={}",
            decimal(c.non_pointe_comptable)
        );
        let _ = writeln!(s, "ecart={}", decimal(c.ecart));
        let _ = writeln!(s, "qualite_releve={QUALITE_RELEVE}");
        for r in &c.releves {
            let _ = writeln!(s, "releve={r}");
        }
        for l in &c.suspens_releve {
            let _ = writeln!(
                s,
                "suspens_releve={};{};{};{}",
                l.ligne.hyphenated(),
                date(l.date),
                decimal(l.montant),
                decimal(l.non_pointe)
            );
        }
        for l in &c.suspens_comptable {
            let _ = writeln!(
                s,
                "suspens_comptable={};{};{};{};{}",
                l.ecriture.hyphenated(),
                l.position,
                date(l.date),
                decimal(l.montant),
                decimal(l.non_pointe)
            );
        }
        for a in &c.avertissements {
            let _ = writeln!(s, "avertissement={a}");
        }
        s.push_str("fin\n");
        s
    }

    /// Lecture stricte : le texte doit être exactement la sérialisation de l'état lu.
    ///
    /// # Errors
    /// [`ErreurEtatFige::NonCanonique`] ou l'erreur du contrôle refusé.
    pub fn lire(texte: &str) -> Result<Self, ErreurEtatFige> {
        let nc = ErreurEtatFige::NonCanonique;
        let corps = texte.strip_suffix("fin\n").ok_or(nc)?;
        let mut lignes = corps.split_terminator('\n').peekable();
        let mut suivante = |cle: &str| -> Result<&str, ErreurEtatFige> {
            lignes.next().and_then(|l| l.strip_prefix(cle)).ok_or(nc)
        };
        if !suivante(MARQUEUR)?.is_empty() {
            return Err(nc);
        }
        let cabinet = uuid_canonique(suivante("cabinet=")?)?;
        let dossier = uuid_canonique(suivante("dossier=")?)?;
        let compte_tresorerie = uuid_canonique(suivante("compte_tresorerie=")?)?;
        let compte = suivante("compte=")?.to_owned();
        let devise = suivante("devise=")?.to_owned();
        let date_etat = lire_date(suivante("date=")?).map_err(|_| nc)?;
        let depart = match lignes.peek().and_then(|l| l.strip_prefix("depart=")) {
            Some(d) => {
                let d = lire_date(d).map_err(|_| nc)?;
                lignes.next();
                Some(d)
            }
            None => None,
        };
        let mut suivante = |cle: &str| -> Result<&str, ErreurEtatFige> {
            lignes.next().and_then(|l| l.strip_prefix(cle)).ok_or(nc)
        };
        let rang_registre = lire_entier(suivante("rang_registre=")?)?;
        let rang_imports = lire_entier(suivante("rang_imports=")?)?;
        let rang_chaine = lire_entier(suivante("rang_chaine=")?)?;
        let auteur = uuid_canonique(suivante("auteur=")?)?;
        let calcule_le = lire_instant(suivante("calcule_le=")?).map_err(|_| nc)?;
        let ouverture_releve = lire_decimal(suivante("ouverture_releve=")?)?;
        let source_ouverture =
            SourceOuverture::depuis_nom(suivante("ouverture_releve_source=")?).ok_or(nc)?;
        let ouverture_comptable = lire_decimal(suivante("ouverture_comptable=")?)?;
        let solde_releve = lire_decimal(suivante("solde_releve=")?)?;
        let solde_comptable = lire_decimal(suivante("solde_comptable=")?)?;
        let non_pointe_releve = lire_decimal(suivante("non_pointe_releve=")?)?;
        let non_pointe_comptable = lire_decimal(suivante("non_pointe_comptable=")?)?;
        let ecart = lire_decimal(suivante("ecart=")?)?;
        if suivante("qualite_releve=")? != QUALITE_RELEVE {
            return Err(nc);
        }
        let listes = lire_listes(lignes)?;
        let etat = Self::new(ContenuEtat {
            cabinet,
            dossier,
            compte_tresorerie,
            compte,
            devise,
            date: date_etat,
            depart,
            rang_registre,
            rang_imports,
            rang_chaine,
            auteur,
            calcule_le,
            ouverture_releve,
            source_ouverture,
            ouverture_comptable,
            solde_releve,
            solde_comptable,
            non_pointe_releve,
            non_pointe_comptable,
            ecart,
            releves: listes.releves,
            suspens_releve: listes.suspens_releve,
            suspens_comptable: listes.suspens_comptable,
            avertissements: listes.avertissements,
        })?;
        if etat.serialiser() == texte {
            Ok(etat)
        } else {
            Err(nc)
        }
    }
}

/// Listes de fin d'état : relevés, suspens, avertissements.
#[derive(Default)]
struct Listes {
    releves: Vec<Empreinte>,
    suspens_releve: Vec<SuspensReleveFige>,
    suspens_comptable: Vec<SuspensComptableFige>,
    avertissements: Vec<String>,
}

/// Lit les groupes de lignes répétées, dans l'ordre du §2 : une clé d'un groupe antérieur après
/// un groupe postérieur est refusée (l'ordre des clés fait partie de la forme canonique).
fn lire_listes<'a>(lignes: impl Iterator<Item = &'a str>) -> Result<Listes, ErreurEtatFige> {
    let nc = ErreurEtatFige::NonCanonique;
    let mut l = Listes::default();
    let mut groupe = 0;
    for ligne in lignes {
        let (cle, valeur) = ligne.split_once('=').ok_or(nc)?;
        let rang_cle = match cle {
            "releve" => 1,
            "suspens_releve" => 2,
            "suspens_comptable" => 3,
            "avertissement" => 4,
            _ => return Err(nc),
        };
        if rang_cle < groupe {
            return Err(nc);
        }
        groupe = rang_cle;
        let champs: Vec<&str> = valeur.split(';').collect();
        match (rang_cle, champs.as_slice()) {
            (1, [empreinte]) => l.releves.push(Empreinte::parse(empreinte).map_err(|_| nc)?),
            (2, [id, jour, montant, reste]) => l.suspens_releve.push(SuspensReleveFige {
                ligne: uuid_canonique(id)?,
                date: lire_date(jour).map_err(|_| nc)?,
                montant: lire_decimal(montant)?,
                non_pointe: lire_decimal(reste)?,
            }),
            (3, [id, position, jour, montant, reste]) => {
                if position.is_empty() || !position.bytes().all(|o| o.is_ascii_digit()) {
                    return Err(nc);
                }
                l.suspens_comptable.push(SuspensComptableFige {
                    ecriture: uuid_canonique(id)?,
                    position: position.parse().map_err(|_| nc)?,
                    date: lire_date(jour).map_err(|_| nc)?,
                    montant: lire_decimal(montant)?,
                    non_pointe: lire_decimal(reste)?,
                });
            }
            (4, [code]) => l.avertissements.push((*code).to_owned()),
            _ => return Err(nc),
        }
    }
    Ok(l)
}

#[cfg(test)]
mod tests;
