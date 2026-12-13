//! Vecteurs figés du format **audit v2** (`tests/vecteurs/audit-v2/`, `docs/integrite/audit-v2.md`).
//! Un échec ici signale un changement de format : il faut créer une version 3, jamais modifier
//! ces vecteurs (`crates/integrite/CLAUDE.md`).
//!
//! Les vecteurs et les empreintes ci-dessous ont été produits **indépendamment** du code Rust
//! (Python, `hashlib` : `tests/vecteurs/audit-v2/generer-audit-v2.py`), à partir de
//! `docs/integrite/audit-v2.md` :
//! - `entree-ia.txt` : entrée d'un acteur IA (rang 3 de la chaîne d'un dossier) ;
//! - `export-dossier-mixte.txt` : export de cinq entrées, v1 (utilisateur, système), v2 (IA, deux
//!   fois), v1 (utilisateur), chaînées comme en version 1, avec l'en-tête `export-audit v2` et
//!   l'annexe de deux acteurs.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use integrite::audit::{
    Acteur, AnomalieAudit, AttentesAudit, ChaineAudit, ENTETE_EXPORT_AUDIT, EcrivainExportAudit,
    EntreeAudit, ErreurAudit, Portee, Texte, Uuid, VersionAudit, verifier_export_audit,
};
use integrite::{Empreinte, ErreurExport, ErreurLecture};

const ENTREE_IA: &str = include_str!("vecteurs/audit-v2/entree-ia.txt");
const EXPORT_MIXTE: &str = include_str!("vecteurs/audit-v2/export-dossier-mixte.txt");
const EXPORT_V1: &str = include_str!("vecteurs/audit-v1/export-dossier.txt");

const CABINET: &str = "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f";
const DOSSIER: &str = "0193e0c3-1111-4a2b-8c3d-000000000001";
const ADMIN: &str = "0193e0c4-aaaa-4bbb-8ccc-000000000001";
const IA: &str = "0193e0c7-1111-4111-8111-0000000000a1";
const TACHE: &str = "0193e0c8-2222-4222-8222-0000000000b2";
const EMPREINTE_2: &str = "a7aa817468a6e9e3ee44c17f635cd47183a5bf7af0869dd4dbaad8cd4b1e8aad";
const EMPREINTE_IA: &str = "98df7dd066b6bcdcc0be305c0ff0338f0abebbb267b24a2a4acb277eb1740998";
const TETE: &str = "88bf01f139c9811ea8f7e34217527f854af4fe54a9a0780420df7a9ee6aa0dff";

fn portee() -> Portee {
    Portee::Dossier {
        cabinet: Uuid::parse(CABINET).unwrap(),
        dossier: Uuid::parse(DOSSIER).unwrap(),
    }
}

fn attentes() -> AttentesAudit {
    AttentesAudit {
        tete: Some(Empreinte::parse(TETE).unwrap()),
        cabinet: Some(Uuid::parse(CABINET).unwrap()),
        dossier: Some(Uuid::parse(DOSSIER).unwrap()),
    }
}

#[test]
fn l_entree_de_l_ia_est_relue_et_chainee_a_l_identique() {
    let entree = EntreeAudit::lire(ENTREE_IA).unwrap();
    assert_eq!(entree.version(), VersionAudit::V2);
    assert_eq!(entree.serialiser(), ENTREE_IA);
    let Acteur::Ia {
        id,
        tache,
        decision,
    } = entree.evenement().acteur()
    else {
        panic!("acteur IA attendu");
    };
    assert_eq!(id.to_string(), IA);
    assert_eq!(tache.to_string(), TACHE);
    assert_eq!(decision.politiques().len(), 1);
    // Chaînée à l'empreinte de la précédente (une entrée v1) : le chaînage ne change pas.
    let mut chaine = ChaineAudit::reprendre(portee(), Empreinte::parse(EMPREINTE_2).unwrap(), 2);
    let (contenu, empreinte) = chaine.ajouter(&entree).unwrap();
    assert_eq!(contenu, ENTREE_IA);
    assert_eq!(empreinte.to_string(), EMPREINTE_IA);
}

