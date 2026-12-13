//! Garde d'un appel au modèle (ADR 0036 point 2, ADR 0039 points 1 et 4).
//!
//! Pour **chaque essai** d'un appel, dans cet ordre, sur le pool `sigma_ia` et au contexte de
//! tenant (cabinet, dossier) de la tâche :
//!
//! 1. **transaction de contrôle** : réglage du dossier, pays, jour ; [`ia::evaluer`] (trois
//!    interrupteurs, localisation, attestation, rétention) ; plafonds ([`ia::plafonds::controler`],
//!    **aucun appel sans plafond configuré**) ; **réservation** au coût maximal estimé ; validation.
//!    Un refus annule tout : **aucun octet n'est envoyé** ;
//! 2. **appel** au fournisseur, **hors de toute transaction** (le verrou du cumul n'est jamais tenu
//!    pendant l'appel), borné en délai et en taille ;
//! 3. **transaction de résultat** : ligne `resultat` (jetons, durée, issue, coût réel) qui solde la
//!    réservation et corrige le cumul.
//!
//! Seule une erreur de **transport** est rejouée, de façon bornée, après réévaluation complète de
//! la politique et des plafonds (désactiver à mi-parcours arrête le traitement) ; une nouvelle
//! tentative **ne réinjecte jamais** une sortie fautive (ADR 0038 point 2) : la validation de la
//! sortie est l'affaire de l'appelant, après cet appel.
//!
//! La décision Cedar de l'action de la tâche est prise **avant** (début de la transaction de la
//! tâche, ADR 0039 point 1). **Aucun contenu** n'est journalisé ni inscrit en base (F2.11) : des
//! codes, des durées, des jetons.

use std::collections::BTreeMap;
use std::sync::Arc;

use fiscal::RegistreProtection;
use ia::plafonds::{AppelEnvisage, Tarif, controler};
use ia::{
    ClasseDonnees, CodePays, Decision, DemandeTraitement, ErreurFournisseur, ExigencesPays,
    FournisseurModele, MotifRefus, NomLogique, ParametreDossier, RefusPlafond, ReponseBrute,
    RequeteModele, RestrictionDossier, evaluer,
};
use rust_decimal::Decimal;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::config::ConfigurationIa;
use super::fournisseur::FournisseurHttp;
use super::http::ClientHttps;
use crate::base::appel_ia::{
    self, DescriptionAppel, ParametreIaDossier, ResultatAppel, contexte_ia,
};
use crate::base::{ContexteTenant, ErreurBase, ouvrir_transaction};
use crate::serveur::session::Horloge;

/// Un fournisseur pour une région, avec son modèle logique et son tarif.
pub struct Voie<F> {
    /// Le fournisseur.
    pub fournisseur: F,
    /// Nom logique du modèle (écrit dans `appel_ia`).
    pub modele: NomLogique,
    /// Tarif déclaré.
    pub tarif: Tarif,
}

/// L'appel n'a pas eu lieu, ou a échoué.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusIa {
    /// Politique de localisation ou interrupteur : aucun octet n'est parti.
    Politique(MotifRefus),
    /// Plafond : aucun octet n'est parti.
    Plafond(RefusPlafond),
    /// Le fournisseur a échoué (après les essais permis pour le transport).
    Fournisseur(ErreurFournisseur),
    /// Erreur de base de données (jamais un contenu).
    Base,
    /// Voie inconnue, requête incohérente avec la politique, ou coût incalculable.
    Interne(&'static str),
}

impl RefusIa {
    /// Code stable pour les journaux techniques.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Politique(m) => m.code(),
            Self::Plafond(RefusPlafond::NonConfigure) => "plafond_non_configure",
            Self::Plafond(RefusPlafond::Depasse(p)) => p.code(),
            Self::Plafond(RefusPlafond::Debordement) => "plafond_debordement",
            Self::Fournisseur(e) => e.code(),
            Self::Base => "base",
            Self::Interne(c) => c,
        }
    }

    /// Code du repli manuel (liste fermée de l'ADR 0039 point 3).
    #[must_use]
    pub fn code_manuel(&self) -> &'static str {
        match self {
            Self::Politique(m) => m.code_manuel(),
            Self::Plafond(p) => p.code_manuel(),
            Self::Fournisseur(_) | Self::Base | Self::Interne(_) => "indisponible",
        }
    }
}

