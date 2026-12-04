import { useEffect, useState } from 'react';
import type { AppRule, AppsReport, Engine, Style, TrialResult } from '../backend/contract';
import { call, getState, updateSettings, useApp } from '../app/store';
import { deviceName } from '../components/Bits';
import { ActionButton, Button, IconButton, LinkButton } from '../components/Button';
import { AutoTextArea, Field, Segmented, Select } from '../components/Controls';
import { Icon } from '../components/Icon';
import { PageScaffold, RuledSection, ScrollColumn, SettingRow } from '../components/Layout';
import { Menu } from '../components/Menu';
import { showToast } from '../components/Toast';
import { scenario } from '../dev/options';
import { useI18n, type MessageKey } from '../i18n';
import * as F from '../lib/formats';
import { STYLES, TONES, toneFor, tonePatch, type Tone } from '../lib/settings';

const ENGINES: Engine[] = ['off', 'claudeCode', 'claude', 'local'];

/** AI and tone: what Plume does with the text depending on the app you dictate in, and with which engine. */
export function AIPage() {
  const i18n = useI18n();
  const { t, lang } = i18n;
  const settings = useApp((s) => s.settings);
  const system = useApp((s) => s.system);
  const device = deviceName(system.platform, i18n);
  const [apps, setApps] = useState<AppsReport | null>(null);
  const [showAbsent, setShowAbsent] = useState(false);
  const [apiKey, setApiKey] = useState('');
  const [input, setInput] = useState(t('ai.trialDefault'));
  const [style, setStyle] = useState<Style>('email');
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<TrialResult | null>(() => scenario('essai')
    ? { text: 'Bonjour Julien,\n\nJe reviens vers toi pour le site : la maquette est finie. Peux-tu me dire si les photos de la page Projets te vont ? On peut se caler un appel jeudi.', seconds: 2.1, engine: 'claudeCode', outcome: 'applied' }
    : null);

  useEffect(() => {
    let live = true;
    void call('list_apps').then((r) => live && setApps(r));
    return () => { live = false; };
  }, [settings.appRules.length]);

  const used = new Set([settings.engine, settings.polishEngine]);
  const engineOptions = ENGINES.map((e) => ({ value: e, label: t(`engine.${e}` as MessageKey) }));
  const styleTitle = (s: Style) => t(`style.${s}` as MessageKey);
  const installed = (r: AppRule) => apps?.rules[r.bundleID]?.installed ?? true;
  const absent = settings.appRules.filter((r) => !installed(r)).length;

  const removeRule = (rule: AppRule) => {
    const rules = settings.appRules;
    const i = rules.findIndex((r) => r.id === rule.id);
    updateSettings({ appRules: rules.filter((r) => r.id !== rule.id) });
    showToast(t('ai.appRemoved', { name: rule.name }), t('common.undo'), () => {
      const now = getState().settings.appRules;
      if (now.some((r) => r.id === rule.id)) return;
      const next = [...now];
      next.splice(Math.min(i, next.length), 0, rule);
      updateSettings({ appRules: next });
    });
  };

  const runTest = async () => {
    setTesting(true);
    setResult(null);
    try {
      setResult(await call('try_cleanup', { text: input, style }));
    } finally {
      setTesting(false);
    }
  };

  const outcome = (r: TrialResult) => [F.latency(lang, r.seconds), t(`engineShort.${r.engine}` as MessageKey), t(`ai.outcome.${r.outcome}` as MessageKey) + (r.detail ? ` (${r.detail})` : '')].join(' · ');

  const examples: { tone: Tone; text: MessageKey; what: MessageKey }[] = [
    { tone: 'none', text: 'ai.ex.none', what: 'ai.ex.noneWhat' },
    { tone: 'faithful', text: 'ai.ex.faithful', what: 'ai.ex.faithfulWhat' },
    { tone: 'polished', text: 'ai.ex.polished', what: 'ai.ex.polishedWhat' },
  ];

  return (
    <PageScaffold title={t('page.ai')} note={t('ai.note')}>
      <ScrollColumn>
        <div className="tones">
          <RuledSection title={t('ai.tones')}>
            {STYLES.map((st) => (
              <SettingRow key={st} title={styleTitle(st)} detail={t(`style.${st}.examples` as MessageKey)}>
                <Segmented<Tone>
                  label={styleTitle(st)}
                  width={230}
                  value={toneFor(settings, st)}
                  onChange={(tone) => updateSettings(tonePatch(getState().settings, st, tone))}
                  options={TONES.map((tone) => ({ value: tone, label: t(`tone.${tone}` as MessageKey) }))}
                />
              </SettingRow>
            ))}
          </RuledSection>
          {/* The same sentence in the three tones: an example says better than a definition what each tone does. */}
          <div className="tone-examples">
            <p className="secondary-text">{t('ai.youSay')}</p>
            <div className="tone-grid">
              {examples.map((ex) => (
                <div key={ex.tone} className="tone-example">
                  <span className="label-strong">{t(`tone.${ex.tone}` as MessageKey)}</span>
                  <span className="tone-text">{t(ex.text)}</span>
                  <span className="secondary-text">{t(ex.what)}</span>
                </div>
              ))}
            </div>
          </div>
        </div>

        <RuledSection title={t('ai.engines')} footer={t('ai.enginesFooter')}>
          <SettingRow title={t('ai.faithfulEngine')}>
            <Select label={t('ai.faithfulEngineLabel')} value={settings.engine} options={engineOptions} onChange={(engine) => updateSettings({ engine })} />
          </SettingRow>
          <SettingRow title={t('ai.polishEngine')}>
            <Select label={t('ai.polishEngineLabel')} value={settings.polishEngine} options={engineOptions} onChange={(polishEngine) => updateSettings({ polishEngine })} />
          </SettingRow>
          {used.has('claudeCode') && (
            <SettingRow title={t('ai.claudeCode')} detail={system.claudeCode ? null : t('ai.claudeCodeMissing')}>
              <span className={system.claudeCode ? 'status-value is-ok' : 'status-value is-bad'}>
                <Icon name={system.claudeCode ? 'checkCircle' : 'warning'} size={13} />
                {system.claudeCode ? t('ai.found', { device }) : t('ai.notFound')}
              </span>
            </SettingRow>
          )}
          {used.has('claude') && (
            <SettingRow title={t('ai.apiKey')} detail={t('ai.apiKeyDetail', { device })}>
              <div className="inline-controls">
                <Field type="password" placeholder={system.apiKeySet ? '••••••••••••' : 'sk-ant-…'} aria-label={t('ai.apiKey')} value={apiKey} onChange={(e) => setApiKey(e.target.value)} style={{ width: 200 }} />
                <ActionButton title={t('common.save')} done={t('ai.apiKeySaved')} onAction={async () => { await call('set_api_key', { key: apiKey.trim() }); setApiKey(''); }} />
              </div>
            </SettingRow>
          )}
          {used.has('local') && (
            <SettingRow title={t('ai.localURL')} detail={t('ai.localURLDetail')}>
              <Field aria-label={t('ai.localURL')} placeholder="http://127.0.0.1:8179/v1/chat/completions" value={settings.localURL} onChange={(e) => updateSettings({ localURL: e.target.value })} style={{ width: 300 }} />
            </SettingRow>
          )}
          {used.has('local') && (
            <SettingRow title={t('ai.localModel')}>
              <Field aria-label={t('ai.localModel')} placeholder="local" value={settings.localModel} onChange={(e) => updateSettings({ localModel: e.target.value })} style={{ width: 200 }} />
            </SettingRow>
          )}
        </RuledSection>

        <RuledSection
          title={t('ai.apps')}
          footer={t('ai.appsFooter')}
          accessory={
            <Menu
              className="menu-text"
              label={t('ai.addApp')}
              trigger={<>{t('ai.addApp')}<Icon name="chevronDown" size={10} /></>}
              empty={t('ai.allAppsListed')}
              items={(apps?.running ?? []).map((a) => ({
                label: a.name,
                onSelect: () => updateSettings({ appRules: [{ id: crypto.randomUUID().toUpperCase(), bundleID: a.bundleID, name: a.name, style: 'neutral' }, ...getState().settings.appRules] }),
              }))}
            />
          }
        >
          {/* Apps present on this machine first; those of the starter list that are not stay one click away. */}
          {settings.appRules.filter((r) => showAbsent || installed(r)).map((rule) => (
            <div key={rule.id} className="app-row">
              <AppIcon icon={apps?.rules[rule.bundleID]?.icon ?? null} />
              <div className="app-name" title={rule.bundleID}>
                <span className="app-title">{rule.name}</span>
                {!installed(rule) && <span className="small-faint">{t('ai.notHere', { device })}</span>}
              </div>
              <IconButton icon="minusCircle" size={14} className="reveal" label={t('ai.removeApp', { name: rule.name })} onClick={() => removeRule(rule)} />
              <Select<Style>
                label={t('ai.typeOf', { name: rule.name })}
                value={rule.style}
                options={STYLES.map((s) => ({ value: s, label: styleTitle(s) }))}
                onChange={(st) => updateSettings({ appRules: getState().settings.appRules.map((r) => (r.id === rule.id ? { ...r, style: st } : r)) })}
              />
            </div>
          ))}
          {absent > 0 && (
            <div className="row-link">
              <LinkButton onClick={() => setShowAbsent((v) => !v)}>
                {showAbsent ? t('ai.hideAbsent', { device }) : t(lang === 'fr' ? (absent >= 2 ? 'ai.showAbsent_many' : 'ai.showAbsent_one') : absent === 1 ? 'ai.showAbsent_one' : 'ai.showAbsent_many', { n: F.count(lang, absent), device })}
              </LinkButton>
            </div>
          )}
        </RuledSection>

        <RuledSection title={t('ai.trial')} footer={t('ai.trialFooter')}>
          <div className="trial">
            <AutoTextArea aria-label={t('ai.trialInput')} placeholder={t('ai.trialInput')} value={input} minRows={2} maxRows={6} onChange={(e) => setInput(e.target.value)} />
            <div className="trial-bar">
              <span className="label-muted">{t('ai.asIn')}</span>
              <Select<Style> label={t('ai.trialStyle')} value={style} options={STYLES.map((s) => ({ value: s, label: styleTitle(s) }))} onChange={setStyle} />
              <span className="spacer" />
              {testing && <span className="spinner" aria-hidden />}
              <Button kind="primary" disabled={testing || !input.trim()} onClick={() => void runTest()}>{testing ? t('ai.trying') : t('ai.try')}</Button>
            </div>
          </div>
          {result && (
            <div className="trial-result" aria-live="polite">
              <p className="reading selectable">{result.text}</p>
              <div className="trial-bar">
                <span className="meta">{outcome(result)}</span>
                <span className="spacer" />
                <ActionButton title={t('common.copy')} done={t('common.copied')} icon="copy" onAction={() => call('copy_text', { text: result.text })} />
              </div>
            </div>
          )}
        </RuledSection>
      </ScrollColumn>
    </PageScaffold>
  );
}

/** An app and its icon, recognised at a glance; the technical id stays in the tooltip. */
function AppIcon({ icon }: { icon: string | null }) {
  return icon ? <img className="app-icon" src={icon} alt="" width={24} height={24} /> : <Icon name="appDashed" size={22} className="app-icon is-missing" />;
}
