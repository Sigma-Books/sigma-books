//! Doublon logique d'une pièce (L4, PR 10 ; ADR 0040 points 1 à 4 ; spec §9.3 ; règle absolue 6).
//!
//! Ce module est **pur** : il ne lit ni la base, ni l'horloge, ni le réseau. Il construit la clé de
//! comparaison d'une facture ou d'un avoir lu et en tire des **propositions** de fusion. La
//! recherche des candidats (les extractions **du dossier**) et l'écriture sont dans
//! [`crate::base::doublon`] ; l'orchestration, dans l'étape `proposition` du pipeline.
//!
//! # Ce que fait la règle (rien d'automatique)
//! Deux pièces sont un doublon logique quand elles ont la même nature (achat ou vente), la même
//! nature de pièce (facture ou avoir : décision D5, une facture et son avoir ne sont jamais
//! comparés), le même émetteur, le même numéro et le même montant TTC (règle de
//! [`compta_core::doublon`]). Le résultat est une **proposition** de fusion inscrite en ajout seul :
//! aucune pièce n'est fusionnée, rejetée ni supprimée ; la décision est humaine et journalisée
//! (règle absolue 6, PR 10b).
//!
//! # Références ouvertes (2026-12-21, cf. l'ADR 0040)
//! - Tryton `modules/account_invoice/invoice.py:2198-2250` : **avertissement** (`res.user.warning`),
//!   même société, même tiers, même référence, rien sans référence (`:2229`) ;
//! - Odoo `addons/account/models/account_move.py:2099-2205` : bandeau, même société (`:2184`), même
//!   type (`:2187`), même devise (`:2188`), même tiers sauf brouillon sans partenaire (`:2189-2191`) ;
//! - OCA `edi/account_invoice_import/wizard/account_invoice_import.py:762-776`, `:797-816` : le
//!   doublon **écarte** l'import avec un avertissement ; Sigma **propose** et ne perd rien ;
//! - Dolibarr `htdocs/install/mysql/tables/llx_facture_fourn.key.sql:21` : index **unique**
//!   (`ref_supplier`, `fk_soc`, `entity`), donc un **blocage** : écarté (A1, spec §9.3, Odoo et
//!   Tryton convergent sur l'avertissement).
//!
//! # Rien de propre à un pays
//! L'identifiant légal ne sert que si le paquet du pays en définit le type (ADR 0027, 0031) ; le
//! montant est arrondi à l'échelle de la devise de tenue du dossier ; la fenêtre de dates est un
//! paramètre du dossier, absente par défaut.

use compta_core::{
    CleAchatPaye, CleLogique, Devise, DeviseTenue, EmetteurLu, IdTiers, NatureDocument,
    NaturePiece, chercher_achats_payes, chercher_doublons,
};
use ia::schema::{Facture, Recu};
use ia::valeurs::AvecDecimal;
use uuid::Uuid;

/// Nombre maximal de candidats comparés pour une pièce (borne de lecture, choix Sigma : il faudrait
/// cinq cents pièces de même nature, de même devise et de totaux voisins dans un dossier pour
/// l'atteindre). Les candidats sont lus **par pertinence** (même numéro d'abord, puis total le plus
/// proche) et le dépassement est **signalé** à l'audit (`doublons_candidats_tronques`), jamais
/// silencieux.
pub const CANDIDATS_MAX: i64 = 500;

/// Ce que la recherche rend pour une pièce : les propositions, et si la lecture des candidats a été
/// bornée (un signal d'audit, sans valeur : un doublon a pu manquer au-delà de la borne).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Doublons {
    /// Propositions à écrire (ajout seul).
    pub propositions: Vec<DoublonPropose>,
    /// Vrai si plus de [`CANDIDATS_MAX`] candidats existaient.
    pub tronque: bool,
}

/// Couche 2 de l'ADR 0040 : doublon logique.
pub const COUCHE_LOGIQUE: i16 = 2;

/// Proposition : la seconde pièce est la même facture sous une autre forme.
pub const PROPOSITION_FUSION: &str = "fusion";

