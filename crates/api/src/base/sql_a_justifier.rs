//! Fragments SQL **partagés** de la définition de « à justifier » (spec §9.6 ; `docs/lots/L3.md:56` ;
//! ADR 0042, amendements des PR 13b-4 et 13b-5) : une seule écriture du prédicat, reprise par la liste des
//! lignes d'un import (L3), le choix des lignes d'une demande au client (13b-1) et le tableau des
//! mouvements à justifier (13b-4).
//!
//! `sqlx::query!` exige une **chaîne littérale** (ni `concat!` ni macro dans la chaîne) : la macro
//! [`requete`] assemble donc la chaîne **à la compilation**, en jetons, sous la forme
//! `"a" + "b" + …` que `sqlx` accepte ; le SQL reste vérifié à la compilation, jamais construit à
//! l'exécution. Les fragments, nommés dans la requête par un mot-clé entre deux chaînes, supposent
//! `FROM ligne_releve l` (alias `l`) et, pour les derniers, la jointure `derniere_proposition`
//! (alias `p`) :
//!
//! - `derniere_proposition` : `LEFT JOIN LATERAL` (alias `p`), la **dernière** proposition de la
//!   ligne `l` (proposition de relevé ou d'opération de prélèvement, `cree_le DESC, id DESC`),
//!   colonnes `p.brouillon_id` et `p.nature` (`regle`, `attente`, `prelevement`) ;
//! - `brouillon_valide` : le brouillon `p.brouillon_id` est devenu une écriture validée ;
//! - `brouillon_existant` : il existe encore (ni validé ni abandonné) ;
//! - `brouillon_en_cours` : l'un ou l'autre ;
//! - `residuel_attente` : **résiduel de lettrage SIGNÉ** de l'écriture validée `p.brouillon_id` sur
//!   le compte d'attente : pour chaque ligne de l'écriture sur un compte désigné `attente_releve`
//!   (toute version de la désignation), le montant moins les liens de lettrage **non rompus** (le
//!   même calcul que `lettrage.rs`), compté **positif** dans le sens attendu de la ligne de
//!   relevé (débit pour une sortie, crédit pour une entrée) et **négatif** dans le sens opposé
//!   (Odoo somme des résiduels signés, `account_bank_statement_line.py:297`) ; 0 sans écriture
//!   validée ;
//! - `a_justifier` : `p.nature = 'attente'` et (le brouillon existe encore **ou** le résiduel
//!   d'attente signé est **différent de zéro** : Odoo `account_bank_statement_line.py:306-308`
//!   exige un résiduel nul, `is_zero`) ;
//! - `montant_a_justifier` : le montant de la ligne de relevé, ou, si l'écriture d'attente est
//!   validée et son résiduel non nul, ce **résiduel signé dans le sens de la ligne de relevé** :
//!   **même signe que la ligne** (sortie < 0, entrée > 0) quand l'attente reste à reclasser dans le
//!   sens attendu ; **signe opposé** quand un reclassement ou un crédit d'attente excède le
//!   débit (le contre-sens reste ouvert et doit être justifié). La valeur est **bornée** au
//!   montant du relevé : un débit d'attente supérieur à la ligne **masque l'excédent** (D 700 pour
//!   500, 200 lettrés : toujours 500 affiché) ; L3 ne contrôle pas ce rapport à la validation
//!   (`validation.rs` est hors périmètre), l'affichage et la demande sont seuls touchés.
//!
//! **Prédicat B** (PR 13b-5 ; Odoo `account_bank_statement_line.py:293-300` et `:306-308` : le
//! résiduel de la ligne est celui des lignes du compte d'attente lettrable, `is_reconciled` =
//! résiduel nul). La ligne est « à justifier » quand sa **dernière** proposition a pour contrepartie
//! le compte d'attente du dossier **et** soit son brouillon existe encore, soit l'écriture validée
//! laisse un résiduel d'attente signé non nul : une attente reclassée en totalité (lettrage de la
//! ligne d'attente avec la ligne de reclassement) n'est plus à justifier ; un reclassement partiel
//! laisse la ligne à justifier pour le résiduel ; une rupture du lettrage la rend de nouveau à
//! justifier.

