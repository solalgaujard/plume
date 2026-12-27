/**
 * What the interface and the app (`src-tauri/`) say to each other: the commands, the events and their data.
 *
 * The app owns the logic: what depends on the system or on the history comes from it, already worked out. The whole
 * state is read once (`get_state`), then events say what changed. A command that fails rejects with a sentence, shown
 * as it is.
 */

// ─── Files of the app ──────────────────────────────────────────────────────────────────────────────────────

/** The key held to dictate. Right Control exists on both systems, Ctrl+Windows on Windows, the others on a Mac. */
export type HotkeyId = 'fn' | 'rightOption' | 'rightCommand' | 'rightControl' | 'ctrlWin';
export type Appearance = 'system' | 'light' | 'dark';
/** What cleans a text up. `off`: the local rules only. */
export type Engine = 'off' | 'claudeCode' | 'claude' | 'local';
/** The kind of writing, from the app in front. */
export type Style = 'code' | 'chat' | 'email' | 'neutral';
export type InterfaceLanguage = 'system' | 'fr' | 'en';

export interface WordFix {
  id: string;
  from: string;
  to: string;
  /** Learned by Plume: it can be forgotten. */
  learned?: boolean;
  /** How: "retouche" (edited in the app), "historique", "revue". */
  source?: string;
}

/** A voice shortcut: say the trigger, the text is written. */
export interface Snippet {
  id: string;
  trigger: string;
  text: string;
}

export interface AppRule {
  id: string;
  /** Bundle identifier on a Mac, program on Windows ("code.exe"). */
  bundleID: string;
  name: string;
  style: Style;
}

export interface Settings {
  hotkey: HotkeyId;
  appearance: Appearance;
  /** "auto" (the European languages, recognised by themselves) or a code of `SystemInfo.languages`. */
  language: string;
  interfaceLanguage: InterfaceLanguage;
  /** Engine of the faithful tone. */
  engine: Engine;
  /** Engine of the professional tone and of the command mode. */
  polishEngine: Engine;
  /** Per style: AI on (when missing) or off. */
  aiForStyle: Partial<Record<Style, boolean>>;
  /** Per style: professional tone, or faithful (when missing). */
  polishForStyle: Partial<Record<Style, boolean>>;
  localURL: string;
  localModel: string;
  vocabulary: string[];
  fixes: WordFix[];
  snippets: Snippet[];
  appRules: AppRule[];
  /** None: the microphone of the system. */
  microphoneUID?: string | null;
  sounds: boolean;
  duckVolume: boolean;
  smartSpacing: boolean;
  keepClipboard: boolean;
  spokenCommands: boolean;
  autoLearn: boolean;
  liveWords: boolean;
  autoReview: boolean;
  idlePill: boolean;
  autoUpdate: boolean;
  seededDefaults: number;
}

/** A dictation. Dates are in ISO 8601, durations in seconds. */
export interface HistoryEntry {
  id: string;
  date: string;
  app: string;
  /** What was heard, and what was written. */
  raw: string;
  text: string;
  /** Length of the audio. */
  seconds: number;
  /** Wait after the end of speech (0: unknown). */
  latency: number;
  /** "Annulée" for a cancelled dictation, "Retranscription" for a recording transcribed again, else the engine. */
  engine: string;
  command: boolean;
  /** What the AI did: "appliquée", "écartée (…)", "en échec (…)". Absent: it was not asked. */
  ia?: string;
  style?: string;
  /** Identifier of the dictation in the log. */
  sid?: string;
}

export interface Counters {
  words: number;
  seconds: number;
  dictations: number;
  /** The first dictation counted. */
  since?: string;
}

/** A word to know (`from` is absent) or a correction, found by the daily review. The values are those of the file. */
export interface ReviewSuggestion {
  id: string;
  kind: 'mot' | 'correction';
  from?: string;
  to: string;
  reason: string;
  example?: string;
  confidence: 'haute' | 'moyenne';
  status: 'appliquée' | 'proposée' | 'refusée' | 'annulée';
  date: string;
}

// ─── State of the app ──────────────────────────────────────────────────────────────────────────────────────

/** A key as it is drawn. The interface translates the named ones; any other string is shown as it is ("V"). */
export type KeyToken =
  | 'fn' | 'ctrl' | 'cmd' | 'option' | 'alt' | 'win' | 'shift' | 'space' | 'escape' | 'enter'
  | 'rightOption' | 'rightCommand' | 'rightControl'
  | (string & {});

export interface HotkeyOption {
  id: HotkeyId;
  keys: KeyToken[];
  /** Held with it, turns the dictation into a command. */
  commandModifier: KeyToken;
}

