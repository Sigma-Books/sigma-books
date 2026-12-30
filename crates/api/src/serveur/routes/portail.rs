//! Routes du portail client (L4, PR 13a ; ADR 0042 ; spec §19 et §20) : dépôt idempotent d'une
//! pièce par le client, liste de **ses** pièces avec leur suivi.
//!
//! Ce que le client ne voit jamais : une écriture, un brouillon, une pièce du cabinet ou du
//! courriel, le dossier d'un autre client, le motif interne d'un écart. Ses routes
//! s'exécutent sur le pool du rôle `sigma_portail` ([`crate::base::portail`]), qui n'a aucun droit
//! de lecture sur ces tables ; la décision (rôle `client`, affectation relue à chaque requête,
//! action Cedar) est prise par le pipeline ([`Portee::Portail`]) et tout refus est un 404
//! uniforme.
//!
//! Le dépôt passe par le même chemin que celui du cabinet jusqu'au stockage (signature du
//! contenu, empreinte recalculée, objet WORM sous rétention du paquet du pays), puis par le même
//! bac à sable (tâche `analyse`, ADR 0035) : le client ne choisit ni le type ni l'analyse.
//! Seuls les formats analysables (PDF, JPEG, PNG) sont admis ici ; le dépôt d'un fichier de
//! données (CSV) est le cas d'usage `DeposerFichierDonnees` (PR 13b).
//!
//! # Idempotence
//! Le client tire une clé (UUID) par fichier (`cle=`) et la rejoue jusqu'au succès : la même
//! clé, pour le même contenu, rend la même pièce sans rien écrire de plus (menace F1.27). Une clé
//! est liée au client et au dossier, pas à la session (la file d'envoi hors ligne reprend après
//! une nouvelle connexion) ; elle expire après la vie réglée par l'instance
//! (`SIGMA_PORTAIL_CLE_VIE_JOURS`) ; un autre contenu sous la même clé est refusé (409).
//!
//! Limites : taille de la pièce (celle du portail, au plus celle des pièces), nombre de dépôts
//! par client et par heure, par dossier et par jour (réglages d'instance, 429 au-delà).

use std::time::Duration;

use authz::Action;
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use integrite::Empreinte;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::pieces::{maintenant, nom_origine, parametres, stocker_objet, valeur};
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::demandes_client::{
    DemandeDuClient, demande_ouverte_du_client, demandes_ouvertes_du_client,
};
use crate::base::organisation::lire_dossier;
use crate::base::portail::{
    Depot, NouveauDepot, PieceSuivie, compter_depots, depot_par_cle, depots_de_meme_empreinte,
    essayer_verrou_depots, inserer_depot, lister_depots, recevoir_piece,
};
use crate::base::reponses_client::{
    NouvelleReponse, PieceJointe, ReponseArchivee, empreinte_entree, essayer_verrou_debit_client,
    essayer_verrou_reponses, inserer_reponse, lier_pieces_jointes, nombre_reponses,
    pieces_citables, reponse_par_cle, reponses_du_client_depuis,
};
use crate::pieces::base::{NouvellePiece, inserer_piece};
use crate::pieces::interne;
use crate::pieces::reponse_client::{
    Contenu, JUSTIFICATION_MAX, Mouvement, PIECES_PAR_MOUVEMENT_MAX, PieceCitee, ReponseClient,
    TEXTE_QUESTION_MAX,
};
use crate::pieces::{Nature, Pieces, SourcePiece, TypePiece};
use crate::serveur::audit::Trace;
use crate::serveur::config::{Environnement, ErreurConfiguration};
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit};
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Dépôt d'une pièce par le client (corps : le fichier).
    Deposer,
    /// Ses pièces et leur suivi, paginées.
    Lister,
    /// Les demandes ouvertes du cabinet qui lui sont adressées (PR 13b-1).
    Demandes,
    /// Sa réponse à l'une d'elles, en texte (PR 13b-2).
    Repondre,
}

/// Tranche du module (aucun champ de journal propre).
pub const MODULE: Module = Module {
    nom: "portail",
    routes: ROUTES,
    champs_journal: &[],
};

/// Routes du module. Les deux sont décidées sur le dossier du chemin par une action du client
/// (`roles/portail.cedar`) ; le cabinet n'a aucune de ces actions.
pub const ROUTES: &[Route] = &[
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/pieces",
        action: ActionRoute::Cabinet(Action::DeposerPiece),
        portee: Portee::Portail,
        cas_usage: CasUsage::Portail(Cas::Deposer),
    },
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/pieces",
        action: ActionRoute::Cabinet(Action::ConsulterSesPieces),
        portee: Portee::Portail,
        cas_usage: CasUsage::Portail(Cas::Lister),
    },
    // Demandes du cabinet adressées au client (PR 13b-1) : lire est le préalable de « répondre aux
    // demandes » (spec §20), donc `RepondreDemande` ; la réponse est la route suivante (PR 13b-2).
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/demandes",
        action: ActionRoute::Cabinet(Action::RepondreDemande),
        portee: Portee::Portail,
        cas_usage: CasUsage::Portail(Cas::Demandes),
    },
    // Réponse du client à une demande (PR 13b-2) : archive `reponse-client-v1`, ajout seul.
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/portail/demandes/{demande_client}/reponses",
        action: ActionRoute::Cabinet(Action::RepondreDemande),
        portee: Portee::Portail,
        cas_usage: CasUsage::Portail(Cas::Repondre),
    },
];

// --- Réglages d'instance -----------------------------------------------------------------------

/// Réglages du portail (jamais propres à un pays).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReglagesPortail {
    /// Taille maximale d'une pièce déposée par un client, en octets (au plus celle des pièces).
    pub taille_max: usize,
    /// Vie d'une clé d'idempotence.
    pub cle_vie: Duration,
    /// Dépôts par client et par heure.
    pub depots_heure_max: i64,
    /// Dépôts par client et par jour (inférieur au plafond du dossier : un seul client ne le
    /// consomme pas à lui seul).
    pub depots_client_jour_max: i64,
    /// Dépôts par dossier et par jour (tous clients du dossier).
    pub depots_dossier_jour_max: i64,
    /// Lignes « à justifier » d'une demande au client (PR 13b-1).
    pub demande_lignes_max: usize,
    /// Demandes non closes au client, par dossier (PR 13b-1, menace F3.4).
    pub demandes_ouvertes_max: i64,
    /// Réponses du client à une même demande (PR 13b-2, menace F3.4).
    pub reponses_max: i64,
    /// Réponses d'un client par dossier sur **24 h glissantes** (PR 13b-2, menace F3.4), toutes
    /// demandes confondues ; comptage sous un verrou par client (exact, sans dépassement).
    pub reponses_client_jour_max: i64,
    /// Pièces déjà déposées que le client cite dans **une** réponse (PR 13b-2b-2, menace F3.4) :
    /// borne la taille de la réponse et le nombre de contrôles ; les fichiers eux-mêmes sont bornés
    /// par les débits du dépôt.
    pub reponse_pieces_max: usize,
}

