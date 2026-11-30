//! Tests de la forme canonique `etat-rapprochement-v1` : aller-retour, lecture stricte,
//! cohérence des montants, propriétés (aller-retour et déterminisme de l'empreinte).

use proptest::prelude::*;
use time::macros::{date, datetime};

use super::*;

fn u(n: u128) -> Uuid {
    Uuid::from_u128(0x0193_e0c2_7d1a_4c4e_9f00_0000_0000_0000 | n)
}

fn d(t: &str) -> Decimal {
    t.parse().unwrap()
}

/// État d'exemple : ouvertures concordantes (écart nul), un suspens de chaque côté.
fn contenu() -> ContenuEtat {
    ContenuEtat {
        cabinet: u(1),
        dossier: u(2),
        compte_tresorerie: u(3),
        compte: "CPT-1".to_owned(),
        devise: "XTS".to_owned(),
        date: date!(2026 - 11 - 30),
        depart: Some(date!(2026 - 11 - 02)),
        rang_registre: 7,
        rang_imports: 2,
        rang_chaine: 31,
        auteur: u(4),
        calcule_le: datetime!(2026-12-01 08:30:00.000001 UTC),
        ouverture_releve: d("1000"),
        source_ouverture: SourceOuverture::Declare,
        ouverture_comptable: d("1000"),
        solde_releve: d("148500"),
        solde_comptable: d("147500.5"),
        non_pointe_releve: d("-2500"),
        non_pointe_comptable: d("-3499.5"),
        ecart: Decimal::ZERO,
        releves: {
            let mut r = vec![Empreinte::calculer(b"a"), Empreinte::calculer(b"b")];
            r.sort_by_key(|e| *e.octets());
            r
        },
        suspens_releve: vec![SuspensReleveFige {
            ligne: u(5),
            date: date!(2026 - 11 - 28),
            montant: d("-2500"),
            non_pointe: d("-2500"),
        }],
        suspens_comptable: vec![SuspensComptableFige {
            ecriture: u(6),
            position: 2,
            date: date!(2026 - 11 - 29),
            montant: d("-5000"),
            non_pointe: d("-3499.5"),
        }],
        avertissements: vec![],
    }
}

#[test]
fn aller_retour_et_lecture_stricte() {
    let e = EtatFige::new(contenu()).unwrap();
    assert!(e.ecart_nul());
    let texte = e.serialiser();
    assert_eq!(EtatFige::lire(&texte), Ok(e));
    assert!(texte.contains("\nqualite_releve=importe-non-certifie\n"));
    for altere in [
        texte.replace("fin\n", "fin"),
        texte.replace("ecart=0\n", "ecart=0.0\n"),
        texte.replace("ecart=0\n", "ecart=-0\n"),
        texte.replace("solde_releve=148500", "solde_releve=0148500"),
        texte.replace("devise=XTS", "devise=xts"),
        texte.replace("rang_registre=7", "rang_registre=07"),
        texte.replace("rang_registre=7", "rang_registre=+7"),
        texte.replace("rang_chaine=31\n", ""),
        texte.replace("calcule_le=", "instant="),
        texte.replace(
            "solde_releve=148500",
            "solde_releve=12345678901234567890123456789",
        ),
        texte.replace(".000001Z", ".000001+00:00"),
        texte.replace(
            "qualite_releve=importe-non-certifie",
            "qualite_releve=certifie",
        ),
        texte.replace(
            "ouverture_releve_source=declare",
            "ouverture_releve_source=lu ",
        ),
        texte.replace(";2;", ";02;"),
        texte.replace("depart=2026-11-02\n", ""),
        texte.replace("dossier=", "dossier=\n"),
        format!("\u{feff}{texte}"),
        texte.replace('\n', "\r\n"),
        texte.replace("fin\n", "avertissement=zz\nreleve=00\nfin\n"),
        texte.replace("fin\n", "inconnue=1\nfin\n"),
    ] {
        assert!(EtatFige::lire(&altere).is_err(), "{altere}");
    }
    // Sans relevé : `depart=` absent, ouverture inconnue à 0.
    let mut c = contenu();
    c.depart = None;
    c.source_ouverture = SourceOuverture::Inconnu;
    c.ouverture_releve = Decimal::ZERO;
    c.ouverture_comptable = Decimal::ZERO;
    c.releves.clear();
    c.avertissements = vec!["aucun_releve".to_owned()];
    let e = EtatFige::new(c).unwrap();
    assert!(!e.serialiser().contains("depart="));
    assert_eq!(EtatFige::lire(&e.serialiser()), Ok(e));
}

