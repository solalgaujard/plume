/**
 * The pill window. The engine owns it (transparent, never focused, lets the mouse through) and talks to it by
 * events; the pill declares its clickable zones and sends its shape. `?board=1` in a browser shows every state.
 */
import { StrictMode, useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { loadPillBackend } from '../backend';
import type { PillAction, PillBackend, PillEvents, PillState, PillZone } from '../backend/contract';
import { keysText } from '../components/Bits';
import { I18nContext, makeI18n, resolveLang } from '../i18n';
import '../styles/pill.css';
import { Board } from './Board';
import { Pill } from './Pill';
import { LiveLevels } from './Waveform';

function LivePill({ backend, initial }: { backend: PillBackend; initial: PillState }) {
  const [state, setState] = useState(initial);
  const [pointer, setPointer] = useState<PillEvents['pill_pointer']>({ hover: null, pressed: null });
  const [words, setWords] = useState('');
  const levels = useMemo(() => new LiveLevels(), []);
  const phaseKind = useRef(initial.phase.kind);

  useEffect(() => {
    let timer = 0;
    const offs = [
      backend.on('pill_phase', (phase) => {
        // A new dictation starts with a flat wave and no words.
        if (phase.kind === 'listening' && phaseKind.current !== 'listening') {
          levels.reset();
          setWords('');
        }
        phaseKind.current = phase.kind;
        // Most texts are written before the eye could read that they are: the pill only closes.
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setState((s) => ({ ...s, phase })), phase.kind === 'processing' ? 250 : 0);
      }),
      backend.on('pill_words', ({ text }) => setWords(text)),
      backend.on('pill_level', ({ level }) => levels.push(level)),
      backend.on('pill_pointer', setPointer),
      backend.on('pill_config', (c) => setState((s) => ({ ...s, ...c }))),
    ];
    return () => offs.forEach((off) => off());
  }, [backend, levels]);

  useEffect(() => {
    document.documentElement.dataset.glass = String(state.glass);
  }, [state.glass]);

  const lang = resolveLang(state.interfaceLanguage, state.locale);
  const i18n = useMemo(() => makeI18n(lang), [lang]);
  const zones = useRef<PillZone[]>([]);

  // Browser preview only: the page's own mouse stands in for the engine's hit-testing.
  useEffect(() => {
    if (backend.kind !== 'mock' || !('emit' in backend)) return;
    const emit = (backend as unknown as { emit: (n: 'pill_pointer', p: PillEvents['pill_pointer']) => void }).emit;
    let pressed: PillAction | null = null;
    const hit = (e: PointerEvent): PillAction | null => {
      const inside = zones.current.filter((z) => e.clientX >= z.rect.x && e.clientX <= z.rect.x + z.rect.width && e.clientY >= z.rect.y && e.clientY <= z.rect.y + z.rect.height);
      inside.sort((a, b) => a.rect.width * a.rect.height - b.rect.width * b.rect.height);
      return inside[0]?.action ?? null;
    };
    const move = (e: PointerEvent) => emit('pill_pointer', { hover: hit(e), pressed });
    const down = (e: PointerEvent) => { pressed = hit(e); emit('pill_pointer', { hover: hit(e), pressed }); };
    const up = (e: PointerEvent) => { pressed = null; emit('pill_pointer', { hover: hit(e), pressed: null }); };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerdown', down);
    window.addEventListener('pointerup', up);
    return () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerdown', down);
      window.removeEventListener('pointerup', up);
    };
  }, [backend]);

  return (
    <I18nContext.Provider value={i18n}>
      <Pill
        phase={state.phase}
        hover={pointer.hover}
        pressed={pointer.pressed}
        hotkey={keysText(state.hotkey, i18n)}
        levels={levels}
        words={words}
        onZones={(z) => {
          zones.current = z;
          void backend.call('pill_set_zones', { zones: z });
        }}
        onShape={(shape) => void backend.call('pill_set_shape', { shape })}
      />
    </I18nContext.Provider>
  );
}

const params = new URLSearchParams(location.search);
const root = createRoot(document.getElementById('root')!);
if (params.has('board') && !('__TAURI_INTERNALS__' in window)) {
  document.documentElement.classList.add('pill-board-page');
  root.render(<StrictMode><Board /></StrictMode>);
} else {
  const backend = await loadPillBackend();
  const initial = await backend.call('get_pill_state');
  root.render(<StrictMode><LivePill backend={backend} initial={initial} /></StrictMode>);
}
