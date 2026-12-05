/**
 * Presentation logic of dictations (History.swift, Formats.swift: HistoryQuery, HistoryDay, HistoryLayout).
 * What the engine knows (today's figures, lifetime counters) is not recomputed here.
 */
import type { HistoryEntry } from '../backend/contract';
import { folded, startOfDay } from './formats';

export const CANCELLED_ENGINE = 'Annulée';
export const RETRANSCRIPTION_ENGINE = 'Retranscription';

export type Kind = 'dictation' | 'command' | 'cancelled' | 'retranscription';

export function kind(e: HistoryEntry): Kind {
  if (e.command) return 'command';
  if (e.engine === CANCELLED_ENGINE) return 'cancelled';
  if (e.engine === RETRANSCRIPTION_ENGINE) return 'retranscription';
  return 'dictation';
}

/** Only inserted dictations count in the figures. */
export const countsInStats = (e: HistoryEntry) => kind(e) === 'dictation';

export function words(text: string): number {
  const t = text.trim();
  return t ? t.split(/\s+/u).length : 0;
}

/** The AI was asked but its output was not kept (discarded by a guard, or failed). */
export function aiDiscarded(e: HistoryEntry): boolean {
  return e.ia != null && !e.ia.startsWith('appliquée');
}

/** Text that does not fit in three lines: the row says so and offers to read it all. */
export function isLong(text: string): boolean {
  return text.length > 250 || (text.match(/\n/g)?.length ?? 0) >= 3;
}

/** The app name in full; only an endless name is cut, in the middle. */
export function appLabel(app: string): string {
  const chars = [...app];
  return chars.length > 44 ? chars.slice(0, 26).join('') + '…' + chars.slice(-14).join('') : app;
}

/** Dictations that contain every searched word (in the text, the raw text or the app name), without case or accents. */
export function filter(items: HistoryEntry[], search: string, cancelledOnly = false): HistoryEntry[] {
  const terms = folded(search).split(/\s+/u).filter(Boolean);
  if (terms.length === 0 && !cancelledOnly) return items;
  return items.filter((e) => {
    if (cancelledOnly && kind(e) !== 'cancelled') return false;
    if (terms.length === 0) return true;
    const hay = folded(`${e.text}\n${e.raw}\n${e.app}`);
    return terms.every((t) => hay.includes(t));
  });
}

export interface HistoryDay {
  /** Local midnight, as a timestamp. */
  day: number;
  entries: HistoryEntry[];
  /** Inserted dictations of that day, as on Home. */
  counted: number;
  words: number;
}

/** Groups by day, in the order received (most recent first). */
export function days(items: HistoryEntry[]): HistoryDay[] {
  const out: HistoryDay[] = [];
  for (const e of items) {
    const day = startOfDay(new Date(e.date)).getTime();
    let last = out[out.length - 1];
    if (!last || last.day !== day) {
      last = { day, entries: [], counted: 0, words: 0 };
      out.push(last);
    }
    last.entries.push(e);
    if (countsInStats(e)) {
      last.counted += 1;
      last.words += words(e.text);
    }
  }
  return out;
}

/**
 * The first `limit` dictations of a grouped list, day by day: whole days first, then the start of the day the limit
 * falls in. Each day keeps its own counts (they describe the day, not what is mounted).
 */
export function firstRows(grouped: HistoryDay[], limit: number): HistoryDay[] {
  const out: HistoryDay[] = [];
  let left = Math.max(0, limit);
  for (const day of grouped) {
    if (left <= 0) break;
    out.push(day.entries.length <= left ? day : { ...day, entries: day.entries.slice(0, left) });
    left -= day.entries.length;
  }
  return out;
}

/**
 * Height of the correction box: enough to read the text without scrolling, within 320 points.
 * (A line wraps every 72 characters, at 20 points per line.)
 */
export function editorHeight(text: string): number {
  const lines = text.split('\n').reduce((n, l) => n + Math.max(1, Math.ceil([...l].length / 72)), 0);
  return Math.min(320, Math.max(84, lines * 20 + 20));
}

/** A list of dictations names the app only at the top, then when it changes from one dictation to the next. */
export function namesApp(index: number, entries: HistoryEntry[]): boolean {
  const e = entries[index];
  if (!e || !e.app) return false;
  return index === 0 || entries[index - 1]?.app !== e.app;
}