impl Default for ReglagesPortail {
    /// Valeurs d'amorçage de l'ADR 0042 : 10 Mio, clé valable 7 jours, 60 dépôts par heure et par
    /// client, 200 par jour et par client, 500 par jour et par dossier. Choix Sigma, ajustables par l'instance.
    fn default() -> Self {
        Self {
            taille_max: 10 * 1024 * 1024,
            cle_vie: Duration::from_hours(168),
            depots_heure_max: 60,
            depots_client_jour_max: 200,
            depots_dossier_jour_max: 500,
            demande_lignes_max: 200,
            demandes_ouvertes_max: 100,
            reponses_max: 20,
            reponses_client_jour_max: 200,
            reponse_pieces_max: 50,
        }
    }
}

/// URL de la base du rôle `sigma_portail` : contient un mot de passe, jamais affichée.
#[derive(Clone, PartialEq, Eq)]
pub struct UrlBasePortail(String);

impl UrlBasePortail {
    /// L'URL, pour ouvrir le pool.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for UrlBasePortail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UrlBasePortail(..)")
    }
}

/// Lit les réglages du portail et l'URL du rôle `sigma_portail`. Variables facultatives :
/// `SIGMA_URL_BASE_PORTAIL` (absente : portail inactif, ses routes répondent 404),
/// `SIGMA_PORTAIL_TAILLE_MAX_OCTETS` (1 à 104 857 600), `SIGMA_PORTAIL_CLE_VIE_JOURS` (1 à 90),
/// `SIGMA_PORTAIL_DEPOTS_HEURE_MAX` (1 à 10 000), `SIGMA_PORTAIL_DEPOTS_CLIENT_JOUR_MAX`,
/// `SIGMA_PORTAIL_DEPOTS_DOSSIER_JOUR_MAX`
/// (1 à 100 000), `SIGMA_PORTAIL_DEMANDE_LIGNES_MAX` (1 à 1 000) et
/// `SIGMA_PORTAIL_DEMANDES_OUVERTES_MAX` (1 à 10 000 ; demandes au client, PR 13b-1) et
/// `SIGMA_PORTAIL_REPONSES_MAX` (1 à 1 000 ; réponses à une même demande, PR 13b-2) et
/// `SIGMA_PORTAIL_REPONSES_CLIENT_JOUR_MAX` (1 à 100 000 ; réponses d'un client par dossier sur 24 h
/// glissantes) et `SIGMA_PORTAIL_REPONSE_PIECES_MAX` (1 à 2 000 ; pièces citées dans une réponse,
/// PR 13b-2b-2). Les durées de session sont lues avec celles du cabinet
/// ([`crate::serveur::session::configurer`]).
///
/// # Errors
/// [`ErreurConfiguration::Invalide`] si une valeur est hors bornes ou illisible.
pub fn configurer(
    env: &Environnement<'_>,
    r: &mut ReglagesPortail,
) -> Result<Option<UrlBasePortail>, ErreurConfiguration> {
    fn entier(
        env: &Environnement<'_>,
        nom: &'static str,
        bornes: std::ops::RangeInclusive<i64>,
    ) -> Result<Option<i64>, ErreurConfiguration> {
        env.facultative(nom)
            .map(|v| {
                v.trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|n| bornes.contains(n))
                    .ok_or(ErreurConfiguration::Invalide(nom))
            })
            .transpose()
    }
    const TAILLE: &str = "SIGMA_PORTAIL_TAILLE_MAX_OCTETS";
    if let Some(n) = entier(env, TAILLE, 1..=104_857_600)? {
        r.taille_max = usize::try_from(n).map_err(|_| ErreurConfiguration::Invalide(TAILLE))?;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_CLE_VIE_JOURS", 1..=90)? {
        r.cle_vie = Duration::from_hours(u64::try_from(n).unwrap_or(1) * 24);
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_DEPOTS_HEURE_MAX", 1..=10_000)? {
        r.depots_heure_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_DEPOTS_CLIENT_JOUR_MAX", 1..=100_000)? {
        r.depots_client_jour_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_DEPOTS_DOSSIER_JOUR_MAX", 1..=100_000)? {
        r.depots_dossier_jour_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_DEMANDE_LIGNES_MAX", 1..=1_000)? {
        r.demande_lignes_max = usize::try_from(n).unwrap_or(200);
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_DEMANDES_OUVERTES_MAX", 1..=10_000)? {
        r.demandes_ouvertes_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_REPONSES_MAX", 1..=1_000)? {
        r.reponses_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_REPONSES_CLIENT_JOUR_MAX", 1..=100_000)? {
        r.reponses_client_jour_max = n;
    }
    if let Some(n) = entier(env, "SIGMA_PORTAIL_REPONSE_PIECES_MAX", 1..=2_000)? {
        r.reponse_pieces_max = usize::try_from(n).unwrap_or(50);
    }
    // La lecture du cabinet (`GET .../reponses`) relit les pièces citées de **toutes** les réponses
    // d'une demande, en une requête : leur nombre total est donc borné par l'instance.
    let total = i64::try_from(r.reponse_pieces_max)
        .unwrap_or(i64::MAX)
        .saturating_mul(r.reponses_max);
    if total > PIECES_CITEES_PAR_DEMANDE_MAX {
        return Err(ErreurConfiguration::Invalide(
            "SIGMA_PORTAIL_REPONSE_PIECES_MAX x SIGMA_PORTAIL_REPONSES_MAX",
        ));
    }
    Ok(env
        .facultative("SIGMA_URL_BASE_PORTAIL")
        .map(|u| UrlBasePortail(u.trim().to_owned())))
}

/// Plafond dur du corps d'une réponse, quel que soit `SIGMA_PORTAIL_DEMANDE_LIGNES_MAX` (1 000 au
/// plus : 3 068 224 octets par la formule ci-dessous, sous ce plafond).
pub const CORPS_REPONSE_PLAFOND: usize = 4 * 1024 * 1024;

