//! Étape `proposition` : imputation, écriture proposée, confiance et brouillon d'origine `ia`
//! (L4, PR 9 ; spec §8.4 à §8.7 ; ADR 0036 à 0039 ; règle absolue 6).
//!
//! # Déroulé
//! 1. **lecture** sous `sigma_ia` (décision Cedar `LireContexteImputation`) : état, extraction
//!    **revalidée** (jamais reprise telle que stockée), plan et journaux, tiers, historique validé du
//!    tiers, compte d'écart de change et réglages du dossier ; **aucune écriture** ;
//! 2. **cascade d'imputation** ([`crate::imputation`]) : règle validée (couture : aucune table avant
//!    la PR 11a), historique du tiers, puis le modèle, qui choisit parmi des candidats ; l'appel
//!    passe par [`ServiceIa`](crate::ia::service::ServiceIa) (interrupteurs, localisation, plafonds,
//!    réservation de coût **soldée sur tous les chemins**) ;
//! 3. **construction** de l'écriture par `compta_core` (montants **recalculés**, équilibre par le
//!    type), **score de confiance calculé par le code** ;
//! 4. **une** transaction `sigma_ia` ([`Pipeline::enregistrer`]) : décision Cedar
//!    `ProposerAuBrouillard`, verrou de la pièce, brouillon d'origine `ia`, `proposition_ia`,
//!    transition `extraite` vers `proposee`, audit. Rien n'est validé : le brouillon se corrige et se
//!    valide à la main (règle absolue 6) ; « élevé » ne rend l'écriture qu'**éligible** à la
//!    validation par lot.
//!
//! # Repli manuel, jamais de pièce orpheline
//! Toute donnée manquante ou refusée (`donnees_incompletes`, `tiers_inconnu`, `compte_a_creer`,
//! `devise_sans_cours`, `ecart_change_absent`, …) range la pièce en `manuelle` avec un code stable
//! et **sans brouillon** : un échec n'écrit jamais un brouillon à moitié construit. Une panne
//! d'infrastructure rejoue la tâche (délai doublé) puis range la pièce à la dernière tentative.
//!
//! # Ce qui n'est pas fait ici (choix Sigma, signalé dans la PR)
//! - **Qualité d'image** : aucune mesure n'existe avant le protocole 3 du bac à sable (ADR 0035
//!   point 4 : reportée). Elle est donc prise « intermédiaire » : **jamais « élevé »** tant qu'elle
//!   n'est pas mesurée (échec fermé).
//! - **Étiquettes fiscales** : non posées par l'IA (`etiquette: None`) ; elles se posent à la
//!   relecture du brouillon, la validation les contrôle.
//! - **Devise étrangère** : aucune table de cours ; le contrôle de devise est bloquant à
//!   l'extraction. Si une telle pièce atteignait cette étape, le constructeur refuserait
//!   (`devise_sans_cours`) : la devise n'est jamais ramenée en silence à celle de tenue.

use std::collections::BTreeMap;

use authz::ActionIa;
use compta_core::controles_piece::ResultatControle;
use compta_core::{
    Coordonnee, DeviseTenue, Journaux, NatureDocument, NaturePiece, NumeroCompte,
    ParametresMontant, PlanComptes, QualiteImage, QualiteLecture, VersionParametres,
};
use ia::schema::{Extraction, Facture};
use ia::valeurs::{AvecDecimal, DepuisTexte, Taux};
use ia::{
    Candidat, ContexteImputation, Delimiteur, FournisseurModele, LigneContexte, ParametresContexte,
    RequeteModele, valider_imputation,
};
use rust_decimal::Decimal;
use uuid::Uuid;

