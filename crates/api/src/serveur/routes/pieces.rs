//! Routes des pièces justificatives (PR 12 de `docs/lots/L2.md` ; ADR 0015) : dépôt d'une pièce
//! externe, création d'une pièce interne, liste paginée, téléchargement, écart d'un dépôt
//! erroné, libération d'une pièce de la quarantaine (PR 4c). Stockage, signature et forme canonique : [`crate::pieces`].
//!
//! Défense en profondeur (ADR 0011) : même si Cedar se trompait, chaque cas d'usage relit le
//! dossier **visible** (affectation, sauf administrateur) et, pour une mutation, exige un rôle
//! qui dépose des pièces (§20 : administrateur, valideur, collaborateur), lu en base. Toute
//! lecture de `piece` filtre par le cabinet et le dossier du contexte, sous RLS : la pièce d'un
//! autre dossier donne le même 404 qu'une pièce inexistante (F1.8).

use std::fmt::Write as _;
use std::time::Duration;

use authz::Action;
use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use integrite::Empreinte;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

mod doublons;
mod images;

use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::base::traitement::{
    EtatCourant, EtatTraitement, IssueLiberation, etat_courant, etats_courants,
    liberer_quarantaine, recevoir_piece,
};
use crate::parametres_fiscaux::{ParametresDuDossier, lire_propres};
use crate::pieces::base::{
    IssueEcart, NouvellePiece, Piece, ecarter_piece, inserer_piece, lire_piece, lister_pieces,
    pieces_de_meme_empreinte, verrouiller_dossier,
};
use crate::pieces::interne::{self, NoteOd};
use crate::pieces::{CleObjet, Nature, ObjetADeposer, Pieces, SourcePiece, TypePiece};
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit};
use crate::serveur::journal::CIBLE;
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Dépôt d'une pièce externe (corps : le fichier).
    Deposer,
    /// Création d'une pièce interne (note d'opérations diverses).
    CreerInterne,
    /// Pièces non écartées du dossier, paginées.
    Lister,
    /// Contenu d'une pièce, en pièce jointe, après recalcul de l'empreinte.
    Telecharger,
    /// Écart d'une pièce déposée par erreur, avec un motif.
    Ecarter,
    /// Libération d'une pièce de la quarantaine par un acte humain motivé (administrateur).
    Liberer,
    /// Nouvelle tentative de traitement d'une pièce en traitement manuel (PR 8).
    Retraiter,
    /// Historique des états de traitement d'une pièce (ajout seul, PR 8).
    Traitement,
    /// Doublons proposés d'une pièce et leur décision (PR 10b).
    Doublons,
    /// Décision humaine sur un doublon proposé : fusion, lien ou distinct (PR 10b, `DecideDoublon`).
    DecideDoublon,
    /// Pages rasterisées servables d'une pièce (métadonnées, L4 PR 16a-3).
    Pages,
    /// Une page rasterisée, en PNG, pour la visionneuse (L4 PR 16a-3).
    Image,
}

/// Tranche du module. Champ de journal propre : `alerte` (liste fermée : `piece_alteree`,
/// `piece_absente`), émis quand l'objet relu ne correspond plus à la pièce (F3.1).
pub const MODULE: Module = Module {
    nom: "pieces",
    routes: ROUTES,
    champs_journal: &["alerte"],
};

/// Routes du module.
pub const ROUTES: &[Route] = &[
    // §20 « Déposer des pièces » : administrateur, valideur, collaborateur.
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces",
        action: ActionRoute::Cabinet(Action::DeposerPiece),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Deposer),
    },
    // Pièce interne (note d'OD) : mêmes rôles que le dépôt.
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/internes",
        action: ActionRoute::Cabinet(Action::DeposerPiece),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::CreerInterne),
    },
    // Consultation : les rôles qui consultent les éditions (§20, quatre rôles du cabinet).
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Lister),
    },
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/contenu",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Telecharger),
    },
    // Visionneuse (L4 PR 16a-3) : pages rasterisées d'une pièce et image d'une page. Même action
    // que le téléchargement (`ConsulterEditions` : les quatre rôles du cabinet ; le client du
    // portail n'a aucun droit, spec §20 ; lacune de la matrice §20 notée pour C14, aucune ligne
    // propre aux images dérivées).
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/pages",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Pages),
    },
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/image",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Image),
    },
    // Écart d'un dépôt erroné : les rôles qui déposent.
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/ecart",
        action: ActionRoute::Cabinet(Action::DeposerPiece),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Ecarter),
    },
    // Libération de la quarantaine (PR 4c/4d, ADR 0035 §L ; spec §20 et §21) : administrateur du
    // cabinet seul, en session fraîche (ré-authentification, invariant Cedar et cas d'usage).
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/liberation",
        action: ActionRoute::Cabinet(Action::LibererQuarantaine),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Liberer),
    },
    // Retraitement (PR 8, ADR 0039 point 4) : une nouvelle tentative `manuelle -> recue`, motivée,
    // par les rôles qui déposent (matrice de l'action `RetraiterPiece`).
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/retraitement",
        action: ActionRoute::Cabinet(Action::RetraiterPiece),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Retraiter),
    },
    // Historique des états de la pièce : les rôles qui consultent les éditions.
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/traitement",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Traitement),
    },
    // Doublons proposés d'une pièce (PR 10b) : les rôles qui consultent les éditions.
    Route {
        methode: Methode::Get,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/doublons",
        action: ActionRoute::Cabinet(Action::ConsulterEditions),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::Doublons),
    },
    // Décision humaine (PR 10b, spec §20 et plan C14) : administrateur, valideur, collaborateur.
    Route {
        methode: Methode::Post,
        chemin: "/api/cabinets/{cabinet}/dossiers/{dossier}/pieces/{piece}/doublons/decision",
        action: ActionRoute::Cabinet(Action::DecideDoublon),
        portee: Portee::Dossier,
        cas_usage: CasUsage::Pieces(Cas::DecideDoublon),
    },
];

