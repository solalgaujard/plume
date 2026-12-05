/**
 * A press that is always seen. `:active` lasts exactly as long as the finger: a tap on a trackpad is over within
 * one frame, and a button styled on `:active` alone would not move at all. Here every button under the pointer
 * carries `data-pressed` from the moment it is pressed until it is released, and never for less than MIN_PRESS ms.
 * The styles read `:is(:active, [data-pressed])`.
 *
 * One listener on the document for the whole window: no component has to know about it. Keyboard activation is left
 * alone on purpose (an action from the keyboard does not animate).
 */
export const MIN_PRESS = 110;

const PRESSABLE = 'button, [role="button"], [role="menuitem"], [role="menuitemcheckbox"], [role="switch"], [role="radio"]';

/** The element a press at `target` lands on, or null when nothing there can be pressed. */
export function pressable(target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest<HTMLElement>(PRESSABLE);
  if (!el || el.matches(':disabled, [aria-disabled="true"]')) return null;
  return el;
}

export function installPress(doc: Document = document, now: () => number = () => performance.now()): () => void {
  let held: { el: HTMLElement; since: number } | null = null;
  const timers = new Map<HTMLElement, number>();

  const lift = (el: HTMLElement) => {
    timers.delete(el);
    delete el.dataset.pressed;
  };

  const down = (e: PointerEvent) => {
    if (e.button !== 0 || !e.isPrimary) return;
    const el = pressable(e.target);
    if (!el) return;
    // Pressed again before the last press was lifted: the pending lift must not cut this one short.
    const pending = timers.get(el);
    if (pending !== undefined) {
      window.clearTimeout(pending);
      timers.delete(el);
    }
    el.dataset.pressed = '';
    held = { el, since: now() };
  };

  const up = () => {
    if (!held) return;
    const { el, since } = held;
    held = null;
    const left = MIN_PRESS - (now() - since);
    if (left <= 0) lift(el);
    else timers.set(el, window.setTimeout(() => lift(el), left));
  };

  doc.addEventListener('pointerdown', down, true);
  doc.addEventListener('pointerup', up, true);
  doc.addEventListener('pointercancel', up, true);
  window.addEventListener('blur', up);
  return () => {
    doc.removeEventListener('pointerdown', down, true);
    doc.removeEventListener('pointerup', up, true);
    doc.removeEventListener('pointercancel', up, true);
    window.removeEventListener('blur', up);
    timers.forEach((t, el) => {
      window.clearTimeout(t);
      delete el.dataset.pressed;
    });
    timers.clear();
  };
}
