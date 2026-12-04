/**
 * Picks the adapter: the real engine under Tauri, the mock engine in a browser.
 * The mock (and its invented data) is loaded on demand, so it stays out of the app bundle.
 */
import type { Backend, PillBackend } from './contract';
import { isTauri, tauriBackend, tauriPillBackend } from './tauri';

export async function loadBackend(): Promise<Backend> {
  if (isTauri()) return tauriBackend;
  return (await import('./mock')).mockBackend();
}

export async function loadPillBackend(): Promise<PillBackend> {
  if (isTauri()) return tauriPillBackend;
  return (await import('./mock')).mockPillBackend();
}