/// Pièces citées au plus par l'ensemble des réponses d'une demande (`reponses_max` x
/// `reponse_pieces_max`) : validé au démarrage, il borne la lecture du cabinet (une requête).
const PIECES_CITEES_PAR_DEMANDE_MAX: i64 = 10_000;

/// Octets d'une pièce citée dans le corps d'une réponse, avec sa structure (arrondi de 62).
const PIECE_CITEE_JSON: usize = 64;

/// Taille maximale du corps d'une réponse, calculée sur le plafond de lignes d'une demande
/// (`SIGMA_PORTAIL_DEMANDE_LIGNES_MAX`) : une réponse complète porte une justification par ligne.
/// Par ligne : `JUSTIFICATION_MAX` octets de texte **triplés** (les clients qui échappent le non
/// ASCII, comme `json.dumps` de Python par défaut, écrivent `\u00e9` : 6 octets pour un caractère
/// de 2 octets ; un caractère de 3 octets fait aussi 6 octets, un de 4 octets deux fois 6 : au plus
/// trois fois la taille UTF-8 ; les guillemets et sauts de ligne échappés n'en font que le double),
/// plus 64 octets de structure (`{"rang":65535,"texte":""},`) ; plus 1 Kio pour la clé et le reste ;
/// plus [`PIECE_CITEE_JSON`] octets par pièce citable (`SIGMA_PORTAIL_REPONSE_PIECES_MAX`, 50 par
/// défaut : `{"rang":65535,"piece":"<uuid>"},` fait 62 octets). À 200 lignes et 50 pièces :
/// 200 x (3 000 + 64) + 1 024 + 50 x 64 = 617 024 octets (environ 600 Kio). Un texte plus dense
/// en échappements (caractères de contrôle écrits `\u0007`, six fois leur taille, que
/// l'assainissement supprime de toute façon) est refusé (413) : le client le raccourcit. Jamais
/// moins que le corps d'une question (3 x `TEXTE_QUESTION_MAX` + 1 Kio) ; jamais plus que
/// [`CORPS_REPONSE_PLAFOND`]. La limite des autres routes reste celle du serveur (64 Kio).
#[must_use]
pub fn corps_reponse_max(reglages: &ReglagesPortail) -> usize {
    reglages
        .demande_lignes_max
        .saturating_mul(3 * JUSTIFICATION_MAX + 64)
        .saturating_add(1024)
        .saturating_add(reglages.reponse_pieces_max.saturating_mul(PIECE_CITEE_JSON))
        .clamp(3 * TEXTE_QUESTION_MAX + 1024, CORPS_REPONSE_PLAFOND)
}

/// Limites propres d'une route : le dépôt reçoit une pièce entière, bornée pendant la réception
/// du flux par la taille du portail (au plus celle des pièces).
#[must_use]
pub(crate) fn limites(
    cas: Cas,
    pieces: Option<&Pieces>,
    reglages: &ReglagesPortail,
    delai: Duration,
) -> Option<(usize, Duration)> {
    match (cas, pieces) {
        (Cas::Repondre, _) => Some((corps_reponse_max(reglages), delai)),
        (Cas::Deposer, Some(p)) => Some((
            reglages.taille_max.min(p.reglages().taille_max),
            p.reglages().delai_depot,
        )),
        _ => None,
    }
}

// --- Exécution ---------------------------------------------------------------------------------

/// Exécute un cas d'usage du module dans la transaction du pipeline (pool du portail).
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_du_chemin(tx, garde).await?;
    match cas {
        Cas::Deposer => deposer(tx, &dossier, requete).await,
        Cas::Lister => lister(tx, requete).await,
        Cas::Demandes => demandes(tx, requete).await,
        Cas::Repondre => repondre(tx, &dossier, requete).await,
    }
}

/// Le dossier du chemin, relu : le pipeline a déjà décidé (client affecté, action autorisée).
async fn dossier_du_chemin(
    tx: &mut TransactionTenant,
    garde: &Garde,
) -> Result<DossierAutorise, ErreurApi> {
    let id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    let dossier = lire_dossier(tx, id).await?.ok_or(ErreurApi::Introuvable)?;
    garde.dossier_du_chemin(dossier)
}

// --- Vues --------------------------------------------------------------------------------------

/// Motif d'un refus tel que le client le voit : code (liste fermée) et texte court.
#[derive(Debug, Serialize)]
struct VueMotif {
    code: String,
    texte: Option<String>,
}

/// Une pièce du client et son sort : `en_cours`, `acceptee` ou `refusee`. Aucun lien vers une
/// écriture, aucun motif interne.
#[derive(Debug, Serialize)]
struct VueDepot {
    id: String,
    cle: String,
    #[serde(rename = "type")]
    type_contenu: String,
    taille: i64,
    empreinte: String,
    nom: Option<String>,
    deposee_le: String,
    statut: &'static str,
    motif: Option<VueMotif>,
}

fn hex(octets: &[u8]) -> String {
    use std::fmt::Write as _;
    octets.iter().fold(String::new(), |mut s, o| {
        let _ = write!(s, "{o:02x}");
        s
    })
}

impl VueDepot {
    fn new(depot: &Depot, statut: Option<&str>, motif: Option<VueMotif>) -> Self {
        Self {
            id: depot.piece.to_string(),
            cle: depot.cle.to_string(),
            type_contenu: depot.type_contenu.clone(),
            taille: depot.taille,
            empreinte: hex(&depot.empreinte),
            nom: depot.nom_origine.clone(),
            deposee_le: interne::instant(depot.deposee_le),
            statut: match statut {
                Some("acceptee") => "acceptee",
                Some("refusee") => "refusee",
                _ => "en_cours",
            },
            motif,
        }
    }

    fn suivie(p: &PieceSuivie) -> Self {
        let motif = p.motif_code.as_ref().map(|code| VueMotif {
            code: code.clone(),
            texte: p.motif_texte.clone(),
        });
        Self::new(&p.depot, p.statut.as_deref(), motif)
    }
}

#[derive(Debug, Serialize)]
struct VuePage {
    pieces: Vec<VueDepot>,
    /// Curseur de la page suivante (`apres=`), absent à la dernière page.
    suivant: Option<String>,
}

// --- Dépôt -------------------------------------------------------------------------------------

