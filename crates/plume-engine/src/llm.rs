//! The language models that can clean up a dictation: Claude through the Claude Code CLI (the subscription of the user, no
//! key), Claude through the API, and any local server that speaks the OpenAI chat format (Ollama, LM Studio).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use plume_core::lang::Lang;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LlmError {
    /// The engine cannot be used on this machine (CLI not installed, no API key, bad URL).
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Api(String),
    #[error("the model refused the request")]
    Refusal,
    #[error("the answer of the model is too long")]
    Cut,
    #[error("no engine is chosen")]
    NoEngine,
}

impl LlmError {
    /// What the person reads. The details come from elsewhere, in English.
    pub fn message(&self, lang: Lang) -> String {
        let (fr, en, why) = match self {
            LlmError::Unavailable(why) => ("moteur IA indisponible", "AI engine unavailable", Some(why)),
            LlmError::Api(why) => ("erreur de l'IA", "AI error", Some(why)),
            LlmError::Refusal => ("demande refusée par le modèle", "request refused by the model", None),
            LlmError::Cut => ("réponse trop longue", "answer too long", None),
            LlmError::NoEngine => ("choisis un moteur IA dans les réglages", "choose an AI engine in the settings", None),
        };
        let what = lang.pick(fr, en);
        why.map_or(what.into(), |why| format!("{what}, {why}"))
    }
}

pub trait Llm: Send + Sync {
    fn complete(&self, system: &str, user: &str, max_tokens: usize) -> Result<String, LlmError>;

    /// A question with this system prompt is about to come: does now what can be done before it is known.
    fn prepare(&self, _system: &str) {}
}

pub const HAIKU: &str = "claude-haiku-5-5";
pub const SONNET: &str = "claude-sonnet-5-6";

// Claude through the Claude Code CLI

/// `claude -p`, from a neutral folder, without tools, MCP servers or session history. Of the two and a half seconds of a
/// call, one and a half are the start of the CLI: `prepare` takes them out of the wait (`docs/benchmarks.md`).
pub struct ClaudeCodeLlm {
    model: &'static str,
    effort: &'static str,
    /// Thinking takes two to four seconds more: for the daily review, not for a dictation.
    thinks: bool,
    timeout: Duration,
    /// An empty folder to run the CLI from, so that it loads no project.
    work_dir: PathBuf,
    ready: Arc<Mutex<Option<ClaudeCode>>>,
}

/// The CLI, started and waiting for its question.
struct ClaudeCode {
    system: String,
    child: Child,
}

impl Drop for ClaudeCode {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ClaudeCodeLlm {
    /// Haiku, without thinking.
    pub fn for_dictation(work_dir: impl Into<PathBuf>) -> Self {
        Self { model: HAIKU, effort: "low", thinks: false, timeout: Duration::from_secs(30), work_dir: work_dir.into(), ready: Arc::default() }
    }

    /// Sonnet, which thinks.
    pub fn for_review(work_dir: impl Into<PathBuf>) -> Self {
        Self { model: SONNET, effort: "medium", thinks: true, timeout: Duration::from_secs(240), work_dir: work_dir.into(), ready: Arc::default() }
    }

