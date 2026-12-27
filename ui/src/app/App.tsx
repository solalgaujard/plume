import { useEffect, useMemo, useState, useSyncExternalStore } from 'react';
import type { Page } from '../backend/contract';
import { Announcer } from '../components/Announcer';
import { ToastView, freezeToasts, showToast } from '../components/Toast';
import { dev, scenario } from '../dev/options';
import { I18nContext, makeI18n, resolveLang, useI18n } from '../i18n';
import { AIPage } from '../pages/AIPage';
import { DiagnosticsPage } from '../pages/DiagnosticsPage';
import { DictionaryPage } from '../pages/DictionaryPage';
import { HistoryPage } from '../pages/HistoryPage';
import { HomePage } from '../pages/HomePage';
import { ImprovementPage } from '../pages/ImprovementPage';
import { SettingsPage } from '../pages/SettingsPage';
import { SnippetsPage } from '../pages/SnippetsPage';
import { PAGE_ORDER, Sidebar } from './Sidebar';
import { deviceName } from '../components/Bits';
import { onFileOver, onNavigate, useApp } from './store';

const darkQuery = typeof matchMedia === 'undefined' ? null : matchMedia('(prefers-color-scheme: dark)');

function useSystemDark(): boolean {
  return useSyncExternalStore(
    (l) => {
      darkQuery?.addEventListener('change', l);
      return () => darkQuery?.removeEventListener('change', l);
    },
    () => darkQuery?.matches ?? false,
  );
}

function PageView({ page, go }: { page: Page; go: (p: Page) => void }) {
  switch (page) {
    case 'home': return <HomePage go={go} />;
    case 'history': return <HistoryPage />;
    case 'dictionary': return <DictionaryPage />;
    case 'snippets': return <SnippetsPage />;
    case 'ai': return <AIPage />;
    case 'improvement': return <ImprovementPage />;
    case 'settings': return <SettingsPage />;
    case 'diagnostics': return <DiagnosticsPage />;
  }
}

/** Covers the page while a file is held over the window. The app does the rest when it is dropped. */
function DropFile() {
  const i18n = useI18n();
  const platform = useApp((s) => s.system.platform);
  const [over, setOver] = useState(scenario('fichier'));
  useEffect(() => onFileOver(setOver), []);
  return (
    <div className="drop-file" data-over={over} aria-hidden={!over}>
      <p className="heading">{i18n.t('history.dropFile')}</p>
      <p className="label-muted">{i18n.t('history.dropFileDetail', { device: deviceName(platform, i18n) })}</p>
    </div>
  );
}

function Window() {
  const [page, setPage] = useState<Page>(dev.page ?? 'home');
  const system = useApp((s) => s.system);
  const appearance = useApp((s) => s.settings.appearance);
  const systemDark = useSystemDark();
  const { t } = useI18n();

  // Theme, glass and platform on <html>: the CSS reads them.
  useEffect(() => {
    const html = document.documentElement;
    if (appearance === 'system') delete html.dataset.theme;
    else html.dataset.theme = appearance;
  }, [appearance]);
  useEffect(() => {
    const html = document.documentElement;
    html.dataset.platform = system.platform;
    html.dataset.glass = String(system.glass);
  }, [system.platform, system.glass]);

  // Cmd+1 to Cmd+8 (Ctrl on Windows): one page per digit, in sidebar order. No animation: a keyboard action.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = system.platform === 'macos' ? e.metaKey : e.ctrlKey;
      if (!mod || e.altKey || e.shiftKey) return;
      const n = Number(e.key);
      const target = Number.isInteger(n) && n >= 1 && n <= 8 ? PAGE_ORDER[n - 1] : undefined;
      if (target) {
        e.preventDefault();
        setPage(target);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [system.platform]);

  useEffect(() => onNavigate((e) => setPage(e.page)), []);

  useEffect(() => {
    if (scenario('message')) {
      freezeToasts();
      showToast(t('history.removed'), t('common.undo'), () => undefined);
    }
  }, []);

  return (
    <div className="window">
      {system.platform === 'macos' && <div className="drag-strip" data-tauri-drag-region aria-hidden />}
      <Sidebar page={page} go={setPage} systemDark={systemDark} />
      <main className="detail" aria-label={t(`page.${page}`)}>
        <PageView key={page} page={page} go={setPage} />
        <DropFile />
        <ToastView />
      </main>
      <Announcer />
    </div>
  );
}

export function App() {
  const iface = useApp((s) => s.settings.interfaceLanguage);
  const locale = useApp((s) => s.system.locale);
  const lang = resolveLang(iface, locale);
  const i18n = useMemo(() => makeI18n(lang), [lang]);
  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  return (
    <I18nContext.Provider value={i18n}>
      <Window />
    </I18nContext.Provider>
  );
}