/// Assemble une requête `sqlx` dont la chaîne mêle des littéraux et des fragments nommés.
///
/// `requete!([sqlx::query_as!] [LigneLue,] "SELECT … " derniere_proposition " WHERE …" ; args)` se
/// développe en `sqlx::query_as!(LigneLue, "" + "SELECT … " + "<fragment>" + " WHERE …", args)`.
macro_rules! requete {
    // Fin : tous les jetons sont consommés.
    (@fin [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] ; $($args:tt)*) => {
        $($macro)+($($tete)* $($sql)+, $($args)*)
    };
    // Un littéral du texte de la requête.
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] $lit:literal $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+ + $lit] $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] ; $($args:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @fin [$($macro)+] [$($tete)*] [$($sql)+] ; $($args)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] derniere_proposition $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+ + r#"LEFT JOIN LATERAL (
            SELECT u.brouillon_id, u.nature FROM (
                SELECT q.brouillon_id, q.nature, q.cree_le, q.id FROM proposition_releve q
                 WHERE q.cabinet_id = l.cabinet_id AND q.dossier_id = l.dossier_id
                   AND q.ligne_releve_id = l.id
                UNION ALL
                SELECT r.brouillon_id, 'prelevement', r.cree_le, r.id
                  FROM proposition_prelevement_ligne s
                  JOIN proposition_prelevement r
                    ON r.cabinet_id = s.cabinet_id AND r.dossier_id = s.dossier_id
                   AND r.id = s.proposition_id
                 WHERE s.cabinet_id = l.cabinet_id AND s.dossier_id = l.dossier_id
                   AND s.ligne_releve_id = l.id
            ) u
            ORDER BY u.cree_le DESC, u.id DESC LIMIT 1
        ) p ON true"#] $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] brouillon_valide $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+ + r#"EXISTS (SELECT 1 FROM ecriture_validee e
                    WHERE e.cabinet_id = l.cabinet_id AND e.dossier_id = l.dossier_id
                      AND e.id = p.brouillon_id)"#] $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] brouillon_existant $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+ + r#"EXISTS (SELECT 1 FROM brouillon b
                    WHERE b.cabinet_id = l.cabinet_id AND b.dossier_id = l.dossier_id
                      AND b.id = p.brouillon_id)"#] $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] residuel_attente $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+ + r#"COALESCE((
                SELECT sum((v.montant - COALESCE((
                    SELECT sum(k.montant) FROM lettrage_lien k
                     WHERE k.cabinet_id = v.cabinet_id AND k.dossier_id = v.dossier_id
                       AND ((k.debit_ecriture_id = v.ecriture_id AND k.debit_position = v.position)
                            OR (k.credit_ecriture_id = v.ecriture_id
                                AND k.credit_position = v.position))
                       AND NOT EXISTS (
                           SELECT 1 FROM lettrage_rupture x
                            WHERE x.cabinet_id = k.cabinet_id AND x.dossier_id = k.dossier_id
                              AND x.lettrage_id = k.lettrage_id)), 0))
                       * (CASE WHEN v.sens = (CASE WHEN l.montant < 0 THEN 'debit' ELSE 'credit' END)
                               THEN 1 ELSE -1 END))
                  FROM ecriture_validee_ligne v
                 WHERE v.cabinet_id = l.cabinet_id AND v.dossier_id = l.dossier_id
                   AND v.ecriture_id = p.brouillon_id
                   AND v.compte_numero IN (
                       SELECT c.numero FROM compte_role_dossier r
                         JOIN compte c ON c.cabinet_id = r.cabinet_id
                                      AND c.dossier_id = r.dossier_id AND c.id = r.compte_id
                        WHERE r.cabinet_id = l.cabinet_id AND r.dossier_id = l.dossier_id
                          AND r.role = 'attente_releve')), 0)"#] $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] montant_a_justifier $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+]
            "(CASE WHEN p.nature = 'attente' AND " residuel_attente
            " <> 0 THEN sign(l.montant)
                           * GREATEST(-abs(l.montant), LEAST(" residuel_attente ", abs(l.montant)))
              ELSE l.montant END)" $($reste)*
        )
    };
    // Fragments composés : réécrits en fragments plus simples.
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] brouillon_en_cours $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+]
            "(" brouillon_valide " OR " brouillon_existant ")" $($reste)*
        )
    };
    (@lit [$($macro:tt)+] [$($tete:tt)*] [$($sql:tt)+] a_justifier $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(
            @lit [$($macro)+] [$($tete)*] [$($sql)+]
            "(p.nature = 'attente' AND (" brouillon_existant " OR " residuel_attente " <> 0))"
            $($reste)*
        )
    };
    // Entrée.
    ([$($macro:tt)+] [$($tete:tt)*] $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(@lit [$($macro)+] [$($tete)*] [""] $($reste)*)
    };
}

pub(crate) use requete;
