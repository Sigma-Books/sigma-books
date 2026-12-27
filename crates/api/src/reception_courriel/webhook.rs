//! Route du webhook du dépôt par courriel (L4, PR 14b-2b-2 ; ADR 0044 amendements du 2026-12-23
//! points 3 à 5 et 9, du 2026-12-24 point 1 et du 2026-12-27 ; menaces F10.1, F10.3, F10.4,
//! F3.4, F3.5). Route **publique, sans session** : l'appelant est le **relais**, authentifié par
//! la signature HMAC de la requête (module [`super::signature`]), jamais par un compte.
//!
//! Ordre des contrôles (chacun avant le suivant, aucun ne dépend de l'adresse) :
//! 1. débit **par source** (adresse du relais, `limites`) avant toute lecture : 429 ;
//! 2. **forme** : `Transfer-Encoding` présent ou `Content-Length` absent ou dupliqué : 411 ;
//!    `Content-Length` supérieur à la taille maximale : **413 sans lire le corps** ; chacun des
//!    cinq `X-Sigma-*` signés et la signature présents **une seule fois** et bien formés, sinon
//!    401 ;
//! 3. lecture du corps brut, **exactement** `Content-Length` octets, jamais plus (flux borné,
//!    délai, nombre de lectures simultanées borné) ;
//! 4. **signature** sur le corps brut, contre tous les secrets actifs, temps constant : 401 ;
//! 5. **fenêtre d'horodatage** (passé et futur) : 401 ;
//! 6. **seulement alors** : lecture de l'adresse (forme, domaine de l'instance), des verdicts
//!    (liste fermée), débit par source des messages, puis **consignation** du message brut dans
//!    `courriel_attente` ; le webhook **ne cherche pas l'adresse** (le travailleur le fait).
//!
//! Tout ce qui suit une signature valide rend **le même 202** (statut, en-têtes, corps vides) :
//! adresse inconnue, révoquée ou valide, rejeu, destinataire ou verdict invalide, plafond de la
//! file, plafond du jeton, débit de la source. Aucun message n'est envoyé (ni réponse, ni
//! accusé, ni rebond). `recu_le` est l'**horloge du serveur** : jamais l'en-tête `Date:` du
//! message ni une valeur fournie par le relais.
//!
//! **Limite de temps** : la réponse ne dépend pas de l'adresse (elle n'est pas consultée), mais
//! sa durée varie un peu avec le chemin de consignation (une ligne insérée, un rejeu, un plafond
//! refusé par la base) : de l'ordre de la milliseconde, et ces cas ne distinguent **pas** une
//! adresse vivante d'une inconnue (le jeton présenté est consigné tel quel). Aucune égalisation
//! n'est tentée au-delà.
//!
//! Rien du message, des en-têtes ni de l'adresse n'est journalisé ni écrit à l'audit : seuls des
//! codes d'une liste fermée sortent d'ici (F2.11).

use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, TRANSFER_ENCODING};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tokio::sync::Semaphore;

use super::config::{ReglagesReception, ReglagesWebhook};
use super::signature::{
    EnTetesSignes, RefusRelais, SecretUtilise, SecretsRelais, lire_horodatage, lire_signature,
};
use super::{Echec, depuis_base, micro};
use crate::base::ErreurBase;
use crate::base::depot_courriel::JetonDepot;
use crate::base::reception_courriel::{
    CodeCompteur, NouvelleAttente, VerdictRelais, ouvrir_transaction_courriel,
};
use crate::serveur::erreur::{CategorieErreur, ErreurApi, pour_statut};
use crate::serveur::journal;
use crate::serveur::limites::{CleAdresse, LimiteurDebit, ReglageDebit, adresse_client};
use crate::serveur::session::Horloge;

/// Chemin du webhook (contrat de l'ADR 0044 point 3).
pub const CHEMIN: &str = "/api/depot-courriel/reception";

/// Longueur maximale d'une valeur d'en-tête `X-Sigma-*` (l'adresse la plus longue fait 254).
const VALEUR_MAX: usize = 512;
/// Sources suivies par les limiteurs (au-delà, les plus anciennes sont évincées, `limites`).
const SOURCES_MAX: usize = 10_000;

/// Ce qu'il faut pour servir le webhook.
pub struct Composants {
    /// Pool du rôle `sigma_courriel` (contrôlé à l'ouverture).
    pub pool: PgPool,
    /// Horloge du serveur (la seule source de `recu_le` et de la fenêtre d'horodatage).
    pub horloge: Arc<dyn Horloge>,
    /// Réglages de la réception (taille maximale du message, vie dans la file).
    pub reglages: ReglagesReception,
    /// Réglages du webhook (fenêtre d'horodatage, débits par source).
    pub webhook: ReglagesWebhook,
    /// Secrets du relais.
    pub secrets: Arc<SecretsRelais>,
    /// Domaine des adresses de dépôt de l'instance (minuscules).
    pub domaine: String,
    /// En-tête de confiance qui porte l'adresse du client derrière un mandataire inverse ; absent
    /// par défaut (`SIGMA_EN_TETE_ADRESSE_CLIENT`).
    pub en_tete_adresse_client: Option<HeaderName>,
}

