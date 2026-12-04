import { describe, expect, it } from 'vitest';
import * as F from '../src/lib/formats';

const nb = F.NBSP;

describe('formats (same results as Formats.swift)', () => {
  it('counts with French and English separators', () => {
    expect(F.count('fr', 113707)).toBe('113\u202f707');
    expect(F.count('en', 113707)).toBe('113,707');
    expect(F.count('fr', 0)).toBe('0');
  });

  it('writes large numbers in words', () => {
    expect(F.compact('fr', 980)).toBe('980');
    expect(F.compact('fr', 1_200_000)).toBe(`1,2${nb}million`);
    expect(F.compact('fr', 3_000_000)).toBe(`3${nb}millions`);
    expect(F.compact('en', 1_200_000)).toBe(`1.2${nb}million`);
  });

  it('starts the plural at 2 in French, at anything but 1 in English', () => {
    expect(F.plural('fr', 0, 'common.dictation_one', 'common.dictation_many')).toBe(`0${nb}dictée`);
    expect(F.plural('fr', 1, 'common.dictation_one', 'common.dictation_many')).toBe(`1${nb}dictée`);
    expect(F.plural('fr', 2, 'common.dictation_one', 'common.dictation_many')).toBe(`2${nb}dictées`);
    expect(F.plural('en', 0, 'common.dictation_one', 'common.dictation_many')).toBe(`0${nb}dictations`);
    expect(F.plural('en', 1, 'common.dictation_one', 'common.dictation_many')).toBe(`1${nb}dictation`);
  });

  it('writes spoken durations', () => {
    expect(F.duration(12.4)).toBe(`12${nb}s`);
    expect(F.duration(90)).toBe(`1${nb}min${nb}30`);
    expect(F.duration(120)).toBe(`2${nb}min`);
    expect(F.duration(3900)).toBe(`1${nb}h${nb}05`);
    expect(F.duration(-3)).toBe(`0${nb}s`);
    expect(F.duration(758.9)).toBe(`12${nb}min${nb}39`);
  });

  it('writes time saved and waits', () => {
    expect(F.saved(12.2)).toBe(`12${nb}min`);
    expect(F.saved(2110)).toBe(`35${nb}h${nb}10`);
    expect(F.latency('fr', 0.66)).toBe(`0,7${nb}s`);
    expect(F.latency('en', 0.66)).toBe(`0.7${nb}s`);
  });

  it('names days and moments', () => {
    const now = new Date(2026, 11, 4, 15, 0);
    expect(F.dayTitle('fr', new Date(2026, 11, 4, 3, 29), now)).toBe("Aujourd'hui");
    expect(F.dayTitle('fr', new Date(2026, 11, 3, 23, 0), now)).toBe('Hier');
    expect(F.dayTitle('fr', new Date(2026, 10, 30, 9, 0), now)).toBe('Lundi 30 novembre');
    expect(F.dayTitle('fr', new Date(2025, 10, 30, 9, 0), now)).toBe('Dimanche 30 novembre 2025');
    expect(F.dayTitle('en', new Date(2026, 10, 30, 9, 0), now)).toBe('Monday, November 30');
    expect(F.moment('fr', new Date(2026, 11, 4, 3, 29), now)).toBe("aujourd'hui à 03:29");
    expect(F.moment('fr', new Date(2026, 11, 3, 18, 2), now)).toBe('hier à 18:02');
    expect(F.moment('fr', new Date(2026, 10, 12, 9, 15), now)).toBe('le 12 novembre à 09:15');
    expect(F.shortDate('fr', new Date(2025, 9, 18), now)).toBe('18 octobre 2025');
  });

  it('folds case and accents for search', () => {
    expect(F.folded('Éclair À Noël')).toBe('eclair a noel');
  });
});