#[test]
fn l_export_mixte_est_verifie_et_regenere_a_l_identique() {
    let rapport = verifier_export_audit(EXPORT_MIXTE.as_bytes(), &attentes()).unwrap();
    assert!(rapport.est_integre(), "{rapport}");
    assert_eq!(rapport.chaine.nombre, 5);
    assert_eq!(rapport.chaine.tete.to_string(), TETE);
    // L'annexe cite aussi l'utilisateur technique de l'IA, avec son libellé constant.
    let annexe: Vec<(String, Option<String>)> = rapport
        .annexe
        .iter()
        .map(|(a, n)| (a.to_string(), n.as_ref().map(ToString::to_string)))
        .collect();
    assert_eq!(
        annexe,
        [
            (ADMIN.to_owned(), Some("Awa Ndiaye".to_owned())),
            (IA.to_owned(), Some("Assistant IA".to_owned())),
        ]
    );

    // Le code Rust recalcule les mêmes empreintes et réécrit le même export, octet pour octet :
    // l'en-tête v2 est choisi seul, parce qu'une entrée est au format v2.
    let mut ecrivain = EcrivainExportAudit::nouveau(portee(), Vec::new()).unwrap();
    let mut chaine = ChaineAudit::ouvrir(portee());
    let mut noms = BTreeMap::new();
    noms.insert(
        Uuid::parse(ADMIN).unwrap(),
        Texte::parse("Awa Ndiaye").unwrap(),
    );
    noms.insert(
        Uuid::parse(IA).unwrap(),
        Texte::parse("Assistant IA").unwrap(),
    );
    let mut lu = EXPORT_MIXTE;
    while let Some(debut) = lu.find("\naudit v").map(|i| i + 1) {
        let fin = lu[debut..].find("\nfin\n").unwrap() + debut + 5;
        let contenu = &lu[debut..fin];
        let empreinte = lu[fin..]
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("empreinte="))
            .unwrap();
        let entree = EntreeAudit::lire(contenu).unwrap();
        let (ecrit, calcule) = chaine.ajouter(&entree).unwrap();
        assert_eq!(
            (ecrit.as_str(), calcule.to_string()),
            (contenu, empreinte.to_owned())
        );
        ecrivain
            .entree(contenu, &Empreinte::parse(empreinte).unwrap())
            .unwrap();
        lu = &lu[fin - 1..];
    }
    assert_eq!(ecrivain.version(), VersionAudit::V2);
    let (sortie, nombre) = ecrivain.terminer(chaine.tete(), &noms).unwrap();
    assert_eq!(nombre, 5);
    assert_eq!(String::from_utf8(sortie).unwrap(), EXPORT_MIXTE);
}

#[test]
fn un_export_sans_entree_v2_garde_l_en_tete_v1() {
    let rapport = verifier_export_audit(EXPORT_V1.as_bytes(), &AttentesAudit::default()).unwrap();
    assert!(rapport.est_integre(), "{rapport}");
    assert!(EXPORT_V1.starts_with(&format!("{ENTETE_EXPORT_AUDIT}\n")));
}

#[test]
fn un_octet_modifie_dans_une_entree_v2_est_detecte() {
    for (avant, apres) in [
        ("valeur=moyen", "valeur=eleve"),
        (
            &format!("tache={TACHE}"),
            "tache=0193e0c8-2222-4222-8222-0000000000b3",
        ),
        ("rang=3\n", "rang=4\n"),
        (
            "action=LireContexteImputation",
            "action=ProposerAuBrouillard",
        ),
    ] {
        let modifie = EXPORT_MIXTE.replacen(avant, apres, 1);
        let r = verifier_export_audit(modifie.as_bytes(), &AttentesAudit::default()).unwrap();
        assert!(!r.est_integre(), "{avant}");
        assert!(
            r.chaine
                .anomalies
                .iter()
                .any(|a| matches!(a, AnomalieAudit::EmpreinteAlteree { .. })),
            "{avant} : {r}"
        );
    }
}

