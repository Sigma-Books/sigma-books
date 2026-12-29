//! Stockage des **dérivés** d'une pièce : pages rasterisées par le bac à sable (L4, PR 4b ;
//! ADR 0035 point 6, menace F3.9).
//!
//! Un dérivé n'est pas une pièce : c'est une image PNG **fabriquée par Sigma**, régénérable. Elle
//! vit sous `<cabinet>/<dossier>/derive/<UUID v4>` dans un compartiment **sans verrou** (distinct
//! de celui des pièces, ADR 0015), est **purgée** après un délai d'instance, et n'est jamais remise
//! à un client par URL : l'API seule la sert (clé non devinable, aucune URL signée sortante).
//!
//! Écriture seulement après un verdict d'antivirus `sain` (superviseur). Si l'inscription en base
//! échoue après l'écriture, le superviseur retire les objets sans lien en base (au mieux) ; ce
//! qu'il ne peut retirer reste non devinable et disparaît avec la règle de cycle de vie du
//! compartiment (exploitation, ADR 0035).
//!
//! **Compartiment sans versionnement ni verrou** : sur un compartiment versionné, `DeleteObject`
//! sans version n'ajoute qu'un marqueur de suppression et les images restent lisibles par leur
//! version ; sous verrou, une version ne se supprime pas. Le contrôle de démarrage
//! ([`StockageDerives::verifier`]) refuse donc tout compartiment qui rend un identifiant de
//! version à l'écriture.

use std::fmt;

use axum::body::Bytes;
use axum::http::{Method, StatusCode};
use rusty_s3::actions::{DeleteObject, GetObject, PutObject};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use uuid::Uuid;

use super::s3::{
    ConfigurationS3, ErreurConfigurationS3, TAILLE_REPONSE_CONFIGURATION, VALIDITE_SIGNATURE,
    echanger,
};
use super::stockage::{ErreurStockage, Futur};
use crate::base::{IdCabinet, IdDossier};

/// Clé d'un dérivé : `<cabinet>/<dossier>/derive/<UUID v4>`.
#[derive(Clone, PartialEq, Eq)]
pub struct CleDerive(String);

impl CleDerive {
    /// Clé neuve, d'UUID v4 tiré au hasard.
    #[must_use]
    pub fn nouvelle(cabinet: IdCabinet, dossier: IdDossier) -> Self {
        Self(format!("{cabinet}/{dossier}/derive/{}", Uuid::new_v4()))
    }

    /// Clé relue de la base : refusée si elle ne porte pas le cabinet et le dossier attendus et un
    /// UUID sous `derive/` (une ligne altérée ne désigne jamais l'objet d'un autre tenant).
    #[must_use]
    pub fn relue(texte: &str, cabinet: IdCabinet, dossier: IdDossier) -> Option<Self> {
        let reste = texte.strip_prefix(&format!("{cabinet}/{dossier}/derive/"))?;
        let uuid = Uuid::try_parse(reste).ok()?;
        (uuid.to_string() == reste).then(|| Self(texte.to_owned()))
    }

    /// La clé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CleDerive {
    /// La clé cite cabinet et dossier : jamais dans un journal.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CleDerive(..)")
    }
}

/// Lecture **seule** d'un dérivé : ce que le serveur HTTP reçoit pour servir la visionneuse (L4,
/// PR 16a-3). Le type n'offre ni écriture ni suppression : un défaut du serveur ne peut pas altérer
/// le compartiment. En production, les identifiants de cette instance sont une politique de
/// **lecture seule** sur `*/derive/*` (`SIGMA_DERIVES_S3_LECTURE_CLE`).
pub trait LectureDerives: Send + Sync + 'static {
    /// Lit un dérivé, au plus `taille_max` octets ([`ErreurStockage::TropGrand`] au-delà).
    fn lire<'a>(
        &'a self,
        cle: &'a CleDerive,
        taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>>;
}