/// Couche 3 de l'ADR 0040 : avis de virement et relevé (PR 12b-1).
pub const COUCHE_AVIS_RELEVE: i16 = 3;

/// Proposition : les deux pièces sont deux documents d'un même mouvement (l'avis et le relevé).
pub const PROPOSITION_LIEN: &str = "lien";

/// Couche 4 de l'ADR 0040 : reçu d'un achat déjà facturé (PR 10b-2).
pub const COUCHE_RECU_FACTURE: i16 = 4;

/// Motif de la couche 4 : un reçu et une facture d'achat du même tiers, de même TTC et de même
/// devise, à moins de la fenêtre l'un de l'autre (une seule force : le tiers est obligatoire).
pub const MOTIF_RECU_FACTURE: &str = "recu_facture_achat";

/// Clé de comparaison d'une facture ou d'un avoir lu, ou `None` si elle ne peut pas être comparée :
/// sans numéro lisible (Tryton `:2229` : pas de doublon sans référence ; ADR 0040 point 2) ou sans
/// total TTC lu.
///
/// `tiers` : le tiers du dossier auquel l'émetteur (achat) ou le destinataire (vente) a été
/// rapproché **avant** la recherche (précédent OCA). `identifiant_legal_defini` : vrai si le
/// paquet du pays définit au moins un type d'identifiant légal ; sinon l'identifiant lu est ignoré
/// et le nom sert (ADR 0040 point 2).
#[must_use]
pub fn cle_logique(
    facture: &Facture,
    nature: NatureDocument,
    nature_piece: NaturePiece,
    tiers: Option<Uuid>,
    identifiant_legal_defini: bool,
    tenue: &DeviseTenue,
) -> Option<CleLogique> {
    let partie = match nature {
        NatureDocument::Achat => facture.emetteur.as_ref(),
        NatureDocument::Vente => facture.destinataire.as_ref(),
    };
    let identifiant = identifiant_legal_defini
        .then(|| {
            partie
                .and_then(|p| p.identifiant_fiscal.as_ref())
                .map(ia::valeurs::TexteCourt::as_str)
        })
        .flatten();
    let nom = partie
        .and_then(|p| p.nom.as_ref())
        .map_or("", ia::valeurs::TexteCourt::as_str);
    let numero = facture.numero.as_ref()?.as_str();
    let total = facture.total_ttc.valeur()?.decimal();
    let date = facture.date.valeur().map(ia::valeurs::DateIso::date);
    let tiers = tiers.and_then(|t| IdTiers::parse(&t.to_string()).ok());
    CleLogique::nouvelle(
        nature,
        nature_piece,
        EmetteurLu {
            tiers,
            identifiant_legal: identifiant,
            nom,
        },
        numero,
        total,
        tenue,
        date,
    )
}

/// Devise du document, ou celle de tenue du dossier quand le document n'en porte pas (la lecture
/// valide le montant à l'échelle de la devise déclarée, sinon de celle du dossier).
fn devise_du_document(lue: Option<&str>, tenue: DeviseTenue) -> Option<Devise> {
    lue.map_or(Some(tenue.devise()), |code| Devise::parse(code).ok())
}

/// Clé « achat payé » d'une **facture d'achat** (couche 4), ou `None` : ni avoir ni vente
/// (l'appelant ne présente que des factures d'achat, D5), tiers inconnu, total ou date absents.
#[must_use]
pub fn cle_achat_facture(
    facture: &Facture,
    tiers: Option<Uuid>,
    tenue: &DeviseTenue,
) -> Option<CleAchatPaye> {
    let devise = devise_du_document(
        facture.devise.valeur().map(ia::valeurs::CodeDevise::as_str),
        *tenue,
    )?;
    CleAchatPaye::nouvelle(
        tiers.and_then(|t| IdTiers::parse(&t.to_string()).ok()),
        facture.total_ttc.valeur()?.decimal(),
        devise,
        facture.date.valeur().map(ia::valeurs::DateIso::date),
    )
}

