//! The Swift app's self-test (`SelfTest.swift`, 250 checks), ported suite by suite with its labels translated.
//! Names of people and companies of the original were replaced by neutral ones with the same shape.

mod common;

use std::collections::{HashMap, HashSet};
use std::fs;

use common::{read_wav16, tallinn, temp_dir, Checks};
use plume_core::chunker;
use plume_core::cleaner;
use plume_core::date::{Calendar, Timestamp};
use plume_core::dictation_policy;
use plume_core::formats::{self, NBSP};
use plume_core::guard;
use plume_core::history::{HistoryEntry, HistoryJournal as J, HistoryLayout, HistoryQuery, HistoryStore, Kind, Record};
use plume_core::hotkey::{Action, Event, HotkeyMachine, Key, Output};
use plume_core::learner::{self, RetouchTracker, Step};
use plume_core::log::Log;
use plume_core::persistence::Persistence;
use plume_core::review::{self, ParsedFix, ParsedWord};
use plume_core::settings::{Appearance, Engine, Settings, SettingsStore, Snippet, Style, Tone, WordFix};
use plume_core::spoken_language;
use plume_core::stats::LifetimeStats;
use plume_core::text_rules as tr;
use plume_core::vocabulary_rank;
use plume_core::wav;
use plume_core::whisper_state::WhisperState;
use plume_core::{Lang, Os};

fn fix(from: &str, to: &str) -> WordFix {
    WordFix::new(from, to, None, None)
}

#[test]
fn text_rules() {
    let mut c = Checks::new("Text rules");
    c.equal(tr::remove_fillers("Euh, tu peux venir ?"), "Tu peux venir ?".into(), "hesitation at the start of a sentence");
    c.equal(tr::remove_fillers("Je pense, heu, que oui."), "Je pense, que oui.".into(), "hesitation in the middle");
    let fixes = [fix("Meta ADS", "Meta Ads"), fix("Contosos", "Contoso")];
    c.equal(
        tr::apply_fixes("la campagne meta-ads de contosos", &fixes),
        "la campagne Meta Ads de Contoso".into(),
        "corrections, case and hyphens",
    );
    c.equal(tr::apply_fixes("les Contososiens", &fixes), "les Contososiens".into(), "no correction inside a word");
    c.equal(tr::apply_spoken_commands("Bonjour Zoé, à la ligne. Ça va ?"), "Bonjour Zoé,\nÇa va ?".into(), "« à la ligne »");
    c.equal(
        tr::apply_spoken_commands("Regarde à la ligne 12 du fichier."),
        "Regarde à la ligne 12 du fichier.".into(),
        "« la ligne 12 » stays text",
    );
    c.equal(tr::apply_spoken_commands("Fin. Nouveau paragraphe. Suite"), "Fin.\n\nSuite".into(), "« nouveau paragraphe »");
    c.equal(tr::capitalize_sentences("va sur contoso.fr. merci"), "Va sur contoso.fr. Merci".into(), "capitals without breaking addresses");
    let (masked, map) = tr::mask_snippets("Envoie-le à Mon Adresse Mail.", &[Snippet::new("mon adresse mail", "a@b.c")]);
    c.equal(masked.as_str(), "Envoie-le à ⟦1⟧", "voice shortcut masked");
    c.equal(tr::unmask_snippets(&masked, &map), "Envoie-le à a@b.c".into(), "voice shortcut replaced");
    c.equal(
        tr::format_lists("Il faut trois choses : premièrement les photos, deuxièmement le budget et troisièmement le suivi."),
        "Il faut trois choses :\n1. Les photos\n2. Le budget\n3. Le suivi".into(),
        "numbered list",
    );
    c.equal(tr::format_lists("Premièrement oui. Ensuite non."), "Premièrement oui. Ensuite non.".into(), "a single marker: no list");
    c.equal(
        tr::format_lists("Courses : premièrement du lait, deuxièmement du pain. Merci"),
        "Courses :\n1. Du lait\n2. Du pain\n\nMerci".into(),
        "list followed by a sentence",
    );
    c.equal(
        tr::normalize_list_lines("Trois choses :\n1. du lait.\n2. des œufs ;\n- le pain,"),
        "Trois choses :\n1. Du lait\n2. Des œufs\n- Le pain".into(),
        "the AI's lists made uniform",
    );
    c.expect(tr::needs_ai("tu peux m'envoyer le devis demain, non pardon, lundi"), "self-correction: AI needed");
    c.expect(tr::needs_ai("je je pense que oui"), "repeated word: AI needed");
    c.expect(!tr::needs_ai("Salut Zoé, tu passes à quelle heure ce soir ?"), "clean message: no AI");
    c.expect(!tr::needs_ai("Ça marche, à demain."), "short clean message: no AI");
    c.expect(tr::remove_hallucinations("Sous-titres réalisés par la communauté d'Amara.org").is_empty(), "sentence invented by Whisper removed");
    c.equal(tr::remove_hallucinations("Merci pour ton retour."), "Merci pour ton retour.".into(), "a real « merci » kept");
    c.equal(tr::join_chunks(&["Bonjour.", " ", "Ça va ?"]), "Bonjour. Ça va ?".into(), "chunks joined");
    c.finish();
}

#[test]
fn guards() {
    let mut c = Checks::new("AI guards");
    let check = |out: &str, orig: &str, ph: &[&str], loose: bool, strong: bool| {
        let ph: Vec<String> = ph.iter().map(|s| s.to_string()).collect();
        guard::check(out, orig, &ph, loose, strong)
    };
    let dictee = "tu peux me créer un script qui liste les commandes du jour il faut trois choses premièrement le numéro deuxièmement le nom du client";
    let script = "Voici un script qui liste les commandes du jour :\n\n```python\ncommandes = []\n```\n\nCe script utilise une liste.";
    c.expect(check(script, dictee, &[], false, false).is_some(), "reply with code refused (real case of 18/10)");
    let avis = "Je pense qu'il vaut mieux attendre les nouvelles photos, car des visuels de qualité améliorent nettement le taux de conversion.";
    c.expect(
        check(avis, "Est-ce que tu penses qu'on lance Meta Ads maintenant ou qu'on attend les nouvelles photos ?", &[], false, false).is_some(),
        "opinion instead of a correction refused",
    );
    let brut = "salut Alice euh on aurait besoin de la grille de prix du port pour le Q4 tu peux nous l'envoyer avant jeudi enfin je veux dire avant mercredi merci";
    let ok = "Salut Alice, on aurait besoin de la grille de prix du port pour le Q4. Tu peux nous l'envoyer avant mercredi, merci.";
    c.expect(check(ok, brut, &[], false, false).is_none(), "real correction accepted");
    c.expect(check("Tu peux m'envoyer ce soir ?", "tu peux m'envoyer ⟦1⟧ ce soir", &["⟦1⟧"], false, false).is_some(), "lost voice shortcut refused");
    c.expect(
        check("Bonjour Julien, à jeudi. J'ai corrigé la ponctuation.", "bonjour julien à jeudi", &[], true, true).is_some(),
        "comment from the model refused",
    );
    let brut_mail = "ouais du coup bonjour Julien je reviens vers toi pour la maquette du site tu me dis si les photos de la page projets te vont et on peut se caler un appel jeudi";
    let pro = "Bonjour Julien,\n\nJe reviens vers toi concernant la maquette du site. Peux-tu me dire si les photos de la page Projets te conviennent ?\n\nNous pourrions convenir d'un appel jeudi.";
    c.expect(check(pro, brut_mail, &[], true, true).is_none(), "Claude's professional tone accepted");
    c.expect(check(pro, brut_mail, &[], false, false).is_some(), "same text too free for the faithful tone");
    c.finish();
}