/// État du webhook : une instance par serveur.
pub struct Webhook {
    pool: PgPool,
    horloge: Arc<dyn Horloge>,
    reglages: ReglagesReception,
    debits: ReglagesWebhook,
    secrets: Arc<SecretsRelais>,
    domaine: String,
    en_tete_adresse_client: Option<HeaderName>,
    limiteur_requetes: LimiteurDebit<CleAdresse>,
    limiteur_depots: LimiteurDebit<CleAdresse>,
    lectures: Semaphore,
}

impl Webhook {
    /// Assemble le webhook.
    #[must_use]
    pub fn nouveau(c: Composants) -> Arc<Self> {
        let minute = std::time::Duration::from_secs(60);
        let limiteur = |capacite: u32| {
            LimiteurDebit::new(ReglageDebit {
                capacite,
                periode: minute,
                cles_max: SOURCES_MAX,
            })
        };
        Arc::new(Self {
            limiteur_requetes: limiteur(c.webhook.debit_requetes_minute),
            limiteur_depots: limiteur(c.webhook.debit_depot_minute),
            lectures: Semaphore::new(c.webhook.lectures_simultanees),
            pool: c.pool,
            horloge: c.horloge,
            reglages: c.reglages,
            debits: c.webhook,
            secrets: c.secrets,
            domaine: c.domaine,
            en_tete_adresse_client: c.en_tete_adresse_client,
        })
    }
}

/// Routeur du webhook : une seule route, `POST`. Les intergiciels du reste de l'API (anti-CSRF,
/// limite de corps de 64 Kio, débit par adresse) ne s'y appliquent **pas** : le relais n'est pas
/// un navigateur, le corps est un message de plusieurs Mio, et la route a ses propres bornes.
pub fn routeur(webhook: Arc<Webhook>) -> Router {
    Router::new()
        .route(CHEMIN, post(recevoir))
        .with_state(webhook)
}

async fn recevoir(State(webhook): State<Arc<Webhook>>, requete: Request) -> Response {
    match webhook.traiter(requete).await {
        Ok(reponse) => reponse,
        Err(refus) => *refus.0,
    }
}

/// Réponse de refus, en boîte : elle voyage dans le `Err` des contrôles successifs.
struct Refus(Box<Response>);

fn refus(reponse: impl IntoResponse) -> Refus {
    Refus(Box::new(reponse.into_response()))
}

/// Le 202 **unique** : même statut, mêmes en-têtes, même corps (vide) pour tout ce qui suit une
/// signature valide.
fn acceptee() -> Response {
    StatusCode::ACCEPTED.into_response()
}

fn refuser(motif: RefusRelais) -> Refus {
    tracing::warn!(
        target: journal::CIBLE,
        erreur = motif.code(),
        "webhook du courriel : requête du relais refusée"
    );
    refus(ErreurApi::NonAuthentifie)
}

/// Valeur d'un en-tête présent **une seule fois**, en ASCII visible et de longueur bornée.
fn un_seul<'a>(entetes: &'a HeaderMap, nom: &'static str) -> Option<&'a str> {
    let mut valeurs = entetes.get_all(nom).iter();
    let valeur = valeurs.next()?;
    if valeurs.next().is_some() {
        return None;
    }
    valeur.to_str().ok().filter(|v| v.len() <= VALEUR_MAX)
}

/// `Content-Length` : présent une seule fois, sans `Transfer-Encoding`, en chiffres seuls.
fn longueur_annoncee(entetes: &HeaderMap) -> Result<usize, Refus> {
    let longueur_requise = || refus(pour_statut(StatusCode::LENGTH_REQUIRED));
    if entetes.contains_key(TRANSFER_ENCODING) {
        return Err(longueur_requise());
    }
    let mut valeurs = entetes.get_all(CONTENT_LENGTH).iter();
    let (Some(valeur), None) = (valeurs.next(), valeurs.next()) else {
        return Err(longueur_requise());
    };
    valeur
        .to_str()
        .ok()
        .filter(|t| !t.is_empty() && t.len() <= 12 && t.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| refus(ErreurApi::RequeteInvalide))
}

