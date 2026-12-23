//! Fournisseur fictif **« oracle »** : répond d'après la vérité terrain du document en cours, avec
//! des défauts programmables. Il sert (1) à enregistrer la cassette versionnée du jeu de rejeu
//! en CI, (2) à vérifier que le harnais mesure 100 % sur un modèle parfait, (3) à simuler une
//! **régression** : on dégrade l'oracle et la mesure doit baisser.
//!
//! Ce n'est **pas** un modèle : une cassette enregistrée avec lui prouve la logique en aval
//! (schéma, contrôles, constructeur, mesure), pas la qualité d'un modèle réel. Les cassettes de
//! modèles réels (au moins deux candidats, B1) s'enregistrent hors CI avec le même harnais.
//!
//! Le document en cours change à chaque requête de classification (première étape de chaque
//! pièce) ; l'ordre d'évaluation des documents est donc celui du jeu.

use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use api::imputation::candidats::{comptes_candidats, comptes_sous_tronc, types_du_document};
use compta_core::NumeroCompte;
use ia::{
    ErreurFournisseur, Etape, FournisseurModele, ReponseBrute, RequeteModele, TypeDocument,
    schema::VERSION_SCHEMA,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::dossier::Dossier;
use crate::erreur::ErreurEvals;
use crate::generateur::DocumentSynthetique;

/// Défaut programmable d'un modèle simulé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defaut {
    /// Le numéro lu est faux (un champ non monétaire).
    NumeroFaux,
    /// Chaque compte choisi est hors du tronc attendu.
    CompteFaux,
    /// Le total toutes taxes comprises est faux (un montant).
    MontantFaux,
    /// Le taux de TVA de chaque ligne est faux (ventilation de TVA).
    TauxFaux,
    /// Le modèle ne nomme aucun journal.
    JournalOmis,
    /// Le type de document est faux : une facture lue comme un avoir et inversement (donc un
    /// avoir traité avec le sens d'une facture).
    TypeFaux,
    /// Noms et désignations en minuscules : ce que la page ne distingue pas (casse, accents) ne
    /// doit pas coûter de point (réponse **juste** : aucune baisse attendue).
    Minuscules,
    /// Numéro, référence d'origine et identifiant fiscal en minuscules : comparés exactement,
    /// ils sont **faux**.
    IdentifiantsEnMinuscules,
}

/// Un défaut appliqué aux documents dont l'index est multiple de `un_sur`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefautProgramme {
    /// Nature.
    pub defaut: Defaut,
    /// Fréquence : 1 = tous les documents, 2 = un sur deux…
    pub un_sur: u64,
}

/// Oracle.
pub struct Oracle {
    documents: Vec<DocumentSynthetique>,
    /// Par document et par ligne : un compte candidat hors du tronc attendu.
    hors_tronc: Vec<Vec<Option<NumeroCompte>>>,
    defauts: Vec<DefautProgramme>,
    courant: Mutex<Option<usize>>,
}

impl std::fmt::Debug for Oracle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Oracle")
            .field("documents", &self.documents.len())
            .finish_non_exhaustive()
    }
}

impl Oracle {
    /// Oracle sur `documents` (clonés), avec ses défauts.
    ///
    /// # Errors
    /// [`ErreurEvals::Reference`] si aucune écriture type ne couvre un document.
    pub fn new(
        dossier: &Dossier,
        documents: &[DocumentSynthetique],
        defauts: Vec<DefautProgramme>,
    ) -> Result<Self, ErreurEvals> {
        let mut hors_tronc = Vec::with_capacity(documents.len());
        for d in documents {
            let types =
                types_du_document(&dossier.donnees.ecritures, d.verite.type_document.code());
            let candidats = comptes_candidats(&dossier.plan, &types);
            hors_tronc.push(
                d.verite
                    .lignes
                    .iter()
                    .map(|l| {
                        let sous = comptes_sous_tronc(&dossier.plan, &l.tronc);
                        candidats.iter().find(|c| !sous.contains(c)).cloned()
                    })
                    .collect(),
            );
        }
        Ok(Self {
            documents: documents.to_vec(),
            hors_tronc,
            defauts,
            courant: Mutex::new(None),
        })
    }

    fn a_le_defaut(&self, defaut: Defaut, index: u64) -> bool {
        self.defauts
            .iter()
            .any(|d| d.defaut == defaut && d.un_sur > 0 && index.is_multiple_of(d.un_sur))
    }

