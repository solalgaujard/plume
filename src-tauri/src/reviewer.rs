//! Improvement loop: once a day, Claude reads the last dictations (Whisper's raw text and the final text) and
//! spots the names that were transcribed wrong. The model proposes; the code decides (`plume_core::review`):
//! what is safe and verified in the dictations applies by itself (and can be undone), the rest waits for a click.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use plume_core::date::Timestamp;
use plume_core::history::HistoryEntry;
use plume_core::lang::Lang;
use plume_core::review::{self, Parsed};
use plume_core::settings::{Settings, WordFix};
use plume_engine::llm::{self, ClaudeCodeLlm, Llm};

use crate::controller::tr;
use crate::state::{lock, Activity, Plume};

/// Checks every half hour whether today's review is due.
pub fn schedule(plume: Arc<Plume>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(30 * 60));
        if due(&plume) {
            run(&plume);
        }
    });
}

fn due(plume: &Arc<Plume>) -> bool {
    let settings = plume.settings();
    if !settings.auto_review
        || plume.review_running.load(Ordering::Relaxed)
        || plume.activity() != Activity::Idle
        || llm::claude_binary().is_none()
    {
        return false;
    }
    let now = Timestamp::now().unix();
    let last = lock(&plume.review).last_run.map(Timestamp::unix);
    if last.is_some_and(|last| now - last < 20.0 * 3600.0) {
        return false;
    }
    let history = lock(&plume.history);
    let fresh = history.items().iter().filter(|e| !e.command && last.is_none_or(|last| e.date.unix() > last)).count();
    // Not during a burst of dictations.
    let quiet = history.items().first().is_none_or(|latest| now - latest.date.unix() >= 120.0);
    fresh >= 8 && quiet
}

/// Runs a review now and returns its summary.
pub fn run(plume: &Arc<Plume>) -> String {
    if plume.review_running.swap(true, Ordering::SeqCst) {
        return tr(plume.lang(), "Une revue est déjà en cours.", "A review is already running.").to_string();
    }
    plume.emit("review_changed", plume.review_json());
    let summary = review_now(plume);
    {
        let mut state = lock(&plume.review);
        state.last_run = Some(Timestamp::now());
        state.last_summary = Some(summary.clone());
    }
    plume.review_running.store(false, Ordering::SeqCst);
    plume.save_review();
    summary
}

fn review_now(plume: &Arc<Plume>) -> String {
    let lang = plume.lang();
    let settings = plume.settings();
    let sample: Vec<HistoryEntry> = lock(&plume.history).items().iter().filter(|e| !e.command).take(80).cloned().collect();
    if sample.len() < 3 {
        return tr(lang, "Pas assez de dictées pour une revue (3 minimum).", "Not enough dictations for a review (3 at least).").to_string();
    }
    log::info!("review started on {} dictations", sample.len());
    let parsed = match ask(plume, &sample, &settings) {
        Ok(parsed) => parsed,
        Err(error) => {
            log::error!("review failed: {error}");
            return format!("{} {error}", tr(lang, "Revue impossible :", "Review failed:"));
        }
    };
    let rejected: HashSet<String> = lock(&plume.review)
        .items
        .iter()
        .filter(|s| s.status == "refusée" || s.status == "annulée")
        .map(|s| format!("{}→{}", s.from.clone().unwrap_or_default(), s.to).to_lowercase())
        .collect();
    let decided = review::decide(&parsed, &sample, &settings, &rejected);
    let applied = decided.iter().filter(|s| s.status == "appliquée").count();
    for suggestion in &decided {
        if suggestion.status == "appliquée" {
            let from = suggestion.from.clone().unwrap_or_else(|| suggestion.to.clone());
            lock(&plume.settings).learn(&[WordFix::new(from, suggestion.to.clone(), None, None)], "revue");
        }
    }
    {
        let mut state = lock(&plume.review);
        for suggestion in decided.iter().cloned() {
            state.items.insert(0, suggestion);
        }
        state.items.truncate(300);
    }
    let proposed = decided.len() - applied;
    log::info!("review done: {applied} applied, {proposed} proposed");
    if applied > 0 {
        plume.emit("settings_changed", plume.settings().to_json());
        let text = match lang {
            Lang::Fr => format!("Revue du jour : {applied} appris"),
            Lang::En => format!("Daily review: {applied} learned"),
        };
        plume.pill.flash(plume, &text, false, 2.6);
    }
    match (applied + proposed, lang) {
        (0, Lang::Fr) => "Rien de nouveau à apprendre.".into(),
        (0, Lang::En) => "Nothing new to learn.".into(),
        (_, Lang::Fr) => format!("{applied} appris automatiquement, {proposed} à valider."),
        (_, Lang::En) => format!("{applied} learned automatically, {proposed} to confirm."),
    }
}

