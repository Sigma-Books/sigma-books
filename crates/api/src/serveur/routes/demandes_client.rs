//! Demandes du cabinet au client (L4, PR 13b-1 ; spec §9.6, §19 et §20 ; ADR 0042 point 3) : le
//! cabinet groupe des lignes de relevé « à justifier » (ou pose une question libre) dans une
//! demande adressée à **un** client affecté au dossier, la lit et l'annule. Le client la lit par
//! `routes::portail` (`GET .../portail/demandes`) ; sa réponse est la PR 13b-2.
//!
//! Moteurs de référence (ouverts le 2026-12-28) : aucun n'a de demande de justification au client
//! (voir `migrations/0671_demande_client.sql`) ; **choix Sigma**, borné par la spec §9.6.
//!
//! # Ce que la demande divulgue au client
//! Le **minimum** pour reconnaître un mouvement : date, montant signé, devise, libellé (nettoyé et
//! borné, [`libelle_pour_client`]), copiés à la création : le client ne lit jamais `ligne_releve`
//! (ni solde, ni référence, ni tiers, ni compte de trésorerie). Le libellé vient d'un fichier de
//! relevé, donnée non fiable : il n'est jamais interprété, jamais rendu en HTML.
//!
//! # Contrôles de création
//! Client **affecté** au dossier (affectation vivante) ; lignes **du dossier** et « **à justifier** »
//! au sens de L3 (`docs/lots/L3.md:56`, spec §9.6 : la dernière proposition de la ligne a pour
//! contrepartie le **compte d'attente** désigné par le dossier et il en reste un **résiduel de
//! lettrage** ou un brouillon : statut `a_justifier` de `routes/releves/import.rs`, prédicat
//! partagé, PR 13b-5) ; le pointage bancaire de la ligne n'y change rien. Le montant copié pour le
//! client est celui **restant à justifier** : le montant de la ligne tant que l'attente n'est pas
//! reclassée, le **résiduel d'attente** si elle l'est en partie (jamais le résiduel du pointage,
//! même si la ligne est
//! pointée en tout ou partie). Une ligne n'est dans qu'**une** demande non close à la fois ;
//! plafonds d'instance (lignes par demande, demandes non closes par dossier, menace F3.4).
//! Création **idempotente** : la clé `cle` (UUID tiré par l'appelant) rejoue la demande déjà créée
//! (même motif que le dépôt du portail, `0662`). Le choix des lignes est celui du comptable ; le
//! tableau des mouvements à justifier de la spec §9.6 est la PR 13b-4 (`L4.md`).
//!
//! # Audit
//! Création et annulation sont inscrites à l'audit du dossier : identifiant, nature, destinataire
//! (identifiant), nombre de lignes ; **jamais** le message ni un libellé.
//!
//! # Droits
//! Une seule action Cedar, `CreerDemandeClient` (administrateur, valideur, collaborateur : spec §20
//! amendée, C14), pour créer, lire et annuler : « gérer les demandes au client » (choix Sigma ; la
//! spec ne distingue pas la lecture). L'auditeur n'a aucune de ces routes.

use std::collections::BTreeSet;

use authz::{Action, Role};
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use integrite::Empreinte;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::pieces::{parametres, valeur};
use super::{ActionRoute, CasUsage, Methode, Module, Portee, Requete, Resultat, Route};
use crate::base::audit::PorteeAudit;
use crate::base::demandes_client::{
    DemandeLue, NouvelleDemande, NouvelleLigne, client_affecte, cloturer_demande, demande_existe,
    demande_par_cle, devise_pour_client, empreinte_demande, inserer_demande, libelle_pour_client,
    lignes_candidates, lignes_deja_demandees, lire_demande, lister_demandes,
    nombre_demandes_ouvertes,
};
use crate::base::mouvements_justifier::{
    ETATS, Filtres, Groupe, LigneTableau, Tableau, filtre_connu, tableau,
};
use crate::base::organisation::{lire_appartenance, lire_dossier_visible};
use crate::base::reponses_client::{
    ReponseArchivee, essayer_verrou_reponses, lier_piece, lister_reponses, nombre_reponses,
    pieces_citees_vues, pieces_des_reponses, reponse_de_la_demande, reponses_sans_piece,
};
use crate::base::{TransactionTenant, ouvrir_transaction_lecture};
use crate::pieces::interne;
use crate::pieces::reponse_client::{Contenu, ReponseClient};
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit};
use crate::serveur::pipeline::{DossierAutorise, Garde, id_chemin};

/// Taille d'une page de la liste, par défaut et au plus.
const PAGE_PAR_DEFAUT: i64 = 50;
const PAGE_MAX: u64 = 100;
/// Longueur maximale du message du cabinet, en octets (celle de la table).
const MESSAGE_MAX: usize = 2000;