/// Stockage des dérivés : écriture, lecture, **suppression** (purge).
pub trait StockageDerives: Send + Sync + 'static {
    /// Écrit un PNG sous une clé neuve ; refuse d'écraser.
    fn deposer<'a>(
        &'a self,
        cle: &'a CleDerive,
        png: &'a [u8],
    ) -> Futur<'a, Result<(), ErreurStockage>>;

    /// Lit un dérivé, au plus `taille_max` octets.
    fn lire<'a>(
        &'a self,
        cle: &'a CleDerive,
        taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>>;

    /// Supprime un dérivé (purge). Un objet déjà absent est une réussite.
    fn supprimer<'a>(&'a self, cle: &'a CleDerive) -> Futur<'a, Result<(), ErreurStockage>>;

    /// Contrôle de démarrage : le compartiment est joignable et **supprimable** (sans verrou).
    fn verifier(&self) -> Futur<'_, Result<(), ErreurStockage>>;
}

/// Dérivés sur un service compatible S3 (compartiment sans verrou).
pub struct StockageDerivesS3 {
    compartiment: Bucket,
    identifiants: Credentials,
}

impl fmt::Debug for StockageDerivesS3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StockageDerivesS3")
            .field("compartiment", &self.compartiment.name())
            .finish_non_exhaustive()
    }
}

impl StockageDerivesS3 {
    /// Stockage sur ce compartiment (point d'accès `http`, comme celui des pièces).
    ///
    /// # Errors
    /// [`ErreurConfigurationS3`] si le point d'accès ou le nom du compartiment sont refusés.
    pub fn new(config: ConfigurationS3) -> Result<Self, ErreurConfigurationS3> {
        if config.point_acces.scheme() != "http" || config.point_acces.host_str().is_none() {
            return Err(ErreurConfigurationS3);
        }
        let style = if config.style_chemin {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let compartiment = Bucket::new(
            config.point_acces,
            style,
            config.compartiment,
            config.region,
        )
        .map_err(|_| ErreurConfigurationS3)?;
        Ok(Self {
            compartiment,
            identifiants: config.identifiants,
        })
    }

    async fn supprimer_cle(&self, cle: &str) -> Result<(), ErreurStockage> {
        let action = DeleteObject::new(&self.compartiment, Some(&self.identifiants), cle);
        let url = action.sign(VALIDITE_SIGNATURE);
        let r = echanger(
            Method::DELETE,
            &url,
            &[],
            Bytes::new(),
            TAILLE_REPONSE_CONFIGURATION,
        )
        .await?;
        if r.statut.is_success() || r.statut == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(ErreurStockage::Refus(r.statut.as_u16()))
        }
    }

    async fn lire_cle(
        &self,
        cle: &CleDerive,
        taille_max: usize,
    ) -> Result<Vec<u8>, ErreurStockage> {
        let action = GetObject::new(&self.compartiment, Some(&self.identifiants), cle.as_str());
        let url = action.sign(VALIDITE_SIGNATURE);
        let r = echanger(Method::GET, &url, &[], Bytes::new(), taille_max).await?;
        match r.statut {
            StatusCode::OK => Ok(r.corps),
            StatusCode::NOT_FOUND => Err(ErreurStockage::Absent),
            s => Err(ErreurStockage::Refus(s.as_u16())),
        }
    }

