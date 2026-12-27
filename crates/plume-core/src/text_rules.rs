//! The local rules, applied at once to every dictation, with or without AI.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::re::{self, Regex};
use crate::settings::{Snippet, WordFix};
use crate::unicode as u;

/// Subtitles Whisper has read too many of, and writes on noise.
static HALLUCINATIONS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"sous-titr(?:es|age|é)[^\n]{0,80}(?:amara|radio-canada|st' ?501|soci[ée]t[ée]|communaut[ée])[^\n]*",
        r"merci d'avoir regard[ée] (?:cette|la) vid[ée]o[ .!]*",
        r"thanks? (?:you )?for watching[ .!]*",
        r"abonnez-vous[^.\n]{0,40}cha[iî]ne[ .!]*",
        r"subtitles by[^\n]{0,40}amara\.org[^\n]*",
    ]
    .map(re::rule)
    .to_vec()
});

pub fn remove_hallucinations(text: &str) -> String {
    HALLUCINATIONS.iter().fold(text.to_string(), |text, rule| re::replace(rule, &text, ""))
}

static FILLER: LazyLock<Regex> =
    LazyLock::new(|| re::rule(r"(?<![\p{L}\p{N}])(?:euh+m?|heu+|euhm|ehm+|hum+|hmm+|uh+m?|um+|erm)(?![\p{L}\p{N}])[,.…]*\s*"));

pub fn remove_fillers(text: &str) -> String {
    if FILLER.is_match(text).unwrap_or(false) {
        capitalize_sentences(&tidy(&re::replace(&FILLER, text, "")))
    } else {
        text.to_string()
    }
}

/// A trigger without a letter or a digit would be found everywhere.
fn says_something(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
}

/// Writes the words of the dictionary's corrections.
pub fn apply_fixes(text: &str, fixes: &[WordFix]) -> String {
    // A rule takes a while to prepare, a dictionary holds hundreds of them, and few concern this text.
    let concerns = |fix: &WordFix, text: &str| {
        let (from, text) = (fix.from.to_lowercase(), text.to_lowercase());
        says_something(&from) && from.split(|c: char| !c.is_alphanumeric()).all(|word| text.contains(word))
    };
    fixes.iter().fold(text.to_string(), |text, fix| if !concerns(fix, &text) { text } else { re::replace(&re::words(fix.from.trim(), r"[\s-]+", re::literal), &text, &fix.to) })
}

static SPOKEN: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"[ \t]*\b(?:nouveau paragraphe|new paragraph)\b[.,:]?[ \t]*", "\n\n"),
        // "à la ligne 12" speaks of a line.
        (r"[ \t]*\b(?:(?:à|a) la ligne|nouvelle ligne|new line)\b(?![ \t]*\d)[.,:]?[ \t]*", "\n"),
    ]
    .map(|(pattern, with)| (re::rule(pattern), with))
    .to_vec()
});

pub fn apply_spoken_commands(text: &str) -> String {
    capitalize_sentences(&SPOKEN.iter().fold(text.to_string(), |text, (rule, with)| re::replace(rule, &text, with)))
}

// ── Voice shortcuts ──────────────────────────────────────────────────────────────────────────────────────────

/// Puts a marker ⟦n⟧ in place of each shortcut, which the AI must leave alone. Returns the texts behind the markers.
pub fn mask_snippets(text: &str, snippets: &[Snippet]) -> (String, BTreeMap<String, String>) {
    let mut text = text.to_string();
    let mut behind = BTreeMap::new();
    for snippet in snippets.iter().filter(|snippet| says_something(&snippet.trigger)) {
        let trigger = re::words(&snippet.trigger.to_lowercase(), r"[\s,.;:'’-]+", with_any_accent);
        let mut from = 0;
        while let Ok(Some(found)) = trigger.find_from_pos(&text, from) {
            from = found.end();
            if text[..found.start()].ends_with('⟦') {
                continue; // the number of another marker
            }
            let end = found.end() + usize::from(text[found.end()..].starts_with(['.', '!']));
            let marker = format!("⟦{}⟧", behind.len() + 1);
            from = found.start() + marker.len();
            text.replace_range(found.start()..end, &marker);
            behind.insert(marker, snippet.text.clone());
        }
    }
    (text, behind)
}

pub fn unmask_snippets(text: &str, behind: &BTreeMap<String, String>) -> String {
    behind.iter().fold(text.to_string(), |text, (marker, snippet)| text.replace(marker, snippet))
}

