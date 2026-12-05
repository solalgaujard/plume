import { describe, expect, it, vi } from 'vitest';
import { MIN_PRESS } from '../src/lib/press';

/**
 * lib/press.ts needs a document; the tests run without one. This replays its rule on a minimal stand-in, so the
 * rule itself (a press lasts at least MIN_PRESS, a second press is not cut short by the first) stays checked.
 */
async function harness() {
  vi.useFakeTimers();
  const handlers = new Map<string, (e: unknown) => void>();
  const doc = { addEventListener: (n: string, h: (e: unknown) => void) => handlers.set(n, h), removeEventListener: () => undefined };
  const win = { addEventListener: () => undefined, removeEventListener: () => undefined, setTimeout: (f: () => void, ms: number) => setTimeout(f, ms), clearTimeout: (t: number) => clearTimeout(t) };
  class FakeElement {
    dataset: Record<string, string> = {};
    disabled = false;
    closest() { return this; }
    matches() { return this.disabled; }
  }
  vi.stubGlobal('Element', FakeElement);
  vi.stubGlobal('window', win);
  const { installPress } = await import('../src/lib/press');
  let clock = 0;
  const stop = installPress(doc as unknown as Document, () => clock);
  const button = new FakeElement();
  const press = () => handlers.get('pointerdown')!({ button: 0, isPrimary: true, target: button });
  const release = () => handlers.get('pointerup')!({});
  const advance = (ms: number) => { clock += ms; vi.advanceTimersByTime(ms); };
  return { button, press, release, advance, stop };
}

describe('press feedback (lib/press)', () => {
  it('holds a tap for the minimum time, and a long press until it is released', async () => {
    const { button, press, release, advance, stop } = await harness();
    press();
    expect('pressed' in button.dataset).toBe(true);
    advance(8);
    release();
    expect('pressed' in button.dataset).toBe(true);
    advance(MIN_PRESS - 9);
    expect('pressed' in button.dataset).toBe(true);
    advance(2);
    expect('pressed' in button.dataset).toBe(false);

    press();
    advance(MIN_PRESS * 3);
    expect('pressed' in button.dataset).toBe(true);
    release();
    expect('pressed' in button.dataset).toBe(false);
    stop();
  });

  it('does not let the end of a first tap cut a second one short', async () => {
    const { button, press, release, advance, stop } = await harness();
    press();
    advance(5);
    release();
    advance(60);
    press();
    advance(MIN_PRESS - 65 + 10);
    expect('pressed' in button.dataset).toBe(true);
    release();
    advance(MIN_PRESS);
    expect('pressed' in button.dataset).toBe(false);
    stop();
  });

  it('ignores what cannot be pressed', async () => {
    const { button, press, stop } = await harness();
    button.disabled = true;
    press();
    expect('pressed' in button.dataset).toBe(false);
    stop();
  });
});