/// Pièce de la liste : taille d'une page par défaut et maximale.
const PAGE_PAR_DEFAUT: i64 = 50;
const PAGE_MAX: i64 = 100;

/// Dépôt idempotent. Paramètres : `cle` (UUID, obligatoire), `nom` (nom d'origine),
/// `empreinte` (SHA-256 hexadécimale annoncée, refus si elle diffère), `doublon=confirme`.
async fn deposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let pieces = requete
        .pieces
        .ok_or(ErreurApi::Interne(CategorieErreur::Stockage))?;
    // Sans analyse, un dépôt EXTERNE ne passerait par aucun bac à sable (ADR 0035) : refusé, 503,
    // avant toute lecture ou écriture (le client réessaie, sa file hors ligne reprend).
    if !pieces.analyse_active() {
        return Err(ErreurApi::DelaiDepasse);
    }
    let reglages = requete.portail;
    let lus = parametres(requete.parametres, &["cle", "nom", "empreinte", "doublon"])?;
    let cle = valeur(&lus, "cle")
        .and_then(|v| Uuid::try_parse(v).ok())
        .filter(|c| !c.is_nil())
        .ok_or(ErreurApi::RequeteInvalide)?;
    let nom = valeur(&lus, "nom").map(nom_origine).transpose()?;
    let confirme = match valeur(&lus, "doublon") {
        None => false,
        Some("confirme") => true,
        Some(_) => return Err(ErreurApi::RequeteInvalide),
    };
    let octets = requete.corps;
    if octets.is_empty() {
        return Err(ErreurApi::RequeteInvalide);
    }
    if octets.len() > reglages.taille_max.min(pieces.reglages().taille_max) {
        return Err(ErreurApi::CorpsTropGrand);
    }
    // Signature seule (ni l'extension du nom, ni le type annoncé) ; formats analysables.
    let type_piece = TypePiece::reconnaitre(octets)
        .filter(|t| matches!(t, TypePiece::Pdf | TypePiece::Jpeg | TypePiece::Png))
        .ok_or(ErreurApi::TypeNonAdmis)?;
    let empreinte = Empreinte::calculer(octets);
    if let Some(annoncee) = valeur(&lus, "empreinte") {
        let annoncee = Empreinte::parse(&annoncee.to_ascii_lowercase())
            .map_err(|_| ErreurApi::RequeteInvalide)?;
        if annoncee != empreinte {
            return Err(ErreurApi::RequeteInvalide);
        }
    }

    let depot = DepotRecu {
        cle,
        nom,
        confirme,
        octets,
        type_piece,
        empreinte,
    };
    inscrire_depot(tx, dossier, requete, pieces, depot).await
}

/// Dépôt contrôlé (paramètres, taille, signature, empreinte), prêt à être inscrit.
struct DepotRecu<'a> {
    cle: Uuid,
    nom: Option<String>,
    confirme: bool,
    octets: &'a [u8],
    type_piece: TypePiece,
    empreinte: Empreinte,
}

/// Rejeu, débits, doublon, puis écriture de l'objet, de la pièce, du registre et de la tâche.
async fn inscrire_depot(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    pieces: &Pieces,
    depot_recu: DepotRecu<'_>,
) -> Result<Resultat, ErreurApi> {
    let DepotRecu {
        cle,
        nom,
        confirme,
        octets,
        type_piece,
        empreinte,
    } = depot_recu;
    let reglages = requete.portail;
    // Rejeu d'abord, **sans verrou** : une lecture, qui ne retient aucune connexion en attente.
    // Il laisse une trace d'audit comme tout POST ; il est borné par le débit par utilisateur du
    // pipeline (pas de verrou, pas d'écriture autre que l'audit).
    let instant = maintenant();
    if let Some(r) = rejouer(tx, dossier, cle, empreinte, instant).await? {
        return Ok(r);
    }
    // Les dépôts d'un même dossier se sérialisent, **sans attente** : un dépôt en cours pour ce
    // dossier fait répondre 429 aussitôt (aucune connexion du pool, partagé entre cabinets, ne
    // dort sur un verrou pendant l'écriture de l'objet sous verrou). La concurrence est donc de
    // un dépôt par dossier.
    if !essayer_verrou_depots(tx).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    // Relecture sous verrou : un rejeu concurrent a pu s'inscrire entre-temps.
    if let Some(r) = rejouer(tx, dossier, cle, empreinte, instant).await? {
        return Ok(r);
    }
    limiter_debits(tx, reglages, instant).await?;
    let doublons = depots_de_meme_empreinte(tx, empreinte.octets().as_slice()).await?;
    if !doublons.is_empty() && !confirme {
        return Err(conflit(MotifConflit::DoublonPortail));
    }

    let registre = requete.registre_fiscal()?;
    let stocke =
        stocker_objet(tx, dossier, pieces, registre, octets, empreinte, type_piece).await?;
    let taille = u64::try_from(octets.len()).map_err(|_| ErreurApi::CorpsTropGrand)?;
    let id = Uuid::new_v4();
    let nouvelle = NouvellePiece {
        id,
        nature: Nature::Externe,
        type_piece,
        taille,
        empreinte,
        nom_origine: nom.clone(),
        cle: stocke.cle,
        version: stocke.version,
        retenue_jusqu_au: stocke.retenue,
        deposee_le: stocke.instant,
        source: SourcePiece::Portail,
    };
    inserer_piece(tx, &nouvelle).await?;
    let duree = time::Duration::try_from(reglages.cle_vie)
        .map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
    let expire_le = stocke.instant + duree;
    let depot = NouveauDepot {
        piece: id,
        cle,
        empreinte: empreinte.octets().as_slice(),
        type_contenu: type_piece.mime(),
        taille: i64::try_from(taille).map_err(|_| ErreurApi::CorpsTropGrand)?,
        nom_origine: nom.as_deref(),
        deposee_le: stocke.instant,
        expire_le,
    };
    inserer_depot(tx, &depot).await?;
    recevoir_piece(tx, id, stocke.instant).await?;

    let trace = trace_du_depot(dossier, id, type_piece, taille, empreinte, &doublons);
    let vue = Depot {
        piece: id,
        cle,
        empreinte: empreinte.octets().to_vec(),
        type_contenu: type_piece.mime().to_owned(),
        taille: i64::try_from(taille).map_err(|_| ErreurApi::CorpsTropGrand)?,
        nom_origine: nom,
        deposee_le: stocke.instant,
        expire_le,
    };
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(VueDepot::new(&vue, None, None))).into_response(),
        traces: vec![trace],
    })
}

