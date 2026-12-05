import { useEffect, useRef, useState, type ButtonHTMLAttributes } from 'react';
import { Icon, IconSwap, type IconName } from './Icon';
import { announce } from './Announcer';

export type ButtonKind = 'primary' | 'secondary' | 'quiet' | 'destructive';

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  kind?: ButtonKind;
  compact?: boolean;
}

/**
 * Plume's button. Hover is immediate and barely visible (a veil), press is seen (0.97 in 120 ms), nothing moves:
 * Linear's measures, for an app opened a hundred times a day.
 */
export function Button({ kind = 'secondary', compact = false, className, type = 'button', ...rest }: ButtonProps) {
  return <button type={type} className={['btn', `btn-${kind}`, compact && 'btn-compact', className].filter(Boolean).join(' ')} {...rest} />;
}

/** Text link (« Tout lire », « Tout l'historique »): underlined on hover, dimmed on press. */
export function LinkButton({ className, type = 'button', ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type={type} className={['link', className].filter(Boolean).join(' ')} {...rest} />;
}

interface ActionProps {
  title: string;
  done: string;
  icon?: IconName;
  kind?: ButtonKind;
  iconOnly?: boolean;
  disabled?: boolean;
  help?: string;
  /** Start in the confirmed state (screenshots). */
  confirmedAtStart?: boolean;
  className?: string;
  /** Returns false (or a promise of false) when the action could not be done: nothing is confirmed then. */
  onAction: () => boolean | void | Promise<boolean | void>;
}

/** How long the confirmation stays, then how long the button takes to come back to rest (`is-settling`). */
export const CONFIRM_MS = 1600;
export const SETTLE_MS = 220;

/**
 * A button that shows it did its action: the icon becomes a check that draws itself, the label turns to « Copié »
 * for a moment. Its width does not change between the two states, and screen readers hear the confirmation.
 * The confirmation shows at the click, not at the answer: copying does not fail, and waiting for the app to say so
 * would put a delay between the finger and the check. An action that does fail takes the confirmation back.
 */
export function ActionButton({ title, done, icon, kind = 'secondary', iconOnly = false, disabled, help, confirmedAtStart = false, className, onAction }: ActionProps) {
  const [phase, setPhase] = useState<'rest' | 'done' | 'settling'>(confirmedAtStart ? 'done' : 'rest');
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const confirmed = phase === 'done';

  const run = async () => {
    window.clearTimeout(timer.current);
    setPhase('done');
    let ok: boolean | void;
    try {
      ok = await onAction();
    } catch {
      ok = false;
    }
    if (ok === false) {
      setPhase('rest');
      return;
    }
    announce(done);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      setPhase('settling');
      timer.current = window.setTimeout(() => setPhase('rest'), SETTLE_MS);
    }, CONFIRM_MS);
  };

  const label = confirmed ? done : title;
  return (
    <Button
      kind={kind}
      compact={iconOnly}
      disabled={disabled}
      className={['action', confirmed && 'is-done', phase === 'settling' && 'is-settling', className].filter(Boolean).join(' ')}
      onClick={run}
      title={iconOnly ? label : help}
      aria-label={iconOnly ? label : undefined}
    >
      {icon && <IconSwap a={icon} b="check" on={confirmed} size={13} sizeB={12} className="action-icon" />}
      {!iconOnly && (
        <span className="action-label">
          <span className="action-label-a">{title}</span>
          <span className="action-label-b" aria-hidden>{done}</span>
        </span>
      )}
    </Button>
  );
}

export function IconButton({ icon, label, kind = 'quiet', size = 13, className, ...rest }: { icon: IconName; label: string; size?: number } & ButtonProps) {
  return (
    <Button kind={kind} compact className={className} title={label} aria-label={label} {...rest}>
      <Icon name={icon} size={size} />
    </Button>
  );
}
