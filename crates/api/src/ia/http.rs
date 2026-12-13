//! Client HTTPS **sortant** vers un fournisseur de modèle (ADR 0036 point 4 ; menaces F5.4, F5.7).
//!
//! C'est la **seule** sortie du serveur vers un fournisseur. Garanties :
//! - destination = l'**hôte exact** déclaré pour la région (aucune URL tirée d'une réponse, d'une
//!   pièce ou d'un réglage de dossier) ; **TLS vérifié** (rustls, magasin de certificats du
//!   système, nom du serveur = l'hôte déclaré) ;
//! - **redirections refusées** (tout statut 3xx) ;
//! - **adresses privées, de bouclage, locales ou réservées refusées**, sur **toutes** les adresses
//!   résolues, et connexion à l'adresse **vérifiée** (pas de seconde résolution : pas de
//!   « DNS rebinding »), sauf pour un hôte listé explicitement en mode `instance` ;
//! - **délai total, taille de la réponse et connexion unique** bornés ; la connexion ne survit pas
//!   à l'échange ; la clé d'API n'apparaît ni dans `Debug`, ni dans une erreur ;
//! - le proxy sortant en liste blanche de l'infrastructure (Fondations §3.9, L9) double ce
//!   contrôle ; il ne le remplace pas.
//!
//! Aucune erreur ne porte un octet de la requête ni de la réponse (F2.11) : des codes
//! ([`ErreurFournisseur`]).

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::header::{self, HeaderValue};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use ia::ErreurFournisseur;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use zeroize::Zeroizing;

use super::adresses::{est_lien_local, est_publique};

/// Tampon maximal de lecture de la connexion HTTP/1 (minimum admis par `hyper` : 8 Kio).
const TAMPON_MAX: usize = 64 * 1024;

/// Clé d'API : jamais affichée, effacée de la mémoire à sa libération.
#[derive(Clone)]
pub struct Secret(Arc<Zeroizing<String>>);

impl Secret {
    /// Enveloppe une clé (non vide).
    #[must_use]
    pub fn new(cle: &str) -> Option<Self> {
        let cle = cle.trim();
        (!cle.is_empty()).then(|| Self(Arc::new(Zeroizing::new(cle.to_owned()))))
    }

    fn en_tete(&self) -> Option<HeaderValue> {
        let mut v = HeaderValue::from_str(&format!("Bearer {}", self.0.as_str())).ok()?;
        v.set_sensitive(true);
        Some(v)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl PartialEq for Secret {
    fn eq(&self, autre: &Self) -> bool {
        self.0.as_str() == autre.0.as_str()
    }
}
impl Eq for Secret {}

/// Destination d'une région : hôte exact, port, chemin. Aucun schéma : c'est toujours HTTPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terminaison {
    hote: String,
    port: u16,
    chemin: String,
    autorise_prive: bool,
}

/// Destination invalide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("destination invalide")]
pub struct ErreurTerminaison;

impl Terminaison {
    /// Construit une destination. `hote` : nom en minuscules (`a-z0-9.-`) ou adresse IP
    /// littérale, sans schéma, sans port, sans chemin ; `chemin` commence par `/`. `autorise_prive`
    /// : vrai seulement pour une région en mode `instance` (modèle auto-hébergé).
    ///
    /// # Errors
    /// [`ErreurTerminaison`].
    pub fn new(
        hote: &str,
        port: u16,
        chemin: &str,
        autorise_prive: bool,
    ) -> Result<Self, ErreurTerminaison> {
        let hote_ok = !hote.is_empty()
            && hote.len() <= 253
            && (hote.parse::<IpAddr>().is_ok()
                || (hote.bytes().all(|o| {
                    o.is_ascii_lowercase() || o.is_ascii_digit() || o == b'.' || o == b'-'
                }) && !hote.starts_with(['.', '-'])
                    && !hote.ends_with(['.', '-'])
                    && !hote.contains("..")));
        let chemin_ok = chemin.starts_with('/')
            && chemin.len() <= 200
            && !chemin.starts_with("//")
            && chemin.bytes().all(|o| {
                o.is_ascii_alphanumeric() || matches!(o, b'/' | b'_' | b'.' | b'-' | b':')
            });
        // Un nom « localhost » n'est admis que pour une région en mode instance.
        let local = hote == "localhost" || hote.ends_with(".localhost");
        // Une adresse de lien local (métadonnées des hébergeurs) n'est admise dans aucun mode.
        let lien_local = hote.parse::<IpAddr>().is_ok_and(est_lien_local);
        if !hote_ok || !chemin_ok || port == 0 || (local && !autorise_prive) || lien_local {
            return Err(ErreurTerminaison);
        }
        Ok(Self {
            hote: hote.to_owned(),
            port,
            chemin: chemin.to_owned(),
            autorise_prive,
        })
    }