export type PermissionKind = 'microphone' | 'accessibility';

/** What depends on the machine. */
export interface SystemInfo {
  platform: 'macos' | 'windows';
  /** "macOS 27.3", "Windows 11 (26200)". */
  osVersion: string;
  /** Of Plume, and the new one that can be installed. */
  version: string;
  update: string | null;
  /** Language of the system ("fr-FR"). */
  locale: string;
  /** The glass of the system sits behind the sidebar and the pill, which leave their area transparent. */
  glass: boolean;
  shortcuts: { primary: KeyToken; pasteLast: KeyToken[]; cancel: KeyToken[] };
  hotkeys: HotkeyOption[];
  /** The permissions this system asks for. */
  permissions: PermissionKind[];
  /** On a Mac: a short press of Fn does nothing of its own (it can open the emojis). */
  fnKeyFree: boolean | null;
  microphones: { uid: string; name: string }[];
  /** The speech model of the spoken language. */
  model: { name: string; megabytes: number };
  /** What `Settings.language` can be: "auto", then codes. */
  languages: string[];
  recordingsKept: number;
  launchAtLogin: boolean;
  /** Claude Code is on this machine: the subscription engine and the daily review need it. */
  claudeCode: boolean;
  /** An API key is in the keychain. The key itself never comes here. */
  apiKeySet: boolean;
}

export interface Status {
  permissions: Partial<Record<PermissionKind, boolean>>;
  transcription: { state: 'downloading'; percent: number } | { state: 'ready' } | { state: 'failed'; message: string };
  /** The dictation key is listened to. */
  hotkeyActive: boolean;
  activity: 'idle' | 'listening' | 'processing';
}

export interface Stats {
  lifetime: Counters;
  today: Counters;
}

export interface Review {
  running: boolean;
  state: {
    lastRun?: string;
    lastSummary?: string;
    /** Most recent first. */
    items: ReviewSuggestion[];
  };
}

export interface AppState {
  system: SystemInfo;
  status: Status;
  settings: Settings;
  /** Most recent first. */
  history: HistoryEntry[];
  stats: Stats;
  review: Review;
}

/** A line of the log. It never holds the text of a dictation. */
export interface LogEntry {
  ts: string;
  level: 'error' | 'warn' | 'info' | 'debug';
  /** The part of the code that speaks, and the line. */
  cat: string;
  at: string;
  msg: string;
}

/** Seconds spent in each step of a dictation. */
export interface Timing {
  id: string;
  date: string;
  audio: number;
  /** After the end of speech: what was left to transcribe, then the AI (0 when it was not used). */
  transcription: number;
  ai: number;
  /** The whole wait. */
  total: number;
}

/** The last seven days. */
export interface Diagnostics {
  /** Warnings and errors, most recent first. */
  problems: LogEntry[];
  crashes: number;
  /** Of the last dictations, most recent first. */
  timings: Timing[];
}

export interface AppsReport {
  /** For each `bundleID` of `Settings.appRules`. An icon is a data URL. */
  rules: Record<string, { installed: boolean; icon: string | null }>;
  /** The apps open now that have no rule yet, by name. */
  running: { bundleID: string; name: string; icon: string | null }[];
}

export interface TrialResult {
  text: string;
  seconds: number;
  engine: Engine;
  outcome: 'applied' | 'discarded' | 'failed' | 'unused';
  /** Why the AI was `discarded`, or `failed`. */
  detail?: string | null;
}

export type Page = 'home' | 'history' | 'dictionary' | 'snippets' | 'ai' | 'improvement' | 'settings' | 'diagnostics';