fn with_any_accent(letter: char) -> String {
    let plain = u::fold_diacritics(letter.encode_utf8(&mut [0; 4]));
    match plain.as_str() {
        "a" => "[aàâä]".into(),
        "e" => "[eéèêë]".into(),
        "i" => "[iîï]".into(),
        "o" => "[oôö]".into(),
        "u" => "[uùûü]".into(),
        "c" => "[cç]".into(),
        "y" => "[yÿ]".into(),
        _ => re::literal(letter),
    }
}

// ── Does the dictation need the AI? ──────────────────────────────────────────────────────────────────────────

/// Signs that the person corrects themselves, or hesitates.
static AI_CUES: LazyLock<Regex> = LazyLock::new(|| {
    re::rule(r"(?<![\p{L}])(non,? pardon|pardon|je veux dire|plutôt|attends|non non|je reprends|je recommence|correction|i mean|actually|sorry|wait|premièrement|deuxièmement|firstly|secondly|ben|bah|bref|scratch that|let me rephrase|or rather)(?![\p{L}])")
});

/// A text without any of these signs is clean enough, and written at once.
pub fn needs_ai(text: &str) -> bool {
    AI_CUES.is_match(text).unwrap_or(false) || repeats_a_word(text) || words(text).len() > 90
}

fn repeats_a_word(text: &str) -> bool {
    let words: Vec<String> = text.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    words.windows(2).any(|pair| {
        let is_word = pair[0].chars().count() >= 2 && pair[0].chars().all(char::is_alphabetic);
        is_word && pair[1].trim_end_matches(|c: char| !c.is_alphabetic()) == pair[0]
    })
}

// ── Lists ────────────────────────────────────────────────────────────────────────────────────────────────────

static ORDINALS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    ["premièrement|firstly", "deuxièmement|secondly", "troisièmement|thirdly", "quatrièmement|fourthly", "cinquièmement|fifthly", "sixièmement|sixthly"]
        .map(|words| re::rule(&format!(r"(?<!\p{{L}})(?:{words})(?!\p{{L}})")))
        .to_vec()
});

/// "Three things: firstly milk, secondly eggs and thirdly bread." becomes a numbered list.
pub fn format_lists(text: &str) -> String {
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for ordinal in ORDINALS.iter() {
        let from = marks.last().map_or(0, |(_, end)| *end);
        let Ok(Some(found)) = ordinal.find_from_pos(text, from) else { break };
        marks.push((found.start(), found.end()));
    }
    if marks.len() < 2 {
        return normalize_list_lines(text);
    }
    let ends = marks.iter().skip(1).map(|(start, _)| *start).chain([text.len()]);
    let mut items: Vec<&str> = marks.iter().zip(ends).map(|((_, start), end)| &text[*start..end]).collect();
    // The last item stops at the end of its sentence. What follows is not in the list.
    let last = items.pop().unwrap_or_default();
    let stop = last.match_indices(['.', '!', '?']).map(|(at, _)| at).find(|at| last[at + 1..].starts_with(char::is_whitespace));
    let (last, after) = stop.map_or((last, ""), |at| (&last[..at], last[at + 1..].trim()));
    items.push(last);
    let items: Vec<String> = items.into_iter().map(clean_item).collect();
    if items.iter().any(String::is_empty) {
        return text.to_string();
    }
    let mut out = clean_item(&text[..marks[0].0]);
    if !out.is_empty() {
        out.push_str(if out.ends_with(':') { "\n" } else { " :\n" });
    }
    out += &items.iter().enumerate().map(|(i, item)| format!("{}. {item}", i + 1)).collect::<Vec<_>>().join("\n");
    if !after.is_empty() {
        out += &format!("\n\n{after}");
    }
    normalize_list_lines(&out)
}

fn clean_item(item: &str) -> String {
    let edges = |c: char| " ,;:.\n\t".contains(c);
    let item = item.trim_matches(edges);
    let lower = item.to_lowercase();
    let item = if lower.ends_with(" et") { &item[..item.len() - 3] } else if lower.ends_with(" and") { &item[..item.len() - 4] } else { item };
    u::capitalize_first(item.trim_matches(edges))
}

static LIST_LINE: LazyLock<Regex> = LazyLock::new(|| re::rule(r"^(?:\d+\.|-)\s+"));