/// Entrées refusées, chacune dérivée du vecteur : le message est celui de la ligne fautive.
#[test]
#[allow(clippy::too_many_lines)] // une liste de cas, sans logique
fn les_entrees_v2_mal_formees_sont_refusees() {
    let utilisateur = "role=administrateur\nsession=0193e0c5-0000-4000-8000-0000000000a1\n";
    let cas: Vec<(&str, String)> = vec![
        ("marqueur v3", ENTREE_IA.replacen("audit v2", "audit v3", 1)),
        (
            "acteur IA sous le marqueur v1",
            ENTREE_IA.replacen("audit v2", "audit v1", 1),
        ),
        (
            "acteur système sous le marqueur v2",
            ENTREE_IA
                .replacen(
                    &format!("acteur={IA}\ntache={TACHE}\n"),
                    "acteur=systeme\n",
                    1,
                )
                .replacen("politique=adr0037-agent-ia-deux-actions\n", "", 1)
                .replacen(
                    "politiques=526f827b79753f86d781ffa8dffaf6c9dd5f9c3374f69aa2115ca16c20885e90\n",
                    "",
                    1,
                ),
        ),
        (
            "acteur utilisateur sous le marqueur v2",
            ENTREE_IA
                .replacen(&format!("tache={TACHE}\n"), utilisateur, 1)
                .replacen("politiques=", "reauthentification=non\npolitiques=", 1),
        ),
        (
            "reauthentification dans une entrée IA",
            ENTREE_IA.replacen(
                "donnee=confiance",
                "reauthentification=non\ndonnee=confiance",
                1,
            ),
        ),
        (
            "rôle dans une entrée IA",
            ENTREE_IA.replacen(
                &format!("tache={TACHE}\n"),
                &format!("tache={TACHE}\nrole=valideur\n"),
                1,
            ),
        ),
        (
            "session dans une entrée IA",
            ENTREE_IA.replacen(
                &format!("tache={TACHE}\n"),
                &format!("tache={TACHE}\nsession={TACHE}\n"),
                1,
            ),
        ),
        (
            "tâche absente",
            ENTREE_IA.replacen(&format!("tache={TACHE}\n"), "", 1),
        ),
        (
            "tâche qui n'est pas un UUID",
            ENTREE_IA.replacen(TACHE, "pas-un-uuid", 1),
        ),
        (
            "tâche avant l'acteur",
            ENTREE_IA.replacen(
                &format!("acteur={IA}\ntache={TACHE}\n"),
                &format!("tache={TACHE}\nacteur={IA}\n"),
                1,
            ),
        ),
        (
            "aucune politique déterminante",
            ENTREE_IA.replacen("politique=adr0037-agent-ia-deux-actions\n", "", 1),
        ),
        (
            "version du jeu de politiques absente",
            ENTREE_IA.replacen(
                "politiques=526f827b79753f86d781ffa8dffaf6c9dd5f9c3374f69aa2115ca16c20885e90\n",
                "",
                1,
            ),
        ),
        (
            "politiques dans le désordre",
            ENTREE_IA.replacen(
                "politique=adr0037-agent-ia-deux-actions\n",
                "politique=b\npolitique=a\n",
                1,
            ),
        ),
        ("texte après fin", format!("{ENTREE_IA}x\n")),
        ("fin de ligne manquante", ENTREE_IA.trim_end().to_owned()),
    ];
    for (nom, texte) in cas {
        assert!(EntreeAudit::lire(&texte).is_err(), "{nom} accepté");
    }
    // Les messages disent la ligne fautive.
    assert!(matches!(
        EntreeAudit::lire(&ENTREE_IA.replacen("audit v2", "audit v1", 1)),
        Err(ErreurAudit::Attendu {
            attendu: "role",
            ..
        })
    ));
}

