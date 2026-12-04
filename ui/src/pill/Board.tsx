/**
 * Control board: every state of the pill, on a light and a dark background, without and with (simulated) glass.
 * Same states and same wave as OverlayBoard in the Swift app, for side-by-side screenshots.
 */
import type { PillAction, PillPhase } from '../backend/contract';
import { I18nContext, makeI18n } from '../i18n';
import { Pill } from './Pill';
import { BAR_COUNT, fixedLevels } from './Waveform';

const wave = fixedLevels(Array.from({ length: BAR_COUNT }, (_, i) => (0.5 + 0.5 * Math.sin(i * 0.9)) * (i % 5 === 0 ? 0.3 : 0.9)));
const now = Date.now();

const STATES: [string, PillPhase, PillAction | null][] = [
  ['Au repos', { kind: 'idle' }, null],
  ['Au repos, sous la souris', { kind: 'idle' }, 'start'],
  ['Écoute (touche tenue)', { kind: 'listening', handsFree: false, command: false, since: now }, null],
  ['Écoute, longue dictée', { kind: 'listening', handsFree: false, command: false, since: now - 84_000 }, null],
  ['Mains libres', { kind: 'listening', handsFree: true, command: false, since: now }, null],
  ['Commande', { kind: 'listening', handsFree: false, command: true, since: now }, null],
  ['Écriture', { kind: 'processing', command: false }, null],
  ['Message', { kind: 'message', text: 'Appris : Postgres, Margaux', isError: false }, null],
  ['Message long', { kind: 'message', text: "Dictée annulée, gardée dans l'historique : Ctrl+Cmd+V pour la coller", isError: false }, null],
  ['Erreur', { kind: 'message', text: 'Transcription ratée, audio gardé : menu de Plume > Retranscrire', isError: true }, null],
];

function Column({ dark, glass }: { dark: boolean; glass: boolean }) {
  return (
    <div className={dark ? 'board-col is-dark' : 'board-col'} data-glass={glass}>
      <div className="board-caption">{glass ? 'verre (simulé)' : 'sans verre'}</div>
      {STATES.map(([name, phase, hover]) => (
        <div key={name} className="board-cell">
          <div className="board-label">{name}</div>
          <div className="board-frame">
            <Pill phase={phase} hover={hover} pressed={null} hotkey="Fn" levels={wave} still />
          </div>
        </div>
      ))}
    </div>
  );
}

export function Board() {
  return (
    <I18nContext.Provider value={makeI18n('fr')}>
      <div className="board">
        <Column dark={false} glass={false} />
        <Column dark glass={false} />
        <Column dark={false} glass />
        <Column dark glass />
      </div>
    </I18nContext.Provider>
  );
}
