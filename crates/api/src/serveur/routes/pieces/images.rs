//! Images rasterisées des pièces pour la visionneuse (L4 PR 16a-3 ; ADR 0035 points 3 et 5 ; spec
//! §9.2, F3.5). Deux lectures, sans écriture :
//!
//! - `GET …/pieces/{piece}/pages` : métadonnées des pages servables (numéro, dimensions, taille) ;
//! - `GET …/pieces/{piece}/image?page=N` : le **PNG** de la page `N` (1 par défaut).
//!
//! # Contrôle d'accès
//! Pipeline commun : Cedar (`ConsulterEditions`, les quatre rôles du cabinet ; le client du
//! portail n'a **aucun** droit sur ces routes, spec §20), contexte de requête, RLS, dossier visible
//! relu. La pièce, puis le dérivé, sont lus sous RLS avec le cabinet et le dossier du contexte :
//! dérivé d'un autre dossier ou cabinet, pièce inexistante, page absente, purgée ou hors borne
//! donnent le **même 404**. Une pièce en quarantaine n'est jamais servie (409, comme son
//! téléchargement).
//!
//! # Réponse
//! - `Content-Type: image/png` **fixe** : les dérivés sont des PNG écrits par le seul superviseur
//!   (`pieces::derives`), jamais un type annoncé par un client ni lu de l'objet. À la lecture, la
//!   taille, l'**empreinte** inscrites et la **signature** PNG sont revérifiées ; un écart refuse
//!   (500 uniforme, alerte au journal technique, aucun octet servi).
//! - `X-Content-Type-Options: nosniff`, `Content-Disposition: inline` avec un nom neutre,
//!   `Cache-Control: private, no-store`, aucune redirection ni URL de stockage :
//!   l'API relit l'objet elle-même, avec l'accès en lecture seule du serveur (`LectureDerives`).
//! - Borne de taille : réglage d'instance (`Pieces::derives`), égal à la taille maximale du message
//!   du bac à sable (`SIGMA_ANALYSE_TAILLE_SORTIE_MIO`, 1 à 256 Mio, validée au chargement) : une
//!   page rasterisée n'est jamais plus grande que ce message. Appliquée à la taille inscrite **et**
//!   à la lecture (le client S3 refuse tout objet plus grand). Le corps est servi en une réponse
//!   (au plus la borne, une page) ; `Range` est **ignoré** (`Accept-Ranges: none`, RFC 9110
//!   §14.2). `HEAD` suit les mêmes contrôles et n'envoie aucun corps.
//! - Alerte : un objet **altéré**, **absent** (ligne non purgée) ou une ligne incohérente refuse
//!   (500 uniforme), écrit une alerte au journal technique **et** une entrée d'audit du dossier
//!   (comme le contenu de la pièce, F3.1) ; le compartiment des dérivés n'a pas de verrou, c'est
//!   le plus exposé. La purge supprime les objets **avant** de marquer les lignes (ADR 0035) : un
//!   objet absent est donc relu avec l'état de la ligne ; marquée purgée entre-temps, la page est
//!   absente (404, sans alerte) ; sinon la fenêtre résiduelle de la purge (quelques instants)
//!   donne une alerte de niveau **avertissement** : elle ne se distingue pas d'une perte.
//! - La CSP `img-src 'self'` de l'interface suffit : l'image vient de l'origine de l'API.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use integrite::Empreinte;
use serde::Serialize;

use super::{parametres, piece_du_chemin, valeur};
use crate::base::TransactionTenant;
use crate::base::audit::PorteeAudit;
use crate::base::traitement::{EtatTraitement, PageServable, etat_courant, pages_servables};
use crate::pieces::ErreurStockage;
use crate::pieces::derives::CleDerive;
use crate::serveur::audit::Trace;
use crate::serveur::erreur::{CategorieErreur, ErreurApi, MotifConflit};
use crate::serveur::journal::CIBLE;
use crate::serveur::pipeline::DossierAutorise;
use crate::serveur::routes::{Requete, Resultat};