    /// Type que le modèle répond : le vrai, ou son contraire sous `TypeFaux`.
    fn type_repondu(&self, i: usize) -> TypeDocument {
        let d = &self.documents[i];
        let vrai = d.verite.type_document;
        if !self.a_le_defaut(Defaut::TypeFaux, d.index) {
            return vrai;
        }
        match vrai {
            TypeDocument::FactureAchat => TypeDocument::AvoirAchat,
            TypeDocument::AvoirAchat => TypeDocument::FactureAchat,
            TypeDocument::FactureVente => TypeDocument::AvoirVente,
            _ => TypeDocument::FactureVente,
        }
    }

    fn classification(&self, i: usize) -> Value {
        json!({
            "version": VERSION_SCHEMA,
            "type_document": self.type_repondu(i).code(),
            "qualite": "lisible",
        })
    }

    fn extraction(&self, i: usize) -> Value {
        let d = &self.documents[i];
        let v = &d.verite;
        let index = d.index;
        let a = |defaut| self.a_le_defaut(defaut, index);
        let en = |defaut, t: &str| {
            if a(defaut) {
                t.to_lowercase()
            } else {
                t.to_owned()
            }
        };
        let casse = |t: &str| en(Defaut::Minuscules, t);
        let exact = |t: &str| en(Defaut::IdentifiantsEnMinuscules, t);
        let numero = if a(Defaut::NumeroFaux) {
            format!("{}X", exact(&v.numero))
        } else {
            exact(&v.numero)
        };
        let lignes: Vec<Value> = v
            .lignes
            .iter()
            .map(|l| {
                json!({
                    "designation": casse(&l.designation),
                    "quantite": l.quantite.to_string(),
                    "prix_unitaire": l.prix_unitaire.to_string(),
                    "montant_ht": l.montant_ht.to_string(),
                    "taux_tva": l.taux.map(|t| {
                        if a(Defaut::TauxFaux) { (t + Decimal::ONE).to_string() } else { t.to_string() }
                    }),
                })
            })
            .collect();
        let tva: Vec<Value> = v
            .tva
            .iter()
            .map(|(t, m)| json!({"taux": t.to_string(), "montant": m.to_string()}))
            .collect();
        json!({
            "version": VERSION_SCHEMA,
            "type_document": self.type_repondu(i).code(),
            "numero": numero,
            "facture_origine": v.facture_origine.as_deref().map(exact),
            "date": v.date.to_string(),
            "echeance": v.echeance.to_string(),
            "emetteur": {"nom": casse(&v.emetteur), "identifiant_fiscal": exact(&v.identifiant_emetteur)},
            "destinataire": {"nom": casse(&v.destinataire)},
            "lignes": lignes,
            "total_ht": v.total_ht.to_string(),
            "tva": tva,
            "total_ttc": if a(Defaut::MontantFaux) { (v.total_ttc + Decimal::ONE).to_string() } else { v.total_ttc.to_string() },
            "devise": v.devise,
        })
    }

    fn imputation(&self, i: usize) -> Value {
        let d = &self.documents[i];
        let faux = self.a_le_defaut(Defaut::CompteFaux, d.index);
        let lignes: Vec<Value> = d
            .verite
            .lignes
            .iter()
            .enumerate()
            .map(|(rang, l)| {
                let compte = if faux {
                    self.hors_tronc[i][rang].as_ref().unwrap_or(&l.compte)
                } else {
                    &l.compte
                };
                json!({"ligne": rang, "compte": compte.to_string(), "etiquette_tva": null})
            })
            .collect();
        json!({
            "version": VERSION_SCHEMA,
            "journal": (!self.a_le_defaut(Defaut::JournalOmis, d.index)).then(|| d.verite.journal.as_str()),
            "lignes": lignes,
            "justification": "Imputation de référence du jeu synthétique.",
            "alertes": [],
        })
    }

    fn repondre(&self, requete: &RequeteModele) -> Result<ReponseBrute, ErreurFournisseur> {
        let mut courant = self.courant.lock().unwrap_or_else(PoisonError::into_inner);
        if requete.etape() == Etape::Classification {
            *courant = Some(courant.map_or(0, |i| (i + 1) % self.documents.len()));
        }
        // Aucun document en cours (le harnais n'a pas commencé par la classification) : rien
        // n'est programmé pour cette requête.
        let i = (*courant).ok_or(ErreurFournisseur::FictifEpuise)?;
        let reponse = match requete.etape() {
            Etape::Classification => self.classification(i),
            Etape::Extraction => self.extraction(i),
            Etape::Imputation => self.imputation(i),
        };
        ReponseBrute::new(
            reponse.to_string().into_bytes(),
            0,
            0,
            Duration::ZERO,
            requete.bornes().octets_reponse_max,
        )
    }
}

impl FournisseurModele for Oracle {
    fn appeler(
        &self,
        requete: &RequeteModele,
    ) -> impl Future<Output = Result<ReponseBrute, ErreurFournisseur>> + Send {
        std::future::ready(self.repondre(requete))
    }
}
