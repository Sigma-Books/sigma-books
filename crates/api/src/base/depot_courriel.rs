//! Adresse de dépôt par courriel d'un dossier (L4, PR 14b-1 ; migration `0680` ; ADR 0042 point 6
//! et ADR 0044, amendement du 2026-12-23 ; menaces F10.1 et F10.4).
//!
//! # Le jeton
//! La partie locale de l'adresse est un [`JetonDepot`] : **160 bits** d'aléa du système, en 32
//! caractères base32 minuscules (`a-z2-7`). Le courrier ne distingue pas les majuscules d'une
//! partie locale (les relais les abaissent) : l'alphabet est donc minuscule, et la forme canonique
//! est unique (160 bits = 32 × 5 bits, aucun bourrage). Seule son [`EmpreinteJeton`] (SHA-256 avec
//! séparation de domaine, comme les liens de `liens`) est stockée ; le jeton n'est rendu qu'une
//! fois, à l'administrateur qui l'émet. Un jeton qui n'a pas **exactement** cette forme n'est pas un
//! jeton ([`JetonDepot::depuis_partie_locale`]) : pas de `+étiquette`, pas de casse mêlée.
//!
//! # Émission et fermeture
//! Une seule adresse vivante par dossier (index partiel). [`remplacer`] ferme la vivante (motif
//! `regeneree`) puis en ouvre une neuve, sous le verrou de la ligne du dossier : deux émissions
//! concurrentes se suivent, la seconde ferme la première ; aucune ne rencontre l'index. [`revoquer`]
//! ferme sans remplacer. Rien ne se supprime ni ne se rouvre (déclencheur de `0680`).
//!
//! Tout se passe sous le rôle **applicatif**, dans une transaction au contexte du dossier. Le rôle
//! n'a pas le droit de lire l'empreinte (`GRANT SELECT` par colonnes), et le webhook (PR 14b-2)
//! ne la lira pas non plus : il la présente à une politique de ligne (ADR 0044, point 6). Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le
//! cabinet **et** le dossier du contexte, en plus de la RLS.

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroize;

use super::{ErreurBase, TransactionTenant};

/// Octets d'aléa d'un jeton (160 bits).
const OCTETS: usize = 20;
/// Longueur du jeton en caractères (`OCTETS` × 8 / 5).
pub const LONGUEUR_JETON: usize = 32;
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const DOMAINE: &[u8] = b"sigma-books adresse-depot v1\0";

/// Jeton en clair d'une adresse de dépôt : rendu une seule fois à l'administrateur. Ni `Display`
/// ni `Debug` lisible ; effacé de la mémoire à sa libération. À ne jamais journaliser.
pub struct JetonDepot([u8; LONGUEUR_JETON]);

impl Drop for JetonDepot {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for JetonDepot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JetonDepot(<masqué>)")
    }
}

impl JetonDepot {
    /// Tire un jeton (aléa du système).
    ///
    /// # Errors
    /// [`ErreurBase::Donnee`] si le système ne fournit pas d'aléa.
    pub fn tirer() -> Result<Self, ErreurBase> {
        let mut octets = [0u8; OCTETS];
        getrandom::fill(&mut octets).map_err(|_| ErreurBase::Donnee("aléa du système"))?;
        let jeton = Self::encoder(&octets);
        octets.zeroize();
        Ok(jeton)
    }

    /// Base32 minuscule, sans bourrage : 20 octets donnent exactement 32 caractères.
    fn encoder(octets: &[u8; OCTETS]) -> Self {
        let mut texte = [0u8; LONGUEUR_JETON];
        let mut sortie = texte.iter_mut();
        let (mut tampon, mut bits) = (0u16, 0u32);
        for &octet in octets {
            tampon = (tampon << 8) | u16::from(octet);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                let rang = usize::from((tampon >> bits) & 0b1_1111);
                if let Some(case) = sortie.next() {
                    *case = ALPHABET[rang];
                }
            }
            tampon &= (1 << bits) - 1;
        }
        Self(texte)
    }

    /// Lit une partie locale présentée : **exactement** 32 caractères de `a-z2-7`, après passage
    /// en minuscules (un relais peut en changer la casse). `None` sinon : aucune étiquette `+x`,
    /// aucun autre caractère, aucune autre longueur.
    #[must_use]
    pub fn depuis_partie_locale(texte: &str) -> Option<Self> {
        let octets = texte.as_bytes();
        if octets.len() != LONGUEUR_JETON {
            return None;
        }
        let mut lu = [0u8; LONGUEUR_JETON];
        for (case, &o) in lu.iter_mut().zip(octets) {
            let c = o.to_ascii_lowercase();
            if !ALPHABET.contains(&c) {
                lu.zeroize();
                return None;
            }
            *case = c;
        }
        Some(Self(lu))
    }

    /// Partie locale de l'adresse (minuscules). À ne jamais journaliser.
    #[must_use]
    pub fn partie_locale(&self) -> String {
        self.0.iter().map(|&o| char::from(o)).collect()
    }

    /// Empreinte, seule forme stockée.
    #[must_use]
    pub fn empreinte(&self) -> EmpreinteJeton {
        let mut h = Sha256::new();
        h.update(DOMAINE);
        h.update(self.0);
        EmpreinteJeton(h.finalize().into())
    }
}