#[test]
fn learner_suite() {
    let mut c = Checks::new("Learning");
    let cases: [(&str, &str, &[&str]); 8] = [
        ("Je passe chez Contosos demain matin.", "Je passe chez Contoso demain matin.", &["Contosos → Contoso"]),
        ("On parle de Blue Lagoon ce soir.", "On parle de BlueLagoon ce soir.", &["Blue Lagoon → BlueLagoon"]),
        ("Le client net app a validé.", "Le client NetApp a validé.", &["net app → NetApp"]),
        ("On en parle avec julien jeudi.", "On en parle avec Julien jeudi.", &["julien → Julien"]),
        ("Tu peux regarder le devis ?", "Vous pouvez regarder le devis ?", &[]),
        ("Il fait beau aujourd'hui.", "Il fait très beau aujourd'hui, on sort.", &[]),
        ("Je te rappelle demain.", "Je te rappelle lundi.", &[]),
        ("Le modèle IQ 5.5 est rapide.", "Le modèle Haiku 5.5 est rapide.", &[]),
    ];
    let show = |v: Vec<WordFix>| v.into_iter().map(|f| format!("{} → {}", f.from, f.to)).collect::<Vec<_>>();
    for (a, b, want) in cases {
        c.equal(show(learner::corrections_default(a, b)), want.iter().map(|s| s.to_string()).collect(), &format!("« {a} » → « {b} »"));
    }
    c.equal(
        learner::region("Avant. Texte corrigé ici. Après", "Avant. ", " Après"),
        Some("Texte corrigé ici.".into()),
        "text found between its landmarks",
    );
    c.equal(learner::region("autre chose", "absent", ""), None, "missing landmark: nothing");

    // Rules added on 2026-12-03
    let fixes = |a: &str, b: &str, known: &HashSet<&str>| {
        show(learner::corrections(a, b, &|w: &str| known.contains(plume_core::unicode::lowercased(w).as_str())))
    };
    let common: HashSet<&str> = ["le", "prompt", "est", "prêt", "julien", "passe", "demain", "client"].into_iter().collect();
    c.equal(fixes("Elixo est une agence.", "Helixo est une agence.", &common), vec!["Elixo → Helixo".to_string()], "name at the start of a sentence, unknown to the checker: learned");
    c.equal(learner::corrections_default("Julien passe demain.", "Arthus passe demain.").len(), 0, "start of a sentence, without checker: not learned (as before)");
    c.equal(fixes("Le sprompt est prêt.", "Le prompt est prêt.", &common), vec!["sprompt → prompt".to_string()], "non-word replaced by a real word: learned");
    let mut with_vient = common.clone();
    with_vient.insert("vient");
    c.equal(fixes("Le client passe demain.", "Le client vient demain.", &with_vient), Vec::<String>::new(), "common word replaced by another: not learned");
    c.equal(
        learner::corrections_default(
            "On en parle avec julien jeudi matin au bureau.",
            "Tu peux me rappeler Julien dès que possible, merci beaucoup.",
        )
        .len(),
        0,
        "field emptied then filled with something else: nothing",
    );
    c.equal(fixes("Bonjour Contosos", "Bonjour Contoso", &HashSet::new()), vec!["Contosos → Contoso".to_string()], "two-word text: the retouch counts");
    c.equal(learner::normalized("prix\u{00A0}: 10\u{202F}€"), "prix : 10 €".into(), "non-breaking spaces made plain spaces");
    c.expect(
        learner::is_name_like("Contoso") && learner::is_name_like("NetApp") && learner::is_name_like("q4") && !learner::is_name_like("prompt"),
        "looks like a name: capital or digit",
    );

    // Following a dictation in its field (RetouchTracker), read after read
    let dictee = "Je passe chez Contosos demain.";
    let champ = format!("Bonjour Zoé. {dictee}");
    c.expect(RetouchTracker::new(dictee, "un autre texte", 0.0, 2.5).is_none(), "follow-up: inserted text not in the field, no follow-up");

    let mut calm = RetouchTracker::new(dictee, &champ, 0.0, 2.5).unwrap();
    c.equal(calm.observe(Some(&champ), 0.5), Step::default(), "follow-up: nothing changed, go on");
    c.equal(calm.observe(Some(&champ), 60.0), Step::default(), "follow-up: still nothing after a minute, nothing to learn");

    let step = |from: &str, to: &str, finished: bool| Step::new(Some(from.into()), Some(to.into()), finished);
    let mut stable = RetouchTracker::new(dictee, &champ, 0.0, 2.5).unwrap();
    let fixed = "Bonjour Zoé. Je passe chez Contoso demain.";
    c.equal(stable.observe(Some(fixed), 1.0), Step::default(), "follow-up: the retouch just arrived, wait");
    c.equal(stable.observe(Some(fixed), 2.0), Step::default(), "follow-up: not quiet long enough yet");
    c.equal(stable.observe(Some(fixed), 3.6), step(dictee, "Je passe chez Contoso demain.", false), "follow-up: stable retouch, learned");
    c.equal(stable.observe(Some(fixed), 10.0), Step::default(), "follow-up: the same retouch is not learned twice");
    c.equal(stable.observe(Some("Bonjour Zoé. Je passe chez Contoso lundi."), 11.0), Step::default(), "follow-up: second retouch seen");
    c.equal(
        stable.observe(Some("Bonjour Zoé. Je passe chez Contoso lundi."), 14.0),
        step("Je passe chez Contoso demain.", "Je passe chez Contoso lundi.", false),
        "follow-up: second retouch learned from the first",
    );

    let mut sent = RetouchTracker::new(dictee, &champ, 0.0, 2.5).unwrap();
    let _ = sent.observe(Some(fixed), 1.0);
    c.equal(
        sent.observe(Some(""), 1.5),
        step(dictee, "Je passe chez Contoso demain.", true),
        "follow-up: corrected then sent at once, the retouch is learned when the field empties",
    );

    let mut alone = RetouchTracker::new(dictee, dictee, 0.0, 2.5).unwrap();
    let _ = alone.observe(Some("Je passe chez Contoso demain."), 1.0);
    c.equal(
        alone.observe(Some(""), 1.5),
        step(dictee, "Je passe chez Contoso demain.", true),
        "follow-up: same when the dictation was alone in the field",
    );

    let mut untouched = RetouchTracker::new(dictee, &champ, 0.0, 2.5).unwrap();
    c.equal(untouched.observe(None, 1.0), Step::new(None, None, true), "follow-up: field unreadable without a retouch, end without learning");

    let mut next = RetouchTracker::new(dictee, &champ, 0.0, 2.5).unwrap();
    let _ = next.observe(Some(fixed), 1.0);
    c.equal(next.close(true), step(dictee, "Je passe chez Contoso demain.", true), "follow-up: new dictation during a retouch, the retouch is learned");
    c.equal(next.close(true), Step::new(None, None, true), "follow-up: a close does not learn twice");

    let mut typing = RetouchTracker::new(dictee, &champ, 0.0, 0.5).unwrap();
    let _ = typing.observe(Some(&format!("{champ} Et toi ?")), 1.0);
    let more = typing.observe(Some(&format!("{champ} Et toi ?")), 2.0);
    c.equal(
        learner::corrections_default(more.from.as_deref().unwrap_or(""), more.to.as_deref().unwrap_or("")).len(),
        0,
        "follow-up: typing the rest of the message teaches nothing",
    );
    c.finish();
}

