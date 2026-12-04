/**
 * Confirmation before a destructive action (the Swift app's confirmationDialog). A modal <dialog>: focus is held
 * inside, Escape cancels, the safe button has the focus first.
 */
import { useEffect, useRef } from 'react';
import { Button } from './Button';

export function ConfirmDialog({ open, title, text, confirm, cancel, onConfirm, onClose }: { open: boolean; title: string; text: string; confirm: string; cancel: string; onConfirm: () => void; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    if (open && !d.open) d.showModal();
    if (!open && d.open) d.close();
  }, [open]);
  return (
    <dialog ref={ref} className="dialog" aria-labelledby="dialog-title" onClose={onClose} onCancel={onClose}>
      <h2 id="dialog-title" className="heading">{title}</h2>
      <p className="dialog-text">{text}</p>
      <div className="dialog-actions">
        <Button kind="secondary" autoFocus onClick={onClose}>{cancel}</Button>
        <Button kind="destructive" className="btn-destructive-solid" onClick={() => { onConfirm(); onClose(); }}>{confirm}</Button>
      </div>
    </dialog>
  );
}
