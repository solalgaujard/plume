/**
 * Contract between the Plume interface (this web app) and the Plume engine (Rust, Tauri 2).
 *
 * Rules
 * - Data types keep the exact JSON keys of the files written by the Swift app (`settings.json`, the lines of
 *   `history.jsonl`, `stats.json`, `revue.json`), because the Rust core reads those files as they are.
 *   Two keys are new in Plume 2 and must be tolerated by the core with a default when missing:
 *   `transcriptionModel` and `interfaceLanguage` (see `Settings`).
 * - One read of the whole state at startup (`get_state`), then events for what changes.
 *   Commands are snake_case and do one thing each. The engine owns the logic: the interface never recomputes
 *   what the engine knows (today's figures, what a correction teaches, which hotkeys exist on this system).
 * - Whatever depends on the operating system comes from the engine (`SystemInfo`).
 * - Tauri serialises command arguments as an object; argument names below are camelCase, as Tauri 2 expects
 *   by default (`#[tauri::command(rename_all = "camelCase")]` is the default for args).
 *
 * What the engine does for the windows
 * - Main window (`index.html`): 940×660 by default, at least 820×560. macOS: transparent window, title bar merged
 *   (`titleBarStyle: "Overlay"`, hidden title), traffic lights centred 16 pt from the top, inside the top 32 pt strip
 *   (the page marks it `data-tauri-drag-region`). Windows: decorated window, system title bar.
 * - The interface sets on `<html>`: `data-theme` (`light` / `dark`, absent for « Système »), `data-platform`
 *   (`macos` / `windows`) and `data-glass` (`true` / `false`), from `SystemInfo` and `Settings`. The engine also applies
 *   `appearance` to the native window (so the system glass and menus follow the theme).
 * - Glass (macOS 26+, `SystemInfo.glass`): a system glass panel behind the web view, at x 8, y 32, width 208 pt,
 *   bottom inset 8 pt, corner radius 12 pt (it follows the window height). The page leaves that rectangle transparent
 *   and paints its paper everywhere else.
 * - Pill window (`pill.html`): `PILL_WINDOW` (480×84 pt), borderless, transparent, no shadow, always on top (status bar
 *   level, all spaces, full screen), never focused, ignores the mouse; placed at the bottom centre of the visible frame
 *   of the screen under the mouse (an active pill stays on its screen). The engine hit-tests the mouse against the
 *   zones from `pill_set_zones` (smallest zone wins) and sends `pill_pointer`; it performs the action on release when
 *   released on the zone that was pressed. With glass, a system glass view follows `pill_set_shape`.
 *
 * Changelog (bump `CONTRACT_VERSION` and write a line for every change after the first release)
 * - 1: first version (2026-12-04). Same day, before any engine code: Windows hotkeys are `ctrlWin` and
 *   `rightControl` only (`rightAlt` and `rightCtrl` removed: right Alt is AltGr); on Windows the command modifier is
 *   `shift` and « paste last » is Alt+Shift+V.
 */

export const CONTRACT_VERSION = 1;

// ─── Files of the Swift app (exact JSON keys) ──────────────────────────────────────────────────────────────

/** Hold-to-dictate key. macOS values are the Swift ones; `ctrlWin` is new in Plume 2 (Windows). */
export type HotkeyId =
  | 'fn' | 'rightOption' | 'rightCommand' | 'rightControl' // macOS
  | 'ctrlWin' // Windows (default); right Control is `rightControl` on both systems. No right Alt: it is AltGr on
  // French and German keyboards.
  ;

export type Appearance = 'system' | 'light' | 'dark';
/** AI engine. `off` = rules only. */
export type Engine = 'off' | 'claudeCode' | 'claude' | 'local';
/** Writing style, chosen from the app in front. */
export type Style = 'code' | 'chat' | 'email' | 'neutral';
/** New in Plume 2. `auto` lets the engine choose from the measured speed of this machine. */
export type TranscriptionModel = 'auto' | 'large' | 'medium' | 'small';
/** New in Plume 2. `system` follows `SystemInfo.locale`. */
export type InterfaceLanguage = 'system' | 'fr' | 'en';

/** `settings.json` → `fixes[]`. `id` is an uppercase UUID string (Swift `UUID` encoding). */
export interface WordFix {
  id: string;
  from: string;
  to: string;
  /** Learned automatically (retouch, history or review): can be forgotten. */
  learned?: boolean | null;
  /** Where it was learned: "retouche", "historique", "revue". */
  source?: string | null;
}

