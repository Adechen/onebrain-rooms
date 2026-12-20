import { useCallback, useEffect, useState } from 'react';
import { inboxApi } from '@/lib/api';
import { stalledRuns } from '@/lib/stalledRuns';
import type { StopTarget } from '@/lib/stopTargets';
import type { InboxItem } from '../../../shared/types';

const REFRESH_MS = 30_000;

/** Reminders about members with no progress for a while: stop, or keep waiting. */
export function StalledRunNotices({ sessionId, targets, isStopping, onStop, t }: {
  sessionId: string;
  targets: StopTarget[];
  isStopping: (sessionAgentId: string, runId: string) => boolean;
  onStop: (sessionAgentId: string, runId: string) => Promise<void>;
  t: (key: string, replacements?: Record<string, string | number>) => string;
}) {
  const [items, setItems] = useState<InboxItem[]>([]);
  const [busyId, setBusyId] = useState<string | null>(null);
  const running = targets.length > 0;

  const load = useCallback(async () => {
    const response = await inboxApi.listItems({
      project_id: null, session_id: sessionId, unread: true, archived: false, limit: 50,
    });
    return response.items;
  }, [sessionId]);

  useEffect(() => {
    if (!running) return;
    let alive = true;
    // A failed refresh keeps the last list; the next one tries again.
    const refresh = () => {
      if (document.visibilityState === 'hidden') return;
      load().then(next => { if (alive) setItems(next); }).catch(() => {});
    };
    refresh();
    const timer = window.setInterval(refresh, REFRESH_MS);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', refresh);
    };
  }, [load, running]);

  const keepWaiting = async (itemId: string) => {
    setBusyId(itemId);
    try {
      await inboxApi.markRead(itemId);
      setItems(current => current.filter(item => item.id !== itemId));
    } catch {
      // The notice stays, so the user can try again.
    } finally {
      setBusyId(null);
    }
  };

  return stalledRuns(items, targets).map(({ itemId, title, body, name, sessionAgentId, runId }) => {
    const stopping = isStopping(sessionAgentId, runId);
    return (
      <div key={itemId} role="status" className="ui-stalled-run">
        <p><strong>{title}</strong>{body && <span>{body}</span>}</p>
        <div>
          <button type="button" className="ui-stop-run" disabled={stopping} onClick={() => void onStop(sessionAgentId, runId)}>
            <span>{t(stopping ? 'agent.stoppingNamed' : 'agent.stopNamed', { name })}</span>
          </button>
          <button type="button" className="ui-keep-waiting" disabled={busyId === itemId} onClick={() => void keepWaiting(itemId)}>
            {t('agent.keepWaiting')}
          </button>
        </div>
      </div>
    );
  });
}
