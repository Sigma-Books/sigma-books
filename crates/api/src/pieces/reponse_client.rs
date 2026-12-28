//! Pièce interne : réponse d'un client à une demande du cabinet (L4, PR 13b-2 ; spec §9.6 et §19 ;
//! ADR 0042 point 3 ; plan A'8), sous forme canonique **figée**, version 1 :
//! `docs/integrite/reponse-client-v1.md`.
//!
//! La réponse est un **instantané** : ce que le client a vu de la demande (nature, message du
//! cabinet, mouvements « à justifier ») et ce qu'il a répondu, à l'instant de la réception (horloge
//! du serveur). Le serveur la sérialise ([`ReponseClient::serialiser`]), en calcule la SHA-256 et
//! l'archive **telle quelle** en ajout seul (table `reponse_client`, migration `0672`). La lecture
//! ([`ReponseClient::lire`]) est stricte : un texte n'est admis que s'il est **exactement** la
//! sérialisation de la réponse qu'il décrit. Une correction est une **nouvelle** réponse.
//!
//! Le texte du client est une **donnée non fiable** : jamais une instruction, jamais rendu en
//! HTML. Fonctions pures : ni horloge, ni aléa (instants et identifiants en paramètre).

use std::fmt::Write as _;

use integrite::Empreinte;
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use super::etat_rapprochement::{CHIFFRES_MAX, decimal};
use super::interne::{date, instant, lire_date, lire_instant};
use super::texte_sur;

/// Marqueur de version, première ligne du texte (il entre dans le contenu haché).
pub const MARQUEUR: &str = "sigma-books reponse-client v1";
/// Taille maximale du message du cabinet, en octets UTF-8 (celle de `demande_client`).
pub const MESSAGE_MAX: usize = 2000;
/// Taille maximale de la justification d'un mouvement, en octets UTF-8.
pub const JUSTIFICATION_MAX: usize = 1000;
/// Taille maximale de la réponse à une question libre, en octets UTF-8.
pub const TEXTE_QUESTION_MAX: usize = 4000;
/// Nombre maximal de mouvements d'une demande.
pub const MOUVEMENTS_MAX: usize = 1000;
/// Nombre maximal de caractères du libellé d'un mouvement (celui de `demande_client_ligne`).
pub const LIBELLE_MAX: usize = 200;
/// Nombre maximal de pièces jointes par mouvement.
pub const PIECES_PAR_MOUVEMENT_MAX: usize = 10;

/// Réponse refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurReponseClient {
    /// Texte trop long, ou qui contient un caractère de contrôle, de format ou de séparation.
    #[error("texte trop long ou caractère interdit")]
    TexteInvalide,
    /// Texte vide ou blanc là où il est exigé.
    #[error("texte vide")]
    TexteVide,
    /// Instant ou date hors de l'an 0 à 9999, ou instant plus précis que la microseconde.
    #[error("instant ou date invalide")]
    InstantInvalide,
    /// Mouvements : nombre, rangs, date, montant, devise ou libellé refusés.
    #[error("mouvements invalides")]
    Mouvements,
    /// Justifications : une par mouvement, vide seulement si le mouvement a une pièce.
    #[error("justifications invalides")]
    Justifications,
    /// Pièces jointes : rang inconnu, ordre, doublon ou nombre.
    #[error("pièces jointes invalides")]
    Pieces,
    /// Texte qui n'est pas la sérialisation canonique d'une réponse.
    #[error("texte non canonique")]
    NonCanonique,
}

/// Mouvement « à justifier » tel que le client l'a lu (instantané de la demande).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mouvement {
    /// Rang dans la demande, à partir de 1, consécutifs.
    pub rang: u16,
    /// Date du mouvement.
    pub date: Date,
    /// Montant signé.
    pub montant: Decimal,
    /// Devise (trois lettres majuscules), absente si la demande ne la porte pas.
    pub devise: Option<String>,
    /// Libellé nettoyé (1 à [`LIBELLE_MAX`] caractères).
    pub libelle: String,
}