#[test]
fn montants_incoherents_refuses() {
    let essais: [fn(&mut ContenuEtat); 7] = [
        |c| c.ecart = d("1"),
        |c| c.non_pointe_releve = d("-2499"),
        |c| c.ouverture_comptable = d("999"),
        |c| c.suspens_releve[0].non_pointe = d("2500"),
        |c| c.suspens_comptable[0].non_pointe = d("-6000"),
        |c| c.suspens_releve[0].non_pointe = Decimal::ZERO,
        |c| {
            c.source_ouverture = SourceOuverture::Inconnu;
        },
    ];
    for (i, f) in essais.into_iter().enumerate() {
        let mut c = contenu();
        f(&mut c);
        assert_eq!(
            EtatFige::new(c),
            Err(ErreurEtatFige::Incoherent),
            "essai {i}"
        );
    }
}

#[test]
fn listes_et_champs_refuses() {
    let mut c = contenu();
    c.suspens_releve.push(c.suspens_releve[0].clone());
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ListeInvalide));
    let mut c = contenu();
    c.releves.reverse();
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ListeInvalide));
    let mut c = contenu();
    c.suspens_comptable[0].date = date!(2026 - 12 - 01);
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ListeInvalide));
    let mut c = contenu();
    c.avertissements = vec!["b".to_owned(), "a".to_owned()];
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ListeInvalide));
    let mut c = contenu();
    c.compte = "CPT 1".to_owned();
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ChampInvalide));
    let mut c = contenu();
    c.calcule_le = datetime!(2026-12-01 08:30:00.0000001 UTC);
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ChampInvalide));
    // 28 chiffres admis, 29 refusés (le décimal en porterait 29).
    let mut c = contenu();
    c.ouverture_releve = d("1234567890123456789012345678");
    c.ouverture_comptable = c.ouverture_releve;
    c.solde_releve = d("1");
    c.solde_comptable = d("0.5");
    c.non_pointe_releve = d("-2500");
    c.non_pointe_comptable = d("-3499.5");
    c.ecart = c.solde_comptable - c.non_pointe_comptable - (c.solde_releve - c.non_pointe_releve);
    c.ouverture_comptable = c.ouverture_releve + c.ecart;
    assert!(EtatFige::new(c.clone()).is_ok());
    c.suspens_releve[0].montant = d("-12345678901234567890123456789");
    assert_eq!(EtatFige::new(c), Err(ErreurEtatFige::ChampInvalide));
}

/// Décimal quelconque d'au plus 18 chiffres et 6 décimales, signé.
fn montant() -> impl Strategy<Value = Decimal> {
    (-999_999_999_999_i64..=999_999_999_999, 0_u32..=6).prop_map(|(m, e)| Decimal::new(m, e))
}

