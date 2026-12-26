/**
 * The dictation pill: one shape that changes size from one state to the next instead of vanishing
 * and coming back. At rest it is a line; under the mouse it opens to say what it does; while listening it carries
 * the voice. The size change is a spring without bounce that can be interrupted; the content cross-fades quickly.
 * The saffron dot of the logo is the witness: solid while Plume listens, a ring while it writes.
 * Always dark, whatever the theme: it sits on any app.
 */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type { PillAction, PillPhase, PillShape, PillZone, Rect } from '../backend/contract';
import { PILL_WINDOW } from '../backend/contract';
import { useI18n } from '../i18n';
import { LiveWords } from './LiveWords';
import { SizeSpring, type Vec } from './spring';
import { Waveform, type LevelSource } from './Waveform';

const REST: Vec = { w: 40, h: 8 };
const BOTTOM = 12;

export interface PillProps {
  phase: PillPhase;
  hover: PillAction | null;
  pressed: PillAction | null;
  /** The hotkey, as written in « Clique ou maintiens Fn pour dicter ». */
  hotkey: string;
  levels: LevelSource;
  /** The last words heard, while listening. */
  words?: string;
  /** Board: no animation of the writing bars, no clock. */
  still?: boolean;
  onZones?: (zones: PillZone[]) => void;
  onShape?: (shape: PillShape) => void;
}

const reducedMotion = () => typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;

/** What tells two contents apart: the cross-fade plays when it changes. */
function contentKey(p: PillPhase): string {
  switch (p.kind) {
    case 'hidden': return 'hidden';
    case 'idle': return 'idle';
    case 'listening': return `listening-${p.handsFree}-${p.command}`;
    case 'processing': return `processing-${p.command}`;
    case 'message': return `message-${p.isError}-${p.text}`;
  }
}