/// Asks Claude (Sonnet, through the subscription) for its proposals. Changes nothing.
fn ask(plume: &Arc<Plume>, history: &[HistoryEntry], settings: &Settings) -> Result<Parsed, String> {
    let mut corpus = String::new();
    for entry in history {
        let raw: String = entry.raw.chars().take(500).collect();
        let last = if entry.text == entry.raw { String::new() } else { format!(" | final : {}", entry.text.chars().take(500).collect::<String>()) };
        corpus += &format!("- [{}] brut : {raw}{last}\n", entry.app);
        if corpus.len() > 40_000 {
            break;
        }
    }
    let fixes: Vec<String> = settings.fixes.iter().map(|f| format!("{} → {}", f.from, f.to)).collect();
    let user = format!(
        "Vocabulaire actuel : {}\nCorrections actuelles : {}\nDictées récentes (texte brut de Whisper, puis le texte final s'il diffère) :\n{corpus}",
        settings.vocabulary.join(", "),
        fixes.join(" ; ")
    );
    let llm = ClaudeCodeLlm::for_review(plume.claude_work_dir());
    let reply = llm.complete(SYSTEM, &user, 4000).map_err(|e| e.to_string())?;
    review::parse(&reply).ok_or_else(|| "the reply could not be read".to_string())
}

/// The prompt is in French whatever the interface language: the keys of the JSON it asks for are the ones
/// `plume_core::review::parse` reads, and the model handles dictations in any language.
const SYSTEM: &str = "Tu améliores le dictionnaire personnel d'un outil de dictée vocale (Whisper). La personne dicte surtout des \
messages, des mails et des prompts pour des assistants d'IA, parfois dans plusieurs langues.
Repère dans les dictées les mots probablement mal transcrits par Whisper : noms propres, marques, produits, outils, jargon \
(exemple : « IQ 5.5 » pour « Haiku 5.5 », « Whisperflow » pour « Wispr Flow »). Repère aussi les noms propres qui reviennent et \
ne sont pas encore dans le vocabulaire.
Règles :
- chaque proposition s'appuie sur au moins une dictée, citée en exemple mot pour mot ;
- jamais de correction de grammaire, de style ou de ponctuation ; jamais un mot courant ;
- rien qui soit déjà dans le vocabulaire ou les corrections ;
- confiance « haute » seulement si l'erreur est évidente ; sinon « moyenne » ;
- si rien ne mérite d'être proposé, renvoie des listes vides.
Réponds uniquement en JSON, entre <json> et </json> :
{\"mots\": [{\"mot\": \"...\", \"raison\": \"...\", \"exemple\": \"...\", \"confiance\": \"haute|moyenne\"}],
 \"corrections\": [{\"entendu\": \"...\", \"ecrit\": \"...\", \"raison\": \"...\", \"exemple\": \"...\", \"confiance\": \"haute|moyenne\"}]}";

/// Accept, reject or undo one suggestion of the review.
pub fn act(plume: &Arc<Plume>, id: &str, action: &str) -> Result<(), String> {
    let suggestion = lock(&plume.review)
        .items
        .iter()
        .find(|s| plume_core::json::uuid_string(&s.id) == id)
        .cloned()
        .ok_or_else(|| "unknown suggestion".to_string())?;
    let from = suggestion.from.clone().unwrap_or_else(|| suggestion.to.clone());
    let status = match action {
        "accept" => {
            lock(&plume.settings).learn(&[WordFix::new(from, suggestion.to.clone(), None, None)], "revue");
            "appliquée"
        }
        "reject" => "refusée",
        "undo" => {
            lock(&plume.settings).unlearn(Some(&from), &suggestion.to);
            "annulée"
        }
        other => return Err(format!("unknown action {other}")),
    };
    if let Some(item) = lock(&plume.review).items.iter_mut().find(|s| s.id == suggestion.id) {
        item.status = status.to_string();
    }
    plume.save_review();
    plume.emit("settings_changed", plume.settings().to_json());
    Ok(())
}
