//! États de traitement et analyses des pièces (L4, PR 4 ; migrations `0607_traitement_piece.sql`
//! et `0608_analyse_piece.sql` ; ADR 0035, ADR 0039 points 1 à 3).
//!
//! Deux tables de dossier **en ajout seul** :
//! - `traitement_piece` : une ligne par **transition** d'état d'une pièce (`recue`, `analysee`,
//!   `quarantaine`, `manuelle`…), jamais modifiée ; l'état courant est la dernière ligne.
//!   [`ajouter_etat`] calcule le rang et la tentative, et refuse en Rust une transition que le
//!   déclencheur de la base refuserait aussi (seconde barrière) ;
//! - `analyse_piece` : le verdict du bac à sable et de l'antivirus d'une tentative.
//!
//! Niveau « requête » de l'isolation (ADR 0011) : chaque requête filtre par le cabinet **et** le
//! dossier du contexte de la [`TransactionTenant`], en plus de la RLS ; hors du contexte d'un
//! dossier, rien n'est lu ni écrit. La création de la tâche `analyse` de la file (ADR 0022) a lieu
//! dans la transaction qui reçoit la pièce : la tâche n'existe que si le dépôt est validé.
//!
//! Aucune donnée du contenu : des états, des codes stables (`^[a-z0-9_]{1,40}$`), des nombres.

use compta_core::MesureImage;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

/// État de traitement d'une pièce (ADR 0039 point 2). Liste fermée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EtatTraitement {
    /// Pièce reçue, analyse à faire.
    Recue,
    /// Analysée : bac à sable et antivirus sains.
    Analysee,
    /// Classée (PR 8).
    Classee,
    /// Champs extraits (PR 8).
    Extraite,
    /// Proposition au brouillard faite (PR 9).
    Proposee,
    /// Traitement manuel : le cabinet saisit la pièce comme en L2 (code stable obligatoire).
    Manuelle,
    /// Antivirus : `infecte` ou `indetermine`. Jamais servie ni envoyée au modèle.
    Quarantaine,
    /// Refusée à la classification (PR 8).
    Refusee,
}

impl EtatTraitement {
    /// Tous les états.
    pub const TOUS: [Self; 8] = [
        Self::Recue,
        Self::Analysee,
        Self::Classee,
        Self::Extraite,
        Self::Proposee,
        Self::Manuelle,
        Self::Quarantaine,
        Self::Refusee,
    ];

    /// Valeur de la colonne `etat`.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Recue => "recue",
            Self::Analysee => "analysee",
            Self::Classee => "classee",
            Self::Extraite => "extraite",
            Self::Proposee => "proposee",
            Self::Manuelle => "manuelle",
            Self::Quarantaine => "quarantaine",
            Self::Refusee => "refusee",
        }
    }

    /// État d'après la colonne `etat`.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        Self::TOUS.into_iter().find(|e| e.nom() == nom)
    }

    /// Transitions **ordinaires** admises de `self` vers `vers` (ADR 0039 point 2) ; ce sont celles
    /// du déclencheur `traitement_piece_transition` de `0607`, hors la **libération** (`quarantaine
    /// -> manuelle` avec le code [`CODE_LIBEREE`], ajoutée par `0690`) : voir [`ajouter_etat`] et
    /// [`liberer_quarantaine`]. `manuelle -> recue` (retraitement) ouvre une nouvelle tentative.
    #[must_use]
    pub const fn peut_aller_a(self, vers: Self) -> bool {
        matches!(
            (self, vers),
            (
                Self::Recue,
                Self::Analysee | Self::Quarantaine | Self::Manuelle
            ) | (Self::Analysee, Self::Classee | Self::Manuelle)
                | (
                    Self::Classee,
                    Self::Extraite | Self::Manuelle | Self::Refusee
                )
                | (Self::Extraite, Self::Proposee | Self::Manuelle)
                | (Self::Manuelle, Self::Recue)
        )
    }
}

/// Code de la seule sortie de la quarantaine : `quarantaine -> manuelle` par un acte humain
/// autorisé (migration `0690`, ADR 0035 §L). Réservé à cette transition.
pub const CODE_LIBEREE: &str = "liberee";

