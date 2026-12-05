import type { Page } from '../backend/contract';
import { useI18n, type MessageKey } from '../i18n';
import { toggledAppearance } from '../lib/settings';
import { Icon, IconSwap, type IconName } from '../components/Icon';
import { StatusDot } from '../components/Bits';
import { updateSettings, useApp } from './store';
import { hotkeyShort, isReady } from './derived';

export const PAGE_ICONS: Record<Page, IconName> = {
  home: 'house',
  history: 'clock',
  dictionary: 'book',
  snippets: 'quote',
  ai: 'pencil',
  improvement: 'cap',
  settings: 'gear',
  diagnostics: 'ecg',
};

/** Work pages at the top, by group; the app itself at the bottom (Wispr Flow, Granola): rarely visited. */
const WORK: { title: MessageKey; pages: Page[] }[] = [
  { title: 'group.dictations', pages: ['home', 'history'] },
  { title: 'group.writing', pages: ['dictionary', 'snippets', 'ai', 'improvement'] },
];
const APP: { title: MessageKey; pages: Page[] } = { title: 'group.app', pages: ['settings', 'diagnostics'] };

/** Order of the sidebar, for Cmd+1…8. */
export const PAGE_ORDER: Page[] = [...WORK.flatMap((g) => g.pages), ...APP.pages];

function Row({ page, selected, go }: { page: Page; selected: boolean; go: (p: Page) => void }) {
  const { t } = useI18n();
  return (
    <li>
      <button type="button" className="side-row" aria-current={selected ? 'page' : undefined} onClick={() => go(page)}>
        <Icon name={PAGE_ICONS[page]} size={17} fill={selected} className="side-icon" />
        <span className="side-label">{t(`page.${page}` as MessageKey)}</span>
      </button>
    </li>
  );
}

function Group({ title, pages, page, go }: { title: MessageKey; pages: Page[]; page: Page; go: (p: Page) => void }) {
  const { t } = useI18n();
  const id = `group-${title}`;
  return (
    <div className="side-group" role="group" aria-labelledby={id}>
      <h2 id={id} className="side-group-title">{t(title)}</h2>
      <ul>
        {pages.map((p) => <Row key={p} page={p} selected={p === page} go={go} />)}
      </ul>
    </div>
  );
}

export function Sidebar({ page, go, systemDark }: { page: Page; go: (p: Page) => void; systemDark: boolean }) {
  const { t } = useI18n();
  const status = useApp((s) => s.status);
  const system = useApp((s) => s.system);
  const settings = useApp((s) => s.settings);
  const i18n = useI18n();
  const key = hotkeyShort(system, settings.hotkey, i18n);
  const ready = isReady(status, system);

  const missing = system.permissions.some((p) => !status.permissions[p]);
  const [dot, text] = ((): ['on' | 'ring' | 'off' | 'alert', string] => {
    if (missing) return ['alert', t('status.toAllow')];
    if (status.transcription.state !== 'ready') return ['off', t('status.preparing')];
    if (status.activity === 'listening') return ['on', t('status.listening')];
    if (status.activity === 'processing') return ['ring', t('status.processing')];
    return ['on', t('status.ready', { key })];
  })();
  const dark = settings.appearance === 'dark' || (settings.appearance === 'system' && systemDark);
  const themeLabel = dark ? t('theme.toLight') : t('theme.toDark');

  return (
    <aside className="sidebar">
      <div className="side-panel">
        <div className="wordmark" role="img" aria-label="Plume" translate="no">
          <span className="wordmark-word">Plume</span>
          <span className="wordmark-dot">.</span>
        </div>
        <nav className="side-nav" aria-label={t('sidebar.nav')}>
          <div className="side-scroll">
            {WORK.map((g) => <Group key={g.title} title={g.title} pages={g.pages} page={page} go={go} />)}
          </div>
          <Group title={APP.title} pages={APP.pages} page={page} go={go} />
        </nav>
        <div className="side-rule" aria-hidden />
        <div className="side-status">
          <button
            type="button"
            className="status-button"
            title={ready ? t('status.readyHelp', { key }) : t('status.openSettings')}
            onClick={() => go(ready ? 'home' : 'settings')}
          >
            <StatusDot state={dot} />
            <span className="status-text">{text}</span>
          </button>
          <button
            type="button"
            className="theme-button"
            title={themeLabel}
            aria-label={themeLabel}
            onClick={() => updateSettings({ appearance: toggledAppearance(settings.appearance, systemDark) })}
          >
            <IconSwap a="moon" b="sun" on={dark} size={16} />
          </button>
        </div>
      </div>
    </aside>
  );
}
