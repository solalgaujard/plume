//! The AI clean-up of a dictation: asks the model, checks its answer against the guards, and tries once more when a
//! capable model was refused. The prompts and the guards are in `plume-core`.

use std::sync::Arc;
use std::time::Instant;

use plume_core::cleaner;
use plume_core::guard;
use plume_core::lang::Lang;
use plume_core::settings::{Engine, Settings, Style};

use crate::llm::{Llm, LlmError};

/// Gives the model behind an engine of the settings, or `None` when this machine cannot use it (CLI not installed, no API
/// key).
pub trait LlmSource: Send + Sync {
    fn llm(&self, engine: Engine, settings: &Settings) -> Option<Arc<dyn Llm>>;
}

/// Gets the AI ready while the person speaks, for a text in this language.
pub fn prepare(source: &dyn LlmSource, settings: &Settings, style: Style, spoken: Lang) {
    if let Some(llm) = source.llm(settings.engine_for(style), settings) {
        llm.prepare(&cleaner::cleanup_prompt(&settings.vocabulary, style, settings.polish(style), spoken));
    }
}

/// What the AI did with a piece of dictation (shown in the history).
#[derive(Debug, Clone, PartialEq)]
pub enum CleanOutcome {
    Applied(String),
    /// Refused by the guards, with the reason.
    Rejected(String),
    /// The model could not be reached, with the reason.
    Failed(String),
}

impl CleanOutcome {
    /// What the history keeps (`ia`). These words are values of its file, in French whatever the interface.
    pub fn note(&self) -> String {
        match self {
            CleanOutcome::Applied(_) => "appliquée".into(),
            CleanOutcome::Rejected(why) => format!("écartée ({why})"),
            CleanOutcome::Failed(why) => format!("en échec ({why})"),
        }
    }

    pub fn is_applied(&self) -> bool {
        matches!(self, CleanOutcome::Applied(_))
    }
}

/// One clean-up request.
pub struct CleanRequest<'a> {
    pub text: &'a str,
    pub settings: &'a Settings,
    pub style: Style,
    /// App and window title, only to spell names correctly.
    pub context: &'a str,
    /// Start of the dictation, already cleaned.
    pub previous: &'a str,
    /// Markers of the masked voice shortcuts, which must come back untouched.
    pub placeholders: &'a [String],
    /// Language of the prompt.
    pub spoken: Lang,
    /// Language of the reasons shown to the user.
    pub interface: Lang,
}

/// Cleans a piece of dictation with the engine of the wanted tone.
pub fn clean(source: &dyn LlmSource, request: &CleanRequest) -> CleanOutcome {
    let settings = request.settings;
    let engine = settings.engine_for(request.style);
    let Some(llm) = source.llm(engine, settings) else {
        let name = engine.name(request.interface);
        return CleanOutcome::Failed(request.interface.pick(&format!("moteur {name} indisponible"), &format!("engine {name} unavailable")).to_string());
    };
    let polish = settings.polish(request.style);
    let system = cleaner::cleanup_prompt(&settings.vocabulary, request.style, polish, request.spoken);
    let user = cleaner::cleanup_user_message(request.text, request.context, request.previous, request.spoken);
    let max_tokens = cleaner::max_tokens(request.text);
    let strong = matches!(engine, Engine::ClaudeCode | Engine::Claude);
    let mut outcome = CleanOutcome::Failed("no attempt".into());
    // Claude is not deterministic: a second try when the first one is refused.
    for _ in 0..(if strong { 2 } else { 1 }) {
        let started = Instant::now();
        match llm.complete(&system, &user, max_tokens) {
            Ok(reply) => {
                let out = cleaner::extract(&reply);
                let verdict = guard::check(&out, request.text, request.placeholders, polish, strong);
                log::debug!(
                    "clean-up attempt: engine {engine:?}, {:.2}s, {}",
                    started.elapsed().as_secs_f64(),
                    if verdict.is_some() { "refused" } else { "accepted" }
                );
                match verdict {
                    None => return CleanOutcome::Applied(out),
                    Some(why) => outcome = CleanOutcome::Rejected(why.message(request.interface)),
                }
            }
            Err(error) => {
                log::error!("clean-up call failed: {error}");
                return CleanOutcome::Failed(error.to_string());
            }
        }
    }
    log::warn!("AI output refused by the guards: {}", outcome.note());
    outcome
}

/// Command mode: transforms the selection following the spoken instruction, or writes the requested text.
pub fn command(source: &dyn LlmSource, instruction: &str, selection: Option<&str>, settings: &Settings, interface: Lang) -> Result<String, LlmError> {
    let llm = [settings.polish_engine, settings.engine]
        .into_iter()
        .find_map(|engine| source.llm(engine, settings))
        .ok_or_else(|| {
            LlmError::Unavailable(
                interface
                    .pick("Mode commande : choisis un moteur IA dans les réglages", "Command mode: choose an AI engine in the settings")
                    .to_string(),
            )
        })?;
    let (system, user) = cleaner::command_prompts(instruction, selection, Lang::of_text(instruction));
    // A translation can be longer than its text.
    let max_tokens = (2048 + selection.map_or(0, |text| text.split_whitespace().count() * 4)).min(32_000);
    let text = cleaner::extract(&llm.complete(&system, &user, max_tokens)?);
    if text.is_empty() { Err(LlmError::Api("the model gave no text".into())) } else { Ok(text) }
}

#[cfg(test)]
pub(crate) mod fakes {
    use super::*;
    use std::sync::Mutex;

    /// A model that answers from a script, one reply per call, and remembers what it was asked.
    pub struct ScriptedLlm {
        replies: Mutex<Vec<Result<String, LlmError>>>,
        pub calls: Mutex<Vec<(String, String)>>,
        pub prepared: Mutex<Vec<String>>,
    }

