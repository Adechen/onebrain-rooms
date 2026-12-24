import { useCallback, useEffect, useRef, useState } from 'react';
import { Package, X } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { projectApi } from '@/lib/api';
import {
  BuildRequestGate,
  buildDuration,
  formatBytes,
  hasRunningBuild,
  parseArtifactPaths,
  shortCommit,
} from '@/lib/projectBuilds';
import type { ProjectBuild } from '../../../shared/types';

const POLL_MS = 3000;

/**
 * One-click packaging for the chat's project: the build command, a button
 * that runs it on this Mac, and the record of recent runs. Nothing runs
 * until the button is pressed; the result is also posted in this chat.
 */
/** Builds listed before "show all"; the server keeps the newest 20. */
const BUILDS_SHOWN = 3;

export function ProjectBuildSheet({
  sessionId,
  onClose,
}: {
  sessionId: string;
  onClose: () => void;
}) {
  const { t, locale, selectedProjectId, showToast } = useWorkspace();
  const projectId = selectedProjectId || null;
  const [command, setCommand] = useState('');
  const [artifactText, setArtifactText] = useState('');
  const [savedCommand, setSavedCommand] = useState('');
  // The command was worked out from the project's files, not saved.
  const [detected, setDetected] = useState(false);
  const [builds, setBuilds] = useState<ProjectBuild[]>([]);
  const [busy, setBusy] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  // Only the newest few builds show until asked for the rest.
  const [showAllBuilds, setShowAllBuilds] = useState(false);
  const [, setTick] = useState(0);
  // Which answers may still update the panel (see BuildRequestGate).
  const gateRef = useRef(new BuildRequestGate());

  const fail = useCallback(
    (error: unknown) => showToast(error instanceof Error ? error.message : String(error), 'error'),
    [showToast],
  );

  const loadBuilds = useCallback(async () => {
    if (!projectId) return;
    const current = gateRef.current.list();
    try {
      const next = await projectApi.listBuilds(projectId);
      if (current()) setBuilds(next);
    } catch (error) {
      if (current()) fail(error);
    }
  }, [fail, projectId]);

  useEffect(() => {
    gateRef.current.reset();
    const current = gateRef.current.action();
    setBuilds([]);
    setCommand('');
    setArtifactText('');
    setSavedCommand('');
    setDetected(false);
    setShowAllBuilds(false);
    setBusy(false);
    if (projectId) {
      void (async () => {
        try {
          const settings = await projectApi.getBuildSettings(projectId, sessionId);
          if (!current()) return;
          setCommand(settings?.command ?? '');
          setSavedCommand(settings?.command ?? '');
          setDetected(!!settings?.detected);
          setArtifactText((settings?.artifact_paths ?? []).join('\n'));
          setSettingsOpen(!settings?.command);
        } catch (error) {
          if (current()) fail(error);
        }
      })();
      void loadBuilds();
    }
    return () => gateRef.current.reset();
  }, [fail, loadBuilds, projectId, sessionId]);

  const running = hasRunningBuild(builds);
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      setTick((value) => value + 1);
      void loadBuilds();
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [loadBuilds, running]);

  const save = async () => {
    if (!projectId) return;
    const current = gateRef.current.action();
    setBusy(true);
    try {
      const settings = await projectApi.updateBuildSettings(projectId, {
        command: command.trim(),
        artifact_paths: parseArtifactPaths(artifactText),
      });
      if (!current()) return;
      setSavedCommand(settings.command);
      setDetected(false);
      setSettingsOpen(false);
      showToast(t('build.panel.saved'), 'success');
    } catch (error) {
      if (current()) fail(error);
    } finally {
      if (current()) setBusy(false);
    }
  };

  const start = async () => {
    if (!projectId || busy) return;
    const current = gateRef.current.action();
    setBusy(true);
    try {
      const build = await projectApi.startBuild(projectId, sessionId);
      if (!current()) return;
      // Lists asked before the start would hide this build.
      gateRef.current.started();
      setBuilds((list) => [build, ...list.filter((item) => item.id !== build.id)]);
    } catch (error) {
      if (!current()) return;
      fail(error);
      void loadBuilds();
    } finally {
      if (current()) setBusy(false);
    }
  };

  const cancel = async (build: ProjectBuild) => {
    if (!projectId) return;
    const current = gateRef.current.action();
    try {
      await projectApi.cancelBuild(projectId, build.id);
    } catch (error) {
      if (current()) fail(error);
    }
    if (current()) void loadBuilds();
  };

  const time = (value: string) =>
    new Intl.DateTimeFormat(locale, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    }).format(new Date(value));

  return (
    <div
      className="ui-sheet-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={t('build.panel.title')}
      onClick={onClose}
    >
      <div className="ui-sheet ui-sheet-wide" onClick={(event) => event.stopPropagation()}>
        <div className="ui-sheet-head">
          <strong>{t('build.panel.title')}</strong>
          <button
            type="button"
            className="ui-sheet-close"
            onClick={onClose}
            aria-label={t('build.panel.close')}
          >
            <X size={18} />
          </button>
        </div>
        <p className="ui-sheet-hint">{t('build.panel.hint')}</p>

        {!projectId ? (
          <p className="ui-sheet-hint">{t('build.panel.noProject')}</p>
        ) : (
          <>
            <div className="ui-build-actions">
              <button
                type="button"
                className="ui-build-run"
                disabled={busy || running || !savedCommand}
                title={savedCommand ? savedCommand : t('build.panel.noCommand')}
                onClick={() => void start()}
              >
                <Package size={15} />
                {running ? t('build.panel.running') : t('build.panel.run')}
              </button>
              <button
                type="button"
                className="ui-sheet-done"
                aria-expanded={settingsOpen}
                onClick={() => setSettingsOpen((open) => !open)}
              >
                {t('build.panel.settings')}
              </button>
            </div>
            {savedCommand && !settingsOpen && <code className="ui-build-command">{savedCommand}</code>}
            {detected && !settingsOpen && <p className="ui-sheet-hint">{t('build.panel.detected')}</p>}
            {!savedCommand && !settingsOpen && (
              <p className="ui-sheet-hint">{t('build.panel.noCommand')}</p>
            )}

            {settingsOpen && (
              <div className="ui-build-settings">
                <label>
                  <span>{t('build.panel.command')}</span>
                  <input
                    value={command}
                    onChange={(event) => setCommand(event.target.value)}
                    placeholder={t('build.panel.commandPlaceholder')}
                    spellCheck={false}
                  />
                </label>
                <label>
                  <span>{t('build.panel.artifacts')}</span>
                  <textarea
                    rows={3}
                    value={artifactText}
                    onChange={(event) => setArtifactText(event.target.value)}
                    placeholder={t('build.panel.artifactsPlaceholder')}
                    spellCheck={false}
                  />
                </label>
                <button
                  type="button"
                  className="ui-sheet-done"
                  disabled={busy || !command.trim()}
                  onClick={() => void save()}
                >
                  {t('build.panel.save')}
                </button>
              </div>
            )}

            <ol className="ui-build-list">
              {(showAllBuilds ? builds : builds.slice(0, BUILDS_SHOWN)).map((build) => (
                <li key={build.id} data-status={build.status}>
                  <span className="ui-audit-meta">
                    <time dateTime={build.started_at}>{time(build.started_at)}</time>
                    <span className="ui-build-status">{t(`build.status.${build.status}`)}</span>
                    <code title={build.commit_sha ?? undefined}>
                      {shortCommit(build.commit_sha)}
                      {build.dirty && <span title={t('build.panel.dirty')}>*</span>}
                    </code>
                    <span>{buildDuration(build)}</span>
                    {build.status === 'running' && (
                      <button type="button" className="ui-sheet-done" onClick={() => void cancel(build)}>
                        {t('build.panel.cancel')}
                      </button>
                    )}
                  </span>
                  {build.artifacts.length > 0 && (
                    <ul className="ui-build-artifacts">
                      {build.artifacts.map((artifact) => (
                        <li key={artifact.path}>
                          <code>{artifact.path}</code> <small>{formatBytes(artifact.size_bytes)}</small>
                        </li>
                      ))}
                    </ul>
                  )}
                  {build.log_tail && (
                    <details>
                      <summary>{t('build.panel.log')}</summary>
                      <pre>{build.log_tail}</pre>
                    </details>
                  )}
                </li>
              ))}
            </ol>
            {builds.length > BUILDS_SHOWN && (
              <button
                type="button"
                className="ui-sheet-done"
                aria-expanded={showAllBuilds}
                onClick={() => setShowAllBuilds((open) => !open)}
              >
                {showAllBuilds
                  ? t('build.panel.showFewer')
                  : t('build.panel.showAll', { count: builds.length })}
              </button>
            )}
            {builds.length === 0 && <p className="ui-sheet-hint">{t('build.panel.empty')}</p>}
          </>
        )}
      </div>
    </div>
  );
}
