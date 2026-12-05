/**
 * Short message at the bottom of the window, with a way back (« Mot retiré · Annuler »). It stays six seconds:
 * enough to read it and undo, and nothing important lives there alone. The timer pauses while the mouse is on it
 * or the window is hidden.
 */
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { announce } from './Announcer';

interface Toast {
  id: number;
  message: string;
  actionTitle?: string;
  action?: () => void;
}

let current: Toast | null = null;
let seq = 0;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

export function showToast(message: string, actionTitle?: string, action?: () => void): void {
  current = { id: ++seq, message, actionTitle, action };
  announce(actionTitle ? `${message}. ${actionTitle}` : message);
  emit();
}

export function dismissToast(): void {
  current = null;
  emit();
}

/** Screenshots: the message stays until dismissed. */
let frozen = false;
export function freezeToasts(): void {
  frozen = true;
}

export function ToastView() {
  const toast = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
  );
  // The last toast stays rendered while it leaves, so it can fade out.
  const [shown, setShown] = useState<Toast | null>(null);
  const [leaving, setLeaving] = useState(false);
  const hover = useRef(false);

  useEffect(() => {
    if (toast) {
      setShown(toast);
      setLeaving(false);
      return;
    }
    setLeaving(true);
    const t = window.setTimeout(() => setShown(null), 140);
    return () => window.clearTimeout(t);
  }, [toast]);

  useEffect(() => {
    if (!toast || frozen) return;
    let left = 6000;
    let start = performance.now();
    let timer = 0;
    const run = () => {
      start = performance.now();
      timer = window.setTimeout(() => current?.id === toast.id && dismissToast(), left);
    };
    const pause = () => {
      window.clearTimeout(timer);
      left -= performance.now() - start;
    };
    const onVis = () => (document.hidden ? pause() : run());
    run();
    document.addEventListener('visibilitychange', onVis);
    const el = document.querySelector('.toast');
    const enter = () => { hover.current = true; pause(); };
    const leave = () => { hover.current = false; run(); };
    el?.addEventListener('pointerenter', enter);
    el?.addEventListener('pointerleave', leave);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVis);
      el?.removeEventListener('pointerenter', enter);
      el?.removeEventListener('pointerleave', leave);
    };
  }, [toast]);

  return (
    <div className="toast-zone">
      {shown && (
        <div key={shown.id} className={leaving ? 'toast is-leaving' : 'toast'}>
          <span className="toast-text">{shown.message}</span>
          {shown.actionTitle && shown.action && (
            <button
              type="button"
              className="toast-action"
              onClick={() => {
                shown.action?.();
                dismissToast();
              }}
            >
              {shown.actionTitle}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
