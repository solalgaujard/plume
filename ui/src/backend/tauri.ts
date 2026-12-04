/** The real engine: Tauri `invoke` and `listen`. */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Backend, Commands, Events, PillBackend, PillCommands, PillEvents, Unlisten } from './contract';

/** Subscribe to a Tauri event and return a synchronous unsubscribe, as React effects need. */
function subscribe<T>(name: string, handler: (payload: T) => void): Unlisten {
  let stop: (() => void) | null = null;
  let cancelled = false;
  void listen<T>(name, (e) => handler(e.payload)).then((un) => {
    if (cancelled) un();
    else stop = un;
  });
  return () => {
    cancelled = true;
    stop?.();
  };
}

export const tauriBackend: Backend = {
  kind: 'tauri',
  call: (name, ...args) => invoke(name, (args[0] ?? {}) as Record<string, unknown>) as Promise<Commands[typeof name]['result']>,
  on: <K extends keyof Events>(name: K, handler: (payload: Events[K]) => void) => subscribe(name, handler),
};

export const tauriPillBackend: PillBackend = {
  kind: 'tauri',
  call: (name, ...args) => invoke(name, (args[0] ?? {}) as Record<string, unknown>) as Promise<PillCommands[typeof name]['result']>,
  on: <K extends keyof PillEvents>(name: K, handler: (payload: PillEvents[K]) => void) => subscribe(name, handler),
};

export const isTauri = (): boolean => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