/// The same look for every list, from the rule above or from the AI: a capital first, no stop at the end.
pub fn normalize_list_lines(text: &str) -> String {
    let line = |line: &str| match LIST_LINE.find(line) {
        Ok(Some(mark)) => {
            let item = line[mark.end()..].trim_end_matches(|c: char| ".;,".contains(c) || c.is_whitespace());
            mark.as_str().to_string() + &u::capitalize_first(item)
        }
        _ => line.to_string(),
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

// ── Layout ───────────────────────────────────────────────────────────────────────────────────────────────────

static TIDY: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"[ \t]{2,}", " "),
        (r"[ \t]+(?=[,.])", ""),
        (r"([,.])(?=\1)", ""),
        (r",\s*(?=[.!?])", ""),
        (r"^\s*[,.;]\s*", ""),
        (r"\n[ \t]+", "\n"),
        (r"[ \t]+\n", "\n"),
        (r"\n{3,}", "\n\n"),
    ]
    .map(|(pattern, with)| (re::rule(pattern), with))
    .to_vec()
});

/// Spaces, punctuation said twice, empty lines. A line break asked for at the end stays.
pub fn tidy(text: &str) -> String {
    TIDY.iter().fold(text.to_string(), |text, (rule, with)| re::replace(rule, &text, with)).trim_matches([' ', '\t']).to_string()
}

/// A capital at the start of the text, of a line, and of each sentence.
pub fn capitalize_sentences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut starts = true;
    // A stop only ends a sentence when a space follows: not in "example.com".
    let mut stopped = false;
    for c in text.chars() {
        match c {
            '\n' => (starts, stopped) = (true, false),
            '.' | '!' | '?' => (starts, stopped) = (false, true),
            c if c.is_whitespace() => (starts, stopped) = (starts || stopped, false),
            '-' | '«' | '"' | '*' => {}
            c => {
                if starts && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    starts = false;
                    continue;
                }
                (starts, stopped) = (false, false);
            }
        }
        out.push(c);
    }
    out
}

/// Joins the chunks of a long dictation.
pub fn join_chunks<S: AsRef<str>>(chunks: &[S]) -> String {
    let mut out = String::new();
    for chunk in chunks.iter().map(|chunk| chunk.as_ref().trim_matches([' ', '\t'])).filter(|chunk| !chunk.is_empty()) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push(' ');
        }
        out.push_str(chunk);
    }
    out.trim().to_string()
}

/// The same for the recording of a talk: a new paragraph where a sentence ends with a chunk.
pub fn paragraphs<S: AsRef<str>>(chunks: &[S]) -> String {
    let mut out = String::new();
    for chunk in chunks.iter().map(|chunk| chunk.as_ref().trim()).filter(|chunk| !chunk.is_empty()) {
        if !out.is_empty() {
            out.push_str(if out.ends_with(['.', '!', '?', '…']) { "\n\n" } else { " " });
        }
        out.push_str(chunk);
    }
    out
}

