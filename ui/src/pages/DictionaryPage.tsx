import { useState, type ReactNode } from 'react';
import type { WordFix } from '../backend/contract';
import { getState, updateSettings, useApp } from '../app/store';
import { ActionButton, IconButton } from '../components/Button';
import { Field, Segmented } from '../components/Controls';
import { Icon } from '../components/Icon';
import { EmptyState, PageScaffold, Rule } from '../components/Layout';
import { showToast } from '../components/Toast';
import { scenario } from '../dev/options';
import { useI18n, type MessageKey } from '../i18n';
import * as F from '../lib/formats';
import { useProgressive } from '../lib/progressive';
import { PROMPT_SIZE, newId } from '../lib/settings';
import { FixText } from './FixText';

type Tab = 'words' | 'fixes';

/** The dictionary: names Plume must know how to write, and what it mishears. */

export function DictionaryPage() {
  const { t, lang } = useI18n();
  const vocabulary = useApp((s) => s.settings.vocabulary);
  const fixes = useApp((s) => s.settings.fixes);
  const [tab, setTab] = useState<Tab>(scenario('corrections') ? 'fixes' : 'words');
  const [word, setWord] = useState('');
  const [from, setFrom] = useState('');
  const [to, setTo] = useState('');
  const [problem, setProblem] = useState('');
  const mounted = useProgressive();

  const addWord = () => {
    const w = word.trim();
    if (!w) return false;
    const existing = vocabulary.find((v) => v.toLowerCase() === w.toLowerCase());
    if (existing) {
      setProblem(t('dict.exists', { word: existing }));
      return false;
    }
    updateSettings({ vocabulary: [w, ...vocabulary] });
    setWord('');
    setProblem('');
    return true;
  };

  const addFix = () => {
    const f = from.trim();
    const tt = to.trim();
    if (!f || !tt) return false;
    if (f === tt) {
      setProblem(t('dict.same'));
      return false;
    }
    const existing = fixes.find((x) => x.from.toLowerCase() === f.toLowerCase());
    if (existing) {
      setProblem(t('dict.fixExists', { from: existing.from, to: existing.to }));
      return false;
    }
    updateSettings({ fixes: [{ id: newId(), from: f, to: tt }, ...fixes] });
    setFrom('');
    setTo('');
    setProblem('');
    return true;
  };

  const removeWord = (w: string) => {
    const i = vocabulary.indexOf(w);
    if (i < 0) return;
    updateSettings({ vocabulary: vocabulary.filter((x) => x !== w) });
    showToast(t('dict.removed', { word: w }), t('common.undo'), () => {
      const now = getState().settings.vocabulary;
      if (now.includes(w)) return;
      const next = [...now];
      next.splice(Math.min(i, next.length), 0, w);
      updateSettings({ vocabulary: next });
    });
  };

  const removeFix = (fx: WordFix) => {
    const i = fixes.findIndex((x) => x.id === fx.id);
    if (i < 0) return;
    updateSettings({ fixes: fixes.filter((x) => x.id !== fx.id) });
    showToast(t('dict.fixRemoved', { from: fx.from }), t('common.undo'), () => {
      const now = getState().settings.fixes;
      if (now.some((x) => x.id === fx.id)) return;
      const next = [...now];
      next.splice(Math.min(i, next.length), 0, fx);
      updateSettings({ fixes: next });
    });
  };

  const source = (s?: string | null): string =>
    t((s === 'revue' || s === 'retouche' || s === 'historique' ? `dict.src.${s}` : 'dict.src.other') as MessageKey);

  const empty = (none: boolean, title: string, text: string) => (
    <div className="column">
      {none ? <EmptyState title={title} text={text} /> : <EmptyState title={t('dict.notYet')} text={t('dict.notYetText')} />}
    </div>
  );

  // What is typed to add also filters the list: you see at once whether the word is there already.
  let list: ReactNode;
  if (tab === 'words') {
    const needle = F.folded(word.trim());
    const words = vocabulary.filter((w) => !needle || F.folded(w).includes(needle));
    list = words.length === 0 ? empty(vocabulary.length === 0, t('dict.noWords'), t('dict.noWordsText')) : (
      <div className="scroll">
        <div className="column scroll-column dict-list">
          <Rule />
          {/* Words in columns, like the index of a notebook: thirty of them read at a glance. */}
          <ul className="word-grid">
            {words.slice(0, mounted).map((w) => (
              <DictRow key={w} removeLabel={t('dict.remove', { word: w })} onRemove={() => removeWord(w)}>
                <span className="word" title={w}>{w}</span>
              </DictRow>
            ))}
          </ul>
          {vocabulary.length > PROMPT_SIZE && !needle && <p className="ruled-footer">{t('dict.promptSize', { n: PROMPT_SIZE })}</p>}
        </div>
      </div>
    );
  } else {
    const heard = F.folded(from.trim());
    const written = F.folded(to.trim());
    const shown = fixes.filter((f) => (!heard || F.folded(f.from).includes(heard)) && (!written || F.folded(f.to).includes(written)));
    list = shown.length === 0 ? empty(fixes.length === 0, t('dict.noFixes'), t('dict.noFixesText')) : (
      <div className="scroll">
        <div className="column scroll-column dict-list">
          <Rule />
          <ul>
            {shown.slice(0, mounted).map((f) => (
              <DictRow key={f.id} removeLabel={t('dict.removeFix', { from: f.from })} onRemove={() => removeFix(f)}>
                <FixText from={f.from} to={f.to} strong={false} />
                <span className="spacer" />
                {f.learned && <span className="small-faint">{source(f.source)}</span>}
              </DictRow>
            ))}
          </ul>
        </div>
      </div>
    );
  }

  return (
    <PageScaffold
      title={t('page.dictionary')}
      note={tab === 'words' ? t('dict.noteWords') : t('dict.noteFixes')}
      trailing={
        <Segmented<Tab>
          label={t('dict.part')}
          value={tab}
          onChange={(v) => { setTab(v); setProblem(''); }}
          options={[
            { value: 'words', label: `${t('dict.words')}  ${F.count(lang, vocabulary.length)}` },
            { value: 'fixes', label: `${t('dict.fixes')}  ${F.count(lang, fixes.length)}` },
          ]}
        />
      }
    >
      {/* The field stays at the top while the list scrolls. */}
      <div className="column dict-adder">
        <div className="adder">
          {tab === 'words' ? (
            <>
              <Field placeholder={t('dict.addWord')} aria-label={t('dict.addWord')} value={word} onChange={(e) => setWord(e.target.value)} onSubmit={addWord} />
              <ActionButton title={t('common.add')} done={t('common.added')} kind="primary" disabled={!word.trim()} onAction={addWord} />
            </>
          ) : (
            <>
              <Field placeholder={t('dict.from')} aria-label={t('dict.from')} value={from} onChange={(e) => setFrom(e.target.value)} />
              <span className="adder-arrow" role="img" aria-label={t('common.becomes')}><Icon name="arrowRight" size={12} /></span>
              <Field placeholder={t('dict.to')} aria-label={t('dict.to')} value={to} onChange={(e) => setTo(e.target.value)} onSubmit={addFix} />
              <ActionButton title={t('common.add')} done={t('common.added')} kind="primary" disabled={!from.trim() || !to.trim()} onAction={addFix} />
            </>
          )}
        </div>
        {problem && <p className="problem" role="alert">{problem}</p>}
      </div>
      {list}
    </PageScaffold>
  );
}

/** A line of a dictionary list: its content, a rule, and the remove button that shows on hover. */
function DictRow({ removeLabel, onRemove, children }: { removeLabel: string; onRemove: () => void; children: ReactNode }) {
  return (
    <li className="dict-row">
      {children}
      <IconButton icon="minusCircle" label={removeLabel} size={14} className="reveal" onClick={onRemove} />
    </li>
  );
}
