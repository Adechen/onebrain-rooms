import { useCallback, useEffect, useState } from 'react';
import { inboxApi, workflowApi } from '@/lib/api';
import { stalledRuns, stalledWorkflows } from '@/lib/stalledRuns';
import type { StopTarget } from '@/lib/stopTargets';
import type { InboxItem } from '../../../shared/types';

const REFRESH_MS = 30_000;

/** Reminders about members with no progress for a while: stop, or keep waiting. */
export function StalledRunNotices({ sessionId, targets, isStopping, onStop, onError, t }: {
  sessionId: string;
  targets: StopTarget[];
  isStopping: (sessionAgentId: string, runId: string) => boolean;
  onStop: (sessionAgentId: string, runId: string) => Promise<void>;
  onError: (message: string) => void;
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

  // Also with no run in the chat: a workflow's runs show there only as its card.
  useEffect(() => {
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

  const stopStep = async (itemId: string, stepId: string) => {
    setBusyId(itemId);
    try {
      await workflowApi.interruptStepById(sessionId, stepId);
      setItems(current => current.filter(item => item.id !== itemId));
    } catch (error) {
      onError(error instanceof Error ? error.message : String(error));
    } finally {
      setBusyId(null);
    }
  };

  const keepWaitingButton = (itemId: string) => (
    <button type="button" className="ui-keep-waiting" disabled={busyId === itemId} onClick={() => void keepWaiting(itemId)}>
      {t('agent.keepWaiting')}
    </button>
  );

  const workflows = stalledWorkflows(items, sessionId).map(({ itemId, title, body, stepId }) => (
    <div key={itemId} role="status" className="ui-stalled-run">
      <p><strong>{title}</strong>{body && <span>{body}</span>}</p>
      <div>
        {stepId && (
          <button type="button" className="ui-stop-run" disabled={busyId === itemId}
            title={t('workflow.confirm.terminateStepDescription')} onClick={() => void stopStep(itemId, stepId)}>
            <span>{t('agent.stop')}</span>
          </button>
        )}
        {keepWaitingButton(itemId)}
      </div>
    </div>
  ));

  const runs = stalledRuns(items, targets).map(({ itemId, title, body, name, sessionAgentId, runId }) => {
    const stopping = isStopping(sessionAgentId, runId);
    return (
      <div key={itemId} role="status" className="ui-stalled-run">
        <p><strong>{title}</strong>{body && <span>{body}</span>}</p>
        <div>
          <button type="button" className="ui-stop-run" disabled={stopping} onClick={() => void onStop(sessionAgentId, runId)}>
            <span>{t(stopping ? 'agent.stoppingNamed' : 'agent.stopNamed', { name })}</span>
          </button>
          {keepWaitingButton(itemId)}
        </div>
      </div>
    );
  });

  return <>{runs}{workflows}</>;
}
