//! Application d'une règle d'imputation **active** à une pièce (L4, PR 11b ; ADR 0041 points 1 et
//! « Pour la PR 11b » ; spec §8.5 étage 1). Module **pur** : ni base, ni horloge, ni réseau.
//!
//! # Déterminisme (source : moteurs de référence, ouverts le 2026-12-22)
//! - **Ordre** : les règles actives sont lues dans l'ordre `(rang, identifiant)` et **la première qui
//!   correspond l'emporte** (Tryton `account_statement_rule/account.py:41` `Rule.search([])` dans l'ordre
//!   de `sequence`, `:50-55` `break` à la première correspondance ; Odoo `account_reconcile_model.py:98`
//!   `_order = 'sequence, id'` ; OCA `account_reconcile_oca/models/account_reconcile_model.py:185` tri
//!   par `sequence`, `account_bank_statement_line.py:966` `rule_models[0]`).
//! - **Pas de repli sur la suivante** : une fois la première règle qui correspond désignée, elle décide
//!   seule. Tryton sort de la boucle (`break`, `:55`) même si `apply` ne produit aucune ligne
//!   (`:141-148`). Si son effet est inapplicable (compte archivé depuis…), aucune règle ne s'applique et
//!   l'historique, puis le modèle, prennent la suite : une règle de rang plus bas ne passe jamais devant
//!   une règle de rang plus haut. Le motif est gardé (`proposition_ia.regle_ecartee_*`). Il en va de
//!   même d'une règle de rang plus haut dont le mot-clé **ne peut plus être évalué** (expression qui ne
//!   se compile plus avec les bornes de l'instance) : on ne sait pas si elle correspondrait ; le
//!   balayage s'arrête et `motif_invalide` est gardé (choix Sigma : refuser plutôt que supposer).
//! - **Critères en ET** (Tryton `:116-139` : chaque critère qui échoue rend `False` ; Odoo combine
//!   libellé, tiers et montant) : le tiers, s'il est donné, et le mot-clé, s'il est donné.
//! - **Désactivation** : seules les règles `active` sont lues (Odoo `:102` `active`, OCA `:176`
//!   `WHERE active`) ; ici l'état `active` d'une règle apprise est un acte humain (`0644`).
//!
//! # Choix Sigma (aucun moteur ne tranche)
//! - **Mot-clé et lignes** : l'imputation de la pièce attribue **un** compte à **toutes** ses lignes (comme
//!   l'historique du tiers). Une règle de mot-clé ne s'applique donc que si le **libellé de chaque ligne**
//!   le contient : elle n'impute jamais une ligne qui ne le porte pas.
//! - **Compte revérifié à chaque application** (ADR 0041 point 10 ; Tryton ne contrôle le compte
//!   qu'à la définition, `account.py:294-300` : domaine `closed != True`) : un compte archivé depuis,
//!   devenu collectif, ou hors du plan n'est jamais imputé.
//! - **Ventilation de TVA** : l'assemblage ne choisit qu'**un** compte de TVA pour tous les taux de la
//!   pièce ; une règle porte donc **zéro** compte de TVA (le défaut de l'écriture type s'applique) ou
//!   **un** (il remplace ce défaut ; il doit avoir un rôle de TVA du paquet, **aucun contrôle de sens**
//!   au-delà : autoliquidation possible, comme ADR 0026 §2). Plusieurs comptes de TVA ne se rapportent à aucun taux : la
//!   règle est écartée (`tva_non_applicable`).
//!
//! Aucun numéro de compte n'est écrit ici (règle absolue 9) : tout vient de la règle, du plan du
//! dossier et des rôles de TVA du paquet (`syscohada::ComptesTva`).

use compta_core::{CodeJournal, Journaux, NumeroCompte, PlanComptes};
use formats::motif::{BornesMotif, Motif};
use syscohada::ComptesTva;
use uuid::Uuid;

/// Mot-clé d'une règle : comparaison simple (sans tenir compte de la casse) ou expression linéaire
/// bornée (même moteur et mêmes bornes que les règles de relevé).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotCle {
    /// Le libellé contient la valeur.
    Contient(String),
    /// Le libellé correspond à l'expression.
    Expression(String),
}

/// Règle active, dans sa version courante, telle que la lit l'imputation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegleActive {
    /// Identifiant de la règle.
    pub id: Uuid,
    /// Version appliquée.
    pub version: i32,
    /// Tiers visé, s'il y en a un.
    pub tiers: Option<Uuid>,
    /// Mot-clé, s'il y en a un.
    pub mot_cle: Option<MotCle>,
    /// Compte d'imputation.
    pub compte: String,
    /// Journal, s'il est imposé.
    pub journal: Option<String>,
    /// Comptes de TVA (zéro ou un : voir le module).
    pub tva: Vec<String>,
}