#[test]
fn les_exports_dont_l_en_tete_ne_correspond_pas_aux_entrees_sont_refuses() {
    let cas = [
        (
            "en-tête v1 avec des entrées v2",
            EXPORT_MIXTE.replacen("export-audit v2", "export-audit v1", 1),
        ),
        (
            "en-tête v2 sans entrée v2",
            EXPORT_V1.replacen("export-audit v1", "export-audit v2", 1),
        ),
    ];
    for (nom, texte) in cas {
        assert!(
            matches!(
                verifier_export_audit(texte.as_bytes(), &AttentesAudit::default()),
                Err(ErreurLecture::Forme {
                    erreur: ErreurExport::EnteteAuditIncoherent,
                    ..
                })
            ),
            "{nom}"
        );
    }
    // Version d'export inconnue : refusée avec un message qui demande de mettre à jour l'outil.
    let futur = EXPORT_MIXTE.replacen("export-audit v2", "export-audit v3", 1);
    let erreur = verifier_export_audit(futur.as_bytes(), &AttentesAudit::default()).unwrap_err();
    assert!(
        matches!(
            erreur,
            ErreurLecture::Forme {
                erreur: ErreurExport::VersionExportAuditInconnue,
                ligne: 1
            }
        ),
        "{erreur}"
    );
    assert!(erreur.to_string().contains("mettez à jour"), "{erreur}");
    // Un acteur IA absent de l'annexe est une incohérence de l'annexe, comme un acteur humain.
    let sans_ia = EXPORT_MIXTE.replacen(&format!("acteur={IA}\nnom=Assistant IA\n"), "", 1);
    let r = verifier_export_audit(sans_ia.as_bytes(), &AttentesAudit::default()).unwrap();
    assert!(!r.annexe_coherente && !r.est_integre());
}

#[test]
fn l_ecrivain_refuse_une_entree_v2_d_une_autre_portee_et_garde_v1_sans_ia() {
    let mut e = EcrivainExportAudit::nouveau(portee(), Vec::new()).unwrap();
    let autre = Portee::Cabinet {
        cabinet: Uuid::parse(CABINET).unwrap(),
    };
    let entree = ENTREE_IA
        .replacen("portee=dossier", "portee=cabinet", 1)
        .replace(&format!("dossier={DOSSIER}\n"), "");
    let lue = EntreeAudit::lire(&entree).unwrap();
    assert_eq!(*lue.portee(), autre);
    assert!(e.entree(&entree, &Empreinte::calculer(b"")).is_err());
    assert_eq!(e.version(), VersionAudit::V1);
}

/// Les cinq entrées de l'export mixte, chacune avec sa ligne `empreinte=` (blocs de texte).
fn blocs() -> (String, Vec<String>, String) {
    let debut = EXPORT_MIXTE.find("\naudit v").unwrap() + 1;
    let fin = EXPORT_MIXTE.find("\ntete=").unwrap() + 1;
    let mut blocs = Vec::new();
    let mut reste = &EXPORT_MIXTE[debut..fin];
    while !reste.is_empty() {
        let f = reste.find("\nempreinte=").unwrap() + 1;
        let f = f + reste[f..].find('\n').unwrap() + 1;
        blocs.push(reste[..f].to_owned());
        reste = &reste[f..];
    }
    (
        EXPORT_MIXTE[..debut].to_owned(),
        blocs,
        EXPORT_MIXTE[fin..].to_owned(),
    )
}

fn anomalies(export: &str) -> Vec<AnomalieAudit> {
    verifier_export_audit(export.as_bytes(), &AttentesAudit::default())
        .unwrap()
        .chaine
        .anomalies
}