    impl ScriptedLlm {
        pub fn new(replies: Vec<Result<&str, LlmError>>) -> Arc<ScriptedLlm> {
            let replies = Mutex::new(replies.into_iter().rev().map(|r| r.map(str::to_string)).collect());
            Arc::new(ScriptedLlm { replies, calls: Mutex::default(), prepared: Mutex::default() })
        }
    }

    impl Llm for ScriptedLlm {
        fn complete(&self, system: &str, user: &str, _max_tokens: usize) -> Result<String, LlmError> {
            self.calls.lock().unwrap().push((system.to_string(), user.to_string()));
            self.replies.lock().unwrap().pop().unwrap_or(Err(LlmError::Api("script exhausted".into())))
        }

        fn prepare(&self, system: &str) {
            self.prepared.lock().unwrap().push(system.to_string());
        }
    }

    /// Every engine but `off` answers with the same scripted model.
    pub struct ScriptedSource(pub Arc<ScriptedLlm>);

    impl LlmSource for ScriptedSource {
        fn llm(&self, engine: Engine, _settings: &Settings) -> Option<Arc<dyn Llm>> {
            (engine != Engine::Off).then(|| self.0.clone() as Arc<dyn Llm>)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fakes::*;
    use super::*;

    fn with_ai() -> Settings {
        Settings { engine: Engine::ClaudeCode, polish_engine: Engine::ClaudeCode, ..Settings::default() }
    }

    fn request<'a>(text: &'a str, settings: &'a Settings, style: Style) -> CleanRequest<'a> {
        CleanRequest { text, settings, style, context: "", previous: "", placeholders: &[], spoken: Lang::Fr, interface: Lang::Fr }
    }

    #[test]
    fn an_accepted_reply_is_applied() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![Ok("<texte>Salut Marc, tu peux m'envoyer le devis lundi ?</texte>")]);
        let outcome = clean(&ScriptedSource(script.clone()), &request("euh salut Marc tu peux m'envoyer le devis lundi", &settings, Style::Chat));
        assert_eq!(outcome, CleanOutcome::Applied("Salut Marc, tu peux m'envoyer le devis lundi ?".into()));
        assert_eq!(script.calls.lock().unwrap().len(), 1);
        assert_eq!(outcome.note(), "appliquée");
    }

    #[test]
    fn a_reply_that_answers_the_dictation_is_refused_then_retried() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![
            Ok("<texte>Bien sûr ! Voici une fonction qui calcule la TVA :\n```python\ndef tva(x): return x * 0.2\n```</texte>"),
            Ok("<texte>Écris une fonction qui calcule la TVA sur chaque commande.</texte>"),
        ]);
        let outcome = clean(&ScriptedSource(script.clone()), &request("écris une fonction qui calcule la TVA sur chaque commande", &settings, Style::Neutral));
        assert_eq!(outcome, CleanOutcome::Applied("Écris une fonction qui calcule la TVA sur chaque commande.".into()));
        assert_eq!(script.calls.lock().unwrap().len(), 2, "a capable model gets a second try");
    }

    #[test]
    fn two_refusals_keep_the_reason() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![Ok("<texte></texte>"), Ok("<texte></texte>")]);
        let outcome = clean(&ScriptedSource(script), &request("salut Marc tu peux m'envoyer le devis lundi", &settings, Style::Chat));
        assert_eq!(outcome, CleanOutcome::Rejected("réponse vide".into()));
        assert_eq!(outcome.note(), "écartée (réponse vide)");
    }

    #[test]
    fn a_failed_call_is_not_retried() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![Err(LlmError::Api("Claude Code: no answer".into())), Ok("<texte>jamais lu</texte>")]);
        let outcome = clean(&ScriptedSource(script.clone()), &request("salut Marc tu peux m'envoyer le devis lundi", &settings, Style::Chat));
        assert_eq!(outcome, CleanOutcome::Failed("Claude Code: no answer".into()));
        assert_eq!(script.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_engine_that_is_off_fails_with_its_name() {
        let settings = Settings { engine: Engine::Off, polish_engine: Engine::Off, ..Settings::default() };
        let script = ScriptedLlm::new(vec![]);
        let outcome = clean(&ScriptedSource(script), &request("salut Marc tu peux m'envoyer le devis lundi", &settings, Style::Chat));
        assert!(matches!(outcome, CleanOutcome::Failed(ref why) if why.starts_with("moteur ")), "{outcome:?}");
    }

    #[test]
    fn the_prompt_follows_the_spoken_language() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![Ok("<texte>Hi Marc, can you send me the quote on Monday?</texte>")]);
        let mut r = request("um hi Marc can you send me the quote on Monday", &settings, Style::Chat);
        r.spoken = Lang::En;
        clean(&ScriptedSource(script.clone()), &r);
        let calls = script.calls.lock().unwrap();
        assert!(calls[0].1.starts_with("Dictation: "), "{}", calls[0].1);
    }

    #[test]
    fn command_mode_uses_the_selection() {
        let settings = with_ai();
        let script = ScriptedLlm::new(vec![Ok("<texte>Hello</texte>")]);
        let out = command(&ScriptedSource(script.clone()), "traduis en anglais", Some("Bonjour"), &settings, Lang::Fr);
        assert_eq!(out, Ok("Hello".into()));
        let empty = ScriptedLlm::new(vec![Ok("<texte></texte>")]);
        assert!(command(&ScriptedSource(empty), "traduis en anglais", Some("Bonjour"), &settings, Lang::Fr).is_err(), "the selection is not erased");
        assert!(script.calls.lock().unwrap()[0].1.contains("Bonjour"));
    }
}
