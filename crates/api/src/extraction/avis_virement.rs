//! Avis de virement : de la sortie validée du modèle à la proposition de rapprochement avec un relevé
//! ou au mouvement provisoire (L4, PR 12b-1 ; spec §9.3 ; ADR 0040 point 1, couche 3 ; règle
//! absolue 6).
//!
//! Étape `proposition` d'un avis : l'extraction est **revalidée** (jamais reprise telle que stockée),
//! ses contrôles **recalculés**, puis le **code** décide (voir [`crate::avis`]) : sens et tiers,
//! compte de trésorerie, recherche de lignes de relevé déjà importées. Aucun appel au modèle.
//! Au moins une ligne trouvée : **aucune écriture** (§9.3 : « une seule écriture de trésorerie ») et
//! une **proposition de couche 3** par pièce de relevé concernée (`doublon_piece`, motif = force) ;
//! **aucun lien** n'est écrit, il n'existe qu'après décision humaine (plan L4 `:58`, C3 ; PR 10b).
//! Sinon un brouillon d'origine `ia` (mouvement provisoire) est proposé. Rien n'est validé, lettré ni
//! pointé : le cabinet valide, corrige ou supprime le brouillon (règle absolue 6).
//!
//! Tout ce que le code ne peut pas trancher range la pièce en traitement manuel, sans rien écrire :
//! `tiers_inconnu` (aucun côté reconnu), `sens_indetermine` (les deux côtés), `tresorerie_indeterminee`
//! (zéro ou plusieurs comptes bancaires dans le dossier), `compte_tiers_absent`, `donnees_incompletes`
//! (montant, date ou sens manquant).

use compta_core::DeviseTenue;
use ia::schema::{Extraction, TypeDocument};
use ia::valeurs::{AvecDecimal, DateIso, TexteCourt};
use rust_decimal::Decimal;
use uuid::Uuid;

use super::controles::bloquant_en_echec;
use super::{Ecriture, Lecture, Ligne, Pipeline, Sortie, valider_sortie};
use crate::avis::{
    ALERTE_MOUVEMENT_PROVISOIRE, Appariement, AvisAApparier, FENETRE_PAR_DEFAUT_JOURS,
    RAISON_MOUVEMENT_PROVISOIRE, REFERENCE_MIN_PAR_DEFAUT, Sens2, SensAvis, apparier,
    mouvement_provisoire, sens_et_tiers,
};
use crate::base::avis::{
    IssueAvis, NouvelAvis, compte_collectif_actif, lignes_candidates, reglages_de_rapprochement,
    tresoreries_bancaires,
};
use crate::base::engagement::{
    Cible, NouvelleProposition, criteres_du_dossier, engagements_ouverts,
};
use crate::base::imputation::{NouveauBrouillonIa, TiersLu, tiers_actifs, tiers_par_identifiant};
use crate::base::traitement::EtatTraitement;
use crate::base::{ErreurBase, TransactionTenant};
use crate::doublon::{COUCHE_AVIS_RELEVE, DoublonPropose, PROPOSITION_LIEN};
use crate::engagement::{Mouvement, rapprocher};
use crate::imputation::reconnaissance::{identifiant_normalise, reconnaitre};
use ia::FournisseurModele;

/// Tiers reconnu pour une partie de l'avis, du genre attendu (`fournisseur` ou `client`).
async fn reconnaitre_partie(
    tx: &mut TransactionTenant,
    tiers: &[TiersLu],
    types_identifiant: &[String],
    partie: Option<&ia::schema::Partie>,
    genre: &str,
) -> Result<Option<Uuid>, ErreurBase> {
    let par_identifiant = match partie
        .and_then(|p| p.identifiant_fiscal.as_ref())
        .and_then(|v| identifiant_normalise(v.as_str()))
    {
        Some(v) if !types_identifiant.is_empty() => {
            tiers_par_identifiant(tx, types_identifiant, &v).await?
        }
        _ => Vec::new(),
    };
    let nom = partie.and_then(|p| p.nom.as_ref()).map(TexteCourt::as_str);
    Ok(reconnaitre(nom, genre, tiers, &par_identifiant))
}

