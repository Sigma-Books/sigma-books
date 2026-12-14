//! Validation de la sortie du modèle : **non fiable** (menace F5.2).
//!
//! Ordre, immuable : (1) limites reçues ; (2) taille puis profondeur, **avant** toute analyse ;
//! (3) lecture stricte d'un seul objet (`deny_unknown_fields`, doublons refusés, types stricts) ;
//! (4) version et type de document ; (5) bornes, textes, candidats ; (6) champs isolés
//! illisibles : vidés avec alerte. Une erreur de (1) à (5) refuse **toute** la sortie
//! ([`ErreurSortie`]) ; aucune réparation, aucune nouvelle tentative qui réinjecte la sortie
//! (ADR 0038 point 2).
//!
//! Aucune sortie validée n'est une écriture : elle ne devient une proposition qu'après
//! recalcul des montants par `compta-core` et décision de l'humain (règles absolues 4 à 6).

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::error::Category;

use crate::contexte::{CandidatsImputation, ContexteSortie};
use crate::erreur::{Borne, ErreurSortie, MotifTexte};
use crate::limites::LimitesSortie;
use crate::schema::{
    AlerteCode, AvisVirement, Classification, Extraction, Facture, Imputation, Recu, Releve,
    TypeDocument, VERSION_SCHEMA,
};
use crate::valeurs::{
    AvecDecimal, Champ, CodeDevise, DepuisTexte, Montant, MontantSigne, TexteCourt,
};

/// Sortie validée et ses alertes calculées par le code. Seul ce module la construit : une
/// valeur de ce type **est** la preuve que la sortie a passé la validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortieValidee<T> {
    valeur: T,
    alertes: Vec<AlerteCode>,
}

impl<T> SortieValidee<T> {
    /// La sortie validée.
    #[must_use]
    pub const fn valeur(&self) -> &T {
        &self.valeur
    }

    /// Les alertes calculées par le code.
    #[must_use]
    pub fn alertes(&self) -> &[AlerteCode] {
        &self.alertes
    }

    /// Sépare la valeur et les alertes.
    #[must_use]
    pub fn into_parts(self) -> (T, Vec<AlerteCode>) {
        (self.valeur, self.alertes)
    }
}

/// Profondeur d'imbrication maximale d'un texte JSON, sans l'analyser : parcours des octets
/// en suivant les chaînes (un crochet dans une chaîne ne compte pas). Linéaire, sans allocation.
fn profondeur(octets: &[u8]) -> usize {
    let (mut courante, mut maximale) = (0_usize, 0_usize);
    let (mut dans_chaine, mut echappe) = (false, false);
    for &o in octets {
        if dans_chaine {
            match (echappe, o) {
                (true, _) => echappe = false,
                (false, b'\\') => echappe = true,
                (false, b'"') => dans_chaine = false,
                _ => {}
            }
            continue;
        }
        match o {
            b'"' => dans_chaine = true,
            b'{' | b'[' => {
                courante += 1;
                maximale = maximale.max(courante);
            }
            b'}' | b']' => courante = courante.saturating_sub(1),
            _ => {}
        }
    }
    maximale
}

fn controler_octets(octets: &[u8], limites: &LimitesSortie) -> Result<(), ErreurSortie> {
    limites.controler()?;
    if octets.is_empty() {
        return Err(ErreurSortie::Vide);
    }
    if octets.len() > limites.taille_max_octets {
        return Err(ErreurSortie::TropGrande);
    }
    if profondeur(octets) > limites.profondeur_max {
        return Err(ErreurSortie::TropProfonde);
    }
    Ok(())
}

/// Vrai si une clé de la sortie évoque une confiance, une certitude ou un score déclarés.
fn contient_champ_confiance(valeur: &Value) -> bool {
    match valeur {
        Value::Object(objet) => objet.iter().any(|(cle, v)| {
            let cle = cle.to_lowercase();
            cle.contains("confiance")
                || cle.contains("confidence")
                || cle.contains("certitude")
                || contient_champ_confiance(v)
        }),
        Value::Array(liste) => liste.iter().any(contient_champ_confiance),
        _ => false,
    }
}

