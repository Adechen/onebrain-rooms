import { useCallback, useEffect, useRef, useState } from 'react';
import { Upload, X } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { commitReviewApi, projectApi } from '@/lib/api';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import { shortCommit } from '@/lib/projectBuilds';
import {
  CommitReviewVerdict,
  type CommitReviewOverview,
  type ReviewedCommit,
} from '../../../shared/types';

const POLL_MS = 10_000;

/**
 * The chat's unpushed commits and what each reviewer said about them. Once
 * all of them passed, one button pushes them, or pushes and packages.
 * Pushing uses the Mac's Git credentials, so paired devices only look and
 * give the user's own verdict.
 */
export function CommitReviewSheet({
  sessionId,
  onClose,
}: {
  sessionId: string;
  onClose: () => void;
}) {
  const { t, locale, selectedProjectId, showToast } = useWorkspace();
  const onMac = isLocalDesktopOrigin();
  const [overview, setOverview] = useState<CommitReviewOverview | null>(null);
  const [canPackage, setCanPackage] = useState(false);
  const [busy, setBusy] = useState(false);
  // An answer counts only while nothing newer was asked and the panel is open.
  const askedRef = useRef(0);
  // A refresh during a push or mark would discard that action's answer.
  const busyRef = useRef(false);

  const fail = useCallback(
    (error: unknown) => showToast(error instanceof Error ? error.message : String(error), 'error'),
    [showToast],
  );

  const ask = useCallback(async (request: () => Promise<CommitReviewOverview>) => {
    const asked = ++askedRef.current;
    const next = await request();
    if (asked === askedRef.current) setOverview(next);
  }, []);

  useEffect(() => {
    const load = () => ask(() => commitReviewApi.get(sessionId));
    load().catch(fail);
    // A failed refresh keeps the last list; the next one tries again.
    const timer = window.setInterval(() => {
      if (!document.hidden && !busyRef.current) load().catch(() => undefined);
    }, POLL_MS);
    return () => {
      askedRef.current += 1;
      window.clearInterval(timer);
    };
  }, [ask, fail, sessionId]);

  useEffect(() => {
    setCanPackage(false);
    if (!onMac || !selectedProjectId) return;
    let open = true;
    projectApi
      .getBuildSettings(selectedProjectId, sessionId)
      .then((settings) => open && setCanPackage(!!settings?.command))
      .catch(() => undefined);
    return () => {
      open = false;
    };
  }, [onMac, selectedProjectId, sessionId]);

  const run = async (action: () => Promise<void>) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      await action();
    } catch (error) {
      fail(error);
      ask(() => commitReviewApi.get(sessionId)).catch(() => undefined);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const mark = (commit: ReviewedCommit, verdict: CommitReviewVerdict) =>
    run(() => ask(() => commitReviewApi.mark(sessionId, { commit_sha: commit.sha, verdict })));

  const push = (andPackage: boolean) =>
    run(async () => {
      if (!overview?.head_sha || !overview.upstream || !overview.destination) return;
      const request = {
        expected_head_sha: overview.head_sha,
        expected_upstream: overview.upstream,
        expected_destination: overview.destination,
      };
      await ask(() => commitReviewApi.push(sessionId, request));
      const target = request.expected_upstream;
      if (!andPackage || !selectedProjectId) {
        showToast(t('review.panel.pushed', { target }), 'success');
        return;
      }
      try {
        await projectApi.startBuild(selectedProjectId, sessionId);
        showToast(t('review.panel.pushedAndPackaging', { target }), 'success');
      } catch (error) {
        // The push is done all the same.
        const reason = error instanceof Error ? error.message : String(error);
        showToast(t('review.panel.pushedNotPackaged', { target, error: reason }), 'error');
      }
    });

  const time = (value: string) =>
    new Intl.DateTimeFormat(locale, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    }).format(new Date(value));

  const commits = overview?.commits ?? [];
  const empty = !overview
    ? t('review.panel.loading')
    : !overview.has_repository
      ? t('review.panel.noRepository')
      : t('review.panel.empty');

  return (
    <div
      className="ui-sheet-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={t('review.panel.title')}
      onClick={onClose}
    >
      <div className="ui-sheet ui-sheet-wide" onClick={(event) => event.stopPropagation()}>
        <div className="ui-sheet-head">
          <strong>{t('review.panel.title')}</strong>
          <button
            type="button"
            className="ui-sheet-close"
            onClick={onClose}
            aria-label={t('review.panel.close')}
          >
            <X size={18} />
          </button>
        </div>
        <p className="ui-sheet-hint">{t('review.panel.hint')}</p>

        {overview?.has_repository && (
          <p className="ui-sheet-hint">
            {overview.upstream && overview.destination &&
              t('review.panel.target', {
                branch: overview.branch ?? '-',
                target: `${overview.upstream} (${overview.destination})`,
              })}
            {overview.push_block && ` ${t(`review.block.${overview.push_block}`)}`}
            {overview.dirty && ` ${t('review.panel.dirty')}`}
            {overview.truncated && ` ${t('review.panel.truncated', { count: commits.length })}`}
          </p>
        )}

        {onMac && overview && !overview.push_block && commits.length > 0 && (
          <div className="ui-build-actions">
            <button
              type="button"
              className="ui-build-run"
              disabled={busy || !overview.ready_to_push}
              title={overview.ready_to_push ? undefined : t('review.panel.notReady')}
              onClick={() => void push(canPackage)}
            >
              <Upload size={15} />
              {canPackage ? t('review.panel.pushAndPackage') : t('review.panel.push')}
            </button>
            {canPackage && (
              <button
                type="button"
                className="ui-sheet-done"
                disabled={busy || !overview.ready_to_push}
                onClick={() => void push(false)}
              >
                {t('review.panel.push')}
              </button>
            )}
            {!overview.ready_to_push && (
              <span className="ui-review-note">{t('review.panel.notReady')}</span>
            )}
          </div>
        )}

        <ol className="ui-build-list">
          {commits.map((commit) => (
            <li key={commit.sha}>
              <span className="ui-audit-meta ui-review-meta">
                <span className="ui-review-status" data-status={commit.status}>
                  {t(`review.status.${commit.status}`)}
                </span>
                <code title={commit.sha}>{shortCommit(commit.sha)}</code>
                <time dateTime={commit.committed_at}>{time(commit.committed_at)}</time>
              </span>
              <span className="ui-review-subject">{commit.subject}</span>
              <span className="ui-audit-meta ui-review-meta">
                {commit.reviewers.map((state) => (
                  <span key={state.reviewer} title={time(state.at)}>
                    {state.reviewer === 'you' ? t('review.panel.you') : state.reviewer}
                    {': '}
                    {t(state.counted ? `review.verdict.${state.verdict}` : 'review.verdict.notAsked')}
                  </span>
                ))}
                {commit.status !== 'passed' && (
                  <button
                    type="button"
                    className="ui-sheet-done"
                    disabled={busy}
                    onClick={() => void mark(commit, CommitReviewVerdict.passed)}
                  >
                    {t('review.panel.markPassed')}
                  </button>
                )}
                {commit.status === 'passed' && (
                  <button
                    type="button"
                    className="ui-sheet-done"
                    disabled={busy}
                    onClick={() => void mark(commit, CommitReviewVerdict.changes_requested)}
                  >
                    {t('review.panel.markProblem')}
                  </button>
                )}
              </span>
            </li>
          ))}
        </ol>
        {commits.length === 0 && <p className="ui-sheet-hint">{empty}</p>}
      </div>
    </div>
  );
}