impl From<ErreurBase> for RefusIa {
    fn from(_: ErreurBase) -> Self {
        Self::Base
    }
}

impl From<sqlx::Error> for RefusIa {
    fn from(_: sqlx::Error) -> Self {
        Self::Base
    }
}

/// Appel demandé : tâche, pièce, voie (fournisseur et région) et requête.
pub struct DemandeAppel<'a> {
    /// Contexte de tenant de la tâche (cabinet et dossier).
    pub contexte: ContexteTenant,
    /// Pièce.
    pub piece: Uuid,
    /// Tentative de traitement de la pièce (≥ 1).
    pub tentative: i32,
    /// Fournisseur visé.
    pub fournisseur: &'a NomLogique,
    /// Région visée.
    pub region: &'a NomLogique,
    /// Requête (aucun outil, contenu minimal, ADR 0038).
    pub requete: &'a RequeteModele,
}

/// Service d'appel gardé.
pub struct ServiceIa<F> {
    config: Arc<ConfigurationIa>,
    pool: PgPool,
    protection: Arc<RegistreProtection>,
    horloge: Arc<dyn Horloge>,
    voies: BTreeMap<(NomLogique, NomLogique), Voie<F>>,
}

impl ServiceIa<FournisseurHttp> {
    /// Service de production : une voie HTTPS par région déclarée de chaque fournisseur.
    #[must_use]
    pub fn http(
        config: Arc<ConfigurationIa>,
        pool: PgPool,
        protection: Arc<RegistreProtection>,
        horloge: Arc<dyn Horloge>,
        client: &ClientHttps,
    ) -> Self {
        let mut voies = BTreeMap::new();
        for (nom, f) in &config.fournisseurs {
            for (region, terminaison) in &f.technique.regions {
                voies.insert(
                    (nom.clone(), region.clone()),
                    Voie {
                        fournisseur: FournisseurHttp::new(
                            client.clone(),
                            terminaison.clone(),
                            f.cle.clone(),
                            f.technique.modele_distant.clone(),
                        ),
                        modele: f.technique.modele.clone(),
                        tarif: f.technique.tarif,
                    },
                );
            }
        }
        Self::new(config, pool, protection, horloge, voies)
    }
}

/// Ce qui décrit un appel, possédé (le garde de réservation peut survivre à l'appelant).
#[derive(Debug, Clone)]
struct DescriptionPossedee {
    piece: Uuid,
    tentative: i32,
    etape: &'static str,
    fournisseur: String,
    modele: String,
    mois: time::Date,
    devise: String,
}

impl DescriptionPossedee {
    fn vue(&self) -> DescriptionAppel<'_> {
        DescriptionAppel {
            piece: self.piece,
            tentative: self.tentative,
            etape: self.etape,
            fournisseur: &self.fournisseur,
            modele: &self.modele,
            mois: self.mois,
            devise: &self.devise,
        }
    }
}

/// Réservation posée : identifiant, coût réservé, description.
#[derive(Debug, Clone)]
struct Reserve {
    id: Uuid,
    cout: Decimal,
    description: DescriptionPossedee,
}

/// Écrit le résultat qui solde `reserve` (une transaction) et corrige le cumul du cabinet.
async fn solder_en_base(
    pool: &PgPool,
    contexte: ContexteTenant,
    horloge: &dyn Horloge,
    reserve: &Reserve,
    resultat: &ResultatAppel<'_>,
) -> Result<(), RefusIa> {
    let mut tx = ouvrir_transaction(pool, contexte).await?;
    match appel_ia::solder(
        &mut tx,
        &reserve.description.vue(),
        reserve.id,
        reserve.cout,
        resultat,
        horloge.maintenant(),
    )
    .await
    {
        Ok(()) => {
            tx.confirmer().await?;
            Ok(())
        }
        Err(e) => {
            let _ = tx.annuler().await;
            Err(e.into())
        }
    }
}