/// Limites propres d'une route du module (taille du corps, délai) : le dépôt reçoit une pièce
/// entière, bornée **pendant la réception du flux** par la taille maximale des pièces.
#[must_use]
pub(crate) fn limites(cas: Cas, pieces: Option<&Pieces>) -> Option<(usize, Duration)> {
    match (cas, pieces) {
        (Cas::Deposer, Some(p)) => Some((p.reglages().taille_max, p.reglages().delai_depot)),
        _ => None,
    }
}

/// Taille d'une page de liste par défaut et maximale.
const PAGE_PAR_DEFAUT: u32 = 50;
const PAGE_MAX: u32 = 100;

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier = dossier_autorise(tx, garde).await?;
    match cas {
        Cas::Deposer => {
            exiger_deposant(tx).await?;
            deposer(tx, &dossier, requete).await
        }
        Cas::CreerInterne => {
            exiger_deposant(tx).await?;
            creer_interne(tx, &dossier, requete).await
        }
        Cas::Lister => lister(tx, &dossier, requete).await,
        Cas::Telecharger => telecharger(tx, &dossier, requete).await,
        Cas::Ecarter => {
            exiger_deposant(tx).await?;
            ecarter(tx, &dossier, requete).await
        }
        Cas::Liberer => {
            exiger_administrateur_frais(tx, garde).await?;
            liberer(tx, &dossier, requete).await
        }
        Cas::Retraiter => {
            exiger_deposant(tx).await?;
            retraiter(tx, &dossier, requete).await
        }
        Cas::Traitement => traitement(tx, requete).await,
        Cas::Doublons => doublons::lister(tx, requete).await,
        Cas::DecideDoublon => doublons::decider(tx, &dossier, requete).await,
        Cas::Pages => images::pages(tx, requete).await,
        Cas::Image => images::image(tx, &dossier, requete).await,
    }
}

/// Le dossier du chemin, relu **visible** (affectation, sauf administrateur) : même si Cedar
/// se trompait, un dossier non affecté reste absent (404).
async fn dossier_autorise(
    tx: &mut TransactionTenant,
    garde: &Garde,
) -> Result<DossierAutorise, ErreurApi> {
    let id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    let dossier = lire_dossier_visible(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    garde.dossier_du_chemin(dossier)
}

/// Défense en profondeur des mutations : appartenance **active**, lue en base, d'un rôle qui
/// dépose des pièces (§20). Sinon 403 (le dossier est visible).
async fn exiger_deposant(tx: &mut TransactionTenant) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    let autorises = [
        authz::Role::Administrateur,
        authz::Role::Valideur,
        authz::Role::Collaborateur,
    ];
    if autorises.iter().any(|r| r.nom() == appartenance.role) {
        Ok(())
    } else {
        Err(ErreurApi::Interdit)
    }
}

/// Défense en profondeur de la libération : appartenance **active**, lue en base, d'**administrateur**
/// du cabinet (sinon 403, le dossier est visible), **et** session fraîche (ré-authentification,
/// spec §21, ADR 0012 : même contrôle que le déverrouillage d'une période ; l'invariant Cedar
/// `invariant-reauthentification` refuse déjà en amont). Sans session fraîche : 403, sans effet.
async fn exiger_administrateur_frais(
    tx: &mut TransactionTenant,
    garde: &Garde,
) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if authz::Role::Administrateur.nom() != appartenance.role || !garde.session_fraiche() {
        return Err(ErreurApi::Interdit);
    }
    Ok(())
}

fn service<'a>(requete: &Requete<'a>) -> Result<&'a Pieces, ErreurApi> {
    requete
        .pieces
        .ok_or(ErreurApi::Interne(CategorieErreur::Stockage))
}

/// Instant de l'horloge, à la microseconde (précision de PostgreSQL et de la forme canonique).
pub(crate) fn maintenant() -> OffsetDateTime {
    let i = OffsetDateTime::now_utc();
    i.replace_nanosecond(i.nanosecond() / 1000 * 1000)
        .unwrap_or(i)
}

// --- Paramètres de l'URL ------------------------------------------------------------------

