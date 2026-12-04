import { useState, type ReactNode } from 'react';
import type { Snippet } from '../backend/contract';
import { getState, updateSettings, useApp } from '../app/store';
import { ActionButton, Button, IconButton } from '../components/Button';
import { AutoTextArea, Field } from '../components/Controls';
import { EmptyState, PageScaffold, RuledSection, Rule, ScrollColumn } from '../components/Layout';
import { showToast } from '../components/Toast';
import { scenario } from '../dev/options';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { newId } from '../lib/settings';

/** Voice shortcuts: a phrase said during a dictation, replaced by a full text. */
export function SnippetsPage() {
  const { t, lang } = useI18n();
  const snippets = useApp((s) => s.settings.snippets);
  const [trigger, setTrigger] = useState('');
  const [text, setText] = useState('');
  const [problem, setProblem] = useState('');
  const [editing, setEditing] = useState<string | null>(() => (scenario('edition') ? getState().settings.snippets[0]?.id ?? null : null));

  const norm = (s: string) => s.trim().toLowerCase();
  const issue = (sn: Snippet) => {
    if (!norm(sn.trigger)) return t('snip.noTrigger');
    if (snippets.some((o) => o.id !== sn.id && norm(o.trigger) === norm(sn.trigger))) return t('snip.duplicate');
    return '';
  };

  const add = () => {
    const tr = trigger.trim();
    if (!tr || !text) return false;
    if (snippets.some((o) => norm(o.trigger) === tr.toLowerCase())) {
      setProblem(t('snip.exists', { trigger: tr }));
      return false;
    }
    updateSettings({ snippets: [{ id: newId(), trigger: tr, text }, ...snippets] });
    setTrigger('');
    setText('');
    setProblem('');
    return true;
  };

  const change = (id: string, patch: Partial<Snippet>) =>
    updateSettings({ snippets: getState().settings.snippets.map((s) => (s.id === id ? { ...s, ...patch } : s)) });

  const remove = (sn: Snippet) => {
    const i = snippets.findIndex((s) => s.id === sn.id);
    if (i < 0) return;
    if (editing === sn.id) setEditing(null);
    updateSettings({ snippets: snippets.filter((s) => s.id !== sn.id) });
    showToast(t('snip.removed', { trigger: sn.trigger }), t('common.undo'), () => {
      const now = getState().settings.snippets;
      if (now.some((s) => s.id === sn.id)) return;
      const next = [...now];
      next.splice(Math.min(i, next.length), 0, sn);
      updateSettings({ snippets: next });
    });
  };

  return (
    <PageScaffold title={t('page.snippets')} note={t('snip.note')}>
      <ScrollColumn>
        <RuledSection title={t('snip.new')}>
          <SnippetEditor trigger={trigger} text={text} setTrigger={setTrigger} setText={setText} examples problem={problem} className="snippet-new">
            <ActionButton title={t('snip.add')} done={t('common.added')} kind="primary" disabled={!trigger.trim() || !text} onAction={add} />
          </SnippetEditor>
        </RuledSection>
        {snippets.length === 0 ? (
          <div className="snippets-empty">
            <EmptyState title={t('snip.empty')} text={t('snip.emptyText')} />
          </div>
        ) : (
          <section>
            <h2 className="heading ruled-title">{F.plural(lang, snippets.length, 'snip.count_one', 'snip.count_many')}</h2>
            <Rule />
            {snippets.map((sn) => editing === sn.id ? (
              <div key={sn.id} className="snippet-editing">
                <SnippetEditor trigger={sn.trigger} text={sn.text} setTrigger={(v) => change(sn.id, { trigger: v })} setText={(v) => change(sn.id, { text: v })} problem={issue(sn)}>
                  <Button kind="destructive" onClick={() => remove(sn)}>{t('snip.remove')}</Button>
                  <Button kind="primary" onClick={() => setEditing(null)}>{t('snip.done')}</Button>
                </SnippetEditor>
              </div>
            ) : (
              <SnippetRow key={sn.id} sn={sn} issue={issue(sn)} onEdit={() => setEditing(sn.id)} onRemove={() => remove(sn)} />
            ))}
          </section>
        )}
      </ScrollColumn>
    </PageScaffold>
  );
}

/** A shortcut in the list: on the left what you say, on the right what Plume writes. A click opens it for editing. */
function SnippetRow({ sn, issue, onEdit, onRemove }: { sn: Snippet; issue: string; onEdit: () => void; onRemove: () => void }) {
  const { t, lang } = useI18n();
  const quote = (s: string) => (lang === 'fr' ? `« ${s} »` : `“${s}”`);
  return (
    <div className="snippet-row" onClick={(e) => { if (!(e.target as HTMLElement).closest('button')) onEdit(); }}>
      <div className="snippet-line">
        <span className="snippet-trigger">{quote(sn.trigger)}</span>
        <div className="snippet-body">
          <span className="snippet-text">{sn.text}</span>
          {issue && <span className="problem">{issue}</span>}
        </div>
      </div>
      <div className="snippet-actions reveal">
        <Button kind="quiet" onClick={onEdit}>{t('snip.edit')}</Button>
        <IconButton icon="minusCircle" size={14} label={t('snip.removeHelp', { trigger: sn.trigger })} onClick={onRemove} />
      </div>
    </div>
  );
}

/** The two fields of a shortcut, to create one or edit one. */
function SnippetEditor({ trigger, text, setTrigger, setText, examples = false, problem, className, children }: {
  trigger: string; text: string; setTrigger: (v: string) => void; setText: (v: string) => void; examples?: boolean; problem: string; className?: string; children: ReactNode;
}) {
  const { t } = useI18n();
  const idT = examples ? 'snip-new-trigger' : undefined;
  return (
    <div className={['snippet-editor', className].filter(Boolean).join(' ')}>
      <div className="snippet-grid">
        <label className="snippet-label" htmlFor={idT}>{t('snip.when')}</label>
        <Field id={idT} placeholder={examples ? t('snip.exampleTrigger') : t('snip.trigger')} aria-label={t('snip.when')} value={trigger} onChange={(e) => setTrigger(e.target.value)} />
        <span className="snippet-label">{t('snip.writes')}</span>
        <AutoTextArea aria-label={t('snip.writes')} placeholder={examples ? t('snip.exampleText') : t('snip.text')} value={text} minRows={1} maxRows={8} onChange={(e) => setText(e.target.value)} />
      </div>
      <div className="snippet-bar">
        {problem && <span className="problem">{problem}</span>}
        <span className="spacer" />
        {children}
      </div>
    </div>
  );
}