/// Code de la seule sortie de `proposee` : `proposee -> manuelle`, même tentative, par le rejet
/// humain de la proposition de l'IA (migration `0699`, ADR 0039 amendement de la PR 16a-4).
/// Réservé à cette transition ; jamais émis par le superviseur.
pub const CODE_REJETEE: &str = "rejetee";

/// Code stable d'un traitement manuel (ADR 0039 point 3, liste fermée ; la PR 4 en émet deux de
/// plus, `stockage` et `empreinte`, consignés par l'amendement de l'ADR 0035).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeManuel {
    /// Le bac à sable a refusé le fichier ou n'a pas pu le traiter (détail : `analyse_piece`).
    BacASable,
    /// L'antivirus n'a pas pu rendre de verdict (ADR 0039 point 3). Réservé : la PR 4 range cette
    /// situation en quarantaine (verdict `indetermine`, ADR 0035 point 5).
    Antivirus,
    /// Le stockage objet n'a pas rendu la pièce, après les tentatives permises.
    Stockage,
    /// L'objet relu ne correspond plus à l'empreinte de la pièce (F3.1).
    Empreinte,
    /// Libérée de la quarantaine par un acte humain (PR 4c) : jamais émis par le superviseur.
    Liberee,
}

impl CodeManuel {
    /// Code stocké.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::BacASable => "bac_a_sable",
            Self::Antivirus => "antivirus",
            Self::Stockage => "stockage",
            Self::Empreinte => "empreinte",
            Self::Liberee => CODE_LIBEREE,
        }
    }
}

/// Codes stables du repli manuel émis par le pipeline d'extraction (L4, PR 8 ; ADR 0039 point 3,
/// liste fermée, complétée par l'amendement de la PR 8 : `type_non_pris_en_charge`,
/// `imputation_absente`, et par celui de la PR 9 : `donnees_incompletes`, `tiers_inconnu`,
/// `compte_a_creer`, `imputation_incompatible`, `journal_indetermine`, `compte_tiers_absent`,
/// `compte_tva_absent`, `compte_hors_plan`, `devise_sans_cours`, `ecart_change_absent`,
/// `ecart_change_refuse`, `proposition_refusee`, `contexte_invalide`) et par celui de la PR 12b-1 :
/// `sens_indetermine`, `tresorerie_indeterminee`. Une chaîne hors de cette liste n'est jamais
/// inscrite par le pipeline.
pub const CODES_MANUELS_PIPELINE: &[&str] = &[
    "schema",
    "localisation_refusee",
    "ia_desactivee",
    "plafond",
    "plafond_non_configure",
    "indisponible",
    "controle_bloquant",
    "proposition_existante",
    "type_non_pris_en_charge",
    "imputation_absente",
    "stockage",
    "empreinte",
    "donnees_incompletes",
    "tiers_inconnu",
    "compte_a_creer",
    "imputation_incompatible",
    "journal_indetermine",
    "compte_tiers_absent",
    "compte_tva_absent",
    "compte_hors_plan",
    "devise_sans_cours",
    "ecart_change_absent",
    "ecart_change_refuse",
    "proposition_refusee",
    "contexte_invalide",
    "sens_indetermine",
    "tresorerie_indeterminee",
];

/// Verrouille la pièce pour la durée de la transaction par un verrou consultatif (`pg_advisory_xact_lock`),
/// à la place de [`verrouiller_piece`] pour un rôle qui n'a pas le droit `UPDATE` sur `piece`
/// (`sigma_ia` : `SELECT … FOR UPDATE` l'exige). La clé est dérivée de l'identifiant de la pièce
/// (UUID aléatoire, donc sans collision utile) ; la clé primaire de `traitement_piece` et ses
/// déclencheurs restent la barrière qui tranche une course.
///
/// # Errors
/// Erreur de PostgreSQL.
pub async fn verrouiller_piece_ia(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<(), ErreurBase> {
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0)) AS verrou",
        piece.to_string(),
    )
    .fetch_one(tx.connexion())
    .await?;
    Ok(())
}