/// Paramètres de l'URL décodés (`%xx`, `+` pour l'espace), en UTF-8 strict ; `admis` liste les
/// seuls noms acceptés, chacun au plus une fois. Sinon 400, sans écho.
pub(crate) fn parametres(
    texte: Option<&str>,
    admis: &[&'static str],
) -> Result<Vec<(&'static str, String)>, ErreurApi> {
    let mut lus: Vec<(&'static str, String)> = Vec::new();
    for paire in texte.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (cle, valeur) = paire.split_once('=').ok_or(ErreurApi::RequeteInvalide)?;
        let nom = admis
            .iter()
            .find(|a| **a == cle)
            .ok_or(ErreurApi::RequeteInvalide)?;
        if lus.iter().any(|(n, _)| n == nom) {
            return Err(ErreurApi::RequeteInvalide);
        }
        lus.push((nom, decoder(valeur).ok_or(ErreurApi::RequeteInvalide)?));
    }
    Ok(lus)
}

/// Décode une valeur de paramètre d'URL (`+` : espace, `%XX` : octet) ; `None` si un échappement
/// est incomplet ou si le résultat n'est pas de l'UTF-8.
pub(crate) fn decoder(texte: &str) -> Option<String> {
    let mut octets = Vec::with_capacity(texte.len());
    let mut i = texte.bytes();
    while let Some(o) = i.next() {
        match o {
            b'+' => octets.push(b' '),
            b'%' => {
                let fort = char::from(i.next()?).to_digit(16)?;
                let faible = char::from(i.next()?).to_digit(16)?;
                octets.push(u8::try_from(fort * 16 + faible).ok()?);
            }
            o => octets.push(o),
        }
    }
    String::from_utf8(octets).ok()
}

pub(crate) fn valeur<'a>(lus: &'a [(&'static str, String)], nom: &str) -> Option<&'a str> {
    lus.iter()
        .find_map(|(n, v)| (*n == nom).then_some(v.as_str()))
}

/// Nom de fichier d'origine admis : 1 à 255 octets UTF-8, sans caractère de contrôle. Il reste
/// une métadonnée ; le chemin éventuel n'est pas interprété.
pub(crate) fn nom_origine(texte: &str) -> Result<String, ErreurApi> {
    if (1..=255).contains(&texte.len()) && crate::pieces::texte_sur(texte) {
        Ok(texte.to_owned())
    } else {
        Err(ErreurApi::RequeteInvalide)
    }
}

/// Texte d'un motif : non blanc, 1 à 1 000 octets, sans caractère de contrôle.
fn motif(texte: &str) -> Result<String, ErreurApi> {
    if !texte.trim().is_empty() && texte.len() <= 1000 && crate::pieces::texte_sur(texte) {
        Ok(texte.to_owned())
    } else {
        Err(ErreurApi::RequeteInvalide)
    }
}

// --- Vues -----------------------------------------------------------------------------------

/// Vue d'une pièce : ne se construit que pour le dossier décidé ([`DossierAutorise`]), depuis
/// une ligne relue sous son contexte.
#[derive(Debug, Serialize)]
struct VuePiece {
    id: String,
    nature: &'static str,
    #[serde(rename = "type")]
    type_piece: &'static str,
    taille: u64,
    empreinte: String,
    nom: Option<String>,
    deposee_par: String,
    deposee_le: String,
    retenue_jusqu_au: String,
    ecartee: bool,
    /// État de traitement (analyse des pièces, L4) ; absent si la pièce n'a jamais été reçue par
    /// le traitement (pipeline désactivé au dépôt : traitement manuel comme en L2) ou si la vue
    /// ne le calcule pas (dépôt, écart, doublons).
    #[serde(skip_serializing_if = "Option::is_none")]
    traitement: Option<VueTraitement>,
}

/// État courant du traitement d'une pièce : code d'état et, s'il y en a un, code stable (jamais un
/// texte libre ni un contenu).
#[derive(Debug, Serialize)]
struct VueTraitement {
    etat: &'static str,
    code: Option<String>,
}

impl VueTraitement {
    fn new(courant: &EtatCourant) -> Self {
        Self {
            etat: courant.etat.nom(),
            code: courant.code.clone(),
        }
    }
}

impl VuePiece {
    fn new(_dossier: &DossierAutorise, piece: &Piece) -> Self {
        Self {
            id: piece.id.to_string(),
            nature: piece.nature.nom(),
            type_piece: piece.type_piece.mime(),
            taille: piece.taille,
            empreinte: piece.empreinte.to_string(),
            nom: piece.nom_origine.clone(),
            deposee_par: piece.deposee_par.to_string(),
            deposee_le: interne::instant(piece.deposee_le),
            retenue_jusqu_au: interne::instant(piece.retenue_jusqu_au),
            ecartee: piece.ecart.is_some(),
            traitement: None,
        }
    }

    fn avec_traitement(mut self, courant: Option<&EtatCourant>) -> Self {
        self.traitement = courant.map(VueTraitement::new);
        self
    }
}

/// Avertissement de doublon : les pièces du **même dossier** de même empreinte.
#[derive(Debug, Serialize)]
struct VueDoublon {
    doublon: bool,
    pieces: Vec<VuePiece>,
}

/// Page de la liste.
#[derive(Debug, Serialize)]
struct VuePage {
    pieces: Vec<VuePiece>,
    /// Curseur de la page suivante (`apres=`), absent à la dernière page.
    suivant: Option<String>,
}

// --- Dépôt -----------------------------------------------------------------------------------

/// Pièce prête à être stockée : contenu, type et empreinte établis par le serveur.
struct Contenu<'a> {
    octets: &'a [u8],
    type_piece: TypePiece,
    empreinte: Empreinte,
    nature: Nature,
    nom_origine: Option<String>,
}

/// Dépôt d'une pièce externe. Paramètres : `nom` (nom d'origine), `empreinte` (SHA-256
/// hexadécimale annoncée par le client, refus si elle diffère), `doublon=confirme`.
async fn deposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let pieces = service(requete)?;
    let lus = parametres(requete.parametres, &["nom", "empreinte", "doublon"])?;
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
    if octets.len() > pieces.reglages().taille_max {
        return Err(ErreurApi::CorpsTropGrand);
    }
    // Signature seule : ni l'extension du nom, ni le type annoncé par le client.
    let type_piece = TypePiece::reconnaitre(octets).ok_or(ErreurApi::TypeNonAdmis)?;
    let empreinte = Empreinte::calculer(octets);
    if let Some(annoncee) = valeur(&lus, "empreinte") {
        let annoncee = Empreinte::parse(&annoncee.to_ascii_lowercase())
            .map_err(|_| ErreurApi::RequeteInvalide)?;
        if annoncee != empreinte {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    // Doublons : dans le dossier du contexte seulement (spec §9.3, F3.5), après le verrou du
    // dossier qui sérialise les dépôts concurrents.
    if !verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let doublons = pieces_de_meme_empreinte(tx, &empreinte).await?;
    if !doublons.is_empty() && !confirme {
        let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", doublons[0].id);
        trace.donnees.push(("issue", "doublon_signale".to_owned()));
        trace.donnees.push(("empreinte", empreinte.to_string()));
        let vue = VueDoublon {
            doublon: true,
            pieces: doublons.iter().map(|p| VuePiece::new(dossier, p)).collect(),
        };
        return Ok(Resultat {
            reponse: (StatusCode::OK, Json(vue)).into_response(),
            traces: vec![trace],
        });
    }
    let contenu = Contenu {
        octets,
        type_piece,
        empreinte,
        nature: Nature::Externe,
        nom_origine: nom,
    };
    let confirmes: Vec<String> = doublons.iter().map(|p| p.id.to_string()).collect();
    let registre = requete.registre_fiscal()?;
    stocker(tx, dossier, pieces, registre, contenu, None, &confirmes).await
}

/// Écrit l'objet, **puis** la ligne (ADR 0015), et rend la trace de l'action.
#[allow(clippy::too_many_arguments)]
async fn stocker(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    pieces: &Pieces,
    registre: &fiscal::Registre,
    contenu: Contenu<'_>,
    motif_trace: Option<String>,
    doublon_de: &[String],
) -> Result<Resultat, ErreurApi> {
    let (piece, trace) = enregistrer(
        tx,
        dossier,
        pieces,
        registre,
        contenu,
        motif_trace,
        doublon_de,
    )
    .await?;
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(VuePiece::new(dossier, &piece))).into_response(),
        traces: vec![trace],
    })
}

