//! Client de **`ClamAV`** (`clamd`) : verdict sur les octets d'une pièce, par flux (L4, PR 4b ;
//! ADR 0035 point 5, menace F4.7).
//!
//! # Ce que fait ce client, et rien d'autre
//! - Il se connecte **à une seule adresse**, celle de la configuration (`SIGMA_ANTIVIRUS_ADRESSE`).
//! - Il **envoie les octets** par la commande `INSTREAM` (blocs précédés de leur longueur) : aucun
//!   chemin de fichier, aucun partage de répertoire, aucune ligne de commande ni shell (Dolibarr
//!   lance `clamdscan` par un shell, `htdocs/core/class/antivir.class.php:133-165` : contre-exemple).
//! - Il lit une réponse **bornée** ([`TAILLE_REPONSE`]) sous un **délai** réglé. Le nom de la
//!   signature reconnue n'est ni stocké ni journalisé (aucune donnée de l'extérieur dans nos
//!   journaux, F2.11).
//! - Chaque échange ouvre sa propre connexion (`z`-commandes terminées par un octet nul).
//!
//! # Verdicts (ADR 0035 point 5)
//! `stream: OK` : `Sain`. `… FOUND` : `Infecte`. Toute autre réponse de `clamd` (`… ERROR` : taille
//! de flux dépassée, limites de récursion ou de nombre de fichiers, erreur d'analyse) : `Indetermine`
//! — un **verdict** sans signature, traité comme `Infecte` (Dolibarr : un virus comme une erreur du
//! scanneur arrêtent le dépôt, `antivir.class.php:108-120`, `files.lib.php:1453-1462`). Une
//! **connexion impossible, un délai, une réponse tronquée ou incohérente** n'est pas un verdict :
//! [`ErreurAntivirus::Indisponible`], la tâche est rejouée.
//!
//! # Contrôle de démarrage et signatures
//! [`Antivirus::verifier`] : `PING` doit répondre `PONG` et `VERSION` donne la **date des
//! signatures** (`ClamAV 1.4.2/27456/Thu Dec 11 07:25:01 2026`). Des signatures plus vieilles que
//! `age_max` refusent le démarrage du pipeline ; le superviseur refait ce contrôle avant chaque
//! passage et **suspend** les analyses (journal d'erreur) tant qu'il échoue : des pièces ne sont
//! pas déclarées saines sur des signatures périmées.
//!
//! # Confinement de `clamd` (composant séparé, ADR 0035 point 5)
//! `clamd` est un **autre processus**, lancé dans son propre conteneur ou sa propre unité : système
//! de fichiers en lecture seule, utilisateur sans privilège, aucune capacité, `no-new-privileges`,
//! mémoire bornée, **aucun accès au réseau, sauf** l'écoute sur l'adresse ci-dessus ; la mise à jour
//! des signatures (`freshclam`) est un composant distinct, seul à sortir sur Internet. Les bornes
//! d'analyse (récursion, nombre de fichiers, taille) sont celles de `clamd.conf`, réglages
//! d'instance. Ce client n'y ajoute rien et n'en dépend pas.

use std::sync::Arc;
use std::time::Duration;

use time::{Date, Month, OffsetDateTime, Time};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::antivirus::{Antivirus, ErreurAntivirus, Verdict};
use crate::pieces::stockage::Futur;
use crate::serveur::session::Horloge;

/// Taille maximale de la réponse de `clamd` lue.
pub const TAILLE_REPONSE: usize = 4096;
/// Taille des blocs envoyés avec `INSTREAM`.
const TAILLE_BLOC: usize = 64 * 1024;

/// Réglages du client (réglages d'instance, jamais propres à un pays).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReglagesClamav {
    /// Adresse `hôte:port` de `clamd`.
    pub adresse: String,
    /// Délai d'un échange complet (connexion, envoi, réponse).
    pub delai: Duration,
    /// Âge maximal des signatures.
    pub age_max: time::Duration,
}

/// Client de `clamd`.
pub struct Clamav {
    reglages: ReglagesClamav,
    horloge: Arc<dyn Horloge>,
}

impl std::fmt::Debug for Clamav {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clamav").finish_non_exhaustive()
    }
}

impl Clamav {
    /// Client sur ces réglages.
    #[must_use]
    pub fn new(reglages: ReglagesClamav, horloge: Arc<dyn Horloge>) -> Self {
        Self { reglages, horloge }
    }

    async fn echange(
        &self,
        octets: Option<&[u8]>,
        commande: &[u8],
    ) -> Result<Vec<u8>, ErreurAntivirus> {
        tokio::time::timeout(
            self.reglages.delai,
            self.echange_sans_delai(octets, commande),
        )
        .await
        .map_err(|_| ErreurAntivirus::Indisponible)?
    }