/// Pièce jointe à la justification d'un mouvement : une pièce de dépôt du client (portail, 13a),
/// citée par son identifiant et son empreinte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceCitee {
    /// Rang du mouvement justifié.
    pub rang: u16,
    /// Pièce déposée par le client.
    pub piece: Uuid,
    /// SHA-256 du fichier.
    pub empreinte: Empreinte,
}

/// Ce que le client répond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contenu {
    /// Demande de mouvements : un instantané des mouvements, une justification par mouvement (dans
    /// l'ordre des rangs), des pièces facultatives.
    Mouvements {
        /// Mouvements lus par le client.
        mouvements: Vec<Mouvement>,
        /// Une justification par mouvement ; vide seulement si une pièce est citée pour lui.
        justifications: Vec<String>,
        /// Pièces citées, par (rang, pièce) strictement croissants.
        pieces: Vec<PieceCitee>,
    },
    /// Question libre : une réponse en texte.
    Question {
        /// Réponse, non blanche.
        texte: String,
    },
}

/// Réponse d'un client à une demande du cabinet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReponseClient {
    cabinet: Uuid,
    dossier: Uuid,
    demande: Uuid,
    reponse: Uuid,
    client: Uuid,
    instant: OffsetDateTime,
    demande_le: OffsetDateTime,
    message: Option<String>,
    contenu: Contenu,
}

fn texte_admis(texte: &str, max: usize) -> bool {
    texte.len() <= max && texte_sur(texte)
}

fn instant_admis(i: OffsetDateTime) -> Option<OffsetDateTime> {
    let i = i.to_offset(UtcOffset::UTC);
    ((0..=9999).contains(&i.year()) && i.nanosecond().is_multiple_of(1000)).then_some(i)
}

/// Montant d'au plus [`CHIFFRES_MAX`] chiffres significatifs.
fn montant_admis(d: Decimal) -> bool {
    d.normalize().mantissa().unsigned_abs().to_string().len() <= CHIFFRES_MAX
}

fn devise_admise(devise: &str) -> bool {
    devise.len() == 3 && devise.bytes().all(|o| o.is_ascii_uppercase())
}