/// Objet écrit au stockage, avec la rétention posée : ce que partagent le dépôt du cabinet et
/// celui du portail (L4 PR 13a), qui diffèrent par la source de la pièce et par les droits de la
/// base qui l'inscrit.
pub(crate) struct ObjetStocke {
    pub(crate) cle: CleObjet,
    pub(crate) version: String,
    pub(crate) retenue: OffsetDateTime,
    pub(crate) instant: OffsetDateTime,
}

/// Écrit l'objet au stockage WORM (ADR 0015) avec la rétention du paquet du pays du dossier, lue
/// **dans le fuseau du dossier** à la date du dépôt (ADR 0027 et 0030), relevée par le réglage
/// d'instance. L'objet est écrit **avant** la ligne de `piece`.
pub(crate) async fn stocker_objet(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    pieces: &Pieces,
    registre: &fiscal::Registre,
    octets: &[u8],
    empreinte: Empreinte,
    type_piece: TypePiece,
) -> Result<ObjetStocke, ErreurApi> {
    let cabinet = tx.contexte().id_cabinet();
    let instant = maintenant();
    let propres = lire_propres(tx, registre).await?;
    let fiscal = ParametresDuDossier::nouveau(registre, &dossier.contexte().pays, &propres);
    let annees = fiscal.retention_des_pieces(dossier.contexte().date_du_jour(instant)?);
    let retenue = pieces.fin_de_retention(instant, annees);
    let cle = CleObjet::nouvelle(cabinet, dossier.id());
    let depot = pieces
        .stockage()
        .deposer(ObjetADeposer {
            cle: &cle,
            contenu: octets,
            empreinte,
            type_contenu: type_piece.mime_servi(),
            retenir_jusqu_au: retenue,
        })
        .await
        .map_err(|_| ErreurApi::Interne(CategorieErreur::Stockage))?;
    Ok(ObjetStocke {
        cle,
        version: depot.version,
        retenue,
        instant,
    })
}

/// Dépose l'objet, inscrit la pièce et rend la pièce relue avec sa trace d'audit.
#[allow(clippy::too_many_arguments)]
async fn enregistrer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    pieces: &Pieces,
    registre: &fiscal::Registre,
    contenu: Contenu<'_>,
    motif_trace: Option<String>,
    doublon_de: &[String],
) -> Result<(Piece, Trace), ErreurApi> {
    let stocke = stocker_objet(
        tx,
        dossier,
        pieces,
        registre,
        contenu.octets,
        contenu.empreinte,
        contenu.type_piece,
    )
    .await?;
    let instant = stocke.instant;
    let retenir = stocke.retenue;
    let taille = u64::try_from(contenu.octets.len()).map_err(|_| ErreurApi::CorpsTropGrand)?;
    let nouvelle = NouvellePiece {
        id: Uuid::new_v4(),
        nature: contenu.nature,
        type_piece: contenu.type_piece,
        taille,
        empreinte: contenu.empreinte,
        nom_origine: contenu.nom_origine,
        cle: stocke.cle,
        version: stocke.version,
        retenue_jusqu_au: retenir,
        deposee_le: instant,
        source: SourcePiece::Cabinet,
    };
    inserer_piece(tx, &nouvelle).await?;
    // Pièce externe analysable (PDF, JPEG, PNG) et pipeline en marche : une ligne `recue` et la
    // tâche `analyse`, dans la transaction du dépôt (ADR 0039 point 1) ; elles n'existent que si
    // le dépôt est validé. Pipeline arrêté : dépôt de L2 inchangé, traitement manuel.
    if pieces.analyse_active()
        && nouvelle.nature == Nature::Externe
        && matches!(
            nouvelle.type_piece,
            TypePiece::Pdf | TypePiece::Jpeg | TypePiece::Png
        )
    {
        recevoir_piece(tx, nouvelle.id, instant).await?;
    }
    let piece = lire_piece(tx, nouvelle.id)
        .await?
        .ok_or(ErreurApi::Interne(CategorieErreur::Donnee))?;

    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece.id);
    trace.motif = motif_trace;
    let mut champ =
        |nom: &'static str, valeur: String| trace.champs.push((nom, None, Some(valeur)));
    champ("nature", piece.nature.nom().to_owned());
    champ("type", piece.type_piece.mime().to_owned());
    champ("taille", piece.taille.to_string());
    champ("empreinte", piece.empreinte.to_string());
    if let Some(nom) = &piece.nom_origine {
        champ("nom", nom.clone());
    }
    champ("retenue_jusqu_au", interne::instant(piece.retenue_jusqu_au));
    if !doublon_de.is_empty() {
        // Ajout confirmé malgré l'avertissement : choix journalisé (spec §9.3).
        trace
            .donnees
            .push(("doublon_confirme_de", doublon_de.join(",")));
    }
    Ok((piece, trace))
}