    /// Écrit le PNG ; rend l'identifiant de version annoncé par le service, s'il y en a un.
    async fn deposer_cle(&self, cle: &str, png: &[u8]) -> Result<Option<String>, ErreurStockage> {
        let entetes = [
            ("content-type", "image/png".to_owned()),
            ("if-none-match", "*".to_owned()),
        ];
        let mut action = PutObject::new(&self.compartiment, Some(&self.identifiants), cle);
        for (nom, valeur) in &entetes {
            action.headers_mut().insert(*nom, valeur.clone());
        }
        let url = action.sign(VALIDITE_SIGNATURE);
        let r = echanger(
            Method::PUT,
            &url,
            &entetes,
            Bytes::copy_from_slice(png),
            TAILLE_REPONSE_CONFIGURATION,
        )
        .await?;
        if r.statut == StatusCode::OK {
            Ok(r.entetes
                .get("x-amz-version-id")
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty() && *v != "null" && v.len() <= 1024)
                .map(str::to_owned))
        } else {
            Err(ErreurStockage::Refus(r.statut.as_u16()))
        }
    }

    /// Supprime une **version** précise (nettoyage de la sentinelle d'un compartiment versionné).
    async fn supprimer_version(&self, cle: &str, version: &str) -> Result<(), ErreurStockage> {
        let mut action = DeleteObject::new(&self.compartiment, Some(&self.identifiants), cle);
        action.query_mut().insert("versionId", version);
        let url = action.sign(VALIDITE_SIGNATURE);
        let r = echanger(
            Method::DELETE,
            &url,
            &[],
            Bytes::new(),
            TAILLE_REPONSE_CONFIGURATION,
        )
        .await?;
        if r.statut.is_success() || r.statut == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(ErreurStockage::Refus(r.statut.as_u16()))
        }
    }
}

impl LectureDerives for StockageDerivesS3 {
    fn lire<'a>(
        &'a self,
        cle: &'a CleDerive,
        taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>> {
        Box::pin(self.lire_cle(cle, taille_max))
    }
}

impl StockageDerives for StockageDerivesS3 {
    fn deposer<'a>(
        &'a self,
        cle: &'a CleDerive,
        png: &'a [u8],
    ) -> Futur<'a, Result<(), ErreurStockage>> {
        Box::pin(async move { self.deposer_cle(cle.as_str(), png).await.map(|_| ()) })
    }

    fn lire<'a>(
        &'a self,
        cle: &'a CleDerive,
        taille_max: usize,
    ) -> Futur<'a, Result<Vec<u8>, ErreurStockage>> {
        Box::pin(self.lire_cle(cle, taille_max))
    }

    fn supprimer<'a>(&'a self, cle: &'a CleDerive) -> Futur<'a, Result<(), ErreurStockage>> {
        Box::pin(self.supprimer_cle(cle.as_str()))
    }

    fn verifier(&self) -> Futur<'_, Result<(), ErreurStockage>> {
        Box::pin(async move {
            // Sentinelle : écrite, puis supprimée. Un compartiment sans droit de suppression la
            // refuse. Un compartiment **versionné** (donc le seul qui puisse être verrouillé)
            // rend un identifiant de version à l'écriture : la suppression sans version y
            // réussirait sans rien purger, ce qu'une simple suppression ne prouve pas. Il est
            // refusé, après un nettoyage au mieux de la version écrite.
            let cle = format!("sentinelle/{}", Uuid::new_v4());
            let version = self
                .deposer_cle(&cle, b"sigma-books sentinelle des derives\n")
                .await?;
            if let Some(version) = version {
                let _ = self.supprimer_version(&cle, &version).await;
                return Err(ErreurStockage::CompartimentVersionne);
            }
            self.supprimer_cle(&cle).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_cle_porte_le_tenant_derive_et_un_uuid_neuf() {
        let (c, d) = (IdCabinet::nouveau(), IdDossier::nouveau());
        let a = CleDerive::nouvelle(c, d);
        assert_ne!(a, CleDerive::nouvelle(c, d));
        assert!(a.as_str().starts_with(&format!("{c}/{d}/derive/")));
        assert_eq!(CleDerive::relue(a.as_str(), c, d), Some(a.clone()));
        assert_eq!(CleDerive::relue(a.as_str(), c, IdDossier::nouveau()), None);
        assert_eq!(
            CleDerive::relue(&format!("{c}/{d}/{}", Uuid::new_v4()), c, d),
            None
        );
        assert_eq!(
            CleDerive::relue(&format!("{c}/{d}/derive/{}", Uuid::new_v4().simple()), c, d),
            None
        );
        assert_eq!(format!("{a:?}"), "CleDerive(..)");
    }
}
