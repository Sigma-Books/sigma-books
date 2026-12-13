//! Adaptateur de protocole « chat completions » (ADR 0036 point 1) : traduit une
//! [`RequeteModele`] en corps JSON et lit la réponse. **Pur** (aucune E/S) : testé contre des
//! réponses écrites à la main et, avec le client HTTP, contre un serveur local.
//!
//! Ce que la requête ne contient **jamais** : outil ou fonction (`tools`, `tool_choice`,
//! `functions`), recherche en ligne, flux (`stream`), nom de fichier, métadonnées (ADR 0038
//! point 1) ; la température est `0` (la plus basse) ; les jetons de sortie sont bornés. Les
//! images sont des PNG en URL de données (`data:image/png;base64,…`) : aucune URL distante.
//!
//! Ce que la réponse peut contenir est **non fiable** : on n'en extrait que le texte du premier
//! choix et les compteurs de jetons ; toute URL, tout appel d'outil, tout champ inconnu est
//! ignoré, jamais suivi (F5.7). Un refus du modèle ou un filtre de contenu est un
//! [`ErreurFournisseur::Refus`]. Des compteurs de jetons absents rendent le coût inconnu : la
//! réponse est refusée (échec fermé, ADR 0039 point 4).

use base64ct::{Base64, Encoding};
use ia::{ErreurFournisseur, RequeteModele};
use serde::Deserialize;
use serde_json::{Value, json};

/// Corps JSON de la requête.
///
/// # Errors
/// [`ErreurFournisseur::Refus`] si le corps ne se construit pas (jamais en pratique).
pub fn corps_requete(
    requete: &RequeteModele,
    modele_distant: &str,
) -> Result<Vec<u8>, ErreurFournisseur> {
    let mut contenu = vec![json!({"type": "text", "text": requete.texte()})];
    for image in requete.images() {
        contenu.push(json!({
            "type": "image_url",
            "image_url": {"url": format!("data:image/png;base64,{}", Base64::encode_string(image.octets()))},
        }));
    }
    let corps = json!({
        "model": modele_distant,
        "temperature": 0,
        "max_tokens": requete.bornes().jetons_sortie_max,
        "stream": false,
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "system", "content": requete.consigne_systeme()},
            {"role": "user", "content": contenu},
        ],
    });
    serde_json::to_vec(&corps).map_err(|_| ErreurFournisseur::Refus)
}

/// Ce que la réponse apporte : le texte du modèle (non fiable) et les jetons comptés.
#[derive(Debug, PartialEq, Eq)]
pub struct Lecture {
    /// Texte du premier choix.
    pub texte: Vec<u8>,
    /// Jetons entrants comptés par le fournisseur.
    pub jetons_entrants: u32,
    /// Jetons sortants comptés.
    pub jetons_sortants: u32,
}

#[derive(Deserialize)]
struct Reponse {
    #[serde(default)]
    choices: Vec<Choix>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Choix {
    message: Option<Message>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Value>,
    refusal: Option<Value>,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

/// Lit le corps d'une réponse 200.
///
/// # Errors
/// [`ErreurFournisseur::ReponseNonTextuelle`] (JSON invalide, aucun texte) ;
/// [`ErreurFournisseur::Refus`] (refus du modèle, filtre de contenu, jetons non comptés).
pub fn lire_reponse(corps: &[u8]) -> Result<Lecture, ErreurFournisseur> {
    let r: Reponse =
        serde_json::from_slice(corps).map_err(|_| ErreurFournisseur::ReponseNonTextuelle)?;
    let choix = r
        .choices
        .into_iter()
        .next()
        .ok_or(ErreurFournisseur::ReponseNonTextuelle)?;
    if choix.finish_reason.as_deref() == Some("content_filter") {
        return Err(ErreurFournisseur::Refus);
    }
    let message = choix
        .message
        .ok_or(ErreurFournisseur::ReponseNonTextuelle)?;
    if message.refusal.as_ref().is_some_and(|v| !v.is_null()) {
        return Err(ErreurFournisseur::Refus);
    }
    let Some(Value::String(texte)) = message.content else {
        return Err(ErreurFournisseur::ReponseNonTextuelle);
    };
    let usage = r.usage.ok_or(ErreurFournisseur::Refus)?;
    let jetons = |v: Option<u64>| {
        v.and_then(|n| u32::try_from(n).ok())
            .ok_or(ErreurFournisseur::Refus)
    };
    Ok(Lecture {
        texte: texte.into_bytes(),
        jetons_entrants: jetons(usage.prompt_tokens)?,
        jetons_sortants: jetons(usage.completion_tokens)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(contenu: &str) -> String {
        json!({
            "choices": [{"message": {"role": "assistant", "content": contenu}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 120, "completion_tokens": 30},
        })
        .to_string()
    }

    #[test]
    fn une_reponse_normale_donne_le_texte_et_les_jetons() {
        let l = lire_reponse(ok("{\"a\":1}").as_bytes()).unwrap();
        assert_eq!(l.texte, b"{\"a\":1}");
        assert_eq!((l.jetons_entrants, l.jetons_sortants), (120, 30));
    }

    #[test]
    fn champs_inconnus_urls_et_appels_d_outils_sont_ignores() {
        let corps = json!({
            "id": "x", "url": "https://exemple.invalid/suivre",
            "choices": [{
                "message": {"content": "texte", "tool_calls": [{"function": {"name": "f"}}],
                            "annotations": [{"url": "https://exemple.invalid"}]},
                "finish_reason": "tool_calls",
            }],
            "usage": {"prompt_tokens": 1, "completion_tokens": 2, "details": {}},
        })
        .to_string();
        assert_eq!(lire_reponse(corps.as_bytes()).unwrap().texte, b"texte");
    }

    #[test]
    fn refus_filtre_et_jetons_absents_sont_refuses() {
        let refus = json!({"choices": [{"message": {"content": null, "refusal": "non"}}],
                           "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
        .to_string();
        assert_eq!(
            lire_reponse(refus.as_bytes()),
            Err(ErreurFournisseur::Refus)
        );
        let filtre =
            json!({"choices": [{"message": {"content": "x"}, "finish_reason": "content_filter"}],
                            "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
            .to_string();
        assert_eq!(
            lire_reponse(filtre.as_bytes()),
            Err(ErreurFournisseur::Refus)
        );
        let sans_usage = json!({"choices": [{"message": {"content": "x"}}]}).to_string();
        assert_eq!(
            lire_reponse(sans_usage.as_bytes()),
            Err(ErreurFournisseur::Refus)
        );
        let negatif = json!({"choices": [{"message": {"content": "x"}}],
                             "usage": {"prompt_tokens": -1, "completion_tokens": 1}})
        .to_string();
        assert!(lire_reponse(negatif.as_bytes()).is_err());
    }

    #[test]
    fn une_reponse_non_textuelle_est_refusee() {
        for corps in [
            "pas du json",
            "{}",
            "{\"choices\": []}",
            "{\"choices\": [{}]}",
            "{\"choices\": [{\"message\": {\"content\": [1]}}]}",
            "{\"choices\": [{\"message\": {\"content\": 5}}]}",
        ] {
            assert_eq!(
                lire_reponse(corps.as_bytes()),
                Err(ErreurFournisseur::ReponseNonTextuelle),
                "{corps}"
            );
        }
    }
}
