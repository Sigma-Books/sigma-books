//! File de validation : faits relus en base sur les propositions de l'IA et **éligibilité à la
//! validation par lot** (L4, PR 16a ; ADR 0039 point 6 ; spec §8.7, §20).
//!
//! Lecture seule, sous le rôle applicatif, dans la transaction du contexte de tenant : chaque
//! requête filtre par le cabinet **et** le dossier du contexte, en plus de la RLS (ADR 0011).
//!
//! # Ce que « éligible » veut dire
//! Le niveau de confiance est **calculé et inscrit par le code** à la création de la proposition
//! (`brouillon.confiance`, écrit par `sigma_ia` seul ; le rôle applicatif n'a aucun `UPDATE` sur
//! `origine`, `confiance`, `confiance_raisons` ni `alertes`). Le navigateur n'en est jamais la
//! source. [`motifs_ineligibilite`] ne **recalcule** pas le score : il relit en base ce que le
//! niveau inscrit suppose et que le temps a pu changer (une retouche humaine, un doublon proposé
//! depuis, une pièce écartée ou retraitée, un tiers archivé). Une même fonction sert à la liste et à
//! la validation par lot (PR 16a-2) : l'interface n'affiche jamais une éligibilité que l'API ne
//! reconnaît pas.
//!
//! **Limites** : une règle d'imputation `suspendue` après la proposition n'est pas relue
//! (`proposition_ia` ne porte pas l'identifiant de la règle appliquée) ; la qualité d'image et le
//! tiers connu sont ceux du calcul initial. `lire_faits` ne pose **aucun verrou** et omet sans erreur
//! un identifiant qui n'est pas d'origine `ia` : la validation par lot des « élevés » (PR 16a-2) verrouille brouillons,
//! tiers (ceux des lignes et ceux des propositions, [`tiers_des_propositions`]) et pièces, relit les
//! faits dans sa transaction et refuse tout identifiant absent (tout ou rien).
//!
//! Le résultat est une liste de **codes stables** (jamais un texte) : vide, la proposition est
//! éligible. « Élevé » ne rend l'écriture qu'**éligible** (règle absolue 6, B'3) : la validation reste
//! un acte humain explicite.

use time::Date;
use uuid::Uuid;

use super::{ErreurBase, IdCabinet, IdDossier, TransactionTenant};

fn tenant(tx: &TransactionTenant) -> Result<(IdCabinet, IdDossier), ErreurBase> {
    let c = tx.contexte();
    let dossier = c.id_dossier().ok_or(ErreurBase::Donnee(
        "file de validation hors du contexte d'un dossier",
    ))?;
    Ok((c.id_cabinet(), dossier))
}