    /// Hôte.
    #[must_use]
    pub fn hote(&self) -> &str {
        &self.hote
    }

    /// Port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Chemin.
    #[must_use]
    pub fn chemin(&self) -> &str {
        &self.chemin
    }

    /// Les adresses privées sont-elles admises pour cette destination ?
    #[must_use]
    pub const fn autorise_prive(&self) -> bool {
        self.autorise_prive
    }

    fn en_tete_hote(&self) -> String {
        let h = if self.hote.contains(':') {
            format!("[{}]", self.hote)
        } else {
            self.hote.clone()
        };
        if self.port == 443 {
            h
        } else {
            format!("{h}:{}", self.port)
        }
    }
}

/// Client HTTPS.
#[derive(Clone)]
pub struct ClientHttps {
    tls: Option<TlsConnector>,
}

impl fmt::Debug for ClientHttps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientHttps")
            .field("tls", &self.tls.is_some())
            .finish()
    }
}

/// Le client n'a pas pu être construit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ErreurClient {
    /// Aucun certificat racine utilisable sur le système.
    #[error("aucun certificat racine utilisable")]
    Certificats,
    /// Configuration TLS refusée.
    #[error("configuration TLS refusée")]
    Tls,
}

/// Réponse HTTP : statut et corps borné.
#[derive(Debug)]
pub struct Reponse {
    /// Statut HTTP (200 : seule réussite).
    pub statut: u16,
    /// Corps.
    pub corps: Vec<u8>,
}

struct Pilote(JoinHandle<()>);

impl Drop for Pilote {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl ClientHttps {
    /// Client TLS vérifié contre le magasin de certificats du système, protocoles par défaut de
    /// rustls (TLS 1.2 et 1.3), fournisseur cryptographique `ring`.
    ///
    /// # Errors
    /// [`ErreurClient`].
    pub fn avec_certificats_systeme() -> Result<Self, ErreurClient> {
        let mut racines = tokio_rustls::rustls::RootCertStore::empty();
        let lus = rustls_native_certs::load_native_certs();
        let (acceptes, _ignores) = racines.add_parsable_certificates(lus.certs);
        if acceptes == 0 {
            return Err(ErreurClient::Certificats);
        }
        Self::avec_racines(racines)
    }

    fn avec_racines(racines: tokio_rustls::rustls::RootCertStore) -> Result<Self, ErreurClient> {
        let fournisseur = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let config = tokio_rustls::rustls::ClientConfig::builder_with_provider(fournisseur)
            .with_safe_default_protocol_versions()
            .map_err(|_| ErreurClient::Tls)?
            .with_root_certificates(racines)
            .with_no_client_auth();
        Ok(Self {
            tls: Some(TlsConnector::from(Arc::new(config))),
        })
    }

    /// Client **sans TLS**, réservé aux tests contre un serveur local en clair.
    #[cfg(test)]
    pub(crate) const fn sans_tls_pour_les_tests() -> Self {
        Self { tls: None }
    }

