/** Small readings of the engine state shared by several pages (no recomputation of what the engine knows). */
import type { HotkeyId, HotkeyOption, KeyToken, Status, SystemInfo } from '../backend/contract';
import { keyLabel } from '../components/Bits';
import type { I18n } from '../i18n';

export function hotkeyOption(system: SystemInfo, id: HotkeyId): HotkeyOption {
  return system.hotkeys.find((h) => h.id === id) ?? system.hotkeys[0] ?? { id, keys: [id], commandModifier: 'ctrl' };
}

/** The hotkey as it is written in a sentence: « Fn », « Cmd droite », « Ctrl+Win ». */
export function hotkeyShort(system: SystemInfo, id: HotkeyId, i18n: I18n): string {
  return hotkeyOption(system, id).keys.map((k: KeyToken) => keyLabel(k, i18n)).join('+');
}

export function permissionsGranted(status: Status, system: SystemInfo): boolean {
  return system.permissions.every((p) => status.permissions[p]);
}

/** Plume can take a dictation: every permission granted and the model loaded. */
export function isReady(status: Status, system: SystemInfo): boolean {
  return permissionsGranted(status, system) && status.transcription.state === 'ready';
}

export function transcriptionText(status: Status, i18n: I18n): string {
  const tr = status.transcription;
  switch (tr.state) {
    case 'loading': return i18n.t('whisper.loading');
    case 'downloading': return i18n.t('whisper.downloading', { percent: tr.percent });
    case 'ready': return i18n.t('whisper.ready');
    case 'failed': return tr.message;
  }
}