/// Tiers reconnus par les propositions de l'IA des brouillons `ids` (ceux que l'éligibilité relit :
/// `tiers_inutilisable`), à verrouiller avant de relire les faits.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn tiers_des_propositions(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        r#"SELECT DISTINCT pi.tiers_id AS "tiers!" FROM proposition_ia pi
           WHERE pi.cabinet_id = $1 AND pi.dossier_id = $2 AND pi.brouillon_id = ANY($3)
             AND pi.tiers_id IS NOT NULL"#,
        cabinet.uuid(),
        dossier.uuid(),
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Parmi `ids`, ceux qui sont des **écritures validées** du dossier du contexte (le brouillon validé
/// disparaît et son identifiant devient celui de l'écriture : rejouer un lot les reconnaît).
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn ecritures_validees(
    tx: &mut TransactionTenant,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    Ok(sqlx::query_scalar!(
        "SELECT id FROM ecriture_validee \
         WHERE cabinet_id = $1 AND dossier_id = $2 AND id = ANY($3)",
        cabinet.uuid(),
        dossier.uuid(),
        ids,
    )
    .fetch_all(tx.connexion())
    .await?)
}

/// Ce que la base dit d'un brouillon d'origine `ia`. Les booléens sont des faits distincts relus
/// tels quels : les regrouper dans une énumération en cacherait le motif d'inéligibilité.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct FaitsProposition {
    /// Identifiant du brouillon.
    pub brouillon: Uuid,
    /// Version du brouillon (verrou optimiste).
    pub version: i32,
    /// Libellé (donnée non fiable : jamais interprété).
    pub libelle: String,
    /// Date comptable.
    pub date: Date,
    /// Code du journal.
    pub journal: String,
    /// Total des débits, décimal exact en texte.
    pub total_debit: String,
    /// Drapeau « à revoir ».
    pub a_revoir: bool,
    /// Niveau inscrit sur le brouillon : `faible`, `moyen` ou `eleve`.
    pub niveau: Option<String>,
    /// Raisons du niveau (codes stables).
    pub raisons: Vec<String>,
    /// Alertes inscrites sur le brouillon (codes stables).
    pub alertes: Vec<String>,
    /// Un autre utilisateur que le créateur a retouché le brouillon.
    pub retouche_humaine: bool,
    /// Pièce principale.
    pub piece: Option<Uuid>,
    /// La pièce principale est écartée.
    pub piece_ecartee: bool,
    /// État courant du traitement de la pièce principale.
    pub piece_etat: Option<String>,
    /// Niveau de la proposition (`proposition_ia`), s'il y en a une.
    pub proposition_niveau: Option<String>,
    /// Alertes de la proposition.
    pub proposition_alertes: Vec<String>,
    /// Étage de l'imputation : `regle`, `historique` ou `modele`.
    pub origine_imputation: Option<String>,
    /// Tiers reconnu.
    pub tiers: Option<Uuid>,
    /// Le tiers est archivé ou inactif (défaut sûr : `actif` faux sans archivage est possible).
    pub tiers_archive: bool,
    /// Propositions de doublon **sans décision** sur une pièce liée.
    pub doublons_en_attente: i64,
    /// La pièce **principale** a été **absorbée** par une fusion décidée (elle était l'autre pièce
    /// d'une fusion qui en garde une autre) : son document est déjà celui d'un autre brouillon (même
    /// test que `decision_doublon::deja_absorbee`). Une pièce absorbée jointe en complémentaire au
    /// brouillon conservé n'est pas visée : ce brouillon est celui de la fusion.
    pub piece_absorbee: bool,
}

/// Motifs pour lesquels une proposition n'est **pas** éligible à la validation par lot (codes
/// stables ; vide : éligible). Pure : ne lit rien d'autre que `faits`.
#[must_use]
pub fn motifs_ineligibilite(faits: &FaitsProposition) -> Vec<&'static str> {
    let mut motifs = Vec::new();
    if faits.niveau.as_deref() != Some("eleve") {
        motifs.push("niveau_non_eleve");
    }
    if !faits.alertes.is_empty() || !faits.proposition_alertes.is_empty() {
        motifs.push("alertes_presentes");
    }
    if faits.a_revoir {
        motifs.push("a_revoir");
    }
    if faits.retouche_humaine {
        motifs.push("retouche_humaine");
    }
    match faits.proposition_niveau.as_deref() {
        None => motifs.push("proposition_absente"),
        Some(n) if Some(n) != faits.niveau.as_deref() => motifs.push("niveau_incoherent"),
        Some(_) => {}
    }
    if faits.tiers.is_none() || faits.tiers_archive {
        motifs.push("tiers_inutilisable");
    }
    if faits.piece.is_none() {
        motifs.push("piece_absente");
    } else if faits.piece_ecartee {
        motifs.push("piece_ecartee");
    } else if faits.piece_etat.as_deref() != Some("proposee") {
        motifs.push("piece_non_proposee");
    }
    if faits.doublons_en_attente > 0 {
        motifs.push("doublon_en_attente");
    }
    if faits.piece_absorbee {
        motifs.push("piece_absorbee");
    }
    motifs
}