    async fn echange_sans_delai(
        &self,
        octets: Option<&[u8]>,
        commande: &[u8],
    ) -> Result<Vec<u8>, ErreurAntivirus> {
        let indisponible = |_| ErreurAntivirus::Indisponible;
        let mut flux = TcpStream::connect(&self.reglages.adresse)
            .await
            .map_err(indisponible)?;
        flux.write_all(commande).await.map_err(indisponible)?;
        if let Some(octets) = octets {
            for bloc in octets.chunks(TAILLE_BLOC) {
                let longueur =
                    u32::try_from(bloc.len()).map_err(|_| ErreurAntivirus::Indisponible)?;
                flux.write_all(&longueur.to_be_bytes())
                    .await
                    .map_err(indisponible)?;
                flux.write_all(bloc).await.map_err(indisponible)?;
            }
            // Fin du flux : un bloc de longueur nulle.
            flux.write_all(&0u32.to_be_bytes())
                .await
                .map_err(indisponible)?;
        }
        flux.flush().await.map_err(indisponible)?;
        // `clamd` termine sa réponse par un octet nul (commandes `z`) : lecture bornée jusque-là.
        let mut reponse = Vec::new();
        let mut tampon = [0u8; 512];
        loop {
            let n = flux.read(&mut tampon).await.map_err(indisponible)?;
            if n == 0 {
                break;
            }
            reponse.extend_from_slice(&tampon[..n]);
            if reponse.len() > TAILLE_REPONSE {
                return Err(ErreurAntivirus::Indisponible);
            }
            if reponse.last() == Some(&0) {
                break;
            }
        }
        // Une réponse sans l'octet nul final est tronquée : pas un verdict.
        if reponse.pop() != Some(0) {
            return Err(ErreurAntivirus::Indisponible);
        }
        Ok(reponse)
    }
}

/// Verdict d'une réponse à `INSTREAM`.
fn verdict_de(reponse: &[u8]) -> Verdict {
    let texte = String::from_utf8_lossy(reponse);
    let texte = texte.trim();
    if texte == "stream: OK" {
        Verdict::Sain
    } else if texte.starts_with("stream: ") && texte.ends_with(" FOUND") {
        Verdict::Infecte
    } else {
        // `… ERROR` (taille, récursion, nombre de fichiers, erreur d'analyse) ou réponse inconnue
        // mais complète : pas de verdict fiable, traité comme infecté.
        Verdict::Indetermine
    }
}

/// Date des signatures dans la réponse à `VERSION` : `ClamAV 1.4.2/27456/Thu Dec 11 07:25:01 2026`.
fn date_des_signatures(reponse: &[u8]) -> Option<OffsetDateTime> {
    let texte = std::str::from_utf8(reponse).ok()?;
    let date = texte.trim().splitn(3, '/').nth(2)?;
    let mut parties = date.split_whitespace();
    let (_jour_semaine, mois, jour, heure, annee) = (
        parties.next()?,
        parties.next()?,
        parties.next()?,
        parties.next()?,
        parties.next()?,
    );
    if parties.next().is_some() {
        return None;
    }
    let mois = match mois {
        "Jan" => Month::January,
        "Feb" => Month::February,
        "Mar" => Month::March,
        "Apr" => Month::April,
        "May" => Month::May,
        "Jun" => Month::June,
        "Jul" => Month::July,
        "Aug" => Month::August,
        "Sep" => Month::September,
        "Oct" => Month::October,
        "Nov" => Month::November,
        "Dec" => Month::December,
        _ => return None,
    };
    let mut hms = heure.split(':').map(str::parse::<u8>);
    let (h, m, s) = (hms.next()?.ok()?, hms.next()?.ok()?, hms.next()?.ok()?);
    let date = Date::from_calendar_date(annee.parse().ok()?, mois, jour.parse().ok()?).ok()?;
    Some(date.with_time(Time::from_hms(h, m, s).ok()?).assume_utc())
}

impl Antivirus for Clamav {
    fn analyser<'a>(&'a self, octets: &'a [u8]) -> Futur<'a, Result<Verdict, ErreurAntivirus>> {
        Box::pin(async move {
            let reponse = self.echange(Some(octets), b"zINSTREAM\0").await?;
            Ok(verdict_de(&reponse))
        })
    }

    fn verifier(&self) -> Futur<'_, Result<(), ErreurAntivirus>> {
        Box::pin(async move {
            if self.echange(None, b"zPING\0").await? != b"PONG" {
                return Err(ErreurAntivirus::Indisponible);
            }
            let version = self.echange(None, b"zVERSION\0").await?;
            let date = date_des_signatures(&version).ok_or(ErreurAntivirus::Indisponible)?;
            // Des signatures datées du futur (horloge de `clamd` fausse) ne sont pas fraîches :
            // seule une date passée récente est admise.
            let age = self.horloge.maintenant() - date;
            if age > self.reglages.age_max || age < -time::Duration::hours(1) {
                return Err(ErreurAntivirus::Indisponible);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_reponses_de_clamd_donnent_un_verdict() {
        assert_eq!(verdict_de(b"stream: OK"), Verdict::Sain);
        assert_eq!(
            verdict_de(b"stream: Win.Test.EICAR_HDB-1 FOUND"),
            Verdict::Infecte
        );
        for erreur in [
            &b"INSTREAM size limit exceeded. ERROR"[..],
            b"stream: Can't open file. ERROR",
            b"quelque chose",
            b"",
            b"OK",
        ] {
            assert_eq!(verdict_de(erreur), Verdict::Indetermine, "{erreur:?}");
        }
    }

    #[test]
    fn la_date_des_signatures_est_lue_de_la_version() {
        let d = date_des_signatures(b"ClamAV 1.4.2/27456/Thu Dec 11 07:25:01 2026").unwrap();
        assert_eq!(d.unix_timestamp(), 1_796_973_901);
        assert_eq!(date_des_signatures(b"ClamAV 1.4.2"), None);
        assert_eq!(
            date_des_signatures(b"ClamAV 1.4.2/27456/pas une date"),
            None
        );
        assert_eq!(
            date_des_signatures(b"ClamAV/1/Thu Foo 11 07:25:01 2026"),
            None
        );
        assert_eq!(
            date_des_signatures(b"ClamAV/1/Thu Dec 41 07:25:01 2026"),
            None
        );
    }
}