/// Clé « achat payé » d'un **reçu** (couche 4), ou `None` : commerçant non reconnu comme tiers du
/// dossier, total ou date absents. Un reçu n'a pas de numéro.
#[must_use]
pub fn cle_achat_recu(
    recu: &Recu,
    tiers: Option<Uuid>,
    tenue: &DeviseTenue,
) -> Option<CleAchatPaye> {
    let devise = devise_du_document(
        recu.devise.valeur().map(ia::valeurs::CodeDevise::as_str),
        *tenue,
    )?;
    CleAchatPaye::nouvelle(
        tiers.and_then(|t| IdTiers::parse(&t.to_string()).ok()),
        recu.total_ttc.valeur()?.decimal(),
        devise,
        recu.date.valeur().map(ia::valeurs::DateIso::date),
    )
}

/// Propositions de la couche 4 pour la pièce `courante` (un reçu ou une facture d'achat) parmi les
/// pièces **de l'autre sorte du même dossier** : un **lien** (jamais une fusion : une facture et un
/// reçu sont deux documents d'un même achat, comme l'avis et le relevé de la couche 3). Paire en
/// ordre canonique, donc la même quel que soit l'ordre de traitement.
#[must_use]
pub fn proposer_achats_payes(
    courante: Uuid,
    cle: &CleAchatPaye,
    candidats: &[(Uuid, CleAchatPaye)],
    fenetre_jours: u32,
) -> Vec<DoublonPropose> {
    chercher_achats_payes(cle, candidats, fenetre_jours)
        .into_iter()
        .filter(|autre| *autre != courante)
        .map(|autre| {
            DoublonPropose::paire(
                courante,
                autre,
                COUCHE_RECU_FACTURE,
                MOTIF_RECU_FACTURE,
                PROPOSITION_LIEN,
            )
        })
        .collect()
}

/// Un doublon proposé, tel qu'il s'écrit dans `doublon_piece` : la paire est en **ordre canonique**
/// (`piece_a < piece_b`), donc la même quel que soit l'ordre de traitement des deux pièces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoublonPropose {
    /// Plus petit identifiant de la paire.
    pub piece_a: Uuid,
    /// Plus grand identifiant de la paire.
    pub piece_b: Uuid,
    /// Couche de l'ADR 0040 (1 à 4).
    pub couche: i16,
    /// Code du motif (`doublon_piece.motif`).
    pub motif: &'static str,
    /// `fusion` ou `lien`.
    pub proposition: &'static str,
}

impl DoublonPropose {
    /// Ordonne la paire (`doublon_piece_ordre_canonique`).
    #[must_use]
    pub fn paire(
        une: Uuid,
        autre: Uuid,
        couche: i16,
        motif: &'static str,
        proposition: &'static str,
    ) -> Self {
        let (piece_a, piece_b) = if une < autre {
            (une, autre)
        } else {
            (autre, une)
        };
        Self {
            piece_a,
            piece_b,
            couche,
            motif,
            proposition,
        }
    }
}

