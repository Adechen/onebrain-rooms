import { useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { isLocalDesktopOrigin } from '@/lib/lanApi';

export function RemoteAccessBanner() {
  const { locale } = useWorkspace();
  const [busy, setBusy] = useState(false);
  if (isLocalDesktopOrigin() || window.location.protocol !== 'https:') return null;
  const zh = (locale === 'zh' || locale === 'zh-TW');
  const text = (tw: string, cn: string, en: string) => (zh ? (locale === 'zh-TW' ? tw : cn) : en);
  const logout = async () => {
    setBusy(true);
    let warning: string | null = null;
    try {
      const response = await fetch('/lan/logout', { method: 'POST', credentials: 'same-origin' });
      if (!response.ok && response.status !== 401) {
        // Signed out here, but the Mac could not record it: it may come back after a restart.
        warning = text(
          '這台裝置已登出，但 Mac 無法把登出記錄到磁碟，重開 App 後可能恢復登入。請在 Mac 的設定頁關閉遠端存取。',
          '这台设备已退出，但 Mac 无法把退出记录到磁盘，重开 App 后可能恢复登录。请在 Mac 的设置页关闭远程访问。',
          "Signed out on this device, but the Mac could not record it, so the sign-in may come back after the app restarts. Turn LAN access off in the Mac's settings.",
        );
      }
    } catch {
      warning = text(
        '無法確認是否已登出（連線中斷）。請重新整理確認，或在 Mac 的設定頁關閉遠端存取。',
        '无法确认是否已退出（连接中断）。请刷新确认，或在 Mac 的设置页关闭远程访问。',
        "Could not confirm the sign-out (the connection dropped). Reload to check, or turn LAN access off in the Mac's settings.",
      );
    }
    if (warning) window.alert(warning);
    window.location.reload();
  };
  return <div data-remote-access-banner className="flex shrink-0 items-center justify-between gap-2 bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--ink-subtle)]"><span>{zh ? (locale === 'zh-TW' ? '內網遠端對話：正在控制執行 OneBrain 的電腦' : '内网远程会话：正在控制运行 OneBrain 的电脑') : 'LAN session: controlling the computer running OneBrain'}</span><button type="button" disabled={busy} onClick={() => void logout()} className="shrink-0 text-[var(--primary)]">{zh ? '退出' : 'Sign out'}</button></div>;
}