impl ReponseClient {
    /// Réponse du client `client` à la demande `demande` du dossier `dossier` du cabinet
    /// `cabinet`, reçue à `instant` (UTC, à la microseconde), sur une demande créée à `demande_le`
    /// et portant le `message` du cabinet.
    ///
    /// # Errors
    /// [`ErreurReponseClient`] si un champ est refusé.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cabinet: Uuid,
        dossier: Uuid,
        demande: Uuid,
        reponse: Uuid,
        client: Uuid,
        instant: OffsetDateTime,
        demande_le: OffsetDateTime,
        message: Option<String>,
        contenu: Contenu,
    ) -> Result<Self, ErreurReponseClient> {
        let instant = instant_admis(instant).ok_or(ErreurReponseClient::InstantInvalide)?;
        let demande_le = instant_admis(demande_le).ok_or(ErreurReponseClient::InstantInvalide)?;
        if let Some(m) = &message
            && (m.trim().is_empty() || !texte_admis(m, MESSAGE_MAX))
        {
            return Err(ErreurReponseClient::TexteInvalide);
        }
        match &contenu {
            Contenu::Question { texte } => {
                if texte.trim().is_empty() {
                    return Err(ErreurReponseClient::TexteVide);
                }
                if !texte_admis(texte, TEXTE_QUESTION_MAX) {
                    return Err(ErreurReponseClient::TexteInvalide);
                }
            }
            Contenu::Mouvements {
                mouvements,
                justifications,
                pieces,
            } => controler_mouvements(mouvements, justifications, pieces)?,
        }
        Ok(Self {
            cabinet,
            dossier,
            demande,
            reponse,
            client,
            instant,
            demande_le,
            message,
            contenu,
        })
    }

    /// Cabinet.
    #[must_use]
    pub fn cabinet(&self) -> Uuid {
        self.cabinet
    }

    /// Dossier.
    #[must_use]
    pub fn dossier(&self) -> Uuid {
        self.dossier
    }

    /// Demande à laquelle le client répond.
    #[must_use]
    pub fn demande(&self) -> Uuid {
        self.demande
    }

    /// Identifiant de la réponse.
    #[must_use]
    pub fn reponse(&self) -> Uuid {
        self.reponse
    }

    /// Client qui répond.
    #[must_use]
    pub fn client(&self) -> Uuid {
        self.client
    }

    /// Instant de réception (UTC).
    #[must_use]
    pub fn instant(&self) -> OffsetDateTime {
        self.instant
    }

    /// Instant de création de la demande (UTC).
    #[must_use]
    pub fn demande_le(&self) -> OffsetDateTime {
        self.demande_le
    }

    /// Message du cabinet, tel que le client l'a lu.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Ce que le client répond.
    #[must_use]
    pub fn contenu(&self) -> &Contenu {
        &self.contenu
    }

    /// Nature de la demande : `mouvements` ou `question`.
    #[must_use]
    pub fn nature(&self) -> &'static str {
        match self.contenu {
            Contenu::Mouvements { .. } => "mouvements",
            Contenu::Question { .. } => "question",
        }
    }

    /// Forme canonique (`docs/integrite/reponse-client-v1.md` §2) : le contenu archivé et haché.
    #[must_use]
    pub fn serialiser(&self) -> String {
        let mut s = String::new();
        // `write!` sur une `String` n'échoue jamais.
        let _ = writeln!(s, "{MARQUEUR}");
        let _ = writeln!(s, "cabinet={}", self.cabinet.hyphenated());
        let _ = writeln!(s, "dossier={}", self.dossier.hyphenated());
        let _ = writeln!(s, "demande={}", self.demande.hyphenated());
        let _ = writeln!(s, "reponse={}", self.reponse.hyphenated());
        let _ = writeln!(s, "client={}", self.client.hyphenated());
        let _ = writeln!(s, "instant={}", instant(self.instant));
        let _ = writeln!(s, "nature={}", self.nature());
        let _ = writeln!(s, "demande_le={}", instant(self.demande_le));
        if let Some(m) = &self.message {
            let _ = writeln!(s, "message={m}");
        }
        match &self.contenu {
            Contenu::Mouvements {
                mouvements,
                justifications,
                pieces,
            } => {
                for m in mouvements {
                    let _ = writeln!(
                        s,
                        "mouvement={};{};{};{};{}",
                        m.rang,
                        date(m.date),
                        decimal(m.montant),
                        m.devise.as_deref().unwrap_or(""),
                        m.libelle
                    );
                }
                for (m, j) in mouvements.iter().zip(justifications) {
                    let _ = writeln!(s, "justification={};{j}", m.rang);
                }
                for p in pieces {
                    let _ = writeln!(
                        s,
                        "piece={};{};{}",
                        p.rang,
                        p.piece.hyphenated(),
                        p.empreinte
                    );
                }
            }
            Contenu::Question { texte } => {
                let _ = writeln!(s, "texte={texte}");
            }
        }
        s.push_str("fin\n");
        s
    }

    /// SHA-256 de la forme canonique : l'empreinte de la pièce interne.
    #[must_use]
    pub fn empreinte(&self) -> Empreinte {
        Empreinte::calculer(self.serialiser().as_bytes())
    }

    /// Lecture stricte : le texte doit être exactement la sérialisation de la réponse lue.
    ///
    /// # Errors
    /// [`ErreurReponseClient::NonCanonique`] ou l'erreur du champ refusé.
    pub fn lire(texte: &str) -> Result<Self, ErreurReponseClient> {
        let corps = texte
            .strip_suffix("fin\n")
            .ok_or(ErreurReponseClient::NonCanonique)?;
        let mut lignes = corps.split_terminator('\n').peekable();
        if lignes.next() != Some(MARQUEUR) {
            return Err(ErreurReponseClient::NonCanonique);
        }
        let mut valeur = |cle: &str| -> Result<&str, ErreurReponseClient> {
            lignes
                .next()
                .and_then(|l| l.strip_prefix(cle))
                .ok_or(ErreurReponseClient::NonCanonique)
        };
        let cabinet = uuid_canonique(valeur("cabinet=")?)?;
        let dossier = uuid_canonique(valeur("dossier=")?)?;
        let demande = uuid_canonique(valeur("demande=")?)?;
        let reponse = uuid_canonique(valeur("reponse=")?)?;
        let client = uuid_canonique(valeur("client=")?)?;
        let recu_le = instant_lu(valeur("instant=")?)?;
        let nature = valeur("nature=")?;
        let demande_le = instant_lu(valeur("demande_le=")?)?;
        let message = optionnelle(&mut lignes, "message=").map(str::to_owned);
        let contenu = match nature {
            "mouvements" => {
                let mut mouvements = Vec::new();
                while let Some(v) = optionnelle(&mut lignes, "mouvement=") {
                    mouvements.push(lire_mouvement(v)?);
                }
                let mut justifications = Vec::new();
                while let Some(v) = optionnelle(&mut lignes, "justification=") {
                    let (rang, texte) =
                        v.split_once(';').ok_or(ErreurReponseClient::NonCanonique)?;
                    // Le rang est celui du mouvement de même position (vérifié à la reconstruction).
                    if mouvements.get(justifications.len()).map(|m| m.rang)
                        != Some(lire_rang(rang)?)
                    {
                        return Err(ErreurReponseClient::NonCanonique);
                    }
                    justifications.push(texte.to_owned());
                }
                let mut pieces = Vec::new();
                while let Some(v) = optionnelle(&mut lignes, "piece=") {
                    pieces.push(lire_piece(v)?);
                }
                Contenu::Mouvements {
                    mouvements,
                    justifications,
                    pieces,
                }
            }
            "question" => Contenu::Question {
                texte: optionnelle(&mut lignes, "texte=")
                    .ok_or(ErreurReponseClient::NonCanonique)?
                    .to_owned(),
            },
            _ => return Err(ErreurReponseClient::NonCanonique),
        };
        if lignes.next().is_some() {
            return Err(ErreurReponseClient::NonCanonique);
        }
        let lue = Self::new(
            cabinet, dossier, demande, reponse, client, recu_le, demande_le, message, contenu,
        )?;
        if lue.serialiser() == texte {
            Ok(lue)
        } else {
            Err(ErreurReponseClient::NonCanonique)
        }
    }
}

