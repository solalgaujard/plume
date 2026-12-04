import { Children, Fragment, type ReactNode } from 'react';
import { useI18n } from '../i18n';
import { Button } from './Button';
import { Switch } from './Controls';
import { Icon } from './Icon';
import { PlumeGlyph } from './PlumeGlyph';

/** A page: its title, a line of context, its actions on the right, then its content, in the centred reading column. */
export function PageScaffold({ title, note, trailing, children }: { title: string; note?: string; trailing?: ReactNode; children: ReactNode }) {
  return (
    <div className="page">
      <header className="page-head column">
        <div className="page-head-row">
          <h1 className="page-title">{title}</h1>
          {trailing && <div className="page-trailing">{trailing}</div>}
        </div>
        {note && <p className="page-note">{note}</p>}
      </header>
      {children}
    </div>
  );
}

/** Scrolling content of a page, in the reading column. */
export function ScrollColumn({ spacing = 36, children, className }: { spacing?: number; children: ReactNode; className?: string }) {
  return (
    <div className={['scroll', className].filter(Boolean).join(' ')}>
      <div className="column scroll-column" style={{ gap: spacing }}>{children}</div>
    </div>
  );
}

/**
 * A section of a page, notebook style: its title, a rule, then its lines separated by soft rules, and a note below.
 * No card: the rule under the title holds the section (Things 3).
 */
export function RuledSection({ title, footer, accessory, children, headingLevel = 2 }: { title?: string; footer?: string; accessory?: ReactNode; children?: ReactNode; headingLevel?: 2 | 3 }) {
  const items = Children.toArray(children).filter(Boolean);
  const H = headingLevel === 2 ? 'h2' : 'h3';
  return (
    <section className="ruled">
      {(title || accessory) && (
        <div className="ruled-head">
          {title && <H className="heading">{title}</H>}
          {accessory && <div className="ruled-accessory">{accessory}</div>}
        </div>
      )}
      <Rule />
      {items.map((child, i) => (
        <Fragment key={i}>
          {child}
          {i < items.length - 1 && <Rule soft />}
        </Fragment>
      ))}
      <Rule soft />
      {footer && <p className="ruled-footer">{footer}</p>}
    </section>
  );
}

/** A one-point rule. Under a title it is firm; between two lines it fades a little. */
export function Rule({ soft = false }: { soft?: boolean }) {
  return <div className={soft ? 'rule rule-soft' : 'rule'} aria-hidden />;
}

/** A setting line: label (and detail) on the left, control on the right. */
export function SettingRow({ title, detail, children, labelFor }: { title: string; detail?: string | null; children?: ReactNode; labelFor?: string }) {
  return (
    <div className="setting">
      <div className="setting-text">
        {labelFor ? <label htmlFor={labelFor} className="setting-title">{title}</label> : <span className="setting-title">{title}</span>}
        {detail && <span className="setting-detail">{detail}</span>}
      </div>
      {children !== undefined && <div className="setting-control">{children}</div>}
    </div>
  );
}

export function ToggleRow({ title, detail, checked, onChange }: { title: string; detail?: string; checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <SettingRow title={title} detail={detail}>
      <Switch checked={checked} onChange={onChange} label={title} />
    </SettingRow>
  );
}

/** Empty page: what is missing, and the gesture that fills it. */
export function EmptyState({ title, text, children }: { title: string; text: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <PlumeGlyph size={40} className="empty-glyph" />
      <h2 className="heading">{title}</h2>
      <p className="empty-text">{text}</p>
      {children}
    </div>
  );
}

/** A step of getting started: done (check) or to do (its button). */
export function StepRow({ done, title, detail, button, optional = false, onAction }: { done: boolean; title: string; detail: string; button?: string; optional?: boolean; onAction?: () => void }) {
  const { t } = useI18n();
  return (
    <div className="step">
      <span className={done ? 'step-mark is-done' : 'step-mark'} role="img" aria-label={done ? t('common.done') : t('common.todo')}>
        <Icon name={done ? 'checkCircle' : optional ? 'circleDotted' : 'circle'} size={18} />
      </span>
      <div className="step-text">
        <span className="step-title">{title}</span>
        <span className="setting-detail">{detail}</span>
      </div>
      {!done && button && (
        <Button kind={optional ? 'secondary' : 'primary'} onClick={onAction}>{button}</Button>
      )}
    </div>
  );
}
