/**
 * Numbers, durations and dates, as the Swift app writes them (Formats.swift), in French and in English.
 * Pure functions: tested in tests/formats.test.ts.
 */
import { isPlural, translate, type Lang, type MessageKey } from '../i18n';

/** Non-breaking space (between a number and its unit). */
export const NBSP = '\u00a0';
/** Narrow non-breaking space: French thousands separator. */
export const NNBSP = '\u202f';

const intl = { fr: 'fr-FR', en: 'en-GB' } as const;

/** « 113 707 » in French (narrow no-break space), "113,707" in English. */
export function count(lang: Lang, n: number): string {
  return new Intl.NumberFormat(intl[lang], { maximumFractionDigits: 0 }).format(Math.round(n));
}

/** Large number in words: « 980 », « 12 400 », « 1,2 million », « 3 millions ». */
export function compact(lang: Lang, n: number): string {
  if (n < 1_000_000) return count(lang, n);
  const m = Math.round(n / 100_000) / 10;
  const text = Number.isInteger(m) ? String(m) : lang === 'fr' ? m.toFixed(1).replace('.', ',') : m.toFixed(1);
  return text + NBSP + translate(lang, m >= 2 ? 'fmt.millions' : 'fmt.million');
}

/** « 1 dictée », « 0 dictée », « 2 dictées »: the plural starts at 2 in French, at anything but 1 in English. */
export function plural(lang: Lang, n: number, one: MessageKey, many: MessageKey): string {
  return count(lang, n) + NBSP + translate(lang, isPlural(lang, n) ? many : one);
}

const pad = (n: number) => String(n).padStart(2, '0');

/** Spoken duration: « 12 s », « 1 min 30 », « 2 min », « 1 h 05 ». */
export function duration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return `${s}${NBSP}s`;
  if (s < 3600) {
    const rest = s % 60;
    return rest === 0 ? `${Math.floor(s / 60)}${NBSP}min` : `${Math.floor(s / 60)}${NBSP}min${NBSP}${pad(rest)}`;
  }
  return `${Math.floor(s / 3600)}${NBSP}h${NBSP}${pad(Math.floor((s % 3600) / 60))}`;
}

/** Time saved, in minutes: « 12 min », « 35 h 10 ». */
export function saved(minutes: number): string {
  const m = Math.max(0, Math.round(minutes));
  return m >= 60 ? `${Math.floor(m / 60)}${NBSP}h${NBSP}${pad(m % 60)}` : `${m}${NBSP}min`;
}

/** Wait after a dictation: « 0,7 s » / "0.7 s". */
export function latency(lang: Lang, seconds: number): string {
  const v = Math.max(0, seconds).toFixed(1);
  return (lang === 'fr' ? v.replace('.', ',') : v) + NBSP + 's';
}

/** Time alone: « 03:29 ». */
export function time(date: Date): string {
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function startOfDay(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

/** Whole days between two dates' midnights (positive when `date` is before `now`). */
export function daysBetween(date: Date, now: Date): number {
  return Math.round((startOfDay(now).getTime() - startOfDay(date).getTime()) / 86_400_000);
}

const capitalise = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** Title of a day in the history: « Aujourd'hui », « Hier », « Lundi 30 novembre », with the year when it differs. */
export function dayTitle(lang: Lang, date: Date, now = new Date()): string {
  const delta = daysBetween(date, now);
  if (delta === 0) return translate(lang, 'fmt.today');
  if (delta === 1) return translate(lang, 'fmt.yesterday');
  const sameYear = date.getFullYear() === now.getFullYear();
  const opts: Intl.DateTimeFormatOptions = { weekday: 'long', day: 'numeric', month: 'long', ...(sameYear ? {} : { year: 'numeric' }) };
  const s = new Intl.DateTimeFormat(lang === 'fr' ? 'fr-FR' : 'en-US', opts).format(date);
  return capitalise(s);
}

/** Short date: « 18 octobre », « 18 octobre 2025 » when the year differs. */
export function shortDate(lang: Lang, date: Date, now = new Date()): string {
  const sameYear = date.getFullYear() === now.getFullYear();
  const opts: Intl.DateTimeFormatOptions = { day: 'numeric', month: 'long', ...(sameYear ? {} : { year: 'numeric' }) };
  return new Intl.DateTimeFormat(lang === 'fr' ? 'fr-FR' : 'en-US', opts).format(date);
}

/** Date and time of a recent event: « aujourd'hui à 03:29 », « hier à 18:02 », « le 12 novembre à 09:15 ». */
export function moment(lang: Lang, date: Date, now = new Date()): string {
  const delta = daysBetween(date, now);
  const t = time(date);
  if (delta === 0) return translate(lang, 'fmt.momentToday', { time: t });
  if (delta === 1) return translate(lang, 'fmt.momentYesterday', { time: t });
  return translate(lang, 'fmt.momentDate', { date: shortDate(lang, date, now), time: t });
}

/** Text folded for search: no case, no accents. */
export function folded(s: string): string {
  return s.normalize('NFD').replace(/\p{M}+/gu, '').toLocaleLowerCase('fr');
}
