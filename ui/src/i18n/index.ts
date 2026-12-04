import { createContext, useContext } from 'react';
import type { InterfaceLanguage } from '../backend/contract';
import { en } from './en';
import { fr, type MessageKey } from './fr';

export type Lang = 'fr' | 'en';
export type { MessageKey };

export const dictionaries: Record<Lang, Record<MessageKey, string>> = { fr, en };

export type Vars = Record<string, string | number>;

/** Text of a key, with its {placeholders} filled. A missing placeholder stays visible, so it gets noticed. */
export function translate(lang: Lang, key: MessageKey, vars?: Vars): string {
  const raw = dictionaries[lang][key] ?? dictionaries.fr[key] ?? key;
  const text = lang === 'fr' ? frenchSpacing(raw) : raw;
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (all, name: string) => (name in vars ? String(vars[name]) : all));
}

/**
 * French typography: the space before « ? ! : ; » and inside « » never breaks a line
 * (« lundi ? » stays together). Only for interface texts, never for dictations.
 */
export function frenchSpacing(s: string): string {
  return s.replace(/ ([?!:;»])/g, '\u00a0$1').replace(/« /g, '«\u00a0');
}

/** Plural form: French counts 0 and 1 as singular, English only 1. */
export function isPlural(lang: Lang, n: number): boolean {
  return lang === 'fr' ? n >= 2 : n !== 1;
}

/** The interface language: the setting, or the system locale when it is « Système ». */
export function resolveLang(setting: InterfaceLanguage | undefined, locale: string): Lang {
  if (setting === 'fr' || setting === 'en') return setting;
  return locale.toLowerCase().startsWith('fr') ? 'fr' : 'en';
}

export interface I18n {
  lang: Lang;
  t: (key: MessageKey, vars?: Vars) => string;
}

export function makeI18n(lang: Lang): I18n {
  return { lang, t: (key, vars) => translate(lang, key, vars) };
}

export const I18nContext = createContext<I18n>(makeI18n('fr'));

export function useI18n(): I18n {
  return useContext(I18nContext);
}