/** Key: name of the command. */
export interface Commands {
  get_state: { args: undefined; result: AppState };
  /** Changes these keys, and returns all the settings. */
  update_settings: { args: { patch: Partial<Settings> }; result: Settings };
  request_permission: { args: { kind: PermissionKind }; result: void };
  open_system_settings: { args: { pane: PermissionKind | 'keyboard' }; result: void };
  copy_text: { args: { text: string }; result: void };
  /** Hides the window and writes the text in the app that was in front. */
  paste_text: { args: { text: string }; result: void };
  /** Asks for an audio or video file, and writes what is said in it. */
  transcribe_file: { args: undefined; result: void };
  /** Corrects a dictation by hand, and learns the names it fixes. */
  correct_dictation: { args: { id: string; text: string }; result: { entry: HistoryEntry; learned: string[]; corrections: number } };
  remove_dictation: { args: { id: string }; result: { index: number } };
  restore_dictation: { args: { entry: HistoryEntry; index: number }; result: void };
  /** Erases every text. The counters stay. */
  clear_history: { args: undefined; result: void };
  /** Runs the review now, and returns its summary. */
  run_review: { args: undefined; result: string };
  review_action: { args: { id: string; action: 'accept' | 'reject' | 'undo' }; result: void };
  /** Forgets a learned correction, and its word when nothing else needs it. */
  unlearn: { args: { from: string | null; to: string }; result: void };
  /** Cleans up a typed sentence as if it had been dictated in an app of this style. */
  try_cleanup: { args: { text: string; style: Style }; result: TrialResult };
  /** An empty string removes the key. */
  set_api_key: { args: { key: string }; result: void };
  set_launch_at_login: { args: { on: boolean }; result: void };
  /** Installs `SystemInfo.update`. Plume starts again by itself. */
  install_update: { args: undefined; result: void };
  list_apps: { args: undefined; result: AppsReport };
  get_diagnostics: { args: undefined; result: Diagnostics };
  /** Puts the report on the clipboard. */
  copy_report: { args: undefined; result: void };
  open_folder: { args: { kind: 'logs' | 'recordings' }; result: void };
}

/** Key: name of the event. */
export interface Events {
  status_changed: Status;
  settings_changed: Settings;
  system_changed: SystemInfo;
  stats_changed: Stats;
  review_changed: Review;
  /** A new dictation: it goes first. */
  history_added: HistoryEntry;
  history_updated: HistoryEntry;
  history_removed: { id: string };
  /** Everything was replaced. */
  history_reset: HistoryEntry[];
  /** A file is held over the window: dropped there, it is transcribed. */
  file_over: boolean;
  /** From the menu bar. `editLatest`: with the last dictation being corrected. */
  navigate: { page: Page; editLatest?: boolean };
}

// ─── Pill ──────────────────────────────────────────────────────────────────────────────────────────────────

/**
 * The window of the pill, in CSS pixels: fixed, transparent, never focused. It lets the mouse through; the app reads
 * the mouse itself, tests it against the zones the page declares, and performs the action when the mouse is released on
 * the zone it pressed.
 */
export const PILL_WINDOW = { width: 480, height: 84 } as const;

export type PillAction = 'start' | 'finish' | 'cancel' | 'dismiss';

export type PillPhase =
  | { kind: 'hidden' }
  | { kind: 'idle' }
  /** `since`: in milliseconds since 1970. */
  | { kind: 'listening'; handsFree: boolean; command: boolean; since: number }
  | { kind: 'processing'; command: boolean }
  | { kind: 'message'; text: string; isError: boolean };

/** In CSS pixels, from the top-left corner of the window. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PillZone {
  action: PillAction;
  rect: Rect;
}

/** The outline of the pill, for the glass that follows it. `opacity`: 0 when hidden, 1 when shown. */
export interface PillShape extends Rect {
  radius: number;
  opacity: number;
}

export interface PillState {
  phase: PillPhase;
  glass: boolean;
  hotkey: KeyToken[];
  platform: SystemInfo['platform'];
  locale: string;
  interfaceLanguage: InterfaceLanguage;
}

export interface PillCommands {
  get_pill_state: { args: undefined; result: PillState };
  /** All the zones, each time one changes. */
  pill_set_zones: { args: { zones: PillZone[] }; result: void };
  /** At every frame while the shape changes, then once at rest. */
  pill_set_shape: { args: { shape: PillShape }; result: void };
}

export interface PillEvents {
  pill_phase: PillPhase;
  /** Loudness of the voice, from 0 to 1, ten times a second. */
  pill_level: { level: number };
  /** The last words heard, while the person speaks: some eight seconds of them, twice a second. */
  pill_words: { text: string };
  pill_pointer: { hover: PillAction | null; pressed: PillAction | null };
  pill_config: Omit<PillState, 'phase'>;
}

// ─── Backends ──────────────────────────────────────────────────────────────────────────────────────────────

export type Unlisten = () => void;

type Args<T> = T extends undefined ? [] : [T];

/** The app, or the pretend one of the preview in a browser. */
export interface Backend {
  readonly kind: 'tauri' | 'mock';
  call<K extends keyof Commands>(name: K, ...args: Args<Commands[K]['args']>): Promise<Commands[K]['result']>;
  on<K extends keyof Events>(name: K, handler: (payload: Events[K]) => void): Unlisten;
}

export interface PillBackend {
  readonly kind: 'tauri' | 'mock';
  call<K extends keyof PillCommands>(name: K, ...args: Args<PillCommands[K]['args']>): Promise<PillCommands[K]['result']>;
  on<K extends keyof PillEvents>(name: K, handler: (payload: PillEvents[K]) => void): Unlisten;
}
