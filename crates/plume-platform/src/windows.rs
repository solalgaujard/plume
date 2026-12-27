//! Windows adapter: `keys` hears and presses keys, `text` reads and writes in the app in front, and the rest is here.

mod keys;
mod text;

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Mutex;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::Media::MediaFoundation::{
    MFAudioFormat_PCM, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFStartup, MFSTARTUP_LITE,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE,
    MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};

use plume_core::lock;

use crate::{AppInfo, FrontApp, Permission, PermissionKind};

pub use keys::InputListener;
pub use text::{char_before_cursor, copy_to_clipboard, describe_focus, focused_text, insert_text, read_keyboard_layout, selected_text, selected_text_by_copy, set_accessibility_tree};

// ---------------------------------------------------------------------------------------------------------------
// Front app
// ---------------------------------------------------------------------------------------------------------------

pub fn front_app() -> FrontApp {
    unsafe {
        let window: HWND = GetForegroundWindow();
        if window.0.is_null() {
            return FrontApp::default();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let mut title = [0u16; 512];
        let length = GetWindowTextW(window, &mut title).max(0) as usize;
        let path = process_path(pid).unwrap_or_default();
        let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
        FrontApp {
            id: file.to_lowercase(),
            name: display_name(file),
            window_title: String::from_utf16_lossy(&title[..length]),
            pid,
        }
    }
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// `WindowsTerminal.exe` reads better as "WindowsTerminal": the executable name without its extension.
fn display_name(file: &str) -> String {
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------------------------

pub fn permission(_kind: PermissionKind) -> Permission {
    // Windows has no per-app prompt for desktop apps; a microphone blocked in the privacy settings shows
    // up as a recording error.
    Permission::Granted
}

pub fn request_permission(kind: PermissionKind) {
    open_permission_settings(kind);
}

pub fn open_permission_settings(kind: PermissionKind) {
    if kind == PermissionKind::Microphone {
        let _ = hidden("cmd").args(["/C", "start", "", "ms-settings:privacy-microphone"]).spawn();
    }
}

/// A command that runs without a window. Plume has no console: a console program started the plain way gets a
/// console window of its own, which flashes on the screen and takes the keyboard focus from the app the person
/// is writing in. Every command of this file goes through here (a test below reads the file to make sure).
fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn fn_key_does_nothing() -> Option<bool> {
    None
}

// ---------------------------------------------------------------------------------------------------------------
// System volume
// ---------------------------------------------------------------------------------------------------------------

static DUCKED: Mutex<Option<f32>> = Mutex::new(None);

fn endpoint_volume() -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

pub fn duck_volume() {
    let mut ducked = lock(&DUCKED);
    if ducked.is_some() {
        return;
    }
    let Some(endpoint) = endpoint_volume() else { return };
    unsafe {
        let Ok(volume) = endpoint.GetMasterVolumeLevelScalar() else { return };
        if volume <= 0.02 {
            return;
        }
        *ducked = Some(volume);
        let _ = endpoint.SetMasterVolumeLevelScalar(volume * 0.25, std::ptr::null());
    }
}

pub fn restore_volume() {
    let Some(volume) = lock(&DUCKED).take() else { return };
    if let Some(endpoint) = endpoint_volume() {
        unsafe {
            let _ = endpoint.SetMasterVolumeLevelScalar(volume, std::ptr::null());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// System facts
// ---------------------------------------------------------------------------------------------------------------

pub fn system_locale() -> String {
    let mut buffer = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    let length = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buffer) };
    if length > 1 {
        String::from_utf16_lossy(&buffer[..length as usize - 1])
    } else {
        "en-US".into()
    }
}

pub fn os_version() -> String {
    // Asked once: the answer does not change, and the app asks every time it describes the system.
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            // `ver` prints "Microsoft Windows [Version 10.0.26100.2314]"; Windows 11 starts at build 22000.
            let output = hidden("cmd").args(["/C", "ver"]).output().ok();
            let text = output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let build = text.rsplit('.').nth(1).and_then(|b| b.parse::<u32>().ok());
            match build {
                Some(build) if build >= 22_000 => format!("Windows 11 ({build})"),
                Some(build) => format!("Windows 10 ({build})"),
                None => "Windows".into(),
            }
        })
        .clone()
}

pub fn spelling_known(word: &str, languages: &[&str]) -> Option<bool> {
    use windows::Win32::Globalization::{ISpellCheckerFactory, SpellCheckerFactory};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let text = HSTRING::from(word);
        let mut asked = false;
        for language in languages {
            // The checker wants a full tag.
            let tag = HSTRING::from(match *language {
                "en" => "en-US".into(),
                language => format!("{language}-{}", language.to_uppercase()),
            });
            if !factory.IsSupported(&tag).map(|b| b.as_bool()).unwrap_or(false) {
                continue;
            }
            let Ok(checker) = factory.CreateSpellChecker(&tag) else { continue };
            let Ok(errors) = checker.Check(&text) else { continue };
            asked = true;
            // S_FALSE (no next error) comes back as Ok(None)-like: an Err or an empty slot both mean "no error".
            let mut next = None;
            let status = errors.Next(&mut next);
            if status.0 != 0 || next.is_none() {
                return Some(true);
            }
        }
        asked.then_some(false)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Apps of this machine
// ---------------------------------------------------------------------------------------------------------------

/// Windows has no cheap way to say whether an executable name is installed: every rule is shown as present.
pub fn app_info(id: &str) -> Option<AppInfo> {
    Some(AppInfo { id: id.to_string(), name: display_name(id), icon: None })
}

unsafe extern "system" fn collect_window(window: HWND, lparam: LPARAM) -> windows::core::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, IsWindowVisible};
    let apps = &mut *(lparam.0 as *mut Vec<AppInfo>);
    if IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if let Some(path) = process_path(pid) {
            let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
            let id = file.to_lowercase();
            if !id.is_empty() && !apps.iter().any(|a| a.id == id) {
                apps.push(AppInfo { name: display_name(file), id, icon: None });
            }
        }
    }
    true.into()
}

