/**
 * The voice wave: 22 bars whose height and grey carry the amplitude. The microphone level arrives 10 times a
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

const opacity = (l: number) => 0.55 + 0.45 * l;
/**
 * A bar is a capsule 3 px wide, from 3 px (a dot) to 22 px tall. It is drawn with two round ends and a body between
 * them, moved and stretched by `transform` alone: the compositor animates that at the rate of the screen, where a
 * change of `height` goes through layout and is drawn at half that rate on a 120 Hz display.
 * For a level l: the body is stretched to l of its 19 px, the ends sit 9.5 × l px from the centre.
 */
const END_TRAVEL = 9.5;
const endUp = (l: number) => `translateY(${(-END_TRAVEL * l).toFixed(2)}px)`;
const endDown = (l: number) => `translateY(${(END_TRAVEL * l).toFixed(2)}px)`;
const body = (l: number) => `scaleY(${l.toFixed(4)})`;

export function Waveform({ source, still }: { source: LevelSource; still: boolean }) {
  const bars = useRef<(HTMLSpanElement | null)[]>([]);
  useEffect(() => {
    if (still) return;
    const paint = (levels: readonly number[]) => {
      levels.forEach((l, i) => {
        const el = bars.current[i];
        if (!el) return;
        const [top, mid, bottom] = el.children as unknown as HTMLElement[];
        el.style.opacity = String(opacity(l));
        top!.style.transform = endUp(l);
        mid!.style.transform = body(l);
        bottom!.style.transform = endDown(l);
      });
    };
    paint(source.levels());
    return source.subscribe(paint);
  }, [source, still]);
  const initial = source.levels();
  return (
    <div className="pill-wave" aria-hidden>
      {Array.from({ length: BAR_COUNT }, (_, i) => {
        const l = initial[i] ?? 0;
        return (
          <span
            key={i}
            className="pill-bar"
            ref={(el) => {
              bars.current[i] = el;
            }}
            style={{ opacity: opacity(l) }}
          >
            <i className="pill-bar-end" style={{ transform: endUp(l) }} />
            <i className="pill-bar-body" style={{ transform: body(l) }} />
            <i className="pill-bar-end" style={{ transform: endDown(l) }} />
          </span>
        );
      })}
    </div>
  );
}