/// Cas d'usage du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cas {
    /// Liste des demandes du dossier.
    Lister,
    /// Une demande.
    Lire,
    /// Création d'une demande.
    Creer,
    /// Annulation d'une demande non close.
    Annuler,
    /// Réponses du client à une demande (PR 13b-2).
    Reponses,
    /// Matérialisation d'une réponse en pièce interne WORM (PR 13b-2b-1).
    Materialiser,
    /// Clôture « traitée » d'une demande répondue (PR 13b-2).
    Clore,
    /// Tableau des mouvements à justifier, ligne par ligne et par période, en lecture seule
    /// (PR 13b-4).
    Mouvements,
}

/// Tranche du module (aucun champ de journal propre).
pub const MODULE: Module = Module {
    nom: "demandes_client",
    routes: ROUTES,
    champs_journal: &[],
};

const fn route(methode: Methode, chemin: &'static str, cas: Cas) -> Route {
    Route {
        methode,
        chemin,
        action: ActionRoute::Cabinet(Action::CreerDemandeClient),
        portee: Portee::Dossier,
        cas_usage: CasUsage::DemandesClient(cas),
    }
}

/// Routes du module, toutes sous `CreerDemandeClient`.
pub const ROUTES: &[Route] = &[
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client",
        Cas::Lister,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client",
        Cas::Creer,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client/{demande_client}",
        Cas::Lire,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client/{demande_client}/reponses",
        Cas::Reponses,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client/{demande_client}/reponses/{reponse}/piece",
        Cas::Materialiser,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client/{demande_client}/annulation",
        Cas::Annuler,
    ),
    route(
        Methode::Post,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/demandes-client/{demande_client}/cloture",
        Cas::Clore,
    ),
    route(
        Methode::Get,
        "/api/cabinets/{cabinet}/dossiers/{dossier}/mouvements-a-justifier",
        Cas::Mouvements,
    ),
];

// --- Corps et vues -----------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsDemande {
    /// Client destinataire (affecté au dossier).
    client: Uuid,
    /// `mouvements` (lignes « à justifier ») ou `question` (texte libre).
    nature: String,
    /// Lignes de relevé à justifier (nature `mouvements` : une à `demande_lignes_max`).
    #[serde(default)]
    lignes: Vec<Uuid>,
    /// Texte destiné au client : obligatoire pour une question, facultatif sinon.
    #[serde(default)]
    message: Option<String>,
    /// Clé d'idempotence (UUID tiré par l'appelant, valable pour lui et ce dossier) : rejouer la
    /// même demande avec la même clé rend la demande déjà créée (200), pas un doublon.
    cle: Uuid,
}

#[derive(Debug, Serialize)]
struct VueLigne {
    rang: i16,
    date: String,
    montant: String,
    devise: Option<String>,
    libelle: String,
}

#[derive(Debug, Serialize)]
struct VueDemande {
    id: String,
    client: String,
    nature: String,
    message: Option<String>,
    /// `ouverte` (aucune réponse), `repondue` (au moins une réponse, pas close), `annulee` ou
    /// `traitee`.
    etat: String,
    /// Nombre de réponses du client.
    reponses: i64,
    creee_le: String,
    creee_par: String,
    lignes: Vec<VueLigne>,
}