/// Garde d'une réservation : **toute réservation est soldée**, quel que soit le chemin. Si le
/// futur de l'appelant est abandonné (annulation, arrêt) ou si l'écriture du résultat échoue, le
/// `Drop` solde la réservation en tâche détachée, au **coût réservé** (le fournisseur a pu
/// facturer) avec l'issue `annule`. Un second solde de la même réservation est refusé par la base
/// (`UNIQUE`) : sans effet.
struct Garde {
    pool: PgPool,
    contexte: ContexteTenant,
    horloge: Arc<dyn Horloge>,
    reserve: Reserve,
    armee: bool,
}

impl Garde {
    async fn solder(&mut self, resultat: &ResultatAppel<'_>) -> Result<(), RefusIa> {
        solder_en_base(
            &self.pool,
            self.contexte,
            self.horloge.as_ref(),
            &self.reserve,
            resultat,
        )
        .await?;
        self.armee = false;
        Ok(())
    }
}

impl Drop for Garde {
    fn drop(&mut self) {
        if !self.armee {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (pool, contexte, horloge, reserve) = (
            self.pool.clone(),
            self.contexte,
            Arc::clone(&self.horloge),
            self.reserve.clone(),
        );
        handle.spawn(async move {
            let resultat = ResultatAppel {
                jetons_entrants: 0,
                jetons_sortants: 0,
                duree_ms: 0,
                issue: "annule",
                cout: reserve.cout,
            };
            let _ = solder_en_base(&pool, contexte, horloge.as_ref(), &reserve, &resultat).await;
        });
    }
}

fn restriction(p: Option<&ParametreIaDossier>) -> Result<ParametreDossier, RefusIa> {
    let Some(p) = p else {
        return Ok(ParametreDossier::default());
    };
    let noms = |v: &Option<Vec<String>>| -> Result<Option<_>, RefusIa> {
        v.as_ref()
            .map(|v| {
                v.iter()
                    .map(|n| NomLogique::new(n).map_err(|_| RefusIa::Interne("réglage du dossier")))
                    .collect::<Result<_, _>>()
            })
            .transpose()
    };
    let etapes = p
        .etapes
        .as_ref()
        .map(|v| {
            v.iter()
                .map(|e| {
                    [
                        ia::schema::Etape::Classification,
                        ia::schema::Etape::Extraction,
                        ia::schema::Etape::Imputation,
                    ]
                    .into_iter()
                    .find(|x| x.code() == e)
                    .ok_or(RefusIa::Interne("réglage du dossier"))
                })
                .collect::<Result<_, _>>()
        })
        .transpose()?;
    let classes = p
        .classes
        .as_ref()
        .map(|v| {
            v.iter()
                .map(|c| {
                    ClasseDonnees::depuis_code(c).ok_or(RefusIa::Interne("réglage du dossier"))
                })
                .collect::<Result<_, _>>()
        })
        .transpose()?;
    Ok(ParametreDossier {
        ia_active: p.ia_active,
        restriction: RestrictionDossier {
            fournisseurs: noms(&p.fournisseurs)?,
            regions: noms(&p.regions)?,
            etapes,
            classes,
        },
    })
}

impl<F: FournisseurModele> ServiceIa<F> {
    /// Service sur des voies données (production : [`ServiceIa::http`] ; tests : fournisseur
    /// fictif).
    #[must_use]
    pub fn new(
        config: Arc<ConfigurationIa>,
        pool: PgPool,
        protection: Arc<RegistreProtection>,
        horloge: Arc<dyn Horloge>,
        voies: BTreeMap<(NomLogique, NomLogique), Voie<F>>,
    ) -> Self {
        Self {
            config,
            pool,
            protection,
            horloge,
            voies,
        }
    }