impl<F: FournisseurModele + 'static> Pipeline<F> {
    /// Étape `proposition` d'un **avis de virement**. Voir le module.
    #[allow(clippy::too_many_lines)] // Une décision linéaire : chaque repli manuel a sa ligne.
    pub(super) async fn proposer_avis(
        &self,
        tx: &mut TransactionTenant,
        tache: &crate::base::taches::AnalysePrise,
        l: &Lecture,
        donnees: &str,
    ) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let t = l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            )))
        };
        let Some((extraction, _, _)) = valider_sortie(
            donnees.as_bytes(),
            TypeDocument::AvisVirement,
            &l.devise_tenue,
            l.decimales_tenue,
            &i.limites,
        ) else {
            return manuel("schema");
        };
        let controles = self.controler(&extraction, l)?;
        let Extraction::AvisVirement(avis) = &extraction else {
            return manuel("schema");
        };
        if bloquant_en_echec(&controles) {
            return manuel("controle_bloquant");
        }
        let (Some(montant), Some(date)) = (
            avis.montant.valeur().map(AvecDecimal::decimal),
            avis.date.valeur().map(DateIso::date),
        ) else {
            return manuel("donnees_incompletes");
        };
        if montant <= Decimal::ZERO {
            return manuel("donnees_incompletes");
        }
        let tenue = Self::devise_de_tenue(l)?;

        // Sens et tiers : le code reconnaît le bénéficiaire comme fournisseur et le donneur d'ordre
        // comme client du dossier ; le modèle ne décide ni du sens ni du compte.
        let tiers_du_dossier = tiers_actifs(tx).await?;
        let types_identifiant = Self::types_identifiant(&l.pays)?;
        let fournisseur = reconnaitre_partie(
            tx,
            &tiers_du_dossier,
            &types_identifiant,
            avis.beneficiaire.as_ref(),
            SensAvis::Emis.genre_tiers(),
        )
        .await?;
        let client = reconnaitre_partie(
            tx,
            &tiers_du_dossier,
            &types_identifiant,
            avis.donneur_ordre.as_ref(),
            SensAvis::Recu.genre_tiers(),
        )
        .await?;
        let (sens, tiers_id) = match sens_et_tiers(fournisseur, client) {
            Sens2::Decide(sens, tiers) => (sens, tiers),
            Sens2::Inconnu => return manuel("tiers_inconnu"),
            Sens2::Ambigu => return manuel("sens_indetermine"),
        };
        let Some(tiers) = tiers_du_dossier.iter().find(|x| x.id == tiers_id) else {
            return manuel("tiers_inconnu");
        };

        // Compte de trésorerie : le seul compte bancaire du dossier, jamais choisi par le modèle.
        let tresoreries = tresoreries_bancaires(tx).await?;
        let [tresorerie] = tresoreries.as_slice() else {
            return manuel("tresorerie_indeterminee");
        };

        // Lignes de relevé déjà importées qui peuvent décrire le même mouvement (§9.3), dans la
        // fenêtre du dossier (choix Sigma).
        let reglages = reglages_de_rapprochement(tx).await?;
        let fenetre = reglages.fenetre_jours.unwrap_or(FENETRE_PAR_DEFAUT_JOURS);
        let reference_min = reglages.reference_min.unwrap_or(REFERENCE_MIN_PAR_DEFAUT);
        let ecart = time::Duration::days(i64::from(fenetre));
        let (Some(du), Some(au)) = (date.checked_sub(ecart), date.checked_add(ecart)) else {
            return manuel("donnees_incompletes");
        };
        let candidates =
            lignes_candidates(tx, tresorerie.id, sens.montant_releve(montant), du, au).await?;
        let reference = avis.reference.as_ref().map(TexteCourt::as_str);
        let a_apparier = AvisAApparier {
            sens,
            montant,
            date,
            reference,
        };
        let (issue, brouillon, doublons) =
            match apparier(&a_apparier, &candidates, fenetre, reference_min) {
                Appariement::Lignes(force, lignes) => {
                    // Une proposition par pièce de relevé distincte (paire en ordre canonique).
                    let mut pieces: Vec<Uuid> = candidates
                        .iter()
                        .filter(|c| lignes.contains(&c.id))
                        .map(|c| c.piece_releve)
                        .collect();
                    pieces.sort();
                    pieces.dedup();
                    let doublons = pieces
                        .into_iter()
                        .map(|p| {
                            DoublonPropose::paire(
                                tache.piece,
                                p,
                                COUCHE_AVIS_RELEVE,
                                force.code(),
                                PROPOSITION_LIEN,
                            )
                        })
                        .collect();
                    (
                        IssueAvis::LienPropose {
                            force: force.colonne(),
                        },
                        None,
                        doublons,
                    )
                }
                Appariement::Aucun => {
                    let b = match self
                        .mouvement_provisoire_de(tx, tache, &a_apparier, tiers, &tenue, tresorerie)
                        .await?
                    {
                        Ok(b) => b,
                        Err(code) => return manuel(code),
                    };
                    (
                        IssueAvis::Provisoire { brouillon: b.id },
                        Some(b),
                        Vec::new(),
                    )
                }
            };
        // Rapprochement avec les engagements du tiers (spec §9.4) : des **propositions**, jamais un
        // lettrage. Le mouvement provisoire est déjà l'écriture de règlement au brouillard.
        let propositions = self
            .proposer_rapprochements(
                tx,
                tache.piece,
                t,
                tiers,
                sens,
                &Mouvement {
                    montant,
                    date,
                    reference: avis.reference.as_ref().map(TexteCourt::as_str),
                    motif: avis.motif.as_ref().map(TexteCourt::as_str),
                },
                brouillon.as_ref().map(|b| b.id),
            )
            .await?;
        let nouvel = NouvelAvis {
            piece: tache.piece,
            tentative: t,
            sens: sens.code(),
            date,
            montant,
            devise: tenue.devise().code().to_owned(),
            reference: avis.reference.as_ref().map(|x| x.as_str().to_owned()),
            motif: avis.motif.as_ref().map(|x| x.as_str().to_owned()),
            tiers: tiers_id,
            compte_tresorerie: tresorerie.id,
            issue,
            instant: i.horloge.maintenant(),
        };
        // Audit : des codes seulement (F2.11), ni montant, ni référence, ni nom.
        let mut audit = vec![
            ("document", "avis_virement".to_owned()),
            ("sens", sens.code().to_owned()),
        ];
        match &nouvel.issue {
            IssueAvis::LienPropose { force } => {
                audit.push(("issue", "lien_propose".to_owned()));
                audit.push(("force", (*force).to_owned()));
                audit.push(("propositions", doublons.len().to_string()));
            }
            IssueAvis::Provisoire { .. } => {
                audit.push(("issue", "mouvement_provisoire".to_owned()));
            }
        }
        audit.push((
            "rapprochement",
            propositions
                .first()
                // Aucune proposition écrite : le tiers n'a pas de compte collectif, rien n'a été cherché
                // (code distinct de « à justifier », qui est un résultat de la recherche).
                .map_or("non_recherche", |p| p.niveau)
                .to_owned(),
        ));
        audit.push(("candidats", propositions.len().to_string()));
        Ok(Sortie::Ecrire(Ecriture {
            attendu: EtatTraitement::Extraite,
            tentative: t,
            etape: "proposition",
            lignes: std::iter::once(Ligne::Avis(Box::new((nouvel, brouillon))))
                .chain(doublons.into_iter().map(Ligne::Doublon))
                .chain(
                    propositions
                        .into_iter()
                        .map(|p| Ligne::Rapprochement(Box::new(p))),
                )
                .collect(),
            vers: vec![(EtatTraitement::Proposee, None)],
            suite: None,
            manuelle: false,
            audit,
        }))
    }

    /// Propositions de rapprochement de l'avis avec les engagements du tiers (spec §9.4), du meilleur
    /// niveau au moins bon ; **une seule** proposition « à justifier » quand aucun candidat ne
    /// convient. Rien si le tiers n'a pas de compte collectif (aucun engagement à chercher).
    #[allow(clippy::too_many_arguments)] // Les identifiants d'une même pièce et de son tiers.
    async fn proposer_rapprochements(
        &self,
        tx: &mut TransactionTenant,
        piece: Uuid,
        tentative: i32,
        tiers: &TiersLu,
        sens: SensAvis,
        mouvement: &Mouvement<'_>,
        brouillon: Option<Uuid>,
    ) -> Result<Vec<NouvelleProposition>, ErreurBase> {
        if tiers.compte_collectif.is_empty() {
            return Ok(Vec::new());
        }
        let criteres = criteres_du_dossier(tx).await?;
        // Un virement émis règle une dette : le règlement débite le compte du fournisseur, la ligne
        // à solder est au crédit ; un virement reçu, l'inverse.
        let sens_ligne = match sens {
            SensAvis::Emis => "credit",
            SensAvis::Recu => "debit",
        };
        let candidats =
            engagements_ouverts(tx, tiers.id, &tiers.compte_collectif, sens_ligne).await?;
        let instant = self.0.horloge.maintenant();
        let trouvees = rapprocher(mouvement, &candidats, &criteres);
        let base = |rang: i16, niveau: &'static str, cible: Option<Cible>| NouvelleProposition {
            piece,
            tentative,
            rang,
            nature: "reglement",
            niveau,
            cible,
            brouillon,
            instant,
        };
        if trouvees.is_empty() {
            return Ok(vec![base(1, "a_justifier", None)]);
        }
        Ok(trouvees
            .into_iter()
            .zip(1_i16..)
            .map(|(p, rang)| {
                base(
                    rang,
                    p.niveau.code(),
                    Some(Cible {
                        ecriture: p.ecriture,
                        position: p.position,
                        critere: p.critere.code(),
                        montant: p.montant,
                    }),
                )
            })
            .collect())
    }

    /// Brouillon du mouvement provisoire, ou le code du repli manuel.
    async fn mouvement_provisoire_de(
        &self,
        tx: &mut TransactionTenant,
        tache: &crate::base::taches::AnalysePrise,
        a: &AvisAApparier<'_>,
        tiers: &TiersLu,
        tenue: &DeviseTenue,
        tresorerie: &crate::base::avis::TresorerieLue,
    ) -> Result<Result<NouveauBrouillonIa, &'static str>, ErreurBase> {
        if tiers.compte_collectif.is_empty()
            || !compte_collectif_actif(tx, &tiers.compte_collectif).await?
        {
            return Ok(Err("compte_tiers_absent"));
        }
        let Ok(m) = mouvement_provisoire(
            a.sens,
            a.montant,
            a.date,
            a.reference,
            &tresorerie.compte,
            &tresorerie.journal,
            &tiers.compte_collectif,
            tiers.id,
            tenue,
        ) else {
            return Ok(Err("proposition_refusee"));
        };
        Ok(Ok(NouveauBrouillonIa {
            id: Uuid::new_v4(),
            journal_id: tresorerie.journal_id,
            date: a.date,
            libelle: m.libelle,
            lignes: m.lignes,
            devise_tenue: tenue.devise().code().to_owned(),
            decimales_tenue: tenue.decimales(),
            version_parametres: None,
            // Jamais « élevé » : un mouvement provisoire n'est pas éligible à la validation par lot.
            niveau: "faible",
            raisons: vec![RAISON_MOUVEMENT_PROVISOIRE.to_owned()],
            alertes: vec![ALERTE_MOUVEMENT_PROVISOIRE.to_owned()],
            piece: tache.piece,
        }))
    }
}