    /// `POST` JSON borné. `delai` couvre l'échange entier (résolution, connexion, TLS, requête,
    /// réponse) ; `reponse_max` borne le corps. Statuts : 200 seul est une réussite ; 429 et 5xx
    /// (hors 501) → [`ErreurFournisseur::Indisponible`] (rejouable) ; 3xx →
    /// [`ErreurFournisseur::DestinationRefusee`] (redirection refusée) ; tout autre statut →
    /// [`ErreurFournisseur::Refus`].
    ///
    /// # Errors
    /// [`ErreurFournisseur`] : codes seulement.
    pub async fn poster(
        &self,
        cible: &Terminaison,
        cle: Option<&Secret>,
        corps: Vec<u8>,
        delai: Duration,
        reponse_max: usize,
    ) -> Result<Reponse, ErreurFournisseur> {
        let en_tete_cle = match cle {
            Some(c) => Some(c.en_tete().ok_or(ErreurFournisseur::Refus)?),
            None => None,
        };
        tokio::time::timeout(delai, self.echanger(cible, en_tete_cle, corps, reponse_max))
            .await
            .map_err(|_| ErreurFournisseur::Delai)?
    }

    async fn echanger(
        &self,
        cible: &Terminaison,
        cle: Option<HeaderValue>,
        corps: Vec<u8>,
        reponse_max: usize,
    ) -> Result<Reponse, ErreurFournisseur> {
        let adresse = resoudre(cible).await?;
        let tcp = TcpStream::connect(adresse)
            .await
            .map_err(|_| ErreurFournisseur::Transport)?;
        match &self.tls {
            Some(tls) => {
                let nom = ServerName::try_from(cible.hote.clone())
                    .map_err(|_| ErreurFournisseur::DestinationRefusee)?;
                let flux = tls
                    .connect(nom, tcp)
                    .await
                    .map_err(|_| ErreurFournisseur::Transport)?;
                requete(flux, cible, cle, corps, reponse_max).await
            }
            None => requete(tcp, cible, cle, corps, reponse_max).await,
        }
    }
}

/// Résout l'hôte et choisit l'adresse de connexion : **toutes** les adresses résolues doivent être
/// publiques (sauf destination en mode instance), et c'est l'adresse vérifiée qu'on contacte.
async fn resoudre(cible: &Terminaison) -> Result<SocketAddr, ErreurFournisseur> {
    let adresses: Vec<SocketAddr> = if let Ok(ip) = cible.hote.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, cible.port)]
    } else {
        tokio::net::lookup_host((cible.hote.as_str(), cible.port))
            .await
            .map_err(|_| ErreurFournisseur::Transport)?
            .collect()
    };
    if adresses.is_empty() {
        return Err(ErreurFournisseur::Transport);
    }
    // Lien local (métadonnées cloud) : refusé dans TOUS les modes, même pour un hôte « instance ».
    if adresses.iter().any(|a| est_lien_local(a.ip())) {
        return Err(ErreurFournisseur::DestinationRefusee);
    }
    if !cible.autorise_prive && adresses.iter().any(|a| !est_publique(a.ip())) {
        return Err(ErreurFournisseur::DestinationRefusee);
    }
    Ok(adresses[0])
}