/// État courant d'une pièce : la dernière ligne de `traitement_piece`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatCourant {
    /// Rang de la ligne (1, 2, 3…, contigu).
    pub rang: i32,
    /// Tentative de traitement (1 au dépôt, +1 à chaque retraitement).
    pub tentative: i32,
    /// État.
    pub etat: EtatTraitement,
    /// Code stable de la transition (`manuelle`, `quarantaine`, `refusee`).
    pub code: Option<String>,
}

/// Cabinet et dossier du contexte ; sans dossier, rien n'est lu ni écrit.
fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let contexte = tx.contexte();
    let dossier = contexte.id_dossier().ok_or(ErreurBase::Donnee(
        "traitement de pièce hors du contexte d'un dossier",
    ))?;
    Ok((contexte.id_cabinet(), dossier))
}

/// Verrouille la pièce du dossier du contexte (`FOR UPDATE`) jusqu'à la fin de la transaction :
/// deux traitements concurrents d'une même pièce se suivent. `false` si la pièce est absente du
/// dossier. À prendre **avant** de lire l'état courant.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn verrouiller_piece(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT id FROM piece WHERE cabinet_id = $1 AND dossier_id = $2 AND id = $3 FOR UPDATE",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_optional(tx.connexion())
    .await?
    .is_some())
}

/// État courant d'une pièce du dossier du contexte ; `None` si la pièce n'a jamais été reçue par
/// le traitement (pipeline désactivé au dépôt : traitement manuel comme en L2).
///
/// # Errors
/// Hors du contexte d'un dossier, état stocké inconnu, ou erreur de PostgreSQL.
pub async fn etat_courant(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<Option<EtatCourant>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT rang, tentative, etat, code FROM traitement_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 \
         ORDER BY rang DESC LIMIT 1",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_optional(tx.connexion())
    .await?;
    ligne
        .map(|l| {
            Ok(EtatCourant {
                rang: l.rang,
                tentative: l.tentative,
                etat: EtatTraitement::depuis_nom(&l.etat)
                    .ok_or(ErreurBase::Donnee("état de traitement inconnu"))?,
                code: l.code,
            })
        })
        .transpose()
}

/// Ajoute une transition à l'historique de la pièce et rend la nouvelle ligne. Le rang et la
/// tentative sont calculés ici ; `recue` est la première ligne (rang 1, tentative 1) ou reprend un
/// traitement `manuelle` (tentative suivante). L'appelant a pris [`verrouiller_piece`].
///
/// # Errors
/// Transition non admise ([`EtatTraitement::peut_aller_a`]), code manquant pour `manuelle`,
/// hors du contexte d'un dossier, ou erreur de PostgreSQL (le déclencheur refuse aussi).
pub async fn ajouter_etat(
    tx: &mut TransactionTenant,
    piece: Uuid,
    etat: EtatTraitement,
    code: Option<&str>,
    instant: OffsetDateTime,
) -> Result<EtatCourant, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let courant = etat_courant(tx, piece).await?;
    let (rang, tentative) = match &courant {
        None if etat == EtatTraitement::Recue => (1, 1),
        None => {
            return Err(ErreurBase::Donnee(
                "la première ligne de traitement est recue",
            ));
        }
        Some(c) if c.etat == EtatTraitement::Quarantaine => {
            // Seule sortie : la libération, avec son code réservé, dans la même tentative.
            if etat != EtatTraitement::Manuelle || code != Some(CODE_LIBEREE) {
                return Err(ErreurBase::Donnee("transition de traitement non admise"));
            }
            (c.rang + 1, c.tentative)
        }
        Some(c) if c.etat == EtatTraitement::Proposee => {
            // Seule sortie : le rejet, avec son code réservé, dans la même tentative.
            if etat != EtatTraitement::Manuelle || code != Some(CODE_REJETEE) {
                return Err(ErreurBase::Donnee("transition de traitement non admise"));
            }
            (c.rang + 1, c.tentative)
        }
        Some(_) if code == Some(CODE_LIBEREE) => {
            return Err(ErreurBase::Donnee(
                "le code liberee est réservé à la libération",
            ));
        }
        Some(_) if code == Some(CODE_REJETEE) => {
            return Err(ErreurBase::Donnee(
                "le code rejetee est réservé au rejet d'une proposition",
            ));
        }
        Some(c) if c.etat.peut_aller_a(etat) => {
            let tentative = if etat == EtatTraitement::Recue {
                c.tentative + 1
            } else {
                c.tentative
            };
            (c.rang + 1, tentative)
        }
        Some(_) => return Err(ErreurBase::Donnee("transition de traitement non admise")),
    };
    if code == Some(CODE_LIBEREE)
        && courant.as_ref().map(|c| c.etat) != Some(EtatTraitement::Quarantaine)
    {
        return Err(ErreurBase::Donnee(
            "le code liberee est réservé à la libération",
        ));
    }
    if etat == EtatTraitement::Manuelle && code.is_none() {
        return Err(ErreurBase::Donnee("traitement manuel sans code"));
    }
    sqlx::query!(
        "INSERT INTO traitement_piece (cabinet_id, dossier_id, piece_id, rang, tentative, etat, \
                                       code, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        rang,
        tentative,
        etat.nom(),
        code,
        instant,
    )
    .execute(tx.connexion())
    .await?;
    Ok(EtatCourant {
        rang,
        tentative,
        etat,
        code: code.map(str::to_owned),
    })
}