fn tone(seconds: f64, amp: f32) -> Vec<f32> {
    let sr = 16000.0;
    (0..(seconds * sr) as usize).map(|i| amp * ((2.0 * std::f64::consts::PI * 220.0 * i as f64 / sr).sin() as f32)).collect()
}

#[test]
fn chunker_suite() {
    let mut c = Checks::new("Audio chunking");
    let sr = 16000usize;
    let mut audio = tone(18.0, 0.3);
    audio.extend(vec![0.0f32; (0.6 * sr as f64) as usize]);
    audio.extend(tone(10.0, 0.3));
    let cut = chunker::find_cut(&audio, 14 * sr, audio.len(), false).map(|x| x as f64 / sr as f64).unwrap_or(0.0);
    c.expect(cut > 18.0 && cut < 18.6, &format!("cut in the middle of the silence (cut at {cut:.2} s)"));
    let voix = tone(30.0, 0.3);
    c.expect(chunker::find_cut(&voix, 14 * sr, voix.len(), false).is_none(), "continuous voice: no cut without forcing");
    c.expect(chunker::find_cut(&voix, 14 * sr, voix.len(), true).is_some(), "continuous voice: forced cut possible");
    c.expect((chunker::peak(&chunker::normalized(&tone(1.0, 0.05))) - 0.4).abs() < 0.01, "weak voice raised, gain capped at 8");
    c.expect(chunker::normalized(&tone(1.0, 0.8)) == tone(1.0, 0.8), "loud voice unchanged");
    c.finish();
}

#[test]
fn extract() {
    let mut c = Checks::new("AI replies");
    c.equal(
        cleaner::extract("Voici :\n<texte>Bonjour Julien,\n\nÀ jeudi.</texte>\nJ'espère que ça te va."),
        "Bonjour Julien,\n\nÀ jeudi.".into(),
        "only the text between tags is kept",
    );
    c.equal(cleaner::extract("Texte corrigé : « Salut Zoé »"), "Salut Zoé".into(), "prefix and quotes removed");
    c.finish();
}

fn entry(raw: &str) -> HistoryEntry {
    HistoryEntry::new(Timestamp::now(), "Code", raw, raw, 10.0, 0.7, "Règles")
}

#[test]
fn reviewer() {
    let mut c = Checks::new("Daily review");
    let reply = r#"<json>{"mots":[{"mot":"Corvan","raison":"r","exemple":"e","confiance":"haute"}],"corrections":[{"entendu":"IQ","ecrit":"Haiku","raison":"r","exemple":"e","confiance":"haute"}]}</json>"#;
    let p = review::parse(reply);
    c.equal(p.as_ref().map(|p| p.words.len()), Some(1), "JSON read: words");
    c.equal(p.as_ref().and_then(|p| p.fixes.first().map(|f| f.to.clone())), Some("Haiku".into()), "JSON read: corrections");
    c.expect(review::parse("pas de json").is_none(), "unreadable reply detected");

    let mut s = Settings::defaults_for(Os::MacOS);
    s.vocabulary = vec!["Contoso".into()];
    s.fixes = vec![];
    let history = [entry("on teste IQ 5.5 sur les fiches Corvane"), entry("encore IQ 5.5 pour le SAV")];
    let fx = |from: &str, to: &str, reason: &str, example: &str, conf: &str| ParsedFix {
        from: from.into(),
        to: to.into(),
        reason: reason.into(),
        example: example.into(),
        confidence: conf.into(),
    };
    let wd = |w: &str| ParsedWord { word: w.into(), reason: String::new(), example: String::new(), confidence: "haute".into() };
    let mut q = review::Parsed {
        fixes: vec![
            fx("IQ", "Haiku", "modèle", "IQ 5.5", "haute"), // seen twice, a name: applied
            fx("Corvane", "Corvan", "marque", "Corvane", "moyenne"),
            fx("Fantome", "Fantôme", "inventé", "", "haute"), // not in the dictations: thrown away
        ],
        words: vec![wd("Contoso"), wd("Helixo"), wd("SAV")],
    };
    let rejected: HashSet<String> = ["corvane→corvan".to_string()].into_iter().collect();
    let out = review::decide(&q, &history, &s, &rejected);
    c.equal(
        out.iter().map(|x| format!("{}→{}:{}", x.from.clone().unwrap_or_default(), x.to, x.status)).collect::<Vec<_>>(),
        vec!["IQ→Haiku:appliquée".to_string(), "→SAV:appliquée".to_string()],
        "the code decides: checked and safe applied, refused and invented thrown away",
    );
    q.fixes = vec![fx("Corvane", "Corvan", "marque", "Corvane", "moyenne")];
    q.words = vec![];
    c.equal(
        review::decide(&q, &history, &s, &HashSet::new()).iter().map(|x| x.status.clone()).collect::<Vec<_>>(),
        vec!["proposée".to_string()],
        "medium confidence: waits for approval",
    );
    c.finish();
}

