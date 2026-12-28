//! Route du webhook du dépôt par courriel (L4, PR 14b-2b-2 ; ADR 0044 amendements du 2026-12-23
//! points 3 à 5 et 9, du 2026-12-24 point 1 et du 2026-12-27 ; menaces F10.1, F10.3, F10.4,
//! F3.4, F3.5). Route **publique, sans session** : l'appelant est le **relais**, authentifié par
//! la signature HMAC de la requête (module [`super::signature`]), jamais par un compte.
//!
//! Ordre des contrôles (chacun avant le suivant, aucun ne dépend de l'adresse) :
//! 0. **liste des adresses du relais** (obligatoire pour monter la route, sauf abandon explicite) : une source hors liste reçoit un
//!    403 uniforme, avant même le débit ; ce 403 est celui que l'API rend à toute mutation sans
//!    en-têtes anti-CSRF, donc à un `POST` sur ce chemin quand la route est absente ;
//! 1. débit **par source** (adresse du relais, `limites`) avant toute lecture : 429 ;
//! 2. **forme** : `Transfer-Encoding` présent ou `Content-Length` absent ou dupliqué : 411 ;
//!    `Content-Length` supérieur à la taille maximale : **413 sans lire le corps** ; chacun des
//!    cinq `X-Sigma-*` signés et la signature présents **une seule fois** et bien formés, sinon
//!    401 ;
//! 3. lecture du corps brut, **exactement** `Content-Length` octets, jamais plus (flux borné,
//!    **places de lecture** limitées au total et **par source**, délai total, silence maximal
//!    entre deux morceaux et débit minimal : un corps « au goutte-à-goutte » est abandonné) ;
//! 4. **signature** sur le corps brut, contre tous les secrets actifs, temps constant : 401 ;
//! 5. **fenêtre d'horodatage** (passé et futur) : 401 ;
//! 6. **débit des messages par source** : au-delà, **429** (le relais garde le message et
//!    réessaie : rien n'est perdu) ; ce contrôle suit la signature et ne consulte pas l'adresse,
//!    il n'apprend donc rien sur elle ;
//! 7. **seulement alors** : lecture de l'adresse (forme, domaine de l'instance), des verdicts
//!    (liste fermée), puis **consignation** du message brut dans `courriel_attente` ; le webhook
//!    **ne cherche pas l'adresse** (le travailleur le fait).
//!
//! Tout ce qui suit le débit des messages rend **le même 202** (statut, en-têtes, corps vides) :
//! adresse inconnue, révoquée ou valide, rejeu, destinataire ou verdict invalide, plafond de la
//! file, plafond du jeton. Aucun message n'est envoyé (ni réponse, ni accusé, ni rebond).
//! `recu_le` est l'**horloge du serveur** : jamais l'en-tête `Date:` du message ni une valeur
//! fournie par le relais.
//!
//! **Limite de temps** : la réponse ne dépend pas de l'adresse (elle n'est pas consultée), mais
//! sa durée varie un peu avec le chemin de consignation (une ligne insérée, un rejeu, un plafond
//! refusé par la base) : de l'ordre de la milliseconde, et ces cas ne distinguent **pas** une
//! adresse vivante d'une inconnue (le jeton présenté est consigné tel quel). Aucune égalisation
//! n'est tentée au-delà.
//!
//! Rien du message, des en-têtes ni de l'adresse n'est journalisé ni écrit à l'audit : seuls des
//! codes d'une liste fermée sortent d'ici (F2.11).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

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
use tokio::sync::{Semaphore, SemaphorePermit};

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
use crate::serveur::limites::{
    CleAdresse, LimiteurDebit, ReglageDebit, adresse_client_stricte, ip_client_stricte,
};
use crate::serveur::reseaux::ListeReseaux;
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
    /// Mandataires de confiance (`SIGMA_MANDATAIRES_CONFIANCE`) : si la liste n'est pas vide,
    /// l'en-tête ci-dessus n'est cru que d'un pair de la liste.
    pub mandataires_confiance: ListeReseaux,
    /// Adresses du relais (`SIGMA_COURRIEL_ADRESSES_RELAIS`) : si la liste n'est pas vide, toute
    /// autre source reçoit un 403 uniforme à l'étape 0. Vide : non configurée.
    pub adresses_relais: ListeReseaux,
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
    mandataires_confiance: ListeReseaux,
    adresses_relais: ListeReseaux,
    limiteur_requetes: LimiteurDebit<CleAdresse>,
    limiteur_depots: LimiteurDebit<CleAdresse>,
    lectures: Semaphore,
    /// Lectures de corps en cours, par source (une entrée tant qu'une lecture est en cours).
    lectures_par_source: Mutex<HashMap<CleAdresse, usize>>,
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
            mandataires_confiance: c.mandataires_confiance,
            adresses_relais: c.adresses_relais,
            lectures_par_source: Mutex::new(HashMap::new()),
        })
    }

    /// Réserve une place de lecture : une place globale **et** une place de la source. `None` :
    /// toutes prises (429). Libérée à la destruction de [`Place`].
    fn prendre_place(&self, source: CleAdresse) -> Option<Place<'_>> {
        let globale = self.lectures.try_acquire().ok()?;
        let mut par_source = self
            .lectures_par_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let n = par_source.entry(source).or_insert(0);
        if *n >= self.debits.lectures_par_source {
            // Entrée créée à vide par `or_insert` : retirée (borne la taille de la table).
            if *n == 0 {
                par_source.remove(&source);
            }
            return None;
        }
        *n += 1;
        Some(Place {
            webhook: self,
            source,
            _globale: globale,
        })
    }
}

