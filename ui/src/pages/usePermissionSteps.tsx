import type { ReactNode } from 'react';
import type { PermissionKind } from '../backend/contract';
import { call, useApp } from '../app/store';
import { deviceName } from '../components/Bits';
import { StepRow } from '../components/Layout';
import { useI18n } from '../i18n';

/**
 * What the system must allow: on the home page until it is done, then in the settings. The steps are given one by one, for
 * the rules that `RuledSection` draws between them.
 */
export function usePermissionSteps(): ReactNode[] {
  const i18n = useI18n();
  const { t } = i18n;
  const system = useApp((s) => s.system);
  const status = useApp((s) => s.status);
  const hotkey = useApp((s) => s.settings.hotkey);
  const device = deviceName(system.platform, i18n);
  const allow = (kind: PermissionKind) => {
    void call('request_permission', { kind });
    void call('open_system_settings', { pane: kind });
  };

  return [
    <StepRow key="microphone" done={!!status.permissions.microphone} title={t('home.step.mic')} detail={t('home.step.micDetail', { device })} button={t('common.allow')}
      onAction={() => allow('microphone')} />,
    system.permissions.includes('accessibility') && (
      <StepRow key="accessibility" done={!!status.permissions.accessibility} title={t('home.step.ax')} detail={t('home.step.axDetail')} button={t('common.allow')}
        onAction={() => allow('accessibility')} />
    ),
    system.fnKeyFree === false && hotkey === 'fn' && (
      <StepRow key="keyboard" done={false} optional title={t('set.fnStep')} detail={t('set.fnStepDetail')} button={t('set.openKeyboard')}
        onAction={() => void call('open_system_settings', { pane: 'keyboard' })} />
    ),
  ];
}