/// Reçoit une pièce dans le traitement : ligne `recue` (première, ou nouvelle tentative après un
/// traitement manuel) **et** tâche `analyse` de la file (ADR 0039 point 1), dans la transaction de
/// l'appelant. La pièce est verrouillée ; rend `false` si elle est absente du dossier ou si son
/// état courant ne permet pas de la recevoir (traitement en cours).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn recevoir_piece(
    tx: &mut TransactionTenant,
    piece: Uuid,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    if !verrouiller_piece(tx, piece).await? {
        return Ok(false);
    }
    let admis = match etat_courant(tx, piece).await? {
        None => true,
        Some(c) => c.etat == EtatTraitement::Manuelle,
    };
    if !admis {
        return Ok(false);
    }
    ajouter_etat(tx, piece, EtatTraitement::Recue, None, instant).await?;
    planifier_analyse(tx, piece).await?;
    Ok(true)
}

/// Crée la tâche `analyse` de la pièce, due tout de suite. Une tâche non terminée de la même pièce
/// existe déjà : rien n'est ajouté (`false`, index unique de `0606`). La tâche ne porte que des
/// identifiants.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn planifier_analyse(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, \
                            cree_le, prochaine_tentative) \
         VALUES ($1, 'analyse', 'piece', $2, $3, $4, 'en_attente', now(), now()) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Verdict de l'antivirus stocké dans `analyse_piece`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictAntivirus {
    /// Aucune signature reconnue.
    Sain,
    /// Une signature reconnue.
    Infecte,
    /// Pas de verdict fiable (erreur, délai, bornes dépassées) : traité comme infecté.
    Indetermine,
}

impl VerdictAntivirus {
    /// Valeur de la colonne `antivirus`.
    #[must_use]
    pub const fn nom(self) -> &'static str {
        match self {
            Self::Sain => "sain",
            Self::Infecte => "infecte",
            Self::Indetermine => "indetermine",
        }
    }

    /// Verdict d'après la colonne.
    #[must_use]
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        [Self::Sain, Self::Infecte, Self::Indetermine]
            .into_iter()
            .find(|v| v.nom() == nom)
    }
}

/// Issue du bac à sable, telle que stockée (`bac_issue`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueBacASable {
    /// Pages rasterisées rendues et validées.
    Admis {
        /// Type MIME réel (signature).
        type_reel: &'static str,
        /// Nombre de pages.
        pages: u32,
        /// Plus grande largeur, en pixels.
        largeur_max: u32,
        /// Plus grande hauteur, en pixels.
        hauteur_max: u32,
        /// Verdict de l'antivirus sur les octets de la pièce.
        antivirus: VerdictAntivirus,
        /// Qualité d'image mesurée par le worker, au pire des pages ; `None` : non mesurée
        /// (jamais « suffisante », ADR 0039 amendement de la PR 4d-2).
        qualite: Option<MesureImage>,
    },
    /// Le bac à sable a refusé le fichier : code d'erreur du worker (identifiant stable).
    Refuse(&'static str),
    /// Le superviseur a arrêté le traitement (délai, sortie invalide…) : code stable.
    Echec(&'static str),
}

/// Analyse à inscrire : une par tentative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouvelleAnalyse {
    /// Pièce analysée.
    pub piece: Uuid,
    /// Tentative de `traitement_piece`.
    pub tentative: i32,
    /// Instant de l'analyse.
    pub analysee_le: OffsetDateTime,
    /// Issue du bac à sable (et verdict de l'antivirus s'il a été interrogé).
    pub issue: IssueBacASable,
    /// Durée réelle du bac à sable, en millisecondes.
    pub duree_ms: u32,
}

