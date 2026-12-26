import type { KeyToken, SystemInfo } from '../backend/contract';
import { useI18n, type I18n, type MessageKey } from '../i18n';

/** State tag, in text: « Annulée », « Commande », « IA écartée ». */
export function Tag({ text, tone = 'neutral', title }: { text: string; tone?: 'neutral' | 'accent' | 'negative'; title?: string }) {
  return <span className={`tag tag-${tone}`} title={title}>{text}</span>;
}

/** The label of a key token in the interface language. */
export function keyLabel(token: KeyToken, i18n: I18n): string {
  switch (token) {
    case 'fn': return 'Fn';
    case 'ctrl': return 'Ctrl';
    case 'cmd': return 'Cmd';
    case 'option': return i18n.t('key.option');
    case 'alt': return i18n.t('key.alt');
    case 'win': return i18n.t('key.win');
    case 'shift': return i18n.t('key.shift');
    case 'space': return i18n.t('key.space');
    case 'escape': return i18n.t('key.escape');
    case 'enter': return i18n.t('key.enter');
    case 'rightOption': case 'rightCommand': case 'rightControl':
      return i18n.t(`hotkeyShort.${token}` as MessageKey);
    default:
      return token.length === 1 ? token.toUpperCase() : token;
  }
}

/** The keys of a shortcut written in one line: « Ctrl+Cmd+V ». */
export function keysText(tokens: KeyToken[], i18n: I18n): string {
  return tokens.map((k) => keyLabel(k, i18n)).join('+');
}

/** A keyboard key. */
export function KeyCap({ token }: { token: KeyToken }) {
  const i18n = useI18n();
  return <kbd className="keycap">{keyLabel(token, i18n)}</kbd>;
}

/** The saffron dot of the logo: solid when alive, a ring while processing, off otherwise. */
export function StatusDot({ state, size = 8 }: { state: 'on' | 'ring' | 'off' | 'alert'; size?: number }) {
  return <span className={`dot dot-${state}`} style={{ width: size, height: size }} aria-hidden />;
}

/** « ce Mac » / « ce PC ». */
export function deviceName(platform: SystemInfo['platform'], i18n: I18n): string {
  return i18n.t(platform === 'macos' ? 'device.macos' : 'device.windows');
}