/// Clés dont la valeur est une **liste d'objets** dans les schémas de sortie.
pub const CLES_LISTES_OBJETS: &[&str] = &["lignes", "tva", "retenues", "mouvements"];
/// Clés dont la valeur est une **liste de textes** (ou de valeurs d'un vocabulaire fermé).
pub const CLES_LISTES_SCALAIRES: &[&str] = &["coordonnees_bancaires", "alertes"];
/// Clés dont la valeur est **un objet** (une partie). Aucune autre clé n'en reçoit.
pub const CLES_OBJETS: &[&str] = &[
    "emetteur",
    "destinataire",
    "commercant",
    "donneur_ordre",
    "beneficiaire",
];

/// Forme admise, **liste blanche** par nom de clé (`tests/validation.rs` vérifie qu'elle suit
/// `schema.rs`) : la racine et les valeurs des [`CLES_OBJETS`] sont des objets ; un tableau
/// n'apparaît que sous une clé de liste, avec des objets ([`CLES_LISTES_OBJETS`]) ou des valeurs
/// simples ([`CLES_LISTES_SCALAIRES`]) ; tout le reste est une valeur simple ou `null`.
///
/// Sans ce contrôle, `serde` accepte (a) un **tableau** à la place d'une structure (`[1]` lu
/// comme `{"version": 1}`, champs suivants par défaut : défaut trouvé par le test de propriétés
/// `imbrication_arbitraire`, CI de la PR 6a) et (b) un **objet** à la place d'une valeur d'un
/// vocabulaire fermé (`{"recu": null}` lu comme `"recu"`) : la sortie ne doit avoir que la forme
/// canonique.
fn forme_admise(valeur: &Value) -> bool {
    let Value::Object(objet) = valeur else {
        return false;
    };
    objet.iter().all(|(cle, v)| match v {
        Value::Array(elements) if CLES_LISTES_OBJETS.contains(&cle.as_str()) => {
            elements.iter().all(forme_admise)
        }
        Value::Array(elements) if CLES_LISTES_SCALAIRES.contains(&cle.as_str()) => {
            elements.iter().all(|e| !e.is_array() && !e.is_object())
        }
        Value::Array(_) => false,
        Value::Object(_) => CLES_OBJETS.contains(&cle.as_str()) && forme_admise(v),
        _ => true,
    })
}

/// Lecture stricte d'**un seul objet**. L'erreur de `serde_json` peut citer la valeur fautive :
/// elle est **réduite à une catégorie** ici et jamais conservée.
fn lire<T: DeserializeOwned>(octets: &[u8]) -> Result<T, ErreurSortie> {
    // Première lecture en `Value` (profondeur déjà bornée) : syntaxe, confiance déclarée (IA5,
    // distinguée pour les métriques), puis forme. La seconde lecture, typée, détecte les clés en
    // double (`Value` garderait la dernière) et applique le schéma.
    let valeur = serde_json::from_slice::<Value>(octets).map_err(|_| ErreurSortie::JsonInvalide)?;
    if contient_champ_confiance(&valeur) {
        return Err(ErreurSortie::ChampConfiance);
    }
    if !forme_admise(&valeur) {
        return Err(ErreurSortie::HorsSchema);
    }
    serde_json::from_slice::<T>(octets).map_err(|e| match e.classify() {
        Category::Data => ErreurSortie::HorsSchema,
        Category::Syntax | Category::Eof | Category::Io => ErreurSortie::JsonInvalide,
    })
}

fn est_bidirectionnel(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Texte court conforme : longueur, aucun caractère de contrôle, aucun caractère
/// bidirectionnel (ADR 0038 point 2).
fn controler_texte(texte: &str, max: usize) -> Result<(), ErreurSortie> {
    if texte.chars().take(max.saturating_add(1)).count() > max {
        return Err(ErreurSortie::TexteNonConforme(MotifTexte::Longueur));
    }
    for c in texte.chars() {
        if c.is_control() {
            return Err(ErreurSortie::TexteNonConforme(MotifTexte::Controle));
        }
        if est_bidirectionnel(c) {
            return Err(ErreurSortie::TexteNonConforme(MotifTexte::Bidirectionnel));
        }
    }
    Ok(())
}

/// Premier caractère qui ferait interpréter la cellule comme une formule dans un tableur.
fn commence_comme_une_formule(texte: &str) -> bool {
    matches!(
        texte.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    )
}

/// État d'une vérification : limites, contexte, devise effective et alertes.
struct Verificateur<'a> {
    limites: &'a LimitesSortie,
    contexte: &'a ContexteSortie,
    /// Décimales de la devise effective du document.
    decimales: u8,
    alertes: Vec<AlerteCode>,
}