    /// Appelle le modèle sous la garde de la politique et des plafonds, avec les essais permis
    /// pour une erreur de transport.
    ///
    /// # Errors
    /// [`RefusIa`] : refus de la politique ou d'un plafond (rien n'est parti), échec du
    /// fournisseur, erreur de base.
    pub async fn appeler(&self, demande: &DemandeAppel<'_>) -> Result<ReponseBrute, RefusIa> {
        let voie = self
            .voies
            .get(&(demande.fournisseur.clone(), demande.region.clone()))
            .ok_or(RefusIa::Politique(MotifRefus::LocalisationRefusee))?;
        let mut essai = 1;
        loop {
            match self.un_essai(demande, voie).await {
                Err(RefusIa::Fournisseur(e))
                    if e.rejouable() && essai < self.config.tentatives_max =>
                {
                    essai += 1;
                    if !self.config.attente_reprise.is_zero() {
                        tokio::time::sleep(self.config.attente_reprise).await;
                    }
                }
                autre => return autre,
            }
        }
    }

    async fn un_essai(
        &self,
        demande: &DemandeAppel<'_>,
        voie: &Voie<F>,
    ) -> Result<ReponseBrute, RefusIa> {
        // 1. Contrôle et réservation.
        let reserve = self.controler_et_reserver(demande, voie).await?;
        let mut garde = Garde {
            pool: self.pool.clone(),
            contexte: demande.contexte,
            horloge: Arc::clone(&self.horloge),
            reserve,
            armee: true,
        };

        // 2. Appel, hors de toute transaction.
        let reponse = voie.fournisseur.appeler(demande.requete).await;

        // 3. Résultat : la réservation est soldée dans tous les cas.
        let (resultat, sortie) = resultat_de(&reponse, voie, demande, garde.reserve.cout);
        garde.solder(&resultat).await?;
        match sortie {
            Some(refus) => Err(refus),
            None => reponse.map_err(RefusIa::Fournisseur),
        }
    }

    async fn controler_et_reserver(
        &self,
        demande: &DemandeAppel<'_>,
        voie: &Voie<F>,
    ) -> Result<Reserve, RefusIa> {
        let maintenant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction(&self.pool, demande.contexte).await?;
        let resultat = self.controles(&mut tx, demande, voie, maintenant).await;
        match resultat {
            Ok(reserve) => {
                tx.confirmer().await?;
                Ok(reserve)
            }
            Err(e) => {
                // Un refus annule tout : aucune ligne, aucun cumul.
                let _ = tx.annuler().await;
                Err(e)
            }
        }
    }

