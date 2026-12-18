import { useEffect, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import {
  currentPushSubscribed,
  disablePush,
  enablePush,
  pushUnavailableReason,
  sendTestPush,
} from '@/lib/webPush';

export function PushNotificationSettings() {
  const { locale } = useWorkspace();
  const zh = locale === 'zh' || locale === 'zh-TW';
  const tw = locale === 'zh-TW';
  const text = (zhTw: string, zhCn: string, en: string) => (zh ? (tw ? zhTw : zhCn) : en);
  const reason = pushUnavailableReason();
  const [subscribed, setSubscribed] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ error: boolean; text: string } | null>(null);

  useEffect(() => {
    if (reason) return;
    let alive = true;
    currentPushSubscribed()
      .then((value) => { if (alive) setSubscribed(value); })
      .catch(() => { if (alive) setSubscribed(false); });
    return () => { alive = false; };
  }, [reason]);

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setMessage(null);
    try {
      await work();
    } catch (error) {
      const denied = error instanceof Error && error.message === 'permission-denied';
      setMessage({
        error: true,
        text: denied
          ? text('通知權限被拒絕。請到手機的「設定 → 通知 → OneBrain」開啟後再試。', '通知权限被拒绝。请到手机的“设置 → 通知 → OneBrain”开启后再试。', 'Notifications were blocked. Allow them for OneBrain in your device settings, then try again.')
          : `${text('設定失敗：', '设置失败：', 'Could not set up: ')}${error instanceof Error ? error.message : String(error)}`,
      });
    } finally {
      setBusy(false);
    }
  };

  const hint =
    reason === 'insecure'
      ? text('推播需要 HTTPS 而且是受信任的憑證。請用 Tailscale 的 HTTPS 網址（https://….ts.net）開啟 OneBrain，再到這裡開啟。', '推送需要 HTTPS 且为受信任的证书。请用 Tailscale 的 HTTPS 地址（https://….ts.net）打开 OneBrain，再到这里开启。', 'Push needs HTTPS with a trusted certificate. Open OneBrain from its Tailscale HTTPS address (https://….ts.net), then turn it on here.')
      : reason === 'not-installed'
        ? text('iPhone 只會把推播送給「加入主畫面」的網頁：請在分享選單選「加入主畫面」，再從主畫面的 OneBrain 開啟這個設定。', 'iPhone 只会把推送发给“添加到主屏幕”的网页：请在分享菜单选“添加到主屏幕”，再从主屏幕的 OneBrain 打开这个设置。', 'iPhone only sends push to pages added to the Home Screen: choose “Add to Home Screen” from the Share menu, then open this setting from that icon.')
        : reason === 'unsupported'
          ? isLocalDesktopOrigin()
            ? text('推播是給手機用的：請在手機瀏覽器用上方的 Tailscale HTTPS 網址開啟 OneBrain，再到這裡開啟推播。', '推送是给手机用的：请在手机浏览器用上方的 Tailscale HTTPS 地址打开 OneBrain，再到这里开启推送。', 'Push is for your phone: open OneBrain there from the Tailscale HTTPS address above, then turn it on in this setting.')
            : text('這個瀏覽器不支援推播。', '这个浏览器不支持推送。', 'This browser does not support push notifications.')
          : null;

  return <section className="space-y-2.5" aria-labelledby="push-settings-title">
    <h4 id="push-settings-title" className="settings-section-header">{text('手機推播', '手机推送', 'Push notifications')}</h4>
    <div className="settings-list-group rounded-lg border">
      <div className="settings-preference-row flex flex-col gap-3 px-4 py-3.5">
        <div className="min-w-0">
          <p className="settings-row-title">{text('在這台裝置接收通知', '在这台设备接收通知', 'Get notifications on this device')}</p>
          <p className="settings-row-description mt-1 leading-snug">{text('Agent 要你核准、執行失敗、工作流程需要你回覆，或 Agent 回覆你時，即使沒開著頁面也會通知你。Agent 之間的訊息不會通知。', 'Agent 要你批准、运行失败、工作流需要你回复，或 Agent 回复你时，即使没开着页面也会通知你。Agent 之间的消息不会通知。', 'Get notified when an agent needs your approval, a run fails, a workflow asks you something, or an agent replies to you, even with the page closed. Messages between agents are not sent.')}</p>
        </div>
        {hint ? <p className="text-xs text-[var(--ink-muted)]">{hint}</p> : <div className="flex flex-wrap gap-2">
          {subscribed
            ? <>
              <button type="button" className="ui-btn" disabled={busy} onClick={() => void run(async () => {
                const delivered = await sendTestPush();
                setMessage({ error: delivered === 0, text: delivered > 0 ? text(`已送出測試通知到 ${delivered} 台裝置。`, `已发送测试通知到 ${delivered} 台设备。`, `Test sent to ${delivered} device(s).`) : text('沒有裝置收到測試通知，請關閉後重新開啟推播。', '没有设备收到测试通知，请关闭后重新开启推送。', 'No device accepted the test. Turn push off and on again.') });
              })}>{text('傳送測試通知', '发送测试通知', 'Send a test')}</button>
              <button type="button" className="ui-btn" disabled={busy} onClick={() => void run(async () => { await disablePush(); setSubscribed(false); })}>{text('關閉這台裝置的推播', '关闭这台设备的推送', 'Turn off on this device')}</button>
            </>
            : <button type="button" className="ui-btn ui-btn-primary" disabled={busy || subscribed === null} onClick={() => void run(async () => { await enablePush(); setSubscribed(true); })}>{text('開啟推播', '开启推送', 'Turn on')}</button>}
        </div>}
        {message && <p role={message.error ? 'alert' : 'status'} className={`text-xs ${message.error ? 'text-[var(--danger)]' : 'text-[var(--ink-muted)]'}`}>{message.text}</p>}
      </div>
    </div>
  </section>;
}