/// Troncature, suppression, réordonnancement et tête sur la chaîne mixte, autour des entrées v2
/// (positions 3 et 4) : chaque manipulation est détectée.
#[test]
fn troncature_suppression_reordonnancement_et_tete_sont_detectes() {
    let (entete, blocs, queue) = blocs();
    assert_eq!(blocs.len(), 5);
    let recomposer = |ordre: &[usize]| {
        let corps: String = ordre.iter().map(|i| blocs[*i].as_str()).collect();
        format!("{entete}{corps}{queue}")
    };
    // L'ordre d'origine est intègre.
    assert_eq!(anomalies(&recomposer(&[0, 1, 2, 3, 4])), []);

    // Troncature : les dernières entrées manquent, tête et nombre déclarés restent ceux de cinq.
    let a = anomalies(&recomposer(&[0, 1, 2]));
    assert!(a.contains(&AnomalieAudit::TeteDifferente), "{a:?}");
    assert!(
        a.contains(&AnomalieAudit::NombreDifferent { declare: 5, lu: 3 }),
        "{a:?}"
    );
    // Troncature d'une entrée v2 en queue, avec nombre ajusté : la tête dit encore la vérité.
    let a = anomalies(&recomposer(&[0, 1, 2, 3]).replacen("nombre=5", "nombre=4", 1));
    assert!(a.contains(&AnomalieAudit::TeteDifferente), "{a:?}");

    // Suppression d'une entrée v2 au milieu : rang décalé et empreinte rompue.
    let a = anomalies(&recomposer(&[0, 1, 3, 4]));
    assert!(
        a.iter().any(|x| matches!(
            x,
            AnomalieAudit::RangDifferent {
                position: 3,
                trouve: 4
            }
        )),
        "{a:?}"
    );
    assert!(
        a.iter()
            .any(|x| matches!(x, AnomalieAudit::EmpreinteAlteree { position: 3 })),
        "{a:?}"
    );

    // Réordonnancement de deux entrées v2 (avec leurs empreintes) : rangs et empreintes rompus.
    let a = anomalies(&recomposer(&[0, 1, 3, 2, 4]));
    assert!(
        a.iter()
            .any(|x| matches!(x, AnomalieAudit::RangDifferent { position: 3, .. })),
        "{a:?}"
    );
    assert!(
        a.iter()
            .any(|x| matches!(x, AnomalieAudit::EmpreinteAlteree { .. })),
        "{a:?}"
    );

    // Tête modifiée dans l'export, ou ancrage externe différent.
    let tete_modifiee =
        EXPORT_MIXTE.replacen(&format!("tete={TETE}"), &format!("tete={EMPREINTE_2}"), 1);
    assert!(anomalies(&tete_modifiee).contains(&AnomalieAudit::TeteDifferente));
    let r = verifier_export_audit(
        EXPORT_MIXTE.as_bytes(),
        &AttentesAudit {
            tete: Some(Empreinte::parse(EMPREINTE_2).unwrap()),
            ..AttentesAudit::default()
        },
    )
    .unwrap();
    assert!(r.ancrage_different && !r.est_integre());
}

/// Un vérificateur **déjà publié** (antérieur à l'audit v2) ne reconnaît pas l'en-tête
/// `export-audit v2` : il passe le fichier à l'analyseur d'export d'intégrité, qui le déclare
/// illisible dès la ligne 1 ; son code de retour est 1 (anomalie), jamais un « intègre ». Ce test
/// reproduit sa détection (préfixe exact de l'ancien en-tête, puis `verifier`) et fige le
/// message ; le binaire publié ne se corrige pas (`docs/integrite/audit-v2.md` §6).
#[test]
fn un_ancien_verificateur_echoue_explicitement_sur_un_export_v2() {
    const ANCIEN_ENTETE: &str = "sigma-books export-audit v1\n";
    assert!(
        !EXPORT_MIXTE.starts_with(ANCIEN_ENTETE),
        "l'ancien outil ne le reconnaît pas"
    );
    let rapport = integrite::verifier(
        std::io::BufReader::new(EXPORT_MIXTE.as_bytes()),
        &integrite::Options::default(),
    )
    .unwrap();
    assert!(!rapport.est_integre());
    let texte = rapport.to_string();
    assert!(
        texte.contains("RÉSULTAT : ANOMALIES (1)")
            && texte.contains("export illisible, ligne 1 : « sigma-books export v5 » attendu"),
        "message de l'ancien outil : {texte}"
    );
}
