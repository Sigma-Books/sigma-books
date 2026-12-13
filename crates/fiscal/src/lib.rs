//! Paramètres fiscaux par pays, versionnés et sourcés (ADR 0030).
//!
//! - le **socle** (`data/socle/`) fixe, pour tous les pays, les codes de régime génériques et ce
//!   que `compta-core` en suppose ;
//! - un **paquet de pays** (`data/pays/<xx>/<version>/`) apporte les valeurs sourcées du pays :
//!   taux, articles et pages, droit à déduction, exigibilité, validité dans le temps, motifs
//!   d'exonération, rétention des pièces, prélèvements et taxes perçus à la source
//!   (`prelevements.toml`). Une version publiée est **immuable** ;
//! - une [`ParametresFiscaux`] est une version chargée et validée ; sa [`VueAuJour`]
//!   implémente [`compta_core::ReferentielFiscal`] à la date d'une écriture ;
//! - le [`Registre`] associe un pays à ses versions et choisit celle qui s'applique à une date,
//!   avec les versions propres à un dossier ([`VersionsDuDossier`]).
//!
//! - les **données de protection des données personnelles** d'un pays (`data/protection/`,
//!   [`RegistreProtection`]) forment une série **indépendante** : autorité, loi, formalités de
//!   transfert, règle de stockage des factures (ADR 0036 point 3).
//!
//! `compta-core` ne connaît aucune de ces valeurs.

#![forbid(unsafe_code)]

mod date;
mod erreur;
mod officiel;
mod protection;
mod registre;
mod socle;
mod types;
mod version;

pub use erreur::ErreurFiscale;
pub use protection::{
    DonneeTexte, ProtectionDonnees, RegistreProtection, RetentionTraitement, SourceLegale,
    StockageFactures,
};
pub use registre::{Registre, VersionsDuDossier};
pub use socle::{PrelevementSocle, RegimeSocle, Socle};
pub use types::{
    Assiette, CodePrelevement, Deduction, ExigibiliteLegale, Portee, Retention, RoleTaux, TauxNomme,
};
pub use version::{
    Chevauchement, Document, ExonerationPrelevement, MOTIF_MAX_OCTETS, MotifExoneration,
    ParametresFiscaux, Prelevement, RegimeTva, Surcharge, VueAuJour, motif_sur,
};
