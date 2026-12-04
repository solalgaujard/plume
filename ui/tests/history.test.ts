import { describe, expect, it } from 'vitest';
import type { HistoryEntry } from '../src/backend/contract';
import { aiDiscarded, appLabel, days, editorHeight, filter, isLong, kind, namesApp, words } from '../src/lib/history';

const at = (d: Date) => d.toISOString().replace(/\.\d{3}Z$/, 'Z');
const e = (over: Partial<HistoryEntry>): HistoryEntry => ({
  id: Math.random().toString(36), date: at(new Date(2026, 11, 4, 10)), app: 'Mail', raw: '', text: '', seconds: 3, latency: 0.5, engine: 'Règles', command: false, ...over,
});

describe('history presentation (HistoryQuery, HistoryLayout)', () => {
  it('tells the kind of an entry from its engine and command flag', () => {
    expect(kind(e({}))).toBe('dictation');
    expect(kind(e({ command: true }))).toBe('command');
    expect(kind(e({ engine: 'Annulée' }))).toBe('cancelled');
    expect(kind(e({ engine: 'Retranscription' }))).toBe('retranscription');
  });

  it('knows when the AI output was not kept', () => {
    expect(aiDiscarded(e({ ia: 'appliquée' }))).toBe(false);
    expect(aiDiscarded(e({ ia: 'écartée (réponse)' }))).toBe(true);
    expect(aiDiscarded(e({ ia: null }))).toBe(false);
  });

  it('filters on every word, without case or accents, in text, raw and app', () => {
    const items = [
      e({ text: 'La campagne de Noël', app: 'Mail' }),
      e({ text: 'Le budget', raw: 'le budjet', app: 'Slack' }),
      e({ text: 'Annulée', engine: 'Annulée', app: 'Code' }),
    ];
    expect(filter(items, 'noel CAMPAGNE')).toHaveLength(1);
    expect(filter(items, 'budjet')).toHaveLength(1);
    expect(filter(items, 'slack')).toHaveLength(1);
    expect(filter(items, '  ')).toBe(items);
    expect(filter(items, '', true)).toHaveLength(1);
    expect(filter(items, 'campagne', true)).toHaveLength(0);
  });

  it('groups by day in the order received and counts only inserted dictations', () => {
    const items = [
      e({ date: at(new Date(2026, 11, 4, 12)), text: 'un deux trois' }),
      e({ date: at(new Date(2026, 11, 4, 9)), text: 'quatre', command: true }),
      e({ date: at(new Date(2026, 11, 3, 22)), text: 'cinq six' }),
    ];
    const d = days(items);
    expect(d).toHaveLength(2);
    expect(d[0]!.entries).toHaveLength(2);
    expect(d[0]!.counted).toBe(1);
    expect(d[0]!.words).toBe(3);
    expect(d[1]!.words).toBe(2);
  });

  it('names the app only at the top and when it changes', () => {
    const list = [e({ app: 'Mail' }), e({ app: 'Mail' }), e({ app: 'Code' }), e({ app: '' })];
    expect(list.map((_, i) => namesApp(i, list))).toEqual([true, false, true, false]);
  });

  it('sizes the correction box like the Swift app', () => {
    expect(editorHeight('court')).toBe(84);
    expect(editorHeight('x'.repeat(72 * 4))).toBe(100);
    expect(editorHeight('a\n'.repeat(40))).toBe(320);
  });

  it('cuts endless app names in the middle and spots long texts', () => {
    const long = 'Visual Studio Code - Insiders (profil de test avec un nom d\'application vraiment très long)';
    expect(appLabel(long)).toBe('Visual Studio Code - Insid…ent très long)');
    expect(appLabel('Mail')).toBe('Mail');
    expect(isLong('a'.repeat(251))).toBe(true);
    expect(isLong('a\nb\nc\nd')).toBe(true);
    expect(isLong('court')).toBe(false);
    expect(words('  un   deux\ntrois ')).toBe(3);
  });
});