/// Mouvements, justifications et pièces d'une réponse de nature `mouvements`.
fn controler_mouvements(
    mouvements: &[Mouvement],
    justifications: &[String],
    pieces: &[PieceCitee],
) -> Result<(), ErreurReponseClient> {
    if mouvements.is_empty() || mouvements.len() > MOUVEMENTS_MAX {
        return Err(ErreurReponseClient::Mouvements);
    }
    for (i, m) in mouvements.iter().enumerate() {
        let libelle_admis = (1..=LIBELLE_MAX).contains(&m.libelle.chars().count())
            && texte_sur(&m.libelle)
            && m.libelle.len() <= 4 * LIBELLE_MAX;
        let dans_les_bornes = usize::from(m.rang) == i + 1
            && (0..=9999).contains(&m.date.year())
            && montant_admis(m.montant)
            && m.devise.as_deref().is_none_or(devise_admise);
        if !(libelle_admis && dans_les_bornes) {
            return Err(ErreurReponseClient::Mouvements);
        }
    }
    if justifications.len() != mouvements.len() {
        return Err(ErreurReponseClient::Justifications);
    }
    if !justifications
        .iter()
        .all(|j| texte_admis(j, JUSTIFICATION_MAX))
    {
        return Err(ErreurReponseClient::TexteInvalide);
    }
    // Pièces : rangs connus, (rang, pièce) strictement croissants, au plus dix par mouvement.
    let ordonnees = pieces
        .windows(2)
        .all(|w| (w[0].rang, w[0].piece) < (w[1].rang, w[1].piece));
    if !ordonnees
        || pieces
            .iter()
            .any(|p| usize::from(p.rang) > mouvements.len() || p.rang == 0)
    {
        return Err(ErreurReponseClient::Pieces);
    }
    for (m, j) in mouvements.iter().zip(justifications) {
        let jointes = pieces.iter().filter(|p| p.rang == m.rang).count();
        if jointes > PIECES_PAR_MOUVEMENT_MAX {
            return Err(ErreurReponseClient::Pieces);
        }
        if j.trim().is_empty() && jointes == 0 {
            return Err(ErreurReponseClient::Justifications);
        }
    }
    Ok(())
}