/// Pourquoi une règle qui correspond (ou qu'on ne sait pas évaluer) n'est pas appliquée : code stable,
/// conservé avec la proposition (`regle_ecartee_motif`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotifEcarte {
    /// Le compte n'est plus un compte de mouvement actif du plan, est collectif ou est de TVA.
    CompteInutilisable,
    /// Le journal n'existe plus dans le dossier.
    JournalInconnu,
    /// Compte de TVA absent du plan, inactif, non désigné par le paquet, ou plusieurs comptes.
    TvaNonApplicable,
    /// L'assemblage de l'écriture refuse le choix de la règle (compte de sens incompatible avec la
    /// pièce, journal d'un autre genre ou ambigu).
    EffetIncompatible,
    /// Le mot-clé ne se compile plus avec les bornes d'instance : la règle n'est pas évaluable.
    MotifInvalide,
}

impl MotifEcarte {
    /// Code stocké.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::CompteInutilisable => "compte_inutilisable",
            Self::JournalInconnu => "journal_inconnu",
            Self::TvaNonApplicable => "tva_non_applicable",
            Self::EffetIncompatible => "effet_incompatible",
            Self::MotifInvalide => "motif_invalide",
        }
    }
}

/// Effet d'une règle, revérifié contre le dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effet {
    /// Compte d'imputation (de mouvement, actif, ni collectif ni de TVA).
    pub compte: NumeroCompte,
    /// Journal imposé, s'il y en a un.
    pub journal: Option<CodeJournal>,
    /// Compte de TVA qui remplace celui de l'écriture type, s'il y en a un.
    pub compte_tva: Option<NumeroCompte>,
}

/// Issue de la recherche de la règle d'une pièce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recherche<'a> {
    /// Aucune règle ne correspond.
    Aucune,
    /// La première qui correspond.
    Trouvee(&'a RegleActive),
    /// Une règle, avant toute autre qui correspondrait, n'est pas évaluable (mot-clé illisible) :
    /// le balayage s'arrête, aucune règle ne s'applique.
    Illisible(Uuid),
}

/// Première règle qui correspond, dans l'ordre donné. `libelles` : le libellé de chaque ligne de la
/// pièce (`None` : la ligne n'en a pas). Une règle dont le mot-clé n'est pas évaluable arrête le
/// balayage ([`Recherche::Illisible`]) : on ne sait pas si elle correspondrait, une règle de rang plus
/// bas ne doit pas passer devant.
#[must_use]
pub fn premiere_qui_correspond<'a>(
    regles: &'a [RegleActive],
    tiers: Uuid,
    libelles: &[Option<&str>],
    bornes: &BornesMotif,
) -> Recherche<'a> {
    for r in regles {
        match correspond(r, tiers, libelles, bornes) {
            Ok(true) => return Recherche::Trouvee(r),
            Err(_) => return Recherche::Illisible(r.id),
            Ok(false) => {}
        }
    }
    Recherche::Aucune
}

fn correspond(
    r: &RegleActive,
    tiers: Uuid,
    libelles: &[Option<&str>],
    bornes: &BornesMotif,
) -> Result<bool, MotifEcarte> {
    if r.tiers.is_some_and(|t| t != tiers) {
        return Ok(false);
    }
    let Some(mot) = &r.mot_cle else {
        return Ok(true);
    };
    if libelles.is_empty() {
        return Ok(false);
    }
    match mot {
        MotCle::Contient(valeur) => {
            let aiguille = valeur.to_lowercase();
            Ok(libelles
                .iter()
                .all(|l| l.is_some_and(|t| t.to_lowercase().contains(&aiguille))))
        }
        MotCle::Expression(source) => {
            let motif = Motif::compiler(source, bornes).map_err(|_| MotifEcarte::MotifInvalide)?;
            Ok(libelles
                .iter()
                .all(|l| l.is_some_and(|t| motif.correspond(t))))
        }
    }
}

