import type { Settings, Style } from '../backend/contract';

export const STYLES: Style[] = ['code', 'chat', 'email', 'neutral'];
export type Tone = 'none' | 'faithful' | 'polished';
export const TONES: Tone[] = ['none', 'faithful', 'polished'];

/** Whisper reads about fifty words of the dictionary per dictation. */
export const PROMPT_SIZE = 55;

/** The tone of a style, read from `aiForStyle` and `polishForStyle` (Settings.tone(for:)). */
export function toneFor(s: Settings, style: Style): Tone {
  if (s.aiForStyle[style] === false) return 'none';
  return s.polishForStyle[style] ? 'polished' : 'faithful';
}

/** The settings patch that sets a tone. « Sans IA » keeps the faithful or polished choice for when the AI comes back. */
export function tonePatch(s: Settings, style: Style, tone: Tone): Pick<Settings, 'aiForStyle' | 'polishForStyle'> {
  const aiForStyle = { ...s.aiForStyle, [style]: tone !== 'none' };
  const polishForStyle = tone === 'none' ? s.polishForStyle : { ...s.polishForStyle, [style]: tone === 'polished' };
  return { aiForStyle, polishForStyle };
}

/** Switch in one gesture: to the other theme than the one shown; back to « Système » when that is the system's. */
export function toggledAppearance(current: Settings['appearance'], systemIsDark: boolean): Settings['appearance'] {
  const shownDark = current === 'system' ? systemIsDark : current === 'dark';
  const wantDark = !shownDark;
  if (wantDark === systemIsDark) return 'system';
  return wantDark ? 'dark' : 'light';
}

/** New identifier, uppercase like Swift's UUID encoding. */
export function newId(): string {
  return crypto.randomUUID().toUpperCase();
}
