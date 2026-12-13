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

/// Parties de la décision de contrôle gardées pour l'essai.
struct Reserve {
    id: Uuid,
    cout: Decimal,
    appel_mois: time::Date,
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
        let etape = demande.requete.etape();
        let description = |mois| DescriptionAppel {
            piece: demande.piece,
            tentative: demande.tentative,
            etape: etape.code(),
            fournisseur: demande.fournisseur.as_str(),
            modele: voie.modele.as_str(),
            mois,
            devise: &self.config.devise,
        };

        // 1. Contrôle et réservation.
        let reserve = self
            .controler_et_reserver(demande, voie, &description)
            .await?;

        // 2. Appel, hors de toute transaction.
        let reponse = voie.fournisseur.appeler(demande.requete).await;

        // 3. Résultat.
        let (resultat, sortie) = match &reponse {
            Ok(r) => {
                let reel = voie
                    .tarif
                    .cout_reel(r.jetons_entrants(), r.jetons_sortants())
                    .ok_or(RefusIa::Interne("coût incalculable"))?;
                (
                    ResultatAppel {
                        jetons_entrants: i32::try_from(r.jetons_entrants()).unwrap_or(i32::MAX),
                        jetons_sortants: i32::try_from(r.jetons_sortants()).unwrap_or(i32::MAX),
                        duree_ms: i32::try_from(r.duree().as_millis()).unwrap_or(i32::MAX),
                        issue: "ok",
                        cout: reel,
                    },
                    None,
                )
            }
            Err(e) => (
                ResultatAppel {
                    jetons_entrants: 0,
                    jetons_sortants: 0,
                    duree_ms: 0,
                    issue: e.code(),
                    // Une requête qui a pu être traitée sans réponse reçue (délai, réponse trop
                    // grande) garde le coût réservé : le plafond ne se sous-estime pas. Les autres
                    // échecs n'ont rien consommé (choix Sigma ; ni Tryton ni Odoo ne comptent).
                    cout: if matches!(
                        e,
                        ErreurFournisseur::Delai | ErreurFournisseur::ReponseTropGrande
                    ) {
                        reserve.cout
                    } else {
                        Decimal::ZERO
                    },
                },
                Some(*e),
            ),
        };
        self.solder(
            demande,
            &description(reserve.appel_mois),
            &reserve,
            &resultat,
        )
        .await?;
        match sortie {
            None => reponse.map_err(RefusIa::Fournisseur),
            Some(e) => Err(RefusIa::Fournisseur(e)),
        }
    }

    async fn controler_et_reserver<'a>(
        &self,
        demande: &DemandeAppel<'_>,
        voie: &Voie<F>,
        description: &impl Fn(time::Date) -> DescriptionAppel<'a>,
    ) -> Result<Reserve, RefusIa>
    where
        Self: 'a,
    {
        let maintenant = self.horloge.maintenant();
        let mut tx = ouvrir_transaction(&self.pool, demande.contexte).await?;
        let resultat = self
            .controles(&mut tx, demande, voie, description, maintenant)
            .await;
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

    async fn controles<'a>(
        &self,
        tx: &mut crate::base::TransactionTenant,
        demande: &DemandeAppel<'_>,
        voie: &Voie<F>,
        description: &impl Fn(time::Date) -> DescriptionAppel<'a>,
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
        let id = appel_ia::reserver(
            tx,
            &description(ctx.mois),
            cout,
            conso.piece_deja_comptee,
            maintenant,
        )
        .await?;
        Ok(Reserve {
            id,
            cout,
            appel_mois: ctx.mois,
        })
    }

    async fn solder(
        &self,
        demande: &DemandeAppel<'_>,
        description: &DescriptionAppel<'_>,
        reserve: &Reserve,
        resultat: &ResultatAppel<'_>,
    ) -> Result<(), RefusIa> {
        let mut tx = ouvrir_transaction(&self.pool, demande.contexte).await?;
        match appel_ia::solder(
            &mut tx,
            description,
            reserve.id,
            reserve.cout,
            resultat,
            self.horloge.maintenant(),
        )
        .await
        {
            Ok(()) => {
                tx.confirmer().await?;
                Ok(())
            }
            Err(e) => {
                // La réservation reste comptée : le plafond ne se relâche jamais tout seul.
                let _ = tx.annuler().await;
                Err(e.into())
            }
        }
    }
}