/// Pièce interne rédigée par un autre cas d'usage (comptage d'un arrêté de caisse, L3-21 ;
/// ADR 0034 point 3) : la note est sérialisée sous la forme canonique figée `piece-interne-v1`,
/// hachée et stockée comme toute pièce interne. Rend l'identifiant de la pièce et sa trace.
pub(crate) async fn creer_note(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    note: &NoteOd,
) -> Result<(Uuid, Trace), ErreurApi> {
    let (piece, trace) = creer_piece_interne(
        tx,
        dossier,
        requete,
        &note.serialiser(),
        format!("note-od-{}.txt", interne::date(note.date())),
        note.motif().to_owned(),
    )
    .await?;
    Ok((piece.id, trace))
}

/// Pièce interne en texte canonique déjà sérialisé par l'appelant (note d'OD, ou état de
/// rapprochement figé `etat-rapprochement-v1`, L3-23) : hachée et stockée comme toute pièce
/// interne (`text/plain; charset=utf-8`, WORM). Rend la pièce et sa trace.
pub(crate) async fn creer_piece_interne(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    texte: &str,
    nom_origine: String,
    motif: String,
) -> Result<(Piece, Trace), ErreurApi> {
    let pieces = service(requete)?;
    let contenu = Contenu {
        octets: texte.as_bytes(),
        type_piece: TypePiece::NoteOd,
        empreinte: Empreinte::calculer(texte.as_bytes()),
        nature: Nature::Interne,
        nom_origine: Some(nom_origine),
    };
    let registre = requete.registre_fiscal()?;
    enregistrer(tx, dossier, pieces, registre, contenu, Some(motif), &[]).await
}

/// Relevé CSV déposé par la route des relevés (L3-22 ; ADR 0034 point 4, amendement de l'ADR
/// 0015) : pièce **externe** de type texte, reconnue par son contenu par l'appelant, stockée et
/// retenue comme toute pièce externe. Rend la pièce relue et sa trace, **sans le nom d'origine** :
/// le nom d'un fichier de relevé peut citer un identifiant bancaire, qui n'entre jamais au journal
/// d'audit (ADR 0034 point 11, F2.11) ; il reste une métadonnée de la pièce.
pub(crate) async fn deposer_releve(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    octets: &[u8],
    empreinte: Empreinte,
    nom_origine: Option<String>,
) -> Result<(Piece, Trace), ErreurApi> {
    let pieces = service(requete)?;
    let contenu = Contenu {
        octets,
        type_piece: TypePiece::Texte,
        empreinte,
        nature: Nature::Externe,
        nom_origine,
    };
    let registre = requete.registre_fiscal()?;
    let (piece, mut trace) = enregistrer(tx, dossier, pieces, registre, contenu, None, &[]).await?;
    trace.champs.retain(|(nom, _, _)| *nom != "nom");
    Ok((piece, trace))
}

/// Contenu d'une pièce, relu en entier dans sa version écrite, son empreinte **recalculée**
/// (F3.1). `Ok(Err(resultat))` : objet altéré, remplacé ou absent ; le résultat porte le refus
/// (500), l'alerte au journal technique et l'entrée d'audit, validée malgré le refus.
pub(crate) async fn relire(
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
    piece: &Piece,
) -> Result<Result<Vec<u8>, Resultat>, ErreurApi> {
    let pieces = service(requete)?;
    let taille =
        usize::try_from(piece.taille).map_err(|_| ErreurApi::Interne(CategorieErreur::Donnee))?;
    let lu = pieces
        .stockage()
        .lire(&piece.cle, &piece.version, taille)
        .await;
    let (alerte, empreinte_lue) = match lu {
        Ok(octets) => {
            let lue = Empreinte::calculer(&octets);
            if lue == piece.empreinte && octets.len() == taille {
                return Ok(Ok(octets));
            }
            ("piece_alteree", Some(lue))
        }
        Err(crate::pieces::ErreurStockage::Absent) => ("piece_absente", None),
        Err(crate::pieces::ErreurStockage::TropGrand) => ("piece_alteree", None),
        Err(_) => return Err(ErreurApi::Interne(CategorieErreur::Stockage)),
    };
    tracing::error!(
        target: CIBLE,
        alerte,
        "alerte de sécurité : pièce justificative non conforme à son empreinte"
    );
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece.id);
    trace.donnees.push(("alerte", alerte.to_owned()));
    trace
        .donnees
        .push(("empreinte_attendue", piece.empreinte.to_string()));
    if let Some(lue) = empreinte_lue {
        trace.donnees.push(("empreinte_lue", lue.to_string()));
    }
    Ok(Err(Resultat {
        reponse: ErreurApi::Interne(CategorieErreur::Stockage).into_response(),
        traces: vec![trace],
    }))
}

/// Corps de la création d'une pièce interne.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NouvelleNote {
    /// Date de l'opération, `AAAA-MM-JJ`.
    date: String,
    motif: String,
    #[serde(default)]
    lignes: Vec<String>,
}

/// Pièce interne : note d'OD sous forme canonique v1, hachée et stockée comme une pièce
/// externe. Aucune recherche de doublon (l'auteur et l'instant la rendent unique).
async fn creer_interne(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let pieces = service(requete)?;
    parametres(requete.parametres, &[])?;
    let Json(NouvelleNote {
        date,
        motif,
        lignes,
    }) = Json::<NouvelleNote>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let date = interne::lire_date(&date).map_err(|_| ErreurApi::RequeteInvalide)?;
    let contexte = *tx.contexte();
    let note = NoteOd::new(
        contexte.id_cabinet().uuid(),
        dossier.id().uuid(),
        contexte.id_utilisateur().uuid(),
        maintenant(),
        date,
        motif,
        lignes,
    )
    .map_err(|_| ErreurApi::RequeteInvalide)?;
    let texte = note.serialiser();
    let contenu = Contenu {
        octets: texte.as_bytes(),
        type_piece: TypePiece::NoteOd,
        empreinte: Empreinte::calculer(texte.as_bytes()),
        nature: Nature::Interne,
        nom_origine: Some(format!("note-od-{}.txt", interne::date(note.date()))),
    };
    let motif = note.motif().to_owned();
    let registre = requete.registre_fiscal()?;
    stocker(tx, dossier, pieces, registre, contenu, Some(motif), &[]).await
}

