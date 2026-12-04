//! The feather in the menu bar (the notification area on Windows) and its menu: paste or correct the last
//! dictation, copy a recent one, transcribe a recording again, language, open the window.

use plume_core::date::Timestamp;
use plume_core::spoken_language;
use tauri::image::Image;
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Wry};

use crate::controller::Msg;
use crate::glyph::{self, Dot};
use crate::state::{lock, plume, Activity};

const ID: &str = "plume";
/// The menu bar icon: 18 points, drawn at twice the density for Retina screens.
const POINTS: u32 = 18;
const DENSITY: u32 = 2;

fn icon(activity: Activity) -> Image<'static> {
    let dot = match activity {
        Activity::Idle => Dot::None,
        Activity::Listening => Dot::Filled,
        Activity::Processing => Dot::Ring,
    };
    // A template image on Mac (the system colours it); white on Windows, whose taskbar is dark by default.
    let color = if cfg!(target_os = "macos") { [0, 0, 0] } else { [255, 255, 255] };
    Image::new_owned(glyph::rgba(POINTS, DENSITY, dot, color), POINTS * DENSITY, POINTS * DENSITY)
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let plume = plume(app);
    let lang = plume.lang();
    let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
    let settings = plume.settings();
    let now = Timestamp::now();

    let history = lock(&plume.history);
    let has_last = history.last_pasteable().is_some();
    let mut recent = SubmenuBuilder::new(app, t("Copier une dictée récente", "Copy a recent dictation"));
    for entry in history.items().iter().filter(|e| !e.command).take(15) {
        let id = format!("copy:{}", plume_core::json::uuid_string(&entry.id));
        recent = recent.item(&MenuItemBuilder::with_id(id, entry.menu_title(48, &plume.calendar, lang)).build(app)?);
    }
    let recent_empty = history.items().is_empty();
    drop(history);

    let recordings = plume.recordings.list();
    let mut again = SubmenuBuilder::new(app, t("Retranscrire un enregistrement", "Transcribe a recording again"));
    for (index, recording) in recordings.iter().take(10).enumerate() {
        let title = format!(
            "{} · {}",
            plume_core::formats::moment(recording.date, now, &plume.calendar, lang),
            plume_core::formats::duration(recording.seconds)
        );
        again = again.item(&MenuItemBuilder::with_id(format!("again:{index}"), title).build(app)?);
    }

    let mut language = SubmenuBuilder::new(app, t("Langue dictée", "Spoken language"));
    for (code, _, _) in spoken_language::CHOICES {
        let item = CheckMenuItemBuilder::with_id(format!("lang:{code}"), spoken_language::label(code, lang))
            .checked(settings.language == *code)
            .build(app)?;
        language = language.item(&item);
    }

    MenuBuilder::new(app)
        .item(&MenuItemBuilder::with_id("open", t("Ouvrir Plume", "Open Plume")).build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("paste", t("Recoller la dernière dictée", "Paste the last dictation again")).enabled(has_last).build(app)?)
        .item(&MenuItemBuilder::with_id("correct", t("Corriger la dernière dictée…", "Correct the last dictation…")).enabled(has_last).build(app)?)
        .item(&recent.enabled(!recent_empty).build()?)
        .item(&again.enabled(!recordings.is_empty()).build()?)
        .separator()
        .item(&language.build()?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some(t("Quitter Plume", "Quit Plume")))?)
        .build()
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let builder = TrayIconBuilder::with_id(ID);
    let builder = if cfg!(target_os = "macos") { builder.icon_templated(icon(Activity::Idle)) } else { builder.icon(icon(Activity::Idle)) };
    builder
        .tooltip("Plume")
        .menu(&menu(app)?)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .build(app)?;
    Ok(())
}

/// Rebuilds the menu: the history, the recordings or the language changed.
pub fn refresh(app: &AppHandle) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if let (Some(tray), Ok(menu)) = (app.tray_by_id(ID), menu(&app)) {
            let _ = tray.set_menu(Some(menu));
        }
    });
}

pub fn set_activity(app: &AppHandle, activity: Activity) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(tray) = app.tray_by_id(ID) {
            let _ = if cfg!(target_os = "macos") {
                tray.set_icon_templated(Some(icon(activity)))
            } else {
                tray.set_icon(Some(icon(activity)))
            };
        }
    });
}

fn on_menu(app: &AppHandle, id: &str) {
    let plume = plume(app);
    match id.split_once(':').unwrap_or((id, "")) {
        ("open", _) => crate::show_main(app),
        // A short wait: the menu must close and the app in front get the keyboard back.
        ("paste", _) => plume.send(Msg::PasteLast { delay: std::time::Duration::from_millis(250) }),
        ("correct", _) => {
            crate::show_main(app);
            let _ = app.emit_to("main", "navigate", serde_json::json!({ "page": "history", "editLatest": true }));
        }
        ("copy", uuid) => {
            let text = lock(&plume.history).items().iter().find(|e| plume_core::json::uuid_string(&e.id) == uuid).map(|e| e.text.clone());
            if let Some(text) = text {
                plume_platform::copy_to_clipboard(&text);
                let lang = plume.lang();
                plume.pill.flash(&plume, lang.pick("Copié", "Copied"), false, 1.4);
            }
        }
        ("again", index) => {
            if let Some(recording) = index.parse::<usize>().ok().and_then(|i| plume.recordings.list().into_iter().nth(i)) {
                plume.send(Msg::Retranscribe(recording.path));
            }
        }
        ("lang", code) => {
            lock(&plume.settings).update(|s| s.language = code.to_string());
            plume.emit("settings_changed", plume.settings().to_json());
            refresh(app);
        }
        _ => {}
    }
}
