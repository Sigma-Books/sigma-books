//! Stockage des dérivés sur S3 contre un **faux service HTTP local** (L4 PR 4b ; ADR 0035 point 6) :
//! le contrôle de démarrage refuse un compartiment versionné ou verrouillé (une suppression sans
//! version n'y purge rien), accepte un compartiment sans versionnement, et ne laisse pas la
//! sentinelle derrière lui.
//!
//! Aucun réseau réel : le faux service écoute `127.0.0.1` sur un port libre. Aucune donnée
//! personnelle, aucun pays.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use api::base::{IdCabinet, IdDossier};
use api::pieces::derives::StockageDerivesS3;
use api::pieces::s3::ConfigurationS3;
use api::pieces::{CleDerive, ErreurStockage, StockageDerives};
use rusty_s3::Credentials;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Faux service : répond à chaque requête, note `MÉTHODE chemin?requête`.
struct FauxS3 {
    adresse: String,
    requetes: Arc<Mutex<Vec<String>>>,
}

/// `versionne` : le service rend `x-amz-version-id` aux écritures (compartiment versionné).
async fn faux_s3(versionne: bool) -> FauxS3 {
    let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let adresse = ecoute.local_addr().unwrap().to_string();
    let requetes = Arc::new(Mutex::new(Vec::new()));
    let notees = Arc::clone(&requetes);
    tokio::spawn(async move {
        loop {
            let Ok((mut flux, _)) = ecoute.accept().await else {
                return;
            };
            let notees = Arc::clone(&notees);
            tokio::spawn(async move {
                let mut tampon = Vec::new();
                let mut bloc = [0u8; 4096];
                // En-têtes, puis corps selon `content-length`.
                let (fin_entetes, longueur) = loop {
                    let n = flux.read(&mut bloc).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    tampon.extend_from_slice(&bloc[..n]);
                    if let Some(i) = tampon.windows(4).position(|w| w == b"\r\n\r\n") {
                        let entetes = String::from_utf8_lossy(&tampon[..i]).to_lowercase();
                        let l = entetes
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        break (i + 4, l);
                    }
                };
                while tampon.len() < fin_entetes + longueur {
                    let n = flux.read(&mut bloc).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    tampon.extend_from_slice(&bloc[..n]);
                }
                let texte = String::from_utf8_lossy(&tampon[..fin_entetes]).into_owned();
                let ligne = texte.lines().next().unwrap_or_default();
                let mut parties = ligne.split(' ');
                let (methode, cible) = (
                    parties.next().unwrap_or_default().to_owned(),
                    parties.next().unwrap_or_default().to_owned(),
                );
                // Les paramètres de signature (X-Amz-*) varient : seule la requête utile compte.
                let utile = cible
                    .split_once('?')
                    .map(|(_, q)| q)
                    .into_iter()
                    .flat_map(|q| q.split('&'))
                    .filter(|p| p.starts_with("versionId="))
                    .collect::<Vec<_>>()
                    .join("&");
                let chemin = cible.split('?').next().unwrap_or_default();
                notees
                    .lock()
                    .unwrap()
                    .push(format!("{methode} {chemin} {utile}").trim().to_owned());
                let reponse = match methode.as_str() {
                    "PUT" if versionne => {
                        "HTTP/1.1 200 OK\r\nx-amz-version-id: v1\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    }
                    "PUT" => "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    "DELETE" => "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n",
                    _ => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                };
                let _ = flux.write_all(reponse.as_bytes()).await;
                let _ = flux.shutdown().await;
            });
        }
    });
    FauxS3 { adresse, requetes }
}

fn stockage(adresse: &str) -> StockageDerivesS3 {
    StockageDerivesS3::new(ConfigurationS3 {
        point_acces: format!("http://{adresse}").parse().unwrap(),
        compartiment: "derives-essai".to_owned(),
        region: "us-east-1".to_owned(),
        style_chemin: true,
        identifiants: Credentials::new("cle-essai", "secret-essai"),
    })
    .unwrap()
}

#[tokio::test]
async fn un_compartiment_sans_versionnement_est_accepte_et_la_sentinelle_disparait() {
    let faux = faux_s3(false).await;
    stockage(&faux.adresse).verifier().await.unwrap();
    let requetes = faux.requetes.lock().unwrap().clone();
    assert_eq!(requetes.len(), 2, "{requetes:?}");
    assert!(requetes[0].starts_with("PUT /derives-essai/sentinelle/"));
    assert!(requetes[1].starts_with("DELETE /derives-essai/sentinelle/"));
    assert!(
        !requetes[1].contains("versionId"),
        "suppression de l'objet courant : {requetes:?}"
    );
}

#[tokio::test]
async fn un_compartiment_versionne_ou_verrouille_est_refuse_apres_nettoyage_de_la_version() {
    let faux = faux_s3(true).await;
    assert_eq!(
        stockage(&faux.adresse).verifier().await,
        Err(ErreurStockage::CompartimentVersionne)
    );
    let requetes = faux.requetes.lock().unwrap().clone();
    assert_eq!(requetes.len(), 2, "{requetes:?}");
    assert!(requetes[0].starts_with("PUT "));
    // La version écrite est retirée par son identifiant, pas par un marqueur de suppression.
    assert!(
        requetes[1].starts_with("DELETE ") && requetes[1].ends_with("versionId=v1"),
        "{requetes:?}"
    );
}

#[tokio::test]
async fn un_depot_ne_depend_pas_du_versionnement_et_la_cle_porte_le_tenant() {
    let faux = faux_s3(false).await;
    let (cabinet, dossier) = (IdCabinet::nouveau(), IdDossier::nouveau());
    let cle = CleDerive::nouvelle(cabinet, dossier);
    let s = stockage(&faux.adresse);
    s.deposer(&cle, b"\x89PNG").await.unwrap();
    s.supprimer(&cle).await.unwrap();
    let requetes = faux.requetes.lock().unwrap().clone();
    assert!(requetes[0].contains(&format!("{cabinet}/{dossier}/derive/")));
}