/// Ligne facultative de clé `cle`, consommée si elle est la suivante.
fn optionnelle<'a, I: Iterator<Item = &'a str>>(
    lignes: &mut std::iter::Peekable<I>,
    cle: &str,
) -> Option<&'a str> {
    let valeur = lignes.peek()?.strip_prefix(cle)?;
    lignes.next();
    Some(valeur)
}

fn uuid_canonique(texte: &str) -> Result<Uuid, ErreurReponseClient> {
    let uuid = Uuid::try_parse(texte).map_err(|_| ErreurReponseClient::NonCanonique)?;
    if uuid.hyphenated().to_string() == texte {
        Ok(uuid)
    } else {
        Err(ErreurReponseClient::NonCanonique)
    }
}

fn instant_lu(texte: &str) -> Result<OffsetDateTime, ErreurReponseClient> {
    lire_instant(texte).map_err(|_| ErreurReponseClient::NonCanonique)
}

/// Rang : entier décimal de 1 à 65 535, sans signe ni zéro de tête.
fn lire_rang(texte: &str) -> Result<u16, ErreurReponseClient> {
    let rang: u16 = if !texte.is_empty() && texte.bytes().all(|o| o.is_ascii_digit()) {
        texte
            .parse()
            .map_err(|_| ErreurReponseClient::NonCanonique)?
    } else {
        return Err(ErreurReponseClient::NonCanonique);
    };
    if rang >= 1 && rang.to_string() == texte {
        Ok(rang)
    } else {
        Err(ErreurReponseClient::NonCanonique)
    }
}

fn lire_mouvement(v: &str) -> Result<Mouvement, ErreurReponseClient> {
    // Le libellé est le dernier champ : il peut contenir `;`.
    let mut champs = v.splitn(5, ';');
    let (Some(rang), Some(jour), Some(montant), Some(devise), Some(libelle)) = (
        champs.next(),
        champs.next(),
        champs.next(),
        champs.next(),
        champs.next(),
    ) else {
        return Err(ErreurReponseClient::NonCanonique);
    };
    let montant: Decimal = montant
        .parse()
        .map_err(|_| ErreurReponseClient::NonCanonique)?;
    Ok(Mouvement {
        rang: lire_rang(rang)?,
        date: lire_date(jour).map_err(|_| ErreurReponseClient::NonCanonique)?,
        montant,
        devise: (!devise.is_empty()).then(|| devise.to_owned()),
        libelle: libelle.to_owned(),
    })
}

