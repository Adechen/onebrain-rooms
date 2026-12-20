import { useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { formatNumber } from '@/lib/buildStatsUtils';

const LIMITS = [
  500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000, 20_000_000, 50_000_000, 100_000_000,
];

/** The daily token count after which the user is told; nothing is stopped. */
export function DailyTokenAlertSettings() {
  const { config, saveConfigPatch, t } = useWorkspace();
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const limit = typeof config?.daily_token_alert === 'number' ? config.daily_token_alert : 0;
  const limits = limit > 0 && !LIMITS.includes(limit) ? [limit, ...LIMITS] : LIMITS;

  const save = async (next: number) => {
    setSaving(true);
    setFailed(false);
    try {
      await saveConfigPatch({ daily_token_alert: next });
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="settings-list-group rounded-lg border">
      <div className="settings-preference-row flex flex-wrap items-center justify-between gap-4 px-4 py-3.5">
        <div className="min-w-0 flex-1 basis-48">
          <p id="daily-token-alert-label" className="settings-row-title">{t('tokenAlert.title')}</p>
          <p id="daily-token-alert-description" className="settings-row-description mt-1 leading-snug">
            {t('tokenAlert.description')}
          </p>
        </div>
        <select
          aria-labelledby="daily-token-alert-label"
          aria-describedby="daily-token-alert-description"
          className="settings-path-input min-h-9 shrink-0 rounded-md border px-2 text-sm outline-none"
          value={limit}
          disabled={!config || saving}
          onChange={(event) => void save(Number(event.target.value))}
        >
          <option value={0}>{t('tokenAlert.off')}</option>
          {limits.map((value) => (
            <option key={value} value={value}>{formatNumber(value)}</option>
          ))}
        </select>
      </div>
      {failed && (
        <p role="alert" className="px-4 pb-3 text-xs text-[var(--danger)]">{t('tokenAlert.saveFailed')}</p>
      )}
    </div>
  );
}