impl<'a> Verificateur<'a> {
    fn pour_extraction(limites: &'a LimitesSortie, contexte: &'a ContexteSortie) -> Self {
        let decimales = contexte
            .decimales(contexte.devise_dossier())
            .unwrap_or_default();
        Self {
            limites,
            contexte,
            decimales,
            alertes: Vec::new(),
        }
    }

    fn ajouter(&mut self, alerte: AlerteCode) {
        if !self.alertes.contains(&alerte) {
            self.alertes.push(alerte);
        }
    }

    /// Un champ déjà illisible à la lecture : alerte.
    fn champ<T>(&mut self, chemin: &'static str, champ: &Champ<T>) {
        if champ.est_illisible() {
            self.ajouter(AlerteCode::ChampIllisible(chemin));
        }
    }

    /// Montant : illisible à la lecture, ou à une échelle que la devise n'a pas (« à l'échelle
    /// de la devise », ADR 0038 point 2). Les zéros de fin ne comptent pas : `1500.00` est
    /// `1500`.
    fn montant<M: AvecDecimal>(&mut self, chemin: &'static str, champ: &mut Champ<M>) {
        let hors_echelle = champ
            .valeur()
            .is_some_and(|m| m.decimal().normalize().scale() > u32::from(self.decimales));
        if hors_echelle {
            *champ = Champ::Illisible;
        }
        self.champ(chemin, champ);
    }

    /// Devise : inconnue du dossier = illisible ; sinon fixe l'échelle des montants.
    fn devise(&mut self, champ: &mut Champ<CodeDevise>) {
        let connue = champ.valeur().map(|code| self.contexte.decimales(code));
        match connue {
            Some(Some(decimales)) => self.decimales = decimales,
            Some(None) => *champ = Champ::Illisible,
            None => {}
        }
        self.champ("devise", champ);
    }

    fn texte(
        &mut self,
        chemin: &'static str,
        texte: Option<&TexteCourt>,
    ) -> Result<(), ErreurSortie> {
        if let Some(t) = texte {
            controler_texte(t.as_str(), self.limites.texte_max)?;
            if commence_comme_une_formule(t.as_str()) {
                self.ajouter(AlerteCode::LibelleFormule(chemin));
            }
        }
        Ok(())
    }

    fn borne(n: usize, max: usize, borne: Borne) -> Result<(), ErreurSortie> {
        if n > max {
            Err(ErreurSortie::BorneDepassee(borne))
        } else {
            Ok(())
        }
    }

    fn partie(
        &mut self,
        chemin_nom: &'static str,
        chemin_id: &'static str,
        partie: Option<&crate::schema::Partie>,
    ) -> Result<(), ErreurSortie> {
        if let Some(p) = partie {
            self.texte(chemin_nom, p.nom.as_ref())?;
            self.texte(chemin_id, p.identifiant_fiscal.as_ref())?;
        }
        Ok(())
    }
}

/// Texte d'un montant du JSON brut s'il est un **décimal négatif** (`-120.00`), sans son signe.
fn montant_negatif(brut: Option<&Value>) -> Option<Montant> {
    let texte = brut?.as_str()?;
    if MontantSigne::depuis_texte(texte)?.decimal() < rust_decimal::Decimal::ZERO {
        Montant::depuis_texte(texte.strip_prefix('-')?)
    } else {
        None
    }
}

