/**
 * The window's copy of the engine state: read once (`get_state`), then kept up to date by events.
 * Components read it with `useApp(selector)`; they change it only through engine commands.
 */
import { useSyncExternalStore } from 'react';
import type { AppState, Backend, Commands, Events, Page, Settings } from '../backend/contract';

type Listener = () => void;

let backend: Backend;
let state: AppState;
const listeners = new Set<Listener>();
const navListeners = new Set<(e: Events['navigate']) => void>();
const fileListeners = new Set<(over: boolean) => void>();

function set(next: Partial<AppState>) {
  state = { ...state, ...next };
  for (const l of listeners) l();
}

export async function initStore(b: Backend): Promise<AppState> {
  backend = b;
  state = await b.call('get_state');
  b.on('status_changed', (status) => set({ status }));
  b.on('settings_changed', (settings) => set({ settings }));
  b.on('system_changed', (system) => set({ system }));
  b.on('stats_changed', (stats) => set({ stats }));
  b.on('review_changed', (review) => set({ review }));
  b.on('history_added', (e) => set({ history: [e, ...state.history.filter((x) => x.id !== e.id)] }));
  b.on('history_updated', (e) => set({ history: state.history.map((x) => (x.id === e.id ? e : x)) }));
  b.on('history_removed', ({ id }) => set({ history: state.history.filter((x) => x.id !== id) }));
  b.on('history_reset', (history) => set({ history }));
  b.on('navigate', (e) => navListeners.forEach((l) => l(e)));
  b.on('file_over', (over) => fileListeners.forEach((l) => l(over)));
  return state;
}

const subscribe = (l: Listener) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export function useApp<T>(selector: (s: AppState) => T): T {
  return useSyncExternalStore(subscribe, () => selector(state));
}

export const getState = () => state;

/** Call an engine command. */
export function call<K extends keyof Commands>(name: K, ...args: Commands[K]['args'] extends undefined ? [] : [Commands[K]['args']]) {
  return backend.call(name, ...args);
}

/** Change settings: shown at once, then written by the engine (which answers with the full settings). */
export function updateSettings(patch: Partial<Settings>): void {
  set({ settings: { ...state.settings, ...patch } });
  void backend.call('update_settings', { patch }).then((settings) => set({ settings }));
}

/** Local removal before the engine confirms (the event arrives too; filtering twice is harmless). */
export function removeLocally(id: string): void {
  set({ history: state.history.filter((x) => x.id !== id) });
}

export function onFileOver(l: (over: boolean) => void): () => void {
  fileListeners.add(l);
  return () => fileListeners.delete(l);
}

export function onNavigate(l: (e: { page: Page; editLatest?: boolean }) => void): () => void {
  navListeners.add(l);
  return () => navListeners.delete(l);
}