export function Pill({ phase, hover, pressed, hotkey, levels, words = '', still = false, onZones, onShape }: PillProps) {
  const root = useRef<HTMLDivElement>(null);
  const shell = useRef<HTMLDivElement>(null);
  const measure = useRef<HTMLDivElement>(null);
  const startZone = useRef<HTMLDivElement>(null);
  const [content, setContent] = useState<Vec>(REST);
  const idle = phase.kind === 'idle';
  const open = phase.kind !== 'hidden' && (!idle || hover !== null);
  const target = open ? content : REST;
  const key = contentKey(phase);

  // Zones and shape are reported to the engine; only send what changed.
  const lastZones = useRef('');
  const report = (size: Vec, moving: boolean) => {
    const el = root.current;
    if (!el) return;
    const origin = el.getBoundingClientRect();
    const rect = (node: Element): Rect => {
      const r = node.getBoundingClientRect();
      return { x: round(r.left - origin.left), y: round(r.top - origin.top), width: round(r.width), height: round(r.height) };
    };
    const zones: PillZone[] = [];
    if (idle && startZone.current) zones.push({ action: 'start', rect: rect(startZone.current) });
    if (phase.kind === 'message' && shell.current) zones.push({ action: 'dismiss', rect: rect(shell.current) });
    el.querySelectorAll<HTMLElement>('.pill-live [data-zone]').forEach((node) => {
      zones.push({ action: node.dataset.zone as PillAction, rect: rect(node) });
    });
    const json = JSON.stringify(zones);
    if (json !== lastZones.current) {
      lastZones.current = json;
      onZones?.(zones);
    }
    const radius = Math.min(size.h / 2, 18);
    onShape?.({ x: round((PILL_WINDOW.width - size.w) / 2), y: round(PILL_WINDOW.height - BOTTOM - size.h), width: round(size.w), height: round(size.h), radius: round(radius), opacity: phase.kind === 'hidden' ? 0 : 1 });
    if (!moving) lastZones.current = json;
  };
  const reportRef = useRef(report);
  reportRef.current = report;

  // The spring drives the shell's size directly, outside React: no re-render per frame.
  const spring = useRef<SizeSpring | null>(null);
  useLayoutEffect(() => {
    const s = new SizeSpring(REST, (v, moving) => {
      const el = shell.current;
      if (el) {
        el.style.width = `${v.w}px`;
        el.style.height = `${v.h}px`;
        el.style.borderRadius = `${Math.min(v.h / 2, 18)}px`;
      }
      if (startZone.current) {
        startZone.current.style.width = `${Math.max(72, v.w)}px`;
        startZone.current.style.height = `${Math.max(24, v.h)}px`;
      }
      reportRef.current(v, moving);
    }, 0.3, reducedMotion);
    spring.current = s;
    s.jump(REST);
    return () => s.dispose();
  }, []);

  // Size of the current content, measured on an invisible copy.
  useLayoutEffect(() => {
    const el = measure.current;
    if (!el) return;
    const read = () => setContent({ w: Math.ceil(el.offsetWidth), h: Math.ceil(el.offsetHeight) });
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, [key]);

  const first = useRef(true);
  useLayoutEffect(() => {
    if (first.current || still) {
      first.current = false;
      spring.current?.jump(target);
    } else {
      spring.current?.set(target);
    }
  }, [target.w, target.h, still]);

  // Zones move when the content changes even if the size does not (e.g. hover).
  useEffect(() => {
    if (spring.current) reportRef.current(spring.current.value, false);
  }, [key, hover, idle]);

  // Cross-fade: the leaving content stays 120 ms on top of the new one.
  const [leaving, setLeaving] = useState<{ key: string; node: ReactNode } | null>(null);
  const prev = useRef<{ key: string; node: ReactNode } | null>(null);
  const live = open ? <Content phase={phase} hotkey={hotkey} hover={hover} pressed={pressed} levels={levels} words={words} still={still} clockStill={still} live /> : null;
  useLayoutEffect(() => {
    const p = prev.current;
    if (p && p.key !== (open ? key : 'closed')) {
      setLeaving(p);
      const timer = window.setTimeout(() => setLeaving(null), 120);
      prev.current = { key: open ? key : 'closed', node: live };
      return () => window.clearTimeout(timer);
    }
    prev.current = { key: open ? key : 'closed', node: live };
    return undefined;
    // `live` is re-created every render; only the key matters here.
  }, [key, open]);

  return (
    <div
      ref={root}
      className="pill-root"
      data-phase={phase.kind}
      data-open={open}
      data-hover={hover ?? undefined}
      data-pressed={pressed ?? undefined}
    >
      {/* Invisible copy, without zones: it only gives the size to reach. */}
      <div ref={measure} className="pill-measure" aria-hidden>
        <Content phase={phase} hotkey={hotkey} hover={null} pressed={null} levels={levels} words={words} still clockStill={still} />
      </div>
      {idle && <div ref={startZone} className="pill-start-zone" aria-hidden />}
      <div ref={shell} className="pill-shell" role="status" aria-live="polite">
        <div className="pill-ink" />
        <div className="pill-sheen" />
        <div className="pill-clip">
          {leaving && <div className="pill-content is-leaving" aria-hidden>{leaving.node}</div>}
          {live && <div key={key} className="pill-content pill-live">{live}</div>}
        </div>
      </div>
    </div>
  );
}

const round = (n: number) => Math.round(n * 100) / 100;

/** `still`: nothing moves (the invisible copy, the board). `clockStill`: the clock does not tick, on the board only:
 * the invisible copy must tick too, or the pill never makes room for the clock that appears at 30 s. */
function Content({ phase, hotkey, hover, pressed, levels, words, still, clockStill, live = false }: { phase: PillPhase; hotkey: string; hover: PillAction | null; pressed: PillAction | null; levels: LevelSource; words: string; still: boolean; clockStill: boolean; live?: boolean }) {
  const { t } = useI18n();
  const zone = (action: PillAction, label: string) => (live ? { 'data-zone': action, 'aria-label': label, role: 'button' } : {});
  switch (phase.kind) {
    case 'hidden':
      return <div style={{ width: REST.w, height: REST.h }} />;
    case 'idle':
      return (
        <div className="pill-idle">
          <span className="pill-dot" />
          <span className="pill-hint">{t('pill.idle', { key: hotkey })}</span>
        </div>
      );
    case 'listening':
      return (
        <div className={words ? 'pill-active has-words' : 'pill-active'}>
          {phase.handsFree && (
            <span className={['pill-cancel', hover === 'cancel' && 'is-hot', pressed === 'cancel' && 'is-pressed'].filter(Boolean).join(' ')} {...zone('cancel', t('pill.cancelLabel'))}>
              <svg width="9" height="9" viewBox="0 0 9 9" aria-hidden><path d="M1.5 1.5l6 6m0-6-6 6" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
            </span>
          )}
          <span className="pill-dot is-large" />
          {phase.command && <span className="pill-mode">{t('pill.command')}</span>}
          <Waveform source={levels} still={!live || still} />
          <LiveWords text={words} still={!live || still} />
          <Elapsed since={phase.since} still={clockStill} />
          {phase.handsFree && (
            <span className={['pill-finish', hover === 'finish' && 'is-hot', pressed === 'finish' && 'is-pressed'].filter(Boolean).join(' ')} {...zone('finish', t('pill.finishLabel'))}>
              {t('pill.finish')}
            </span>
          )}
        </div>
      );
    case 'processing':
      return (
        <div className="pill-active">
          <span className="pill-dot is-large is-ring" />
          {phase.command && <span className="pill-mode">{t('pill.command')}</span>}
          <div className={still || !live ? 'pill-writing is-still' : 'pill-writing'} aria-hidden>
            {Array.from({ length: 22 }, (_, i) => <span key={i} style={{ animationDelay: `${-((i * 0.45) / 6)}s` }} />)}
          </div>
        </div>
      );
    case 'message':
      return (
        <div className="pill-active pill-message">
          {phase.isError ? (
            <svg className="pill-error" width="12" height="11" viewBox="0 0 20 18" aria-hidden><path d="M8.6 1.3a1.6 1.6 0 0 1 2.8 0l7.4 13.2A1.6 1.6 0 0 1 17.4 17H2.6a1.6 1.6 0 0 1-1.4-2.5z" fill="currentColor" /><path d="M10 6v5" stroke="#161517" strokeWidth="2" strokeLinecap="round" /><circle cx="10" cy="13.8" r="1.1" fill="#161517" /></svg>
          ) : (
            <span className="pill-dot is-large" />
          )}
          <span className="pill-text">{phase.text}</span>
        </div>
      );
  }
}

/** Clock of a long dictation: it shows after 30 seconds, to say Plume is still listening. */
function Elapsed({ since, still }: { since: number; still: boolean }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (still) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [still]);
  const s = Math.floor((now - since) / 1000);
  if (s < 30) return null;
  return <span className="pill-clock">{`${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`}</span>;
}