/// Un **total négatif sur une « facture »** est un avoir (L4-40, plan L4 PR 8) : jamais converti
/// sans trace.
///
/// Si le type attendu est une facture et que `total_ttc` ou `total_ht` est un décimal négatif, la
/// pièce devient l'avoir de même opération : ses montants **négatifs** (totaux, lignes, TVA,
/// retenues) sont pris en valeur absolue, les autres champs sont inchangés, et le chemin du total
/// qui a décidé est rendu pour l'alerte. Un avoir **déclaré** (type attendu `avoir_*`) ne subit
/// aucune conversion : un montant négatif y reste illisible, comme partout ailleurs. Le JSON brut
/// a déjà passé la lecture stricte (`lire`) : il n'est relu que pour voir le signe que `Montant`
/// refuse.
fn total_negatif_d_une_facture(f: &mut Facture, octets: &[u8]) -> Option<&'static str> {
    let avoir = f.type_document.avoir_correspondant()?;
    let brut: Value = serde_json::from_slice(octets).ok()?;
    let chemin = if montant_negatif(brut.get("total_ttc")).is_some() {
        "total_ttc"
    } else if montant_negatif(brut.get("total_ht")).is_some() {
        "total_ht"
    } else {
        return None;
    };
    let reprendre = |champ: &mut Champ<Montant>, valeur: Option<&Value>| {
        if champ.est_illisible()
            && let Some(m) = montant_negatif(valeur)
        {
            *champ = Champ::Valeur(m);
        }
    };
    reprendre(&mut f.total_ht, brut.get("total_ht"));
    reprendre(&mut f.total_ttc, brut.get("total_ttc"));
    let element = |cle: &str, i: usize, champ: &'static str| {
        brut.get(cle)
            .and_then(Value::as_array)
            .and_then(|l| l.get(i))
            .and_then(|o| o.get(champ))
    };
    for (i, l) in f.lignes.iter_mut().enumerate() {
        reprendre(&mut l.montant_ht, element("lignes", i, "montant_ht"));
    }
    for (i, t) in f.tva.iter_mut().enumerate() {
        reprendre(&mut t.montant, element("tva", i, "montant"));
    }
    for (i, r) in f.retenues.iter_mut().enumerate() {
        reprendre(&mut r.montant, element("retenues", i, "montant"));
    }
    f.type_document = avoir;
    Some(chemin)
}

fn verifier_facture(f: &mut Facture, v: &mut Verificateur<'_>) -> Result<(), ErreurSortie> {
    v.devise(&mut f.devise);
    v.partie(
        "emetteur.nom",
        "emetteur.identifiant_fiscal",
        f.emetteur.as_ref(),
    )?;
    v.partie(
        "destinataire.nom",
        "destinataire.identifiant_fiscal",
        f.destinataire.as_ref(),
    )?;
    v.texte("numero", f.numero.as_ref())?;
    v.texte("facture_origine", f.facture_origine.as_ref())?;
    v.texte("mode_paiement", f.mode_paiement.as_ref())?;
    v.champ("date", &f.date);
    v.champ("echeance", &f.echeance);
    v.montant("total_ht", &mut f.total_ht);
    v.montant("total_ttc", &mut f.total_ttc);
    Verificateur::borne(f.lignes.len(), v.limites.lignes_max, Borne::Lignes)?;
    Verificateur::borne(f.tva.len(), v.limites.lignes_tva_max, Borne::LignesTva)?;
    Verificateur::borne(f.retenues.len(), v.limites.retenues_max, Borne::Retenues)?;
    Verificateur::borne(
        f.coordonnees_bancaires.len(),
        v.limites.coordonnees_max,
        Borne::Coordonnees,
    )?;
    for l in &mut f.lignes {
        v.texte("lignes.designation", l.designation.as_ref())?;
        v.champ("lignes.quantite", &l.quantite);
        v.champ("lignes.prix_unitaire", &l.prix_unitaire);
        v.montant("lignes.montant_ht", &mut l.montant_ht);
        v.champ("lignes.taux_tva", &l.taux_tva);
    }
    for t in &mut f.tva {
        v.champ("tva.taux", &t.taux);
        v.montant("tva.montant", &mut t.montant);
    }
    for r in &mut f.retenues {
        v.texte("retenues.libelle", r.libelle.as_ref())?;
        v.montant("retenues.montant", &mut r.montant);
    }
    for c in &f.coordonnees_bancaires {
        v.texte("coordonnees_bancaires", Some(c))?;
    }
    Ok(())
}

fn verifier_recu(r: &mut Recu, v: &mut Verificateur<'_>) -> Result<(), ErreurSortie> {
    v.devise(&mut r.devise);
    v.partie(
        "commercant.nom",
        "commercant.identifiant_fiscal",
        r.commercant.as_ref(),
    )?;
    v.texte("nature", r.nature.as_ref())?;
    v.texte("moyen_paiement", r.moyen_paiement.as_ref())?;
    v.champ("date", &r.date);
    v.montant("total_ttc", &mut r.total_ttc);
    v.montant("montant_tva", &mut r.montant_tva);
    Ok(())
}