/** `settings.json` → `snippets[]`. */
export interface Snippet {
  id: string;
  trigger: string;
  text: string;
}

/** `settings.json` → `appRules[]`. `bundleID` is the macOS bundle id, or the executable name on Windows. */
export interface AppRule {
  id: string;
  bundleID: string;
  name: string;
  style: Style;
}

/** `settings.json`, exact keys of the Swift `Settings` (plus the two new keys marked below). */
export interface Settings {
  hotkey: HotkeyId;
  appearance: Appearance;
  /** "fr", "en", "de", "fr+en", "fr+en+de" or "auto". */
  language: string;
  /** Engine of the faithful tone. */
  engine: Engine;
  /** Engine of the polished tone and of command mode. */
  polishEngine: Engine;
  /** AI on or off, per style (key = `Style`). Missing key = on. */
  aiForStyle: Record<string, boolean>;
  vocabulary: string[];
  fixes: WordFix[];
  snippets: Snippet[];
  appRules: AppRule[];
  sounds: boolean;
  duckVolume: boolean;
  /** Absent or null = system microphone. */
  microphoneUID?: string | null;
  smartSpacing: boolean;
  keepClipboard: boolean;
  spokenCommands: boolean;
  localURL: string;
  localModel: string;
  /** Polished tone, per style (key = `Style`). Missing key = faithful. */
  polishForStyle: Record<string, boolean>;
  autoLearn: boolean;
  idlePill: boolean;
  autoReview: boolean;
  seededDefaults: number;
  /** New in Plume 2. Default `auto`. */
  transcriptionModel?: TranscriptionModel;
  /** New in Plume 2. Default `system`. */
  interfaceLanguage?: InterfaceLanguage;
}

/** One line of `history.jsonl` (a dictation). Dates are ISO 8601 strings without fractional seconds. */
export interface HistoryEntry {
  id: string;
  date: string;
  app: string;
  raw: string;
  text: string;
  /** Spoken duration, in seconds. */
  seconds: number;
  /** Wait after the end of the dictation, in seconds (0 = unknown). */
  latency: number;
  /** "Annulée" marks a cancelled dictation, "Retranscription" a re-transcribed recording. */
  engine: string;
  command: boolean;
  /** What the AI did: "appliquée…", "écartée (…)", "en échec (…)". Absent = AI not asked. */
  ia?: string | null;
  style?: string | null;
  sid?: string | null;
}

/** `stats.json`: counters since the first day. They do not depend on the history (which keeps 5 000 entries). */
export interface LifetimeStats {
  words: number;
  seconds: number;
  dictations: number;
  /** ISO 8601. */
  since?: string | null;
}

/** `revue.json` → `items[]`. Values of `kind`, `confidence` and `status` are the French strings of the file. */
export interface ReviewSuggestion {
  id: string;
  /** "mot" or "correction". */
  kind: string;
  from?: string | null;
  to: string;
  reason: string;
  example?: string | null;
  /** "haute", "moyenne", "basse". */
  confidence: string;
  /** "appliquée", "proposée", "refusée", "annulée". */
  status: string;
  date: string;
}

/** `revue.json`. */
export interface ReviewState {
  lastRun?: string | null;
  lastSummary?: string | null;
  items: ReviewSuggestion[];
}

// ─── Runtime types (not stored in a file) ──────────────────────────────────────────────────────────────────

export type Platform = 'macos' | 'windows';

/**
 * A key as the interface draws it on a key cap. The interface translates the named ones (`escape` is « Échap » in
 * French); any other string is shown as it is ("V", "F5").
 */
export type KeyToken =
  | 'fn' | 'ctrl' | 'cmd' | 'option' | 'alt' | 'win' | 'shift' | 'space' | 'escape' | 'enter'
  | 'rightOption' | 'rightCommand' | 'rightControl'
  | (string & {});

/** A hold-to-dictate key offered on this system. Its name in the menu is translated by the interface from `id`. */
export interface HotkeyOption {
  id: HotkeyId;
  /** What a key cap shows for it, e.g. ['fn'] on Mac, ['ctrl', 'win'] on Windows. */
  keys: KeyToken[];
  /** Held together with the hotkey, switches to command mode: Ctrl on Mac (Option with right Control), Shift on Windows. */
  commandModifier: KeyToken;
}

export type PermissionKind = 'microphone' | 'accessibility';

/** A Whisper model the engine can use. */
export interface ModelInfo {
  id: Exclude<TranscriptionModel, 'auto'>;
  installed: boolean;
  /** Download size, in MB. */
  sizeMB: number;
  /**
   * Measured on this machine: seconds of audio transcribed per second (e.g. 11 = a 6 s dictation in 0.56 s).
   * Null = not measured yet.
   */
  speed: number | null;
}

