//! Propositions de brouillon tirées des lignes d'un import (L3-22, PR 12b ; ADR 0034 point 8 ;
//! règle absolue 6 ; spec §9.6).
//!
//! `POST …/releves/imports/{import}/propositions`, corps facultatif `{"lignes":[…]}` (lignes de
//! cet import ; à défaut, ses lignes **sans proposition en cours**, dans l'ordre du fichier),
//! `propositions_max` lignes au plus par appel. **Action explicite** : chaque ligne retenue donne
//! un **brouillon** (jamais une écriture validée : la validation humaine de L2 reste le seul
//! chemin vers le journal), créé par la fonction partagée de la saisie
//! (`routes::brouillard::proposer`, **mêmes contrôles** que la saisie : compte, tiers, journal,
//! période, échelle de la devise de tenue), avec le relevé comme **pièce principale** (A'6 ;
//! AUDCIF art. 17). Le brouillon débite le compte de trésorerie d'une entrée d'argent (crédite
//! pour une sortie), dans son journal, à la date d'opération, pour le montant entier de la ligne.
//!
//! - **Contrepartie** : la première règle active qui correspond ([`super::regles`]) ; sinon le
//!   **compte d'attente désigné** (statut « à justifier », spec §9.6). Sans désignation, une ligne
//!   sans règle refuse l'appel entier (409 `releve_compte_attente_non_designe`, avant toute
//!   écriture) : Odoo refuse une ligne de relevé sans compte d'attente
//!   (`account/models/account_bank_statement_line.py:635-642`).
//! - **Une ligne, un brouillon en cours** : une ligne déjà proposée dont le brouillon existe
//!   encore ou est devenu une écriture validée est ignorée (`deja_proposee`), comme Tryton
//!   n'applique pas les règles à une origine qui a déjà des lignes
//!   (`account_statement_rule/account.py:48-49`). Un brouillon supprimé rend la ligne de nouveau
//!   proposable. Le reliquat n'est pas exigé nul (Tryton `statement.py:605`, non repris : ADR 0034
//!   point 5).
//! - **Compte de trésorerie archivé** : proposition **admise** (ADR 0034, amendement du
//!   2026-12-08) : le brouillon n'est qu'une proposition (règle absolue 6) ; Odoo ne refuse un
//!   journal archivé qu'à la comptabilisation (`account/models/account_move.py:5702-5706`, dans
//!   `_post`), Tryton jamais (`trytond/model/modelstorage.py:1675`). Pièce écartée : 409
//!   `piece_ecartee`.
//! - **Ligne ignorée sans refus** (`ignorees`, avec un code) : montant nul (une ligne d'écriture à
//!   zéro est refusée, ADR 0029 point 4), devise lue différente de celle du compte (L6),
//!   refus de la saisie (période clôturée, compte inactif, échelle…), comme l'arrêté de caisse
//!   garde son procès-verbal quand la saisie refuse l'écart. Aucune ligne proposée : 409
//!   `releve_aucune_proposition` avec la liste des lignes ignorées.
//!
//! Le libellé du brouillon est celui de la règle, sinon celui de la ligne, ramené à un texte court
//! (espaces réduits, caractères de contrôle et de format retirés, 200 caractères) ; les alertes de
//! `formats` de la ligne (formule, caractère bidirectionnel) accompagnent la proposition.
//! Le libellé d'un brouillon issu d'une ligne **n'entre jamais dans l'audit** (ADR 0034 point 11 :
//! ni libellé de relevé), même retouché ensuite : les traces du brouillard (création,
//! modification, suppression) citent la ligne par son identifiant interne `ligne_releve:<id>`
//! (`routes::brouillard::LignesDeReleve`).
//!
//! Verrous, dans l'ordre unique de l'ADR 0032 point 8 et avant toute écriture : calendrier des
//! dates visées (rang 1, `FOR SHARE`), compte de trésorerie (rang 3, `FOR SHARE` : son existence
//! est relue sous verrou), pièce du relevé (rang 4, `FOR SHARE` : un écart concurrent
//! attend ou est vu), compteur de pointage du compte (rang 8, `FOR UPDATE` : deux appels
//! concurrents ne proposent pas deux fois la même ligne). La saisie reprend ensuite des verrous
//! déjà tenus, et le brouillon qu'elle crée est neuf.
//!
//! Sélection par défaut : les lignes sans proposition en cours et sans motif de refus permanent
//! (montant nul, devise lue différente, échelle de la devise de tenue dépassée, date hors d'une
//! période ouverte ou verrouillée), filtrées en SQL **avant** la limite : elles n'occupent pas
//! les places d'un appel. Citées explicitement, elles sont ignorées avec leur code.
//!
//! **Mouvement provisoire** (L4, PR 12b-3 ; spec §9.3 : « confirmé au rapprochement avec le relevé,
//! sans nouvelle écriture » ; ADR 0040, amendement de la PR 12b-3) : un brouillon `ia` d'alerte
//! `mouvement_provisoire` encore au brouillard qui décrit déjà la ligne (même compte de trésorerie,
//! même sens, même montant, même devise, date dans `rapprochement_fenetre_jours`) ferait proposer une
//! **seconde** écriture de trésorerie pour un même mouvement (spec §9.3, `docs/specification.md:427` :
//! « une seule écriture de trésorerie »). La **sélection par défaut** écarte donc ces lignes : elles
//! sont rendues dans `ignorees` (`mouvement_provisoire_candidat`, avec les brouillons candidats ;
//! `mouvement_provisoire_ambigu` quand la ligne a plusieurs candidats ou que le brouillon décrit
//! plusieurs lignes : loyer répété, deux lignes identiques pour un seul avis) et n'occupent pas les
//! places de l'appel (lecture de `propositions_max` + `PROVISOIRES_MAX` lignes). **Une ligne se force
//! en la citant** (`{"lignes":[…]}`) : l'humain décide, l'appariement n'est qu'un indice ; elle est
//! proposée et la réponse porte l'avertissement `mouvement_provisoire`, code `candidat` ou `ambigu`,
//! avec un brouillon candidat. Rien n'est modifié sur ce brouillon.
//!
//! **Mouvement provisoire validé** (PR 12b-4, ADR 0040) : le cabinet valide vite l'avis ; le brouillon
//! disparaît, l'écriture validée reprend son identifiant et `avis_virement.brouillon_id` la désigne.
//! Si elle n'est pas contre-passée et pas pointée (sauf avec cette ligne), elle décrit la ligne de la
//! même façon : mêmes codes, mêmes champs, l'identifiant rendu est celui de l'écriture validée.
//!
//! Avertissements : un libellé de brouillon tiré d'une ligne qui porte une alerte de `formats`
//! (`libelle_formule`, `caractere_bidirectionnel`) est rendu avec cette alerte ; la donnée n'est
//! pas modifiée, l'export (L7, F7.6) doit la neutraliser.