/// Rejeu d'un dépôt : même clé, même contenu, clé vivante : la **même pièce** et son état réel
/// (F1.27). Même clé et autre contenu, ou clé expirée : 409. `None` : clé inconnue.
async fn rejouer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    cle: Uuid,
    empreinte: Empreinte,
    instant: OffsetDateTime,
) -> Result<Option<Resultat>, ErreurApi> {
    let Some(existant) = depot_par_cle(tx, cle).await? else {
        return Ok(None);
    };
    if existant.depot.expire_le <= instant {
        return Err(conflit(MotifConflit::CleDepotExpiree));
    }
    if existant.depot.empreinte != empreinte.octets().as_slice() {
        return Err(conflit(MotifConflit::CleDepotAutreContenu));
    }
    let mut trace = trace(dossier, existant.depot.piece);
    trace.donnees.push(("issue", "rejeu".to_owned()));
    Ok(Some(Resultat {
        reponse: (StatusCode::OK, Json(VueDepot::suivie(&existant))).into_response(),
        traces: vec![trace],
    }))
}

/// Trace d'audit d'un dépôt effectif : type, taille et empreinte (ni nom de fichier ni contenu), et
/// les pièces dont le client a confirmé le doublon.
fn trace_du_depot(
    dossier: &DossierAutorise,
    id: Uuid,
    type_piece: TypePiece,
    taille: u64,
    empreinte: Empreinte,
    doublons: &[Depot],
) -> Trace {
    let mut trace = trace(dossier, id);
    trace
        .champs
        .push(("type", None, Some(type_piece.mime().to_owned())));
    trace
        .champs
        .push(("taille", None, Some(taille.to_string())));
    trace
        .champs
        .push(("empreinte", None, Some(empreinte.to_string())));
    trace.donnees.push(("source", "portail".to_owned()));
    if !doublons.is_empty() {
        trace.donnees.push((
            "doublon_confirme_de",
            doublons
                .iter()
                .map(|d| d.piece.to_string())
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    trace
}

fn trace(dossier: &DossierAutorise, piece: Uuid) -> Trace {
    Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece)
}

fn conflit(motif: MotifConflit) -> ErreurApi {
    ErreurApi::Conflit {
        motif,
        nombre: None,
    }
}

/// Débits du dépôt : par client et par heure, par dossier et par jour (menace F1.27, R28). Au-delà :
/// 429 avec le délai conseillé (l'appareil attend, sa file hors ligne reprend).
async fn limiter_debits(
    tx: &mut TransactionTenant,
    reglages: &ReglagesPortail,
    instant: OffsetDateTime,
) -> Result<(), ErreurApi> {
    let (heure, jour, dossier) = compter_depots(
        tx,
        instant - time::Duration::hours(1),
        instant - time::Duration::days(1),
    )
    .await?;
    if heure >= reglages.depots_heure_max
        || jour >= reglages.depots_client_jour_max
        || dossier >= reglages.depots_dossier_jour_max
    {
        return Err(ErreurApi::TropDeRequetes {
            reessayer_dans: 3600,
        });
    }
    Ok(())
}

// --- Liste -------------------------------------------------------------------------------------

/// Ses pièces et leur suivi, plus récentes d'abord. Paramètres : `apres` (dernière pièce vue),
/// `limite` (1 à 100).
/// Paramètres de pagination `apres` (identifiant) et `limite` (1 à 100) d'une liste.
pub(super) fn lire_page(requete: &Requete<'_>) -> Result<(Option<Uuid>, i64), ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    let limite = match valeur(&lus, "limite") {
        None => PAGE_PAR_DEFAUT,
        Some(v) if !v.is_empty() && v.bytes().all(|o| o.is_ascii_digit()) => v
            .parse::<i64>()
            .ok()
            .filter(|l| (1..=PAGE_MAX).contains(l))
            .ok_or(ErreurApi::RequeteInvalide)?,
        Some(_) => return Err(ErreurApi::RequeteInvalide),
    };
    Ok((apres, limite))
}

async fn lister(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = lire_page(requete)?;
    let page = lister_depots(tx, apres, limite).await?;
    let suivant = (i64::try_from(page.len()).is_ok_and(|n| n == limite))
        .then(|| page.last().map(|p| p.depot.piece.to_string()))
        .flatten();
    let vue = VuePage {
        pieces: page.iter().map(VueDepot::suivie).collect(),
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

// --- Demandes du cabinet --------------------------------------------------------------------------

/// Une ligne « à justifier » : l'instantané que le client lit (date, montant signé, devise,
/// libellé). Ni solde, ni référence bancaire, ni tiers, ni compte de trésorerie.
#[derive(Debug, Serialize)]
struct VueLigneDemande {
    rang: i16,
    date: String,
    montant: String,
    devise: Option<String>,
    libelle: String,
}

/// Une demande ouverte adressée au client. Ni l'auteur au cabinet, ni l'identifiant d'une ligne
/// de relevé, ni le destinataire (c'est lui).
#[derive(Debug, Serialize)]
struct VueDemande {
    id: String,
    nature: String,
    message: Option<String>,
    creee_le: String,
    lignes: Vec<VueLigneDemande>,
}

#[derive(Debug, Serialize)]
struct VuePageDemandes {
    demandes: Vec<VueDemande>,
    suivant: Option<String>,
}

/// Les demandes **ouvertes** adressées au client du contexte, plus récentes d'abord. Une demande
/// annulée disparaît ; celles des autres clients du dossier ne sont jamais lues (requête et RLS).
async fn demandes(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let (apres, limite) = lire_page(requete)?;
    let client = tx.contexte().id_utilisateur().uuid();
    let lues = demandes_ouvertes_du_client(tx, client, apres, limite).await?;
    let suivant = (i64::try_from(lues.len()).is_ok_and(|n| n == limite))
        .then(|| lues.last().map(|d| d.id.to_string()))
        .flatten();
    let vue = VuePageDemandes {
        demandes: lues
            .into_iter()
            .map(|d| VueDemande {
                id: d.id.to_string(),
                nature: d.nature,
                message: d.message,
                creee_le: interne::instant(d.cree_le),
                lignes: d
                    .lignes
                    .into_iter()
                    .map(|l| VueLigneDemande {
                        rang: l.rang,
                        date: interne::date(l.date),
                        montant: l.montant,
                        devise: l.devise,
                        libelle: l.libelle,
                    })
                    .collect(),
            })
            .collect(),
        suivant,
    };
    Ok(Resultat::lecture(Json(vue).into_response()))
}

// --- Réponse à une demande -----------------------------------------------------------------------

/// Corps d'une réponse : la clé d'idempotence, et soit une justification par mouvement (demande de
/// mouvements), soit un texte (question libre). Le client ne dit ni son identité, ni le cabinet, ni
/// le dossier : ils viennent de la session et du chemin.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsReponse {
    /// Clé d'idempotence (UUID tiré par l'appareil, valable pour ce client et ce dossier).
    cle: Uuid,
    /// Une justification par mouvement de la demande, par rang.
    #[serde(default)]
    justifications: Vec<CorpsJustification>,
    /// Réponse à une question libre.
    #[serde(default)]
    texte: Option<String>,
    /// Pièces **déjà déposées par ce client** (route de dépôt du portail : bac à sable, antivirus,
    /// doublons, plafonds) que la réponse cite, par rang de mouvement (PR 13b-2b-2).
    #[serde(default)]
    pieces: Vec<CorpsPiece>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsJustification {
    rang: u16,
    /// Vide seulement si le mouvement a au moins une pièce citée.
    #[serde(default)]
    texte: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPiece {
    rang: u16,
    piece: Uuid,
}

/// Texte du client assaini : caractères de contrôle (sauts de ligne et tabulations compris), de
/// format, bidirectionnels et séparateurs remplacés par une espace, espaces ramenées à une et
/// retirées aux deux bouts. Le texte du client est une **donnée non fiable** : jamais interprété,
/// jamais rendu en HTML ; aucune troncature silencieuse (un texte trop long est refusé).
fn texte_assaini(brut: &str) -> String {
    brut.chars()
        .map(|c| {
            if crate::pieces::caractere_interdit(c) || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Texte non blanc d'au plus `max` octets, assaini ; sinon 400.
fn texte_borne(brut: &str, max: usize) -> Result<String, ErreurApi> {
    let t = texte_assaini(brut);
    if t.is_empty() || t.len() > max {
        return Err(ErreurApi::RequeteInvalide);
    }
    Ok(t)
}

/// Ce que le client a répondu, assaini et ordonné par rang (rang 0 pour une question), et les
/// pièces qu'il cite, par (rang, pièce) strictement croissants.
struct Entree {
    nature: &'static str,
    textes: Vec<(u16, String)>,
    pieces: Vec<(u16, Uuid)>,
}

fn lire_entree(c: &CorpsReponse, pieces_max: usize) -> Result<Entree, ErreurApi> {
    match (&c.texte, c.justifications.is_empty()) {
        (Some(t), true) if c.pieces.is_empty() => Ok(Entree {
            nature: "question",
            textes: vec![(0, texte_borne(t, TEXTE_QUESTION_MAX)?)],
            pieces: Vec::new(),
        }),
        (None, false) => {
            let mut pieces: Vec<(u16, Uuid)> = c.pieces.iter().map(|p| (p.rang, p.piece)).collect();
            pieces.sort_unstable();
            // Une pièce ne se cite qu'une fois par mouvement ; bornes par mouvement (format) et par
            // réponse (réglage d'instance, F3.4).
            if pieces.len() > pieces_max
                || pieces.windows(2).any(|w| w[0] == w[1])
                || pieces
                    .chunk_by(|a, b| a.0 == b.0)
                    .any(|g| g.len() > PIECES_PAR_MOUVEMENT_MAX)
            {
                return Err(ErreurApi::RequeteInvalide);
            }
            let mut textes = Vec::with_capacity(c.justifications.len());
            for j in &c.justifications {
                let t = texte_assaini(&j.texte);
                // Un texte vide n'est admis que pour un mouvement qui a une pièce.
                if t.len() > JUSTIFICATION_MAX
                    || (t.is_empty() && !pieces.iter().any(|(r, _)| *r == j.rang))
                {
                    return Err(ErreurApi::RequeteInvalide);
                }
                textes.push((j.rang, t));
            }
            textes.sort_by_key(|(rang, _)| *rang);
            // Un rang ne se répond qu'une fois ; une pièce ne cite qu'un rang répondu.
            if textes.windows(2).any(|w| w[0].0 == w[1].0)
                || pieces
                    .iter()
                    .any(|(r, _)| textes.binary_search_by_key(r, |(rang, _)| *rang).is_err())
            {
                return Err(ErreurApi::RequeteInvalide);
            }
            Ok(Entree {
                nature: "mouvements",
                textes,
                pieces,
            })
        }
        _ => Err(ErreurApi::RequeteInvalide),
    }
}

#[derive(Debug, Serialize)]
struct VueReponse {
    id: String,
    demande: String,
    recue_le: String,
    /// SHA-256 de la pièce interne archivée.
    empreinte: String,
}

fn vue_reponse(r: &ReponseArchivee) -> VueReponse {
    VueReponse {
        id: r.id.to_string(),
        demande: r.demande.to_string(),
        recue_le: interne::instant(r.cree_le),
        empreinte: hex(&r.empreinte),
    }
}

fn trace_reponse(dossier: &DossierAutorise, id: Uuid, demande: Uuid) -> Trace {
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "reponse_client", id);
    trace.donnees.push(("demande", demande.to_string()));
    trace
}

/// Plafonds de réponses (menace F3.4) : par demande (409, avec le nombre) puis par client, par jour
/// et par dossier, toutes demandes confondues (429 avec le délai conseillé).
async fn plafonner_reponses(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
    demande_id: Uuid,
    client: Uuid,
) -> Result<(), ErreurApi> {
    if nombre_reponses(tx, demande_id).await? >= requete.portail.reponses_max {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::ReponseClientMax,
            nombre: u32::try_from(requete.portail.reponses_max).ok(),
        });
    }
    // Débit par client et par dossier sur 24 h glissantes (toutes demandes confondues, F3.4). Le
    // comptage n'est exact que sous un verrou commun à toutes les demandes du client : des réponses
    // parallèles à plusieurs demandes ne le dépassent pas (verrou sans attente, 429 si pris).
    if !essayer_verrou_debit_client(tx, client).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    let depuis = maintenant() - time::Duration::hours(24);
    if reponses_du_client_depuis(tx, client, depuis).await?
        >= requete.portail.reponses_client_jour_max
    {
        return Err(ErreurApi::TropDeRequetes {
            reessayer_dans: 3600,
        });
    }
    Ok(())
}

/// Contenu de l'archive : la demande (instantané lu par le client) et ce qu'il répond. Une
/// justification par mouvement, ni plus ni moins : les rangs sont ceux de la demande.
fn contenu_de_reponse(
    demande: &DemandeDuClient,
    textes: Vec<(u16, String)>,
    pieces: Vec<PieceCitee>,
) -> Result<Contenu, ErreurApi> {
    let donnee = || ErreurApi::Interne(CategorieErreur::Donnee);
    if demande.nature == "question" {
        let (_, texte) = textes.into_iter().next().ok_or_else(donnee)?;
        return Ok(Contenu::Question { texte });
    }
    let rangs: Vec<u16> = demande
        .lignes
        .iter()
        .map(|l| u16::try_from(l.rang).map_err(|_| donnee()))
        .collect::<Result<_, _>>()?;
    if textes.iter().map(|(r, _)| *r).ne(rangs.iter().copied()) {
        return Err(ErreurApi::RequeteInvalide);
    }
    let mut mouvements = Vec::with_capacity(demande.lignes.len());
    for (l, rang) in demande.lignes.iter().zip(&rangs) {
        mouvements.push(Mouvement {
            rang: *rang,
            date: l.date,
            montant: l.montant.parse::<Decimal>().map_err(|_| donnee())?,
            devise: l.devise.clone(),
            libelle: l.libelle.clone(),
        });
    }
    Ok(Contenu::Mouvements {
        mouvements,
        justifications: textes.into_iter().map(|(_, t)| t).collect(),
        pieces,
    })
}

/// Réponse du client à une demande **ouverte** qui lui est adressée, en texte : le texte
/// canonique `reponse-client-v1` (`docs/integrite/reponse-client-v1.md`) est archivé en ajout seul. Elle ne
/// change le statut d'aucune ligne, n'écrit aucun brouillon ni aucune écriture : le comptable lit la
/// réponse et décide (règle absolue 6). Une demande close, inconnue, d'un autre client, d'un autre
/// dossier ou d'un autre cabinet : 404 uniforme.
///
/// Idempotente par la clé du corps (même motif que le dépôt) : même clé et même contenu, 200 et la
/// réponse déjà archivée ; autre contenu, 409. Plafond de réponses par demande (F3.4).
// Une seule transaction, dans l'ordre des contrôles (rejeu, demande, verrou, plafond, pièces,
// archive, liens, audit) : la scinder séparerait des étapes qui doivent rester sous le même verrou.
#[allow(clippy::too_many_lines)]
async fn repondre(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let Json(corps) =
        Json::<CorpsReponse>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    if corps.cle.is_nil() {
        return Err(ErreurApi::RequeteInvalide);
    }
    let demande_id = id_chemin(requete.chemin, "demande_client")?;
    let client = tx.contexte().id_utilisateur().uuid();
    let entree = lire_entree(&corps, requete.portail.reponse_pieces_max)?;
    let textes: Vec<(u16, &str)> = entree
        .textes
        .iter()
        .map(|(r, t)| (*r, t.as_str()))
        .collect();
    let empreinte_in = empreinte_entree(demande_id, entree.nature, &textes, &entree.pieces);
    let n_textes = textes.len();

    // Rejeu d'abord (sans verrou). Puis la demande : ouverte et adressée à ce client, sinon comme
    // une ressource absente (404) : **avant** le verrou, pour qu'une demande d'autrui ou inconnue
    // ne se distingue jamais par un 429. Le verrou est sans attente (429 si une autre réponse à la
    // même demande est en cours) ; sous le verrou, le rejeu et l'état de la demande sont relus (une
    // réponse ou une clôture concurrente a pu les changer).
    if let Some(r) = rejouer_reponse(tx, dossier, client, corps.cle, &empreinte_in).await? {
        return Ok(r);
    }
    if demande_ouverte_du_client(tx, client, demande_id)
        .await?
        .is_none()
    {
        return Err(ErreurApi::Introuvable);
    }
    if !essayer_verrou_reponses(tx, demande_id).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    if let Some(r) = rejouer_reponse(tx, dossier, client, corps.cle, &empreinte_in).await? {
        return Ok(r);
    }
    let demande = demande_ouverte_du_client(tx, client, demande_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    if demande.nature != entree.nature {
        return Err(ErreurApi::RequeteInvalide);
    }
    plafonner_reponses(tx, requete, demande_id, client).await?;
    let donnee = || ErreurApi::Interne(CategorieErreur::Donnee);
    let contexte = *tx.contexte();
    // Les pièces citées sont des dépôts de ce client (même route de dépôt que la 13a : bac à sable,
    // antivirus, doublons, plafonds), non refusés ; sinon 400, sans dire laquelle est en cause.
    let (jointes, citees) = pieces_jointes(tx, &entree.pieces).await?;
    let contenu = contenu_de_reponse(&demande, entree.textes, citees)?;
    let id = Uuid::new_v4();
    let instant = maintenant();
    let reponse = ReponseClient::new(
        contexte.id_cabinet().uuid(),
        dossier.id().uuid(),
        demande_id,
        id,
        client,
        instant,
        demande.cree_le,
        demande.message.clone(),
        contenu,
    )
    // Les textes sont déjà bornés et assainis : un refus ici est un défaut de donnée.
    .map_err(|_| donnee())?;
    let texte = reponse.serialiser();
    let empreinte = *Empreinte::calculer(texte.as_bytes()).octets();
    inserer_reponse(
        tx,
        &NouvelleReponse {
            id,
            demande: demande_id,
            client,
            instant: reponse.instant(),
            cle: corps.cle,
            empreinte_entree: empreinte_in,
            contenu: &texte,
            empreinte,
        },
    )
    .await?;
    if !lier_pieces_jointes(tx, id, &jointes).await? {
        // Le cabinet a écarté une pièce citée entre la lecture et l'insertion : même 400 que pour
        // une pièce non admise (la transaction est annulée, rien n'est archivé).
        return Err(ErreurApi::RequeteInvalide);
    }
    let vue = ReponseArchivee {
        id,
        demande: demande_id,
        client,
        cree_le: reponse.instant(),
        empreinte_entree: empreinte_in.to_vec(),
        contenu: texte,
        empreinte: empreinte.to_vec(),
    };
    // Audit : identifiants, nature, nombre de textes et empreinte ; jamais un texte du client.
    let mut trace = trace_reponse(dossier, id, demande_id);
    trace
        .champs
        .push(("nature", None, Some(entree.nature.to_owned())));
    trace
        .champs
        .push(("textes", None, Some(n_textes.to_string())));
    if !jointes.is_empty() {
        trace
            .champs
            .push(("pieces", None, Some(jointes.len().to_string())));
    }
    trace
        .champs
        .push(("empreinte", None, Some(hex(&empreinte))));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue_reponse(&vue))).into_response(),
        traces: vec![trace],
    })
}

/// Les pièces citées avec leur empreinte, relue en base : chacune doit être un dépôt non refusé de ce
/// client dans ce dossier ; sinon 400 (identique pour une pièce inconnue, d'autrui ou refusée).
async fn pieces_jointes(
    tx: &mut TransactionTenant,
    citees: &[(u16, Uuid)],
) -> Result<(Vec<PieceJointe>, Vec<PieceCitee>), ErreurApi> {
    if citees.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut ids: Vec<Uuid> = citees.iter().map(|(_, p)| *p).collect();
    ids.sort_unstable();
    ids.dedup();
    let trouvees = pieces_citables(tx, &ids).await?;
    let mut jointes = Vec::with_capacity(citees.len());
    let mut archivees = Vec::with_capacity(citees.len());
    for (rang, piece) in citees {
        let (_, empreinte) = trouvees
            .iter()
            .find(|(p, _)| p == piece)
            .ok_or(ErreurApi::RequeteInvalide)?;
        let octets: [u8; 32] = empreinte
            .as_slice()
            .try_into()
            .map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
        let empreinte = Empreinte::parse(&hex(&octets))
            .map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
        jointes.push((*rang, *piece, octets));
        archivees.push(PieceCitee {
            rang: *rang,
            piece: *piece,
            empreinte,
        });
    }
    Ok((jointes, archivees))
}

/// Rejeu d'une réponse : même clé et même contenu, la réponse déjà archivée (200) ; même clé et
/// autre contenu (autre demande comprise), 409. `None` : clé inconnue de ce client dans ce dossier.
async fn rejouer_reponse(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    client: Uuid,
    cle: Uuid,
    empreinte: &[u8; 32],
) -> Result<Option<Resultat>, ErreurApi> {
    let Some(existante) = reponse_par_cle(tx, client, cle).await? else {
        return Ok(None);
    };
    if existante.empreinte_entree != empreinte.as_slice() {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::CleReponseAutreContenu,
            nombre: None,
        });
    }
    let mut trace = trace_reponse(dossier, existante.id, existante.demande);
    trace.donnees.push(("issue", "rejeu".to_owned()));
    Ok(Some(Resultat {
        reponse: (StatusCode::OK, Json(vue_reponse(&existante))).into_response(),
        traces: vec![trace],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_valeurs_par_defaut_sont_celles_de_l_adr() {
        let r = ReglagesPortail::default();
        assert_eq!(r.taille_max, 10 * 1024 * 1024);
        assert_eq!(r.cle_vie, Duration::from_hours(168));
        assert_eq!(r.depots_heure_max, 60);
        assert_eq!(r.depots_client_jour_max, 200);
        assert_eq!(r.depots_dossier_jour_max, 500);
        assert_eq!(r.demande_lignes_max, 200);
        assert_eq!(r.demandes_ouvertes_max, 100);
        assert_eq!(r.reponses_max, 20);
        assert_eq!(r.reponses_client_jour_max, 200);
        assert_eq!(r.reponse_pieces_max, 50);
        // 200 lignes : 200 x (3 x 1 000 + 64) + 1 024 + 50 x 64, au-dessus des 64 Kio du serveur.
        assert_eq!(corps_reponse_max(&r), 617_024);
        // Plafond dur, même au maximum réglable (1 000 lignes).
        let mut grand = r;
        grand.demande_lignes_max = 1_000;
        assert_eq!(corps_reponse_max(&grand), 3_068_224);
        grand.demande_lignes_max = usize::MAX;
        assert_eq!(corps_reponse_max(&grand), CORPS_REPONSE_PLAFOND);
        // Une seule ligne : le corps d'une question (3 x 4 000 + 1 024).
        grand.demande_lignes_max = 1;
        assert_eq!(corps_reponse_max(&grand), 13_024);
    }

    #[test]
    fn l_url_du_role_n_apparait_jamais() {
        let url = UrlBasePortail("postgres://sigma_portail:secret-factice@hote/base".to_owned());
        assert!(!format!("{url:?}").contains("secret-factice"));
    }

    #[test]
    fn la_configuration_borne_chaque_valeur() {
        let lire = |nom: &str| match nom {
            "SIGMA_PORTAIL_DEPOTS_HEURE_MAX" => Some("0".to_owned()),
            _ => None,
        };
        let env = Environnement::new(&lire);
        assert!(configurer(&env, &mut ReglagesPortail::default()).is_err());
        let lire = |nom: &str| match nom {
            "SIGMA_PORTAIL_TAILLE_MAX_OCTETS" => Some("1024".to_owned()),
            "SIGMA_URL_BASE_PORTAIL" => Some("postgres://u:p@h/b".to_owned()),
            _ => None,
        };
        let env = Environnement::new(&lire);
        let mut r = ReglagesPortail::default();
        assert!(configurer(&env, &mut r).unwrap().is_some());
        assert_eq!(r.taille_max, 1024);
        // Le produit réponses x pièces par réponse est borné (lecture du cabinet en une requête).
        let lire = |nom: &str| match nom {
            "SIGMA_PORTAIL_REPONSES_MAX" => Some("1000".to_owned()),
            "SIGMA_PORTAIL_REPONSE_PIECES_MAX" => Some("11".to_owned()),
            _ => None,
        };
        let env = Environnement::new(&lire);
        assert!(configurer(&env, &mut ReglagesPortail::default()).is_err());
        let lire = |nom: &str| match nom {
            "SIGMA_PORTAIL_REPONSES_MAX" => Some("1000".to_owned()),
            "SIGMA_PORTAIL_REPONSE_PIECES_MAX" => Some("10".to_owned()),
            _ => None,
        };
        let env = Environnement::new(&lire);
        assert!(configurer(&env, &mut ReglagesPortail::default()).is_ok());
        // Absente : portail inactif.
        let vide = |_: &str| None;
        let env = Environnement::new(&vide);
        assert!(
            configurer(&env, &mut ReglagesPortail::default())
                .unwrap()
                .is_none()
        );
    }
}