/// Signature d'un fichier PNG.
const SIGNATURE_PNG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Numéro de page maximal admis dans l'URL (les pages d'un document sont bornées à 10 000).
const PAGE_MAX: i32 = 10_000;

#[derive(Debug, Serialize)]
struct PageVue {
    page: i32,
    largeur: i32,
    hauteur: i32,
    taille: i32,
}

#[derive(Debug, Serialize)]
struct PagesVue {
    pages: Vec<PageVue>,
}

/// Une pièce en quarantaine n'a aucune image servie : 409, comme son téléchargement.
async fn exiger_servable(tx: &mut TransactionTenant, piece: uuid::Uuid) -> Result<(), ErreurApi> {
    if etat_courant(tx, piece)
        .await?
        .is_some_and(|e| e.etat == EtatTraitement::Quarantaine)
    {
        return Err(ErreurApi::Conflit {
            motif: MotifConflit::PieceEnQuarantaine,
            nombre: None,
        });
    }
    Ok(())
}

/// Pages servables de la pièce, dans l'ordre. Une pièce sans dérivé (non analysée, purgée, texte,
/// image seule) rend une liste vide : la visionneuse repasse au contenu de la pièce.
pub(super) async fn pages(
    tx: &mut TransactionTenant,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    parametres(requete.parametres, &[])?;
    let piece = piece_du_chemin(tx, requete).await?;
    exiger_servable(tx, piece.id).await?;
    let pages = pages_servables(tx, piece.id, None)
        .await?
        .into_iter()
        .map(|p| PageVue {
            page: p.page,
            largeur: p.largeur,
            hauteur: p.hauteur,
            taille: p.taille,
        })
        .collect();
    Ok(Resultat::lecture(Json(PagesVue { pages }).into_response()))
}

/// L'image d'une page, relue et revérifiée.
pub(super) async fn image(
    tx: &mut TransactionTenant,
    dossier: &DossierAutorise,
    requete: &Requete<'_>,
) -> Result<Resultat, ErreurApi> {
    let lus = parametres(requete.parametres, &["page"])?;
    let numero = match valeur(&lus, "page") {
        None => 1,
        Some(t) => t
            .parse::<i32>()
            .ok()
            .filter(|n| (1..=PAGE_MAX).contains(n))
            .ok_or(ErreurApi::RequeteInvalide)?,
    };
    let piece = piece_du_chemin(tx, requete).await?;
    exiger_servable(tx, piece.id).await?;
    let page = pages_servables(tx, piece.id, Some(numero))
        .await?
        .into_iter()
        .next()
        .ok_or(ErreurApi::Introuvable)?;
    let (derives, taille_max) = requete
        .pieces
        .and_then(crate::pieces::Pieces::derives)
        // Lecture des dérivés non branchée : configuration, jamais absorbée en 404.
        .ok_or(ErreurApi::Interne(CategorieErreur::Stockage))?;
    let taille = usize::try_from(page.taille)
        .ok()
        .filter(|t| (1..=taille_max).contains(t));
    // Clé relue avec le cabinet et le dossier du contexte : une ligne qui désignerait l'objet d'un
    // autre tenant est refusée avant toute lecture.
    let cle = CleDerive::relue(&page.cle, tx.contexte().id_cabinet(), dossier.id());
    let (Some(taille), Some(cle)) = (taille, cle) else {
        return Ok(alerte(dossier, piece.id, &page, "derive_incoherent", true));
    };
    let octets = match derives.lire(&cle, taille).await {
        Ok(o) => o,
        Err(ErreurStockage::Absent) => {
            // La purge supprime les objets avant de marquer les lignes : relire l'état.
            if pages_servables(tx, piece.id, Some(numero))
                .await?
                .is_empty()
            {
                return Err(ErreurApi::Introuvable);
            }
            return Ok(alerte(dossier, piece.id, &page, "derive_absent", false));
        }
        Err(ErreurStockage::TropGrand) => {
            return Ok(alerte(dossier, piece.id, &page, "derive_altere", true));
        }
        Err(_) => return Err(ErreurApi::Interne(CategorieErreur::Stockage)),
    };
    if !conforme(&page, &octets) {
        return Ok(alerte(dossier, piece.id, &page, "derive_altere", true));
    }
    Ok(Resultat::lecture(image_png(octets)))
}