export interface InputDevice {
  uid: string;
  name: string;
}

/** Everything that depends on the operating system. Sent once in `get_state`, then on `system_changed`. */
export interface SystemInfo {
  platform: Platform;
  /** OS version, as shown in the diagnostic ("macOS 26.1", "Windows 11 24H2"). */
  osVersion: string;
  /** App version, e.g. "2.0.0 (12)". */
  version: string;
  /** BCP 47 locale of the system, used when `interfaceLanguage` is `system` (e.g. "fr-FR"). */
  locale: string;
  /** True on macOS 26+: a system glass panel sits behind the sidebar and behind the pill. */
  glass: boolean;
  /** System-dependent shortcuts, as key tokens. */
  shortcuts: {
    /** Modifier of the window shortcuts (Cmd+1…8, Cmd+F): 'cmd' on Mac, 'ctrl' on Windows. */
    primary: KeyToken;
    /** Paste the last dictation again: ['ctrl','cmd','V'] on Mac, ['alt','shift','V'] on Windows (Ctrl+Alt is AltGr). */
    pasteLast: KeyToken[];
    /** Cancel a dictation. */
    cancel: KeyToken[];
  };
  /** Hotkeys offered on this system, in menu order. */
  hotkeys: HotkeyOption[];
  /** Permissions this system asks for (microphone and accessibility on Mac, microphone alone on Windows). */
  permissions: PermissionKind[];
  /** Input devices. */
  microphones: InputDevice[];
  /** Whisper models, with their measured speed. */
  models: ModelInfo[];
  /** Model chosen by `auto` on this machine. */
  autoModel: Exclude<TranscriptionModel, 'auto'>;
  /** Number of recordings kept on disk. */
  recordingsKept: number;
  /** Plume opens when the session starts. */
  launchAtLogin: boolean;
  /** Claude Code found on this machine (the subscription engine and the daily review need it). */
  claudeCode: boolean;
  /** An Anthropic API key is stored (in the Keychain / Credential Manager). The key itself never reaches the UI. */
  apiKeySet: boolean;
}

/** Where transcription stands (Swift `WhisperState`). */
export type TranscriptionState =
  | { state: 'loading' }
  | { state: 'downloading'; percent: number }
  | { state: 'ready' }
  | { state: 'failed'; message: string };

/** Live status of the engine. Sent in `get_state`, then on `status_changed`. */
export interface Status {
  /** One value per kind listed in `SystemInfo.permissions`. */
  permissions: Partial<Record<PermissionKind, boolean>>;
  transcription: TranscriptionState;
  /** The hotkey listener is running. */
  hotkeyActive: boolean;
  activity: 'idle' | 'listening' | 'processing';
}

/** Figures of the home page. `today` is computed by the engine (dictations inserted since midnight). */
export interface Stats {
  lifetime: LifetimeStats;
  today: LifetimeStats;
}

/** Review state plus whether a review is running. */
export interface Review {
  state: ReviewState;
  running: boolean;
}

/** The whole state, read once at startup. */
export interface AppState {
  contract: number;
  system: SystemInfo;
  status: Status;
  settings: Settings;
  /** Most recent first, at most 5 000. */
  history: HistoryEntry[];
  stats: Stats;
  review: Review;
}

/** One line of the engine log (`dictee.log`), without dictation text. */
export interface LogEntry {
  ts: string;
  level: 'debug' | 'info' | 'warning' | 'error' | 'fault';
  cat: string;
  msg: string;
  /** "File.rs:120 function". */
  at: string;
  ctx?: Record<string, string> | null;
}

/** Time spent in each step of one recent dictation (new in Plume 2), in seconds. */
export interface StageTiming {
  /** Same id as the history entry, when it is still in the history. */
  id: string;
  date: string;
  /** Spoken duration. */
  audio: number;
  /** Transcription of what was left after the end of speech. */
  transcription: number;
  /** AI clean-up (0 when the AI was not used). */
  ai: number;
  /** Total wait between the end of speech and the inserted text. */
  total: number;
}

/** Read when the Diagnostic page opens. */
export interface Diagnostics {
  /** Warnings and errors of the last 7 days, most recent first, at most 200. */
  errors: LogEntry[];
  crashes: number;
  /** Last dictations, most recent first, at most 20. */
  timings: StageTiming[];
}

