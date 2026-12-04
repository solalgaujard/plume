/**
 * The voice wave: 22 bars whose height and grey carry the amplitude. The microphone level arrives about 30 times a
 * second; it never goes through React: the source keeps the bars' levels and the component writes the bars' styles
 * itself.
 */
import { useEffect, useRef } from 'react';

export const BAR_COUNT = 22;

/** Where the levels come from: the engine's `pill_level` events, or fixed values (board). */
export interface LevelSource {
  levels(): readonly number[];
  subscribe(cb: (levels: readonly number[]) => void): () => void;
}

/** Levels of the last 22 samples, lightly smoothed so the wave does not tremble (OverlayModel.push). */
export class LiveLevels implements LevelSource {
  private values = new Array<number>(BAR_COUNT).fill(0);
  private subs = new Set<(l: readonly number[]) => void>();

  push(level: number): void {
    const prev = this.values[this.values.length - 1] ?? 0;
    this.values = [...this.values.slice(1), prev * 0.35 + Math.max(0, Math.min(1, level)) * 0.65];
    for (const s of this.subs) s(this.values);
  }

  reset(): void {
    this.values = new Array<number>(BAR_COUNT).fill(0);
    for (const s of this.subs) s(this.values);
  }

  levels(): readonly number[] {
    return this.values;
  }

  subscribe(cb: (l: readonly number[]) => void): () => void {
    this.subs.add(cb);
    return () => this.subs.delete(cb);
  }
}

export const fixedLevels = (values: number[]): LevelSource => ({ levels: () => values, subscribe: () => () => undefined });

const height = (l: number) => 3 + l * 19;
const opacity = (l: number) => 0.55 + 0.45 * l;

export function Waveform({ source, still }: { source: LevelSource; still: boolean }) {
  const bars = useRef<(HTMLSpanElement | null)[]>([]);
  useEffect(() => {
    if (still) return;
    const paint = (levels: readonly number[]) => {
      levels.forEach((l, i) => {
        const el = bars.current[i];
        if (!el) return;
        el.style.height = `${height(l)}px`;
        el.style.opacity = String(opacity(l));
      });
    };
    paint(source.levels());
    return source.subscribe(paint);
  }, [source, still]);
  const initial = source.levels();
  return (
    <div className="pill-wave" aria-hidden>
      {Array.from({ length: BAR_COUNT }, (_, i) => (
        <span
          key={i}
          ref={(el) => {
            bars.current[i] = el;
          }}
          style={{ height: height(initial[i] ?? 0), opacity: opacity(initial[i] ?? 0) }}
        />
      ))}
    </div>
  );
}