fn lire_piece(v: &str) -> Result<PieceCitee, ErreurReponseClient> {
    let mut champs = v.splitn(3, ';');
    let (Some(rang), Some(piece), Some(empreinte)) = (champs.next(), champs.next(), champs.next())
    else {
        return Err(ErreurReponseClient::NonCanonique);
    };
    let empreinte_lue =
        Empreinte::parse(empreinte).map_err(|_| ErreurReponseClient::NonCanonique)?;
    if empreinte_lue.to_string() != empreinte {
        return Err(ErreurReponseClient::NonCanonique);
    }
    Ok(PieceCitee {
        rang: lire_rang(rang)?,
        piece: uuid_canonique(piece)?,
        empreinte: empreinte_lue,
    })
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;

    fn id(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    fn mouvement(rang: u16, libelle: &str) -> Mouvement {
        Mouvement {
            rang,
            date: date!(2026 - 12 - 05),
            montant: Decimal::new(-1_234_550, 2),
            devise: Some("XTS".to_owned()),
            libelle: libelle.to_owned(),
        }
    }

    fn reponse() -> ReponseClient {
        ReponseClient::new(
            id(1),
            id(2),
            id(3),
            id(4),
            id(5),
            datetime!(2026-12-28 10:00:00.000007 UTC),
            datetime!(2026-12-20 08:30:00.000001 UTC),
            Some("Merci de justifier".to_owned()),
            Contenu::Mouvements {
                mouvements: vec![mouvement(1, "VIR; client A"), mouvement(2, "PRLV B")],
                justifications: vec!["Facture 12; payée".to_owned(), String::new()],
                pieces: vec![PieceCitee {
                    rang: 2,
                    piece: id(9),
                    empreinte: Empreinte::calculer(b"synthetique"),
                }],
            },
        )
        .unwrap()
    }

    fn question() -> ReponseClient {
        ReponseClient::new(
            id(1),
            id(2),
            id(3),
            id(4),
            id(5),
            datetime!(2026-12-28 10:00:00.000007 UTC),
            datetime!(2026-12-20 08:30:00.000001 UTC),
            None,
            Contenu::Question {
                texte: "Oui, c'est un remboursement".to_owned(),
            },
        )
        .unwrap()
    }

    #[test]
    fn aller_retour_et_lecture_stricte() {
        for r in [reponse(), question()] {
            let texte = r.serialiser();
            assert_eq!(ReponseClient::lire(&texte), Ok(r.clone()));
            assert_eq!(r.empreinte(), Empreinte::calculer(texte.as_bytes()));
        }
        let texte = reponse().serialiser();
        for altere in [
            texte.replace("fin\n", "fin"),
            texte.replace("nature=mouvements", "nature=question"),
            texte.replace("633dae9f", "633DAE9F"),
            texte.replace(".000007Z", ".000007+00:00"),
            texte.replace('\n', "\r\n"),
            texte.replace("justification=1;", "justification=2;"),
            texte.replace("mouvement=2;", "mouvement=3;"),
            texte.replace("XTS", "xts"),
            texte.replace("-12345.5;", "-12345.50;"),
            texte.replace("message=", "message=\t"),
            texte.replace("piece=2;", "piece=02;"),
            texte.replace("justification=2;\n", "justification=2;\nligne=x\n"),
            format!("\u{feff}{texte}"),
            texte.replace("fin\n", "texte=x\nfin\n"),
        ] {
            assert!(ReponseClient::lire(&altere).is_err(), "{altere}");
        }
        let texte = question().serialiser();
        for altere in [
            texte.replace("texte=", "texte=\u{202E}"),
            texte.replace("texte=Oui, c'est un remboursement\n", ""),
            texte.replace("fin\n", "justification=1;x\nfin\n"),
        ] {
            assert!(ReponseClient::lire(&altere).is_err(), "{altere}");
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // Une table de cas : une ligne par champ refusé.
    fn champs_refuses() {
        let r = reponse();
        let refaire = |contenu: Contenu, message: Option<String>| {
            ReponseClient::new(
                r.cabinet,
                r.dossier,
                r.demande,
                r.reponse,
                r.client,
                r.instant,
                r.demande_le,
                message,
                contenu,
            )
        };
        let Contenu::Mouvements {
            mouvements,
            justifications,
            pieces,
        } = r.contenu.clone()
        else {
            unreachable!()
        };
        let avec = |j: Vec<String>, p: Vec<PieceCitee>| Contenu::Mouvements {
            mouvements: mouvements.clone(),
            justifications: j,
            pieces: p,
        };
        // Justification vide sans pièce, trop longue, avec contrôle ou bidirectionnel.
        let mut j = justifications.clone();
        j[1] = " ".to_owned();
        assert_eq!(
            refaire(avec(j, vec![]), None),
            Err(ErreurReponseClient::Justifications)
        );
        for mauvaise in ["a\nb", "a\tb", "a\u{202E}b", &"é".repeat(501)] {
            let mut j = justifications.clone();
            j[0] = mauvaise.to_owned();
            assert_eq!(
                refaire(avec(j, pieces.clone()), None),
                Err(ErreurReponseClient::TexteInvalide),
                "{mauvaise:?}"
            );
        }
        let mut j = justifications.clone();
        j[0] = "é".repeat(500);
        assert!(refaire(avec(j, pieces.clone()), None).is_ok());
        // Une justification de moins ; message blanc.
        assert_eq!(
            refaire(avec(vec!["a".to_owned()], vec![]), None),
            Err(ErreurReponseClient::Justifications)
        );
        assert_eq!(
            refaire(
                avec(justifications.clone(), pieces.clone()),
                Some("  ".to_owned())
            ),
            Err(ErreurReponseClient::TexteInvalide)
        );
        // Pièces : rang inconnu, désordre, doublon, trop nombreuses pour un mouvement.
        let piece = |rang, n| PieceCitee {
            rang,
            piece: id(n),
            empreinte: Empreinte::calculer(&[n]),
        };
        for mauvaises in [
            vec![piece(3, 1)],
            vec![piece(0, 1)],
            vec![piece(2, 2), piece(2, 1)],
            vec![piece(2, 1), piece(2, 1)],
            (1..=11).map(|n| piece(2, n)).collect(),
        ] {
            assert_eq!(
                refaire(avec(justifications.clone(), mauvaises), None),
                Err(ErreurReponseClient::Pieces)
            );
        }
        // Mouvements : aucun, rang décalé, devise minuscule, libellé vide ou trop long, contrôle.
        let mut m = mouvements.clone();
        m[1].rang = 3;
        let contenu = |m| Contenu::Mouvements {
            mouvements: m,
            justifications: justifications.clone(),
            pieces: pieces.clone(),
        };
        assert_eq!(
            refaire(contenu(m), None),
            Err(ErreurReponseClient::Mouvements)
        );
        assert_eq!(
            refaire(contenu(vec![]), None),
            Err(ErreurReponseClient::Mouvements)
        );
        for (libelle, devise) in [
            ("", Some("XTS")),
            (&*"a".repeat(201), Some("XTS")),
            ("a\u{0}b", Some("XTS")),
            ("a", Some("xts")),
            ("a", Some("XTSS")),
        ] {
            let mut m = mouvements.clone();
            m[0].libelle = libelle.to_owned();
            m[0].devise = devise.map(str::to_owned);
            assert_eq!(
                refaire(contenu(m), None),
                Err(ErreurReponseClient::Mouvements)
            );
        }
        // Question : texte blanc, trop long ; instant plus précis que la microseconde.
        assert_eq!(
            refaire(
                Contenu::Question {
                    texte: " ".to_owned()
                },
                None
            ),
            Err(ErreurReponseClient::TexteVide)
        );
        assert_eq!(
            refaire(
                Contenu::Question {
                    texte: "x".repeat(4001)
                },
                None
            ),
            Err(ErreurReponseClient::TexteInvalide)
        );
        assert!(
            ReponseClient::new(
                r.cabinet,
                r.dossier,
                r.demande,
                r.reponse,
                r.client,
                datetime!(2026-12-28 10:00:00.0000001 UTC),
                r.demande_le,
                None,
                Contenu::Question {
                    texte: "a".to_owned()
                },
            )
            .is_err()
        );
    }

    mod proprietes {
        use proptest::prelude::*;

        use super::*;

        proptest! {
            /// Toute réponse admise se relit à l'identique ; le texte du client, quel qu'il soit,
            /// est soit refusé, soit archivé sans changer de sens (aucune ligne ne s'y ajoute).
            #[test]
            fn aller_retour_de_tout_texte_admis(
                justification in "\\PC{0,40}",
                libelle in "\\PC{1,40}",
                reponse in "\\PC{1,40}",
            ) {
                let r = ReponseClient::new(
                    id(1), id(2), id(3), id(4), id(5),
                    datetime!(2026-12-28 10:00:00.000007 UTC),
                    datetime!(2026-12-20 08:30:00.000001 UTC),
                    None,
                    Contenu::Mouvements {
                        mouvements: vec![mouvement(1, &libelle)],
                        justifications: vec![justification],
                        pieces: vec![],
                    },
                );
                if let Ok(r) = r {
                    let texte = r.serialiser();
                    prop_assert_eq!(texte.lines().count(), 12);
                    prop_assert_eq!(ReponseClient::lire(&texte), Ok(r));
                }
                let q = ReponseClient::new(
                    id(1), id(2), id(3), id(4), id(5),
                    datetime!(2026-12-28 10:00:00.000007 UTC),
                    datetime!(2026-12-20 08:30:00.000001 UTC),
                    None,
                    Contenu::Question { texte: reponse },
                );
                if let Ok(q) = q {
                    prop_assert_eq!(ReponseClient::lire(&q.serialiser()), Ok(q));
                }
            }
        }
    }
}
