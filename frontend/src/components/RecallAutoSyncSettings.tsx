import { useEffect, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { brainApi } from '@/lib/api';

export function RecallAutoSyncSettings() {
  const { locale } = useWorkspace();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const zh = (locale === 'zh' || locale === 'zh-TW');
  const tw = locale === 'zh-TW';
  useEffect(() => {
    let alive = true;
    brainApi.recallStats()
      .then((stats) => { if (alive) setEnabled(stats.auto_sync); })
      .catch(() => {
        if (!alive) return;
        setEnabled(null);
        setError(zh ? (tw ? '無法讀取目前設定，請稍後重新開啟此頁。' : '无法读取当前设置，请稍后重新打开此页。') : 'Could not load the current setting. Reopen this page to retry.');
      });
    return () => { alive = false; };
  }, [zh, tw]);
  const toggle = async () => {
    if (enabled === null || saving) return;
    setSaving(true);
    setError(null);
    try {
      await brainApi.recallSetAutoSync(!enabled);
      setEnabled(!enabled);
    } catch {
      setError(zh ? (tw ? '儲存失敗，設定未更改，請重試。' : '保存失败，设置未更改，请重试。') : 'Could not save. The setting was not changed; please retry.');
    } finally {
      setSaving(false);
    }
  };
  const on = enabled ?? false;
  return <section className="space-y-2.5" aria-labelledby="recall-sync-title">
    <h4 id="recall-sync-title" className="settings-section-header">{zh ? (tw ? '證據層索引' : '证据层索引') : 'Evidence index'}</h4>
    <div className="settings-list-group rounded-lg border">
      <div className="settings-preference-row flex items-center justify-between gap-4 px-4 py-3.5">
        <div className="min-w-0">
          <p id="recall-sync-label" className="settings-row-title">{zh ? (tw ? '背景自動更新 Brain Recall 索引' : '后台自动更新 Brain Recall 索引') : 'Keep the Brain Recall index up to date'}</p>
          <p id="recall-sync-description" className="settings-row-description mt-1 leading-snug">{zh ? (tw ? '開啟 OneBrain 5 分鐘後檢查一次；對話停止 5 分鐘後補進新內容；至少每 6 小時更新一次。只讀本機檔案，0 LLM 成本。' : '打开 OneBrain 5 分钟后检查一次；对话停止 5 分钟后补进新内容；至少每 6 小时更新一次。只读本机文件，0 LLM 成本。') : 'Checks 5 minutes after OneBrain opens, adds new messages after 5 quiet minutes, and refreshes at least every 6 hours. Reads local files only, 0 LLM cost.'}</p>
        </div>
        <button type="button" role="switch" aria-checked={on} aria-labelledby="recall-sync-label" aria-describedby="recall-sync-description" disabled={enabled === null || saving} onClick={() => void toggle()} className={`relative h-6 w-11 shrink-0 rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-60 ${on ? 'border-[var(--primary)] bg-[var(--primary)]' : 'border-[var(--hairline-strong)] bg-[var(--surface-3)]'}`}>
          <span className={`absolute left-0.5 top-0.5 h-[18px] w-[18px] rounded-full bg-white shadow-sm transition-transform ${on ? 'translate-x-5' : 'translate-x-0'}`} />
        </button>
      </div>
      {error && <p role="alert" className="px-4 pb-3 text-xs text-red-600 dark:text-red-400">{error}</p>}
    </div>
  </section>;
}
