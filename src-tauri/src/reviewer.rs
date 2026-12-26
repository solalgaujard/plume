//! Once a day, Claude reads the last dictations and looks for the names that were written wrong. The model proposes;
//! `plume_core::review` decides what applies by itself, the rest waits for a click.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use plume_core::history::HistoryEntry;
use plume_core::review::{self, Proposals, Status};
use plume_core::settings::{Settings, WordFix};
use plume_engine::llm::{self, ClaudeCodeLlm, Llm};
use serde::Deserialize;
use uuid::Uuid;

use crate::state::{lock, Activity, Plume};

/// Dictations given to the model, and characters of each.
const SAMPLE: usize = 80;
const LENGTH: usize = 500;

/// Runs the review of the day when the moment is right.
pub fn schedule(plume: Arc<Plume>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(30 * 60));
        if is_due(&plume) {
            run(&plume);
        }
    });
}

fn is_due(plume: &Plume) -> bool {
    if !plume.settings().auto_review || *lock(&plume.activity) != Activity::Idle || llm::claude_binary().is_none() {
        return false;
    }
    let last = lock(&plume.review).last_run.unwrap_or_default();
    let history = lock(&plume.history);
    let new = history.entries().iter().take_while(|entry| entry.date > last).filter(|entry| !entry.command).count();
    let since = |date: DateTime<Utc>| (Utc::now() - date).num_minutes();
    // Not in the middle of a series of dictations.
    since(last) >= 20 * 60 && new >= 8 && history.entries().first().is_some_and(|entry| since(entry.date) >= 2)
}

/// Reviews now, and returns a summary.
pub fn run(plume: &Arc<Plume>) -> String {
    let lang = plume.lang();
    if plume.review_running.swap(true, Ordering::SeqCst) {
        return lang.pick("Une revue est déjà en cours.", "A review is already running.").into();
    }
    plume.emit("review_changed", plume.review());
    let summary = review(plume).unwrap_or_else(|error| {
        log::error!("review failed: {error}");
        format!("{} {error}", lang.pick("Revue impossible :", "Review failed:"))
    });
    {
        let mut state = lock(&plume.review);
        state.last_run = Some(Utc::now());
        state.last_summary = Some(summary.clone());
    }
    plume.review_running.store(false, Ordering::SeqCst);
    plume.save_review();
    summary
}

fn review(plume: &Arc<Plume>) -> Result<String, String> {
    let (lang, settings) = (plume.lang(), plume.settings());
    let sample: Vec<HistoryEntry> = lock(&plume.history).entries().iter().filter(|entry| !entry.command).take(SAMPLE).cloned().collect();
    if sample.len() < 3 {
        return Ok(lang.pick("Pas assez de dictées pour une revue (3 minimum).", "Not enough dictations for a review (3 at least).").into());
    }
    let proposals = ask(plume, &sample, &settings)?;
    let decided = review::decide(&proposals, &sample, &settings, &lock(&plume.review).items);
    let certain: Vec<WordFix> = decided.iter().filter(|s| s.status == Status::Applied).map(as_fix).collect();
    plume.change_settings(|settings| settings.learn(&certain, "revue", &plume_platform::is_ordinary_word));
    let (applied, proposed) = (certain.len(), decided.len() - certain.len());
    log::info!("review of {} dictations: {applied} applied, {proposed} proposed", sample.len());
    {
        let mut state = lock(&plume.review);
        state.items.splice(0..0, decided);
        state.items.truncate(300);
    }
    if applied > 0 {
        plume.pill.flash(plume, lang.pick(&format!("Revue du jour : {applied} appris"), &format!("Daily review: {applied} learned")), false, 2.6);
    }
    if applied + proposed == 0 {
        return Ok(lang.pick("Rien de nouveau à apprendre.", "Nothing new to learn.").into());
    }
    let french = format!("{applied} appris automatiquement, {proposed} à valider.");
    Ok(lang.pick(&french, &format!("{applied} learned automatically, {proposed} to confirm.")).into())
}