/// Revérifie l'effet de la règle contre le plan, les journaux du dossier et les rôles de TVA du paquet.
///
/// # Errors
/// [`MotifEcarte`] : la règle ne s'applique pas à cette pièce.
pub fn effet_applicable(
    r: &RegleActive,
    plan: &PlanComptes,
    journaux: &Journaux,
    comptes_tva: &ComptesTva,
) -> Result<Effet, MotifEcarte> {
    let compte = NumeroCompte::parse(&r.compte).map_err(|_| MotifEcarte::CompteInutilisable)?;
    let du_plan = plan
        .compte_de_mouvement_actif(&compte)
        .map_err(|_| MotifEcarte::CompteInutilisable)?;
    if du_plan.est_collectif() || comptes_tva.role(&compte).is_some() {
        return Err(MotifEcarte::CompteInutilisable);
    }
    let journal = r
        .journal
        .as_deref()
        .map(|code| {
            CodeJournal::parse(code)
                .ok()
                .filter(|c| journaux.journal(c).is_some())
                .ok_or(MotifEcarte::JournalInconnu)
        })
        .transpose()?;
    let taxe = match r.tva.as_slice() {
        [] => None,
        [un] => {
            let n = NumeroCompte::parse(un).map_err(|_| MotifEcarte::TvaNonApplicable)?;
            plan.compte_de_mouvement_actif(&n)
                .map_err(|_| MotifEcarte::TvaNonApplicable)?;
            if comptes_tva.role(&n).is_none() {
                return Err(MotifEcarte::TvaNonApplicable);
            }
            Some(n)
        }
        _ => return Err(MotifEcarte::TvaNonApplicable),
    };
    Ok(Effet {
        compte,
        journal,
        compte_tva: taxe,
    })
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)] // Bancs de test : plan, journaux, tva, etc.
mod tests {
    use super::*;
    use crate::imputation::essais::{journaux, plan};

    fn bornes() -> BornesMotif {
        BornesMotif {
            longueur_source: 256,
            taille_programme: 1 << 16,
        }
    }

    fn tva() -> ComptesTva {
        syscohada::Referentiel::officiel()
            .unwrap()
            .comptes_de_tva()
            .unwrap()
    }

    /// Numéros pris dans le plan officiel (aucun écrit en dur) : un compte de mouvement sans rôle
    /// de TVA, un compte de TVA, un compte collectif.
    fn numeros(plan: &PlanComptes) -> (String, String, String) {
        let t = tva();
        let tous: Vec<NumeroCompte> = syscohada::Referentiel::officiel()
            .unwrap()
            .comptes()
            .map(|c| c.numero().clone())
            .collect();
        let mouvement = tous
            .iter()
            .find(|n| {
                t.role(n).is_none()
                    && plan
                        .compte_de_mouvement_actif(n)
                        .is_ok_and(|c| !c.est_collectif())
            })
            .unwrap();
        let taxe = tous
            .iter()
            .find(|n| t.role(n).is_some() && plan.compte_de_mouvement_actif(n).is_ok())
            .unwrap();
        let collectif = tous
            .iter()
            .find(|n| {
                plan.compte_de_mouvement_actif(n)
                    .is_ok_and(compta_core::Compte::est_collectif)
            })
            .unwrap();
        (
            mouvement.as_str().to_owned(),
            taxe.as_str().to_owned(),
            collectif.as_str().to_owned(),
        )
    }

    fn regle(id: u128, tiers: Option<Uuid>, mot: Option<MotCle>, compte: &str) -> RegleActive {
        RegleActive {
            id: Uuid::from_u128(id),
            version: 1,
            tiers,
            mot_cle: mot,
            compte: compte.to_owned(),
            journal: None,
            tva: Vec::new(),
        }
    }

    fn chercher(regles: &[RegleActive], tiers: Uuid, l: &[Option<&str>]) -> Option<Uuid> {
        match premiere_qui_correspond(regles, tiers, l, &bornes()) {
            Recherche::Trouvee(r) => Some(r.id),
            Recherche::Aucune | Recherche::Illisible(_) => None,
        }
    }

    #[test]
    fn la_premiere_regle_dans_l_ordre_donne_l_emporte() {
        let p = plan();
        let (compte, _, _) = numeros(&p);
        let t = Uuid::from_u128(7);
        let regles = [
            regle(1, Some(Uuid::from_u128(8)), None, &compte),
            regle(2, Some(t), None, &compte),
            regle(3, Some(t), None, &compte),
        ];
        assert_eq!(chercher(&regles, t, &[None]), Some(Uuid::from_u128(2)));
        assert_eq!(chercher(&regles, Uuid::from_u128(9), &[None]), None);
    }

    #[test]
    fn le_mot_cle_exige_tous_les_libelles_sans_tenir_compte_de_la_casse() {
        let p = plan();
        let (compte, _, _) = numeros(&p);
        let t = Uuid::from_u128(7);
        let r = [regle(
            1,
            None,
            Some(MotCle::Contient("LOYER".into())),
            &compte,
        )];
        assert!(chercher(&r, t, &[Some("Loyer janvier"), Some("loyer annexe")]).is_some());
        assert!(chercher(&r, t, &[Some("Loyer janvier"), Some("charges")]).is_none());
        assert!(chercher(&r, t, &[Some("Loyer"), None]).is_none());
        assert!(chercher(&r, t, &[]).is_none());
    }

