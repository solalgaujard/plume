import { describe, expect, it } from 'vitest';
import { dictionaries, frenchSpacing, resolveLang, translate } from '../src/i18n';
import { fr } from '../src/i18n/fr';
import { toggledAppearance, tonePatch, toneFor } from '../src/lib/settings';
import { makeState } from '../src/backend/fixtures';

const placeholders = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

/** Every source file of the interface, as text (Vite's glob import, no Node API needed). */
const sources = import.meta.glob<string>('../src/**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });

describe('translations', () => {
  it('has every French key in English, with the same placeholders, and no empty text', () => {
    for (const key of Object.keys(fr) as (keyof typeof fr)[]) {
      const enText = dictionaries.en[key];
      expect(enText, key).toBeTypeOf('string');
      expect(enText.length, key).toBeGreaterThan(0);
      expect(placeholders(enText), key).toEqual(placeholders(fr[key]));
    }
    expect(Object.keys(dictionaries.en).sort()).toEqual(Object.keys(fr).sort());
  });

  it('pairs every plural key', () => {
    for (const key of Object.keys(fr)) {
      if (key.endsWith('_one')) expect(fr, key).toHaveProperty(key.replace(/_one$/, '_many'));
      if (key.endsWith('_many')) expect(fr, key).toHaveProperty(key.replace(/_many$/, '_one'));
    }
  });

  it('only uses keys that exist (string literals passed to t())', () => {
    const missing: string[] = [];
    for (const [file, code] of Object.entries(sources)) {
      for (const m of code.matchAll(/\bt\(\s*'([\w.+-]+)'/g)) if (!(m[1]! in fr)) missing.push(`${file}: ${m[1]}`);
    }
    expect(missing).toEqual([]);
  });

  it('fills placeholders and keeps French punctuation with its word', () => {
    expect(translate('fr', 'status.ready', { key: 'Fn' })).toBe('Prête · Fn');
    expect(translate('en', 'status.ready', { key: 'Fn' })).toBe('Ready · Fn');
    expect(frenchSpacing("Tu peux m'envoyer le devis lundi ?")).toBe("Tu peux m'envoyer le devis lundi\u00a0?");
    expect(frenchSpacing('« à la ligne »')).toBe('«\u00a0à la ligne\u00a0»');
  });

  it('resolves the interface language', () => {
    expect(resolveLang('system', 'fr-FR')).toBe('fr');
    expect(resolveLang('system', 'de-DE')).toBe('en');
    expect(resolveLang('en', 'fr-FR')).toBe('en');
    expect(resolveLang(undefined, 'fr-CA')).toBe('fr');
  });
});

describe('settings helpers', () => {
  const s = makeState('vide', { now: new Date(), platform: 'macos', glass: false, missing: false }).settings;

  it('reads and writes the tone of a style like Settings.tone(for:)', () => {
    expect(toneFor(s, 'code')).toBe('none');
    expect(toneFor(s, 'email')).toBe('polished');
    expect(toneFor(s, 'chat')).toBe('faithful');
    const off = { ...s, ...tonePatch(s, 'email', 'none') };
    expect(toneFor(off, 'email')).toBe('none');
    // « Sans IA » keeps the polished choice for when the AI comes back.
    expect(off.polishForStyle.email).toBe(true);
    expect(toneFor({ ...off, ...tonePatch(off, 'email', 'faithful') }, 'email')).toBe('faithful');
  });

  it('toggles the theme back to « Système » when it lands on the system one', () => {
    expect(toggledAppearance('system', false)).toBe('dark');
    expect(toggledAppearance('dark', false)).toBe('system');
    expect(toggledAppearance('system', true)).toBe('light');
    expect(toggledAppearance('light', true)).toBe('system');
  });
});

describe('mock data', () => {
  it('keeps the JSON keys of the Swift files', () => {
    const st = makeState('courant', { now: new Date(), platform: 'macos', glass: false, missing: false });
    expect(Object.keys(st.settings)).toEqual(expect.arrayContaining(['hotkey', 'appearance', 'language', 'engine', 'polishEngine', 'aiForStyle', 'vocabulary', 'fixes', 'snippets', 'appRules', 'sounds', 'duckVolume', 'smartSpacing', 'keepClipboard', 'spokenCommands', 'localURL', 'localModel', 'polishForStyle', 'autoLearn', 'idlePill', 'autoReview', 'seededDefaults']));
    expect(Object.keys(st.history[0]!)).toEqual(expect.arrayContaining(['id', 'date', 'app', 'raw', 'text', 'seconds', 'latency', 'engine', 'command']));
    expect(st.history[0]!.date).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
    expect(st.history[0]!.id).toMatch(/^[0-9A-F-]{36}$/);
  });

  it('has the extreme cases the brief asks for', () => {
    const st = makeState('extreme', { now: new Date(), platform: 'macos', glass: false, missing: false });
    const longest = Math.max(...st.history.map((h) => h.text.split(/\s+/).length));
    expect(longest).toBeGreaterThanOrEqual(2800);
    expect(st.history.some((h) => /\S{100,}/.test(h.text))).toBe(true);
    expect(st.settings.vocabulary.length).toBeGreaterThanOrEqual(300);
    expect(st.history.some((h) => /\p{Extended_Pictographic}/u.test(h.text))).toBe(true);
  });
});