/** An app found on this machine, for the « Type de chaque app » list. */
export interface AppInfo {
  bundleID: string;
  name: string;
  /** PNG data URL of the app icon (32×32 px), or null. */
  icon: string | null;
}

/** Answer of `list_apps`. */
export interface AppsReport {
  /** For every `bundleID` of `settings.appRules`: installed or not, and its icon. */
  rules: Record<string, { installed: boolean; icon: string | null }>;
  /** Apps running now that are not in the rules yet, sorted by name. */
  running: AppInfo[];
}

/** Answer of `correct_dictation`. */
export interface CorrectionResult {
  /** The updated entry. */
  entry: HistoryEntry;
  /** Words newly learned (empty when nothing was learned). */
  learned: string[];
  /** Number of corrections found between the old and the new text. */
  corrections: number;
}

/** Answer of `try_cleanup`. */
export interface TrialResult {
  text: string;
  seconds: number;
  /** Engine used, as `Engine`. */
  engine: Engine;
  /** What the AI did: 'applied', 'discarded', 'failed', 'unused'. */
  outcome: 'applied' | 'discarded' | 'failed' | 'unused';
  /** Reason given by the guard, when `discarded` or `failed`. */
  detail?: string;
}

export type ReviewAction = 'accept' | 'reject' | 'undo';
export type SystemPane = 'microphone' | 'accessibility' | 'keyboard';
export type FolderKind = 'logs' | 'recordings';
export type Page = 'home' | 'history' | 'dictionary' | 'snippets' | 'ai' | 'improvement' | 'settings' | 'diagnostics';

// ─── Window: commands ──────────────────────────────────────────────────────────────────────────────────────

/**
 * Commands of the main window. Key = Tauri command name; `args` = invoke arguments; `result` = resolved value.
 * A command that fails rejects with a string (shown as it is, so the engine writes it in the interface language).
 */
export interface Commands {
  /** Whole state, read once at startup. */
  get_state: { args: undefined; result: AppState };
  /** Merge these keys into `settings.json`, write it, and return the full settings (also sent as `settings_changed`). */
  update_settings: { args: { patch: Partial<Settings> }; result: Settings };
  /** Ask the OS for a permission (shows the system prompt when it can). */
  request_permission: { args: { kind: PermissionKind }; result: void };
  /** Open the system settings at this pane. */
  open_system_settings: { args: { pane: SystemPane }; result: void };
  /** Put this text on the clipboard. */
  copy_text: { args: { text: string }; result: void };
  /** Paste this text into the app that was in front before Plume (hides the window first). */
  paste_text: { args: { text: string }; result: void };
  /** Save a hand correction of a dictation and learn the names it fixes. */
  correct_dictation: { args: { id: string; text: string }; result: CorrectionResult };
  /** Remove a dictation from the history (its figures stay counted). Returns its index, to restore it. */
  remove_dictation: { args: { id: string }; result: { index: number } };
  /** Put a removed dictation back at its place. */
  restore_dictation: { args: { entry: HistoryEntry; index: number }; result: void };
  /** Erase the kept dictations and their archives. Counters stay. */
  clear_history: { args: undefined; result: void };
  /** Run the daily review now; resolves with its summary. Progress comes as `review_changed`. */
  run_review: { args: undefined; result: string };
  /** Accept, reject or undo one review suggestion. */
  review_action: { args: { id: string; action: ReviewAction }; result: void };
  /** Forget a correction learned from a hand edit (and its word, if it was added with it). */
  unlearn: { args: { from: string | null; to: string }; result: void };
  /** Run the clean-up on a typed sentence, with the current settings, for this style. */
  try_cleanup: { args: { text: string; style: Style }; result: TrialResult };
  /** Store the Anthropic API key in the system keychain (empty string removes it). */
  set_api_key: { args: { key: string }; result: void };
  /** Open Plume when the session starts, or not. */
  set_launch_at_login: { args: { on: boolean }; result: void };
  /** Installed state and icons of the apps of `appRules`, and the apps running now. */
  list_apps: { args: undefined; result: AppsReport };
  /** Warnings, errors, crashes and stage timings, for the Diagnostic page. */
  get_diagnostics: { args: undefined; result: Diagnostics };
  /** Build the diagnostic report (no dictation text) and put it on the clipboard. */
  copy_report: { args: undefined; result: void };
  /** Open a folder in Finder / Explorer. */
  open_folder: { args: { kind: FolderKind }; result: void };
  /** Download a transcription model (progress comes as `system_changed` / `status_changed`). */
  download_model: { args: { id: Exclude<TranscriptionModel, 'auto'> }; result: void };
}