fn verifier_releve(r: &mut Releve, v: &mut Verificateur<'_>) -> Result<(), ErreurSortie> {
    v.devise(&mut r.devise);
    v.texte("etablissement", r.etablissement.as_ref())?;
    v.texte("numero_compte", r.numero_compte.as_ref())?;
    v.champ("periode_debut", &r.periode_debut);
    v.champ("periode_fin", &r.periode_fin);
    v.montant("solde_initial", &mut r.solde_initial);
    v.montant("solde_final", &mut r.solde_final);
    Verificateur::borne(
        r.mouvements.len(),
        v.limites.mouvements_max,
        Borne::Mouvements,
    )?;
    for m in &mut r.mouvements {
        v.champ("mouvements.date", &m.date);
        v.champ("mouvements.date_valeur", &m.date_valeur);
        v.texte("mouvements.libelle", m.libelle.as_ref())?;
        v.montant("mouvements.montant", &mut m.montant);
        v.montant("mouvements.solde", &mut m.solde);
    }
    Ok(())
}

fn verifier_avis(a: &mut AvisVirement, v: &mut Verificateur<'_>) -> Result<(), ErreurSortie> {
    v.devise(&mut a.devise);
    v.partie(
        "donneur_ordre.nom",
        "donneur_ordre.identifiant_fiscal",
        a.donneur_ordre.as_ref(),
    )?;
    v.partie(
        "beneficiaire.nom",
        "beneficiaire.identifiant_fiscal",
        a.beneficiaire.as_ref(),
    )?;
    v.texte("reference", a.reference.as_ref())?;
    v.texte("motif", a.motif.as_ref())?;
    v.champ("date", &a.date);
    v.montant("montant", &mut a.montant);
    Ok(())
}

fn controler_version(version: u32) -> Result<(), ErreurSortie> {
    if version == VERSION_SCHEMA {
        Ok(())
    } else {
        Err(ErreurSortie::VersionInconnue)
    }
}

fn controler_type(
    declare: TypeDocument,
    admis: &[TypeDocument],
    attendu: TypeDocument,
) -> Result<(), ErreurSortie> {
    if declare == attendu && admis.contains(&declare) {
        Ok(())
    } else {
        Err(ErreurSortie::TypeDocumentInattendu)
    }
}

/// Valide la sortie de la **classification**.
///
/// # Errors
/// [`ErreurSortie`] : la sortie est refusée en entier.
pub fn valider_classification(
    octets: &[u8],
    limites: &LimitesSortie,
) -> Result<SortieValidee<Classification>, ErreurSortie> {
    controler_octets(octets, limites)?;
    let c: Classification = lire(octets)?;
    controler_version(c.version)?;
    Ok(SortieValidee {
        valeur: c,
        alertes: Vec::new(),
    })
}

