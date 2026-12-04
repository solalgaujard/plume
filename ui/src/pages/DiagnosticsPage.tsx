import { useEffect, useState } from 'react';
import type { Diagnostics } from '../backend/contract';
import { call, useApp } from '../app/store';
import { transcriptionText } from '../app/derived';
import { Tag } from '../components/Bits';
import { ActionButton, Button } from '../components/Button';
import { Icon } from '../components/Icon';
import { PageScaffold, RuledSection, ScrollColumn } from '../components/Layout';
import { scenario } from '../dev/options';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { kind } from '../lib/history';

/** Diagnostics: Plume's state, its figures of the week and its latest errors, to copy for Claude Code. */
export function DiagnosticsPage() {
  const i18n = useI18n();
  const { t, lang } = i18n;
  const status = useApp((s) => s.status);
  const system = useApp((s) => s.system);
  const history = useApp((s) => s.history);
  const [diag, setDiag] = useState<Diagnostics | null>(null);

  useEffect(() => {
    let live = true;
    void call('get_diagnostics').then((d) => live && setDiag(d));
    return () => { live = false; };
  }, []);

  const weekAgo = Date.now() - 7 * 86_400_000;
  const week = history.filter((e) => new Date(e.date).getTime() > weekAgo && kind(e) === 'dictation');
  const count = (prefix: string) => week.filter((e) => (e.ia ?? '').startsWith(prefix)).length;
  const lat = week.map((e) => e.latency).filter((l) => l > 0);
  const avg = lat.length ? lat.reduce((a, b) => a + b, 0) / lat.length : 0;
  const errors = diag?.errors ?? [];
  const realErrors = errors.filter((e) => e.level !== 'warning').length;
  const crashes = diag?.crashes ?? 0;
  const ready = status.transcription.state === 'ready';
  const mic = !!status.permissions.microphone;
  const ax = !!status.permissions.accessibility;

  return (
    <PageScaffold
      title={t('page.diagnostics')}
      note={t('diag.note')}
      trailing={
        <div className="inline-controls">
          <Button onClick={() => void call('open_folder', { kind: 'logs' })}>{t('diag.openLogs')}</Button>
          <ActionButton title={t('diag.copy')} done={t('diag.copied')} icon="copy" kind="primary" help={t('diag.copyHelp')} confirmedAtStart={scenario('copie')} onAction={() => call('copy_report')} />
        </div>
      }
    >
      <ScrollColumn>
        <RuledSection title={t('diag.state')}>
          <Health ok={ready} label={t('diag.transcription')} value={ready ? t('diag.whisperReady') : transcriptionText(status, i18n)} />
          <Health ok={status.hotkeyActive} label={t('diag.hotkey')} value={status.hotkeyActive ? t('diag.active') : t('diag.inactive')} />
          {system.permissions.includes('accessibility') && <Health ok={ax} label={t('diag.ax')} value={ax ? t('diag.granted_f') : t('diag.toGrant')} />}
          <Health ok={mic} label={t('diag.mic')} value={mic ? t('diag.granted_m') : t('diag.toGrant')} />
          <Health ok={system.claudeCode} label={t('diag.claude')} value={system.claudeCode ? t('diag.claudeFound') : t('ai.notFound')} />
          <Fact label={t('diag.version')} value={system.version} />
        </RuledSection>

        <RuledSection title={t('diag.week')}>
          <Fact label={t('diag.dictations')} value={F.count(lang, week.length)} />
          <Fact label={t('diag.avgWait')} value={avg > 0 ? F.latency(lang, avg) : '–'} />
          <Fact label={t('diag.aiApplied')} value={F.count(lang, count('appliquée'))} />
          <Fact label={t('diag.aiDiscarded')} value={F.count(lang, count('écartée'))} />
          <Fact label={t('diag.aiFailed')} value={F.count(lang, count('en échec'))} />
          <Fact label={t('diag.logErrors')} value={F.count(lang, realErrors)} alert={realErrors > 0} />
          <Fact label={t('diag.crashes')} value={F.count(lang, crashes)} alert={crashes > 0} />
        </RuledSection>

        {/* New in Plume 2: where the wait goes, step by step, for the latest dictations. */}
        <RuledSection title={t('diag.timings')} footer={diag?.timings.length ? t('diag.timingsFooter') : undefined}>
          {diag && diag.timings.length === 0 && <p className="label-muted row-pad">{t('diag.noTimings')}</p>}
          {diag && diag.timings.length > 0 && (
            <div className="timings-wrap">
              <table className="timings">
                <thead>
                  <tr>
                    <th scope="col">{t('diag.colWhen')}</th>
                    <th scope="col">{t('diag.colTranscription')}</th>
                    <th scope="col">{t('diag.colAI')}</th>
                    <th scope="col">{t('diag.colTotal')}</th>
                  </tr>
                </thead>
                <tbody>
                  {diag.timings.map((tm) => {
                    const max = Math.max(...diag.timings.map((x) => x.total), 0.1);
                    return (
                      <tr key={tm.id}>
                        <th scope="row">
                          <span className="meta">{F.time(new Date(tm.date))} · {F.duration(tm.audio)}</span>
                        </th>
                        <td className="num">{F.latency(lang, tm.transcription)}</td>
                        <td className="num">{tm.ai > 0 ? F.latency(lang, tm.ai) : '–'}</td>
                        <td className="num total">
                          {/* The bar is the wait, split into its two steps: transcription, then AI. */}
                          <span className="timing-bar" aria-hidden>
                            <span className="timing-tr" style={{ width: `${(tm.transcription / max) * 100}%` }} />
                            <span className="timing-ai" style={{ width: `${(tm.ai / max) * 100}%` }} />
                          </span>
                          {F.latency(lang, tm.total)}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </RuledSection>

        <RuledSection title={errors.length ? `${t('diag.errors')} · ${errors.length}` : t('diag.errors')}>
          {errors.length === 0 && <p className="label-muted row-pad">{t('diag.noErrors')}</p>}
          {errors.slice(0, 25).map((e) => (
            <div key={e.ts + e.msg} className="log-entry">
              <div className="log-head">
                <Tag text={e.level === 'warning' ? t('diag.warning') : t('diag.error')} tone={e.level === 'warning' ? 'accent' : 'negative'} />
                <span className="meta">{e.cat} · {F.moment(lang, new Date(e.ts))}</span>
              </div>
              <p className="log-msg">{e.msg}</p>
              <p className="log-at selectable">{e.at}{e.ctx ? ' · ' + Object.entries(e.ctx).map(([k, v]) => `${k}=${v}`).sort().join(' ') : ''}</p>
            </div>
          ))}
        </RuledSection>
      </ScrollColumn>
    </PageScaffold>
  );
}

function Health({ ok, label, value }: { ok: boolean; label: string; value: string }) {
  const { t } = useI18n();
  return (
    <div className="fact">
      <span className={ok ? 'health is-ok' : 'health is-bad'} role="img" aria-label={ok ? t('diag.good') : t('diag.problem')}>
        <Icon name={ok ? 'checkCircle' : 'warning'} size={15} />
      </span>
      <span className="fact-label">{label}</span>
      <span className="fact-value">{value}</span>
    </div>
  );
}

function Fact({ label, value, alert = false }: { label: string; value: string; alert?: boolean }) {
  return (
    <div className="fact">
      <span className="fact-label">{label}</span>
      <span className={alert ? 'fact-value num is-alert' : 'fact-value num'}>{value}</span>
    </div>
  );
}