// ─── Window: events ────────────────────────────────────────────────────────────────────────────────────────

/** Events the main window listens to. Key = Tauri event name; value = payload. */
export interface Events {
  /** Permissions, transcription state, hotkey listener or activity changed. */
  status_changed: Status;
  /** Settings changed outside the window (menu bar, learning, review) or after `update_settings`. */
  settings_changed: Settings;
  /** A system fact changed (microphones, models, glass, launch at login, API key). */
  system_changed: SystemInfo;
  /** A new dictation was added (it goes first). */
  history_added: HistoryEntry;
  /** A dictation was replaced (correction, restore). */
  history_updated: HistoryEntry;
  /** A dictation left the history. */
  history_removed: { id: string };
  /** The whole history was replaced (clear, archive). */
  history_reset: HistoryEntry[];
  /** Figures changed. */
  stats_changed: Stats;
  /** Review state or running flag changed. */
  review_changed: Review;
  /** Open a page (menu bar). `editLatest`: open the last dictation in correction mode. */
  navigate: { page: Page; editLatest?: boolean };
}

// ─── Pill: commands and events ─────────────────────────────────────────────────────────────────────────────

/**
 * The pill window. The engine owns it: a borderless, transparent, always-on-top window that never takes focus,
 * of a fixed size (`PILL_WINDOW`), placed at the bottom centre of the screen where the mouse is.
 * The window lets the mouse through (ignore cursor events): the engine watches the mouse itself, hit-tests it
 * against the zones the pill declares, and sends hover and press as events. The action of a zone is performed by
 * the engine on release, if released on the zone that was pressed (like a button).
 */
export const PILL_WINDOW = { width: 480, height: 84 } as const;

export type PillAction = 'start' | 'finish' | 'cancel' | 'dismiss';

export type PillPhase =
  | { kind: 'hidden' }
  | { kind: 'idle' }
  | { kind: 'listening'; handsFree: boolean; command: boolean; /** ms since epoch */ since: number }
  | { kind: 'processing'; command: boolean }
  | { kind: 'message'; text: string; isError: boolean };

/** A rectangle in CSS pixels, origin at the top-left of the pill window. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PillZone {
  action: PillAction;
  rect: Rect;
  /** Accessible name, in the interface language. */
  label: string;
}

/** Shape of the pill, for the system glass that follows it behind the web view (macOS). */
export interface PillShape extends Rect {
  radius: number;
  /** 0 when hidden, 1 when shown (the glass fades with the pill). */
  opacity: number;
}

export interface PillCommands {
  /** State at startup: phase, glass, keys to show, interface language. */
  get_pill_state: { args: undefined; result: PillState };
  /** The clickable zones changed (sent on every change, an empty list included). */
  pill_set_zones: { args: { zones: PillZone[] }; result: void };
  /** Shape of the pill: sent on every animation frame while it changes size, then once at rest. */
  pill_set_shape: { args: { shape: PillShape }; result: void };
}

export interface PillState {
  phase: PillPhase;
  glass: boolean;
  /** The hotkey, as shown in « Clique ou maintiens Fn pour dicter ». */
  hotkey: KeyToken[];
  platform: Platform;
  locale: string;
  interfaceLanguage: InterfaceLanguage;
}

export interface PillEvents {
  /** The phase changed. */
  pill_phase: PillPhase;
  /** Microphone level, 0…1, about 30 times per second while listening. */
  pill_level: { level: number };
  /** Mouse over a zone (or null), and the zone being pressed (or null). */
  pill_pointer: { hover: PillAction | null; pressed: PillAction | null };
  /** Glass, hotkey or language changed. */
  pill_config: Omit<PillState, 'phase'>;
}

// ─── Adapter ───────────────────────────────────────────────────────────────────────────────────────────────

export type Unlisten = () => void;

/** What both adapters (Tauri and mock) implement. */
export interface Backend {
  readonly kind: 'tauri' | 'mock';
  call<K extends keyof Commands>(name: K, ...args: Commands[K]['args'] extends undefined ? [] : [Commands[K]['args']]): Promise<Commands[K]['result']>;
  on<K extends keyof Events>(name: K, handler: (payload: Events[K]) => void): Unlisten;
}

export interface PillBackend {
  readonly kind: 'tauri' | 'mock';
  call<K extends keyof PillCommands>(name: K, ...args: PillCommands[K]['args'] extends undefined ? [] : [PillCommands[K]['args']]): Promise<PillCommands[K]['result']>;
  on<K extends keyof PillEvents>(name: K, handler: (payload: PillEvents[K]) => void): Unlisten;
}