use super::{Ecriture, Lecture, Ligne, Pipeline, Sortie, Sortie2, frontiere, valider_sortie};
use crate::base::brouillard::LigneStockee;
use crate::base::extraction::{brouillon_ia_existe, lire_classification, lire_extraction};
use crate::base::imputation::{
    EcritureHistorique, NouveauBrouillonIa, NouvelleProposition, ProvenanceModele,
    ReglagesImputation, TiersLu, compte_du_role, coordonnees_du_tiers, historique_du_tiers,
    reglages_imputation, tiers_actifs, tiers_par_identifiant,
};
use crate::base::referentiel::{charger_plan_et_journaux, nom_type_journal};
use crate::base::traitement::EtatTraitement;
use crate::base::{ErreurBase, TransactionTenant, ouvrir_transaction};
use crate::imputation::assemblage::{
    Assemblee, Choix, Entree, EntreeScore, assembler, evaluer, rapport,
};
use crate::imputation::candidats::{comptes_candidats, types_du_document};
use crate::imputation::historique::{exemples, reprise};
use crate::imputation::lignes::{LigneALire, date_de, lignes_a_imputer};
use crate::imputation::reconnaissance::{identifiant_normalise, reconnaitre};
use crate::imputation::{Etage, TEXTE_BLOC_MAX};
use crate::parametres_fiscaux::ParametresDuDossier;
use crate::serveur::journal::CIBLE;

/// Tout ce que la lecture rend à l'imputation (valeurs possédées : la transaction est fermée avant
/// l'appel au modèle).
struct Preparation {
    l: Lecture,
    facture: Facture,
    nature: NatureDocument,
    document: &'static str,
    lignes: Vec<LigneALire>,
    tiers: TiersLu,
    plan: PlanComptes,
    journaux: Journaux,
    ids_journaux: BTreeMap<compta_core::CodeJournal, Uuid>,
    historique: Vec<EcritureHistorique>,
    coordonnees_tiers: Vec<Coordonnee>,
    controles: Vec<ResultatControle>,
    champ_illisible: bool,
    lecture: QualiteLecture,
    reglages: ReglagesImputation,
    compte_ecart: Option<NumeroCompte>,
    version_parametres: Option<(String, VersionParametres)>,
    tenue: DeviseTenue,
}

/// Issue de la lecture : prête, ou une sortie (reprise, sans objet, repli).
type Lue = Result<Preparation, Sortie>;

fn qualite_de(texte: &str) -> QualiteLecture {
    match texte {
        "lisible" => QualiteLecture::Lisible,
        "incomplet" => QualiteLecture::Incomplet,
        // Illisible ou valeur inattendue : échec fermé.
        _ => QualiteLecture::Illisible,
    }
}

fn alerte_du_modele(a: ia::AlerteModele) -> compta_core::AlerteModele {
    use compta_core::AlerteModele as C;
    use ia::AlerteModele as I;
    match a {
        I::ImmobilisationProbable => C::ImmobilisationProbable,
        I::CcaProbable => C::CcaProbable,
        I::TvaNonRecuperablePossible => C::TvaNonRecuperablePossible,
        I::TiersNouveau => C::TiersNouveau,
        I::CompteACreer => C::CompteACreer,
        I::Devise => C::Devise,
        I::RetenueALaSource => C::RetenueALaSource,
    }
}

fn parametres_montant(r: &ReglagesImputation) -> ParametresMontant {
    r.montant
        .and_then(|(min, k, fenetre)| {
            ParametresMontant::nouveaux(min as usize, k, fenetre as usize).ok()
        })
        .unwrap_or(ParametresMontant::DE_DEPART)
}