    async fn controles(
        &self,
        tx: &mut crate::base::TransactionTenant,
        demande: &DemandeAppel<'_>,
        voie: &Voie<F>,
        maintenant: time::OffsetDateTime,
    ) -> Result<Reserve, RefusIa> {
        let ctx = contexte_ia(tx, maintenant, &self.config.fuseau)
            .await?
            .ok_or(RefusIa::Interne("dossier introuvable"))?;
        let parametre = appel_ia::lire_parametre(tx).await?;
        let dossier = restriction(parametre.as_ref())?;
        let pays = CodePays::new(&ctx.pays).map_err(|_| RefusIa::Interne("pays du dossier"))?;
        let etape = demande.requete.etape();
        let exigences = ExigencesPays {
            stockage_territoire: self
                .protection
                .applicable(&ctx.pays, ctx.jour)
                .is_some_and(fiscal::ProtectionDonnees::stockage_territoire),
        };
        let traitement = DemandeTraitement {
            pays_dossier: pays,
            fournisseur: demande.fournisseur.clone(),
            region: demande.region.clone(),
            etape,
            classes: ClasseDonnees::de_l_etape(etape),
        };
        match evaluer(&self.config.politique, &dossier, exigences, &traitement) {
            Decision::Autorise { .. } => {}
            Decision::Refuse(motif) => return Err(RefusIa::Politique(motif)),
        }

        // Plafonds : le verrou du mois du cabinet est pris ici, avant tout calcul.
        let conso = appel_ia::consommation(tx, demande.piece, ctx.mois).await?;
        let pages = demande.requete.images().len();
        let octets_texte = demande.requete.texte().len() + demande.requete.consigne_systeme().len();
        let cout = voie
            .tarif
            .estimer_cout_max(
                u32::try_from(pages).map_err(|_| RefusIa::Interne("pages"))?,
                octets_texte,
                demande.requete.bornes().jetons_sortie_max,
            )
            .ok_or(RefusIa::Plafond(RefusPlafond::Debordement))?;
        controler(
            self.config.plafonds.as_ref(),
            &conso,
            &AppelEnvisage {
                pages: u32::try_from(pages).map_err(|_| RefusIa::Interne("pages"))?,
                cout_estime: cout,
            },
        )
        .map_err(RefusIa::Plafond)?;
        let description = DescriptionPossedee {
            piece: demande.piece,
            tentative: demande.tentative,
            etape: etape.code(),
            fournisseur: demande.fournisseur.as_str().to_owned(),
            modele: voie.modele.as_str().to_owned(),
            mois: ctx.mois,
            devise: self.config.devise.clone(),
        };
        let id = appel_ia::reserver(
            tx,
            &description.vue(),
            cout,
            conso.piece_deja_comptee,
            maintenant,
        )
        .await?;
        Ok(Reserve {
            id,
            cout,
            description,
        })
    }
}

/// Résultat à écrire pour la réponse reçue (ou l'échec), et le refus à rendre à l'appelant s'il y
/// en a un.
///
/// - **Échec du fournisseur** : le coût **réservé** (estimation maximale) est retenu pour toute
///   erreur survenue à partir de l'envoi (le client ne sait pas toujours si la requête est partie
///   ni si elle a été facturée : un plafond ne se sous-estime pas). Seule `destination_refusee`
///   (hôte, adresse ou redirection refusés, aucun contenu traité) coûte zéro.
/// - **Réponse reçue** : les jetons annoncés par le fournisseur sont **bornés** : sortants au plus
///   `jetons_sortie_max` de la requête, coût réel au plus le coût réservé (majorant des entrants
///   et des sortants). Hors borne, ou coût incalculable (débordement) : le coût réservé est retenu,
///   l'issue est `usage_hors_borne` et la réponse est **refusée** (erreur explicite) : un
///   fournisseur ne peut ni vider le plafond d'un cabinet au-delà de la réservation, ni faire
///   déborder `numeric(20,8)`.
fn resultat_de<F>(
    reponse: &Result<ReponseBrute, ErreurFournisseur>,
    voie: &Voie<F>,
    demande: &DemandeAppel<'_>,
    cout_reserve: Decimal,
) -> (ResultatAppel<'static>, Option<RefusIa>) {
    let entier = |n: u128| i32::try_from(n).unwrap_or(i32::MAX);
    match reponse {
        Ok(r) => {
            let duree_ms = entier(r.duree().as_millis());
            let reel = voie
                .tarif
                .cout_reel(r.jetons_entrants(), r.jetons_sortants())
                .filter(|c| *c <= cout_reserve);
            let borne = r.jetons_sortants() <= demande.requete.bornes().jetons_sortie_max;
            match reel {
                Some(cout) if borne => (
                    ResultatAppel {
                        jetons_entrants: entier(r.jetons_entrants().into()),
                        jetons_sortants: entier(r.jetons_sortants().into()),
                        duree_ms,
                        issue: "ok",
                        cout,
                    },
                    None,
                ),
                _ => (
                    ResultatAppel {
                        jetons_entrants: entier(r.jetons_entrants().into()),
                        jetons_sortants: entier(r.jetons_sortants().into()),
                        duree_ms,
                        issue: "usage_hors_borne",
                        cout: cout_reserve,
                    },
                    Some(RefusIa::Interne("usage_hors_borne")),
                ),
            }
        }
        Err(e) => (
            ResultatAppel {
                jetons_entrants: 0,
                jetons_sortants: 0,
                duree_ms: 0,
                issue: e.code(),
                cout: if matches!(e, ErreurFournisseur::DestinationRefusee) {
                    Decimal::ZERO
                } else {
                    cout_reserve
                },
            },
            None,
        ),
    }
}
