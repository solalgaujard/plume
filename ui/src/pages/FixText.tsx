import { useI18n } from '../i18n';

/** « heard → written », on one or several lines without breaking the meaning. Read aloud as « heard becomes written ». */
export function FixText({ from, to, strong = true }: { from?: string | null; to: string; strong?: boolean }) {
  const { t } = useI18n();
  const has = !!from && from !== to;
  return (
    <span className="fix">
      {has && <span className="sr-only">{`${from} ${t('common.becomes')} ${to}`}</span>}
      <span aria-hidden={has || undefined}>
        {has && (
          <>
            <span className="fix-from">{from}</span>
            <span className="fix-arrow">{'  →  '}</span>
          </>
        )}
        <span className={strong ? 'fix-to is-strong' : 'fix-to'}>{to}</span>
      </span>
    </span>
  );
}