use std::collections::BTreeSet;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use syscohada::RoleCompte;
use uuid::Uuid;

use super::import::{VueAlerte, alertes};
use super::regles::{LigneRegardee, montant, premiere, regles_actives, texte_montant};
use super::{donnee, instant};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::brouillard::{PieceALier, verrouiller_date, verrouiller_piece};
use crate::base::releves::import::{self as base, LigneLue, NouvelleProposition};
use crate::base::tresorerie::{self, CompteTresorerieLu};
use crate::pieces::interne;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CorpsUniforme, ErreurApi, MotifConflit};
use crate::serveur::pipeline::{DossierAutorise, id_chemin};
use crate::serveur::routes::pieces::parametres;
use crate::serveur::routes::{Requete, Resultat};

/// Libellé d'un brouillon dont la ligne n'a aucun texte utilisable.
const LIBELLE_PAR_DEFAUT: &str = "Ligne de relevé";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorpsPropositions {
    lignes: Option<Vec<Uuid>>,
}

#[derive(Debug, Serialize)]
struct VueProposee {
    ligne_releve: String,
    ligne: i32,
    brouillon: String,
    nature: &'static str,
    regle: Option<String>,
    regle_version: Option<i32>,
    compte: String,
    alertes: Vec<VueAlerte>,
}

