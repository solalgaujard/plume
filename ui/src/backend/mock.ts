/**
 * A pretend app, for the preview in a browser: it keeps an invented state in memory and answers every command of the
 * contract, so that every page can be used and photographed.
 */
import { dev } from '../dev/options';
import { folded } from '../lib/formats';
import type {
  AppState, Backend, Commands, Diagnostics, Events, HistoryEntry, PillBackend, PillCommands, PillEvents, PillPhase, PillState, Settings, Unlisten,
} from './contract';
import { makeState, todayOf } from './fixtures';

type Handler = (payload: never) => void;

class Emitter {
  private handlers = new Map<string, Set<Handler>>();
  on(name: string, h: Handler): Unlisten {
    let set = this.handlers.get(name);
    if (!set) this.handlers.set(name, (set = new Set()));
    set.add(h);
    return () => set.delete(h);
  }
  emit(name: string, payload: unknown) {
    for (const h of this.handlers.get(name) ?? []) (h as (p: unknown) => void)(payload);
  }
}

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

function createMock(): Backend {
  const now = new Date();
  const state: AppState = makeState(dev.data, { now, platform: dev.platform, glass: dev.glass, missing: dev.scenario === 'installation', rows: dev.rows });
  if (dev.lang) state.settings.interfaceLanguage = dev.lang;
  const bus = new Emitter();
  const emit = <K extends keyof Events>(name: K, payload: Events[K]) => bus.emit(name, payload);
  const removed = new Map<string, HistoryEntry>();

  const refreshStats = () => {
    state.stats = { ...state.stats, today: todayOf(state.history, new Date()) };
    emit('stats_changed', state.stats);
  };

  const handlers: { [K in keyof Commands]: (args: Commands[K]['args']) => Promise<Commands[K]['result']> | Commands[K]['result'] } = {
    get_state: () => structuredClone(state),
    update_settings: ({ patch }) => {
      state.settings = { ...state.settings, ...patch } as Settings;
      emit('settings_changed', state.settings);
      return state.settings;
    },
    request_permission: ({ kind }) => {
      state.status = { ...state.status, permissions: { ...state.status.permissions, [kind]: true } };
      emit('status_changed', state.status);
    },
    open_system_settings: () => undefined,
    copy_text: async ({ text }) => {
      try { await navigator.clipboard.writeText(text); } catch { /* preview without clipboard access */ }
    },
    paste_text: () => undefined,
    transcribe_file: () => undefined,
    correct_dictation: ({ id, text }) => {
      const i = state.history.findIndex((e) => e.id === id);
      const old = state.history[i];
      if (!old) throw new Error('Dictée introuvable');
      // Roughly what the app does: it learns the new capitalised words.
      const before = new Set(old.text.split(/\s+/u).map(folded));
      const fresh = text.split(/\s+/u).map((w) => w.replace(/[.,;:!?«»"]/g, '')).filter((w) => /^\p{Lu}/u.test(w) && !before.has(folded(w)));
      const learned = fresh.filter((w) => !state.settings.vocabulary.includes(w));
      if (learned.length) {
        state.settings = { ...state.settings, vocabulary: [...learned, ...state.settings.vocabulary] };
        emit('settings_changed', state.settings);
      }
      const entry = { ...old, text };
      state.history[i] = entry;
      emit('history_updated', entry);
      return { entry, learned, corrections: fresh.length };
    },
    remove_dictation: ({ id }) => {
      const index = state.history.findIndex((e) => e.id === id);
      const [e] = state.history.splice(index, 1);
      if (e) removed.set(e.id, e);
      emit('history_removed', { id });
      return { index };
    },
    restore_dictation: ({ entry, index }) => {
      if (state.history.some((e) => e.id === entry.id)) return;
      state.history.splice(Math.min(Math.max(0, index), state.history.length), 0, entry);
      emit('history_reset', [...state.history]);
    },
    clear_history: () => {
      state.history = [];
      emit('history_reset', []);
      refreshStats();
    },
    run_review: async () => {
      state.review = { ...state.review, running: true };
      emit('review_changed', state.review);
      await wait(1600);
      const summary = 'Rien de nouveau : tes dernières dictées sont propres.';
      state.review = { running: false, state: { ...state.review.state, lastRun: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'), lastSummary: summary } };
      emit('review_changed', state.review);
      return summary;
    },
    review_action: ({ id, action }) => {
      const status = ({ accept: 'appliquée', reject: 'refusée', undo: 'annulée' } as const)[action];
      const items = state.review.state.items.map((s) => (s.id === id ? { ...s, status } : s));
      state.review = { ...state.review, state: { ...state.review.state, items } };
      emit('review_changed', state.review);
    },
    unlearn: ({ from, to }) => {
      const fixes = state.settings.fixes.filter((f) => !(f.learned && f.to === to && (from === null || folded(f.from) === folded(from))));
      const vocabulary = fixes.some((f) => f.to === to) ? state.settings.vocabulary : state.settings.vocabulary.filter((w) => w !== to);
      state.settings = { ...state.settings, fixes, vocabulary };
      emit('settings_changed', state.settings);
    },
    try_cleanup: async ({ text, style }) => {
      await wait(900);
      const polished = state.settings.polishForStyle[style];
      const ai = state.settings.aiForStyle[style] !== false;
      const engine = polished ? state.settings.polishEngine : state.settings.engine;
      if (!ai || engine === 'off') return { text: text.charAt(0).toUpperCase() + text.slice(1), seconds: 0.1, engine, outcome: 'unused' };
      const out = style === 'email'
        ? 'Bonjour Julien,\n\nJe reviens vers toi pour le site : la maquette est finie. Peux-tu me dire si les photos de la page Projets te vont ? On peut se caler un appel jeudi.'
        : 'Bonjour Julien, je reviens vers toi pour le site : on a fini la maquette. Dis-moi si les photos de la page Projets te vont, et on se cale un appel jeudi.';
      return { text: out, seconds: 2.1, engine, outcome: 'applied' };
    },
    set_api_key: ({ key }) => {
      state.system = { ...state.system, apiKeySet: key.length > 0 };
      emit('system_changed', state.system);
    },
    set_launch_at_login: ({ on }) => {
      state.system = { ...state.system, launchAtLogin: on };
      emit('system_changed', state.system);
    },
    install_update: () => {
      state.system = { ...state.system, version: state.system.update ?? state.system.version, update: null };
      emit('system_changed', state.system);
    },
    list_apps: () => {
      const absent = new Set(['com.todesktop.230313mzl4w4u92', 'ru.keepcoder.Telegram', 'com.hnc.Discord', 'com.microsoft.Outlook', 'com.readdle.smartemail-Mac',
        'com.exemple.une-application.au-nom-de-paquet.interminable.helper.renderer']);
      return {
        rules: Object.fromEntries(state.settings.appRules.map((r) => [r.bundleID, { installed: !absent.has(r.bundleID), icon: null }])),
        running: [
          { bundleID: 'com.figma.Desktop', name: 'Figma', icon: null },
          { bundleID: 'notion.id', name: 'Notion', icon: null },
        ].filter((a) => !state.settings.appRules.some((r) => r.bundleID === a.bundleID)),
      };
    },
    get_diagnostics: (): Diagnostics => {
      const recent = state.history.filter((e) => !e.command && e.engine !== 'Annulée' && e.latency > 0).slice(0, dev.data === 'extreme' ? 20 : 8);
      return {
        problems: dev.data === 'vide' ? [] : [
          { ts: new Date(now.getTime() - 3_600_000).toISOString(), level: 'warn', cat: 'cleanup', msg: 'AI output refused by the guards: écartée (réponse au lieu d\'une correction)', at: 'cleanup.rs:112' },
          { ts: new Date(now.getTime() - 86_400_000 * 2).toISOString(), level: 'error', cat: 'controller', msg: 'microphone unavailable: no microphone available', at: 'controller.rs:275' },
        ],
        crashes: 0,
        timings: recent.map((e) => {
          const ai = e.ia ? Math.max(0, e.latency - 0.5) : 0;
          return { id: e.id, date: e.date, audio: e.seconds, transcription: Math.min(e.latency, 0.5), ai, total: e.latency };
        }),
      };
    },
    copy_report: () => undefined,
    open_folder: () => undefined,
  };

  return {
    kind: 'mock',
    async call(name, ...args) {
      const h = handlers[name] as (a: unknown) => unknown;
      return structuredClone(await h(args[0])) as never;
    },
    on: (name, handler) => bus.on(name, handler as Handler),
  };
}

let mock: Backend | null = null;
export function mockBackend(): Backend {
  return (mock ??= createMock());
}

// ─── Pill ─────────────────────────────────────────────────────────────────────────────────────────────────

/** It also sends events: the preview plays the part of the app, which reads the mouse. */
export type MockPill = PillBackend & { emit: <K extends keyof PillEvents>(name: K, payload: PillEvents[K]) => void };

/** `?phase=`: one of the keys of `phases` below. */
export function mockPillBackend(): MockPill {
  const q = new URLSearchParams(location.search);
  const bus = new Emitter();
  const now = Date.now();
  const phases: Record<string, PillPhase> = {
    hidden: { kind: 'hidden' },
    idle: { kind: 'idle' },
    hover: { kind: 'idle' },
    listening: { kind: 'listening', handsFree: false, command: false, since: now },
    long: { kind: 'listening', handsFree: false, command: false, since: now - 84_000 },
    // Crosses the 30 s mark two seconds after opening: the clock appears while the pill is already open.
    crossing: { kind: 'listening', handsFree: false, command: false, since: now - 28_000 },
    handsfree: { kind: 'listening', handsFree: true, command: false, since: now },
    words: { kind: 'listening', handsFree: false, command: false, since: now },
    command: { kind: 'listening', handsFree: false, command: true, since: now },
    processing: { kind: 'processing', command: false },
    message: { kind: 'message', text: 'Appris : Postgres, Margaux', isError: false },
    longmessage: { kind: 'message', text: "Dictée annulée, gardée dans l'historique : Ctrl+Cmd+V pour la coller", isError: false },
    error: { kind: 'message', text: 'Transcription ratée, audio gardé : menu de Plume > Retranscrire', isError: true },
  };
  const name = q.get('phase') ?? 'idle';
  const state: PillState = {
    phase: phases[name] ?? phases.idle!,
    glass: q.get('glass') === '1',
    hotkey: q.get('platform') === 'windows' ? ['ctrl', 'win'] : ['fn'],
    platform: q.get('platform') === 'windows' ? 'windows' : 'macos',
    locale: 'fr-FR',
    interfaceLanguage: q.get('lang') === 'en' ? 'en' : 'system',
  };
  const still = q.has('still');
  if (!still) {
    let t = 0;
    setInterval(() => {
      t += 1;
      const level = Math.max(0, Math.min(1, 0.45 + 0.35 * Math.sin(t / 3) + 0.25 * Math.sin(t * 1.7)));
      bus.emit('pill_level', { level });
    }, 100);
  }
  if (name === 'words') {
    // As it comes from a real voice: eight seconds of words at most, and an ending that can change.
    const words = (state.interfaceLanguage === 'en'
      ? 'hi Julien, the mockup of the website is done, tell me if the photos of the Projects page work for you, and we can have a call on Thursday morning'
      : 'salut Julien, on a fini la maquette du site, dis-moi si les photos de la page Projets te vont, et on se cale un appel jeudi matin').split(' ');
    let said = 0;
    const talk = setInterval(() => {
      said = Math.min(words.length, said + 1 + (said % 3));
      bus.emit('pill_words', { text: words.slice(Math.max(0, said - 20), said).join(' ') });
      if (said === words.length) clearInterval(talk);
    }, 500);
  }
  if (name === 'hover') queueMicrotask(() => bus.emit('pill_pointer', { hover: 'start', pressed: null }));
  return {
    kind: 'mock',
    call: (async (cmd: keyof PillCommands) => (cmd === 'get_pill_state' ? structuredClone(state) : undefined)) as PillBackend['call'],
    on: <K extends keyof PillEvents>(n: K, h: (p: PillEvents[K]) => void) => bus.on(n, h as Handler),
    emit: (n, p) => bus.emit(n, p),
  };
}
