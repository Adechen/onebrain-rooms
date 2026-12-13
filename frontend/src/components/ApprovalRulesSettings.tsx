import { useCallback, useEffect, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { approvalRulesApi } from '@/lib/api';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import { ApprovalRuleScope, type ApprovalRule } from '../../../shared/types';

const folderName = (path: string | null) =>
  path ? path.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || path : '';

/**
 * Approvals a person chose to remember: see them, revoke one, or clear all.
 * On the Mac only; a paired phone cannot read or change them.
 */
export function ApprovalRulesSettings() {
  return isLocalDesktopOrigin() ? <ApprovalRulesList /> : null;
}

function ApprovalRulesList() {
  const { t, locale } = useWorkspace();
  const translate = useCallback(
    (key: string, fallback: string, replacements?: Record<string, string | number>) => {
      const translated = t(key, replacements);
      return translated && translated !== key ? translated : fallback;
    },
    [t],
  );
  const [rules, setRules] = useState<ApprovalRule[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  // An armed "clear all" disarms itself if not confirmed.
  useEffect(() => {
    if (!confirmClear) return;
    const timer = window.setTimeout(() => setConfirmClear(false), 4000);
    return () => window.clearTimeout(timer);
  }, [confirmClear]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRules(await approvalRulesApi.list());
      setError(null);
    } catch {
      setError(translate('settings.approvalRules.loadError', 'Could not load remembered approvals.'));
    }
  }, [translate]);

  useEffect(() => {
    void load();
  }, [load]);

  const act = async (action: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
      await load();
    } catch {
      setError(translate('settings.approvalRules.actionError', 'Could not change the remembered approvals. Please retry.'));
    } finally {
      setBusy(false);
      setConfirmClear(false);
    }
  };

  const formatTime = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'short' }).format(new Date(value))
      : translate('settings.approvalRules.neverUsed', 'Not used yet');

  return (
    <section className="space-y-2.5" aria-labelledby="approval-rules-title">
      <h4 id="approval-rules-title" className="settings-section-header">
        {translate('settings.approvalRules.title', 'Remembered approvals')}
      </h4>
      <div className="settings-list-group rounded-lg border">
        <div className="settings-preference-row flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
          <p className="settings-row-description leading-snug">
            {translate(
              'settings.approvalRules.description',
              'Calls you chose to allow again without asking. Each rule covers one agent and the exact same command. A script is pinned by its own content only, not by files it imports, so an edited script is asked about again. Dangerous calls are always asked.',
            )}
          </p>
          {rules && rules.length > 0 && (
            <button
              type="button"
              disabled={busy}
              onClick={() => (confirmClear ? void act(approvalRulesApi.clear) : setConfirmClear(true))}
              className="shrink-0 rounded-md border border-[var(--hairline)] px-2.5 py-1 text-xs font-medium text-rose-600 hover:bg-rose-500/10 disabled:opacity-50"
            >
              {confirmClear
                ? translate('settings.approvalRules.confirmClear', 'Click again to clear all')
                : translate('settings.approvalRules.clearAll', 'Clear all')}
            </button>
          )}
        </div>
        {rules === null && !error && (
          <p className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-[var(--ink-subtle)]">
            {translate('settings.approvalRules.loading', 'Loading…')}
          </p>
        )}
        {rules && rules.length === 0 && (
          <p className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-[var(--ink-subtle)]">
            {translate('settings.approvalRules.empty', 'No remembered approvals.')}
          </p>
        )}
        {rules?.map((rule) => (
          <div
            key={rule.id}
            className="flex items-start justify-between gap-3 border-t border-[var(--hairline)] px-4 py-3"
          >
            <div className="min-w-0 space-y-1">
              <code className="block break-all font-mono text-[12px] text-[var(--ink)]">{rule.match_key}</code>
              <p className="text-[11px] text-[var(--ink-subtle)]">
                {[
                  rule.agent_name ?? rule.runner,
                  rule.scope === ApprovalRuleScope.project
                    ? translate('settings.approvalRules.scopeProject', 'Project: {name}', {
                        name: folderName(rule.workspace_root),
                      })
                    : rule.session_title?.trim()
                      ? translate('settings.approvalRules.scopeSession', 'This chat: {name}', {
                          name: rule.session_title.trim(),
                        })
                      : translate('settings.approvalRules.scopeSessionUntitled', 'This chat'),
                  translate('settings.approvalRules.used', 'Used {count} times', { count: rule.use_count }),
                  formatTime(rule.last_used_at),
                ].join(' · ')}
              </p>
              {rule.script_path && (
                <p className="text-[11px] text-[var(--ink-subtle)]">
                  {translate('settings.approvalRules.scriptPinned', 'Script pinned by content: {path}', {
                    path: rule.script_path,
                  })}
                </p>
              )}
            </div>
            <button
              type="button"
              disabled={busy}
              onClick={() => void act(() => approvalRulesApi.remove(rule.id))}
              className="shrink-0 rounded-md px-2 py-1 text-xs font-medium text-[var(--ink-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)] disabled:opacity-50"
            >
              {translate('settings.approvalRules.revoke', 'Revoke')}
            </button>
          </div>
        ))}
        {error && <p role="alert" className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-red-600">{error}</p>}
      </div>
    </section>
  );
}