// --- Consultation -----------------------------------------------------------------------------

/// Liste paginée : `apres=<pièce>` (curseur), `limite=` (1 à 100, 50 par défaut).
async fn lister(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    let limite = match valeur(&lus, "limite") {
        None => PAGE_PAR_DEFAUT,
        Some(v) if !v.is_empty() && v.bytes().all(|o| o.is_ascii_digit()) => v
            .parse::<u32>()
            .ok()
            .filter(|l| (1..=PAGE_MAX).contains(l))
            .ok_or(ErreurApi::RequeteInvalide)?,
        Some(_) => return Err(ErreurApi::RequeteInvalide),
    };
    let page = lister_pieces(tx, apres, limite).await?;
    let suivant = (page.len() == limite as usize)
        .then(|| page.last().map(|p| p.id.to_string()))
        .flatten();
    let ids: Vec<Uuid> = page.iter().map(|p| p.id).collect();
    let etats = etats_courants(tx, &ids).await?;
    let vue = VuePage {
        pieces: page
            .iter()
            .map(|p| VuePiece::new(dossier, p).avec_traitement(etats.get(&p.id)))
            .collect(),
        suivant,
    };
    Ok(Resultat {
        reponse: Json(vue).into_response(),
        traces: Vec::new(),
    })
}

/// Pièce du chemin (`{piece}`) : 400 si ce n'est pas un UUID, 404 si elle n'est pas dans le
/// dossier du contexte.
pub(super) async fn piece_du_chemin(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Piece, ErreurApi> {
    let id = id_chemin(requete.chemin, "piece")?;
    lire_piece(tx, id).await?.ok_or(ErreurApi::Introuvable)
}

/// Téléchargement : la version écrite de l'objet, relue en entier, son empreinte **recalculée**
/// ([`relire`]). Écart (objet altéré, remplacé ou absent) : refus, alerte au journal technique et
/// entrée au journal d'audit, validée malgré le refus (F3.1).
async fn telecharger(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let piece = piece_du_chemin(tx, requete).await?;
    // Une pièce en quarantaine (antivirus : infectée ou sans verdict fiable) n'est jamais servie,
    // pas même à son déposant (ADR 0035 point 5). Lecture sous RLS, avant tout accès à l'objet.
    if etat_courant(tx, piece.id)
        .await?
        .is_some_and(|e| e.etat == EtatTraitement::Quarantaine)
    {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::PieceEnQuarantaine,
            nombre: None,
        });
    }
    Ok(match relire(dossier, requete, &piece).await? {
        Ok(octets) => Resultat {
            reponse: piece_jointe(&piece, octets),
            traces: Vec::new(),
        },
        Err(alerte) => alerte,
    })
}

/// Réponse de téléchargement : toujours en pièce jointe (RFC 6266), type de la signature
/// (`application/octet-stream` pour un relevé texte, jamais rendu : ADR 0034 point 4),
/// `nosniff` ; la CSP `sandbox; default-src 'none'` de l'API est posée par
/// [`crate::serveur::entetes`].
fn piece_jointe(piece: &Piece, octets: Vec<u8>) -> Response {
    let nom = match &piece.nom_origine {
        Some(nom) => nom_telecharge(nom, piece.type_piece),
        None => format!("piece-{}.{}", piece.id, piece.type_piece.extension()),
    };
    let mut reponse = (StatusCode::OK, octets).into_response();
    let entetes = reponse.headers_mut();
    entetes.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(piece.type_piece.mime_servi()),
    );
    if let Ok(valeur) = HeaderValue::from_str(&disposition(&nom)) {
        entetes.insert(header::CONTENT_DISPOSITION, valeur);
    } else {
        entetes.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
    entetes.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    reponse
}

/// Nom proposé au téléchargement : le nom d'origine, terminé par l'extension du **type
/// reconnu** (ajoutée si elle manque) : un PDF déposé sous `facture.cmd` est servi sous
/// `facture.cmd.pdf`, jamais sous un nom qu'un système ouvrirait comme exécutable.
fn nom_telecharge(nom: &str, type_piece: TypePiece) -> String {
    let minuscule = nom.to_lowercase();
    let admises: &[&str] = match type_piece {
        TypePiece::Jpeg => &[".jpg", ".jpeg"],
        TypePiece::Pdf => &[".pdf"],
        TypePiece::Png => &[".png"],
        TypePiece::NoteOd => &[".txt"],
        TypePiece::Texte => &[".csv"],
    };
    if admises.iter().any(|e| minuscule.ends_with(e)) {
        nom.to_owned()
    } else {
        format!("{nom}.{}", type_piece.extension())
    }
}

/// `Content-Disposition: attachment` (RFC 6266) : `filename` de repli en ASCII sûr, puis
/// `filename*` en UTF-8 encodé selon RFC 8187.
fn disposition(nom: &str) -> String {
    let repli: String = nom
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '(' | ')' | ',') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encode = String::new();
    for o in nom.bytes() {
        if o.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&o) {
            encode.push(char::from(o));
        } else {
            let _ = write!(encode, "%{o:02X}");
        }
    }
    format!("attachment; filename=\"{repli}\"; filename*=UTF-8''{encode}")
}

// --- Écart ------------------------------------------------------------------------------------

/// Corps de l'écart.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsEcart {
    motif: String,
    /// Motif destiné au client, **obligatoire** pour une pièce déposée par le portail (le client
    /// voit son refus), interdit sinon (L4 PR 13a, ADR 0042).
    #[serde(default)]
    motif_client: Option<CorpsMotifClient>,
}

