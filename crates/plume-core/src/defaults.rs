//! What the settings start with.

use uuid::Uuid;

use crate::settings::{AppRule, Style, WordFix};

/// Goes up when words are added below: they then join the dictionaries that already exist.
pub const VERSION: u32 = 3;

/// Names that come up in dictations and are easy to mishear.
pub fn vocabulary() -> Vec<String> {
    [
        "Claude", "Claude Code", "ChatGPT", "OpenAI", "Anthropic", "GitHub", "VS Code", "WhatsApp", "Figma", "Google", "YouTube", "Instagram", "TikTok",
        "LinkedIn", "Shopify", "Vercel", "Next.js", "TypeScript",
    ]
    .map(String::from)
    .to_vec()
}

pub fn fixes() -> Vec<WordFix> {
    [("Cloud Code", "Claude Code"), ("Chat GPT", "ChatGPT"), ("Open AI", "OpenAI"), ("Git Hub", "GitHub"), ("Whats App", "WhatsApp")]
        .map(|(from, to)| WordFix::new(from, to))
        .to_vec()
}

/// The style of common apps.
pub fn app_rules() -> Vec<AppRule> {
    use Style::{Chat, Code, Email};
    #[cfg(target_os = "windows")]
    const APPS: &[(&str, &str, Style)] = &[
        ("code.exe", "Visual Studio Code", Code),
        ("cursor.exe", "Cursor", Code),
        ("antigravity.exe", "Antigravity", Code),
        ("windowsterminal.exe", "Windows Terminal", Code),
        ("powershell.exe", "PowerShell", Code),
        ("pwsh.exe", "PowerShell 7", Code),
        ("cmd.exe", "Command Prompt", Code),
        ("warp.exe", "Warp", Code),
        ("claude.exe", "Claude", Code),
        ("chatgpt.exe", "ChatGPT", Code),
        ("codex.exe", "Codex", Code),
        ("whatsapp.exe", "WhatsApp", Chat),
        ("slack.exe", "Slack", Chat),
        ("telegram.exe", "Telegram", Chat),
        ("discord.exe", "Discord", Chat),
        ("weixin.exe", "WeChat", Chat),
        ("ms-teams.exe", "Microsoft Teams", Chat),
        ("outlook.exe", "Outlook", Email),
        ("olk.exe", "Outlook (new)", Email),
        ("thunderbird.exe", "Thunderbird", Email),
    ];
    #[cfg(not(target_os = "windows"))]
    const APPS: &[(&str, &str, Style)] = &[
        ("com.microsoft.VSCode", "Visual Studio Code", Code),
        ("com.todesktop.230313mzl4w4u92", "Cursor", Code),
        ("com.google.antigravity", "Antigravity", Code),
        ("com.apple.Terminal", "Terminal", Code),
        ("com.googlecode.iterm2", "iTerm", Code),
        ("com.mitchellh.ghostty", "Ghostty", Code),
        ("dev.warp.Warp-Stable", "Warp", Code),
        ("com.anthropic.claudefordesktop", "Claude", Code),
        ("com.openai.chat", "ChatGPT", Code),
        ("com.openai.codex", "Codex", Code),
        ("net.whatsapp.WhatsApp", "WhatsApp", Chat),
        ("com.apple.MobileSMS", "Messages", Chat),
        ("com.tinyspeck.slackmacgap", "Slack", Chat),
        ("ru.keepcoder.Telegram", "Telegram", Chat),
        ("com.hnc.Discord", "Discord", Chat),
        ("com.tencent.xinWeChat", "WeChat", Chat),
        ("com.apple.mail", "Mail", Email),
        ("com.microsoft.Outlook", "Outlook", Email),
        ("com.readdle.smartemail-Mac", "Spark", Email),
    ];
    APPS.iter().map(|(id, name, style)| AppRule { id: Uuid::new_v4(), bundle_id: (*id).into(), name: (*name).into(), style: *style }).collect()
}

/// In a browser, the style comes from the title of the window.
#[cfg(target_os = "windows")]
pub const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "arc.exe", "vivaldi.exe", "comet.exe"];
#[cfg(not(target_os = "windows"))]
pub const BROWSERS: &[&str] = &[
    "com.google.Chrome",
    "com.apple.Safari",
    "company.thebrowser.Browser",
    "org.mozilla.firefox",
    "com.brave.Browser",
    "com.microsoft.edgemac",
    "ai.perplexity.comet",
    "com.operasoftware.Opera",
];

/// Words of a browser's title, and the style they mean. The first one found wins.
pub const TITLES: &[(&str, Style)] = &[
    ("gmail", Style::Email),
    ("outlook", Style::Email),
    ("mail", Style::Email),
    ("whatsapp", Style::Chat),
    ("messenger", Style::Chat),
    ("slack", Style::Chat),
    ("discord", Style::Chat),
    ("telegram", Style::Chat),
    ("claude", Style::Code),
    ("chatgpt", Style::Code),
    ("github", Style::Code),
    ("gemini", Style::Code),
    ("perplexity", Style::Code),
];