/// Valide la sortie de l'**extraction** d'un document de type `attendu` (celui de la
/// classification : le modèle ne choisit pas le schéma).
///
/// # Errors
/// [`ErreurSortie`] : la sortie est refusée en entier. Un champ isolé illisible n'est **pas**
/// une erreur : il est vidé et signalé par une [`AlerteCode::ChampIllisible`].
pub fn valider_extraction(
    octets: &[u8],
    attendu: TypeDocument,
    limites: &LimitesSortie,
    contexte: &ContexteSortie,
) -> Result<SortieValidee<Extraction>, ErreurSortie> {
    controler_octets(octets, limites)?;
    if !attendu.extractible() {
        return Err(ErreurSortie::TypeNonSupporte);
    }
    let mut v = Verificateur::pour_extraction(limites, contexte);
    let valeur = match attendu {
        TypeDocument::FactureAchat
        | TypeDocument::FactureVente
        | TypeDocument::AvoirAchat
        | TypeDocument::AvoirVente => {
            let mut f: Facture = lire(octets)?;
            controler_version(f.version)?;
            controler_type(
                f.type_document,
                &[
                    TypeDocument::FactureAchat,
                    TypeDocument::FactureVente,
                    TypeDocument::AvoirAchat,
                    TypeDocument::AvoirVente,
                ],
                attendu,
            )?;
            if let Some(chemin) = total_negatif_d_une_facture(&mut f, octets) {
                v.ajouter(AlerteCode::TotalNegatif(chemin));
            }
            verifier_facture(&mut f, &mut v)?;
            Extraction::Facture(f)
        }
        TypeDocument::Recu => {
            let mut r: Recu = lire(octets)?;
            controler_version(r.version)?;
            controler_type(r.type_document, &[TypeDocument::Recu], attendu)?;
            verifier_recu(&mut r, &mut v)?;
            Extraction::Recu(r)
        }
        TypeDocument::ReleveBancaire | TypeDocument::ReleveMobileMoney => {
            let mut r: Releve = lire(octets)?;
            controler_version(r.version)?;
            controler_type(
                r.type_document,
                &[
                    TypeDocument::ReleveBancaire,
                    TypeDocument::ReleveMobileMoney,
                ],
                attendu,
            )?;
            verifier_releve(&mut r, &mut v)?;
            Extraction::Releve(r)
        }
        TypeDocument::AvisVirement => {
            let mut a: AvisVirement = lire(octets)?;
            controler_version(a.version)?;
            controler_type(a.type_document, &[TypeDocument::AvisVirement], attendu)?;
            verifier_avis(&mut a, &mut v)?;
            Extraction::AvisVirement(a)
        }
        TypeDocument::NoteDeFrais | TypeDocument::RecapitulatifPaie | TypeDocument::Autre => {
            return Err(ErreurSortie::TypeNonSupporte);
        }
    };
    Ok(SortieValidee {
        valeur,
        alertes: v.alertes,
    })
}

/// Valide la sortie de l'**imputation** : comptes, journal et étiquettes de TVA **parmi les
/// candidats envoyés**, rien d'autre. Aucun montant n'existe dans ce schéma.
///
/// # Errors
/// [`ErreurSortie`] : la sortie est refusée en entier, la pièce passe en traitement manuel.
pub fn valider_imputation(
    octets: &[u8],
    limites: &LimitesSortie,
    candidats: &CandidatsImputation,
) -> Result<SortieValidee<Imputation>, ErreurSortie> {
    controler_octets(octets, limites)?;
    let i: Imputation = lire(octets)?;
    controler_version(i.version)?;
    Verificateur::borne(i.lignes.len(), limites.lignes_max, Borne::Lignes)?;
    Verificateur::borne(i.alertes.len(), limites.alertes_max, Borne::Alertes)?;
    if let Some(j) = &i.journal
        && !candidats.journaux.contains(j)
    {
        return Err(ErreurSortie::JournalHorsCandidats);
    }
    let mut vues = BTreeSet::new();
    for l in &i.lignes {
        if l.ligne >= candidats.nombre_lignes {
            return Err(ErreurSortie::LigneInconnue);
        }
        if !vues.insert(l.ligne) {
            return Err(ErreurSortie::LigneEnDouble);
        }
        if let Some(c) = &l.compte
            && !candidats.comptes.contains(c)
        {
            return Err(ErreurSortie::CompteHorsCandidats);
        }
        if let Some(e) = &l.etiquette_tva
            && !candidats.etiquettes_tva.contains(e)
        {
            return Err(ErreurSortie::EtiquetteHorsCandidats);
        }
    }
    if let Some(j) = &i.justification {
        controler_texte(j.as_str(), limites.justification_max)?;
    }
    Ok(SortieValidee {
        valeur: i,
        alertes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profondeur_ignore_les_chaines() {
        assert_eq!(profondeur(br#"{"a":"[[[[{{{"}"#), 1);
        assert_eq!(profondeur(br#"{"a":[{"b":[]}]}"#), 4);
        assert_eq!(profondeur(br#"{"a":"\"[[["}"#), 1);
        assert_eq!(profondeur(b"]]]]"), 0);
    }

    #[test]
    fn formules() {
        for t in ["=1+1", "+33", "-1", "@SUM(A1)", "\tx", "\rx"] {
            assert!(commence_comme_une_formule(t), "{t:?}");
        }
        assert!(!commence_comme_une_formule("Facture"));
        assert!(!commence_comme_une_formule(""));
    }
}