/// Doublons logiques (couche 2) de la pièce `courante` parmi les autres pièces **du même dossier**
/// (l'appelant ne lit que celles-là), du plus fort au plus faible. Ordre des candidats et ordre de
/// traitement des pièces sans effet sur la paire écrite.
#[must_use]
pub fn proposer(
    courante: Uuid,
    cle: &CleLogique,
    candidats: &[(Uuid, CleLogique)],
    fenetre_jours: Option<u32>,
) -> Vec<DoublonPropose> {
    chercher_doublons(cle, candidats, fenetre_jours)
        .into_iter()
        .filter(|(autre, _)| *autre != courante)
        .map(|(autre, force)| {
            DoublonPropose::paire(
                courante,
                autre,
                COUCHE_LOGIQUE,
                force.code(),
                PROPOSITION_FUSION,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use compta_core::{Devise, NatureDocument, NaturePiece};
    use ia::schema::TypeDocument;

    use super::*;
    use crate::imputation::essais::piece;

    /// Devise de tenue fictive d'un pays fictif : aucune devise réelle (règle multi-pays).
    fn tenue(decimales: u8) -> DeviseTenue {
        DeviseTenue::nouvelle(Devise::parse("ZZD").unwrap(), decimales).unwrap()
    }

    fn json(nom: &str, id: &str, numero: &str, ttc: &str) -> String {
        format!(
            r#"{{"version":1,"type_document":"facture_achat",
            "emetteur":{{"nom":"{nom}","identifiant_fiscal":"{id}"}},
            "numero":"{numero}","date":"2026-12-01",
            "lignes":[{{"designation":"x","quantite":"1","prix_unitaire":"100",
                        "montant_ht":"100","taux_tva":"18"}}],
            "total_ht":"100","tva":[{{"taux":"18","montant":"18"}}],"total_ttc":"{ttc}",
            "retenues":[],"devise":"ZZD"}}"#
        )
    }

    fn cle_de(json: &str, legal: bool, tiers: Option<Uuid>) -> Option<CleLogique> {
        let f = piece(json, TypeDocument::FactureAchat, "ZZD");
        cle_logique(
            &f,
            NatureDocument::Achat,
            NaturePiece::Facture,
            tiers,
            legal,
            &tenue(2),
        )
    }

    #[test]
    fn la_meme_facture_sous_deux_formes_est_proposee_en_fusion() {
        let a = cle_de(&json("Dupont SA", "ID-1", "FA-001", "118"), false, None).unwrap();
        let b = cle_de(
            &json("DUPONT S.A.", "ID-1", "fa 001", "118.00"),
            false,
            None,
        )
        .unwrap();
        let (x, y) = (Uuid::from_u128(7), Uuid::from_u128(3));
        let propose = proposer(x, &a, &[(y, b)], None);
        assert_eq!(
            propose,
            vec![DoublonPropose {
                piece_a: y,
                piece_b: x,
                couche: 2,
                motif: "logique_probable",
                proposition: "fusion",
            }]
        );
    }

    #[test]
    fn la_paire_ecrite_ne_depend_pas_de_la_piece_traitee_en_premier() {
        let a = cle_de(&json("Dupont", "ID-1", "FA-001", "118"), false, None).unwrap();
        let b = cle_de(&json("Dupont", "ID-1", "FA-001", "118"), false, None).unwrap();
        let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(
            proposer(x, &a, &[(y, b.clone())], None),
            proposer(y, &b, &[(x, a)], None)
        );
    }

    #[test]
    fn l_identifiant_legal_ne_sert_que_si_le_pays_en_definit_le_type() {
        // Même nom, identifiants légaux différents : avec le type défini par le pays, ce sont
        // deux émetteurs (donc seulement « possible » faute de tiers) ; sans type défini, le nom
        // seul compte et l'identifiant lu est ignoré.
        let (a, b) = (
            json("Dupont", "ID-1", "FA-1", "118"),
            json("Dupont", "ID-2", "FA-1", "118"),
        );
        let (avec_a, avec_b) = (
            cle_de(&a, true, None).unwrap(),
            cle_de(&b, true, None).unwrap(),
        );
        let (sans_a, sans_b) = (
            cle_de(&a, false, None).unwrap(),
            cle_de(&b, false, None).unwrap(),
        );
        let moteur = |x: &CleLogique, y: &CleLogique| {
            proposer(
                Uuid::from_u128(1),
                x,
                &[(Uuid::from_u128(2), y.clone())],
                None,
            )
            .first()
            .map(|d| d.motif)
        };
        assert_eq!(moteur(&avec_a, &avec_b), Some("logique_possible"));
        assert_eq!(moteur(&sans_a, &sans_b), Some("logique_probable"));
    }

    #[test]
    fn sans_numero_ou_sans_total_pas_de_cle() {
        let sans_numero =
            json("Dupont", "ID-1", "FA-001", "118").replace(r#""numero":"FA-001","#, "");
        assert!(cle_de(&sans_numero, false, None).is_none());
        let sans_total =
            json("Dupont", "ID-1", "FA-001", "118").replace(r#""total_ttc":"118","#, "");
        assert!(cle_de(&sans_total, false, None).is_none());
    }

    #[test]
    fn le_tiers_connu_distingue_deux_emetteurs_de_meme_nom() {
        let j = json("Dupont", "ID-1", "FA-001", "118");
        let a = cle_de(&j, false, Some(Uuid::from_u128(10))).unwrap();
        let b = cle_de(&j, false, Some(Uuid::from_u128(11))).unwrap();
        assert_eq!(
            proposer(Uuid::from_u128(1), &a, &[(Uuid::from_u128(2), b)], None),
            Vec::new()
        );
    }

    #[test]
    fn une_facture_et_son_avoir_ne_sont_jamais_compares() {
        let j = json("Dupont", "ID-1", "FA-001", "118");
        let f = piece(&j, TypeDocument::FactureAchat, "ZZD");
        let cle = |np| cle_logique(&f, NatureDocument::Achat, np, None, false, &tenue(2)).unwrap();
        let (facture, avoir) = (cle(NaturePiece::Facture), cle(NaturePiece::Avoir));
        let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(
            proposer(x, &facture, &[(y, avoir.clone())], None),
            Vec::new()
        );
        assert_eq!(proposer(x, &avoir, &[(y, avoir.clone())], None).len(), 1);
    }

    #[test]
    fn la_fenetre_de_dates_est_celle_du_dossier() {
        let a = cle_de(&json("Dupont", "ID-1", "FA-001", "118"), false, None).unwrap();
        let b = cle_de(
            &json("Dupont", "ID-1", "FA-001", "118").replace("2026-12-01", "2026-03-01"),
            false,
            None,
        )
        .unwrap();
        let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(proposer(x, &a, &[(y, b.clone())], None).len(), 1);
        assert_eq!(proposer(x, &a, &[(y, b.clone())], Some(60)), Vec::new());
        assert_eq!(proposer(x, &a, &[(y, b)], Some(400)).len(), 1);
    }

    /// Le montant se compare à l'échelle de la devise de tenue du dossier (0, 2 ou 3 décimales),
    /// jamais à celle d'un pays.
    #[test]
    fn le_montant_est_compare_a_l_echelle_de_la_devise_de_tenue() {
        let cle = |ttc: &str, decimales| {
            // Validation à l'échelle du dossier : un total à 3 décimales n'est lu que si la devise de
            // tenue en a 3.
            let (extraction, _, _) = crate::extraction::valider_sortie(
                json("Dupont", "ID-1", "FA-001", ttc).as_bytes(),
                TypeDocument::FactureAchat,
                "ZZD",
                i16::from(decimales),
                &crate::imputation::essais::limites(),
            )
            .expect("facture valide");
            let ia::Extraction::Facture(f) = extraction else {
                panic!("facture attendue")
            };
            cle_logique(
                &f,
                NatureDocument::Achat,
                NaturePiece::Facture,
                None,
                false,
                &tenue(decimales),
            )
            .unwrap()
        };
        let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let trouve = |a: &str, b: &str, decimales| {
            !proposer(x, &cle(a, decimales), &[(y, cle(b, decimales))], None).is_empty()
        };
        // À chaque échelle, le même total (écrit avec ou sans zéros de queue) est le même, et un
        // total qui diffère d'une seule plus petite unité de la devise ne l'est jamais.
        for (decimales, meme, voisin) in [
            (0, ("118", "118"), "119"),
            (2, ("118.5", "118.50"), "118.51"),
            (3, ("118.5", "118.500"), "118.501"),
        ] {
            assert!(trouve(meme.0, meme.1, decimales), "échelle {decimales}");
            assert!(!trouve(meme.0, voisin, decimales), "échelle {decimales}");
        }
    }

    #[test]
    fn une_piece_n_est_jamais_son_propre_doublon() {
        let a = cle_de(&json("Dupont", "ID-1", "FA-001", "118"), false, None).unwrap();
        let x = Uuid::from_u128(1);
        assert_eq!(proposer(x, &a, &[(x, a.clone())], None), Vec::new());
    }

    fn recu_lu(json: &str) -> Recu {
        let (extraction, _, _) = crate::extraction::valider_sortie(
            json.as_bytes(),
            TypeDocument::Recu,
            "ZZD",
            2,
            &crate::imputation::essais::limites(),
        )
        .expect("reçu valide");
        let ia::Extraction::Recu(r) = extraction else {
            panic!("reçu attendu")
        };
        r
    }

    fn json_recu(total: &str, devise: &str, date: &str) -> String {
        format!(
            r#"{{"version":1,"type_document":"recu","commercant":{{"nom":"Dupont SA"}},
            "date":"{date}","total_ttc":"{total}","montant_tva":"0","devise":"{devise}"}}"#
        )
    }

    /// Couche 4 : le reçu et la facture d'un même achat se lient dans les deux sens, par la même
    /// paire en ordre canonique ; la fenêtre est celle de l'appelant, jamais une valeur du code.
    #[test]
    fn un_recu_et_sa_facture_se_lient_dans_les_deux_sens_par_la_meme_paire() {
        let t = Some(Uuid::from_u128(9));
        let facture = piece(
            &json("Dupont SA", "ID-1", "FA-001", "118"),
            TypeDocument::FactureAchat,
            "ZZD",
        );
        let recu = recu_lu(&json_recu("118.00", "ZZD", "2026-12-20"));
        let cf = cle_achat_facture(&facture, t, &tenue(2)).unwrap();
        let cr = cle_achat_recu(&recu, t, &tenue(2)).unwrap();
        let (f, r) = (Uuid::from_u128(5), Uuid::from_u128(2));
        let du_recu = proposer_achats_payes(r, &cr, &[(f, cf.clone())], 30);
        let de_la_facture = proposer_achats_payes(f, &cf, &[(r, cr.clone())], 30);
        assert_eq!(du_recu, de_la_facture);
        assert_eq!(
            du_recu,
            vec![DoublonPropose {
                piece_a: r,
                piece_b: f,
                couche: 4,
                motif: "recu_facture_achat",
                proposition: "lien",
            }]
        );
        // 19 jours d'écart : la fenêtre est un paramètre (SN : 30 par défaut ; pays fictif : 10).
        assert_eq!(
            proposer_achats_payes(r, &cr, &[(f, cf.clone())], 19).len(),
            1
        );
        assert_eq!(proposer_achats_payes(r, &cr, &[(f, cf)], 18), Vec::new());
    }

    #[test]
    fn la_couche_4_exige_tiers_connu_date_total_et_meme_devise() {
        let t = Some(Uuid::from_u128(9));
        let facture = piece(
            &json("Dupont SA", "ID-1", "FA-001", "118"),
            TypeDocument::FactureAchat,
            "ZZD",
        );
        assert!(cle_achat_facture(&facture, None, &tenue(2)).is_none());
        let sans_total =
            json("Dupont SA", "ID-1", "FA-001", "118").replace(r#""total_ttc":"118","#, "");
        let sans_total = piece(&sans_total, TypeDocument::FactureAchat, "ZZD");
        assert!(cle_achat_facture(&sans_total, t, &tenue(2)).is_none());
        let sans_date =
            json_recu("118", "ZZD", "2026-12-20").replace(r#""date":"2026-12-20","#, "");
        assert!(cle_achat_recu(&recu_lu(&sans_date), t, &tenue(2)).is_none());
        // Une devise étrangère lue n'est pas celle de tenue : jamais le même achat.
        let cf = cle_achat_facture(&facture, t, &tenue(2)).unwrap();
        let etranger = recu_lu(&json_recu("118", "YYD", "2026-12-20"));
        let ce = cle_achat_recu(&etranger, t, &tenue(2)).unwrap();
        assert_eq!(
            proposer_achats_payes(Uuid::from_u128(1), &ce, &[(Uuid::from_u128(2), cf)], 30),
            Vec::new()
        );
    }
}
