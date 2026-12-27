//! The feather in the menu bar (the notification area on Windows) and its menu.

use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use plume_core::history::{HistoryEntry, Kind};
use plume_core::{unicode, Lang};
use serde_json::json;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{include_image, AppHandle, Emitter, Wry};
use uuid::Uuid;

use crate::controller::{self, Msg, Source};
use crate::state::{lock, plume, Activity};

const ID: &str = "plume";
/// A Mac colours the icon itself. The taskbar of Windows is dark: the icon is white there.
const TEMPLATE: bool = cfg!(target_os = "macos");

fn icon(activity: Activity) -> Image<'static> {
    let black = match activity {
        Activity::Idle => include_image!("icons/tray/idle.png"),
        Activity::Listening => include_image!("icons/tray/listening.png"),
        Activity::Processing => include_image!("icons/tray/processing.png"),
    };
    if TEMPLATE {
        return black;
    }
    let white = black.rgba().chunks(4).flat_map(|pixel| [255, 255, 255, pixel[3]]).collect();
    Image::new_owned(white, black.width(), black.height())
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let plume = plume(app);
    let lang = plume.lang();
    let item = |id: &str, title: &str, enabled: bool| MenuItemBuilder::with_id(id, title).enabled(enabled).build(app);

    let recent: Vec<HistoryEntry> = lock(&plume.history).entries().iter().filter(|entry| !entry.command).take(15).cloned().collect();
    let mut copy = SubmenuBuilder::new(app, lang.pick("Copier une dictée récente", "Copy a recent dictation")).enabled(!recent.is_empty());
    for entry in &recent {
        copy = copy.item(&item(&format!("copy:{}", entry.id), &title(entry, lang), true)?);
    }
    let recordings = plume.recordings.list();
    let mut again = SubmenuBuilder::new(app, lang.pick("Retranscrire un enregistrement", "Transcribe a recording again")).enabled(!recordings.is_empty());
    for recording in recordings.iter().take(10) {
        let name = recording.path.file_name().unwrap_or_default().to_string_lossy();
        again = again.item(&item(&format!("again:{name}"), &format!("{} · {}", moment(recording.date, lang), length(recording.seconds)), true)?);
    }
    let mut menu = MenuBuilder::new(app);
    if let Some(update) = lock(&plume.update).as_ref() {
        let version = &update.version;
        menu = menu.item(&item("update", lang.pick(&format!("Installer Plume {version}"), &format!("Install Plume {version}")), true)?).separator();
    }
    menu.item(&item("open", lang.pick("Ouvrir Plume", "Open Plume"), true)?)
        .separator()
        .item(&item("paste", lang.pick("Recoller la dernière dictée", "Paste the last dictation again"), !recent.is_empty())?)
        .item(&item("correct", lang.pick("Corriger la dernière dictée…", "Correct the last dictation…"), !recent.is_empty())?)
        .item(&copy.build()?)
        .item(&again.build()?)
        .item(&item("file", lang.pick("Transcrire un fichier…", "Transcribe a file…"), true)?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some(lang.pick("Quitter Plume", "Quit Plume")))?)
        .build()
}

/// "14:02  The first words of the dictation…"
fn title(entry: &HistoryEntry, lang: Lang) -> String {
    const LENGTH: usize = 48;
    let text = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let more = if unicode::count(&text) > LENGTH { "…" } else { "" };
    let cancelled = if entry.kind() == Kind::Cancelled { lang.pick("Annulée · ", "Cancelled · ") } else { "" };
    format!("{}  {cancelled}{}{more}", local(entry.date).format("%H:%M"), unicode::prefix(&text, LENGTH).trim_end())
}

fn local(date: DateTime<Utc>) -> DateTime<Local> {
    date.into()
}

/// "14:02" today, "24/12 14:02" before.
fn moment(date: DateTime<Local>, lang: Lang) -> String {
    let day = if date.date_naive() == Local::now().date_naive() { "" } else { lang.pick("%d/%m ", "%b %-d, ") };
    date.format(&format!("{day}%H:%M")).to_string()
}

/// "12 s", "1 min 05 s".
fn length(seconds: f64) -> String {
    match seconds.round() as u64 {
        seconds @ 0..60 => format!("{seconds} s"),
        seconds => format!("{} min {:02} s", seconds / 60, seconds % 60),
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let builder = TrayIconBuilder::with_id(ID);
    let builder = if TEMPLATE { builder.icon_templated(icon(Activity::Idle)) } else { builder.icon(icon(Activity::Idle)) };
    builder
        .tooltip("Plume")
        .menu(&menu(app)?)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| chosen(app, event.id().as_ref()))
        .build(app)?;
    Ok(())
}

/// The history or the recordings changed: the menu too.
pub fn refresh(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let (Some(tray), Ok(menu)) = (handle.tray_by_id(ID), menu(&handle)) {
            let _ = tray.set_menu(Some(menu));
        }
    });
}

pub fn set_activity(app: &AppHandle, activity: Activity) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(ID) {
            let _ = if TEMPLATE { tray.set_icon_templated(Some(icon(activity))) } else { tray.set_icon(Some(icon(activity))) };
        }
    });
}

fn chosen(app: &AppHandle, id: &str) {
    let plume = plume(app);
    match id.split_once(':').unwrap_or((id, "")) {
        ("open", _) => crate::show_main(app),
        ("update", _) => {
            std::thread::spawn(move || crate::updater::install(&plume));
        }
        // The menu closes and the app in front takes the keyboard back.
        ("paste", _) => controller::paste_last(&plume, Duration::from_millis(250)),
        ("correct", _) => {
            crate::show_main(app);
            let _ = app.emit_to("main", "navigate", json!({ "page": "history", "editLatest": true }));
        }
        ("copy", id) => {
            let text = id.parse::<Uuid>().ok().and_then(|id| lock(&plume.history).find(id).map(|entry| entry.text.clone()));
            if let Some(text) = text {
                plume_platform::copy_to_clipboard(&text);
                plume.pill.flash(&plume, plume.lang().pick("Copié", "Copied"), false, 1.4);
            }
        }
        ("again", name) => plume.send(Msg::Transcribe(plume.recordings.dir().join(name), Source::Recording)),
        ("file", _) => crate::commands::transcribe_file(app.clone()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_one_line_with_the_time() {
        let text = "Une première ligne,\nune deuxième ligne, et bien assez de mots pour déborder.";
        let line = format!(r#"{{"id":"{}","date":"2026-12-04T10:00:00Z","app":"Notes","raw":"","text":{},"seconds":3,"latency":0.2,"engine":"Annulée"}}"#, Uuid::new_v4(), json!(text));
        let entry: HistoryEntry = serde_json::from_str(&line).unwrap();
        let hour = local(entry.date).format("%H:%M");
        assert_eq!(title(&entry, Lang::Fr), format!("{hour}  Annulée · Une première ligne, une deuxième ligne, et bien…"));
        assert_eq!((length(12.4), length(65.0)), ("12 s".to_string(), "1 min 05 s".to_string()));
        assert!(!moment(Local::now(), Lang::Fr).contains('/') && moment(Local::now() - chrono::Duration::days(2), Lang::Fr).contains('/'));
    }
}