/// The apps that have a visible window with a title.
pub fn running_apps() -> Vec<AppInfo> {
    let mut apps: Vec<AppInfo> = Vec::new();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(collect_window), LPARAM(&mut apps as *mut _ as isize));
    }
    apps
}

// ---------------------------------------------------------------------------------------------------------------
// Sound of a file
// ---------------------------------------------------------------------------------------------------------------

/// Media Foundation reads what Windows can play. The sound is written as it is: its rate and channels are converted later.
pub fn convert_to_wav(from: &Path, to: &Path) -> bool {
    decode(from, to).inspect_err(|error| log::warn!("a file {:?} cannot be read: {error}", from.extension().unwrap_or_default())).is_ok()
}

/// Writes the sound of a file in 16-bit samples, as it is read: that of a film does not fit in the memory.
fn decode(from: &Path, to: &Path) -> windows::core::Result<()> {
    const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(from), None)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(AUDIO, true)?;
        let samples = MFCreateMediaType()?;
        samples.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        samples.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        samples.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        reader.SetCurrentMediaType(AUDIO, None, &samples)?;
        let kind = reader.GetCurrentMediaType(AUDIO)?;
        let (channels, rate) = (kind.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?, kind.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?);
        // Uncompressed (1), channels, rate, bytes per second, bytes per frame, 16 bits.
        let format = [1 | (channels << 16), rate, rate * channels * 2, (channels * 2) | (16 << 16)].map(u32::to_le_bytes);
        let header = |sound: u32| {
            [b"RIFF".as_slice(), &(sound + 36).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), format.as_flattened(), b"data", &sound.to_le_bytes()].concat()
        };

        let mut wav = BufWriter::new(File::create(to)?);
        wav.write_all(&header(0))?;
        let mut written = 0;
        loop {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                wav.write_all(std::slice::from_raw_parts(data, length as usize))?;
                buffer.Unlock()?;
                written += length;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                wav.seek(SeekFrom::Start(0))?;
                wav.write_all(&header(written))?;
                return Ok(wav.flush()?);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A console program started without `hidden` opens a console window in front of the person's app.
    #[test]
    fn every_command_runs_without_a_window() {
        let source = [include_str!("windows.rs"), include_str!("windows/keys.rs"), include_str!("windows/text.rs")].concat();
        let plain = ["Command", "::new("].concat();
        let uses: Vec<usize> = source.match_indices(&plain).map(|(i, _)| i).collect();
        assert_eq!(uses.len(), 1, "a command is started outside `hidden`");
        let helper = source.find("fn hidden(").expect("the `hidden` helper");
        assert!(uses[0] > helper && uses[0] - helper < 400, "the only plain command must be the one inside `hidden`");
    }

    #[test]
    fn the_version_of_windows_is_read() {
        let version = os_version();
        assert!(version.starts_with("Windows 1"), "{version}");
    }

    #[test]
    fn executable_names() {
        assert_eq!(display_name("code.exe"), "Code");
        assert_eq!(display_name("WindowsTerminal.exe"), "WindowsTerminal");
        assert_eq!(display_name(""), "");
    }
}