/// Lit **exactement** `longueur` octets, jamais un de plus. La mémoire n'est réservée qu'à
/// mesure que les octets arrivent (jamais `longueur` d'avance pour un client qui n'envoie rien),
/// et la capacité finale ne dépasse jamais `longueur`.
async fn lire_borne(mut corps: Body, longueur: usize) -> Option<Vec<u8>> {
    let mut lu: Vec<u8> = Vec::new();
    while let Some(trame) = corps.frame().await {
        let Ok(donnees) = trame.ok()?.into_data() else {
            continue;
        };
        let donnees: Bytes = donnees;
        let reste = longueur.checked_sub(lu.len())?;
        if donnees.len() > reste {
            return None;
        }
        if lu.capacity() - lu.len() < donnees.len() {
            let croissance = lu.len().max(64 * 1024).max(donnees.len()).min(reste);
            lu.try_reserve_exact(croissance).ok()?;
        }
        lu.extend_from_slice(&donnees);
    }
    (lu.len() == longueur).then_some(lu)
}

/// Partie locale d'un destinataire de l'instance : le jeton, ou `None` (domaine autre, forme
/// invalide, étiquette `+x`).
fn jeton_du_destinataire(destinataire: &str, domaine: &str) -> Option<JetonDepot> {
    let adresse = crate::courriel::adresse(destinataire)?;
    let (local, d) = adresse.split_once('@')?;
    if d != domaine {
        return None;
    }
    JetonDepot::depuis_partie_locale(local)
}

impl Webhook {
    async fn traiter(&self, requete: Request) -> Result<Response, Refus> {
        // 1. Débit par source, avant toute autre étape.
        let source = adresse_client(&requete, self.en_tete_adresse_client.as_ref());
        self.limiteur_requetes
            .verifier(source, Instant::now())
            .map_err(|reessayer_dans| refus(ErreurApi::TropDeRequetes { reessayer_dans }))?;
        let (parts, corps) = requete.into_parts();
        let entetes = &parts.headers;

        // 2. Forme de la requête, sans rien lire du corps.
        let longueur = longueur_annoncee(entetes)?;
        if longueur > self.reglages.limites.taille_message {
            return Err(refus(ErreurApi::CorpsTropGrand));
        }
        if longueur == 0 {
            return Err(refus(ErreurApi::RequeteInvalide));
        }
        let forme = || refuser(RefusRelais::Forme);
        let horodatage_texte = un_seul(entetes, "x-sigma-horodatage").ok_or_else(forme)?;
        let destinataire = un_seul(entetes, "x-sigma-destinataire").ok_or_else(forme)?;
        let spf = un_seul(entetes, "x-sigma-spf").ok_or_else(forme)?;
        let dkim = un_seul(entetes, "x-sigma-dkim").ok_or_else(forme)?;
        let dmarc = un_seul(entetes, "x-sigma-dmarc").ok_or_else(forme)?;
        let signature = un_seul(entetes, "x-sigma-signature")
            .and_then(lire_signature)
            .ok_or_else(forme)?;
        let horodatage = lire_horodatage(horodatage_texte).ok_or_else(forme)?;

        // 3. Corps brut, borné. Le permis couvre la lecture et le calcul de la signature.
        let Ok(_permis) = self.lectures.try_acquire() else {
            return Err(refus(ErreurApi::TropDeRequetes { reessayer_dans: 1 }));
        };
        let corps = tokio::time::timeout(self.debits.delai_corps, lire_borne(corps, longueur))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| refus(ErreurApi::RequeteInvalide))?;

        // 4. Signature sur le corps brut (et empreinte du message, seulement si elle est valide).
        let secrets = Arc::clone(&self.secrets);
        let signes = [horodatage_texte, destinataire, spf, dkim, dmarc].map(str::to_owned);
        let (secret, empreinte, corps) = tokio::task::spawn_blocking(move || {
            let [horodatage, destinataire, spf, dkim, dmarc] = &signes;
            let signe = EnTetesSignes {
                horodatage,
                destinataire,
                spf,
                dkim,
                dmarc,
            };
            let secret = secrets.verifier(&signe, &corps, &signature);
            let empreinte: Option<[u8; 32]> = secret.map(|_| Sha256::digest(&corps).into());
            (secret, empreinte, corps)
        })
        .await
        .map_err(|_| refus(ErreurApi::Interne(CategorieErreur::Couche)))?;
        let (Some(secret), Some(empreinte)) = (secret, empreinte) else {
            return Err(refuser(RefusRelais::Signature));
        };

        // 5. Fenêtre d'horodatage, passé et futur : l'horloge du serveur seule fait foi.
        let fenetre = u64::try_from(self.debits.fenetre_horodatage.whole_seconds()).unwrap_or(0);
        let maintenant = self.horloge.maintenant().unix_timestamp();
        if maintenant.abs_diff(horodatage) > fenetre {
            return Err(refuser(RefusRelais::Horodatage));
        }