/// Empreinte d'un jeton (jamais affichée).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EmpreinteJeton([u8; 32]);

impl EmpreinteJeton {
    /// Octets de l'empreinte.
    #[must_use]
    pub const fn octets(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for EmpreinteJeton {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EmpreinteJeton(<masquée>)")
    }
}

/// Adresse vivante d'un dossier, telle que le cabinet la voit : **jamais** le jeton ni son
/// empreinte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdresseVivante {
    /// Identifiant de l'adresse (celui de l'audit).
    pub id: Uuid,
    /// Instant de l'émission.
    pub cree_le: OffsetDateTime,
}

/// Résultat d'une émission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emission {
    /// Adresse neuve.
    pub nouvelle: Uuid,
    /// Instant d'ouverture **effectif** de l'adresse neuve (celui de la fermeture de l'ancienne,
    /// quand il y en avait une : voir `fermer`).
    pub cree_le: OffsetDateTime,
    /// Adresse fermée par l'émission, s'il y en avait une.
    pub fermee: Option<Uuid>,
}

fn tenant(tx: &TransactionTenant) -> Result<(Uuid, Uuid), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "adresse de dépôt hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet().uuid(), dossier.uuid()))
}

/// L'adresse vivante du dossier du contexte.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn adresse_vivante(
    tx: &mut TransactionTenant,
) -> Result<Option<AdresseVivante>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT id, cree_le FROM adresse_depot \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND revoquee_le IS NULL",
        cabinet,
        dossier,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| AdresseVivante {
        id: l.id,
        cree_le: l.cree_le,
    }))
}

/// Ferme l'adresse vivante (si elle existe) avec `motif`, sous le verrou du dossier déjà pris.
/// Rend son identifiant et l'instant de fermeture **effectif**.
///
/// `instant` est lu par l'appelant **avant** le verrou : une requête qui attend le verrou peut
/// donc porter un instant antérieur à la création de l'adresse qu'une requête concurrente vient
/// d'ouvrir. La fermeture ne précède jamais l'ouverture (contrainte de `0680`) : l'instant
/// effectif est le plus tardif des deux.
async fn fermer(
    tx: &mut TransactionTenant,
    par: Uuid,
    instant: OffsetDateTime,
    motif: &str,
) -> Result<Option<(Uuid, OffsetDateTime)>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "UPDATE adresse_depot SET revoquee_le = GREATEST($3, cree_le), revoquee_par = $4, \
         motif_revocation = $5 \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND revoquee_le IS NULL \
         RETURNING id, revoquee_le AS \"revoquee_le!\"",
        cabinet,
        dossier,
        instant,
        par,
        motif,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.map(|l| (l.id, l.revoquee_le)))
}

/// Émet une adresse neuve pour le dossier du contexte et ferme la vivante (motif `regeneree`).
/// `par` est l'administrateur authentifié. Le verrou de la ligne du dossier sérialise les
/// émissions et les révocations d'un même dossier.
///
/// # Errors
/// Dossier absent, hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn remplacer(
    tx: &mut TransactionTenant,
    par: Uuid,
    empreinte: &EmpreinteJeton,
    instant: OffsetDateTime,
) -> Result<Emission, ErreurBase> {
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurBase::Donnee("dossier absent"));
    }
    let fermee = fermer(tx, par, instant, "regeneree").await?;
    // L'adresse neuve s'ouvre à l'instant même où l'ancienne se ferme : l'ordre de l'historique
    // suit celui des verrous, jamais celui des horloges des requêtes.
    let instant = fermee.map_or(instant, |(_, t)| t);
    let (cabinet, dossier) = tenant(tx)?;
    let nouvelle = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO adresse_depot (cabinet_id, dossier_id, id, jeton_hache, cree_le, cree_par) \
         VALUES ($1, $2, $3, $4, $5, $6)",
        cabinet,
        dossier,
        nouvelle,
        empreinte.octets().as_slice(),
        instant,
        par,
    )
    .execute(tx.connexion())
    .await?;
    Ok(Emission {
        nouvelle,
        cree_le: instant,
        fermee: fermee.map(|(id, _)| id),
    })
}

