/**
 * Form controls drawn for Plume, after the native controls the Swift app showed (measured on its screenshots):
 * switch, segmented control, pop-up menu, search capsule, text fields.
 */
import { forwardRef, useId, useLayoutEffect, useRef, type InputHTMLAttributes, type KeyboardEvent, type TextareaHTMLAttributes } from 'react';
import { useI18n } from '../i18n';
import { Icon } from './Icon';

/** A switch (macOS small switch). Saffron when on: the dot of the logo, « alive ». */
export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (on: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      className="switch"
      onClick={() => onChange(!checked)}
    >
      <span className="switch-knob" />
    </button>
  );
}

export interface Option<T extends string> {
  value: T;
  label: string;
}

/**
 * Segmented control: a radio group, moved with the arrow keys. `width` is the frame the Swift app gave it; AppKit
 * draws the control 8 points inside it on each side (measured), so it is drawn the same way here.
 */
export function Segmented<T extends string>({ value, options, onChange, label, width }: { value: T; options: Option<T>[]; onChange: (v: T) => void; label: string; width?: number }) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const index = options.findIndex((o) => o.value === value);
  const onKey = (e: KeyboardEvent) => {
    const step = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const next = (index + step + options.length) % options.length;
    onChange(options[next]!.value);
    refs.current[next]?.focus();
  };
  return (
    <div className="segmented" role="radiogroup" aria-label={label} style={width ? { width: width - 16, marginRight: 8 } : undefined} onKeyDown={onKey}>
      {options.map((o, i) => (
        <button
          key={o.value}
          ref={(el) => {
            refs.current[i] = el;
          }}
          type="button"
          role="radio"
          aria-checked={o.value === value}
          tabIndex={o.value === value ? 0 : -1}
          className="segment"
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/**
 * Pop-up menu (macOS pop-up button): a native <select>, so the system draws the menu and keyboard and screen
 * readers work as everywhere else; only the button is drawn by Plume.
 */
export function Select<T extends string>({ value, options, onChange, label, className }: { value: T; options: Option<T>[]; onChange: (v: T) => void; label: string; className?: string }) {
  return (
    <span className={['select', className].filter(Boolean).join(' ')}>
      {/* The visible label sizes the control to its value, as an AppKit pop-up button does. */}
      <span className="select-value" aria-hidden>
        {options.map((o) => <span key={o.value} className={o.value === value ? 'is-current' : undefined}>{o.label}</span>)}
      </span>
      <Icon name="updown" size={12} className="select-chevrons" />
      <select value={value} aria-label={label} onChange={(e) => onChange(e.target.value as T)}>
        {options.map((o) => (
          <option key={o.value} value={o.value}>{o.label}</option>
        ))}
      </select>
    </span>
  );
}

/** Search field: a capsule, as in macOS 26. */
export const SearchField = forwardRef<HTMLInputElement, { value: string; onChange: (v: string) => void; placeholder: string; width?: number; disabled?: boolean; hidden?: boolean }>(
  function SearchField({ value, onChange, placeholder, width, disabled, hidden }, ref) {
    const { t } = useI18n();
    return (
      <div className="search" style={{ width, visibility: hidden ? 'hidden' : undefined }}>
        <Icon name="search" size={12} className="search-icon" />
        <input
          ref={ref}
          type="search"
          value={value}
          placeholder={placeholder}
          aria-label={placeholder}
          disabled={disabled}
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && value) {
              e.preventDefault();
              onChange('');
            }
          }}
        />
        {value && (
          <button type="button" className="search-clear" title={t('common.clearSearch')} aria-label={t('common.clearSearch')} onClick={() => onChange('')}>
            <Icon name="clear" size={12} />
          </button>
        )}
      </div>
    );
  },
);

/** One-line text field. Enter submits. */
export function Field({ onSubmit, className, ...rest }: InputHTMLAttributes<HTMLInputElement> & { onSubmit?: () => void }) {
  return (
    <input
      type="text"
      spellCheck={false}
      autoComplete="off"
      className={['field', className].filter(Boolean).join(' ')}
      onKeyDown={(e) => {
        if (e.key === 'Enter' && onSubmit && !e.nativeEvent.isComposing) {
          e.preventDefault();
          onSubmit();
        }
      }}
      {...rest}
    />
  );
}

/** Multi-line field that grows with its text, between `minRows` and `maxRows` lines. */
export function AutoTextArea({ minRows = 1, maxRows = 8, className, value, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement> & { minRows?: number; maxRows?: number; value: string }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const id = useId();
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const cs = getComputedStyle(el);
    const line = parseFloat(cs.lineHeight) || 18;
    const pad = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + parseFloat(cs.borderTopWidth) + parseFloat(cs.borderBottomWidth);
    el.style.height = 'auto';
    const h = Math.min(Math.max(el.scrollHeight + parseFloat(cs.borderTopWidth) + parseFloat(cs.borderBottomWidth), minRows * line + pad), maxRows * line + pad);
    el.style.height = `${h}px`;
  }, [value, minRows, maxRows]);
  return <textarea id={id} ref={ref} rows={minRows} value={value} spellCheck={false} className={['field', 'field-multi', className].filter(Boolean).join(' ')} {...rest} />;
}