    #[test]
    fn tiers_et_mot_cle_se_cumulent() {
        let p = plan();
        let (compte, _, _) = numeros(&p);
        let t = Uuid::from_u128(7);
        let r = [regle(
            1,
            Some(t),
            Some(MotCle::Contient("loyer".into())),
            &compte,
        )];
        assert!(chercher(&r, t, &[Some("loyer")]).is_some());
        assert!(chercher(&r, Uuid::from_u128(8), &[Some("loyer")]).is_none());
        assert!(chercher(&r, t, &[Some("eau")]).is_none());
    }

    #[test]
    fn une_expression_est_bornee_et_une_expression_illisible_arrete_le_balayage() {
        let p = plan();
        let (compte, _, _) = numeros(&p);
        let t = Uuid::from_u128(7);
        let bonne = regle(
            1,
            None,
            Some(MotCle::Expression("^abonnement [0-9]+$".into())),
            &compte,
        );
        assert!(chercher(std::slice::from_ref(&bonne), t, &[Some("abonnement 12")]).is_some());
        assert!(chercher(&[bonne], t, &[Some("abonnement x")]).is_none());
        // Plus de lecture possible avec les bornes d'instance : la règle n'est jamais supposée
        // correspondante ni sautée ; celle de rang plus bas ne passe pas devant.
        let trop_longue = regle(2, None, Some(MotCle::Expression("a".repeat(300))), &compte);
        let suivante = regle(3, Some(t), None, &compte);
        let regles = [trop_longue, suivante];
        let r = premiere_qui_correspond(&regles, t, &[Some("a")], &bornes());
        assert_eq!(r, Recherche::Illisible(Uuid::from_u128(2)));
    }

    #[test]
    fn l_effet_est_revalide_contre_le_plan_les_journaux_et_le_paquet() {
        let p = plan();
        let j = journaux(&p);
        let (compte, taxe, collectif) = numeros(&p);
        let t = tva();
        let ok = regle(1, None, Some(MotCle::Contient("x".into())), &compte);
        let e = effet_applicable(&ok, &p, &j, &t).unwrap();
        assert_eq!(e.compte.as_str(), compte);
        assert!(e.journal.is_none() && e.compte_tva.is_none());
        let refus = |r: RegleActive| effet_applicable(&r, &p, &j, &t).unwrap_err();
        // Compte de TVA, collectif, hors plan, mal formé.
        assert_eq!(
            refus(regle(1, None, None, &taxe)),
            MotifEcarte::CompteInutilisable
        );
        assert_eq!(
            refus(regle(1, None, None, &collectif)),
            MotifEcarte::CompteInutilisable
        );
        assert_eq!(
            refus(regle(1, None, None, "9999")),
            MotifEcarte::CompteInutilisable
        );
        assert_eq!(
            refus(regle(1, None, None, "zz")),
            MotifEcarte::CompteInutilisable
        );
        // Journal absent du dossier.
        let mut r = ok.clone();
        r.journal = Some("ZZZZ".into());
        assert_eq!(refus(r), MotifEcarte::JournalInconnu);
        // TVA : un compte de TVA du paquet est admis ; un compte ordinaire, ou plusieurs, non.
        let mut r = ok.clone();
        r.tva = vec![taxe.clone()];
        assert_eq!(
            effet_applicable(&r, &p, &j, &t)
                .unwrap()
                .compte_tva
                .unwrap()
                .as_str(),
            taxe
        );
        r.tva = vec![compte.clone()];
        assert_eq!(refus(r.clone()), MotifEcarte::TvaNonApplicable);
        r.tva = vec![taxe.clone(), taxe];
        assert_eq!(refus(r), MotifEcarte::TvaNonApplicable);
    }

    #[test]
    fn les_codes_de_repli_sont_stables() {
        for (m, c) in [
            (MotifEcarte::CompteInutilisable, "compte_inutilisable"),
            (MotifEcarte::JournalInconnu, "journal_inconnu"),
            (MotifEcarte::TvaNonApplicable, "tva_non_applicable"),
            (MotifEcarte::EffetIncompatible, "effet_incompatible"),
            (MotifEcarte::MotifInvalide, "motif_invalide"),
        ] {
            assert_eq!(m.code(), c);
        }
    }
}
