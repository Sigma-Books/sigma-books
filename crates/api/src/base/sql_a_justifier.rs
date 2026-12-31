//! Fragments SQL **partagés** de la définition de « à justifier » (spec §9.6 ; `docs/lots/L3.md:56` ;
//! ADR 0042, amendement de la PR 13b-4) : une seule écriture du prédicat, reprise par la liste des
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
//! - `a_justifier` : `p.nature = 'attente'` et `brouillon_en_cours`.
//!
//! La ligne est « à justifier » quand `p.nature = 'attente'` **et** [`brouillon_en_cours`] : sa
//! **dernière** proposition a pour contrepartie le compte d'attente du dossier et son brouillon
//! existe encore ou est devenu une écriture validée.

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
            "(p.nature = 'attente' AND " brouillon_en_cours ")" $($reste)*
        )
    };
    // Entrée.
    ([$($macro:tt)+] [$($tete:tt)*] $($reste:tt)*) => {
        $crate::base::sql_a_justifier::requete!(@lit [$($macro)+] [$($tete)*] [""] $($reste)*)
    };
}

pub(crate) use requete;
