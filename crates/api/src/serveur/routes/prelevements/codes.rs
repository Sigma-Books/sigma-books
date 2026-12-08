//! `GET …/prelevements/codes[?date=AAAA-MM-JJ]` : codes de prélèvement du socle fiscal avec ce que
//! la version des paramètres fiscaux applicable à la date en dit (ADR 0030 ; ADR 0034 point 10).
//!
//! Lecture seule, pour que l'interface propose les codes (et les exonérations déclarables) sans
//! les écrire en dur : la liste vient du socle de `crates/fiscal`, le détail de la version du
//! **pays du dossier** (paquet ou version propre) valide à la date, par défaut le jour du dossier
//! dans son fuseau (comme `GET …/parametres-fiscaux/applicable`). Un code du socle que la version
//! ne définit pas (pays sans prélèvement, date hors validité) est rendu **sans détail** : jamais
//! de valeur devinée. Aucune valeur de pays n'est écrite ici.
//!
//! Même action Cedar que les autres lectures du module (`ConsulterTresorerie`, quatre rôles) ;
//! dossier relu visible par le module ; seul le paramètre `date` est admis (sinon 400).

use axum::Json;
use axum::response::IntoResponse;
use serde::Serialize;
use time::Date;

use crate::base::TransactionTenant;
use crate::base::organisation::lire_contexte_du_dossier;
use crate::parametres_fiscaux::{ParametresDuDossier, lire_propres};
use crate::serveur::erreur::ErreurApi;
use crate::serveur::routes::brouillard::date_lue;
use crate::serveur::routes::pieces::{parametres, valeur};
use crate::serveur::routes::{Requete, Resultat};

/// Exonération déclarable d'un prélèvement dans la version.
#[derive(Debug, Serialize)]
struct VueExoneration {
    code: String,
    libelle: String,
}

/// Détail d'un code dans la version applicable, avec la source de chaque valeur (comme
/// `parametres_fiscaux::VueTaux`). Seuils d'exonération et fenêtres ne sont pas exposés : le
/// contrôle du calcul reste côté serveur (`controle.rs`).
#[derive(Debug, Serialize)]
struct VueDetail {
    libelle: String,
    article: String,
    alinea: Option<String>,
    taux: String,
    source_taux: String,
    /// Plafond par transaction ; absent : le texte n'en fixe pas.
    plafond: Option<String>,
    source_plafond: Option<String>,
    devise: String,
    assiette: &'static str,
    source_assiette: String,
    redevable: String,
    collecte_par: String,
    /// Validité propre du prélèvement (absente : celle de la version).
    debut: Option<String>,
    fin: Option<String>,
    note: Option<String>,
    a_valider: bool,
    exonerations: Vec<VueExoneration>,
}

/// Un code du socle ; `detail` absent si la version ne le définit pas à cette date.
#[derive(Debug, Serialize)]
struct VueCode {
    code: String,
    nature: String,
    detail: Option<VueDetail>,
}

#[derive(Debug, Serialize)]
struct VueCodes {
    date: String,
    /// Identifiant de la version applicable (`null` : aucune à cette date).
    version: Option<String>,
    codes: Vec<VueCode>,
}

/// `GET …/prelevements/codes`.
pub(super) async fn lister(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["date"])?;
    let contexte = lire_contexte_du_dossier(tx).await?;
    let jour: Date = match valeur(&lus, "date") {
        None => contexte.date_du_jour(requete.horloge.maintenant())?,
        Some(t) => date_lue(t).ok_or(ErreurApi::RequeteInvalide)?,
    };
    let registre = requete.registre_fiscal()?;
    let propres = lire_propres(tx, registre).await?;
    let versions = ParametresDuDossier::nouveau(registre, &contexte.pays, &propres);
    let version = versions.applicable(jour);
    let codes = registre
        .socle()
        .prelevements()
        .iter()
        .map(|s| {
            let detail = version
                .and_then(|v| v.prelevement(s.code().as_str()))
                .filter(|p| p.valide_le(jour))
                .map(|p| VueDetail {
                    libelle: p.libelle().to_owned(),
                    article: p.article().to_owned(),
                    alinea: p.alinea().map(str::to_owned),
                    taux: p.taux().to_string(),
                    source_taux: p.source_taux().to_owned(),
                    plafond: p.plafond().map(|m| m.valeur().normalize().to_string()),
                    source_plafond: p.source_plafond().map(str::to_owned),
                    devise: p.devise().to_string(),
                    assiette: p.assiette().nom(),
                    source_assiette: p.source_assiette().to_owned(),
                    redevable: p.redevable().to_owned(),
                    collecte_par: p.collecte_par().to_owned(),
                    debut: p.debut().map(|d| d.to_string()),
                    fin: p.fin().map(|d| d.to_string()),
                    note: p.note().map(str::to_owned),
                    a_valider: p.a_valider(),
                    exonerations: p
                        .exonerations()
                        .iter()
                        .map(|x| VueExoneration {
                            code: x.code().to_owned(),
                            libelle: x.libelle().to_owned(),
                        })
                        .collect(),
                });
            VueCode {
                code: s.code().as_str().to_owned(),
                nature: s.nature().to_owned(),
                detail,
            }
        })
        .collect();
    let corps = VueCodes {
        date: jour.to_string(),
        version: version.map(|v| v.identifiant().to_owned()),
        codes,
    };
    Ok(Resultat::lecture(Json(corps).into_response()))
}
