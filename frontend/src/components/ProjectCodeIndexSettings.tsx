import { useEffect, useRef, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { projectApi } from '@/lib/api';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import type { CodeIndexStatus } from '../../../shared/types';

const POLL_MS = 3000;

/**
 * The project's CodeGraph index: members with CodeGraph look symbols up in it
 * instead of reading whole files. Building it runs a command on this Mac, so
 * paired devices do not get it.
 */
export function ProjectCodeIndexSettings({ projectId }: { projectId: string | null }) {
  // Keyed, so nothing of one project is left when another is opened.
  return projectId && isLocalDesktopOrigin() ? (
    <CodeIndexPanel key={projectId} projectId={projectId} />
  ) : null;
}

function CodeIndexPanel({ projectId }: { projectId: string }) {
  const { t, locale } = useWorkspace();
  const [status, setStatus] = useState<CodeIndexStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Only the newest answer counts, and none after the panel is gone.
  const askedRef = useRef(0);

  const ask = async (request: (projectId: string) => Promise<CodeIndexStatus>) => {
    const asked = ++askedRef.current;
    try {
      const next = await request(projectId);
      if (asked !== askedRef.current) return;
      setStatus(next);
      setError(null);
    } catch (cause) {
      if (asked !== askedRef.current) return;
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  };
  const askLatest = useRef(ask);
  askLatest.current = ask;

  useEffect(() => {
    void askLatest.current(projectApi.getCodeIndex);
    return () => {
      askedRef.current += 1;
    };
  }, []);

  const running = status?.running ?? false;
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      if (!document.hidden) void askLatest.current(projectApi.getCodeIndex);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [running]);

  const start = async () => {
    setBusy(true);
    await ask(projectApi.startCodeIndex);
    setBusy(false);
  };

  const summary = !status
    ? error
      ? null
      : t('teamPage.codeIndex.loading')
    : !status.has_workspace
      ? t('teamPage.codeIndex.noWorkspace')
      : !status.installed
        ? t('teamPage.codeIndex.notInstalled')
        : status.running
          ? t('teamPage.codeIndex.running')
          : status.indexed
            ? t('teamPage.codeIndex.ready', {
                time: status.updated_at
                  ? new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'short' }).format(
                      new Date(status.updated_at),
                    )
                  : '-',
              })
            : t('teamPage.codeIndex.missing');
  const problem = error ?? status?.error;

  return (
    <section className="space-y-2.5" aria-labelledby="project-code-index-title">
      <h4 id="project-code-index-title" className="settings-section-header">
        {t('teamPage.codeIndex.title')}
      </h4>
      <div className="settings-list-group rounded-lg border">
        <div className="settings-preference-row flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0">
            <p className="settings-row-description leading-snug">{t('teamPage.codeIndex.desc')}</p>
            <p className="settings-row-title mt-1" aria-live="polite">
              {summary}
            </p>
          </div>
          {status?.has_workspace && status.installed && (
            <button
              type="button"
              disabled={busy || status.running}
              onClick={() => void start()}
              className="shrink-0 rounded-md border border-[var(--hairline)] px-2.5 py-1 text-xs font-medium text-[var(--ink)] hover:bg-[var(--surface-2)] disabled:opacity-50"
            >
              {status.indexed ? t('teamPage.codeIndex.update') : t('teamPage.codeIndex.build')}
            </button>
          )}
        </div>
        {problem && (
          <p role="alert" className="whitespace-pre-wrap break-words px-4 pb-3 text-xs text-[var(--danger)]">
            {problem}
          </p>
        )}
      </div>
    </section>
  );
}