    fn start(&self, system: &str) -> Result<ClaudeCode, LlmError> {
        let binary = claude_binary().ok_or_else(|| LlmError::Unavailable("Claude Code was not found on this machine".into()))?;
        let _ = std::fs::create_dir_all(&self.work_dir);
        let mut command = Command::new(binary);
        command
            .args(["-p", "--model", self.model, "--effort", self.effort, "--system-prompt", system, "--tools", "", "--strict-mcp-config"])
            .args(["--no-session-persistence", "--disable-slash-commands"])
            .args(["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
            .current_dir(&self.work_dir)
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if !self.thinks {
            command.env("MAX_THINKING_TOKENS", "0");
        }
        let child = quiet(&mut command).spawn().map_err(|error| LlmError::Unavailable(format!("Claude Code could not start: {error}")))?;
        Ok(ClaudeCode { system: system.into(), child })
    }
}

impl ClaudeCode {
    fn ask(mut self, question: &str, timeout: Duration) -> Result<String, LlmError> {
        let lost = || LlmError::Api("Claude Code: no answer".into());
        let (Some(mut stdin), Some(stdout)) = (self.child.stdin.take(), self.child.stdout.take()) else { return Err(lost()) };
        let message = json!({ "type": "user", "message": { "role": "user", "content": question } });
        writeln!(stdin, "{message}").map_err(|_| lost())?;
        let (answer, answers) = mpsc::channel();
        std::thread::spawn(move || {
            let events = BufReader::new(stdout).lines().map_while(Result::ok).filter_map(|line| serde_json::from_str::<Value>(&line).ok());
            if let Some(result) = events.into_iter().find(|event| event["type"] == "result") {
                let _ = answer.send(result);
            }
        });
        // The CLI is closed on return: its answer comes well before it is done.
        let result = answers.recv_timeout(timeout).map_err(|_| lost())?;
        match (result["result"].as_str(), result["is_error"] == true || result["subtype"] != "success") {
            (Some(text), false) => Ok(text.into()),
            (text, _) => Err(LlmError::Api(format!("Claude Code: {}", text.or(result["subtype"].as_str()).unwrap_or("error")))),
        }
    }
}

impl Llm for ClaudeCodeLlm {
    fn complete(&self, system: &str, user: &str, _max_tokens: usize) -> Result<String, LlmError> {
        let ready = lock(&self.ready).take().filter(|ready| ready.system == system);
        let claude = ready.map_or_else(|| self.start(system), Ok)?;
        claude.ask(user, self.timeout)
    }

    fn prepare(&self, system: &str) {
        const KEPT_FOR: Duration = Duration::from_secs(90);
        if lock(&self.ready).as_ref().is_some_and(|ready| ready.system == system) {
            return;
        }
        let Ok(claude) = self.start(system) else { return };
        let id = claude.child.id();
        *lock(&self.ready) = Some(claude);
        // The question may never come.
        let slot = self.ready.clone();
        std::thread::spawn(move || {
            std::thread::sleep(KEPT_FOR);
            lock(&slot).take_if(|ready| ready.child.id() == id);
        });
    }
}

/// Where the Claude Code CLI is, if it is installed. Looked up once.
pub fn claude_binary() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(find_claude).as_deref()
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

fn find_claude() -> Option<PathBuf> {
    let home = home();
    let candidates: Vec<PathBuf> = if cfg!(windows) {
        vec![home.join(".local").join("bin").join("claude.exe"), home.join(".claude").join("local").join("claude.exe")]
    } else {
        vec![
            home.join(".local/bin/claude"),
            home.join(".claude/local/claude"),
            PathBuf::from("/opt/homebrew/bin/claude"),
            PathBuf::from("/usr/local/bin/claude"),
            home.join(".npm-global/bin/claude"),
        ]
    };
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // An app started from the Finder or the Start menu does not see the user's PATH: ask a login shell.
    let output = if cfg!(windows) {
        quiet(Command::new("where").arg("claude")).output().ok()?
    } else {
        Command::new("/bin/zsh").args(["-lc", "command -v claude"]).stderr(Stdio::null()).output().ok()?
    };
    let listing = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = listing.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if cfg!(windows) {
        // `where` lists every match: prefer the real executable over the npm shim (a .cmd cannot take our arguments).
        lines.retain(|l| l.to_lowercase().ends_with(".exe"));
        lines.first().map(PathBuf::from).filter(|p| p.is_file())
    } else {
        lines.last().map(PathBuf::from).filter(|p| p.is_file())
    }
}

/// On Windows, a console program started from a window app opens a console window: ask for none.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

// Claude through the API

pub struct ClaudeApiLlm {
    pub key: String,
}

impl ClaudeApiLlm {
    /// The text blocks of a reply, or why there is none.
    fn read_reply(status: u16, reply: &Value) -> Result<String, LlmError> {
        if status != 200 {
            let message = reply["error"]["message"].as_str().unwrap_or("HTTP error");
            return Err(LlmError::Api(format!("Claude: {message}")));
        }
        if reply["stop_reason"] == "refusal" {
            return Err(LlmError::Refusal);
        }
        if reply["stop_reason"] == "max_tokens" {
            return Err(LlmError::Cut);
        }
        let text: String = reply["content"]
            .as_array()
            .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect())
            .unwrap_or_default();
        Ok(text)
    }
}

fn post_json(url: &str, headers: &[(&str, &str)], body: &Value, timeout: Duration) -> Result<(u16, Value), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // The body of an error reply says why: read it instead of failing on the status.
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = agent.post(url).header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request.send_json(body).map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let reply = response.body_mut().read_json::<Value>().unwrap_or(Value::Null);
    Ok((status, reply))
}

impl Llm for ClaudeApiLlm {
    fn complete(&self, system: &str, user: &str, max_tokens: usize) -> Result<String, LlmError> {
        let body = json!({
            "model": HAIKU,
            "max_tokens": max_tokens,
            // A simple task, where every second counts.
            "thinking": { "type": "disabled" },
            "output_config": { "effort": "low" },
            "system": system,
            "messages": [{ "role": "user", "content": user }],
        });
        let headers = [("x-api-key", self.key.as_str()), ("anthropic-version", "2023-06-01")];
        let (status, reply) = post_json("https://api.anthropic.com/v1/messages", &headers, &body, patience(max_tokens))
            .map_err(|error| LlmError::Api(format!("Claude: {error}")))?;
        Self::read_reply(status, &reply)
    }
}

/// The command mode can ask for a long text. A dictation waits less: the next ones wait behind it.
fn patience(max_tokens: usize) -> Duration {
    Duration::from_secs(if max_tokens > 4096 { 60 } else { 25 })
}

// Local server

pub struct LocalLlm {
    pub url: String,
    pub model: String,
}

impl LocalLlm {
    fn read_reply(status: u16, reply: &Value) -> Result<String, LlmError> {
        if reply["choices"][0]["finish_reason"] == "length" {
            return Err(LlmError::Cut);
        }
        let content = reply["choices"][0]["message"]["content"].as_str();
        match (status, content) {
            (200, Some(content)) => Ok(strip_thinking(content)),
            _ => Err(LlmError::Unavailable("local model: no answer".into())),
        }
    }
}

/// Reasoning models write their thoughts between `<think>` tags: not part of the answer.
fn strip_thinking(content: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

impl Llm for LocalLlm {
    fn complete(&self, system: &str, user: &str, max_tokens: usize) -> Result<String, LlmError> {
        if !(self.url.starts_with("http://") || self.url.starts_with("https://")) {
            return Err(LlmError::Unavailable("the URL of the local model is not valid".into()));
        }
        let body = json!({
            "model": self.model,
            "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
            "temperature": 0,
            "max_tokens": max_tokens,
            "stream": false,
        });
        let (status, reply) = post_json(&self.url, &[], &body, patience(max_tokens))
            .map_err(|_| LlmError::Unavailable("local model: no answer".into()))?;
        Self::read_reply(status, &reply)
    }

    /// The server loads its model and reads the prompt, which it then remembers.
    fn prepare(&self, system: &str) {
        let (llm, system) = (LocalLlm { url: self.url.clone(), model: self.model.clone() }, system.to_string());
        std::thread::spawn(move || llm.complete(&system, "", 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_reply_joins_text_blocks() {
        let reply = json!({ "content": [{ "type": "thinking", "thinking": "…" }, { "type": "text", "text": "Bon" }, { "type": "text", "text": "jour" }] });
        assert_eq!(ClaudeApiLlm::read_reply(200, &reply), Ok("Bonjour".into()));
    }

    #[test]
    fn api_errors_and_refusals() {
        let error = json!({ "error": { "message": "invalid x-api-key" } });
        assert_eq!(ClaudeApiLlm::read_reply(401, &error), Err(LlmError::Api("Claude: invalid x-api-key".into())));
        assert_eq!(ClaudeApiLlm::read_reply(200, &json!({ "stop_reason": "refusal", "content": [] })), Err(LlmError::Refusal));
        assert_eq!(ClaudeApiLlm::read_reply(200, &json!({ "stop_reason": "max_tokens", "content": [] })), Err(LlmError::Cut));
        assert_eq!(LocalLlm::read_reply(200, &json!({ "choices": [{ "finish_reason": "length" }] })), Err(LlmError::Cut));
        assert_eq!(ClaudeApiLlm::read_reply(500, &Value::Null), Err(LlmError::Api("Claude: HTTP error".into())));
    }

    #[test]
    fn local_reply_drops_thinking() {
        let reply = json!({ "choices": [{ "message": { "content": "<think>hmm</think>Salut <think>encore</think>Marc" } }] });
        assert_eq!(LocalLlm::read_reply(200, &reply), Ok("Salut Marc".into()));
        assert!(LocalLlm::read_reply(200, &json!({})).is_err());
        assert_eq!(strip_thinking("a<think>never closed"), "a");
    }

    #[test]
    fn local_url_must_be_http() {
        let llm = LocalLlm { url: "ftp://nope".into(), model: "local".into() };
        assert!(matches!(llm.complete("s", "u", 10), Err(LlmError::Unavailable(_))));
    }
}