fn vue(d: &DemandeLue) -> VueDemande {
    VueDemande {
        id: d.id.to_string(),
        client: d.client.to_string(),
        nature: d.nature.clone(),
        message: d.message.clone(),
        etat: d.cloture.clone().unwrap_or_else(|| {
            if d.reponses > 0 {
                "repondue"
            } else {
                "ouverte"
            }
            .to_owned()
        }),
        reponses: d.reponses,
        creee_le: interne::instant(d.cree_le),
        creee_par: d.cree_par.to_string(),
        lignes: d
            .lignes
            .iter()
            .map(|l| VueLigne {
                rang: l.rang,
                date: interne::date(l.date),
                montant: l.montant.clone(),
                devise: l.devise.clone(),
                libelle: l.libelle.clone(),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
struct VuePage {
    demandes: Vec<VueDemande>,
    suivant: Option<String>,
}

// --- Exécution ---------------------------------------------------------------------------------

/// Exécute un cas d'usage du module dans la transaction du pipeline.
pub(crate) async fn executer(
    cas: Cas,
    tx: &mut TransactionTenant,
    garde: &Garde,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let dossier_id = tx.contexte().id_dossier().ok_or(ErreurApi::Introuvable)?;
    // Le dossier doit être visible de l'appelant (affectation) : 404 sinon.
    let dossier = lire_dossier_visible(tx, dossier_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let dossier = garde.dossier_du_chemin(dossier)?;
    // Défense en profondeur : le rôle lu en base, en plus de la décision de Cedar.
    exiger_role(tx).await?;
    match cas {
        Cas::Lister => lister(tx, requete).await,
        Cas::Lire => lire(tx, requete).await,
        Cas::Creer => creer(tx, &dossier, requete).await,
        Cas::Annuler => annuler(tx, &dossier, requete).await,
        Cas::Reponses => reponses(tx, requete).await,
        Cas::Materialiser => materialiser(tx, &dossier, requete).await,
        Cas::Clore => clore(tx, &dossier, requete).await,
        Cas::Mouvements => mouvements(tx, requete).await,
    }
}

async fn exiger_role(tx: &mut TransactionTenant) -> Result<(), ErreurApi> {
    let appartenance = lire_appartenance(tx)
        .await?
        .filter(|a| a.actif)
        .ok_or(ErreurApi::Introuvable)?;
    if [Role::Administrateur, Role::Valideur, Role::Collaborateur]
        .iter()
        .any(|r| r.nom() == appartenance.role)
    {
        Ok(())
    } else {
        Err(ErreurApi::Interdit)
    }
}

fn donnee() -> ErreurApi {
    ErreurApi::Interne(CategorieErreur::Donnee)
}

fn conflit(motif: MotifConflit, nombre: Option<u32>) -> ErreurApi {
    ErreurApi::Conflit { motif, nombre }
}

fn instant(requete: &Requete<'_>) -> time::OffsetDateTime {
    requete.horloge.maintenant()
}

async fn lister(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["apres", "limite", "client"])?;
    let apres = valeur(&lus, "apres")
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    let client = valeur(&lus, "client")
        .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
        .transpose()?;
    let limite = match valeur(&lus, "limite") {
        None => PAGE_PAR_DEFAUT,
        Some(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=PAGE_MAX).contains(n))
            .and_then(|n| i64::try_from(n).ok())
            .ok_or(ErreurApi::RequeteInvalide)?,
    };
    let demandes = lister_demandes(tx, client, false, apres, limite).await?;
    let suivant = (i64::try_from(demandes.len()).is_ok_and(|n| n == limite))
        .then(|| demandes.last().map(|d| d.id.to_string()))
        .flatten();
    Ok(Resultat::lecture(
        Json(VuePage {
            demandes: demandes.iter().map(vue).collect(),
            suivant,
        })
        .into_response(),
    ))
}

#[derive(Debug, Serialize)]
struct VuePeriode {
    id: String,
    debut: String,
    fin: String,
    exercice: String,
}

#[derive(Debug, Serialize)]
struct VueGroupe {
    /// Période comptable du dossier ; absente : mouvements datés hors de toute période.
    periode: Option<VuePeriode>,
    /// Trois lettres : celle du fichier, ou la devise du dossier si le fichier n'en dit pas ;
    /// absente seulement si la devise du fichier est illisible.
    devise: Option<String>,
    /// `aucune`, `ouverte`, `repondue`, `traitee` ou `annulee` (dernière demande des lignes).
    etat: String,
    lignes: i64,
    /// Somme des entrées (montants positifs).
    entrees: String,
    /// Somme des sorties (montants négatifs).
    sorties: String,
    demandes: i64,
    /// Comptes seulement : jamais le texte des réponses du client.
    reponses: i64,
    pieces: i64,
}

fn vue_groupe(g: &Groupe) -> VueGroupe {
    VueGroupe {
        periode: g.periode.as_ref().map(|p| VuePeriode {
            id: p.id.to_string(),
            debut: interne::date(p.debut),
            fin: interne::date(p.fin),
            exercice: p.exercice.clone(),
        }),
        devise: g.devise.clone(),
        etat: g.etat.clone(),
        lignes: g.lignes,
        entrees: g.entrees.clone(),
        sorties: g.sorties.clone(),
        demandes: g.demandes,
        reponses: g.reponses,
        pieces: g.pieces,
    }
}

#[derive(Debug, Serialize)]
struct VueCompteTresorerie {
    id: String,
    nom: String,
    /// Numéro du compte comptable du compte de trésorerie.
    compte: String,
    /// Code du journal du compte de trésorerie.
    journal: String,
}

#[derive(Debug, Serialize)]
struct VueAlerte {
    champ: String,
    code: String,
}

/// Une ligne à justifier. Le libellé est un texte du fichier de relevé : **réservé au cabinet**,
/// toujours accompagné de ses alertes, jamais rendu sans elles (F7.6).
#[derive(Debug, Serialize)]
struct VueLigneTableau {
    id: String,
    date: String,
    /// Montant **restant à justifier**, décimal signé (positif pour une entrée, négatif pour une
    /// sortie) : celui de la ligne, ou le résiduel d'attente après un reclassement partiel.
    montant: String,
    /// Montant de la ligne de relevé (différent de `montant` après un reclassement partiel).
    montant_releve: String,
    /// Trois lettres : celle du fichier, ou la devise du dossier si le fichier n'en dit pas ;
    /// absente seulement si la devise du fichier est illisible.
    devise: Option<String>,
    libelle: String,
    alertes: Vec<VueAlerte>,
    compte_tresorerie: Option<VueCompteTresorerie>,
    /// Période comptable du dossier, absente : date hors de toute période.
    periode: Option<String>,
    /// `aucune`, `ouverte`, `repondue`, `traitee` ou `annulee` (dernière demande de la ligne).
    etat: String,
    /// Dernière demande qui cite la ligne.
    demande: Option<String>,
}

fn vue_ligne_tableau(l: &LigneTableau) -> VueLigneTableau {
    VueLigneTableau {
        id: l.id.to_string(),
        date: interne::date(l.date),
        montant: l.montant.clone(),
        montant_releve: l.montant_releve.clone(),
        devise: l.devise.clone(),
        libelle: l.libelle.clone(),
        alertes: l
            .alertes
            .split(',')
            .filter_map(|a| a.split_once(':'))
            .map(|(champ, code)| VueAlerte {
                champ: champ.to_owned(),
                code: code.to_owned(),
            })
            .collect(),
        compte_tresorerie: l.compte_tresorerie.as_ref().map(|c| VueCompteTresorerie {
            id: c.id.to_string(),
            nom: c.nom.clone(),
            compte: c.numero.clone(),
            journal: c.journal.clone(),
        }),
        periode: l.periode.map(|p| p.to_string()),
        etat: l.etat.clone(),
        demande: l.demande.map(|d| d.to_string()),
    }
}

#[derive(Debug, Serialize)]
struct VueTableau {
    /// Synthèse par période, devise et état : mêmes filtres que les lignes.
    synthese: Vec<VueGroupe>,
    /// Faux si la synthèse a été tronquée (plus de groupes que le plafond).
    synthese_complete: bool,
    /// Une page de lignes, par date puis identifiant.
    lignes: Vec<VueLigneTableau>,
    /// Nombre de lignes qui répondent aux filtres.
    total: i64,
    /// Curseur `apres` de la page suivante, absent à la dernière.
    suivant: Option<String>,
}

/// Curseur de page : `AAAA-MM-JJ_<identifiant de la ligne>`.
fn lire_curseur(texte: &str) -> Result<(time::Date, Uuid), ErreurApi> {
    let (date, id) = texte.split_once('_').ok_or(ErreurApi::RequeteInvalide)?;
    Ok((
        interne::lire_date(date).map_err(|_| ErreurApi::RequeteInvalide)?,
        Uuid::try_parse(id).map_err(|_| ErreurApi::RequeteInvalide)?,
    ))
}

/// Lectures du tableau dans la transaction `tx` (un seul instantané) ; `None` si l'exercice ou la
/// période n'est pas de ce dossier.
async fn lire_tableau(
    tx: &mut TransactionTenant,
    exercice: Option<Uuid>,
    periode: Option<Uuid>,
    filtres: Filtres<'_>,
    limite: i64,
    apres: Option<(time::Date, Uuid)>,
) -> Result<Option<Tableau>, ErreurApi> {
    if !filtre_connu(tx, exercice, periode).await? {
        return Ok(None);
    }
    Ok(Some(tableau(tx, filtres, limite, apres).await?))
}

/// Tableau des mouvements à justifier (spec §9.6 ; PR 13b-4) : lecture seule, **ligne par ligne**
/// (page bornée par `limite`, curseur `apres`, ordre `date, id`) et synthèse par période, devise et
/// état ; filtres `exercice`, `periode`, `etat` et `devise`.
async fn mouvements(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(
        requete.parametres,
        &["exercice", "periode", "etat", "devise", "limite", "apres"],
    )?;
    let uuid = |nom| {
        valeur(&lus, nom)
            .map(|v| Uuid::try_parse(v).map_err(|_| ErreurApi::RequeteInvalide))
            .transpose()
    };
    let (exercice, periode) = (uuid("exercice")?, uuid("periode")?);
    let etat = valeur(&lus, "etat")
        .map(|v| {
            ETATS
                .iter()
                .copied()
                .find(|e| *e == v)
                .ok_or(ErreurApi::RequeteInvalide)
        })
        .transpose()?;
    // Même lecture de la devise que les propositions : espaces et casse tolérées, trois lettres.
    let devise = valeur(&lus, "devise")
        .map(|v| {
            let d = v.trim().to_ascii_uppercase();
            (d.len() == 3 && d.bytes().all(|c| c.is_ascii_uppercase()))
                .then_some(d)
                .ok_or(ErreurApi::RequeteInvalide)
        })
        .transpose()?;
    let limite = match valeur(&lus, "limite") {
        None => PAGE_PAR_DEFAUT,
        Some(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=PAGE_MAX).contains(n))
            .and_then(|n| i64::try_from(n).ok())
            .ok_or(ErreurApi::RequeteInvalide)?,
    };
    let apres = valeur(&lus, "apres").map(lire_curseur).transpose()?;
    // Instantané unique (`REPEATABLE READ`, lecture seule) : la synthèse, le total et la page
    // viennent du même état, même si une écriture est validée entre les trois lectures.
    let mut instantane = ouvrir_transaction_lecture(requete.pool, *tx.contexte()).await?;
    let lu = lire_tableau(
        &mut instantane,
        exercice,
        periode,
        Filtres {
            exercice,
            periode,
            etat,
            devise: devise.as_deref(),
        },
        limite,
        apres,
    )
    .await;
    instantane.annuler().await?;
    // Un exercice ou une période qui n'est pas de ce dossier : 404 uniforme.
    let t = lu?.ok_or(ErreurApi::Introuvable)?;
    Ok(Resultat::lecture(
        Json(VueTableau {
            synthese: t.groupes.iter().map(vue_groupe).collect(),
            synthese_complete: t.complete,
            lignes: t.lignes.iter().map(vue_ligne_tableau).collect(),
            total: t.total,
            suivant: t
                .suivant
                .map(|(date, id)| format!("{}_{id}", interne::date(date))),
        })
        .into_response(),
    ))
}

async fn lire(tx: &mut TransactionTenant, requete: &Requete<'_>) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "demande_client")?;
    let demande = lire_demande(tx, id).await?.ok_or(ErreurApi::Introuvable)?;
    Ok(Resultat::lecture(Json(vue(&demande)).into_response()))
}

/// Message du cabinet : borné, non blanc, sans caractère de contrôle, de format ni bidirectionnel.
fn message_valide(message: Option<String>) -> Result<Option<String>, ErreurApi> {
    match message {
        None => Ok(None),
        Some(m) => {
            if m.trim().is_empty() || m.len() > MESSAGE_MAX || !crate::pieces::texte_sur(&m) {
                return Err(ErreurApi::RequeteInvalide);
            }
            Ok(Some(m))
        }
    }
}

/// Rejeu d'une création : même clé et même contenu, la demande déjà créée (200) ; même clé et autre
/// contenu, 409. `None` : clé inconnue de cet auteur dans ce dossier.
async fn rejouer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    auteur: Uuid,
    cle: Uuid,
    empreinte: &[u8; 32],
) -> Result<Option<Resultat>, ErreurApi> {
    let Some((existante, connue)) = demande_par_cle(tx, auteur, cle).await? else {
        return Ok(None);
    };
    if connue != empreinte.as_slice() {
        return Err(conflit(MotifConflit::CleDemandeAutreContenu, None));
    }
    let lue = lire_demande(tx, existante).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "demande_client",
        existante,
    );
    trace.donnees.push(("issue", "rejeu".to_owned()));
    Ok(Some(Resultat {
        reponse: (StatusCode::OK, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    }))
}

async fn creer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let Json(c) =
        Json::<CorpsDemande>::from_bytes(requete.corps).map_err(|_| ErreurApi::RequeteInvalide)?;
    let reglages = requete.portail;
    let message = message_valide(c.message)?;
    // Nature et lignes : `mouvements` = 1 à N lignes sans doublon ; `question` = texte seul.
    let nature = match c.nature.as_str() {
        "mouvements" => {
            let distinctes: BTreeSet<Uuid> = c.lignes.iter().copied().collect();
            if c.lignes.is_empty()
                || c.lignes.len() > reglages.demande_lignes_max
                || distinctes.len() != c.lignes.len()
            {
                return Err(ErreurApi::RequeteInvalide);
            }
            "mouvements"
        }
        "question" => {
            if !c.lignes.is_empty() || message.is_none() {
                return Err(ErreurApi::RequeteInvalide);
            }
            "question"
        }
        _ => return Err(ErreurApi::RequeteInvalide),
    };
    // Sous le verrou du dossier (les créations d'un même dossier se suivent) : rejeu de la clé,
    // puis plafond de demandes non closes et lignes déjà demandées, relus.
    if !crate::pieces::base::verrouiller_dossier(tx).await? {
        return Err(ErreurApi::Introuvable);
    }
    let auteur = tx.contexte().id_utilisateur().uuid();
    let empreinte = empreinte_demande(c.client, nature, message.as_deref(), &c.lignes);
    if let Some(r) = rejouer(tx, dossier, auteur, c.cle, &empreinte).await? {
        return Ok(r);
    }
    // Le destinataire est un client affecté à ce dossier : sinon, comme une ressource absente.
    if !client_affecte(tx, c.client).await? {
        return Err(ErreurApi::Introuvable);
    }
    // Les lignes sont du dossier et « à justifier » (statut de L3) ; une ligne inconnue ou déjà
    // justifiée ou comptabilisée refuse la demande.
    let candidates = lignes_candidates(tx, &c.lignes).await?;
    if candidates.len() != c.lignes.len() || candidates.iter().any(|l| !l.a_justifier) {
        return Err(ErreurApi::RequeteInvalide);
    }
    if nombre_demandes_ouvertes(tx).await? >= reglages.demandes_ouvertes_max {
        return Err(conflit(
            MotifConflit::DemandeClientMax,
            u32::try_from(reglages.demandes_ouvertes_max).ok(),
        ));
    }
    if !lignes_deja_demandees(tx, &c.lignes).await?.is_empty() {
        return Err(conflit(MotifConflit::LigneDejaDemandee, None));
    }
    // Instantané dans l'ordre demandé par le cabinet.
    let mut lignes = Vec::with_capacity(c.lignes.len());
    for id in &c.lignes {
        let l = candidates.iter().find(|l| l.id == *id).ok_or_else(donnee)?;
        lignes.push(NouvelleLigne {
            ligne_releve: l.id,
            date: l.date,
            montant: l.montant.clone(),
            devise: devise_pour_client(l.devise.as_deref()),
            libelle: libelle_pour_client(&l.libelle),
        });
    }
    let id = Uuid::new_v4();
    inserer_demande(
        tx,
        &NouvelleDemande {
            id,
            client: c.client,
            nature,
            message: message.as_deref(),
            auteur,
            instant: instant(requete),
            cle: c.cle,
            empreinte,
        },
        &lignes,
    )
    .await?;
    let lue = lire_demande(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "demande_client", id);
    trace.donnees.push(("client", c.client.to_string()));
    trace.champs.push(("nature", None, Some(nature.to_owned())));
    trace
        .champs
        .push(("lignes", None, Some(lignes.len().to_string())));
    Ok(Resultat {
        reponse: (StatusCode::CREATED, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

async fn annuler(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "demande_client")?;
    if !demande_existe(tx, id).await? {
        return Err(ErreurApi::Introuvable);
    }
    // Sans attente : une réponse du client en cours fait répondre 429 (le déclencheur de `0675`
    // attendrait le même verrou).
    if !essayer_verrou_reponses(tx, id).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    // Déjà close (sous le verrou, donc définitivement) : 409 `demande_client_cloturee`, avant tout
    // contrôle des réponses.
    if lire_demande(tx, id)
        .await?
        .ok_or(ErreurApi::Introuvable)?
        .cloture
        .is_some()
    {
        return Err(conflit(MotifConflit::DemandeClientCloturee, None));
    }
    // Une demande répondue ne s'annule qu'une fois chaque réponse matérialisée en pièce interne WORM
    // (sinon l'annulation contournerait la clôture « traitée » ; la base le refuse aussi, `0675`).
    // Une demande sans réponse reste annulable.
    if reponses_sans_piece(tx, id).await? > 0 {
        return Err(conflit(MotifConflit::ReponseNonMaterialisee, None));
    }
    let par = tx.contexte().id_utilisateur().uuid();
    if !cloturer_demande(tx, id, "annulee", par, instant(requete)).await? {
        return Err(conflit(MotifConflit::DemandeClientCloturee, None));
    }
    let lue = lire_demande(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "demande_client", id);
    trace.champs.push((
        "etat",
        Some("ouverte".to_owned()),
        Some("annulee".to_owned()),
    ));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

// --- Réponses du client ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct VueMouvement {
    rang: u16,
    date: String,
    montant: String,
    devise: Option<String>,
    libelle: String,
    /// Justification du client : **donnée non fiable**, à afficher comme du texte.
    justification: String,
}

#[derive(Debug, Serialize)]
struct VuePieceJointe {
    rang: u16,
    piece: String,
    /// SHA-256 citée par l'archive (celle de la pièce, liée par clé étrangère en base).
    empreinte: String,
    /// Verdict courant du traitement de la pièce (`quarantaine` : infectée ou sans verdict fiable,
    /// jamais servie) ; absent si la pièce n'a pas été reçue par le traitement.
    etat: Option<&'static str>,
    /// Le cabinet a écarté ce justificatif depuis (la citation et l'empreinte restent archivées).
    ecartee: bool,
    /// Fin de rétention de la pièce, calculée **depuis son dépôt** (pas depuis la réponse).
    retenue_jusqu_au: String,
}

#[derive(Debug, Serialize)]
struct ListeReponses {
    reponses: Vec<VueReponseCabinet>,
}

#[derive(Debug, Serialize)]
struct VueReponseCabinet {
    id: String,
    client: String,
    recue_le: String,
    /// SHA-256 de l'archive `reponse-client-v1` (recalculée à la lecture).
    empreinte: String,
    nature: &'static str,
    /// Message du cabinet, tel que le client l'a lu.
    message: Option<String>,
    /// Pièce interne WORM de la réponse (`reponse-client-v1`), si le cabinet l'a créée.
    piece: Option<String>,
    /// Pièces que le client a déposées (route de dépôt du portail) et citées par rang de mouvement
    /// (PR 13b-2b-2) : leurs empreintes sont dans le texte archivé, donc dans la pièce interne.
    pieces_jointes: Vec<VuePieceJointe>,
    mouvements: Vec<VueMouvement>,
    /// Réponse à une question libre : **donnée non fiable**, à afficher comme du texte.
    texte: Option<String>,
}

/// Les réponses d'une demande, plus anciennes d'abord (au plus `SIGMA_PORTAIL_REPONSES_MAX`). Pour
/// chacune, l'empreinte est **recalculée** et le texte relu strictement : une archive altérée ou
/// non canonique est une erreur interne, jamais servie. La réponse est lue, jamais appliquée : elle
/// ne change le statut d'aucune ligne.
async fn reponses(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "demande_client")?;
    if !demande_existe(tx, id).await? {
        return Err(ErreurApi::Introuvable);
    }
    let mut vues = Vec::new();
    let pieces = pieces_des_reponses(tx, id).await?;
    // Toutes les archives d'abord, puis **une seule** requête pour l'écart, la rétention et le
    // verdict de toutes les pièces citées (pas une requête par pièce) ; le nombre de réponses est
    // borné par `SIGMA_PORTAIL_REPONSES_MAX` et le produit par pièces citées par `configurer`.
    let mut lues = Vec::new();
    let mut citees_ids = BTreeSet::new();
    for r in lister_reponses(tx, id).await? {
        let empreinte = verifier_archive(&r)?;
        let lue = ReponseClient::lire(&r.contenu).map_err(|_| donnee())?;
        if let Contenu::Mouvements { pieces: citees, .. } = lue.contenu() {
            citees_ids.extend(citees.iter().map(|p| p.piece));
        }
        lues.push((r, empreinte, lue));
    }
    let citees_ids: Vec<Uuid> = citees_ids.into_iter().collect();
    let vues_pieces = pieces_citees_vues(tx, &citees_ids).await?;
    for (r, empreinte, lue) in lues {
        let mut jointes = Vec::new();
        let (mouvements, texte) = match lue.contenu() {
            Contenu::Mouvements {
                mouvements,
                justifications,
                pieces: citees,
            } => {
                for p in citees {
                    let v = vues_pieces
                        .iter()
                        .find(|v| v.piece == p.piece)
                        .ok_or_else(donnee)?;
                    jointes.push(VuePieceJointe {
                        rang: p.rang,
                        piece: p.piece.to_string(),
                        empreinte: p.empreinte.to_string(),
                        etat: v.etat,
                        ecartee: v.ecartee,
                        retenue_jusqu_au: interne::instant(v.retenue_jusqu_au),
                    });
                }
                (
                    mouvements
                        .iter()
                        .zip(justifications)
                        .map(|(m, j)| VueMouvement {
                            rang: m.rang,
                            date: interne::date(m.date),
                            montant: crate::pieces::etat_rapprochement::decimal(m.montant),
                            devise: m.devise.clone(),
                            libelle: m.libelle.clone(),
                            justification: j.clone(),
                        })
                        .collect(),
                    None,
                )
            }
            Contenu::Question { texte } => (Vec::new(), Some(texte.clone())),
        };
        vues.push(VueReponseCabinet {
            id: r.id.to_string(),
            client: r.client.to_string(),
            recue_le: interne::instant(r.cree_le),
            empreinte: empreinte.to_string(),
            nature: lue.nature(),
            message: lue.message().map(str::to_owned),
            piece: pieces
                .iter()
                .find(|(reponse, _)| *reponse == r.id)
                .map(|(_, piece)| piece.to_string()),
            pieces_jointes: jointes,
            mouvements,
            texte,
        });
    }
    Ok(Resultat::lecture(
        Json(ListeReponses { reponses: vues }).into_response(),
    ))
}

/// Empreinte de l'archive, **recalculée** : une archive qui ne correspond pas à son empreinte est
/// une erreur interne et une alerte, jamais servie ni matérialisée.
fn verifier_archive(r: &ReponseArchivee) -> Result<Empreinte, ErreurApi> {
    let empreinte = Empreinte::calculer(r.contenu.as_bytes());
    if empreinte.octets().as_slice() != r.empreinte.as_slice() {
        tracing::error!(
            target: crate::serveur::journal::CIBLE,
            alerte = "reponse_client_alteree",
            "alerte de sécurité : réponse du client non conforme à son empreinte"
        );
        return Err(donnee());
    }
    Ok(empreinte)
}

#[derive(Debug, Serialize)]
struct VuePiece {
    reponse: String,
    piece: String,
    /// SHA-256 de la pièce : celle de l'archive.
    empreinte: String,
}

/// Matérialise une réponse du client en **pièce interne WORM** (conservation d'au moins dix ans,
/// ADR 0015) : le texte canonique `reponse-client-v1` de l'archive, tel que haché, devient une pièce
/// du dossier sur laquelle une écriture peut s'appuyer. **Action humaine du cabinet** (Cedar
/// `CreerDemandeClient`, rôle `sigma_application` ; jamais le portail, l'IA ni le superviseur).
/// Idempotente : une réponse déjà matérialisée rend sa pièce (200) sans en créer une seconde ; la
/// base refuse de lier une pièce d'une autre empreinte. Réponse ou demande inconnue, d'un autre
/// dossier ou d'un autre cabinet : 404. Verrou consultatif sans attente (429).
async fn materialiser(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let demande_id = id_chemin(requete.chemin, "demande_client")?;
    let reponse_id = id_chemin(requete.chemin, "reponse")?;
    if !demande_existe(tx, demande_id).await? {
        return Err(ErreurApi::Introuvable);
    }
    let reponse = reponse_de_la_demande(tx, demande_id, reponse_id)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    // Sans attente : une réponse du client, une clôture ou une autre matérialisation en cours font
    // répondre 429 (aucun objet n'est écrit avant d'avoir le verrou).
    if !essayer_verrou_reponses(tx, demande_id).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    let empreinte = verifier_archive(&reponse)?;
    let mut trace = Trace::new(
        PorteeAudit::Dossier(dossier.id()),
        "reponse_client",
        reponse_id,
    );
    trace.donnees.push(("demande", demande_id.to_string()));
    if let Some((_, piece)) = pieces_des_reponses(tx, demande_id)
        .await?
        .into_iter()
        .find(|(r, _)| *r == reponse_id)
    {
        trace.donnees.push(("issue", "rejeu".to_owned()));
        return Ok(Resultat {
            reponse: (
                StatusCode::OK,
                Json(VuePiece {
                    reponse: reponse_id.to_string(),
                    piece: piece.to_string(),
                    empreinte: empreinte.to_string(),
                }),
            )
                .into_response(),
            traces: vec![trace],
        });
    }
    // Date de la réponse dans le fuseau du dossier (jamais celle d'UTC), comme la rétention.
    let jour = dossier.contexte().date_du_jour(reponse.cree_le)?;
    let (piece, trace_piece) = super::pieces::creer_piece_interne(
        tx,
        dossier,
        requete,
        &reponse.contenu,
        format!("reponse-client-{}.txt", interne::date(jour)),
        "Réponse du client".to_owned(),
    )
    .await?;
    lier_piece(tx, reponse_id, piece.id, piece.deposee_le).await?;
    trace.donnees.push(("piece", piece.id.to_string()));
    trace
        .champs
        .push(("empreinte", None, Some(empreinte.to_string())));
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePiece {
                reponse: reponse_id.to_string(),
                piece: piece.id.to_string(),
                empreinte: empreinte.to_string(),
            }),
        )
            .into_response(),
        traces: vec![trace_piece, trace],
    })
}

