import { useState, type ReactNode } from 'react';
import type { ReviewSuggestion } from '../backend/contract';
import { call, updateSettings, useApp } from '../app/store';
import { deviceName } from '../components/Bits';
import { Button, LinkButton } from '../components/Button';
import { ConfirmDialog } from '../components/Dialog';
import { PageScaffold, RuledSection, ScrollColumn, SettingRow, ToggleRow } from '../components/Layout';
import { showToast } from '../components/Toast';
import { useI18n } from '../i18n';
import * as F from '../lib/formats';
import { FixText } from './FixText';

/** Learning: what Plume learns from the daily review and from hand corrections. */
export function ImprovementPage() {
  const i18n = useI18n();
  const { t, lang } = i18n;
  const review = useApp((s) => s.review);
  const autoReview = useApp((s) => s.settings.autoReview);
  const fixes = useApp((s) => s.settings.fixes);
  const system = useApp((s) => s.system);
  const device = deviceName(system.platform, i18n);
  const [message, setMessage] = useState('');
  const [allPending, setAllPending] = useState(false);
  const [allApplied, setAllApplied] = useState(false);
  const [confirmReject, setConfirmReject] = useState(false);

  const items = review.state.items;
  const pending = items.filter((s) => s.status === 'proposée');
  const applied = items.filter((s) => s.status === 'appliquée');
  const own = fixes.filter((f) => f.learned && f.source !== 'revue');
  const shownPending = allPending ? pending : pending.slice(0, 8);
  const shownApplied = allApplied ? applied : applied.slice(0, 12);

  const lastDetail = message || (!system.claudeCode ? t('imp.needsClaudeDetail', { device }) : review.state.lastSummary ?? null);

  const run = async () => {
    setMessage('');
    setMessage(await call('run_review'));
  };

  return (
    <PageScaffold title={t('page.improvement')} note={t('imp.note')}>
      <ScrollColumn>
        <RuledSection title={t('imp.review')} footer={t('imp.reviewFooter')}>
          <ToggleRow title={t('imp.daily')} checked={autoReview} onChange={(on) => updateSettings({ autoReview: on })} />
          <SettingRow title={review.state.lastRun ? t('imp.last', { when: F.moment(lang, new Date(review.state.lastRun)) }) : t('imp.never')} detail={lastDetail}>
            <div className="inline-controls">
              {review.running && <span className="spinner" aria-hidden />}
              <Button disabled={review.running || !system.claudeCode} title={system.claudeCode ? t('imp.runHelp') : t('imp.needsClaude', { device })} onClick={() => void run()}>
                {review.running ? t('imp.running') : t('imp.run')}
              </Button>
            </div>
          </SettingRow>
        </RuledSection>

        <RuledSection
          title={pending.length ? `${t('imp.pending')} · ${pending.length}` : t('imp.pending')}
          accessory={pending.length > 1 ? <Button kind="quiet" onClick={() => setConfirmReject(true)}>{t('imp.rejectAll')}</Button> : undefined}
        >
          {pending.length === 0 && <p className="label-muted row-pad">{t('imp.nothing')}</p>}
          {shownPending.map((s) => (
            <Suggestion key={s.id} s={s}>
              <Button kind="quiet" onClick={() => void call('review_action', { id: s.id, action: 'reject' })}>{t('imp.reject')}</Button>
              <Button onClick={() => void call('review_action', { id: s.id, action: 'accept' })}>{t('imp.accept')}</Button>
            </Suggestion>
          ))}
          {pending.length > shownPending.length && (
            <div className="row-link"><LinkButton onClick={() => setAllPending(true)}>{t('imp.more', { n: pending.length - shownPending.length })}</LinkButton></div>
          )}
        </RuledSection>

        {own.length > 0 && (
          <RuledSection title={`${t('imp.own')} · ${own.length}`}>
            {own.map((f) => (
              <div key={f.id} className="suggestion">
                <div className="suggestion-text">
                  <FixText from={f.from} to={f.to} />
                  <span className="secondary-text">{f.source === 'historique' ? t('imp.fromHistory') : t('imp.fromRetouch')}</span>
                </div>
                <Button kind="quiet" onClick={() => { void call('unlearn', { from: f.from, to: f.to }); showToast(t('imp.forgot', { word: f.to })); }}>{t('common.forget')}</Button>
              </div>
            ))}
          </RuledSection>
        )}

        {applied.length > 0 && (
          <RuledSection title={`${t('imp.applied')} · ${applied.length}`}>
            {shownApplied.map((s) => (
              <Suggestion key={s.id} s={s}>
                <Button kind="quiet" onClick={() => { void call('review_action', { id: s.id, action: 'undo' }); showToast(t('imp.forgot', { word: s.to })); }}>{t('common.forget')}</Button>
              </Suggestion>
            ))}
            {applied.length > shownApplied.length && (
              <div className="row-link"><LinkButton onClick={() => setAllApplied(true)}>{t('imp.more', { n: applied.length - shownApplied.length })}</LinkButton></div>
            )}
          </RuledSection>
        )}
      </ScrollColumn>
      <ConfirmDialog
        open={confirmReject}
        title={t('imp.rejectAllTitle', { n: pending.length })}
        text={t('imp.rejectAllText')}
        confirm={t('imp.rejectAllConfirm', { n: pending.length })}
        cancel={t('common.keep')}
        onConfirm={() => pending.forEach((s) => void call('review_action', { id: s.id, action: 'reject' }))}
        onClose={() => setConfirmReject(false)}
      />
    </PageScaffold>
  );
}

function Suggestion({ s, children }: { s: ReviewSuggestion; children: ReactNode }) {
  const { t, lang } = useI18n();
  const meta: string[] = [];
  if (s.kind !== 'correction') meta.push(t('imp.newWord'));
  if (s.status === 'proposée') meta.push(t('imp.confidence', { value: s.confidence }));
  if (s.reason) meta.push(s.reason);
  return (
    <div className="suggestion">
      <div className="suggestion-text">
        <FixText from={s.kind === 'correction' ? s.from : null} to={s.to} />
        {meta.length > 0 && <span className="secondary-text clamp-3">{meta.join(' · ')}</span>}
        {s.example && s.status === 'proposée' && <span className="example clamp-2">{lang === 'fr' ? `« ${s.example} »` : `“${s.example}”`}</span>}
      </div>
      <div className="suggestion-actions">{children}</div>
    </div>
  );
}