/// Analyse relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analyse {
    /// Tentative.
    pub tentative: i32,
    /// `admis`, `refuse` ou `echec`.
    pub bac_issue: String,
    /// Code d'erreur (si non admis).
    pub code_erreur: Option<String>,
    /// Type MIME réel (si admis).
    pub type_reel: Option<String>,
    /// Nombre de pages (si admis).
    pub pages: Option<i32>,
    /// Plus grande largeur (si admis).
    pub largeur_max: Option<i32>,
    /// Plus grande hauteur (si admis).
    pub hauteur_max: Option<i32>,
    /// Verdict de l'antivirus, s'il a été interrogé.
    pub antivirus: Option<VerdictAntivirus>,
    /// Durée du bac à sable, en millisecondes.
    pub duree_ms: i32,
}

/// Inscrit l'analyse d'une tentative (ajout seul).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_analyse(
    tx: &mut TransactionTenant,
    analyse: &NouvelleAnalyse,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let entier = |n: u32| i32::try_from(n).map_err(|_| ErreurBase::Donnee("analyse : nombre"));
    let (bac, code, type_reel, pages, largeur, hauteur, antivirus) = match &analyse.issue {
        IssueBacASable::Admis {
            type_reel,
            pages,
            largeur_max,
            hauteur_max,
            antivirus,
            ..
        } => (
            "admis",
            None,
            Some(*type_reel),
            Some(entier(*pages)?),
            Some(entier(*largeur_max)?),
            Some(entier(*hauteur_max)?),
            Some(antivirus.nom()),
        ),
        IssueBacASable::Refuse(code) => ("refuse", Some(*code), None, None, None, None, None),
        IssueBacASable::Echec(code) => ("echec", Some(*code), None, None, None, None, None),
    };
    // Les cinq colonnes de la mesure : toutes renseignées ou toutes nulles (CHECK de `0697`).
    let (cote_court, nettete, contraste, rognage, protocole) = match &analyse.issue {
        IssueBacASable::Admis {
            qualite: Some(m), ..
        } => (
            Some(entier(m.cote_court())?),
            Some(entier(m.nettete())?),
            Some(i16::from(m.contraste())),
            Some(i16::try_from(m.rognage()).map_err(|_| ErreurBase::Donnee("analyse : rognage"))?),
            Some(
                i16::try_from(worker_documents::VERSION_PROTOCOLE)
                    .map_err(|_| ErreurBase::Donnee("analyse : protocole"))?,
            ),
        ),
        _ => (None, None, None, None, None),
    };
    sqlx::query!(
        "INSERT INTO analyse_piece (cabinet_id, dossier_id, piece_id, tentative, analysee_le, \
                                    bac_issue, code_erreur, type_reel, pages, largeur_max, \
                                    hauteur_max, antivirus, duree_ms, cote_court, nettete, \
                                    contraste, rognage, mesure_protocole) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
        cabinet.uuid(),
        dossier.uuid(),
        analyse.piece,
        analyse.tentative,
        analyse.analysee_le,
        bac,
        code,
        type_reel,
        pages,
        largeur,
        hauteur,
        antivirus,
        entier(analyse.duree_ms)?,
        cote_court,
        nettete,
        contraste,
        rognage,
        protocole,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Analyse d'une tentative d'une pièce du dossier du contexte.
///
/// # Errors
/// Hors du contexte d'un dossier, verdict stocké inconnu, ou erreur de PostgreSQL.
pub async fn lire_analyse(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Option<Analyse>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT tentative, bac_issue, code_erreur, type_reel, pages, largeur_max, hauteur_max, \
                antivirus, duree_ms \
         FROM analyse_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        tentative,
    )
    .fetch_optional(tx.connexion())
    .await?;
    ligne
        .map(|l| {
            Ok(Analyse {
                tentative: l.tentative,
                bac_issue: l.bac_issue,
                code_erreur: l.code_erreur,
                type_reel: l.type_reel,
                pages: l.pages,
                largeur_max: l.largeur_max,
                hauteur_max: l.hauteur_max,
                antivirus: l
                    .antivirus
                    .map(|v| {
                        VerdictAntivirus::depuis_nom(&v)
                            .ok_or(ErreurBase::Donnee("verdict d'antivirus inconnu"))
                    })
                    .transpose()?,
                duree_ms: l.duree_ms,
            })
        })
        .transpose()
}