/// The words of a text, in lower case and without accents.
pub fn words(text: &str) -> Vec<String> {
    let plain = u::fold_diacritics(&text.to_lowercase());
    plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Whether a space is needed between what is before the cursor and the text about to be written.
pub fn needs_space(previous: char, text: &str) -> bool {
    let Some(first) = text.chars().next() else { return false };
    if previous.is_whitespace() || "([{«\"'’/-@".contains(previous) {
        return false;
    }
    if ".,;:!?)]}»…".contains(first) || first == '\n' || first == '\r' {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn odd_triggers_do_no_harm() {
        let snippet = |trigger: &str, text: &str| Snippet { id: Uuid::new_v4(), trigger: trigger.into(), text: text.into() };
        let snippets = [snippet("-", "tiret"), snippet("adresse", "12 rue"), snippet("1", "UN")];
        let (masked, behind) = mask_snippets("mon adresse, le 1 mai", &snippets);
        assert_eq!(unmask_snippets(&masked, &behind), "mon 12 rue, le UN mai");
        assert_eq!(apply_fixes("bonjour, il y a", &[WordFix::new("-", "non")]), "bonjour, il y a");
    }

    #[test]
    fn chunks_are_joined_as_a_text_or_as_paragraphs() {
        let chunks = ["Bonjour à tous.", "", "On commence par", "le budget. ", "Des questions ?"];
        assert_eq!(join_chunks(&chunks), "Bonjour à tous. On commence par le budget. Des questions ?");
        assert_eq!(paragraphs(&chunks), "Bonjour à tous.\n\nOn commence par le budget.\n\nDes questions ?");
    }

    #[test]
    fn hesitations_go() {
        for (said, written) in [
            ("Euh, tu peux venir ?", "Tu peux venir ?"),
            ("Je pense, heu, que oui.", "Je pense, que oui."),
            ("Uhm, can you come?", "Can you come?"),
            ("I think, um, yes.", "I think, yes."),
            ("C'est noté. Ehm... Bah ça dépend.", "C'est noté. Bah ça dépend."),
            ("Le muhmm reste", "Le muhmm reste"),
        ] {
            assert_eq!(remove_fillers(said), written);
        }
    }

    #[test]
    fn corrections_replace_whole_words() {
        let fixes = [WordFix::new("Meta ADS", "Meta Ads"), WordFix::new("Contosos", "Contoso"), WordFix::new(" ", "x")];
        assert_eq!(apply_fixes("la campagne meta-ads de contosos", &fixes), "la campagne Meta Ads de Contoso");
        assert_eq!(apply_fixes("les Contososiens", &fixes), "les Contososiens");
        assert_eq!(apply_fixes("coûte 5 $1", &[WordFix::new("coûte", "$1")]), "$1 5 $1");
    }

    #[test]
    fn spoken_commands_break_lines() {
        for (said, written) in [
            ("Bonjour Nina, à la ligne. Ça va ?", "Bonjour Nina,\nÇa va ?"),
            ("Regarde à la ligne 12 du fichier.", "Regarde à la ligne 12 du fichier."),
            ("Fin. Nouveau paragraphe. Suite", "Fin.\n\nSuite"),
            ("Hi Sam, new line. How are you?", "Hi Sam,\nHow are you?"),
            ("Look at new line 12 of the file.", "Look at new line 12 of the file."),
        ] {
            assert_eq!(apply_spoken_commands(said), written);
        }
        assert_eq!(join_chunks(&["Bonjour.", " ", &tidy("Ça va ?\n"), "Oui."]), "Bonjour. Ça va ?\nOui.");
        assert_eq!(capitalize_sentences("va sur contoso.fr. merci"), "Va sur contoso.fr. Merci");
    }

    #[test]
    fn a_voice_shortcut_is_masked_then_written() {
        let snippet = |trigger: &str, text: &str| Snippet { id: Uuid::new_v4(), trigger: trigger.into(), text: text.into() };
        let (masked, behind) = mask_snippets("Envoie-le à Mon Adresse Mail. Merci", &[snippet("mon adresse mail", "a@b.c"), snippet("", "vide")]);
        assert_eq!(masked, "Envoie-le à ⟦1⟧ Merci");
        assert_eq!(unmask_snippets(&masked, &behind), "Envoie-le à a@b.c Merci");
        assert_eq!(mask_snippets("ma societe", &[snippet("Ma société", "x")]).0, "⟦1⟧");
    }

    #[test]
    fn what_needs_the_ai() {
        for text in ["tu peux m'envoyer le devis demain, non pardon, lundi", "je je pense que oui", "send it tomorrow, scratch that, on Monday", "c'est très, très."] {
            assert!(needs_ai(text), "{text}");
        }
        for text in ["Salut Nina, tu passes à quelle heure ce soir ?", "Ça marche, à demain.", "See you tomorrow at noon.", "Je préfère rather que non."] {
            assert!(!needs_ai(text), "{text}");
        }
        assert!(needs_ai(&"mot autre ".repeat(50)));
    }

    #[test]
    fn an_enumeration_becomes_a_list() {
        for (said, written) in [
            ("Il faut trois choses : premièrement les photos, deuxièmement le budget et troisièmement le suivi.", "Il faut trois choses :\n1. Les photos\n2. Le budget\n3. Le suivi"),
            ("Courses : premièrement du lait, deuxièmement du pain. Merci", "Courses :\n1. Du lait\n2. Du pain\n\nMerci"),
            ("Three things: firstly the photos and secondly the budget.", "Three things :\n1. The photos\n2. The budget"),
            ("Premièrement oui. Ensuite non.", "Premièrement oui. Ensuite non."),
            ("Trois choses :\n1. du lait.\n2. des œufs ;\n- le pain,", "Trois choses :\n1. Du lait\n2. Des œufs\n- Le pain"),
        ] {
            assert_eq!(format_lists(said), written);
        }
    }

    #[test]
    fn invented_subtitles_go() {
        for text in ["Sous-titres réalisés par la communauté d'Amara.org", "Subtitles by the Amara.org community", "Merci d'avoir regardé cette vidéo !"] {
            assert_eq!(remove_hallucinations(text), "", "{text}");
        }
        for text in ["Merci pour ton retour.", "Subtitles by Alice, thanks."] {
            assert_eq!(remove_hallucinations(text), text);
        }
    }

    #[test]
    fn space_before_the_text() {
        assert!(needs_space('a', "bonjour"));
        assert!(needs_space('.', "Bonjour"));
        assert!(!needs_space(' ', "bonjour"));
        assert!(!needs_space('(', "bonjour"));
        assert!(!needs_space('a', ", puis"));
        assert!(!needs_space('a', "\nligne"));
        assert!(!needs_space('a', ""));
        assert!(!needs_space('’', "est"));
    }
}
