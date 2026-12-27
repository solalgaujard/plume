import { memo, useCallback, useState } from 'react';
import type { HistoryEntry } from '../backend/contract';
import { call } from '../app/store';
import { ActionButton, Button, IconButton, LinkButton } from '../components/Button';
import { Tag } from '../components/Bits';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { aiDiscarded, aiReason, appLabel, editorHeight, isLong, kind, words } from '../lib/history';

interface Props {
  e: HistoryEntry;
  expanded: boolean;
  /** Both take the id and keep the same identity from one render of the list to the next: see `memo` below. */
  onExpand: (id: string, on: boolean) => void;
  onDelete?: (id: string) => void;
  /** Screenshots: shown hovered, its copy button just confirmed (scenario « copie »). */
  hoverAtStart?: boolean;
  confirmedAtStart?: boolean;
  startEditing?: boolean;
}

/** The rows that are open. `toggle` keeps its identity: see `memo` below. */
export function useExpanded(atStart: () => string[] = () => []) {
  const [expanded, setExpanded] = useState(() => new Set(atStart()));
  const toggle = useCallback((id: string, on: boolean) => setExpanded((s) => {
    const n = new Set(s);
    if (on) n.add(id); else n.delete(id);
    return n;
  }), []);
  return { expanded, setExpanded, toggle };
}

/**
 * A dictation in a list: its text, what to know about it, and its actions. Collapsed it fits in three lines; a click
 * opens it in full (selectable text, every action).
 *
 * Memoised: a history holds more than a thousand of them, and opening one must redraw one.
 */
export const HistoryRow = memo(function HistoryRow({ e, expanded, onExpand, onDelete, hoverAtStart = false, confirmedAtStart = false, startEditing = false }: Props) {
  const setExpanded = (on: boolean) => onExpand(e.id, on);
  const i18n = useI18n();
  const { t, lang } = i18n;
  const [showRaw, setShowRaw] = useState(false);
  const [editing, setEditing] = useState(startEditing && expanded);
  const [draft, setDraft] = useState(startEditing ? e.text : '');
  const [note, setNote] = useState('');

  const shown = showRaw ? e.raw : e.text;
  const long = isLong(e.text);
  const k = kind(e);
  const cancelled = k === 'cancelled';
  const discarded = aiDiscarded(e);

  const meta = [F.time(new Date(e.date))];
  if (e.app) meta.push(appLabel(e.app));
  meta.push(F.duration(e.seconds));
  if (long || expanded) meta.push(F.plural(lang, words(e.text), 'common.word_one', 'common.word_many'));
  // The wait is a tuning figure: it only shows on an expanded dictation.
  if (expanded && e.latency > 0) meta.push(t('history.wait', { value: F.latency(lang, e.latency) }));
  if (e.ia != null && !discarded) meta.push(t('history.byAI'));

  const copy = () => call('copy_text', { text: shown });
  const paste = () => call('paste_text', { text: shown });

  const save = async () => {
    const r = await call('correct_dictation', { id: e.id, text: draft });
    setEditing(false);
    setNote(r.learned.length
      ? t('history.learned', { words: r.learned.join(', ') })
      : r.corrections === 0 ? t('history.correctedNothing') : t('history.correctedKnown'));
  };

  const classes = ['hrow', expanded && 'is-expanded', hoverAtStart && 'is-hover', cancelled && 'is-cancelled'].filter(Boolean).join(' ');

  return (
    <article
      className={classes}
      onClick={(ev) => {
        if (expanded || editing) return;
        // A click on a button or a link inside the row does its own thing.
        if ((ev.target as HTMLElement).closest('button, a, textarea')) return;
        setExpanded(true);
      }}
    >
      <div className="hrow-main">
        {expanded && !editing && (
          <div className="hrow-actions">
            <ActionButton title={t('common.copy')} done={t('common.copied')} icon="copy" confirmedAtStart={confirmedAtStart} onAction={copy} />
            <ActionButton title={t('common.paste')} done={t('common.pasted')} icon="return" help={t('common.pasteHelp')} onAction={paste} />
            <Button title={t('history.correctHelp')} onClick={() => { setDraft(e.text); setNote(''); setShowRaw(false); setEditing(true); }}>
              {t('history.correct')}
            </Button>
            {e.raw !== e.text && (
              <Button kind="quiet" title={t('history.rawHelp')} onClick={() => setShowRaw((v) => !v)}>
                {showRaw ? t('history.showFinal') : t('history.showRaw')}
              </Button>
            )}
            <span className="spacer" />
            {onDelete && <Button kind="destructive" onClick={() => onDelete(e.id)}>{t('history.delete')}</Button>}
            <IconButton icon="chevronUp" label={t('common.collapse')} size={11} onClick={() => setExpanded(false)} />
          </div>
        )}
        {editing ? (
          <div className="hrow-editor">
            <textarea
              className="field field-reading"
              aria-label={t('history.editLabel')}
              value={draft}
              autoFocus
              spellCheck={false}
              style={{ height: editorHeight(draft) }}
              onChange={(ev) => setDraft(ev.target.value)}
              onKeyDown={(ev) => {
                if (ev.key === 'Escape') { ev.preventDefault(); setEditing(false); }
                if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey) && draft.trim()) { ev.preventDefault(); void save(); }
              }}
            />
            <div className="hrow-editor-bar">
              <span className="secondary-text">{t('history.editHint')}</span>
              <span className="spacer" />
              <Button kind="quiet" onClick={() => setEditing(false)}>{t('common.cancel')}</Button>
              <Button kind="primary" disabled={!draft.trim()} onClick={() => void save()}>{t('common.save')}</Button>
            </div>
          </div>
        ) : (
          <p className={expanded ? 'hrow-text is-full' : 'hrow-text'}>{shown}</p>
        )}
        <div className="hrow-meta">
          <span className="meta">{meta.join(' · ')}</span>
          {cancelled && <Tag text={t('history.tag.cancelled')} tone="accent" title={t('history.tag.cancelledHelp')} />}
          {k === 'command' && <Tag text={t('history.tag.command')} />}
          {k === 'retranscription' && <Tag text={t('history.tag.retranscribed')} />}
          {discarded && <Tag text={t('history.tag.aiDiscarded')} tone="negative" title={aiReason(e)} />}
          {showRaw && <Tag text={t('history.tag.raw')} />}
          {!expanded && long && <LinkButton onClick={() => setExpanded(true)}>{t('common.readAll')}</LinkButton>}
        </div>
        {note && <p className="hrow-note">{note}</p>}
        {expanded && !editing && discarded && (
          <p className="hrow-warning">{t('history.aiDiscardedNote', { why: aiReason(e) })}</p>
        )}
        {!expanded && cancelled && !editing && (
          <div className="hrow-quick">
            <ActionButton title={t('common.copy')} done={t('common.copied')} icon="copy" onAction={copy} />
            <ActionButton title={t('common.paste')} done={t('common.pasted')} icon="return" help={t('common.pasteHelp')} onAction={paste} />
          </div>
        )}
      </div>
      {/* Copy on hover; collapsed rows only. Keyboard users get it by expanding the row. */}
      <ActionButton
        className="hrow-copy"
        title={t('common.copy')}
        done={t('common.copied')}
        icon="copy"
        kind="quiet"
        iconOnly
        confirmedAtStart={confirmedAtStart && hoverAtStart && !expanded}
        onAction={copy}
      />
      {!expanded && !editing && (
        <button type="button" className="hrow-expand sr-only-focusable" aria-expanded={false} onClick={() => setExpanded(true)}>
          {t('common.readAll')}
        </button>
      )}
    </article>
  );
});
