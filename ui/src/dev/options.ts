/**
 * Options of the browser preview (mock engine only), read from the URL:
 *   ?data=courant|extreme|vide  &scenario=deplie|copie|edition|recherche|sans-resultat|corrections|essai|installation|message
 *   &page=home…  &platform=macos|windows  &glass=1  &lang=fr|en  &rows=1200 (length of the `extreme` history)
 * The same names as the Swift snapshot (`Dictee --snapshot`), so both renders can be compared.
 */
import type { Page } from '../backend/contract';
import type { DataSet } from '../backend/fixtures';

export type Scenario = 'deplie' | 'copie' | 'edition' | 'recherche' | 'sans-resultat' | 'corrections' | 'essai' | 'installation' | 'message';

export interface DevOptions {
  data: DataSet;
  scenario: Scenario | null;
  page: Page | null;
  platform: 'macos' | 'windows';
  glass: boolean;
  lang: 'fr' | 'en' | null;
  /** Filler dictations in the `extreme` history: a real history holds more than a thousand. */
  rows: number;
}

function read(): DevOptions {
  const q = new URLSearchParams(typeof location === 'undefined' ? '' : location.search);
  const data = q.get('data');
  return {
    data: data === 'extreme' || data === 'vide' ? data : 'courant',
    scenario: (q.get('scenario') as Scenario | null) ?? null,
    page: (q.get('page') as Page | null) ?? null,
    platform: q.get('platform') === 'windows' ? 'windows' : 'macos',
    glass: q.get('glass') === '1',
    lang: q.get('lang') === 'en' ? 'en' : q.get('lang') === 'fr' ? 'fr' : null,
    rows: Math.max(0, Math.min(20000, Number(q.get('rows')) || 400)),
  };
}

export const dev: DevOptions = read();

/** True in the browser preview with this scenario. Always false under Tauri. */
export function scenario(name: Scenario): boolean {
  return dev.scenario === name;
}