/// Refus uniforme (500) avec alerte au journal technique (code fixe, jamais la clé) et **entrée
/// d'audit** du dossier, validée malgré le refus : code, numéro de page et empreinte attendue,
/// jamais la clé de stockage ni un contenu. `grave` : niveau erreur ; sinon avertissement (objet
/// absent, qui peut être une purge en cours).
fn alerte(
    dossier: &DossierAutorise,
    piece: uuid::Uuid,
    page: &PageServable,
    code: &'static str,
    grave: bool,
) -> Resultat {
    if grave {
        tracing::error!(
            target: CIBLE,
            alerte = code,
            "alerte de sécurité : image dérivée non conforme à son inscription"
        );
    } else {
        tracing::warn!(
            target: CIBLE,
            alerte = code,
            "image dérivée absente alors que sa ligne n'est pas purgée (purge en cours ou perte)"
        );
    }
    let mut trace = Trace::new(PorteeAudit::Dossier(dossier.id()), "piece", piece);
    trace.donnees.push(("alerte", code.to_owned()));
    trace.donnees.push(("page", page.page.to_string()));
    trace.donnees.push((
        "empreinte_attendue",
        page.empreinte.iter().fold(String::new(), |mut a, o| {
            let _ = std::fmt::Write::write_fmt(&mut a, format_args!("{o:02x}"));
            a
        }),
    ));
    Resultat {
        reponse: ErreurApi::Interne(CategorieErreur::Stockage).into_response(),
        traces: vec![trace],
    }
}

/// Taille, empreinte et signature PNG conformes à l'inscription.
fn conforme(page: &PageServable, octets: &[u8]) -> bool {
    usize::try_from(page.taille).is_ok_and(|t| t == octets.len())
        && octets.starts_with(SIGNATURE_PNG)
        && Empreinte::calculer(octets).octets().as_slice() == page.empreinte.as_slice()
}

/// Réponse image : type **fixe**, jamais mis en cache partagé, jamais deviné par le navigateur.
fn image_png(octets: Vec<u8>) -> Response {
    let mut reponse = (StatusCode::OK, octets).into_response();
    let e = reponse.headers_mut();
    e.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    e.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    e.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline; filename=\"page.png\""),
    );
    e.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(crate::serveur::entetes::PRIVE_SANS_STOCKAGE),
    );
    e.insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
    reponse
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(octets: &[u8]) -> PageServable {
        PageServable {
            page: 1,
            cle: String::new(),
            taille: i32::try_from(octets.len()).unwrap(),
            empreinte: Empreinte::calculer(octets).octets().to_vec(),
            largeur: 1,
            hauteur: 1,
        }
    }

    #[test]
    fn seul_un_png_conforme_est_servi() {
        let png = [SIGNATURE_PNG.as_slice(), b"corps"].concat();
        assert!(conforme(&page(&png), &png));
        // Autre format sous une inscription cohérente : refusé, jamais servi sous un autre type.
        let jpeg = b"\xff\xd8\xff\xe0 corps jpeg".to_vec();
        assert!(!conforme(&page(&jpeg), &jpeg));
        // Taille ou empreinte différente de l'inscription.
        let mut p = page(&png);
        p.taille += 1;
        assert!(!conforme(&p, &png));
        let mut p = page(&png);
        p.empreinte[0] ^= 1;
        assert!(!conforme(&p, &png));
    }
}
