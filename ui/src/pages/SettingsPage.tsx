import type { HotkeyId, InterfaceLanguage } from '../backend/contract';
import { call, updateSettings, useApp } from '../app/store';
import { permissionsGranted } from '../app/derived';
import { deviceName } from '../components/Bits';
import { ActionButton, Button } from '../components/Button';
import { Segmented, Select, Switch } from '../components/Controls';
import { PageScaffold, RuledSection, ScrollColumn, SettingRow, StepRow, ToggleRow } from '../components/Layout';
import { useI18n, type MessageKey } from '../i18n';

/** Settings: permissions, dictation, what happens while speaking, and the inserted text. */
export function SettingsPage() {
  const i18n = useI18n();
  const { t, lang } = i18n;
  const s = useApp((st) => st.settings);
  const system = useApp((st) => st.system);
  const status = useApp((st) => st.status);
  const device = deviceName(system.platform, i18n);
  const granted = permissionsGranted(status, system);
  const mac = system.platform === 'macos';
  const names = new Intl.DisplayNames([lang], { type: 'language' });
  const languages = system.languages
    .map((code) => ({ value: code, label: code === 'auto' ? t('lang.auto') : names.of(code) ?? code }))
    .sort((a, b) => Number(b.value === 'auto') - Number(a.value === 'auto') || a.label.localeCompare(b.label, lang));

  const permissions = (
    <RuledSection title={t('set.permissions')}>
      <StepRow done={!!status.permissions.microphone} title={t('home.step.mic')} detail={t('home.step.micDetail', { device })} button={t('common.allow')}
        onAction={() => { void call('request_permission', { kind: 'microphone' }); void call('open_system_settings', { pane: 'microphone' }); }} />
      {system.permissions.includes('accessibility') && (
        <StepRow done={!!status.permissions.accessibility} title={t('home.step.ax')} detail={t('home.step.axDetail')} button={t('common.allow')}
          onAction={() => { void call('request_permission', { kind: 'accessibility' }); void call('open_system_settings', { pane: 'accessibility' }); }} />
      )}
      {system.fnKeyFree === false && s.hotkey === 'fn' && (
        <StepRow done={false} optional title={t('set.fnStep')} detail={t('set.fnStepDetail')} button={t('set.openKeyboard')}
          onAction={() => void call('open_system_settings', { pane: 'keyboard' })} />
      )}
    </RuledSection>
  );

  return (
    <PageScaffold title={t('page.settings')}>
      <ScrollColumn>
        {/* Permissions come first while one is missing: it is then the only thing to do. */}
        {!granted && permissions}

        <RuledSection title={t('set.appearance')}>
          <SettingRow title={t('set.theme')} detail={t('set.themeDetail', { device })}>
            <Segmented label={t('set.theme')} width={230} value={s.appearance} onChange={(appearance) => updateSettings({ appearance })}
              options={(['system', 'light', 'dark'] as const).map((v) => ({ value: v, label: t(`appearance.${v}`) }))} />
          </SettingRow>
          <SettingRow title={t('set.uiLanguage')} detail={t('set.uiLanguageDetail')}>
            <Segmented<InterfaceLanguage> label={t('set.uiLanguage')} width={230} value={s.interfaceLanguage ?? 'system'} onChange={(interfaceLanguage) => updateSettings({ interfaceLanguage })}
              options={(['system', 'fr', 'en'] as const).map((v) => ({ value: v, label: t(`uiLanguage.${v}`) }))} />
          </SettingRow>
        </RuledSection>

        <RuledSection title={t('set.dictation')}>
          <SettingRow title={t('set.hotkey')} detail={t('set.hotkeyDetail')}>
            <Select<HotkeyId> label={t('set.hotkey')} value={s.hotkey} onChange={(hotkey) => updateSettings({ hotkey })}
              options={system.hotkeys.map((h) => ({ value: h.id, label: t(`hotkey.${h.id}` as MessageKey) }))} />
          </SettingRow>
          <SettingRow title={t('set.language')} detail={t('set.languageDetail')}>
            <Select label={t('set.language')} value={s.language} onChange={(language) => updateSettings({ language })}
              options={languages} />
          </SettingRow>
          <SettingRow title={t('set.mic')}>
            <Select label={t('set.mic')} value={s.microphoneUID ?? ''} onChange={(v) => updateSettings({ microphoneUID: v || null })}
              options={[{ value: '', label: t('set.systemMic') }, ...system.microphones.map((m) => ({ value: m.uid, label: m.name }))]} />
          </SettingRow>
        </RuledSection>

        <RuledSection title={t('set.during')}>
          <ToggleRow title={t('set.sounds')} checked={s.sounds} onChange={(sounds) => updateSettings({ sounds })} />
          <ToggleRow title={t('set.duck', { device })} detail={t('set.duckDetail')} checked={s.duckVolume} onChange={(duckVolume) => updateSettings({ duckVolume })} />
          <ToggleRow title={t('set.liveWords')} detail={t('set.liveWordsDetail')} checked={s.liveWords} onChange={(liveWords) => updateSettings({ liveWords })} />
          <ToggleRow title={t('set.idlePill')} detail={t('set.idlePillDetail')} checked={s.idlePill} onChange={(idlePill) => updateSettings({ idlePill })} />
        </RuledSection>

        <RuledSection title={t('set.insertion')}>
          <ToggleRow title={t('set.spacing')} detail={t('set.spacingDetail')} checked={s.smartSpacing} onChange={(smartSpacing) => updateSettings({ smartSpacing })} />
          <ToggleRow title={t('set.clipboard')} detail={t('set.clipboardDetail')} checked={s.keepClipboard} onChange={(keepClipboard) => updateSettings({ keepClipboard })} />
          <ToggleRow title={t('set.spoken')} detail={t('set.spokenDetail')} checked={s.spokenCommands} onChange={(spokenCommands) => updateSettings({ spokenCommands })} />
          <ToggleRow title={t('set.learn')} detail={t('set.learnDetail')} checked={s.autoLearn} onChange={(autoLearn) => updateSettings({ autoLearn })} />
        </RuledSection>

        <RuledSection title={t('set.general')}>
          <SettingRow title={t('set.launch', { device })}>
            <Switch label={t('set.launch', { device })} checked={system.launchAtLogin} onChange={(on) => void call('set_launch_at_login', { on })} />
          </SettingRow>
          <SettingRow title={t('set.version', { version: system.version })} detail={system.update ? t('set.updateReady', { version: system.update }) : null}>
            {system.update && <ActionButton title={t('set.install')} done={t('set.installing')} kind="primary" onAction={() => call('install_update')} />}
          </SettingRow>
          <ToggleRow title={t('set.autoUpdate')} detail={t('set.autoUpdateDetail')} checked={s.autoUpdate} onChange={(autoUpdate) => updateSettings({ autoUpdate })} />
          <SettingRow title={t('set.recordings')} detail={t(mac ? 'set.recordingsDetail' : 'set.recordingsDetailWin', { n: system.recordingsKept })}>
            <Button onClick={() => void call('open_folder', { kind: 'recordings' })}>{t('set.openFolder')}</Button>
          </SettingRow>
        </RuledSection>

        {granted && permissions}
      </ScrollColumn>
    </PageScaffold>
  );
}