impl<F: FournisseurModele + 'static> Pipeline<F> {
    /// Étape `proposition`. Voir le module.
    pub(super) async fn proposer(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        derniere: bool,
    ) -> Result<Sortie, ErreurBase> {
        let i = &self.0;
        let _ = self.verdict(ActionIa::LireContexteImputation, tache)?;
        let mut tx = ouvrir_transaction(&i.pool_ia, Self::contexte(tache, i.agent)).await?;
        let lue = self.preparer(&mut tx, tache).await;
        tx.annuler().await?;
        let p = match lue? {
            Ok(p) => p,
            Err(sortie) => return Ok(sortie),
        };
        let t = p.l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            )))
        };

        // Étage 1 : règle validée. Aucune table avant la PR 11a : aucune règle ne s'applique.
        // Étage 2 : historique du même tiers.
        let mut modele: Option<ProvenanceModele> = None;
        let mut decision = self.depuis_historique(&p);
        if let Some(Err(code)) = &decision
            && !matches!(*code, "imputation_incompatible" | "journal_indetermine")
        {
            return manuel(code);
        }
        // Étage 3 : le modèle, si l'historique n'a pas conclu.
        if !matches!(decision, Some(Ok(_))) {
            match self.interroger(tache, &p, derniere).await? {
                Ok((choix, provenance)) => {
                    modele = Some(provenance);
                    decision = Some(self.assembler(&p, choix));
                }
                Err(s) => return Ok(s.en(EtatTraitement::Extraite, t, "proposition")),
            }
        }
        let (choix, assemblee) = match decision {
            Some(Ok(d)) => d,
            Some(Err(code)) => return manuel(code),
            None => return manuel("imputation_absente"),
        };
        match self.construire_ecriture(tache, &p, &choix, &assemblee, modele) {
            Ok(e) => Ok(Sortie::Ecrire(e)),
            Err(code) => manuel(code),
        }
    }

    /// Lit tout ce qu'exige l'imputation, sous le contexte de tenant du dossier.
    async fn preparer(
        &self,
        tx: &mut TransactionTenant,
        tache: &crate::base::taches::AnalysePrise,
    ) -> Result<Lue, ErreurBase> {
        let i = &self.0;
        let l = match self
            .lire_dans(
                tx,
                tache,
                EtatTraitement::Extraite,
                EtatTraitement::Proposee,
                true,
            )
            .await?
        {
            Ok(l) => l,
            Err(s) => return Ok(Err(s)),
        };
        let t = l.courant.tentative;
        let manuel = |code: &'static str| {
            Ok(Err(Sortie::Ecrire(Ecriture::manuelle(
                EtatTraitement::Extraite,
                t,
                "proposition",
                code,
            ))))
        };
        // Idempotence (ADR 0039 point 2) : aucun brouillon d'origine `ia` déjà lié à la pièce.
        if brouillon_ia_existe(tx, tache.piece).await? {
            return manuel("proposition_existante");
        }
        let Some(lue) = lire_extraction(tx, tache.piece, t).await? else {
            return manuel("schema");
        };
        let (type_document, nature, document) = match lue.type_document.as_str() {
            "facture_achat" => (
                ia::TypeDocument::FactureAchat,
                NatureDocument::Achat,
                "facture_achat",
            ),
            "facture_vente" => (
                ia::TypeDocument::FactureVente,
                NatureDocument::Vente,
                "facture_vente",
            ),
            // Reçu, avis de virement, relevé : aucune écriture type de facture ; la pièce se traite
            // à la main (les relevés ont leur propre voie, L3).
            _ => return manuel("imputation_absente"),
        };
        // La sortie stockée est **revalidée** : jamais reprise sans contrôle (ADR 0038 point 2).
        let Some((extraction, alertes, _)) = valider_sortie(
            lue.donnees.as_bytes(),
            type_document,
            &l.devise_tenue,
            l.decimales_tenue,
            &i.limites,
        ) else {
            return manuel("schema");
        };
        let controles = self.controler(&extraction, &l)?;
        let Extraction::Facture(facture) = extraction else {
            return manuel("schema");
        };
        let lignes = match lignes_a_imputer(&facture) {
            Ok(v) => v,
            Err(code) => return manuel(code),
        };
        let date = match date_de(&facture) {
            Ok(d) => d,
            Err(code) => return manuel(code),
        };
        let classification = lire_classification(tx, tache.piece, t).await?;
        let lecture = classification.map_or(QualiteLecture::Illisible, |c| qualite_de(&c.qualite));

        let tenue = Self::devise_de_tenue(&l)?;
        let (cabinet, dossier) = (tache.cabinet, tache.dossier);
        let (plan, journaux, _, ids_journaux, _) =
            charger_plan_et_journaux(tx, cabinet, dossier).await?;

        // Tiers : correspondance exacte (identifiant légal du paquet du pays, puis nom).
        let (partie, genre) = match nature {
            NatureDocument::Achat => (facture.emetteur.as_ref(), "fournisseur"),
            NatureDocument::Vente => (facture.destinataire.as_ref(), "client"),
        };
        let tiers = tiers_actifs(tx).await?;
        let types_identifiant: Vec<String> = syscohada::PackPays::officiel()
            .ok()
            .and_then(|p| p.pays_par_code(&l.pays))
            .map(|p| {
                p.identifiants()
                    .iter()
                    .map(|t| t.code().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let par_identifiant = match partie
            .and_then(|p| p.identifiant_fiscal.as_ref())
            .and_then(|v| identifiant_normalise(v.as_str()))
        {
            Some(v) if !types_identifiant.is_empty() => {
                tiers_par_identifiant(tx, &types_identifiant, &v).await?
            }
            _ => Vec::new(),
        };
        let nom = partie
            .and_then(|p| p.nom.as_ref())
            .map(ia::valeurs::TexteCourt::as_str);
        let Some(id) = reconnaitre(nom, genre, &tiers, &par_identifiant) else {
            return manuel("tiers_inconnu");
        };
        let Some(tiers) = tiers.into_iter().find(|x| x.id == id) else {
            return manuel("tiers_inconnu");
        };

        let reglages = reglages_imputation(tx).await?;
        let types = types_du_document(&i.donnees.ecritures, document);
        let Some(genre_journal) = types.first().and_then(|t| t.type_journal()) else {
            return manuel("imputation_absente");
        };
        let exemples_max = reglages.exemples_max.or(i.donnees.exemples_par_defaut);
        let fenetre = reglages.montant.map_or(30, |(_, _, f)| f);
        let limite = i64::from(
            fenetre
                .max(u32::try_from(compta_core::confiance::DERNIERES_ECRITURES).unwrap_or(3))
                .max(exemples_max.unwrap_or(0)),
        );
        let historique =
            historique_du_tiers(tx, id, nom_type_journal(genre_journal), limite).await?;
        let coordonnees_tiers = coordonnees_du_tiers(tx, id)
            .await?
            .iter()
            .filter_map(|c| Coordonnee::normaliser(c))
            .collect();
        // Compte d'écart de change : celui que le dossier a désigné, sinon aucun (jamais un
        // numéro inventé : le constructeur refusera si un écart apparaît).
        let compte_ecart = compte_du_role(tx, syscohada::RoleCompte::EcartChange.code())
            .await?
            .and_then(|n| NumeroCompte::parse(&n).ok());
        let version_parametres = ParametresDuDossier::nouveau(&i.registre, &l.pays, &l.propres)
            .applicable(date)
            .and_then(|v| {
                let id = v.identifiant().to_owned();
                VersionParametres::parse(&id).ok().map(|vp| (id, vp))
            });
        Ok(Ok(Preparation {
            champ_illisible: alertes
                .iter()
                .any(|a| matches!(a, ia::AlerteCode::ChampIllisible(_))),
            l,
            facture,
            nature,
            document,
            lignes,
            tiers,
            plan,
            journaux,
            ids_journaux,
            historique,
            coordonnees_tiers,
            controles,
            lecture,
            reglages,
            compte_ecart,
            version_parametres,
            tenue,
        }))
    }

    fn devise_de_tenue(l: &Lecture) -> Result<DeviseTenue, ErreurBase> {
        let devise = compta_core::Devise::parse(&l.devise_tenue)
            .map_err(|_| ErreurBase::Donnee("devise de tenue du dossier"))?;
        let decimales = u8::try_from(l.decimales_tenue)
            .map_err(|_| ErreurBase::Donnee("décimales de la devise de tenue"))?;
        DeviseTenue::nouvelle(devise, decimales)
            .map_err(|_| ErreurBase::Donnee("devise de tenue du dossier"))
    }

    /// Assemble l'écriture pour un choix d'imputation.
    fn assembler(&self, p: &Preparation, choix: Choix) -> Result<(Choix, Assemblee), &'static str> {
        let assemblee = assembler(&Entree {
            plan: &p.plan,
            journaux: &p.journaux,
            donnees: &self.0.donnees,
            document: p.document,
            nature: p.nature,
            nature_piece: NaturePiece::Facture,
            facture: &p.facture,
            lignes: &p.lignes,
            tiers: &p.tiers,
            tenue: p.tenue,
            // Aucune table de cours : une devise étrangère est refusée par le constructeur.
            cours: None,
            compte_ecart_change: p.compte_ecart.clone(),
            version_parametres: p.version_parametres.as_ref().map(|(_, v)| v.clone()),
            choix: &choix,
        })?;
        Ok((choix, assemblee))
    }

    /// Étage 2 : imputation de la dernière écriture validée du tiers, si elle conclut.
    /// `None` : l'historique ne conclut pas (le modèle prend la suite).
    fn depuis_historique(
        &self,
        p: &Preparation,
    ) -> Option<Result<(Choix, Assemblee), &'static str>> {
        let i = &self.0;
        let r = reprise(&p.plan, &i.donnees.comptes_tva, &p.historique)?;
        let choix = Choix {
            etage: Etage::Historique,
            journal: compta_core::CodeJournal::parse(&r.journal).ok(),
            comptes: vec![r.compte; p.lignes.len()],
            alertes_modele: Vec::new(),
        };
        Some(self.assembler(p, choix))
    }

    /// Étage 3 : le modèle choisit parmi les candidats. Aucun compte, journal, tiers ni étiquette
    /// n'est créé ; une sortie hors candidats est refusée en entier par `ia`.
    async fn interroger(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        p: &Preparation,
        derniere: bool,
    ) -> Result<Result<(Choix, ProvenanceModele), Sortie2>, ErreurBase> {
        let i = &self.0;
        let types = types_du_document(&i.donnees.ecritures, p.document);
        let comptes = comptes_candidats(&p.plan, &types);
        let genre = types.first().and_then(|t| t.type_journal());
        if comptes.is_empty() || genre.is_none() {
            return Ok(Err(Sortie2::Manuelle("compte_a_creer")));
        }
        let candidat = |code: &str, libelle: &str| Candidat {
            code: code.to_owned(),
            libelle: libelle.to_owned(),
        };
        let journaux: Vec<Candidat> = p
            .journaux
            .journaux()
            .filter(|j| Some(j.genre()) == genre)
            .map(|j| candidat(j.code().as_str(), j.intitule().as_str()))
            .collect();
        let candidats_comptes: Vec<Candidat> = comptes
            .iter()
            .filter_map(|c| {
                p.plan
                    .compte(c)
                    .map(|x| candidat(c.as_str(), x.intitule().as_str()))
            })
            .collect();
        let n = p
            .reglages
            .exemples_max
            .or(i.donnees.exemples_par_defaut)
            .map_or(0, |n| n as usize);
        let contexte = ContexteImputation {
            emetteur: Some(p.tiers.nom.clone()),
            lignes: p
                .lignes
                .iter()
                .map(|l| LigneContexte {
                    libelle: l.libelle.clone(),
                    taux_tva: l.taux.and_then(|t| Taux::depuis_texte(&t.to_string())),
                })
                .collect(),
            comptes: candidats_comptes,
            journaux,
            // Les étiquettes fiscales ne sont pas posées par l'IA (voir le module).
            etiquettes_tva: Vec::new(),
            historique: exemples(&i.donnees.comptes_tva, &p.historique, n),
        };
        let delimiteur = Delimiteur::new(frontiere()?);
        let Ok(requete) = RequeteModele::imputation(
            &contexte,
            &ParametresContexte {
                exemples_max: n,
                texte_max: TEXTE_BLOC_MAX,
            },
            &delimiteur,
            self.bornes(),
        ) else {
            return Ok(Err(Sortie2::Manuelle("plafond")));
        };
        let t = p.l.courant.tentative;
        let (octets, fournisseur, modele) = match self
            .appeler(tache, &p.l.pays, tache.piece, t, &requete, derniere)
            .await
        {
            Ok(r) => r,
            Err(s) => return Ok(Err(s)),
        };
        let Ok(sortie) = valider_imputation(&octets, &i.limites, &contexte.candidats()) else {
            return Ok(Err(Sortie2::Manuelle("schema")));
        };
        let (imputation, _) = sortie.into_parts();
        let mut par_ligne: BTreeMap<u32, Option<NumeroCompte>> = BTreeMap::new();
        for l in &imputation.lignes {
            par_ligne.insert(
                l.ligne,
                l.compte
                    .as_deref()
                    .and_then(|c| NumeroCompte::parse(c).ok()),
            );
        }
        let mut comptes_choisis = Vec::with_capacity(p.lignes.len());
        for k in 0..p.lignes.len() {
            let Ok(k) = u32::try_from(k) else {
                return Ok(Err(Sortie2::Manuelle("schema")));
            };
            match par_ligne.get(&k) {
                // Ligne absente de la réponse : sortie incomplète.
                None => return Ok(Err(Sortie2::Manuelle("schema"))),
                // « Aucun candidat ne convient » : le modèle ne crée pas de compte.
                Some(None) => return Ok(Err(Sortie2::Manuelle("compte_a_creer"))),
                Some(Some(c)) => comptes_choisis.push(c.clone()),
            }
        }
        let choix = Choix {
            etage: Etage::Modele,
            journal: imputation
                .journal
                .as_deref()
                .and_then(|j| compta_core::CodeJournal::parse(j).ok()),
            comptes: comptes_choisis,
            alertes_modele: imputation
                .alertes
                .iter()
                .map(|a| alerte_du_modele(*a))
                .collect(),
        };
        Ok(Ok((
            choix,
            ProvenanceModele {
                fournisseur,
                modele,
                prompt_nom: requete.prompt().nom.to_owned(),
                prompt_version: requete.prompt().version,
            },
        )))
    }

    /// Score, brouillon et proposition à écrire.
    fn construire_ecriture(
        &self,
        tache: &crate::base::taches::AnalysePrise,
        p: &Preparation,
        choix: &Choix,
        a: &Assemblee,
        modele: Option<ProvenanceModele>,
    ) -> Result<Ecriture, &'static str> {
        let i = &self.0;
        let t = p.l.courant.tentative;
        let ttc_lu = p.facture.total_ttc.valeur().map(AvecDecimal::decimal);
        let controles = rapport(
            p.controles.clone(),
            ttc_lu,
            a.proposition.totaux().ttc,
            i.tolerance,
        );
        let bases: Vec<Decimal> = p.lignes.iter().map(|l| l.base).collect();
        let lues: Vec<Coordonnee> = p
            .facture
            .coordonnees_bancaires
            .iter()
            .filter_map(|c| Coordonnee::normaliser(c.as_str()))
            .collect();
        let evaluation = evaluer(&EntreeScore {
            assemblee: a,
            controles: &controles,
            lecture: p.lecture,
            champ_illisible: p.champ_illisible,
            // Non mesurée avant le protocole 3 du bac à sable : jamais « élevé » (voir le module).
            qualite_image: QualiteImage::Intermediaire,
            choix,
            tiers: p.tiers.id,
            historique: &p.historique,
            parametres_montant: parametres_montant(&p.reglages),
            seuil_immobilisation: p.reglages.seuil_immobilisation,
            bases: &bases,
            coordonnees_lues: &lues,
            coordonnees_tiers: &p.coordonnees_tiers,
        });
        let journal_id = *p
            .ids_journaux
            .get(&a.journal)
            .ok_or("journal_indetermine")?;
        let mut lignes = Vec::new();
        for l in a.proposition.ecriture().lignes() {
            let mut stockee = LigneStockee::depuis(l).map_err(|_| "proposition_refusee")?;
            if l.tiers().is_some() {
                stockee.date_echeance = a.echeance;
            }
            lignes.push(stockee);
        }
        let niveau = evaluation.niveau.code();
        let raisons: Vec<String> = evaluation.raisons.iter().map(|r| (*r).to_owned()).collect();
        let brouillon = NouveauBrouillonIa {
            id: Uuid::new_v4(),
            journal_id,
            date: a.date,
            libelle: a.libelle.clone(),
            lignes,
            devise_tenue: p.tenue.devise().code().to_owned(),
            decimales_tenue: p.tenue.decimales(),
            version_parametres: p.version_parametres.as_ref().map(|(id, _)| id.clone()),
            niveau,
            raisons: raisons.clone(),
            alertes: evaluation.alertes.clone(),
            piece: tache.piece,
        };
        let proposition = NouvelleProposition {
            piece: tache.piece,
            tentative: t,
            brouillon: brouillon.id,
            tiers: p.tiers.id,
            niveau,
            raisons,
            alertes: evaluation.alertes,
            origine_imputation: choix.etage.code(),
            ecriture_type: a.type_code.clone(),
            modele,
            instant: i.horloge.maintenant(),
        };
        // Codes seulement dans l'audit (F2.11) : niveau, étage, type d'écriture.
        let audit = vec![
            ("niveau", niveau.to_owned()),
            ("imputation", choix.etage.code().to_owned()),
            ("ecriture_type", a.type_code.clone()),
        ];
        tracing::info!(
            target: CIBLE,
            piece = %tache.piece,
            niveau,
            imputation = choix.etage.code(),
            "écriture proposée au brouillard"
        );
        Ok(Ecriture {
            attendu: EtatTraitement::Extraite,
            tentative: t,
            etape: "proposition",
            lignes: vec![Ligne::Brouillon(Box::new((brouillon, proposition)))],
            vers: vec![(EtatTraitement::Proposee, None)],
            suite: None,
            manuelle: false,
            audit,
        })
    }
}
