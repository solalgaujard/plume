/**
 * A small pull-down menu (the Swift app's `Menu`): a button that opens a list of actions. Keyboard: Enter, Space or
 * ArrowDown opens it, arrows move, Escape closes and gives focus back to the button.
 */
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';

export interface MenuItem {
  label: string;
  onSelect: () => void;
  disabled?: boolean;
  destructive?: boolean;
  /** Shows a check mark (a toggle item). */
  checked?: boolean;
  /** Draws a separator before this item. */
  separated?: boolean;
}

export function Menu({ trigger, label, items, empty, align = 'end', className, title }: { trigger: ReactNode; label: string; items: MenuItem[]; empty?: string; align?: 'start' | 'end'; className?: string; title?: string }) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const id = useId();

  useEffect(() => {
    if (!open) return;
    const first = list.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not([disabled]), [role="menuitemcheckbox"]:not([disabled])');
    first?.focus();
    const close = (e: PointerEvent) => {
      if (!list.current?.contains(e.target as Node) && !button.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener('pointerdown', close);
    return () => window.removeEventListener('pointerdown', close);
  }, [open]);

  const move = (step: number) => {
    const all = [...(list.current?.querySelectorAll<HTMLButtonElement>('button:not([disabled])') ?? [])];
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    all[(i + step + all.length) % all.length]?.focus();
  };

  return (
    <div className={['menu', className].filter(Boolean).join(' ')}>
      <button
        ref={button}
        type="button"
        className="menu-trigger"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        aria-label={label}
        title={title}
        onClick={() => setOpen((o) => !o)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        {trigger}
      </button>
      {open && (
        <div
          ref={list}
          id={id}
          role="menu"
          aria-label={label}
          className={`menu-list menu-${align}`}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              setOpen(false);
              button.current?.focus();
            } else if (e.key === 'ArrowDown') {
              e.preventDefault();
              move(1);
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              move(-1);
            } else if (e.key === 'Tab') {
              setOpen(false);
            }
          }}
        >
          {items.length === 0 && empty && <div className="menu-empty">{empty}</div>}
          {items.map((item, i) => (
            <div key={i}>
              {item.separated && <div className="menu-sep" role="separator" />}
              <button
                type="button"
                role={item.checked === undefined ? 'menuitem' : 'menuitemcheckbox'}
                aria-checked={item.checked}
                disabled={item.disabled}
                className={item.destructive ? 'menu-item is-destructive' : 'menu-item'}
                onClick={() => {
                  setOpen(false);
                  button.current?.focus();
                  item.onSelect();
                }}
              >
                <span className="menu-check" aria-hidden>{item.checked ? '✓' : ''}</span>
                {item.label}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