#[derive(Debug, Serialize)]
struct VueIgnoree {
    ligne_releve: String,
    ligne: i32,
    code: &'static str,
    /// Brouillons de mouvement provisoire candidats (codes `mouvement_provisoire_*`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mouvements_provisoires: Vec<String>,
}

/// Avertissement d'une proposition : texte du fichier repris dans le brouillon avec une alerte
/// de `formats` (formule de tableur, caractère bidirectionnel). La donnée n'est pas modifiée ;
/// la neutralisation relève de l'export (L7, F7.6).
#[derive(Debug, Serialize)]
struct VueAvertissement {
    ligne_releve: String,
    brouillon: String,
    champ: String,
    code: String,
    /// Brouillon de mouvement provisoire candidat (avertissement `mouvement_provisoire`).
    #[serde(skip_serializing_if = "Option::is_none")]
    mouvement_provisoire: Option<String>,
}

#[derive(Debug, Serialize)]
struct VuePropositions {
    propositions: Vec<VueProposee>,
    ignorees: Vec<VueIgnoree>,
    avertissements: Vec<VueAvertissement>,
}

#[derive(Debug, Serialize)]
struct CorpsAucune {
    erreur: &'static str,
    ignorees: Vec<VueIgnoree>,
}

/// Libellé du brouillon tiré d'un texte du fichier : espaces réduits, caractères de contrôle et
/// de format retirés, 200 caractères au plus ; vide : libellé par défaut.
pub(crate) fn libelle_court(texte: &str) -> String {
    let propre: String = texte
        .chars()
        .map(|c| {
            if crate::pieces::caractere_interdit(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let court: String = propre
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(compta_core::texte::LONGUEUR_MAX)
        .collect();
    let court = court.trim_end().to_owned();
    if court.is_empty() {
        LIBELLE_PAR_DEFAUT.to_owned()
    } else {
        court
    }
}

/// Corps de création du brouillon (celui de la saisie) : trésorerie au débit d'une entrée, au
/// crédit d'une sortie ; contrepartie en sens inverse, avec son tiers.
fn corps_brouillon(
    compte: &CompteTresorerieLu,
    l: &LigneLue,
    montant: Decimal,
    contrepartie: &str,
    tiers: Option<Uuid>,
    libelle: &str,
) -> Vec<u8> {
    let (tresorerie, autre) = if montant.is_sign_positive() {
        ("debit", "credit")
    } else {
        ("credit", "debit")
    };
    let m = texte_montant(montant.abs());
    let mut contre = serde_json::json!({"compte": contrepartie, "sens": autre, "montant": m});
    if let Some(t) = tiers {
        contre["tiers"] = serde_json::Value::String(t.to_string());
    }
    serde_json::json!({
        "journal": compte.journal,
        "date": interne::date(l.date),
        "libelle": libelle,
        "lignes": [
            {"compte": compte.compte, "sens": tresorerie, "montant": m},
            contre,
        ],
    })
    .to_string()
    .into_bytes()
}

fn aucune(ignorees: Vec<VueIgnoree>) -> Resultat {
    let mut reponse: Response = (
        StatusCode::CONFLICT,
        Json(CorpsAucune {
            erreur: MotifConflit::AucunePropositionReleve.code(),
            ignorees,
        }),
    )
        .into_response();
    reponse.extensions_mut().insert(CorpsUniforme);
    Resultat {
        reponse,
        traces: Vec::new(),
    }
}

/// Contrepartie choisie pour une ligne.
enum Contrepartie {
    Regle {
        id: Uuid,
        version: i32,
        compte: String,
        tiers: Option<Uuid>,
        libelle: Option<String>,
    },
    Attente,
}

#[allow(clippy::too_many_lines)]
pub(super) async fn proposer(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let corps = if requete.corps.iter().all(u8::is_ascii_whitespace) {
        CorpsPropositions::default()
    } else {
        Json::<CorpsPropositions>::from_bytes(requete.corps)
            .map_err(|_| ErreurApi::RequeteInvalide)?
            .0
    };
    let max = requete.releves.propositions_max;
    if let Some(l) = &corps.lignes {
        let distinctes: BTreeSet<&Uuid> = l.iter().collect();
        if l.is_empty() || l.len() > max || distinctes.len() != l.len() {
            return Err(ErreurApi::RequeteInvalide);
        }
    }
    let import = base::lire_import(tx, id_chemin(requete.chemin, "import")?)
        .await?
        .ok_or(ErreurApi::Introuvable)?;
    let piece_import = base::piece_de_l_import(tx, &import)
        .await?
        .ok_or_else(donnee)?;
    let compte = tresorerie::lire(tx, import.compte_tresorerie_id, false)
        .await?
        .ok_or_else(donnee)?;
    let fenetre = base::fenetre_mouvement_provisoire(tx).await?;
    // Lignes visées (lues sans verrou : leurs dates fixent les verrous du calendrier).
    let visees: Vec<LigneLue> = if let Some(ids) = &corps.lignes {
        let lues = base::lignes_par_id(tx, ids).await?;
        if lues.len() != ids.len() || lues.iter().any(|l| l.import_id != import.id) {
            return Err(ErreurApi::Introuvable);
        }
        lues
    } else {
        // `max` lignes à proposer, plus celles qu'un mouvement provisoire fera écarter (au plus
        // `PROVISOIRES_MAX`) : les lignes écartées n'occupent pas les places de l'appel.
        let limite = i64::try_from(max)
            .map_err(|_| donnee())?
            .saturating_add(base::PROVISOIRES_MAX);
        base::lignes_a_proposer(tx, import.id, &compte.devise.to_ascii_uppercase(), limite).await?
    };

    // Verrous dans l'ordre unique de l'ADR 0032 point 8, avant toute écriture : calendrier des
    // dates visées (rang 1, `FOR SHARE`, par date croissante, comme la saisie le reprendra),
    // compte de trésorerie (rang 3, `FOR SHARE`, archivé ou non : amendement du 2026-12-08),
    // pièce du relevé (rang 4, `FOR SHARE` : un écart concurrent attend ou est vu), compteur de
    // pointage du compte (rang 8, `FOR UPDATE` : deux appels concurrents se suivent). La saisie
    // (`brouillard::proposer`) ne prend ensuite que des verrous déjà tenus ou de rang plus
    // élevé sur ses propres lignes neuves (brouillon créé dans cette transaction).
    let dates: BTreeSet<time::Date> = visees.iter().map(|l| l.date).collect();
    for date in dates {
        verrouiller_date(tx, date).await?;
    }
    base::verrouiller_compte_tresorerie(tx, compte.id)
        .await?
        .ok_or_else(donnee)?;
    match verrouiller_piece(tx, piece_import).await? {
        PieceALier::Liable => {}
        PieceALier::Ecartee => {
            return Err(ErreurApi::Conflit {
                motif: MotifConflit::PieceEcartee,
                nombre: None,
            });
        }
        PieceALier::Absente => return Err(donnee()),
    }
    base::verrouiller_compteur(tx, compte.id).await?;
    // Relecture sous le compteur : l'état des propositions est celui de cet instant.
    let ids: Vec<Uuid> = visees.iter().map(|l| l.id).collect();
    let lignes = base::lignes_par_id(tx, &ids).await?;
    // Mouvements provisoires non validés qui décrivent ces lignes, relus sous le même verrou.
    // Sur **toutes** les lignes de l'import : l'ambiguïté (un brouillon pour plusieurs lignes) se
    // voit sur les lignes sœurs, même quand une seule est citée.
    let toutes: Vec<Uuid> = base::lignes_de_l_import(
        tx,
        import.id,
        0,
        i64::from(import.lignes_importees) + i64::from(import.lignes_confirmees),
    )
    .await?
    .iter()
    .map(|l| l.id)
    .collect();
    let provisoires =
        base::mouvements_provisoires_candidats(tx, &toutes, fenetre, base::PROVISOIRES_MAX).await?;
    let ambigues = base::lignes_ambigues(&provisoires);
    // Sélection par défaut : les lignes décrites par un mouvement provisoire sont écartées (et
    // rendues dans `ignorees`), les `max` premières des autres sont proposées.
    let (lignes, ecartees) = if corps.lignes.is_none() {
        let (ecartees, mut gardees): (Vec<LigneLue>, Vec<LigneLue>) = lignes
            .into_iter()
            .partition(|l| provisoires.iter().any(|p| p.ligne == l.id));
        gardees.truncate(max);
        (gardees, ecartees)
    } else {
        (lignes, Vec::new())
    };
    let regles = regles_actives(tx, requete).await?;

    // Choix des contreparties, avant toute écriture.
    let mut choix = Vec::with_capacity(lignes.len());
    for l in &lignes {
        let m = montant(&l.montant)?;
        let regarde = LigneRegardee {
            compte_tresorerie: compte.id,
            montant: m,
            libelle: &l.libelle,
            reference: l.reference.as_deref(),
        };
        let c = match premiere(&regles, &regarde) {
            Some(r) => Contrepartie::Regle {
                id: r.id,
                version: r.version,
                compte: r.definition.effet.compte.clone(),
                tiers: r.definition.effet.tiers,
                libelle: r.definition.effet.libelle.clone(),
            },
            None => Contrepartie::Attente,
        };
        choix.push((m, c));
    }
    let attente = if choix
        .iter()
        .zip(&lignes)
        .any(|((_, c), l)| matches!(c, Contrepartie::Attente) && !en_cours(l))
    {
        Some(
            base::designation(tx, RoleCompte::AttenteReleve.code())
                .await?
                .ok_or(ErreurApi::Conflit {
                    motif: MotifConflit::CompteAttenteNonDesigne,
                    nombre: None,
                })?
                .numero,
        )
    } else {
        None
    };

    let registre = requete.registre_fiscal()?;
    let mut propositions = Vec::new();
    let mut ignorees: Vec<VueIgnoree> = ecartees
        .iter()
        .map(|l| VueIgnoree {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            code: if ambigues.contains(&l.id) {
                "mouvement_provisoire_ambigu"
            } else {
                "mouvement_provisoire_candidat"
            },
            mouvements_provisoires: provisoires
                .iter()
                .filter(|p| p.ligne == l.id)
                .map(|p| p.brouillon.to_string())
                .collect(),
        })
        .collect();
    let mut traces = Vec::new();
    let mut avertissements = Vec::new();
    for (l, (m, c)) in lignes.iter().zip(choix) {
        let ignorer = |code| VueIgnoree {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            code,
            mouvements_provisoires: Vec::new(),
        };
        if en_cours(l) {
            ignorees.push(ignorer("deja_proposee"));
            continue;
        }
        let provisoire = provisoires.iter().find(|p| p.ligne == l.id);
        if m.is_zero() {
            ignorees.push(ignorer("montant_nul"));
            continue;
        }
        if l.devise
            .as_deref()
            .is_some_and(|d| !d.trim().eq_ignore_ascii_case(&compte.devise))
        {
            ignorees.push(ignorer("devise_differente"));
            continue;
        }
        let libelle_de_la_ligne = match &c {
            Contrepartie::Regle { libelle, .. } => libelle.is_none(),
            Contrepartie::Attente => true,
        };
        let (nature, regle, contrepartie, tiers, libelle) = match c {
            Contrepartie::Regle {
                id,
                version,
                compte,
                tiers,
                libelle,
            } => (
                "regle",
                Some((id, version)),
                compte,
                tiers,
                libelle.unwrap_or_else(|| libelle_court(&l.libelle)),
            ),
            Contrepartie::Attente => (
                "attente",
                None,
                attente.clone().ok_or_else(donnee)?,
                None,
                libelle_court(&l.libelle),
            ),
        };
        let octets = corps_brouillon(&compte, l, m, &contrepartie, tiers, &libelle);
        let (brouillon, version) = match super::super::brouillard::proposer(
            tx,
            dossier,
            &octets,
            registre,
            // Le libellé d'un brouillon issu d'un relevé n'entre jamais dans l'audit (ADR 0034 point 11).
            &vec![l.id],
        )
        .await
        {
            Ok((id, version, t)) => {
                traces.extend(t);
                (id, version)
            }
            // Refus de la saisie, rendu avant toute écriture : la ligne reste à proposer.
            Err(
                refus @ (ErreurApi::Saisie { .. }
                | ErreurApi::Conflit { .. }
                | ErreurApi::Validation { .. }
                | ErreurApi::RequeteInvalide),
            ) => {
                ignorees.push(ignorer(refus.code()));
                continue;
            }
            Err(e) => return Err(e),
        };
        traces.push(
            super::super::brouillard::lier_principale(
                tx,
                dossier,
                brouillon,
                version,
                piece_import,
            )
            .await?,
        );
        let id = Uuid::new_v4();
        base::inserer_proposition(
            tx,
            &NouvelleProposition {
                id,
                ligne: l.id,
                brouillon,
                nature,
                regle,
                cree_le: instant(requete),
            },
        )
        .await?;
        // Audit : identifiants et nature ; ni libellé ni montant.
        let mut t = Trace::new(PorteeAudit::Dossier(dossier.id()), "proposition_releve", id);
        t.donnees.push(("ligne_releve", l.id.to_string()));
        t.donnees.push(("import", import.id.to_string()));
        t.donnees.push(("brouillon", brouillon.to_string()));
        t.donnees.push(("nature", nature.to_owned()));
        if let Some((r, v)) = regle {
            t.donnees.push(("regle", r.to_string()));
            t.donnees.push(("regle_version", v.to_string()));
        }
        traces.push(t);
        // Le libellé du brouillon vient de la ligne (sans libellé de règle) : ses alertes de
        // texte sont rendues en avertissement (la référence n'entre pas dans le brouillon).
        if libelle_de_la_ligne {
            for a in alertes(&l.alertes)
                .into_iter()
                .filter(|a| a.champ == "libelle")
            {
                avertissements.push(VueAvertissement {
                    ligne_releve: l.id.to_string(),
                    brouillon: brouillon.to_string(),
                    champ: a.champ,
                    code: a.code,
                    mouvement_provisoire: None,
                });
            }
        }
        // Ligne citée par l'humain malgré un mouvement provisoire candidat : proposée, signalée.
        if let Some(p) = provisoire {
            avertissements.push(VueAvertissement {
                ligne_releve: l.id.to_string(),
                brouillon: brouillon.to_string(),
                champ: "mouvement_provisoire".to_owned(),
                code: if ambigues.contains(&l.id) {
                    "ambigu"
                } else {
                    "candidat"
                }
                .to_owned(),
                mouvement_provisoire: Some(p.brouillon.to_string()),
            });
        }
        propositions.push(VueProposee {
            ligne_releve: l.id.to_string(),
            ligne: l.ligne,
            brouillon: brouillon.to_string(),
            nature,
            regle: regle.map(|(r, _)| r.to_string()),
            regle_version: regle.map(|(_, v)| v),
            compte: contrepartie,
            alertes: alertes(&l.alertes),
        });
    }
    if propositions.is_empty() {
        return Ok(aucune(ignorees));
    }
    Ok(Resultat {
        reponse: (
            StatusCode::CREATED,
            Json(VuePropositions {
                propositions,
                ignorees,
                avertissements,
            }),
        )
            .into_response(),
        traces,
    })
}

/// Vrai si la dernière proposition de la ligne est en cours (brouillon existant ou écriture
/// validée).
fn en_cours(l: &LigneLue) -> bool {
    matches!(l.etat.as_deref(), Some("brouillon" | "validee"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libelle_court_neutralise_les_textes_du_fichier() {
        assert_eq!(libelle_court("  Virement   reçu\t X "), "Virement reçu X");
        assert_eq!(libelle_court("A\u{202E}B"), "A B");
        assert_eq!(libelle_court(" \u{200B} "), LIBELLE_PAR_DEFAUT);
        assert_eq!(libelle_court(&"é".repeat(300)).chars().count(), 200);
        // Une formule reste un texte (neutralisation à l'export : L7, F7.6) ; l'alerte suit.
        assert_eq!(libelle_court("=FRAIS"), "=FRAIS");
    }
}
