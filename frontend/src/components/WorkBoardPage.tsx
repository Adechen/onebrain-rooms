import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { RefreshCw, SquareKanban } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { workBoardApi } from '@/lib/api';
import { BOARD_COLUMNS, boardCards, countEntries, type BoardCard } from '@/lib/workBoard';
import { plainItemText } from '@/lib/workList';
import type { WorkBoard } from '../../../shared/types';

const POLL_MS = 15_000;

/**
 * The work of every chat, by state. Look only: a card opens its chat, where
 * the work is done. The app reads everything itself, so no agent is woken.
 */
export function WorkBoardPage({
  onOpen,
}: {
  onOpen: (sessionId: string, projectId: string | null) => void;
}) {
  const { t, locale } = useWorkspace();
  const [board, setBoard] = useState<WorkBoard | null>(null);
  const [readAt, setReadAt] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Reading every repository takes a moment, so one request runs at a time.
  const busyRef = useRef(false);
  const openRef = useRef(true);

  const refresh = useCallback(async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      const next = await workBoardApi.get();
      if (!openRef.current) return;
      setBoard(next);
      setReadAt(Date.now());
      setError(null);
    } catch (err) {
      if (openRef.current) setError(err instanceof Error ? err.message : String(err));
    } finally {
      busyRef.current = false;
      if (openRef.current) setBusy(false);
    }
  }, []);

  useEffect(() => {
    openRef.current = true;
    const refreshIfSeen = () => {
      if (!document.hidden) void refresh();
    };
    void refresh();
    const timer = window.setInterval(refreshIfSeen, POLL_MS);
    document.addEventListener('visibilitychange', refreshIfSeen);
    return () => {
      openRef.current = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', refreshIfSeen);
    };
  }, [refresh]);

  const time = useMemo(() => {
    const clock = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' });
    const full = new Intl.DateTimeFormat(locale, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
    return (at: string | number) => {
      const date = new Date(at);
      return (date.toDateString() === new Date().toDateString() ? clock : full).format(date);
    };
  }, [locale]);

  const groups = new Map(board?.groups.map((group) => [group.session_id, group]));
  const nameOf = (id: string) => groups.get(id)?.title || t('board.untitled');
  const open = (id: string) => onOpen(id, groups.get(id)?.project_id ?? null);
  const columns = board && boardCards(board, readAt, t);
  const listed = new Set(board?.work_lists.flatMap((list) => list.session_ids));
  const scheduledOnly =
    board?.groups.filter((group) => group.next_run_at && !listed.has(group.session_id)) ?? [];

  const nextRun = (ids: string[]) => {
    const runs = ids.flatMap((id) => groups.get(id)?.next_run_at ?? []).sort();
    return runs[0] ? t('board.progress.next', { time: time(runs[0]) }) : null;
  };

  const card = ({ group, lines, hidden }: BoardCard) => (
    <li key={group.session_id}>
      <button
        type="button"
        className="ui-board-card"
        title={t('board.open', { name: nameOf(group.session_id) })}
        onClick={() => open(group.session_id)}
      >
        <strong>{nameOf(group.session_id)}</strong>
        {lines.map((line) => (
          <span key={line.key} className="ui-board-line" data-alert={line.alert || undefined}>
            <span title={line.text}>{line.text}</span>
            {line.note && <small title={line.note}>{line.note}</small>}
          </span>
        ))}
        {hidden > 0 && <small>{t('board.more', { count: hidden })}</small>}
      </button>
    </li>
  );

  return (
    <div className="ui-page ui-board">
      <div className="ui-page-head">
        <div>
          <h1>
            <SquareKanban size={20} />
            {t('board.title')}
          </h1>
          <p>{t('board.intro')}</p>
        </div>
        <div className="ui-row-end ui-board-refresh">
          {readAt > 0 && <small>{t('board.updated', { time: time(readAt) })}</small>}
          <button type="button" className="ui-btn" disabled={busy} onClick={() => void refresh()}>
            <RefreshCw size={14} />
            {t('overview.reload')}
          </button>
        </div>
      </div>

      {error && (
        <p role="alert" className="ui-board-error">
          {t('board.loadFailed', { error })}
        </p>
      )}
      {!board && !error && <p className="ui-page-empty">{t('overview.loading')}</p>}

      {board && board.work_lists.length + scheduledOnly.length > 0 && (
        <section aria-label={t('board.progress.title')}>
          <h2>{t('board.progress.title')}</h2>
          <ul className="ui-board-lists">
            {board.work_lists.map((list) => {
              const next = nextRun(list.session_ids);
              const [first] = list.session_ids;
              return (
                <li key={list.file ?? first}>
                  <button
                    type="button"
                    className="ui-board-card"
                    title={list.file ?? undefined}
                    onClick={() => open(first)}
                  >
                    <strong>{list.session_ids.map(nameOf).join(', ')}</strong>
                    {list.problem ? (
                      <small>{t(`workList.problem.${list.problem}`)}</small>
                    ) : (
                      <>
                        <progress
                          value={list.done}
                          max={list.total}
                          aria-label={t('workList.title')}
                        />
                        <small>
                          {t('workList.progress', { done: list.done, total: list.total })}
                          {list.blocked.length > 0 &&
                            ` · ${t('workList.blocked', { count: list.blocked.length })}`}
                        </small>
                        {list.doing.length > 0 && (
                          <small>
                            {t('workList.status.doing')}: {list.doing.map(plainItemText).join(', ')}
                          </small>
                        )}
                      </>
                    )}
                    {next && <small>{next}</small>}
                  </button>
                </li>
              );
            })}
            {scheduledOnly.map((group) => (
              <li key={group.session_id}>
                <button
                  type="button"
                  className="ui-board-card"
                  onClick={() => open(group.session_id)}
                >
                  <strong>{nameOf(group.session_id)}</strong>
                  <small>{nextRun([group.session_id])}</small>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {columns && (
        <div className="ui-board-columns">
          {BOARD_COLUMNS.map((column) => (
            <section
              key={column}
              data-column={column}
              data-busy={columns[column].length > 0 || undefined}
              aria-label={t(`board.column.${column}`)}
            >
              <h2>
                {t(`board.column.${column}`)}
                <span className="ui-count">{countEntries(columns[column])}</span>
              </h2>
              {columns[column].length === 0 ? (
                <p>{t('board.empty')}</p>
              ) : (
                <ul>
                  {columns[column].map((entry) =>
                    column === 'passed' && entry.group.ready_to_push
                      ? card({
                          ...entry,
                          lines: [
                            { key: 'ready', text: t('board.commit.ready') },
                            ...entry.lines,
                          ],
                        })
                      : card(entry),
                  )}
                </ul>
              )}
            </section>
          ))}
        </div>
      )}
    </div>
  );
}