/// Qualité d'image mesurée de la tentative, **relue** de `analyse_piece` (écrite par le superviseur
/// seul, d'après le worker confiné ; l'API ne la recalcule ni ne l'accepte d'ailleurs).
///
/// `None` dans tous les cas de **défaut sûr** : analyse absente, mesure absente (non mesurée,
/// analyse d'avant la migration `0697`), mesure d'une autre version du protocole, valeur hors des
/// bornes. Jamais une valeur « par défaut » favorable.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_mesure_qualite(
    tx: &mut TransactionTenant,
    piece: Uuid,
    tentative: i32,
) -> Result<Option<MesureImage>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let ligne = sqlx::query!(
        "SELECT cote_court, nettete, contraste, rognage, mesure_protocole \
         FROM analyse_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND tentative = $4 \
           AND bac_issue = 'admis'",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        tentative,
    )
    .fetch_optional(tx.connexion())
    .await?;
    Ok(ligne.and_then(|l| {
        let protocole = u16::try_from(l.mesure_protocole?).ok()?;
        if protocole != worker_documents::VERSION_PROTOCOLE {
            return None;
        }
        MesureImage::nouvelle(
            u32::try_from(l.cote_court?).ok()?,
            u32::try_from(l.nettete?).ok()?,
            u8::try_from(l.contraste?).ok()?,
            u16::try_from(l.rognage?).ok()?,
        )
    }))
}

/// Issue d'une libération de la quarantaine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueLiberation {
    /// La pièce est passée de `quarantaine` à `manuelle` (code `liberee`).
    Liberee(EtatCourant),
    /// Pièce absente du dossier, ou pas (ou plus) en quarantaine.
    NonEnQuarantaine,
}

/// Libère une pièce de la quarantaine : transition `quarantaine -> manuelle` (code `liberee`), sous
/// le verrou de la pièce (deux libérations concurrentes : la seconde voit `manuelle` et reçoit
/// [`IssueLiberation::NonEnQuarantaine`]). Ne touche ni l'analyse, ni le verdict, ni la pièce.
/// L'autorisation (action `LibererQuarantaine`) et l'audit sont ceux de l'appelant.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn liberer_quarantaine(
    tx: &mut TransactionTenant,
    piece: Uuid,
    instant: OffsetDateTime,
) -> Result<IssueLiberation, ErreurBase> {
    if !verrouiller_piece(tx, piece).await? {
        return Ok(IssueLiberation::NonEnQuarantaine);
    }
    match etat_courant(tx, piece).await? {
        Some(c) if c.etat == EtatTraitement::Quarantaine => {
            let nouveau = ajouter_etat(
                tx,
                piece,
                EtatTraitement::Manuelle,
                Some(CODE_LIBEREE),
                instant,
            )
            .await?;
            Ok(IssueLiberation::Liberee(nouveau))
        }
        _ => Ok(IssueLiberation::NonEnQuarantaine),
    }
}