/// Clôture « traitée » : le cabinet a lu les réponses, dont chacune est une pièce interne. Une demande sans réponse n'est pas
/// « traitée » (elle s'annule), une demande déjà close ne se clôt pas deux fois (409).
async fn clore(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let id = id_chemin(requete.chemin, "demande_client")?;
    let demande = lire_demande(tx, id).await?.ok_or(ErreurApi::Introuvable)?;
    if demande.cloture.is_some() {
        return Err(conflit(MotifConflit::DemandeClientCloturee, None));
    }
    // Même verrou que la réponse du client, sans attente : une réponse en cours fait répondre 429
    // (le cabinet réessaie) au lieu de bloquer une connexion du pool.
    if !essayer_verrou_reponses(tx, id).await? {
        return Err(ErreurApi::TropDeRequetes { reessayer_dans: 1 });
    }
    if nombre_reponses(tx, id).await? == 0 {
        return Err(conflit(MotifConflit::DemandeClientSansReponse, None));
    }
    // Chaque réponse est d'abord matérialisée en pièce interne WORM (la base le refuse aussi).
    if reponses_sans_piece(tx, id).await? > 0 {
        return Err(conflit(MotifConflit::ReponseNonMaterialisee, None));
    }
    let par = tx.contexte().id_utilisateur().uuid();
    if !cloturer_demande(tx, id, "traitee", par, instant(requete)).await? {
        return Err(conflit(MotifConflit::DemandeClientCloturee, None));
    }
    let lue = lire_demande(tx, id).await?.ok_or_else(donnee)?;
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "demande_client", id);
    trace.champs.push((
        "etat",
        Some("repondue".to_owned()),
        Some("traitee".to_owned()),
    ));
    Ok(Resultat {
        reponse: (StatusCode::OK, Json(vue(&lue))).into_response(),
        traces: vec![trace],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_message_est_borne_et_assaini() {
        assert!(message_valide(None).unwrap().is_none());
        assert!(
            message_valide(Some("Merci de justifier".to_owned()))
                .unwrap()
                .is_some()
        );
        for mauvais in [
            "   ".to_owned(),
            "a\u{0000}b".to_owned(),
            "a\u{202E}b".to_owned(),
            "x".repeat(MESSAGE_MAX + 1),
        ] {
            assert!(message_valide(Some(mauvais)).is_err());
        }
    }
}