/// Motif d'un refus montré au client : code d'une liste fermée, texte court facultatif.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsMotifClient {
    code: String,
    #[serde(default)]
    texte: Option<String>,
}

/// Longueur maximale du texte destiné au client, en octets (contrainte de `0662`).
const MOTIF_CLIENT_OCTETS_MAX: usize = 500;

impl CorpsMotifClient {
    /// Code de la liste fermée, texte court sans caractère de contrôle ni de direction : sinon 400.
    fn valider(&self) -> Result<(&str, Option<&str>), ErreurApi> {
        if !crate::base::portail::MOTIFS_CLIENT.contains(&self.code.as_str()) {
            return Err(ErreurApi::RequeteInvalide);
        }
        let texte = self
            .texte
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        if let Some(t) = texte
            && (t.len() > MOTIF_CLIENT_OCTETS_MAX || !crate::pieces::texte_sur(t))
        {
            return Err(ErreurApi::RequeteInvalide);
        }
        Ok((&self.code, texte))
    }
}

/// Écart d'une pièce déposée par erreur : elle disparaît des listes, reste téléchargeable et
/// stockée sous verrou jusqu'au terme de sa rétention. Une pièce déjà écartée est absente.
async fn ecarter(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(corps) =
        Json::<CorpsEcart>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let motif = motif(&corps.motif)?;
    let id = id_chemin(requete.chemin, "piece")?;
    // Pièce du portail : le client voit son sort, donc un motif qui lui est destiné (ADR 0042).
    let du_portail = crate::base::portail::est_piece_du_portail(tx, id).await?;
    let motif_client = match (&corps.motif_client, du_portail) {
        (Some(m), true) => Some(m.valider()?),
        (None, false) => None,
        _ => return Err(ErreurApi::RequeteInvalide),
    };
    let instant = maintenant();
    let piece = match ecarter_piece(tx, id, &motif, instant).await? {
        IssueEcart::Ecartee(piece) => piece,
        IssueEcart::Absente => return Err(ErreurApi::Introuvable),
        // Pièce liée à un brouillon : elle justifie une saisie en cours.
        IssueEcart::Liee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceLiee,
                nombre: None,
            });
        }
    };
    if let Some((code, texte)) = motif_client {
        crate::base::portail::ecrire_refus(tx, piece.id, code, texte, instant).await?;
    }
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece.id);
    trace.motif = Some(motif);
    trace
        .champs
        .push(("ecartee", Some("non".to_owned()), Some("oui".to_owned())));
    if let Some((code, _)) = motif_client {
        // Le code (liste fermée) seul est audité ; le texte libre reste dans la table (effaçable).
        trace
            .champs
            .push(("motif_client", None, Some(code.to_owned())));
    }
    Ok(Resultat {
        reponse: Json(VuePiece::new(dossier, &piece)).into_response(),
        traces: vec![trace],
    })
}

/// Libération d'une pièce de la quarantaine : un humain autorisé, un motif obligatoire, une
/// transition `quarantaine -> manuelle` (code `liberee`) et une entrée d'audit chaînée (acteur,
/// motif, états avant et après : aucun nom de fichier ni contenu). La pièce n'entre jamais dans le
/// pipeline d'IA : elle est servie comme une pièce en traitement manuel.
async fn liberer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(CorpsEcart {
        motif: texte,
        motif_client,
    }) = Json::<CorpsEcart>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    if motif_client.is_some() {
        return Err(ErreurApi::RequeteInvalide);
    }
    let motif = motif(&texte)?;
    let id = id_chemin(requete.chemin, "piece")?;
    let piece = lire_piece(tx, id).await?.ok_or(ErreurApi::Introuvable)?;
    // Une pièce écartée est hors des listes : absente ici comme pour l'écart.
    if piece.ecart.is_some() {
        return Err(ErreurApi::Introuvable);
    }
    let courant = match liberer_quarantaine(tx, id, maintenant()).await? {
        IssueLiberation::Liberee(courant) => courant,
        IssueLiberation::NonEnQuarantaine => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceHorsQuarantaine,
                nombre: None,
            });
        }
    };
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", id);
    trace.motif = Some(motif);
    trace.champs.push((
        "traitement",
        Some(EtatTraitement::Quarantaine.nom().to_owned()),
        Some(format!(
            "{}:{}",
            courant.etat.nom(),
            crate::base::traitement::CODE_LIBEREE
        )),
    ));
    Ok(Resultat {
        reponse: Json(VuePiece::new(dossier, &piece).avec_traitement(Some(&courant)))
            .into_response(),
        traces: vec![trace],
    })
}

/// Retraitement d'une pièce en traitement manuel : une nouvelle tentative (`manuelle -> recue`,
/// tâche `analyse` dans la même transaction), un motif obligatoire, une entrée d'audit chaînée. Une
/// pièce qui sort de la quarantaine (code `liberee`) n'entre jamais dans le pipeline d'IA ; une
/// pièce hors traitement manuel est en cours de traitement ; sans pipeline d'analyse actif, la
/// tentative ne serait jamais prise. Dans ces trois cas : `409 piece_non_retraitable`.
async fn retraiter(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let pieces = service(requete)?;
    parametres(requete.parametres, &[])?;
    let Json(CorpsEcart {
        motif: texte,
        motif_client,
    }) = Json::<CorpsEcart>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    if motif_client.is_some() {
        return Err(ErreurApi::RequeteInvalide);
    }
    let motif = motif(&texte)?;
    let id = id_chemin(requete.chemin, "piece")?;
    let piece = lire_piece(tx, id).await?.ok_or(ErreurApi::Introuvable)?;
    if piece.ecart.is_some() {
        return Err(ErreurApi::Introuvable);
    }
    let non_retraitable = || ErreurApi::Conflit {
        motif: MotifConflit::PieceNonRetraitable,
        nombre: None,
    };
    if !pieces.analyse_active() {
        return Err(non_retraitable());
    }
    let avant = etat_courant(tx, id).await?.ok_or_else(non_retraitable)?;
    if avant.etat != EtatTraitement::Manuelle
        || avant.code.as_deref() == Some(crate::base::traitement::CODE_LIBEREE)
    {
        return Err(non_retraitable());
    }
    if !recevoir_piece(tx, id, maintenant()).await? {
        return Err(non_retraitable());
    }
    let apres = etat_courant(tx, id).await?.ok_or_else(non_retraitable)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", id);
    trace.motif = Some(motif);
    trace.champs.push((
        "traitement",
        Some(format!(
            "{}:{}",
            avant.etat.nom(),
            avant.code.as_deref().unwrap_or("")
        )),
        Some(format!("{}:{}", apres.etat.nom(), apres.tentative)),
    ));
    Ok(Resultat {
        reponse: Json(VuePiece::new(dossier, &piece).avec_traitement(Some(&apres))).into_response(),
        traces: vec![trace],
    })
}

