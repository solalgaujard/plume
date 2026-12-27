import { startTransition, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { call, onNavigate, removeLocally, useApp } from '../app/store';
import { Button } from '../components/Button';
import { SearchField } from '../components/Controls';
import { ConfirmDialog } from '../components/Dialog';
import { Icon } from '../components/Icon';
import { EmptyState, PageScaffold, Rule } from '../components/Layout';
import { Menu } from '../components/Menu';
import { showToast } from '../components/Toast';
import { scenario } from '../dev/options';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { days, filter, firstRows } from '../lib/history';
import { HistoryRow } from './HistoryRow';

/** Dictations mounted when the page opens, and added each time the end of the list comes near. */
const FIRST_ROWS = 40;
const MORE_ROWS = 40;

export function HistoryPage() {
  const { t, lang } = useI18n();
  const items = useApp((s) => s.history);
  const platform = useApp((s) => s.system.platform);
  const [search, setSearch] = useState(scenario('recherche') ? 'pull request' : scenario('sans-resultat') ? 'zzzz' : '');
  const [cancelledOnly, setCancelledOnly] = useState(false);
  const [expanded, setExpanded] = useState<Set<string>>(() => {
    if (scenario('deplie') || scenario('copie') || scenario('edition')) {
      const first = items.find((e) => e.text.length > 250) ?? items[0];
      return new Set(first ? [first.id] : []);
    }
    return new Set();
  });
  const [editAtOpen, setEditAtOpen] = useState<string | null>(() =>
    scenario('edition') ? (items.find((e) => e.text.length > 250) ?? items[0])?.id ?? null : null);
  const [confirmClear, setConfirmClear] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);

  const shown = useMemo(() => filter(items, search, cancelledOnly), [items, search, cancelledOnly]);
  const grouped = useMemo(() => days(shown), [shown]);

  // Only the dictations near the screen are mounted: the page opens in one frame whatever the length of the history,
  // and the rest arrives well before the scroll gets there. Search and counts still cover the whole history.
  const [limit, setLimit] = useState(FIRST_ROWS);
  const scroller = useRef<HTMLDivElement>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const visible = useMemo(() => firstRows(grouped, limit), [grouped, limit]);
  const more = limit < shown.length;
  useEffect(() => {
    setLimit(FIRST_ROWS);
    scroller.current?.scrollTo({ top: 0 });
  }, [search, cancelledOnly]);
  useEffect(() => {
    const el = sentinel.current;
    if (!more || !el || typeof IntersectionObserver === 'undefined') return;
    // A new observer after each batch: it reports at once if the end is still near.
    const io = new IntersectionObserver(
      // As a transition: mounting the next batch never holds a frame of the scroll.
      (entries) => entries.some((x) => x.isIntersecting) && startTransition(() => setLimit((n) => n + MORE_ROWS)),
      { root: scroller.current, rootMargin: '1200px 0px' },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [more, limit]);

  // Cmd+F (Ctrl+F) focuses the search.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((platform === 'macos' ? e.metaKey : e.ctrlKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [platform]);

  // Menu bar « Corriger la dernière dictée… »: open the last pasteable dictation in correction mode.
  useEffect(() => onNavigate((e) => {
    if (e.page !== 'history' || !e.editLatest) return;
    const last = items.find((x) => !x.command);
    if (!last) return;
    setSearch('');
    setCancelledOnly(false);
    setExpanded(new Set([last.id]));
    setEditAtOpen(last.id);
  }), [items]);

  // Stable identities: the rows are memoised, and these two must not make every one of them draw again.
  const toggle = useCallback((id: string, on: boolean) => setExpanded((s) => {
    const n = new Set(s);
    if (on) n.add(id); else n.delete(id);
    return n;
  }), []);

  const latest = useRef({ items, t });
  latest.current = { items, t };
  const remove = useCallback(async (id: string) => {
    const { items, t } = latest.current;
    const entry = items.find((e) => e.id === id);
    if (!entry) return;
    removeLocally(id);
    toggle(id, false);
    const { index } = await call('remove_dictation', { id });
    showToast(t('history.removed'), t('common.undo'), () => void call('restore_dictation', { entry, index }));
  }, [toggle]);

  const total = items.length;
  const note = total === 0 ? t('history.noteEmpty')
    : shown.length !== total ? t('history.noteFiltered', { shown: F.plural(lang, shown.length, 'common.dictation_one', 'common.dictation_many'), total: F.count(lang, total) })
    : t('history.noteSince', { count: F.plural(lang, total, 'common.dictation_one', 'common.dictation_many'), date: F.shortDate(lang, new Date(items[items.length - 1]!.date)) });

  const empty = total === 0;
  const trailing = (
    <div className="history-tools" style={{ visibility: empty ? 'hidden' : undefined }}>
      <SearchField ref={searchRef} value={search} onChange={setSearch} placeholder={t('history.search')} width={220} disabled={empty} />
      <Menu
        label={t('history.options')}
        title={t('history.optionsHelp')}
        className={cancelledOnly ? 'is-active' : undefined}
        trigger={<Icon name={cancelledOnly ? 'filter' : 'ellipsis'} size={16} />}
        items={[
          { label: t('history.transcribeFile'), onSelect: () => void call('transcribe_file') },
          { label: t('history.cancelledOnly'), checked: cancelledOnly, onSelect: () => setCancelledOnly((v) => !v) },
          { label: t('history.clear'), destructive: true, separated: true, disabled: empty, onSelect: () => setConfirmClear(true) },
        ]}
      />
    </div>
  );

  return (
    <PageScaffold title={t('page.history')} note={note} trailing={trailing}>
      {empty ? (
        <div className="column"><EmptyState title={t('history.empty')} text={t('history.emptyText')} /></div>
      ) : shown.length === 0 ? (
        <div className="column">
          <EmptyState title={search ? t('history.nothingFor', { search }) : t('history.noCancelled')} text={t('history.searchScope')}>
            <Button onClick={() => { setSearch(''); setCancelledOnly(false); }}>{t('history.showAll')}</Button>
          </EmptyState>
        </div>
      ) : (
        <div className="scroll history-scroll" ref={scroller}>
          {visible.map((day) => (
            <section key={day.day} className="day" aria-label={F.dayTitle(lang, new Date(day.day))}>
              {/* The day title stays at the top while its dictations scroll: its name, its count on the right, a rule. */}
              <div className="day-head">
                <div className="column">
                  <div className="ruled-head day-head-row">
                    <h2 className="heading">{F.dayTitle(lang, new Date(day.day))}</h2>
                    {day.counted > 0 && (
                      <span className="meta">
                        {F.plural(lang, day.counted, 'common.dictation_one', 'common.dictation_many')} · {F.plural(lang, day.words, 'common.word_one', 'common.word_many')}
                      </span>
                    )}
                  </div>
                  <Rule />
                </div>
              </div>
              <div className="column day-list">
                {day.entries.map((e) => (
                  <HistoryRow
                    key={e.id === editAtOpen ? `edit-${e.id}` : e.id}
                    e={e}
                    expanded={expanded.has(e.id)}
                    onExpand={toggle}
                    onDelete={remove}
                    hoverAtStart={scenario('copie') && e.id === shown[0]?.id}
                    confirmedAtStart={scenario('copie')}
                    startEditing={e.id === editAtOpen}
                  />
                ))}
              </div>
            </section>
          ))}
          {more && <div ref={sentinel} className="history-more" aria-hidden />}
        </div>
      )}
      <ConfirmDialog
        open={confirmClear}
        title={t('history.clearTitle', { count: F.plural(lang, total, 'common.dictation_one', 'common.dictation_many') })}
        text={t('history.clearText')}
        confirm={t('history.clearConfirm')}
        cancel={t('common.keep')}
        onConfirm={() => void call('clear_history')}
        onClose={() => setConfirmClear(false)}
      />
    </PageScaffold>
  );
}