/// États courants des pièces `ids` du dossier du contexte (une requête) ; une pièce sans ligne de
/// traitement (pipeline désactivé au dépôt) est absente du résultat.
///
/// # Errors
/// Hors du contexte d'un dossier, état stocké inconnu, ou erreur de PostgreSQL.
pub async fn etats_courants(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, EtatCourant>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let lignes = sqlx::query!(
        "SELECT DISTINCT ON (piece_id) piece_id, rang, tentative, etat, code \
         FROM traitement_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = ANY($3) \
         ORDER BY piece_id, rang DESC",
        cabinet.uuid(),
        dossier.uuid(),
        ids,
    )
    .fetch_all(tx.connexion())
    .await?;
    lignes
        .into_iter()
        .map(|l| {
            Ok((
                l.piece_id,
                EtatCourant {
                    rang: l.rang,
                    tentative: l.tentative,
                    etat: EtatTraitement::depuis_nom(&l.etat)
                        .ok_or(ErreurBase::Donnee("état de traitement inconnu"))?,
                    code: l.code,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_noms_d_etat_font_l_aller_retour() {
        for e in EtatTraitement::TOUS {
            assert_eq!(EtatTraitement::depuis_nom(e.nom()), Some(e));
        }
        assert_eq!(EtatTraitement::depuis_nom("inconnu"), None);
    }

    #[test]
    fn les_transitions_sont_celles_de_l_adr_0039() {
        use EtatTraitement::*;
        let admises = [
            (Recue, Analysee),
            (Recue, Quarantaine),
            (Recue, Manuelle),
            (Analysee, Classee),
            (Analysee, Manuelle),
            (Classee, Extraite),
            (Classee, Manuelle),
            (Classee, Refusee),
            (Extraite, Proposee),
            (Extraite, Manuelle),
            (Manuelle, Recue),
        ];
        for de in EtatTraitement::TOUS {
            for vers in EtatTraitement::TOUS {
                assert_eq!(
                    de.peut_aller_a(vers),
                    admises.contains(&(de, vers)),
                    "{de:?} -> {vers:?}"
                );
            }
        }
    }

    #[test]
    fn aucune_sortie_de_proposee_de_quarantaine_ni_de_refusee() {
        use EtatTraitement::*;
        for terminal in [Proposee, Quarantaine, Refusee] {
            assert!(
                EtatTraitement::TOUS
                    .iter()
                    .all(|v| !terminal.peut_aller_a(*v))
            );
        }
    }
}

/// Dérivé à inscrire : une page rasterisée, déjà écrite dans le compartiment des dérivés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NouveauDerive {
    /// Pièce d'origine.
    pub piece: Uuid,
    /// Tentative de traitement qui l'a produit.
    pub tentative: i32,
    /// Numéro de page, à partir de 1.
    pub page: u32,
    /// Clé de l'objet (`<cabinet>/<dossier>/derive/<UUID v4>`).
    pub cle: String,
    /// Taille en octets.
    pub taille: usize,
    /// SHA-256 du PNG.
    pub empreinte: integrite::Empreinte,
    /// Largeur, en pixels.
    pub largeur: u32,
    /// Hauteur, en pixels.
    pub hauteur: u32,
    /// Instant de l'écriture.
    pub cree_le: OffsetDateTime,
}

/// Dérivé relu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derive {
    /// Tentative.
    pub tentative: i32,
    /// Page.
    pub page: i32,
    /// Clé de l'objet.
    pub cle: String,
    /// Taille en octets.
    pub taille: i32,
    /// Purgé le (objet supprimé du compartiment), s'il l'est.
    pub purgee_le: Option<OffsetDateTime>,
}

/// Inscrit un dérivé (ajout seul).
///
/// # Errors
/// Hors du contexte d'un dossier, valeur hors des bornes de la table, ou erreur de PostgreSQL.
pub async fn inserer_derive(
    tx: &mut TransactionTenant,
    derive: &NouveauDerive,
) -> Result<(), ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let entier = |n: u32| i32::try_from(n).map_err(|_| ErreurBase::Donnee("dérivé : nombre"));
    sqlx::query!(
        "INSERT INTO derive_piece (cabinet_id, dossier_id, piece_id, tentative, page, cle_objet, \
                                   taille, empreinte, largeur, hauteur, cree_le) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        cabinet.uuid(),
        dossier.uuid(),
        derive.piece,
        derive.tentative,
        entier(derive.page)?,
        derive.cle,
        i32::try_from(derive.taille).map_err(|_| ErreurBase::Donnee("dérivé : taille"))?,
        derive.empreinte.octets().to_vec(),
        entier(derive.largeur)?,
        entier(derive.hauteur)?,
        derive.cree_le,
    )
    .execute(tx.connexion())
    .await?;
    Ok(())
}

/// Dérivés d'une pièce du dossier du contexte (purgés ou non), par tentative puis page.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lister_derives(
    tx: &mut TransactionTenant,
    piece: Uuid,
) -> Result<Vec<Derive>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT tentative, page, cle_objet, taille, purgee_le FROM derive_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 \
         ORDER BY tentative, page",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| Derive {
        tentative: l.tentative,
        page: l.page,
        cle: l.cle_objet,
        taille: l.taille,
        purgee_le: l.purgee_le,
    })
    .collect())
}