/// Une place de lecture de corps ; rendue (globale et de la source) à la destruction.
struct Place<'a> {
    webhook: &'a Webhook,
    source: CleAdresse,
    _globale: SemaphorePermit<'a>,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut par_source = self
            .webhook
            .lectures_par_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = par_source.get_mut(&self.source) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                par_source.remove(&self.source);
            }
        }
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

/// Marge de traitement après la lecture du corps (signature, transaction) : le délai total d'une
/// requête est celui du corps plus cette marge ; au-delà, 503 et la transaction est annulée.
const MARGE_TRAITEMENT: Duration = Duration::from_secs(30);

async fn recevoir(State(webhook): State<Arc<Webhook>>, requete: Request) -> Response {
    let delai = webhook.debits.delai_corps + MARGE_TRAITEMENT;
    match tokio::time::timeout(delai, webhook.traiter(requete)).await {
        Ok(Ok(reponse)) => reponse,
        Ok(Err(refus)) => *refus.0,
        Err(_) => ErreurApi::DelaiDepasse.into_response(),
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
/// et la capacité finale ne dépasse jamais `longueur`. Un silence de plus de `attente` entre deux
/// morceaux abandonne la lecture ; une fois `attente` écoulée, le débit moyen doit atteindre
/// `debit_min` octets par seconde tant que le corps n'est pas complet (un envoi au goutte-à-goutte
/// ne garde pas une place de lecture).
async fn lire_borne(
    mut corps: Body,
    longueur: usize,
    attente: Duration,
    debit_min: u64,
) -> Option<Vec<u8>> {
    let debut = tokio::time::Instant::now();
    let mut lu: Vec<u8> = Vec::new();
    while let Some(trame) = tokio::time::timeout(attente, corps.frame()).await.ok()? {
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
        if lu.len() < longueur
            && let Some(ecoule) = debut.elapsed().checked_sub(attente)
        {
            let exige = u64::try_from(ecoule.as_millis())
                .unwrap_or(u64::MAX)
                .saturating_mul(debit_min)
                / 1000;
            if u64::try_from(lu.len()).ok()? < exige {
                return None;
            }
        }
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
        // 0. Liste des adresses du relais (vide seulement par abandon explicite) : une autre source
        // est refusée avant tout.
        let en_tete = self.en_tete_adresse_client.as_ref();
        if !self.adresses_relais.est_vide()
            && !ip_client_stricte(&requete, en_tete, &self.mandataires_confiance)
                .is_some_and(|ip| self.adresses_relais.contient(ip))
        {
            return Err(refus(ErreurApi::Interdit));
        }
        // 1. Débit par source, avant toute autre étape.
        let source = adresse_client_stricte(&requete, en_tete, &self.mandataires_confiance);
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

        // 3. Corps brut, borné. La place couvre la lecture et le calcul de la signature.
        let Some(_place) = self.prendre_place(source) else {
            return Err(refus(ErreurApi::TropDeRequetes { reessayer_dans: 1 }));
        };
        let corps = tokio::time::timeout(
            self.debits.delai_corps,
            lire_borne(
                corps,
                longueur,
                self.debits.attente_trame,
                self.debits.debit_corps_min,
            ),
        )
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

        // 6. Débit des messages de la source : 429 (le relais garde le message et réessaie). Le
        // contrôle suit la signature et ne consulte pas l'adresse : aucune information sur elle.
        if let Err(reessayer_dans) = self.limiteur_depots.verifier(source, Instant::now()) {
            return match self.compter_debit(secret).await {
                Ok(()) => Err(refus(ErreurApi::TropDeRequetes { reessayer_dans })),
                Err(e) => Err(echec(&e)),
            };
        }

        // 7. Consignation : tout ce qui suit rend le même 202.
        let verdicts = [spf, dkim, dmarc];
        match self
            .enregistrer(secret, destinataire, verdicts, &empreinte, &corps)
            .await
        {
            Ok(()) => Ok(acceptee()),
            Err(e) => Err(echec(&e)),
        }
    }

    /// Compte la signature et le débit dépassé : deux lignes de compteurs, aucun message.
    async fn compter_debit(&self, secret: SecretUtilise) -> Result<(), ErreurBase> {
        let maintenant = micro(self.horloge.maintenant());
        let mut tx = ouvrir_transaction_courriel(&self.pool).await?;
        tx.compter(code_secret(secret), maintenant).await?;
        tx.compter(CodeCompteur::DebitSource, maintenant).await?;
        tx.confirmer().await
    }

    /// Lit le destinataire et les verdicts, puis consigne : **une seule transaction**. Aucun
    /// message n'est consigné si l'un des contrôles échoue (un compteur anonyme le dit). Les
    /// compteurs sont écrits **en dernier**, juste avant la validation : leur ligne est verrouillée
    /// jusqu'à la fin de la transaction, et ne doit pas retenir les autres consignations pendant
    /// l'écriture d'un corps de plusieurs dizaines de Mio.
    async fn enregistrer(
        &self,
        secret: SecretUtilise,
        destinataire: &str,
        verdicts: [&str; 3],
        empreinte: &[u8; 32],
        corps: &[u8],
    ) -> Result<(), ErreurBase> {
        // `recu_le` : l'horloge du serveur, tronquée à la microseconde de PostgreSQL.
        let recu_le = micro(self.horloge.maintenant());
        let verdicts = verdicts.map(VerdictRelais::depuis_nom);
        let jeton = jeton_du_destinataire(destinataire, &self.domaine);
        let mut tx = ouvrir_transaction_courriel(&self.pool).await?;
        if let (Some(jeton), [Some(spf), Some(dkim), Some(dmarc)]) = (&jeton, verdicts) {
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
        } else {
            let code = if jeton.is_none() {
                CodeCompteur::DestinataireInvalide
            } else {
                CodeCompteur::VerdictInvalide
            };
            tx.compter(code, recu_le).await?;
        }
        tx.compter(code_secret(secret), recu_le).await?;
        tx.confirmer().await
    }
}

fn code_secret(secret: SecretUtilise) -> CodeCompteur {
    match secret {
        SecretUtilise::Courant => CodeCompteur::SecretCourant,
        SecretUtilise::Precedent => CodeCompteur::SecretPrecedent,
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

    const ATTENTE: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn le_corps_est_lu_exactement_a_la_longueur_annoncee() {
        let lire = |donnees: &'static [u8], longueur| {
            lire_borne(Body::from(donnees), longueur, ATTENTE, 1024)
        };
        assert_eq!(lire(b"abcdef", 6).await.as_deref(), Some(&b"abcdef"[..]));
        assert_eq!(lire(b"abcdef", 5).await, None);
        assert_eq!(lire(b"abcdef", 7).await, None);
        assert_eq!(lire(b"", 1).await, None);
    }

    /// Corps qui livre un premier morceau d'un coup, puis `gouttes` octets, un toutes les `pause`.
    struct Goutte {
        initial: Option<Bytes>,
        pause: Duration,
        gouttes: usize,
        dormir: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    }

    impl Goutte {
        fn nouveau(initial: &'static [u8], pause: Duration, gouttes: usize) -> Body {
            Body::new(Self {
                initial: Some(Bytes::from_static(initial)),
                pause,
                gouttes,
                dormir: None,
            })
        }
    }

    impl hyper::body::Body for Goutte {
        type Data = Bytes;
        type Error = std::convert::Infallible;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, Self::Error>>> {
            use std::task::Poll;
            if let Some(initial) = self.initial.take() {
                return Poll::Ready(Some(Ok(hyper::body::Frame::data(initial))));
            }
            if self.gouttes == 0 {
                return Poll::Ready(None);
            }
            let pause = self.pause;
            let dormir = self
                .dormir
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(pause)));
            match dormir.as_mut().poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(()) => {
                    self.dormir = None;
                    self.gouttes -= 1;
                    Poll::Ready(Some(Ok(hyper::body::Frame::data(Bytes::from_static(b"x")))))
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn un_corps_qui_se_tait_est_abandonne() {
        // Aucun octet pendant plus que l'attente : abandon, sans attendre le délai total.
        let corps = Goutte::nouveau(b"a", Duration::from_secs(3600), 1);
        assert_eq!(lire_borne(corps, 1000, ATTENTE, 1024).await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn un_corps_au_goutte_a_goutte_est_abandonne_un_corps_assez_rapide_passe() {
        // Un octet par seconde, bien dans le silence admis, mais très en dessous du débit minimal :
        // abandonné peu après l'attente (au lieu d'occuper la place jusqu'au délai total).
        let debut = tokio::time::Instant::now();
        let lent = Goutte::nouveau(b"a", Duration::from_secs(1), 100_000);
        assert_eq!(lire_borne(lent, 10_000_000, ATTENTE, 1024).await, None);
        assert!(
            debut.elapsed() < Duration::from_secs(12),
            "{:?}",
            debut.elapsed()
        );
        // Même cadence, mais le corps annoncé est complet avant la fin de l'attente : accepté.
        let court = Goutte::nouveau(b"a", Duration::from_secs(1), 3);
        assert_eq!(
            lire_borne(court, 4, ATTENTE, 1024).await,
            Some(b"axxx".to_vec())
        );
    }

    /// Le délai total borne tout le traitement : une base qui ne répond pas ne garde pas la
    /// requête (ni sa place) indéfiniment. Temps simulé : le pool (lazy, vers un port fermé)
    /// réessaie sa connexion sans fin (`acquire_timeout` d'un jour), seul le délai total y met fin.
    #[tokio::test(start_paused = true)]
    async fn un_traitement_qui_ne_finit_pas_est_borne_par_le_delai_total() {
        use super::super::signature::SecretRelais;
        use crate::serveur::session::HorlogeSysteme;
        use std::fmt::Write as _;

        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_hours(24))
            .connect_lazy("postgres://sigma_courriel@127.0.0.1:1/absente")
            .unwrap();
        let secrets = Arc::new(
            SecretsRelais::new(SecretRelais::depuis_octets(vec![9; 32]).unwrap(), None).unwrap(),
        );
        let debits = ReglagesWebhook::default();
        let webhook = Webhook::nouveau(Composants {
            pool,
            horloge: Arc::new(HorlogeSysteme),
            reglages: ReglagesReception::pour(20 * 1024 * 1024),
            webhook: debits,
            secrets: Arc::clone(&secrets),
            domaine: "depot.exemple.invalid".to_owned(),
            en_tete_adresse_client: None,
            mandataires_confiance: ListeReseaux::default(),
            adresses_relais: ListeReseaux::default(),
        });
        let corps = b"From: a@exemple.invalid\r\n\r\nbonjour\r\n";
        let horodatage = HorlogeSysteme.maintenant().unix_timestamp().to_string();
        let signe = EnTetesSignes {
            horodatage: &horodatage,
            destinataire: "x@depot.exemple.invalid",
            spf: "pass",
            dkim: "pass",
            dmarc: "pass",
        };
        let mut signature = String::from("v1=");
        for o in secrets.signer(&signe, corps) {
            let _ = write!(signature, "{o:02x}");
        }
        let requete = Request::post(CHEMIN)
            .header("x-sigma-horodatage", &horodatage)
            .header("x-sigma-destinataire", "x@depot.exemple.invalid")
            .header("x-sigma-spf", "pass")
            .header("x-sigma-dkim", "pass")
            .header("x-sigma-dmarc", "pass")
            .header("x-sigma-signature", signature)
            .header("content-length", corps.len())
            .body(Body::from(corps.to_vec()))
            .unwrap();
        let debut = tokio::time::Instant::now();
        let reponse = recevoir(State(webhook), requete).await;
        assert_eq!(
            reponse.status(),
            ErreurApi::DelaiDepasse.into_response().status()
        );
        assert_eq!(debut.elapsed(), debits.delai_corps + MARGE_TRAITEMENT);
    }
}