/// Brouillons d'origine `ia` du dossier du contexte, par date comptable puis identifiant, au plus
/// `limite`. `ids` restreint la lecture à ces brouillons (la validation par lot relit ainsi les
/// faits de **son** lot) ; `apres` reprend après le couple `(date, identifiant)`.
///
/// # Errors
/// Hors du contexte d'un dossier, ou erreur de PostgreSQL.
pub async fn lire_faits(
    tx: &mut TransactionTenant,
    ids: Option<&[Uuid]>,
    apres: Option<(Date, Uuid)>,
    limite: i64,
) -> Result<Vec<FaitsProposition>, ErreurBase> {
    let (cabinet, dossier) = tenant(tx)?;
    let (apres_date, apres_id) = apres.unzip();
    let lignes = sqlx::query!(
        r#"
        SELECT b.id, b.version, b.libelle, b.date_comptable, j.code AS journal, b.a_revoir,
               b.confiance AS "confiance?", b.confiance_raisons, b.alertes,
               (SELECT COALESCE(sum(l.montant) FILTER (WHERE l.sens = 'debit'), 0)::text
                  FROM brouillon_ligne l
                 WHERE l.cabinet_id = b.cabinet_id AND l.dossier_id = b.dossier_id
                   AND l.brouillon_id = b.id) AS "total_debit!",
               EXISTS (SELECT 1 FROM brouillon_contributeur c
                        WHERE c.cabinet_id = b.cabinet_id AND c.dossier_id = b.dossier_id
                          AND c.brouillon_id = b.id
                          AND c.utilisateur_id <> b.cree_par) AS "retouche_humaine!",
               bp.piece_id AS "piece?",
               (p.ecartee_le IS NOT NULL) AS "piece_ecartee?",
               (SELECT t.etat FROM traitement_piece t
                 WHERE t.cabinet_id = b.cabinet_id AND t.dossier_id = b.dossier_id
                   AND t.piece_id = bp.piece_id
                 ORDER BY t.rang DESC LIMIT 1) AS "piece_etat?",
               pi.niveau AS "proposition_niveau?", pi.alertes AS "proposition_alertes?",
               pi.origine_imputation AS "origine_imputation?", pi.tiers_id AS "tiers?",
               (ti.archive_le IS NOT NULL OR NOT ti.actif) AS "tiers_archive?",
               (SELECT count(DISTINCT (d.piece_a, d.piece_b, d.couche))
                  FROM brouillon_piece l
                  JOIN doublon_piece d ON d.cabinet_id = l.cabinet_id
                                      AND d.dossier_id = l.dossier_id
                                      AND (d.piece_a = l.piece_id OR d.piece_b = l.piece_id)
                 WHERE l.cabinet_id = b.cabinet_id AND l.dossier_id = b.dossier_id
                   AND l.brouillon_id = b.id
                   AND NOT EXISTS (SELECT 1 FROM decision_doublon x
                                    WHERE x.cabinet_id = d.cabinet_id
                                      AND x.dossier_id = d.dossier_id
                                      AND x.piece_a = d.piece_a AND x.piece_b = d.piece_b
                                      AND x.couche = d.couche)) AS "doublons_en_attente!",
               EXISTS (SELECT 1 FROM brouillon_piece l
                         JOIN decision_doublon x ON x.cabinet_id = l.cabinet_id
                                                AND x.dossier_id = l.dossier_id
                                                AND x.decision = 'fusion'
                                                AND x.piece_conservee <> l.piece_id
                                                AND (x.piece_a = l.piece_id
                                                     OR x.piece_b = l.piece_id)
                        WHERE l.cabinet_id = b.cabinet_id AND l.dossier_id = b.dossier_id
                          AND l.brouillon_id = b.id
                          AND l.role = 'principale') AS "piece_absorbee!"
        FROM brouillon b
        JOIN journal j ON j.cabinet_id = b.cabinet_id AND j.dossier_id = b.dossier_id
                      AND j.id = b.journal_id
        LEFT JOIN brouillon_piece bp ON bp.cabinet_id = b.cabinet_id
                      AND bp.dossier_id = b.dossier_id AND bp.brouillon_id = b.id
                      AND bp.role = 'principale'
        LEFT JOIN piece p ON p.cabinet_id = bp.cabinet_id AND p.dossier_id = bp.dossier_id
                      AND p.id = bp.piece_id
        LEFT JOIN proposition_ia pi ON pi.cabinet_id = b.cabinet_id
                      AND pi.dossier_id = b.dossier_id AND pi.brouillon_id = b.id
        LEFT JOIN tiers ti ON ti.cabinet_id = pi.cabinet_id AND ti.dossier_id = pi.dossier_id
                      AND ti.id = pi.tiers_id
        WHERE b.cabinet_id = $1 AND b.dossier_id = $2 AND b.origine = 'ia'
          AND ($3::uuid[] IS NULL OR b.id = ANY($3))
          AND ($4::date IS NULL OR (b.date_comptable, b.id) > ($4, $5::uuid))
        ORDER BY b.date_comptable, b.id
        LIMIT $6
        "#,
        cabinet.uuid(),
        dossier.uuid(),
        ids,
        apres_date,
        apres_id,
        limite,
    )
    .fetch_all(tx.connexion())
    .await?;
    Ok(lignes
        .into_iter()
        .map(|l| FaitsProposition {
            brouillon: l.id,
            version: l.version,
            libelle: l.libelle,
            date: l.date_comptable,
            journal: l.journal,
            total_debit: l.total_debit,
            a_revoir: l.a_revoir,
            niveau: l.confiance,
            raisons: l.confiance_raisons,
            alertes: l.alertes,
            retouche_humaine: l.retouche_humaine,
            piece: l.piece,
            piece_ecartee: l.piece_ecartee.unwrap_or(false),
            piece_etat: l.piece_etat,
            proposition_niveau: l.proposition_niveau,
            proposition_alertes: l.proposition_alertes.unwrap_or_default(),
            origine_imputation: l.origine_imputation,
            tiers: l.tiers,
            tiers_archive: l.tiers_archive.unwrap_or(false),
            doublons_en_attente: l.doublons_en_attente,
            piece_absorbee: l.piece_absorbee,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible() -> FaitsProposition {
        FaitsProposition {
            brouillon: Uuid::nil(),
            version: 1,
            libelle: "x".to_owned(),
            date: Date::MIN,
            journal: "AC".to_owned(),
            total_debit: "1000".to_owned(),
            a_revoir: false,
            niveau: Some("eleve".to_owned()),
            raisons: vec!["regle_validee".to_owned()],
            alertes: Vec::new(),
            retouche_humaine: false,
            piece: Some(Uuid::nil()),
            piece_ecartee: false,
            piece_etat: Some("proposee".to_owned()),
            proposition_niveau: Some("eleve".to_owned()),
            proposition_alertes: Vec::new(),
            origine_imputation: Some("regle".to_owned()),
            tiers: Some(Uuid::nil()),
            tiers_archive: false,
            doublons_en_attente: 0,
            piece_absorbee: false,
        }
    }

    #[test]
    fn une_proposition_complete_est_eligible() {
        assert_eq!(motifs_ineligibilite(&eligible()), Vec::<&str>::new());
    }

    #[test]
    fn chaque_condition_defaillante_donne_son_motif() {
        type Alteration = fn(&mut FaitsProposition);
        let cas: [(Alteration, &str); 12] = [
            (|f| f.niveau = Some("moyen".to_owned()), "niveau_non_eleve"),
            (|f| f.niveau = None, "niveau_non_eleve"),
            (|f| f.alertes.push("x".to_owned()), "alertes_presentes"),
            (
                |f| f.proposition_alertes.push("x".to_owned()),
                "alertes_presentes",
            ),
            (|f| f.a_revoir = true, "a_revoir"),
            (|f| f.retouche_humaine = true, "retouche_humaine"),
            (|f| f.proposition_niveau = None, "proposition_absente"),
            (
                |f| f.proposition_niveau = Some("moyen".to_owned()),
                "niveau_incoherent",
            ),
            (|f| f.tiers_archive = true, "tiers_inutilisable"),
            (|f| f.piece_ecartee = true, "piece_ecartee"),
            (|f| f.doublons_en_attente = 1, "doublon_en_attente"),
            (|f| f.piece_absorbee = true, "piece_absorbee"),
        ];
        for (alterer, motif) in cas {
            let mut f = eligible();
            alterer(&mut f);
            assert!(
                motifs_ineligibilite(&f).contains(&motif),
                "attendu {motif}, obtenu {:?}",
                motifs_ineligibilite(&f)
            );
        }
        for etat in ["recue", "manuelle", "quarantaine", "refusee"] {
            let mut f = eligible();
            f.piece_etat = Some(etat.to_owned());
            assert_eq!(motifs_ineligibilite(&f), ["piece_non_proposee"]);
        }
        let mut f = eligible();
        f.piece = None;
        assert_eq!(motifs_ineligibilite(&f), ["piece_absente"]);
    }

    #[test]
    fn les_motifs_s_ajoutent() {
        let mut f = eligible();
        f.niveau = Some("faible".to_owned());
        f.a_revoir = true;
        f.doublons_en_attente = 2;
        let motifs = motifs_ineligibilite(&f);
        assert!(motifs.contains(&"niveau_non_eleve"));
        assert!(motifs.contains(&"niveau_incoherent"));
        assert!(motifs.contains(&"a_revoir"));
        assert!(motifs.contains(&"doublon_en_attente"));
    }
}