        // 6. Consignation : tout ce qui suit rend le même 202.
        let verdicts = [spf, dkim, dmarc];
        match self
            .enregistrer(source, secret, destinataire, verdicts, &empreinte, &corps)
            .await
        {
            Ok(()) => Ok(acceptee()),
            Err(e) => Err(echec(&e)),
        }
    }

    /// Compte la signature, applique le débit par source, lit le destinataire et les verdicts,
    /// puis consigne : **une seule transaction**. Aucun message n'est consigné si l'un des
    /// contrôles échoue (un compteur anonyme le dit).
    async fn enregistrer(
        &self,
        source: CleAdresse,
        secret: SecretUtilise,
        destinataire: &str,
        verdicts: [&str; 3],
        empreinte: &[u8; 32],
        corps: &[u8],
    ) -> Result<(), ErreurBase> {
        // `recu_le` : l'horloge du serveur, tronquée à la microseconde de PostgreSQL.
        let recu_le = micro(self.horloge.maintenant());
        let mut tx = ouvrir_transaction_courriel(&self.pool).await?;
        tx.compter(
            match secret {
                SecretUtilise::Courant => CodeCompteur::SecretCourant,
                SecretUtilise::Precedent => CodeCompteur::SecretPrecedent,
            },
            recu_le,
        )
        .await?;
        let verdicts = verdicts.map(VerdictRelais::depuis_nom);
        let jeton = jeton_du_destinataire(destinataire, &self.domaine);
        let refus = if self
            .limiteur_depots
            .verifier(source, Instant::now())
            .is_err()
        {
            Some(CodeCompteur::DebitSource)
        } else if jeton.is_none() {
            Some(CodeCompteur::DestinataireInvalide)
        } else if verdicts.iter().any(Option::is_none) {
            Some(CodeCompteur::VerdictInvalide)
        } else {
            None
        };
        if let Some(code) = refus {
            tx.compter(code, recu_le).await?;
            return tx.confirmer().await;
        }
        let (Some(jeton), [Some(spf), Some(dkim), Some(dmarc)]) = (jeton, verdicts) else {
            // Inatteignable : les contrôles précédents l'ont écarté. Rien n'est consigné.
            return tx.confirmer().await;
        };
        tx.consigner(&NouvelleAttente {
            recu_le,
            expire_le: recu_le + self.reglages.vie,
            jeton_hache: jeton.empreinte().octets(),
            spf,
            dkim,
            dmarc,
            empreinte,
            corps,
        })
        .await?;
        tx.confirmer().await
    }
}

/// Erreur d'instance ou de base : jamais absorbée (un refus de droit, une configuration ou un
/// audit refusés ne deviennent pas un 202). Le code, d'une liste fermée, va au journal ; une
/// panne **passagère** rend 503 pour que le relais réessaie.
fn echec(e: &ErreurBase) -> Refus {
    let echec = depuis_base(e);
    tracing::error!(
        target: journal::CIBLE,
        erreur = echec.code(),
        "webhook du courriel : consignation impossible"
    );
    match echec {
        Echec::Transitoire(_) => refus(pour_statut(StatusCode::SERVICE_UNAVAILABLE)),
        Echec::Fatale(_) => refus(ErreurApi::Interne(CategorieErreur::Base)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_destinataire_est_un_jeton_du_domaine_de_l_instance() {
        let jeton = JetonDepot::tirer().unwrap();
        let bon = format!("{}@depot.exemple.invalid", jeton.partie_locale());
        assert!(jeton_du_destinataire(&bon, "depot.exemple.invalid").is_some());
        // Casse d'un relais : normalisée.
        assert!(jeton_du_destinataire(&bon.to_uppercase(), "depot.exemple.invalid").is_some());
        for mauvais in [
            bon.replace("depot.exemple", "autre.exemple"),
            format!("{}+x@depot.exemple.invalid", jeton.partie_locale()),
            "court@depot.exemple.invalid".to_owned(),
            jeton.partie_locale(),
            String::new(),
            format!("{}@technique.invalid", jeton.partie_locale()),
        ] {
            assert!(
                jeton_du_destinataire(&mauvais, "depot.exemple.invalid").is_none(),
                "{mauvais}"
            );
        }
    }

    #[tokio::test]
    async fn le_corps_est_lu_exactement_a_la_longueur_annoncee() {
        let lire = |donnees: &'static [u8], longueur| lire_borne(Body::from(donnees), longueur);
        assert_eq!(lire(b"abcdef", 6).await.as_deref(), Some(&b"abcdef"[..]));
        assert_eq!(lire(b"abcdef", 5).await, None);
        assert_eq!(lire(b"abcdef", 7).await, None);
        assert_eq!(lire(b"", 1).await, None);
    }
}
