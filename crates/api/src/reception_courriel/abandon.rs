//! Consignation de l'abandon d'un message mis en file puis jamais traité (ADR 0044, amendement du
//! 2026-12-24, « Perte après 202 ») : jamais une perte silencieuse. La ligne `courriel_recu` ne
//! porte que l'adresse, l'instant, les verdicts du relais et l'**empreinte** du message : ni
//! expéditeur, ni identifiant, ni pièce, ni corps ; l'audit n'y met que des codes et l'empreinte.

use time::OffsetDateTime;
use uuid::Uuid;

use super::{Commun, Echec, depuis_base, hex, micro};
use crate::base::audit::PorteeAudit;
use crate::base::reception_courriel::{
    CodeCompteur, IssueCourriel, MotifAbandon, NouveauCourrielRecu, VerdictRelais,
    abandon_deja_consigne, inserer_courriel_recu, rechercher_adresse,
};
use crate::base::{ContexteTenant, IdCabinet, IdDossier, ouvrir_transaction};
use crate::serveur::audit::{ActeurCourriel, Trace, inscrire_traces_courriel};

/// Le message abandonné : ce qu'il faut pour le consigner, aucun corps.
pub(crate) struct MessageAbandonne<'a> {
    pub(crate) jeton_hache: &'a [u8],
    pub(crate) empreinte: &'a [u8],
    pub(crate) spf: VerdictRelais,
    pub(crate) dkim: VerdictRelais,
    pub(crate) dmarc: VerdictRelais,
    pub(crate) recu_le: OffsetDateTime,
    pub(crate) motif: MotifAbandon,
}

/// Consigne l'abandon sur l'adresse du jeton présenté, **une seule fois** (reprise après un arrêt
/// entre la consignation et la suppression de la ligne). Rend le **compteur anonyme** à incrémenter
/// quand rien n'a été écrit dans un dossier : `Some(AdresseInconnue)` (jeton sans adresse, aucun
/// dossier où écrire) ; `Some(Rejeu)` (message identique, même jeton et même corps, dont
/// l'abandon est déjà consigné : il n'est pas perdu en silence, il est compté comme un rejeu) ;
/// `None` quand l'abandon vient d'être consigné.
///
/// # Errors
/// [`Echec`] : base, droits, audit.
pub(crate) async fn consigner_abandon(
    c: &Commun,
    m: &MessageAbandonne<'_>,
) -> Result<Option<CodeCompteur>, Echec> {
    let Some(adresse) = rechercher_adresse(&c.pool, m.jeton_hache)
        .await
        .map_err(|e| depuis_base(&e))?
    else {
        return Ok(Some(CodeCompteur::AdresseInconnue));
    };
    let contexte = ContexteTenant::dossier(
        IdCabinet::depuis_uuid(adresse.cabinet),
        IdDossier::depuis_uuid(adresse.dossier),
        c.depot,
    );
    let mut tx = ouvrir_transaction(&c.pool, contexte)
        .await
        .map_err(|e| depuis_base(&e))?;
    if abandon_deja_consigne(&mut tx, adresse.id, m.empreinte)
        .await
        .map_err(|e| depuis_base(&e))?
    {
        tx.annuler().await.map_err(|e| depuis_base(&e))?;
        return Ok(Some(CodeCompteur::Rejeu));
    }
    let id = Uuid::new_v4();
    inserer_courriel_recu(
        &mut tx,
        &NouveauCourrielRecu {
            id,
            adresse: adresse.id,
            recu_le: micro(m.recu_le),
            issue: IssueCourriel::Abandonne,
            motif_abandon: Some(m.motif),
            refus: None,
            empreinte: Some(m.empreinte),
            identifiant_hache: None,
            expediteur: None,
            spf: m.spf,
            dkim: m.dkim,
            dmarc: m.dmarc,
            marque: false,
            deposees: 0,
            ecartees: 0,
        },
    )
    .await
    .map_err(|e| depuis_base(&e))?;
    let mut trace = Trace::new(
        PorteeAudit::Dossier(IdDossier::depuis_uuid(adresse.dossier)),
        "courriel",
        id,
    );
    trace
        .donnees
        .push(("issue", IssueCourriel::Abandonne.nom().to_owned()));
    trace.donnees.push(("motif", m.motif.nom().to_owned()));
    trace.donnees.push(("empreinte", hex(m.empreinte)));
    inscrire_traces_courriel(
        &mut tx,
        c.depot,
        ActeurCourriel::Systeme {
            action: "consigner_abandon_courriel",
        },
        micro(c.horloge.maintenant()),
        vec![trace],
    )
    .await
    .map_err(|e| depuis_base(&e))?;
    tx.confirmer().await.map_err(|e| depuis_base(&e))?;
    Ok(None)
}