/// Contenu cohérent engendré : suspens quelconques, totaux et écart calculés.
fn contenu_engendre() -> impl Strategy<Value = ContenuEtat> {
    (
        montant(),
        montant(),
        montant(),
        prop::collection::vec((montant(), 1_u8..=100, any::<u128>()), 0..20),
        prop::collection::vec((montant(), 1_u8..=100, any::<u128>(), 1_u16..=50), 0..20),
        any::<u64>().prop_map(|r| r >> 1),
        prop::collection::btree_set(any::<[u8; 32]>(), 0..5),
        prop::collection::btree_set("[a-z_]{1,20}", 0..4),
    )
        .prop_map(
            |(ouverture_c, ouverture_r, mouvement, sr, sc, rang, rel, av)| {
                let jour = |n: u8| date!(2026 - 01 - 01) + time::Duration::days(i64::from(n));
                let mut suspens_releve: Vec<SuspensReleveFige> = sr
                    .into_iter()
                    .filter(|(m, _, _)| !m.is_zero())
                    .map(|(m, n, id)| SuspensReleveFige {
                        ligne: Uuid::from_u128(id),
                        date: jour(n),
                        montant: m,
                        non_pointe: m,
                    })
                    .collect();
                suspens_releve.sort_by_key(|s| (s.date, s.ligne));
                suspens_releve.dedup_by_key(|s| (s.date, s.ligne));
                let mut suspens_comptable: Vec<SuspensComptableFige> = sc
                    .into_iter()
                    .filter(|(m, _, _, _)| !m.is_zero())
                    .map(|(m, n, id, p)| SuspensComptableFige {
                        ecriture: Uuid::from_u128(id),
                        position: p,
                        date: jour(n),
                        montant: m * Decimal::TWO,
                        non_pointe: m,
                    })
                    .collect();
                suspens_comptable.sort_by_key(|s| (s.date, s.ecriture, s.position));
                suspens_comptable.dedup_by_key(|s| (s.date, s.ecriture, s.position));
                let total_r: Decimal = suspens_releve.iter().map(|s| s.non_pointe).sum();
                let total_c: Decimal = suspens_comptable.iter().map(|s| s.non_pointe).sum();
                // Pointé de part et d'autre : `mouvement` ; soldes = ouverture + pointé + suspens.
                ContenuEtat {
                    ouverture_releve: ouverture_r,
                    ouverture_comptable: ouverture_c,
                    solde_releve: ouverture_r + mouvement + total_r,
                    solde_comptable: ouverture_c + mouvement + total_c,
                    non_pointe_releve: total_r,
                    non_pointe_comptable: total_c,
                    ecart: ouverture_c - ouverture_r,
                    rang_registre: rang,
                    releves: rel.into_iter().map(Empreinte::depuis_octets).collect(),
                    suspens_releve,
                    suspens_comptable,
                    avertissements: av.into_iter().collect(),
                    date: date!(2026 - 12 - 31),
                    ..contenu()
                }
            },
        )
}

proptest! {
    /// Aller-retour exact et empreinte déterministe : relire puis resérialiser rend le même
    /// texte, donc la même SHA-256.
    #[test]
    fn aller_retour_et_empreinte_deterministe(c in contenu_engendre()) {
        let e = EtatFige::new(c.clone()).unwrap();
        let texte = e.serialiser();
        let relu = EtatFige::lire(&texte).unwrap();
        prop_assert_eq!(&relu, &e);
        prop_assert_eq!(relu.serialiser(), texte.clone());
        prop_assert_eq!(
            Empreinte::calculer(texte.as_bytes()),
            Empreinte::calculer(EtatFige::new(c).unwrap().serialiser().as_bytes())
        );
    }

    /// Un octet changé (hors marqueur de fin) ne décrit jamais le même état.
    #[test]
    fn un_octet_change_est_refuse_ou_change_l_etat(c in contenu_engendre(), i in any::<usize>(), o in any::<u8>()) {
        let e = EtatFige::new(c).unwrap();
        let mut octets = e.serialiser().into_bytes();
        let i = i % octets.len();
        prop_assume!(octets[i] != o);
        octets[i] = o;
        if let Ok(t) = String::from_utf8(octets)
            && let Ok(autre) = EtatFige::lire(&t)
        {
            prop_assert_ne!(autre, e);
        }
    }
}