#[test]
fn settings_suite() {
    let mut c = Checks::new("Settings");
    let s = Settings::decode(br#"{"engine":"local","inconnu":42}"#, Os::MacOS);
    c.equal(s.as_ref().map(|s| s.engine), Some(Engine::Local), "setting read");
    let old = Settings::decode(br#"{"engine":"apple","polishEngine":"apple","sounds":false}"#, Os::MacOS);
    c.expect(
        old.as_ref().is_some_and(|o| o.engine == Engine::ClaudeCode && o.polish_engine == Engine::ClaudeCode && !o.sounds),
        "old Apple Intelligence engine (removed): read as Claude, the other settings kept",
    );
    c.equal(s.as_ref().map(|s| s.polish_engine), Some(Engine::ClaudeCode), "missing setting: default value");
    c.expect(s.as_ref().is_some_and(|s| s.polish(Style::Email) && !s.polish(Style::Chat)), "professional tone by default on emails only");
    c.expect(s.as_ref().is_some_and(|s| !s.ai_enabled(Style::Code) && s.ai_enabled(Style::Email)), "no AI in code by default");

    // Three-state tone ("AI and tone" page)
    let mut t = Settings::defaults_for(Os::MacOS);
    c.equal(t.tone(Style::Code), Tone::None, "default tone: code without AI");
    c.equal(t.tone(Style::Email), Tone::Polished, "default tone: emails more professional");
    c.equal(t.tone(Style::Chat), Tone::Faithful, "default tone: messages faithful");
    t.set_tone(Tone::None, Style::Email);
    c.expect(!t.ai_enabled(Style::Email) && t.polish(Style::Email), "no AI: the « more professional » choice is kept for later");
    t.set_tone(Tone::Faithful, Style::Email);
    c.expect(t.ai_enabled(Style::Email) && !t.polish(Style::Email), "faithful: AI on, without rephrasing");
    t.set_tone(Tone::Polished, Style::Code);
    c.equal(t.tone(Style::Code), Tone::Polished, "more professional: AI on and rephrasing");

    // Theme
    c.equal(s.as_ref().map(|s| s.appearance), Some(Appearance::System), "theme missing from an old settings file: the system's");
    let mut themed = Settings::defaults_for(Os::MacOS);
    themed.appearance = Appearance::Light;
    let back = Settings::decode(themed.to_json_string().as_bytes(), Os::MacOS);
    c.equal(back.map(|b| b.appearance), Some(Appearance::Light), "chosen theme: written then read back");
    c.equal(
        Settings::decode(br#"{"appearance":"sepia"}"#, Os::MacOS).map(|s| s.appearance),
        Some(Appearance::System),
        "unknown theme (file of another version): the system's, the other settings stay readable",
    );
    c.expect(
        Appearance::System.is_dark(true) && !Appearance::System.is_dark(false) && !Appearance::Light.is_dark(true) && Appearance::Dark.is_dark(false),
        "theme shown: the choice, otherwise the system",
    );
    c.equal(Appearance::System.toggled(true), Appearance::Light, "toggle: dark system, go light");
    c.equal(Appearance::Light.toggled(true), Appearance::System, "toggle: back to the system's dark, so to « System »");
    c.equal(Appearance::System.toggled(false), Appearance::Dark, "toggle: light system, go dark");
    c.equal(Appearance::Dark.toggled(true), Appearance::Light, "toggle: forced dark on a dark system, go light");
    c.finish();
}

#[test]
fn formats_suite() {
    let mut c = Checks::new("Formats");
    let nb = NBSP;
    let thin = "\u{202F}";
    let fr = Lang::Fr;
    c.equal(formats::count(113_707, fr), format!("113{thin}707"), "thousands separated by a narrow space");
    c.equal(formats::count(0, fr), "0".into(), "zero");
    c.equal(formats::compact(884_095, fr), format!("884{thin}095"), "below a million: whole number");
    c.equal(formats::compact(1_240_000, fr), format!("1,2{nb}million"), "1.2 million");
    c.equal(formats::compact(3_000_000, fr), format!("3{nb}millions"), "3 million");
    c.equal(formats::plural(0, "dictée", "dictées", fr), format!("0{nb}dictée"), "0: singular in French");
    c.equal(formats::plural(1, "dictée", "dictées", fr), format!("1{nb}dictée"), "1: singular");
    c.equal(formats::plural(2, "dictée", "dictées", fr), format!("2{nb}dictées"), "2: plural");
    c.equal(formats::duration(0.6), format!("1{nb}s"), "duration: less than a second");
    c.equal(formats::duration(47.0), format!("47{nb}s"), "duration: seconds");
    c.equal(formats::duration(90.0), format!("1{nb}min{nb}30"), "duration: 90 s is 1 min 30");
    c.equal(formats::duration(120.0), format!("2{nb}min"), "duration: round minutes");
    c.equal(formats::duration(3900.0), format!("1{nb}h{nb}05"), "duration: hours");
    c.equal(formats::saved(2110.0), format!("35{nb}h{nb}10"), "time saved in hours");
    c.equal(formats::saved(12.4), format!("12{nb}min"), "time saved in minutes");
    c.equal(formats::latency(0.74, fr), format!("0,7{nb}s"), "wait: French decimal comma");
    let cal = tallinn();
    let date = |y, m, d, h, min| cal.date(y, m, d, h, min);
    let now = date(2026, 12, 3, 4, 30);
    c.equal(formats::time(date(2026, 12, 3, 3, 9), &cal), "03:09".into(), "time on two digits");
    c.equal(formats::day_title(date(2026, 12, 3, 0, 5), now, &cal, fr), "Aujourd'hui".into(), "today");
    c.equal(formats::day_title(date(2026, 12, 2, 23, 50), now, &cal, fr), "Hier".into(), "yesterday, even 4 hours apart");
    c.equal(formats::day_title(date(2026, 11, 30, 12, 0), now, &cal, fr), "Lundi 30 novembre".into(), "weekday in full");
    c.equal(formats::day_title(date(2025, 12, 24, 12, 0), now, &cal, fr), "Mercredi 24 décembre 2025".into(), "another year: it is said");
    c.equal(formats::moment(date(2026, 12, 2, 19, 25), now, &cal, fr), "hier à 19:25".into(), "moment: yesterday");
    c.equal(formats::moment(date(2026, 11, 12, 9, 15), now, &cal, fr), "le 12 novembre à 09:15".into(), "moment: date");
    c.equal(formats::short_date(date(2026, 10, 18, 12, 0), now, &cal, fr), "18 octobre".into(), "short date");
    c.equal(formats::folded("Éolia À VÉRIFIER"), "eolia a verifier".into(), "folding without case or accents");
    c.finish();
}

fn hentry(text: &str, app: &str, engine: &str, command: bool, ia: Option<&str>, minutes_ago: f64, now: Timestamp) -> HistoryEntry {
    let mut e = HistoryEntry::new(now.adding(-minutes_ago * 60.0), app, plume_core::unicode::lowercased(text), text, 10.0, 0.7, engine);
    e.command = command;
    e.ia = ia.map(str::to_string);
    e
}

#[test]
fn history() {
    let mut c = Checks::new("History");
    let now = Timestamp::now();
    let e = |text: &str| hentry(text, "Code", "Règles", false, None, 0.0, now);
    let cancelled = hentry("Une dictée annulée", "Code", HistoryEntry::CANCELLED_ENGINE, false, None, 0.0, now);
    c.equal(cancelled.kind(), Kind::Cancelled, "cancelled dictation known by its engine");
    c.equal(hentry("x", "Code", HistoryEntry::RETRANSCRIPTION_ENGINE, false, None, 0.0, now).kind(), Kind::Retranscription, "re-transcription known");
    c.equal(hentry("x", "Code", "Règles", true, None, 0.0, now).kind(), Kind::Command, "command known");
    c.equal(e("x").kind(), Kind::Dictation, "ordinary dictation");
    c.expect(!cancelled.counts_in_stats() && e("x").counts_in_stats(), "a cancelled dictation does not count in the figures");
    c.expect(
        hentry("x", "Code", "Règles", false, Some("écartée (texte raccourci)"), 0.0, now).ai_discarded()
            && !hentry("x", "Code", "Règles", false, Some("appliquée"), 0.0, now).ai_discarded()
            && !e("x").ai_discarded(),
        "discarded AI told apart from applied AI and from no AI",
    );

    let items = vec![
        e("On lance la campagne Contoso"),
        cancelled.clone(),
        hentry("Réunion à Paris", "Google Chrome", "Règles", false, None, 0.0, now),
        e("Éolia en hausse"),
    ];
    c.equal(HistoryQuery::filter(&items, "", false).len(), 4, "empty search: everything");
    c.equal(
        HistoryQuery::filter(&items, "contoso", false).iter().map(|x| x.text.clone()).collect::<Vec<_>>(),
        vec!["On lance la campagne Contoso".to_string()],
        "search without case",
    );
    c.equal(HistoryQuery::filter(&items, "eolia", false).len(), 1, "search without accents");
    c.equal(HistoryQuery::filter(&items, "chrome", false).len(), 1, "search by app name");
    c.equal(HistoryQuery::filter(&items, "campagne lance", false).len(), 1, "every word, in any order");
    c.equal(HistoryQuery::filter(&items, "campagne paris", false).len(), 0, "every word is required");
    c.equal(
        HistoryQuery::filter(&items, "", true).iter().map(|x| x.text.clone()).collect::<Vec<_>>(),
        vec!["Une dictée annulée".to_string()],
        "filter of cancelled dictations",
    );

    let cal = tallinn();
    let noon = cal.date(2026, 12, 3, 12, 0);
    let list = vec![
        hentry("a b", "Code", "Règles", false, None, 1.0, noon),
        hentry("c", "Code", HistoryEntry::CANCELLED_ENGINE, false, None, 2.0, noon),
        hentry("d e f", "Code", "Règles", false, None, 60.0 * 13.0, noon),
        hentry("g", "Code", "Règles", false, None, 60.0 * 40.0, noon),
    ];
    let days = HistoryQuery::days(&list, &cal);
    c.equal(days.iter().map(|d| d.entries.len()).collect::<Vec<_>>(), vec![2, 1, 1], "grouped by day");
    c.equal(days.first().map(|d| d.words()), Some(2), "words of a day: without cancelled dictations");
    c.equal(days.first().map(|d| d.counted()), Some(1), "dictations of a day: without cancelled dictations");

    // A history file from before the rework reads and writes back without losing anything.
    let old = r#"[{"app":"Code","command":false,"date":"2026-12-03T01:29:43Z","engine":"Claude (abonnement)","ia":"appliquée","id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","latency":0.7,"raw":"salut zoé","seconds":3.5,"sid":"a1b2c3","style":"code","text":"Salut Zoé."},{"app":"Code","date":"2026-10-18T10:00:00Z","engine":"Règles","id":"7F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F61","latency":0,"raw":"ok","seconds":1,"text":"Ok."}]"#;
    let decoded = HistoryEntry::decode_list(old.as_bytes()).filter(|(_, skipped)| *skipped == 0).map(|(e, _)| e);
    c.equal(decoded.as_ref().map(Vec::len), Some(2), "old history read, missing fields included");
    c.expect(decoded.as_ref().and_then(|d| d.last()).is_some_and(|l| !l.command && l.ia.is_none()), "missing field: default value");
    let damaged = r#"[{"date":"2026-12-03T01:29:43Z","text":"gardée"},{"text":"sans date"},42]"#;
    let lossy = HistoryEntry::decode_list(damaged.as_bytes());
    c.expect(
        lossy.as_ref().is_some_and(|(e, skipped)| e.iter().map(|x| x.text.as_str()).collect::<Vec<_>>() == ["gardée"] && *skipped == 2),
        "damaged entries left aside, the others kept",
    );
    c.expect(HistoryEntry::decode_list(b"pas du json").is_none(), "unreadable file reported, not taken for an empty history");
    let again = decoded.as_ref().and_then(|d| HistoryEntry::decode_list(HistoryEntry::encode_list(d).as_bytes())).map(|(e, _)| e);
    c.expect(decoded.is_some() && decoded == again, "history written then read back: identical");
    let apps: Vec<HistoryEntry> = ["Code", "Code", "Mail", ""]
        .iter()
        .enumerate()
        .map(|(i, app)| hentry(["a", "b", "c", "d"][i], app, "Règles", false, None, [0.0, 0.0, 3.0, 4.0][i], now))
        .collect();
    c.equal(
        (0..apps.len()).map(|i| HistoryLayout::names_app(i, &apps)).collect::<Vec<_>>(),
        vec![true, false, true, false],
        "margin: the app is named at the top of the list and when it changes, never when unknown",
    );
    c.expect(!HistoryLayout::names_app(9, &apps), "margin: outside the list, nothing");
    c.equal(HistoryStore::archive_name(noon, &cal), "historique-2026-12.jsonl".into(), "archive filed by month");
    c.equal(HistoryLayout::editor_height("Ok."), 84.0, "correction box: minimum height for a short text");
    c.equal(HistoryLayout::editor_height(&"mot ".repeat(90)), 120.0, "correction box: grows with the text");
    c.equal(HistoryLayout::editor_height(&"mot ".repeat(3000)), 320.0, "correction box: capped, it scrolls beyond");
    c.equal(HistoryLayout::editor_height("a\n\nb\nc\nd"), 120.0, "correction box: line breaks count");
    c.equal(
        cancelled.menu_title(60, &cal, Lang::Fr).ends_with("Annulée · Une dictée annulée"),
        true,
        "menu: a cancelled dictation is named",
    );
    let long = e(&"mot ".repeat(40));
    let title = long.menu_title(60, &cal, Lang::Fr);
    c.expect(plume_core::unicode::count(&title) < 75 && title.ends_with('…'), "menu: long text cut cleanly");
    c.finish();
}

fn jentry(text: &str, time: &str) -> HistoryEntry {
    HistoryEntry::new(
        Timestamp::parse_iso8601(&format!("2026-12-03T{time}Z")).unwrap(),
        "Code",
        plume_core::unicode::lowercased(text),
        text,
        2.0,
        0.5,
        "Règles",
    )
}

fn line(e: &HistoryEntry) -> Vec<u8> {
    J::line(&Record::Entry(e.clone()))
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn journal() {
    let mut c = Checks::new("History journal");
    let a = jentry("Première", "10:00:00");
    let b = jentry("Deuxième,\navec un retour à la ligne", "10:01:00");
    let cc = jentry("Troisième", "10:02:00");
    let mut file = cat(&[&line(&a), &line(&b), &line(&cc)]);
    c.equal(file.split(|&x| x == b'\n').filter(|l| !l.is_empty()).count(), 3, "one dictation, one line, even with a line break in the text");
    c.equal(J::replay(&file).entries, vec![cc.clone(), b.clone(), a.clone()], "journal read: most recent first");
    c.equal(J::replay(&file).dead, 0, "journal without dead lines");

    let mut fixed = b.clone();
    fixed.text = "Deuxième, corrigée".into();
    file.extend(line(&fixed));
    c.equal(J::replay(&file).entries, vec![cc.clone(), fixed.clone(), a.clone()], "corrected text: the last version wins and keeps its place");
    file.extend(J::line(&Record::Removed(a.id)));
    c.equal(J::replay(&file).entries, vec![cc.clone(), fixed.clone()], "dictation removed");
    file.extend(line(&a));
    c.equal(J::replay(&file).entries, vec![cc.clone(), fixed.clone(), a.clone()], "removal undone: the dictation gets its original place back");
    c.equal(J::replay(&file).dead, 3, "dead lines counted (old version, removal, first write)");
    file.extend(J::line(&Record::Removed(uuid::Uuid::new_v4())));
    c.equal(J::replay(&file).entries.len(), 3, "removal of an unknown dictation: no effect");

    // Crash in the middle of a write: the cut line is left aside, the rest is kept.
    let cut = cat(&[&file, &line(&jentry("Coupée", "10:03:00"))[..40]]);
    let read = J::replay(&cut);
    c.expect(read.entries.len() == 3 && read.skipped == 1 && !read.ends_with_newline, "line cut by a crash: left aside, reported, the rest kept");
    c.expect(J::replay(b"").entries.is_empty() && J::replay(b"").ends_with_newline, "empty journal");
    c.equal(J::replay(&cat(&[b"\n\n", &line(&a), b"  \n"])).entries, vec![a.clone()], "empty lines ignored");

    let compact = J::compacted(&J::replay(&file).entries);
    c.equal(J::replay(&compact).entries, J::replay(&file).entries, "compacted journal: same dictations, same order");
    c.equal(J::replay(&compact).dead, 0, "compacted journal: no dead line left");
    c.expect(
        !J::needs_compaction(40, 10) && J::needs_compaction(60, 10) && !J::needs_compaction(400, 5000) && J::needs_compaction(501, 5000),
        "compaction: only when dead lines weigh",
    );

    // Taking over the old file (a JSON list, most recent first)
    let legacy = HistoryEntry::encode_list(&[cc.clone(), b.clone(), a.clone()]).into_bytes();
    c.equal(J::merged(&legacy, None).map(|m| m.0), Some(vec![cc.clone(), b.clone(), a.clone()]), "old file taken over: same dictations, same order");
    let d = jentry("Quatrième", "10:05:00");
    let both = J::merged(&legacy, Some(&cat(&[&line(&b), &line(&d)])));
    c.equal(both.map(|m| m.0), Some(vec![d.clone(), cc.clone(), b.clone(), a.clone()]), "old file and journal already started: joined without duplicates, by date");
    c.expect(J::merged(b"pas du json", None).is_none(), "unreadable old file: reported");

    // The store on disk: takeover of the old file, appends at the end, reading back.
    let cal = Calendar::utc();
    let dir = temp_dir("plume-test");
    let old = dir.join(J::LEGACY_NAME);
    let new = dir.join(J::FILE_NAME);
    fs::write(&old, &legacy).unwrap();
    let before = HistoryStore::open(&dir, Persistence::read_only(), cal.clone(), Vec::new);
    c.expect(
        before.items() == [cc.clone(), b.clone(), a.clone()] && !new.exists() && old.exists(),
        "read-only: the old file is read, nothing taken over or renamed",
    );
    let log = Log::disabled();
    let writable = Persistence::new(log);
    let mut store = HistoryStore::open(&dir, writable.clone(), cal.clone(), Vec::new);
    c.expect(store.items() == [cc.clone(), b.clone(), a.clone()], "takeover: the dictations of the old file");
    c.expect(!old.exists() && dir.join(J::LEGACY_KEPT_NAME).exists(), "takeover: the old file is kept next to it, under another name");
    c.equal(fs::read(dir.join(J::LEGACY_KEPT_NAME)).ok(), Some(legacy.clone()), "takeover: the old file kept is intact, byte for byte");
    store.flush();
    let size0 = fs::read(&new).map(|d| d.len()).unwrap_or(0);
    store.add(d.clone());
    store.flush();
    let grown = fs::read(&new).unwrap_or_default();
    let dl = line(&d);
    c.expect(grown.len() == size0 + dl.len() && grown.ends_with(&dl), "new dictation: one line appended at the end, the rest of the file not rewritten");
    store.update(b.id, "Deuxième, corrigée");
    let (removed, index) = store.remove(cc.id).unwrap();
    store.restore(removed, index);
    let _ = store.remove(a.id);
    store.flush();
    c.equal(
        J::replay(&fs::read(&new).unwrap_or_default()).dead,
        5,
        "correction, removal, removal undone: each appends its line, nothing rewritten (replaced lines stay in the file)",
    );
    let reopened = HistoryStore::open(&dir, writable.clone(), cal.clone(), Vec::new);
    c.equal(reopened.items(), store.items(), "relaunch: the store reads back what it had in memory");
    c.equal(
        reopened.items().iter().map(|x| x.text.clone()).collect::<Vec<_>>(),
        vec!["Quatrième".to_string(), "Troisième".into(), "Deuxième, corrigée".into()],
        "relaunch: correction, removal undone and removal are replayed",
    );
    c.equal(reopened.stats().dictations, store.stats().dictations, "relaunch: counters read back");
    // End of file cut: the next write starts on a new line, the cut line is put aside.
    {
        use std::io::Write;
        let mut h = fs::OpenOptions::new().append(true).open(&new).unwrap();
        h.write_all(br#"{"date":"2026-12-03T10:0"#).unwrap();
    }
    let mut damaged = HistoryStore::open(&dir, writable.clone(), cal.clone(), Vec::new);
    damaged.add(jentry("Cinquième", "10:06:00"));
    damaged.flush();
    let after = J::replay(&fs::read(&new).unwrap_or_default());
    c.expect(
        after.skipped == 0 && after.entries.first().map(|x| x.text.as_str()) == Some("Cinquième") && after.entries.len() == 4,
        "file cut by a crash: compacted at launch, the next dictation is appended cleanly",
    );
    c.expect(
        fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with("history.illisible-")),
        "cut file: a copy is kept before compacting it",
    );
    damaged.clear();
    damaged.flush();
    c.expect(HistoryStore::open(&dir, writable.clone(), cal.clone(), Vec::new).items().is_empty(), "history erased: the journal is empty at relaunch");
    let _ = fs::remove_dir_all(&dir);

    // Stores in memory have no file: previews and tests touch nothing.
    let memory = HistoryStore::in_memory(vec![cc.clone(), b.clone(), a.clone()], None);
    c.equal(memory.stats().dictations, 3, "store in memory: counters drawn from its dictations");
    // Swift checked here that the app's `Reviewer` stores what it accepts in the settings store it was given; the
    // reviewer belongs to the engine. Same idea at the core's level: learning goes into the store it is given.
    let mut settings = SettingsStore::in_memory(Settings::defaults_for(Os::MacOS));
    settings.learn(&[fix("zorglube", "Zorglub")], "revue");
    c.expect(settings.settings().vocabulary.contains(&"Zorglub".to_string()), "the review files what it learns in the dictionary it was given");
    c.finish();
}

#[test]
fn stats() {
    let mut c = Checks::new("Counters");
    let st_entry = |text: &str, seconds: f64, engine: &str, command: bool, date: Timestamp| {
        let mut e = HistoryEntry::new(date, "Code", text, text, seconds, 0.5, engine);
        e.command = command;
        e
    };
    let t0 = Timestamp::parse_iso8601("2026-12-01T10:00:00Z").unwrap();
    let mut st = LifetimeStats::default();
    st.add(&st_entry("un deux trois quatre", 2.0, "Règles", false, t0));
    st.add(&st_entry("annulée donc ignorée", 30.0, HistoryEntry::CANCELLED_ENGINE, false, t0));
    st.add(&st_entry("traduis en anglais", 2.0, "Règles", true, t0));
    c.equal(st.words, 4, "counters: only inserted dictations count");
    c.equal(st.dictations, 1, "counters: number of dictations");

    let fast = LifetimeStats { words: 1500, seconds: 600.0, ..Default::default() };
    c.equal(fast.words_per_minute(), 150, "rate: words per minute");
    c.equal(fast.saved_minutes(), 27.5, "time saved: typing at 40 words per minute, minus speaking time");

    // First computation: the history for what it holds, the log for what has left it.
    let words = vec!["abcde"; 300].join(" "); // 300 words, 1 799 characters: 6 characters per word
    let history = vec![st_entry(&words, 120.0, "Règles", false, t0)];
    let line = |ts: &str, msg: &str, ctx: &str| format!(r#"{{"ts":"{ts}","level":"info","cat":"app","msg":"{msg}","at":"x","ctx":{{{ctx}}}}}"#);
    let log = vec![
        line("2026-10-18T09:00:00.000Z", "Dictée transcrite", r#""sid":"aaa","audio_s":"40","car":"600""#),
        line("2026-10-18T09:00:01.000Z", "Texte inséré", r#""sid":"aaa","car":"600","app":"x""#),
        line("2026-10-19T09:00:00.000Z", "Dictée transcrite", r#""sid":"bbb","audio_s":"10","car":"120""#), // never inserted
        line("2026-12-02T09:00:00.000Z", "Dictée transcrite", r#""sid":"ccc","audio_s":"99","car":"999""#),
        line("2026-12-02T09:00:01.000Z", "Texte inséré", r#""sid":"ccc","car":"999","app":"x""#), // after the history starts
        "ligne illisible".to_string(),
    ];
    let cal = tallinn();
    let noon = cal.date(2026, 12, 3, 12, 0);
    let day = vec![
        st_entry(&"mot ".repeat(400), 120.0, "Règles", false, noon.adding(-3600.0)),
        st_entry("annulée", 60.0, HistoryEntry::CANCELLED_ENGINE, false, noon.adding(-7200.0)),
        st_entry(&"mot ".repeat(100), 30.0, "Règles", false, noon.adding(-86400.0)),
    ];
    let today = HistoryStore::stats_of(&day, noon, &cal);
    c.equal(today.words, 400, "today: only the day's dictations, without cancelled ones");
    c.equal(today.saved_minutes(), 8.0, "today: time saved (400 words at 40 per minute, minus 2 minutes of speech)");
    let seeded = LifetimeStats::seed(&history, &log);
    c.equal(seeded.dictations, 2, "first computation: the history, plus the earlier dictations seen in the log");
    c.equal(seeded.words, 400, "first computation: words estimated at the rate measured in the history");
    c.equal(seeded.seconds, 160.0, "first computation: durations of the log added");
    c.equal(seeded.since.map(|s| s.to_iso8601()), Some("2026-10-18T09:00:01Z".into()), "first computation: date of the first dictation");
    c.equal(LifetimeStats::seed(&[], &[]), LifetimeStats::default(), "first computation: nothing to read, all zero");
    c.finish();
}

#[test]
fn hotkey() {
    let mut c = Checks::new("Dictation key");
    let down = |command: bool| Event::Hotkey { down: true, command };
    let up = Event::Hotkey { down: false, command: false };
    let key = |k: Key, active: bool| Event::Key { key: k, session_active: active };
    let out = |actions: Vec<Action>, swallow: bool| Output::new(actions, swallow);
    let none = Output::default;
    let begin = |command: bool, hands_free: bool| Action::Begin { command, hands_free };

    let mut hold = HotkeyMachine::new();
    c.equal(hold.handle(down(false), 10.0), out(vec![begin(false, false)], false), "press: the dictation starts");
    c.equal(hold.handle(down(false), 10.1), none(), "repeated press ignored");
    c.equal(hold.handle(up, 12.0), out(vec![Action::End], false), "release after a real dictation: insert");

    let mut command = HotkeyMachine::new();
    c.equal(command.handle(down(true), 0.0), out(vec![begin(true, false)], false), "key + Ctrl: command mode from the press");
    let mut late = HotkeyMachine::new();
    let _ = late.handle(down(false), 0.0);
    c.equal(late.handle(Event::Modifier { command: true }, 0.5), out(vec![Action::SwitchToCommand], false), "Ctrl added while holding the key: command mode");
    let mut alone = HotkeyMachine::new();
    c.equal(alone.handle(Event::Modifier { command: true }, 0.0), none(), "Ctrl alone, without the key: nothing");

    let mut tap = HotkeyMachine::new();
    let _ = tap.handle(down(false), 0.0);
    c.equal(tap.handle(up, 0.2), out(vec![Action::Cancel { silent: true }], false), "short press: no dictation, silently");
    c.equal(tap.handle(down(false), 0.5), out(vec![begin(false, true)], false), "second press right after: hands-free");
    c.equal(tap.handle(up, 0.6), none(), "hands-free: releasing does not end");
    c.equal(tap.handle(key(Key::Other, true), 30.0), none(), "hands-free: typing cancels nothing");
    c.equal(tap.handle(down(false), 60.0), out(vec![Action::End], false), "hands-free: a press ends the dictation");
    c.equal(tap.handle(up, 60.2), none(), "and the release that follows starts nothing");

    let mut slow = HotkeyMachine::new();
    let _ = slow.handle(down(false), 0.0);
    let _ = slow.handle(up, 0.2);
    c.equal(slow.handle(down(false), 1.0), out(vec![begin(false, false)], false), "two presses too far apart: ordinary dictation");

    let mut modifier = HotkeyMachine::new();
    let _ = modifier.handle(down(false), 0.0);
    c.equal(modifier.handle(key(Key::Other, true), 0.4), out(vec![Action::Cancel { silent: true }], false), "another key in the first second: it was a shortcut (Fn+arrow)");
    c.equal(modifier.handle(up, 0.6), none(), "after a shortcut, releasing does nothing");

    let mut brushed = HotkeyMachine::new();
    let _ = brushed.handle(down(false), 0.0);
    c.equal(brushed.handle(key(Key::Other, true), 1.5), none(), "key brushed after a second: the dictation goes on (incident of 03/12)");
    c.equal(brushed.handle(up, 240.0), out(vec![Action::End], false), "and it is inserted on release");

    let mut space = HotkeyMachine::new();
    let _ = space.handle(down(false), 0.0);
    c.equal(space.handle(key(Key::Space, true), 0.5), out(vec![Action::LockHandsFree], true), "key + Space: hands-free, the space is not typed");
    c.equal(space.handle(up, 1.0), none(), "release after Space: the dictation goes on");
    c.equal(space.handle(key(Key::Escape, true), 5.0), out(vec![Action::Cancel { silent: false }], true), "Escape in hands-free: cancel");

    let mut escape = HotkeyMachine::new();
    let _ = escape.handle(down(false), 0.0);
    c.equal(escape.handle(key(Key::Escape, true), 2.0), out(vec![Action::Cancel { silent: false }], true), "Escape while holding the key: cancel");
    c.equal(escape.handle(up, 2.5), none(), "release after Escape: nothing");

    let mut idle = HotkeyMachine::new();
    c.equal(idle.handle(key(Key::Escape, true), 0.0), out(vec![Action::Cancel { silent: false }], true), "Escape while processing: cancel");
    c.equal(idle.handle(key(Key::Escape, false), 0.0), none(), "Escape at rest: left to the app");
    c.equal(idle.handle(key(Key::PasteLast, false), 0.0), out(vec![Action::PasteLast], true), "paste-last shortcut: paste again");
    c.equal(idle.handle(key(Key::Other, false), 0.0), none(), "ordinary typing at rest: nothing");

    let mut pill = HotkeyMachine::new();
    pill.enter_hands_free();
    c.equal(pill.handle(down(false), 5.0), out(vec![Action::End], false), "dictation started by a click on the pill: a press ends it");

    let mut reset = HotkeyMachine::new();
    let _ = reset.handle(down(false), 0.0);
    reset.reset();
    c.equal(reset.handle(up, 1300.0), none(), "dictation stopped by the app while the key is held: the release does nothing");
    c.equal(reset.handle(down(false), 1310.0), out(vec![begin(false, false)], false), "and the next press dictates again");
    c.finish();
}

#[test]
fn policy() {
    let mut c = Checks::new("Driving a dictation");
    c.expect(!dictation_policy::is_dictation(0.2) && dictation_policy::is_dictation(0.35), "key brushed: nothing to transcribe below 0.35 s");
    c.expect(!dictation_policy::keeps_cancelled(2.9) && dictation_policy::keeps_cancelled(3.0), "cancelled dictation: kept from 3 s, thrown away before");
    let mut s = Settings::defaults_for(Os::MacOS);
    s.engine = Engine::Local;
    s.polish_engine = Engine::ClaudeCode;
    let fr = Lang::Fr;
    c.equal(dictation_policy::engine_label(true, false, &s, Style::Chat, fr), "Claude (abonnement)".into(), "history: a command notes the professional tone's engine");
    c.equal(dictation_policy::engine_label(false, false, &s, Style::Chat, fr), "Règles".into(), "history: without AI, the rules");
    c.equal(dictation_policy::engine_label(false, true, &s, Style::Chat, fr), "Modèle local".into(), "history: faithful tone, its engine");
    c.equal(dictation_policy::engine_label(false, true, &s, Style::Email, fr), "Claude (abonnement)".into(), "history: professional tone, its engine");

    // Writes: nothing in read-only mode, and a failure shows (missing folder)
    let tmp = std::env::temp_dir().join(format!("plume-test-{}.json", uuid::Uuid::new_v4()));
    c.expect(!Persistence::read_only().write(b"x", &tmp) && !tmp.exists(), "read-only: no write");
    let writable = Persistence::new(Log::disabled());
    c.expect(writable.write(b"x", &tmp) && tmp.exists(), "successful write: said successful");
    let missing = std::env::temp_dir().join(format!("plume-missing-{}", uuid::Uuid::new_v4())).join("x.json");
    c.expect(!writable.write(b"x", &missing), "impossible write: said, not swallowed");
    let _ = fs::remove_file(&tmp);

    // Spoken languages
    c.equal(spoken_language::candidates("fr"), vec!["fr".to_string()], "single language");
    c.equal(spoken_language::candidates("fr+en"), vec!["fr".to_string(), "en".into()], "two languages chosen together");
    let scores: HashMap<String, f32> = [("fr", 0.2), ("en", 0.7), ("nl", 0.9)].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let fr_en = vec!["fr".to_string(), "en".into()];
    c.equal(spoken_language::pick(&fr_en, &scores), Some("en".into()), "the most likely of the chosen languages, not another one");
    c.equal(spoken_language::pick(&fr_en, &HashMap::new()), Some("fr".into()), "nothing measured: the first chosen language");
    c.equal(spoken_language::single("fr+en"), "fr".to_string(), "fallback engine: a single language, the first");
    c.equal(spoken_language::label("fr+en", fr), "Français et anglais".to_string(), "label of a choice of languages");
    c.equal(spoken_language::label("xx", fr), "xx".to_string(), "language unknown to the settings: shown as it is");

    c.expect(
        WhisperState::Ready.is_ready() && !WhisperState::Loading.is_ready() && !WhisperState::Failed("x".into()).is_ready(),
        "Whisper: ready or not",
    );
    c.expect(
        WhisperState::Loading.is_preparing() && WhisperState::Downloading { percent: 3 }.is_preparing() && !WhisperState::Failed("x".into()).is_preparing(),
        "Whisper: preparing, told apart from a failure",
    );
    c.equal(WhisperState::Downloading { percent: 42 }.text(fr), "Téléchargement du modèle de transcription : 42 %".to_string(), "Whisper: readable progress");
    c.equal(WhisperState::Ready.text(fr), "Prêt".to_string(), "Whisper: the text written in etat.json does not change");
    c.finish();
}

#[test]
fn dictionary() {
    let mut c = Checks::new("Dictionary");
    let mut s = Settings::defaults_for(Os::MacOS);
    s.vocabulary = vec!["Contoso".into()];
    s.fixes = vec![];
    c.equal(s.learn(&[fix("Elixo", "Helixo")], "retouche"), vec!["Helixo".to_string()], "name learned: said on screen");
    c.expect(
        s.vocabulary.first().map(String::as_str) == Some("Helixo")
            && s.fixes.first().and_then(|f| f.source.as_deref()) == Some("retouche")
            && s.fixes.first().and_then(|f| f.learned) == Some(true),
        "name learned: in the vocabulary and in the corrections, with its source",
    );
    c.equal(s.learn(&[fix("elixo", "Helixo")], "retouche"), Vec::<String>::new(), "already known: nothing new");
    c.equal(s.learn(&[fix("sprompt", "prompt")], "retouche"), vec!["prompt".to_string()], "corrected common word: learned");
    c.expect(
        !s.vocabulary.contains(&"prompt".to_string()) && s.fixes.iter().any(|f| f.from == "sprompt"),
        "common word: correction only, not in Whisper's vocabulary",
    );
    c.equal(s.learn(&[fix("contoso", "Contoso")], "historique"), Vec::<String>::new(), "case only of a word already in the vocabulary: nothing");

    let vocab: Vec<String> = (1..=60).map(|i| format!("Mot{i}x")).collect();
    let ranked = vocabulary_rank::ordered(&vocab, &["on parle de mot58x et de Mot59x".to_string(), "encore MOT59X".into()]);
    c.equal(ranked[..3].to_vec(), vec!["Mot59x".to_string(), "Mot58x".into(), "Mot1x".into()], "vocabulary: words of recent dictations first, then the dictionary's order");
    c.equal(ranked.iter().collect::<HashSet<_>>(), vocab.iter().collect::<HashSet<_>>(), "vocabulary: no word lost in the ranking");
    c.equal(
        vocabulary_rank::ordered(&["A".to_string(), "B".into()], &["b".to_string()]),
        vec!["A".to_string(), "B".into()],
        "small vocabulary: order kept, everything fits in the prompt",
    );
    c.finish();
}

#[test]
fn audio() {
    let mut c = Checks::new("Audio");
    let samples: Vec<f32> = (0..16000).map(|i| ((i as f64 / 10.0).sin() as f32) * 0.5).collect();
    let data = wav::encode(&samples, wav::SAMPLE_RATE);
    c.equal(data.len(), 44 + samples.len() * 2, "WAV size");
    let path = std::env::temp_dir().join(format!("dictee-test-{}.wav", uuid::Uuid::new_v4()));
    fs::write(&path, &data).unwrap();
    let back = read_wav16(&fs::read(&path).unwrap_or_default());
    let _ = fs::remove_file(&path);
    c.equal(back.len(), samples.len(), "WAV read back: number of samples");
    c.expect(back.iter().zip(&samples).all(|(a, b)| (a - b).abs() < 0.001), "WAV read back identical");
    c.finish();
}
