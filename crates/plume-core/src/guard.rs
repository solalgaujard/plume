//! The text of the AI must still be what was dictated. When it is not, the text without AI is kept.

use std::collections::HashSet;

use crate::lang::Lang;
use crate::text_rules;
use crate::unicode as u;

const OPENERS: &[&str] = &[
    "voici", "bien sûr", "bien sur", "certainement", "absolument", "here is", "here's", "sure",
    "je suis désolé", "désolé", "en tant que", "d'accord, voici", "pour répondre",
    "certainly", "of course", "i'm sorry", "as an ai",
];

/// Comments on the correction itself: the model talks instead of correcting.
const META: &[&str] = &[
    "version corrigée", "texte corrigé", "j'ai retiré", "j'ai corrigé", "j'ai supprimé", "j'ai reformulé",
    "je peux adapter", "n'hésite pas à me", "voici une version",
    "corrected version", "corrected text", "i removed", "i corrected", "i've corrected", "i rephrased",
    "feel free to", "here is a version",
];

/// Why the AI's text was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Rejection {
    EmptyReply,
    CodeInsteadOfText,
    SnippetLost,
    /// The model answered the text (it starts with this opener).
    ModelReplied(String),
    /// The model commented on its correction.
    ModelComment(String),
    TooShort,
    /// Length of the text against the dictation, in percent.
    TooLong(i64),
    /// Words that were not said, in percent.
    TooManyNewWords(i64),
}

impl Rejection {
    /// The reason, for the history.
    pub fn message(&self, lang: Lang) -> String {
        match (self, lang) {
            (Rejection::EmptyReply, Lang::Fr) => "réponse vide".into(),
            (Rejection::EmptyReply, Lang::En) => "empty reply".into(),
            (Rejection::CodeInsteadOfText, Lang::Fr) => "du code au lieu du texte".into(),
            (Rejection::CodeInsteadOfText, Lang::En) => "code instead of text".into(),
            (Rejection::SnippetLost, Lang::Fr) => "raccourci vocal perdu".into(),
            (Rejection::SnippetLost, Lang::En) => "voice shortcut lost".into(),
            (Rejection::ModelReplied(o), Lang::Fr) => format!("le modèle a répondu (« {o}… »)"),
            (Rejection::ModelReplied(o), Lang::En) => format!("the model replied (“{o}…”)"),
            (Rejection::ModelComment(m), Lang::Fr) => format!("commentaire du modèle (« {m} »)"),
            (Rejection::ModelComment(m), Lang::En) => format!("comment from the model (“{m}”)"),
            (Rejection::TooShort, Lang::Fr) => "texte raccourci de moitié".into(),
            (Rejection::TooShort, Lang::En) => "text cut by half".into(),
            (Rejection::TooLong(p), Lang::Fr) => format!("texte rallongé ({p} %)"),
            (Rejection::TooLong(p), Lang::En) => format!("text lengthened ({p}%)"),
            (Rejection::TooManyNewWords(p), Lang::Fr) => format!("trop de mots nouveaux ({p} %)"),
            (Rejection::TooManyNewWords(p), Lang::En) => format!("too many new words ({p}%)"),
        }
    }
}

/// Why the text is refused, `None` when it is kept. `polish`: a professional tone was asked, which changes more words.
/// `strong`: a model capable of changing them without losing the sense.
pub fn check(out: &str, original: &str, placeholders: &[String], polish: bool, strong: bool) -> Option<Rejection> {
    if out.is_empty() {
        return Some(Rejection::EmptyReply);
    }
    if out.contains("```") && !original.contains("```") {
        return Some(Rejection::CodeInsteadOfText);
    }
    for p in placeholders {
        if out.matches(p.as_str()).count() != 1 {
            return Some(Rejection::SnippetLost);
        }
    }
    let low = out.to_lowercase();
    let orig_low = original.to_lowercase();
    for o in OPENERS {
        if low.starts_with(o) && !orig_low.starts_with(o) {
            return Some(Rejection::ModelReplied((*o).to_string()));
        }
    }
    for m in META {
        if low.contains(m) && !orig_low.contains(m) {
            return Some(Rejection::ModelComment((*m).to_string()));
        }
    }
    let in_w = text_rules::words(original);
    let out_w = text_rules::words(out);
    if in_w.len() >= 6 {
        let ratio = out_w.len() as f64 / in_w.len() as f64;
        let (lo, hi) = if polish { (0.4, if strong { 2.2 } else { 1.6 }) } else { (0.5, 1.3) };
        if ratio < lo {
            return Some(Rejection::TooShort);
        }
        if ratio > hi {
            return Some(Rejection::TooLong((ratio * 100.0) as i64));
        }
    }
    // New words: a correction changes a few, a reply invents many.
    let in_set: HashSet<&String> = in_w.iter().collect();
    let long: Vec<&String> = out_w.iter().filter(|w| u::count(w) >= 4).collect();
    if long.len() >= 4 {
        let novel = long.iter().filter(|w| !in_set.contains(*w)).count() as f64 / long.len() as f64;
        let limit = if polish { if strong { 0.8 } else { 0.5 } } else { 0.25 };
        if novel > limit {
            return Some(Rejection::TooManyNewWords((novel * 100.0) as i64));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(out: &str, said: &str, polish: bool) -> bool {
        check(out, said, &[], polish, polish).is_some()
    }

    #[test]
    fn a_correction_is_kept() {
        let said = "salut Alice euh on aurait besoin de la grille de prix du port pour le Q4 tu peux nous l'envoyer avant jeudi enfin je veux dire avant mercredi merci";
        assert!(!refused("Salut Alice, on aurait besoin de la grille de prix du port pour le Q4. Tu peux nous l'envoyer avant mercredi, merci.", said, false));
        assert!(!refused("Feel free to call me.", "feel free to call me", false));
    }

    #[test]
    fn an_answer_is_refused() {
        let asked = "tu peux me créer un script qui liste les commandes du jour il faut trois choses premièrement le numéro deuxièmement le nom du client";
        assert!(refused("Voici un script qui liste les commandes du jour :\n\n```python\ncommandes = []\n```", asked, false));
        let opinion = "Je pense qu'il vaut mieux attendre les nouvelles photos, car des visuels de qualité améliorent nettement le taux de conversion.";
        assert!(refused(opinion, "Est-ce que tu penses qu'on lance Meta Ads maintenant ou qu'on attend les nouvelles photos ?", false));
        assert!(refused("Of course! Here it is.", "can you send me the file", false));
        assert!(refused("Bonjour Camille, à jeudi. J'ai corrigé la ponctuation.", "bonjour camille à jeudi", true));
    }

    #[test]
    fn a_professional_tone_may_change_more() {
        let said = "ouais du coup bonjour Camille je reviens vers toi pour la maquette du site tu me dis si les photos de la page projets te vont et on peut se caler un appel jeudi";
        let written = "Bonjour Camille,\n\nJe reviens vers toi concernant la maquette du site. Peux-tu me dire si les photos de la page Projets te conviennent ?\n\nNous pourrions convenir d'un appel jeudi.";
        assert!(!refused(written, said, true) && refused(written, said, false));
    }

    #[test]
    fn a_lost_shortcut_is_refused() {
        assert_eq!(check("Tu peux m'envoyer ce soir ?", "tu peux m'envoyer ⟦1⟧ ce soir", &["⟦1⟧".into()], false, false), Some(Rejection::SnippetLost));
    }
}