/// Ferme l'adresse vivante sans la remplacer (motif `revoquee`). `None` : aucune adresse vivante.
///
/// # Errors
/// Dossier absent, hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn revoquer(
    tx: &mut TransactionTenant,
    par: Uuid,
    instant: OffsetDateTime,
) -> Result<Option<Uuid>, ErreurBase> {
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurBase::Donnee("dossier absent"));
    }
    Ok(fermer(tx, par, instant, "revoquee")
        .await?
        .map(|(id, _)| id))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn un_jeton_a_la_forme_canonique() {
        let jeton = JetonDepot::tirer().unwrap();
        let texte = jeton.partie_locale();
        assert_eq!(texte.len(), LONGUEUR_JETON);
        assert!(texte.bytes().all(|o| ALPHABET.contains(&o)));
        // Aller-retour : le jeton relu a la même empreinte.
        let relu = JetonDepot::depuis_partie_locale(&texte).unwrap();
        assert_eq!(relu.empreinte(), jeton.empreinte());
    }

    #[test]
    fn l_encodage_correspond_au_vecteur_de_la_rfc_4648() {
        // RFC 4648 §10, « foobar » en base32 : MZXW6YTBOI (10 caractères pour 6 octets) ; ici, 20
        // octets nuls donnent 32 fois « a », 20 octets à 0xFF donnent 32 fois « 7 ».
        assert_eq!(
            JetonDepot::encoder(&[0u8; OCTETS]).partie_locale(),
            "a".repeat(LONGUEUR_JETON)
        );
        assert_eq!(
            JetonDepot::encoder(&[0xFF; OCTETS]).partie_locale(),
            "7".repeat(LONGUEUR_JETON)
        );
        let mut octets = [0u8; OCTETS];
        octets[..6].copy_from_slice(b"foobar");
        assert!(
            JetonDepot::encoder(&octets)
                .partie_locale()
                .starts_with("mzxw6ytboi")
        );
    }

    #[test]
    fn les_jetons_tires_different_et_leurs_empreintes_aussi() {
        let mut vus = BTreeSet::new();
        for _ in 0..256 {
            let j = JetonDepot::tirer().unwrap();
            assert!(vus.insert(j.partie_locale()));
            assert!(vus.insert(format!("{:?}", j.empreinte().octets())));
        }
    }

    #[test]
    fn la_casse_est_normalisee_le_reste_est_refuse() {
        let jeton = JetonDepot::tirer().unwrap();
        let texte = jeton.partie_locale();
        let majuscules = texte.to_ascii_uppercase();
        assert_eq!(
            JetonDepot::depuis_partie_locale(&majuscules)
                .unwrap()
                .empreinte(),
            jeton.empreinte()
        );
        for mauvais in [
            String::new(),
            texte[..31].to_owned(),
            format!("{texte}a"),
            format!("{}+etiquette", &texte[..20]),
            format!("{}1", &texte[..31]),
            format!("{}0", &texte[..31]),
            format!("{}-", &texte[..31]),
            format!("{} ", &texte[..31]),
            format!("{}é", &texte[..30]),
        ] {
            assert!(
                JetonDepot::depuis_partie_locale(&mauvais).is_none(),
                "{mauvais}"
            );
        }
    }

    #[test]
    fn l_empreinte_est_separee_par_domaine() {
        let jeton = JetonDepot::tirer().unwrap();
        let nu: [u8; 32] = Sha256::digest(jeton.partie_locale().as_bytes()).into();
        assert_ne!(jeton.empreinte().octets(), &nu);
    }

    #[test]
    fn rien_de_secret_ne_s_affiche() {
        let jeton = JetonDepot::tirer().unwrap();
        let texte = jeton.partie_locale();
        assert!(!format!("{jeton:?}").contains(&texte));
        let empreinte = jeton.empreinte();
        assert_eq!(format!("{empreinte:?}"), "EmpreinteJeton(<masquée>)");
    }
}