/// Page rasterisée servable à la visionneuse : dérivé non purgé de la dernière tentative qui en a.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageServable {
    /// Numéro de page, à partir de 1.
    pub page: i32,
    /// Clé de l'objet dans le compartiment des dérivés.
    pub cle: String,
    /// Taille inscrite, en octets.
    pub taille: i32,
    /// SHA-256 inscrit du PNG.
    pub empreinte: Vec<u8>,
    /// Largeur, en pixels.
    pub largeur: i32,
    /// Hauteur, en pixels.
    pub hauteur: i32,
}

/// Pages **servables** de la pièce (L4 PR 16a-3) : celles, non purgées, de la plus récente
/// tentative qui en a, par numéro de page ; `page` en restreint la liste à une seule. Filtre par
/// cabinet et dossier du contexte, sous RLS : la pièce d'un autre tenant n'a aucune page.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn pages_servables(
    tx: &mut TransactionTenant,
    piece: Uuid,
    page: Option<i32>,
) -> Result<Vec<PageServable>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "SELECT page, cle_objet, taille, empreinte, largeur, hauteur FROM derive_piece \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND purgee_le IS NULL \
           AND tentative = (SELECT max(tentative) FROM derive_piece \
                            WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 \
                              AND purgee_le IS NULL) \
           AND ($4::int IS NULL OR page = $4) \
         ORDER BY page",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        page,
    )
    .fetch_all(tx.connexion())
    .await?
    .into_iter()
    .map(|l| PageServable {
        page: l.page,
        cle: l.cle_objet,
        taille: l.taille,
        empreinte: l.empreinte,
        largeur: l.largeur,
        hauteur: l.hauteur,
    })
    .collect())
}

/// Marque un dérivé purgé (une seule fois : le déclencheur refuse la suite). L'appelant a
/// supprimé l'objet du compartiment.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn marquer_derive_purge(
    tx: &mut TransactionTenant,
    piece: Uuid,
    cle: &str,
    instant: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query!(
        "UPDATE derive_piece SET purgee_le = GREATEST($5::timestamptz, cree_le) \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND piece_id = $3 AND cle_objet = $4 \
           AND purgee_le IS NULL",
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        cle,
        instant,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected()
        == 1)
}

/// Crée la tâche `purge` de la pièce, due à `echeance` (fin de la conservation des dérivés). Une
/// tâche **en attente** existe déjà : rien n'est ajouté (`false`) ; elle liste les dérivés non
/// purgés à son exécution et couvre aussi les nouveaux. Une purge **en cours** ne compte pas : elle
/// a pu lire la liste avant les dérivés de cette analyse, qui ont donc leur propre purge. Ne porte
/// que des identifiants.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn planifier_purge(
    tx: &mut TransactionTenant,
    piece: Uuid,
    echeance: OffsetDateTime,
) -> Result<bool, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let n = sqlx::query!(
        "INSERT INTO tache (id, nature, sujet, cabinet_cible, dossier_cible, objet, etat, \
                            cree_le, prochaine_tentative) \
         VALUES ($1, 'purge', 'derives', $2, $3, $4, 'en_attente', now(), $5) \
         ON CONFLICT DO NOTHING",
        Uuid::new_v4(),
        cabinet.uuid(),
        dossier.uuid(),
        piece,
        echeance,
    )
    .execute(tx.connexion())
    .await?
    .rows_affected();
    Ok(n == 1)
}