/// A word to know is a correction of itself: `Settings::learn` keeps the name only.
fn as_fix(suggestion: &review::Suggestion) -> WordFix {
    WordFix::new(suggestion.from.as_ref().unwrap_or(&suggestion.to), &suggestion.to)
}

fn ask(plume: &Plume, sample: &[HistoryEntry], settings: &Settings) -> Result<Proposals, String> {
    let cut = |text: &str| text.chars().take(LENGTH).collect::<String>();
    let dictations: Vec<String> = sample
        .iter()
        .map(|entry| {
            let written = if entry.text == entry.raw { String::new() } else { format!(" | final : {}", cut(&entry.text)) };
            format!("- [{}] entendu : {}{written}", entry.app, cut(&entry.raw))
        })
        .collect();
    let fixes: Vec<String> = settings.fixes.iter().map(|fix| format!("{} → {}", fix.from, fix.to)).collect();
    let user = format!(
        "Vocabulaire actuel : {}\nCorrections actuelles : {}\nDictées récentes (texte entendu, puis texte final s'il diffère) :\n{}",
        settings.vocabulary.join(", "),
        fixes.join(" ; "),
        dictations.join("\n")
    );
    let reply = ClaudeCodeLlm::for_review(plume.paths.neutral()).complete(SYSTEM, &user, 4000).map_err(|error| error.to_string())?;
    review::parse(&reply).ok_or_else(|| "the reply could not be read".into())
}

/// In French whatever the language of the interface: `review::parse` reads these keys, and the model handles dictations
/// in any language.
const SYSTEM: &str = "Tu améliores le dictionnaire personnel d'un outil de dictée vocale. La personne dicte surtout des messages, \
des mails et des consignes pour des assistants d'IA, parfois dans plusieurs langues.
Repère dans les dictées les mots probablement mal entendus : noms propres, marques, produits, outils, jargon (exemple : « IQ » \
pour « Haiku »). Repère aussi les noms propres qui reviennent et ne sont pas encore dans le vocabulaire.
Règles :
- chaque proposition s'appuie sur au moins une dictée, citée en exemple mot pour mot ;
- jamais de correction de grammaire, de style ou de ponctuation ; jamais un mot courant ;
- rien qui soit déjà dans le vocabulaire ou les corrections ;
- confiance « haute » seulement si l'erreur est évidente ; sinon « moyenne » ;
- si rien ne mérite d'être proposé, renvoie des listes vides.
Réponds uniquement en JSON, entre <json> et </json> :
{\"mots\": [{\"mot\": \"...\", \"raison\": \"...\", \"exemple\": \"...\", \"confiance\": \"haute|moyenne\"}],
 \"corrections\": [{\"entendu\": \"...\", \"ecrit\": \"...\", \"raison\": \"...\", \"exemple\": \"...\", \"confiance\": \"haute|moyenne\"}]}";

/// What the person decides about a suggestion.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    Accept,
    Reject,
    Undo,
}

pub fn answer(plume: &Plume, id: Uuid, answer: Answer) -> Result<(), String> {
    let mut state = lock(&plume.review);
    let suggestion = state.items.iter_mut().find(|suggestion| suggestion.id == id).ok_or("unknown suggestion")?;
    let fix = as_fix(suggestion);
    suggestion.status = match answer {
        Answer::Accept => Status::Applied,
        Answer::Reject => Status::Refused,
        Answer::Undo => Status::Undone,
    };
    drop(state);
    plume.change_settings(|settings| match answer {
        Answer::Accept => drop(settings.learn(&[fix], "revue", &|_| false)),
        Answer::Reject => {}
        Answer::Undo => settings.unlearn(Some(&fix.from), &fix.to),
    });
    plume.save_review();
    Ok(())
}