/// Une ligne d'historique (états et codes stables ; jamais un contenu).
#[derive(Serialize)]
struct VueTransition {
    rang: i32,
    tentative: i32,
    etat: String,
    code: Option<String>,
    cree_le: String,
}

/// Historique des états de traitement de la pièce, du plus ancien au plus récent, borné.
async fn traitement(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    // Une pièce écartée reste consultable (comme son contenu) : l'historique est un fait.
    let piece = piece_du_chemin(tx, requete).await?;
    let lignes = crate::base::extraction::historique(tx, piece.id, HISTORIQUE_MAX).await?;
    let mut vue = Vec::with_capacity(lignes.len());
    for t in lignes {
        vue.push(VueTransition {
            rang: t.rang,
            tentative: t.tentative,
            etat: t.etat,
            code: t.code,
            cree_le: t
                .cree_le
                .format(&time::format_description::well_known::Rfc3339)
                .map_err(|_| ErreurApi::Interne(CategorieErreur::Stockage))?,
        });
    }
    Ok(Resultat {
        reponse: Json(vue).into_response(),
        traces: Vec::new(),
    })
}

/// Transitions rendues au plus (une pièce en compte quelques-unes par tentative).
const HISTORIQUE_MAX: i64 = 200;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parametres_stricts() {
        let lus = parametres(
            Some("nom=Facture%20n%C2%B01+mars.pdf&doublon=confirme"),
            &["nom", "doublon"],
        )
        .unwrap();
        assert_eq!(valeur(&lus, "nom"), Some("Facture n°1 mars.pdf"));
        assert_eq!(valeur(&lus, "doublon"), Some("confirme"));
        for refuse in [
            "nom=a&nom=b",
            "autre=1",
            "nom",
            "nom=%FF",
            "nom=%2",
            "nom=%G0",
        ] {
            assert_eq!(
                parametres(Some(refuse), &["nom", "doublon"]),
                Err(ErreurApi::RequeteInvalide),
                "{refuse}"
            );
        }
        assert_eq!(parametres(None, &[]), Ok(vec![]));
    }

    #[test]
    fn noms_et_motifs() {
        assert!(nom_origine("relevé.pdf").is_ok());
        assert!(nom_origine("").is_err());
        assert!(nom_origine("a\nb.pdf").is_err());
        assert!(nom_origine("facture\u{202E}fdp.cmd").is_err());
        assert!(nom_origine("a\u{2028}b.pdf").is_err());
        assert!(nom_origine("a\u{2029}b.pdf").is_err());
        assert!(nom_origine("a\u{200B}b.pdf").is_err());
        assert!(motif("Dépôt\u{202E}").is_err());
        assert!(nom_origine(&"a".repeat(256)).is_err());
        assert!(motif("Dépôt en double").is_ok());
        assert!(motif("   ").is_err());
        assert!(motif("a\u{7}").is_err());
    }

    #[test]
    fn l_extension_suit_le_type_reconnu() {
        for (nom, type_piece, attendu) in [
            ("facture.cmd", TypePiece::Pdf, "facture.cmd.pdf"),
            ("facture.hta", TypePiece::Pdf, "facture.hta.pdf"),
            ("Facture.PDF", TypePiece::Pdf, "Facture.PDF"),
            ("photo.png", TypePiece::Pdf, "photo.png.pdf"),
            ("photo.JPEG", TypePiece::Jpeg, "photo.JPEG"),
            ("photo.jpg", TypePiece::Jpeg, "photo.jpg"),
            ("scan", TypePiece::Png, "scan.png"),
            (
                "note-od-2026-11-30.txt",
                TypePiece::NoteOd,
                "note-od-2026-11-30.txt",
            ),
            ("pdf", TypePiece::Pdf, "pdf.pdf"),
        ] {
            assert_eq!(nom_telecharge(nom, type_piece), attendu, "{nom}");
        }
    }

    #[test]
    fn disposition_rfc_6266() {
        assert_eq!(
            disposition("Facture n°1 \"mars\".pdf"),
            "attachment; filename=\"Facture n_1 _mars_.pdf\"; \
             filename*=UTF-8''Facture%20n%C2%B01%20%22mars%22.pdf"
        );
        assert_eq!(
            disposition("../../etc/passwd;x"),
            "attachment; filename=\".._.._etc_passwd_x\"; filename*=UTF-8''..%2F..%2Fetc%2Fpasswd%3Bx"
        );
    }

    #[test]
    fn seul_le_depot_a_des_limites_propres() {
        assert_eq!(limites(Cas::Deposer, None), None);
        for cas in [
            Cas::CreerInterne,
            Cas::Lister,
            Cas::Telecharger,
            Cas::Ecarter,
        ] {
            assert_eq!(limites(cas, None), None);
        }
    }
}
