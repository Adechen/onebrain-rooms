import { useCallback, useEffect, useRef, useState } from 'react';
import { CircleAlert, CircleCheck, CircleDashed, CircleDot } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { workListApi } from '@/lib/api';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import { plainItemText, workListProgress } from '@/lib/workList';
import { WorkListItemStatus, WorkListProblem, type WorkList } from '../../../shared/types';

const POLL_MS = 10_000;

const ICONS = {
  [WorkListItemStatus.todo]: CircleDashed,
  [WorkListItemStatus.doing]: CircleDot,
  [WorkListItemStatus.blocked]: CircleAlert,
  [WorkListItemStatus.done]: CircleCheck,
};

/**
 * Progress of the chat's Markdown checklist. The app reads the file itself,
 * so keeping this open wakes no agent and costs no tokens. Look only: items
 * are changed in the file.
 */
export function WorkListPanel({
  sessionId,
  onAutoAdvance,
}: {
  sessionId: string;
  /** Offer a schedule that works through this file. */
  onAutoAdvance: (file: string) => void;
}) {
  const { t, locale, showToast } = useWorkspace();
  const onMac = isLocalDesktopOrigin();
  const [list, setList] = useState<WorkList | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // An answer counts only while nothing newer was asked and the panel is open.
  const askedRef = useRef(0);

  const ask = useCallback(async (request: () => Promise<WorkList>) => {
    const asked = ++askedRef.current;
    const next = await request();
    if (asked === askedRef.current) setList(next);
  }, []);
  const fail = useCallback(
    (error: unknown) => showToast(error instanceof Error ? error.message : String(error), 'error'),
    [showToast],
  );

  useEffect(() => {
    const load = () => ask(() => workListApi.get(sessionId));
    load().catch(fail);
    const timer = window.setInterval(() => {
      if (!document.hidden) load().catch(() => undefined);
    }, POLL_MS);
    return () => {
      askedRef.current += 1;
      window.clearInterval(timer);
    };
  }, [ask, fail, sessionId]);

  const save = async () => {
    if (path === null) return;
    setBusy(true);
    try {
      const saved = await workListApi.setPath(sessionId, path);
      // Drops a refresh that was asked for the old file.
      askedRef.current += 1;
      setList(saved);
      setPath(null);
    } catch (error) {
      fail(error);
    } finally {
      setBusy(false);
    }
  };

  if (!list) return null;
  const progress = workListProgress(list.items);
  const usable = !list.problem;
  const file = list.file;

  return (
    <section className="ui-work-list" aria-label={t('workList.title')}>
      <div className="ui-work-list-head">
        <strong>{t('workList.title')}</strong>
        {usable && (
          <span>
            {t('workList.progress', { done: progress.done, total: progress.total })}
            {progress.blocked > 0 && ` · ${t('workList.blocked', { count: progress.blocked })}`}
          </span>
        )}
      </div>
      {usable && (
        <progress value={progress.done} max={progress.total} aria-label={t('workList.title')} />
      )}

      {path === null ? (
        <div className="ui-work-list-file">
          <code title={file ?? undefined}>{file ?? '-'}</code>
          {onMac && (
            <button type="button" className="ui-sheet-done" onClick={() => setPath(list.path ?? '')}>
              {t('workList.change')}
            </button>
          )}
        </div>
      ) : (
        <form
          className="ui-work-list-file"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <input
            className="ui-input ui-mono"
            autoFocus
            value={path}
            placeholder="TODO.md"
            aria-label={t('workList.pathLabel')}
            onChange={(event) => setPath(event.target.value)}
          />
          <button type="button" className="ui-sheet-done" onClick={() => setPath(null)}>
            {t('workList.cancel')}
          </button>
          <button type="submit" className="ui-sheet-done" disabled={busy}>
            {t('workList.save')}
          </button>
        </form>
      )}
      {path !== null && <p className="ui-work-list-note">{t('workList.pathHint')}</p>}

      {list.problem && <p className="ui-work-list-note">{t(`workList.problem.${list.problem}`)}</p>}
      {(list.problem === WorkListProblem.not_found || list.problem === WorkListProblem.no_items) && (
        <p className="ui-work-list-note">{t('workList.howToStart')}</p>
      )}

      <ul className="ui-work-list-items">
        {list.items.map((item) => {
          const Icon = ICONS[item.status];
          const quiet =
            item.status === WorkListItemStatus.done || item.status === WorkListItemStatus.todo;
          return (
            <li key={item.line} data-status={item.status} data-nested={item.nested || undefined}>
              <Icon size={16} aria-hidden="true" />
              <span>{plainItemText(item.text)}</span>
              <small className={quiet ? 'sr-only' : undefined}>
                {t(`workList.status.${item.status}`)}
              </small>
            </li>
          );
        })}
      </ul>

      {usable && (
        <div className="ui-work-list-foot">
          {list.modified_at && (
            <small>
              {t('workList.updated', {
                time: new Intl.DateTimeFormat(locale, {
                  month: 'short',
                  day: 'numeric',
                  hour: '2-digit',
                  minute: '2-digit',
                }).format(new Date(list.modified_at)),
              })}
            </small>
          )}
          {progress.remaining > 0 && file && (
            <button type="button" className="ui-sheet-done" onClick={() => onAutoAdvance(file)}>
              {t('workList.autoAdvance')}
            </button>
          )}
        </div>
      )}
    </section>
  );
}
