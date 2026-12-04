//! The language models Plume can ask to clean up a dictation. Three adapters behind one small interface:
//! Claude through the Claude Code CLI (the user's subscription, no API key), Claude through the API, and any
//! local server that speaks the OpenAI chat format (Ollama, LM Studio, llama-server).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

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
}

pub trait Llm: Send + Sync {
    fn complete(&self, system: &str, user: &str, max_tokens: usize) -> Result<String, LlmError>;
}

pub const HAIKU: &str = "claude-haiku-5-5";
pub const SONNET: &str = "claude-sonnet-5-5";

// ---------------------------------------------------------------------------------------------------------------
// Claude through the Claude Code CLI
// ---------------------------------------------------------------------------------------------------------------

/// `claude -p`: goes through the Claude subscription. About two seconds per call (the round trip, not the start of
/// the CLI). Run from a neutral folder, with no tools, no MCP servers and no session history.
pub struct ClaudeCodeLlm {
    pub model: String,
    pub effort: String,
    /// Thinking off: for dictation, where every second counts. The daily review thinks.
    pub no_thinking: bool,
    pub timeout: Duration,
    /// An empty folder to run the CLI from, so that it loads no project.
    pub work_dir: PathBuf,
}

impl ClaudeCodeLlm {
    /// The settings of a dictation clean-up: Haiku, low effort, no thinking (measured: 1.7 to 1.9 s).
    pub fn for_dictation(work_dir: impl Into<PathBuf>) -> Self {
        Self {
            model: HAIKU.into(),
            effort: "low".into(),
            no_thinking: true,
            timeout: Duration::from_secs(30),
            work_dir: work_dir.into(),
        }
    }

    /// The settings of the daily review: Sonnet, medium effort, thinking on, four minutes.
    pub fn for_review(work_dir: impl Into<PathBuf>) -> Self {
        Self {
            model: SONNET.into(),
            effort: "medium".into(),
            no_thinking: false,
            timeout: Duration::from_secs(240),
            work_dir: work_dir.into(),
        }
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

impl Llm for ClaudeCodeLlm {
    fn complete(&self, system: &str, user: &str, _max_tokens: usize) -> Result<String, LlmError> {
        let binary = claude_binary().ok_or_else(|| LlmError::Unavailable("Claude Code was not found on this machine".into()))?;
        let _ = std::fs::create_dir_all(&self.work_dir);
        let mut command = Command::new(binary);
        command
            // Streamed output: the answer arrives about two seconds before the CLI has finished closing.
            .args(["-p", "--model", &self.model, "--system-prompt", system, "--tools", "", "--strict-mcp-config"])
            .args(["--no-session-persistence", "--disable-slash-commands", "--output-format", "stream-json", "--verbose"])
            .args(["--effort", &self.effort, user])
            .current_dir(&self.work_dir)
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if self.no_thinking {
            // Haiku thinks by default: 500 to 900 tokens for a 60-word email, two to four seconds more.
            command.env("MAX_THINKING_TOKENS", "0");
        }
        let mut child = quiet(&mut command).spawn().map_err(|e| LlmError::Unavailable(format!("Claude Code could not start: {e}")))?;
        let stdout = child.stdout.take().ok_or_else(|| LlmError::Api("Claude Code: no output".into()))?;
        let child = Arc::new(Mutex::new(child));

        // Watchdog: a CLI that hangs must not hold a dictation forever.
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let watched = child.clone();
        let timeout = self.timeout;
        let watchdog = std::thread::spawn(move || {
            if done_rx.recv_timeout(timeout).is_err() {
                let _ = watched.lock().unwrap_or_else(|p| p.into_inner()).kill();
            }
        });

        let mut outcome: Option<Result<String, String>> = None;
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
            if event["type"] != "result" {
                continue;
            }
            let failed = event["is_error"] == true || event["subtype"] != "success";
            let text = event["result"].as_str().map(str::to_string);
            outcome = Some(if failed {
                Err(text.or_else(|| event["subtype"].as_str().map(str::to_string)).unwrap_or_else(|| "error".into()))
            } else {
                text.ok_or_else(|| "no text in the result".to_string())
            });
            break;
        }
        // The answer is here: no need to wait for the CLI to close.
        let _ = done_tx.send(());
        {
            let mut child = child.lock().unwrap_or_else(|p| p.into_inner());
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = watchdog.join();
        match outcome {
            Some(Ok(text)) => Ok(text),
            Some(Err(why)) => Err(LlmError::Api(format!("Claude Code: {why}"))),
            None => Err(LlmError::Api("Claude Code: no answer".into())),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Claude through the API
// ---------------------------------------------------------------------------------------------------------------

pub struct ClaudeApiLlm {
    pub key: String,
    pub model: String,
}

impl ClaudeApiLlm {
    pub fn new(key: impl Into<String>) -> Self {
        Self { key: key.into(), model: HAIKU.into() }
    }

    pub fn request_body(&self, system: &str, user: &str, max_tokens: usize) -> Value {
        json!({
            "model": self.model,
            "max_tokens": max_tokens,
            // Thinking off: a simple task where latency counts.
            "thinking": { "type": "disabled" },
            "output_config": { "effort": "low" },
            "system": system,
            "messages": [{ "role": "user", "content": user }],
        })
    }

    /// Reads a Messages API reply: the text blocks joined, or why there is none.
    pub fn read_reply(status: u16, reply: &Value) -> Result<String, LlmError> {
        if status != 200 {
            let message = reply["error"]["message"].as_str().unwrap_or("HTTP error");
            return Err(LlmError::Api(format!("Claude: {message}")));
        }
        if reply["stop_reason"] == "refusal" {
            return Err(LlmError::Refusal);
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
        let (status, reply) = post_json(
            "https://api.anthropic.com/v1/messages",
            &[("x-api-key", &self.key), ("anthropic-version", "2023-06-01")],
            &self.request_body(system, user, max_tokens),
            Duration::from_secs(25),
        )
        .map_err(|e| LlmError::Api(format!("Claude: {e}")))?;
        Self::read_reply(status, &reply)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Local server (OpenAI chat format)
// ---------------------------------------------------------------------------------------------------------------

pub struct LocalLlm {
    pub url: String,
    pub model: String,
}

impl LocalLlm {
    pub fn read_reply(status: u16, reply: &Value) -> Result<String, LlmError> {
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
        let (status, reply) = post_json(&self.url, &[], &body, Duration::from_secs(30))
            .map_err(|_| LlmError::Unavailable("local model: no answer".into()))?;
        Self::read_reply(status, &reply)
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