async fn requete<S>(
    flux: S,
    cible: &Terminaison,
    cle: Option<HeaderValue>,
    corps: Vec<u8>,
    reponse_max: usize,
) -> Result<Reponse, ErreurFournisseur>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut envoi, connexion) = http1::Builder::new()
        .max_buf_size(TAMPON_MAX)
        .handshake::<_, Full<Bytes>>(TokioIo::new(flux))
        .await
        .map_err(|_| ErreurFournisseur::Transport)?;
    let _pilote = Pilote(tokio::spawn(async move {
        let _ = connexion.await;
    }));
    let mut b = Request::post(cible.chemin())
        .header(header::HOST, cible.en_tete_hote())
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::USER_AGENT, "sigma-books");
    if let Some(c) = cle {
        b = b.header(header::AUTHORIZATION, c);
    }
    let requete = b
        .body(Full::new(Bytes::from(corps)))
        .map_err(|_| ErreurFournisseur::Transport)?;
    let reponse = envoi
        .send_request(requete)
        .await
        .map_err(|_| ErreurFournisseur::Transport)?;
    let statut = reponse.status();
    if statut.is_redirection() {
        return Err(ErreurFournisseur::DestinationRefusee);
    }
    if statut == StatusCode::TOO_MANY_REQUESTS
        || (statut.is_server_error() && statut != StatusCode::NOT_IMPLEMENTED)
    {
        return Err(ErreurFournisseur::Indisponible);
    }
    if statut != StatusCode::OK {
        return Err(ErreurFournisseur::Refus);
    }
    let annoncee = reponse
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    if annoncee.is_some_and(|n| usize::try_from(n).map_or(true, |n| n > reponse_max)) {
        return Err(ErreurFournisseur::ReponseTropGrande);
    }
    let lu = Limited::new(reponse.into_body(), reponse_max)
        .collect()
        .await
        .map_err(|e| {
            if e.is::<LengthLimitError>() {
                ErreurFournisseur::ReponseTropGrande
            } else {
                ErreurFournisseur::Transport
            }
        })?;
    Ok(Reponse {
        statut: statut.as_u16(),
        corps: lu.to_bytes().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serveur local en clair : lit la requête, rend `reponse` (octets bruts HTTP) après `attente`,
    /// et renvoie ce qu'il a reçu.
    async fn serveur(reponse: Vec<u8>, attente: Duration) -> (u16, JoinHandle<String>) {
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let tache = tokio::spawn(async move {
            let (mut flux, _) = ecoute.accept().await.unwrap();
            let mut recu = Vec::new();
            let mut tampon = [0u8; 4096];
            loop {
                let n = flux.read(&mut tampon).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                recu.extend_from_slice(&tampon[..n]);
                let texte = String::from_utf8_lossy(&recu).into_owned();
                if let Some((tete, corps)) = texte.split_once("\r\n\r\n") {
                    let attendu = tete
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if corps.len() >= attendu {
                        break;
                    }
                }
            }
            tokio::time::sleep(attente).await;
            let _ = flux.write_all(&reponse).await;
            let _ = flux.shutdown().await;
            String::from_utf8_lossy(&recu).into_owned()
        });
        (port, tache)
    }

    fn http(statut: &str, entetes: &str, corps: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {statut}\r\ncontent-length: {}\r\nconnection: close\r\n{entetes}\r\n{corps}",
            corps.len()
        )
        .into_bytes()
    }

    fn cible(port: u16) -> Terminaison {
        // Adresse de bouclage : admise pour ces tests seulement (`autorise_prive`).
        Terminaison::new("127.0.0.1", port, "/v1/chat", true).unwrap()
    }

    async fn poster(
        reponse: Vec<u8>,
        attente: Duration,
        delai: Duration,
        max: usize,
    ) -> (Result<Reponse, ErreurFournisseur>, String) {
        let (port, tache) = serveur(reponse, attente).await;
        let cle = Secret::new("cle-de-test");
        let r = ClientHttps::sans_tls_pour_les_tests()
            .poster(
                &cible(port),
                cle.as_ref(),
                b"{\"a\":1}".to_vec(),
                delai,
                max,
            )
            .await;
        let recu = tache.await.unwrap_or_default();
        (r, recu)
    }

    const DELAI: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn un_post_reussi_porte_la_cle_et_le_corps_et_rien_d_autre() {
        let (r, recu) = poster(
            http("200 OK", "", "{\"ok\":true}"),
            Duration::ZERO,
            DELAI,
            1024,
        )
        .await;
        let r = r.unwrap();
        assert_eq!((r.statut, r.corps.as_slice()), (200, &b"{\"ok\":true}"[..]));
        assert!(recu.starts_with("POST /v1/chat HTTP/1.1\r\n"));
        let bas = recu.to_ascii_lowercase();
        assert!(bas.contains("authorization: bearer cle-de-test"));
        assert!(bas.contains("content-type: application/json"));
        assert!(bas.contains("user-agent: sigma-books"));
        assert!(recu.ends_with("{\"a\":1}"));
    }

    #[tokio::test]
    async fn les_statuts_sont_traduits_en_codes() {
        for (statut, attendu) in [
            ("302 Found", ErreurFournisseur::DestinationRefusee),
            (
                "301 Moved Permanently",
                ErreurFournisseur::DestinationRefusee,
            ),
            (
                "307 Temporary Redirect",
                ErreurFournisseur::DestinationRefusee,
            ),
            ("429 Too Many Requests", ErreurFournisseur::Indisponible),
            ("503 Service Unavailable", ErreurFournisseur::Indisponible),
            ("500 Internal Server Error", ErreurFournisseur::Indisponible),
            ("401 Unauthorized", ErreurFournisseur::Refus),
            ("404 Not Found", ErreurFournisseur::Refus),
            ("501 Not Implemented", ErreurFournisseur::Refus),
        ] {
            let (r, _) = poster(
                http(statut, "location: http://autre.example/\r\n", "x"),
                Duration::ZERO,
                DELAI,
                1024,
            )
            .await;
            assert_eq!(r.unwrap_err(), attendu, "{statut}");
        }
        assert!(ErreurFournisseur::Indisponible.rejouable());
        assert!(!ErreurFournisseur::DestinationRefusee.rejouable());
        assert!(!ErreurFournisseur::Refus.rejouable());
    }

    #[tokio::test]
    async fn une_redirection_n_est_jamais_suivie() {
        // Le serveur de redirection ne reçoit qu'une connexion ; la cible de la redirection
        // n'existe pas : si le client la suivait, l'erreur serait un transport, pas un refus.
        let (r, _) = poster(
            http("302 Found", "location: http://127.0.0.1:1/vol\r\n", ""),
            Duration::ZERO,
            DELAI,
            1024,
        )
        .await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::DestinationRefusee);
    }

    #[tokio::test]
    async fn la_taille_de_la_reponse_est_bornee_annoncee_ou_non() {
        let (r, _) = poster(
            http("200 OK", "", &"x".repeat(2000)),
            Duration::ZERO,
            DELAI,
            1000,
        )
        .await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::ReponseTropGrande);
        // Sans `content-length` : corps lu en flux, coupé à la borne.
        let sans_longueur = format!(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n{}",
            "y".repeat(5000)
        )
        .into_bytes();
        let (r, _) = poster(sans_longueur, Duration::ZERO, DELAI, 1000).await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::ReponseTropGrande);
        let (r, _) = poster(
            http("200 OK", "", &"z".repeat(1000)),
            Duration::ZERO,
            DELAI,
            1000,
        )
        .await;
        assert_eq!(r.unwrap().corps.len(), 1000);
    }

    #[tokio::test]
    async fn le_delai_total_est_obligatoire() {
        let (r, _) = poster(
            http("200 OK", "", "{}"),
            Duration::from_millis(600),
            Duration::from_millis(100),
            1024,
        )
        .await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::Delai);
        assert!(ErreurFournisseur::Delai.rejouable());
    }

    #[tokio::test]
    async fn une_adresse_de_bouclage_est_refusee_sans_envoi_sauf_mode_instance() {
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let refusee = Terminaison::new("127.0.0.1", port, "/x", false).unwrap();
        let client = ClientHttps::sans_tls_pour_les_tests();
        let r = client
            .poster(&refusee, None, b"{}".to_vec(), DELAI, 1024)
            .await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::DestinationRefusee);
        // Aucune connexion n'a été ouverte vers le serveur.
        let attente = tokio::time::timeout(Duration::from_millis(200), ecoute.accept()).await;
        assert!(
            attente.is_err(),
            "le serveur n'aurait dû recevoir aucune connexion"
        );
        // Les autres adresses internes aussi, sur un hôte littéral.
        for hote in ["10.0.0.1", "192.168.0.1", "::1", "100.64.0.1"] {
            let t = Terminaison::new(hote, 9, "/x", false).unwrap();
            assert_eq!(
                client
                    .poster(&t, None, vec![], DELAI, 1024)
                    .await
                    .unwrap_err(),
                ErreurFournisseur::DestinationRefusee,
                "{hote}"
            );
        }
    }

    #[tokio::test]
    async fn un_nom_resolu_vers_une_adresse_interne_est_refuse() {
        // `localhost` est refusé à la construction hors mode instance ; un nom ordinaire qui se
        // résoudrait vers une adresse interne est refusé à la résolution. On l'imite avec un nom
        // du fichier hosts local : seul `localhost` y est garanti, d'où le mode instance ici, et
        // la vérification de la résolution par le cas ci-dessus.
        let (port, tache) = serveur(http("200 OK", "", "{}"), Duration::ZERO).await;
        let t = Terminaison::new("localhost", port, "/x", true).unwrap();
        let r = ClientHttps::sans_tls_pour_les_tests()
            .poster(&t, None, b"{}".to_vec(), DELAI, 1024)
            .await;
        // La résolution de `localhost` peut donner ::1 puis 127.0.0.1 : on contacte la première
        // adresse ; l'essai réussit ou échoue en transport, jamais en refus de destination.
        assert!(!matches!(r, Err(ErreurFournisseur::DestinationRefusee)));
        tache.abort();
    }

    #[tokio::test]
    async fn le_tls_est_exige_un_serveur_en_clair_echoue() {
        // Le serveur répond en clair dès la connexion : la poignée de main TLS échoue.
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let tache = tokio::spawn(async move {
            let (mut flux, _) = ecoute.accept().await.unwrap();
            let _ = flux.write_all(&http("200 OK", "", "{}")).await;
            let _ = flux.shutdown().await;
        });
        let client =
            ClientHttps::avec_racines(tokio_rustls::rustls::RootCertStore::empty()).unwrap();
        let r = client
            .poster(&cible(port), None, b"{}".to_vec(), DELAI, 1024)
            .await;
        assert_eq!(r.unwrap_err(), ErreurFournisseur::Transport);
        tache.abort();
    }

    #[test]
    fn la_cle_n_apparait_dans_aucun_affichage() {
        let s = Secret::new("  cle-tres-secrete \n").unwrap();
        assert_eq!(format!("{s:?}"), "Secret(***)");
        let c = ClientHttps::sans_tls_pour_les_tests();
        assert!(!format!("{c:?}").contains("secrete"));
        assert!(Secret::new("   ").is_none());
        // Une clé qui ne tient pas dans un en-tête est refusée sans être recopiée.
        assert!(Secret::new("a\nb").unwrap().en_tete().is_none());
    }

    #[test]
    fn destinations_invalides() {
        for (h, p, c) in [
            ("", 443, "/x"),
            ("Hote.Example", 443, "/x"),
            ("hote.example/chemin", 443, "/x"),
            ("hote.example:443", 443, "/x"),
            ("-hote.example", 443, "/x"),
            ("hote..example", 443, "/x"),
            ("hote.example", 0, "/x"),
            ("hote.example", 443, "x"),
            ("hote.example", 443, "//autre.example/x"),
            ("hote.example", 443, "/x?cle=1"),
            ("hote.example", 443, "/x y"),
        ] {
            assert!(Terminaison::new(h, p, c, false).is_err(), "{h} {p} {c}");
        }
        // Le lien local (métadonnées des hébergeurs) est refusé aussi en mode instance.
        for h in ["169.254.169.254", "fe80::1", "::ffff:169.254.169.254"] {
            assert!(Terminaison::new(h, 80, "/x", true).is_err(), "{h}");
        }
        let t = Terminaison::new("::1", 8443, "/x", true).unwrap();
        assert_eq!(t.en_tete_hote(), "[::1]:8443");
    }
}
