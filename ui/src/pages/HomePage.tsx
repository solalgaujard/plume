import { useCallback, useState } from 'react';
import type { KeyToken, Page } from '../backend/contract';
import { call, updateSettings, useApp } from '../app/store';
import { hotkeyOption, hotkeyShort, isReady, transcriptionText } from '../app/derived';
import { KeyCap, deviceName } from '../components/Bits';
import { LinkButton } from '../components/Button';
import { RuledSection, ScrollColumn, StepRow, Rule } from '../components/Layout';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { HistoryRow } from './HistoryRow';

/**
 * Home says where Plume stands, what it wrote, and recalls the gestures. Until set-up is done, it becomes the
 * getting-started page: one step per thing to do.
 */
export function HomePage({ go }: { go: (p: Page) => void }) {
  const i18n = useI18n();
  const { t, lang } = i18n;
  const status = useApp((s) => s.status);
  const system = useApp((s) => s.system);
  const settings = useApp((s) => s.settings);
  const history = useApp((s) => s.history);
  const stats = useApp((s) => s.stats);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const toggle = useCallback((id: string, on: boolean) => setExpanded((s) => {
    const n = new Set(s);
    if (on) n.add(id); else n.delete(id);
    return n;
  }), []);

  const ready = isReady(status, system);
  const key = hotkeyShort(system, settings.hotkey, i18n);
  const hk = hotkeyOption(system, settings.hotkey);
  const device = deviceName(system.platform, i18n);
  const needsSetup = !ready || stats.lifetime.dictations === 0;
  const missing = system.permissions.filter((p) => !status.permissions[p]).length;

  const title = ready ? t('home.ready')
    : missing > 0 ? t('home.almost')
    : status.transcription.state === 'downloading' ? t('home.moment')
    : t('home.stopped');
  const subtitle = missing > 0
    ? (missing === 2 ? t('home.missingTwo') : t('home.missingOne')) + t('home.missingWhy', { os: t(system.platform === 'macos' ? 'os.macos' : 'os.windows') })
    : transcriptionText(status, i18n);

  const figures = () => {
    const today = stats.today;
    const st = stats.lifetime;
    const savedMin = (s: typeof st) => Math.max(0, s.words / 40 - s.seconds / 60);
    const wpm = st.seconds > 5 ? Math.round(st.words / (st.seconds / 60)) : 0;
    const word = (n: number) => t(lang === 'fr' ? (n >= 2 ? 'common.word_many' : 'common.word_one') : n === 1 ? 'common.word_one' : 'common.word_many');
    const tiles = [
      { label: t('home.fig.today'), value: F.count(lang, today.words), unit: word(today.words), detail: F.plural(lang, today.dictations, 'common.dictation_one', 'common.dictation_many') },
      { label: t('home.fig.savedToday'), value: F.saved(savedMin(today)), unit: '', detail: t('home.fig.keyboard') },
      { label: t('home.fig.total'), value: F.compact(lang, st.words), unit: word(st.words), detail: st.since ? t('home.fig.since', { date: F.shortDate(lang, new Date(st.since)) }) : F.plural(lang, st.dictations, 'common.dictation_one', 'common.dictation_many') },
      { label: t('home.fig.savedTotal'), value: F.saved(savedMin(st)), unit: '', detail: wpm > 0 ? t('home.fig.wpm', { n: wpm }) : t('home.fig.keyboard') },
    ];
    return (
      <div className="figures">
        {tiles.map((f) => (
          <div key={f.label} className="figure">
            <span className="figure-label">{f.label}</span>
            <span className="figure-value">
              <span className="figure-number">{f.value}</span>
              {f.unit && <span className="figure-unit">{f.unit}</span>}
            </span>
            <span className="figure-detail">{f.detail}</span>
          </div>
        ))}
      </div>
    );
  };

  const recent = history.slice(0, 3);
  const keys = hk.keys;
  return (
    <ScrollColumn spacing={40} className="home">
      <header className="headline">
        <h1 className="display">
          {title}<span className={ready ? 'display-dot is-on' : 'display-dot'}>.</span>
        </h1>
        {ready ? (
          <p className="headline-sub">
            {t('home.holdBefore')} {keys.map((k) => <KeyCap key={k} token={k} />)} {t('home.holdAfter')}
          </p>
        ) : (
          <p className="headline-sub">{subtitle}</p>
        )}
      </header>

      {needsSetup ? (
        <RuledSection title={t('home.setup')}>
          <StepRow done={!!status.permissions.microphone} title={t('home.step.mic')} detail={t('home.step.micDetail', { device })} button={t('common.allow')}
            onAction={() => { void call('request_permission', { kind: 'microphone' }); void call('open_system_settings', { pane: 'microphone' }); }} />
          {system.permissions.includes('accessibility') && (
            <StepRow done={!!status.permissions.accessibility} title={t('home.step.ax')} detail={t('home.step.axDetail')} button={t('common.allow')}
              onAction={() => { void call('request_permission', { kind: 'accessibility' }); void call('open_system_settings', { pane: 'accessibility' }); }} />
          )}
          {system.fnKeyFree === false && settings.hotkey === 'fn' && (
            <StepRow done={false} optional title={t('set.fnStep')} detail={t('set.fnStepDetail')} button={t('set.openKeyboard')}
              onAction={() => void call('open_system_settings', { pane: 'keyboard' })} />
          )}
          <StepRow done={status.transcription.state === 'ready'} title={t('home.step.model')}
            detail={status.transcription.state === 'ready' ? t('home.step.modelReady', { device }) : transcriptionText(status, i18n)} />
          {system.claudeCode && (
            <StepRow done={settings.engine !== 'off'} optional title={t('home.step.ai')} detail={t('home.step.aiDetail')} button={t('home.step.aiButton')}
              onAction={() => updateSettings({ engine: 'claudeCode', polishEngine: 'claudeCode', autoReview: true })} />
          )}
          <StepRow done={stats.lifetime.dictations > 0} title={t('home.step.first')} detail={t('home.step.firstDetail', { key })} />
        </RuledSection>
      ) : figures()}

      {recent.length > 0 && (
        <section className="recent">
          <div className="ruled-head">
            <h2 className="heading">{t('home.recent')}</h2>
            <LinkButton onClick={() => go('history')}>{t('home.allHistory')}</LinkButton>
          </div>
          <Rule />
          <div className="recent-list">
            {recent.map((e) => (
              <HistoryRow key={e.id} e={e} expanded={expanded.has(e.id)} onExpand={toggle} />
            ))}
          </div>
        </section>
      )}

      <RuledSection title={t('home.gestures')}>
        <Gesture keys={keys} hint={t('home.g.held')} effect={t('home.g.dictate')} />
        <Gesture keys={keys.length === 1 ? [...keys, ...keys] : keys} hint={t('home.g.twice')} effect={t('home.g.handsFree', { key })} />
        <Gesture keys={[...keys, hk.commandModifier]} effect={t('home.g.command')} />
        <Gesture keys={system.shortcuts.cancel} effect={t('home.g.cancel')} />
        <Gesture keys={system.shortcuts.pasteLast} effect={t('home.g.paste')} />
        <Gesture spoken={t('home.g.newline')} effect={t('home.g.newlineEffect')} />
      </RuledSection>
    </ScrollColumn>
  );
}

function Gesture({ keys = [], spoken, hint, effect }: { keys?: KeyToken[]; spoken?: string; hint?: string; effect: string }) {
  const { lang } = useI18n();
  return (
    <div className="gesture">
      <div className="gesture-keys">
        {spoken ? (
          <span className="gesture-spoken">{lang === 'fr' ? `« ${spoken} »` : `“${spoken}”`}</span>
        ) : (
          <>
            {keys.map((k, i) => <KeyCap key={i} token={k} />)}
            {hint && <span className="gesture-hint">{hint}</span>}
          </>
        )}
      </div>
      <span className="gesture-effect">{effect}</span>
    </div>
  );
}
