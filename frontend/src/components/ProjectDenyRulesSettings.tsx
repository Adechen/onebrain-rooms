import { useCallback, useEffect, useRef, useState } from 'react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { projectApi } from '@/lib/api';
import { isLocalDesktopOrigin } from '@/lib/lanApi';
import {
  buildCreateProjectDenyRulePayload,
  EMPTY_PROJECT_DENY_RULE_DRAFT,
  PROJECT_DENY_RULE_PRESETS,
  validateProjectDenyRuleDraft,
  type ProjectDenyRuleDraft,
} from '@/lib/projectDenyRules';
import {
  ProjectDenyRuleMatchKind,
  type ProjectDenyRule,
} from '../../../shared/types';

interface ProjectDenyRulesSettingsProps {
  projectId?: string | null;
}

/**
 * Enforced project-level deny rules: matching tool calls are rejected
 * automatically before asking, and the configured refusal reason is sent back
 * to the agent. Desktop-only so paired LAN clients cannot alter guardrails.
 */
export function ProjectDenyRulesSettings({
  projectId,
}: ProjectDenyRulesSettingsProps) {
  return isLocalDesktopOrigin() ? (
    <ProjectDenyRulesPanel explicitProjectId={projectId} />
  ) : null;
}

function ProjectDenyRulesPanel({
  explicitProjectId,
}: {
  explicitProjectId?: string | null;
}) {
  const { t, locale, selectedProjectId } = useWorkspace();
  const effectiveProjectId =
    explicitProjectId !== undefined ? explicitProjectId : selectedProjectId;

  const translate = useCallback(
    (
      key: string,
      fallback: string,
      replacements?: Record<string, string | number>,
    ) => {
      const translated = t(key, replacements);
      return translated && translated !== key ? translated : fallback;
    },
    [t],
  );

  const [rules, setRules] = useState<ProjectDenyRule[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [editingRuleId, setEditingRuleId] = useState<string | null>(null);
  const [composerOpen, setComposerOpen] = useState(false);
  const [draft, setDraft] = useState<ProjectDenyRuleDraft>(
    EMPTY_PROJECT_DENY_RULE_DRAFT,
  );

  // Only the latest load may update the list: switching projects quickly
  // must not let a slower answer for the previous project win.
  const loadSeqRef = useRef(0);
  const load = useCallback(async () => {
    const seq = ++loadSeqRef.current;
    if (!effectiveProjectId) {
      setRules([]);
      return;
    }
    try {
      const next = await projectApi.listDenyRules(effectiveProjectId);
      if (seq !== loadSeqRef.current) return;
      setRules(next);
      setError(null);
    } catch {
      if (seq !== loadSeqRef.current) return;
      setError(
        translate(
          'settings.projectDenyRules.loadError',
          'Could not load enforced project rules.',
        ),
      );
    }
  }, [effectiveProjectId, translate]);

  useEffect(() => {
    setRules(null);
    setComposerOpen(false);
    setEditingRuleId(null);
    setDraft(EMPTY_PROJECT_DENY_RULE_DRAFT);
    void load();
  }, [load]);

  const matchKindLabel = (kind: ProjectDenyRuleMatchKind) => {
    switch (kind) {
      case ProjectDenyRuleMatchKind.command_regex:
        return translate(
          'settings.projectDenyRules.matchKindRegex',
          'Command regex',
        );
      case ProjectDenyRuleMatchKind.tool_name:
        return translate(
          'settings.projectDenyRules.matchKindTool',
          'Tool name',
        );
      case ProjectDenyRuleMatchKind.command_contains:
      default:
        return translate(
          'settings.projectDenyRules.matchKindContains',
          'Command contains',
        );
    }
  };

  const formatTime = (value: string | null) =>
    value
      ? new Intl.DateTimeFormat(locale, {
          dateStyle: 'short',
          timeStyle: 'short',
        }).format(new Date(value))
      : translate('settings.projectDenyRules.neverTriggered', 'Never triggered');

  const openCreate = (initialDraft?: ProjectDenyRuleDraft) => {
    setEditingRuleId(null);
    setDraft(initialDraft ?? EMPTY_PROJECT_DENY_RULE_DRAFT);
    setError(null);
    setComposerOpen(true);
  };

  const openEdit = (rule: ProjectDenyRule) => {
    setEditingRuleId(rule.id);
    setDraft({
      name: rule.name,
      pattern: rule.pattern,
      matchKind: rule.match_kind,
      reason: rule.reason,
      enabled: rule.enabled,
    });
    setError(null);
    setComposerOpen(true);
  };

  const cancelComposer = () => {
    setComposerOpen(false);
    setEditingRuleId(null);
    setDraft(EMPTY_PROJECT_DENY_RULE_DRAFT);
    setError(null);
  };

  const handleSubmit = async () => {
    if (!effectiveProjectId || busy) return;
    const validationError = validateProjectDenyRuleDraft(draft);
    if (validationError) {
      const messages: Record<typeof validationError, [string, string]> = {
        empty_name: [
          'settings.projectDenyRules.validationName',
          'Rule name is required.',
        ],
        empty_pattern: [
          'settings.projectDenyRules.validationPattern',
          'Match pattern is required.',
        ],
        empty_reason: [
          'settings.projectDenyRules.validationReason',
          'Refusal reason shown to the agent is required.',
        ],
        invalid_regex: [
          'settings.projectDenyRules.validationRegex',
          'Invalid regular expression.',
        ],
      };
      const [key, fallback] = messages[validationError];
      setError(translate(key, fallback));
      return;
    }

    setBusy(true);
    setError(null);
    try {
      const payload = buildCreateProjectDenyRulePayload(draft);
      if (editingRuleId) {
        await projectApi.updateDenyRule(
          effectiveProjectId,
          editingRuleId,
          payload,
        );
      } else {
        await projectApi.createDenyRule(effectiveProjectId, payload);
      }
      cancelComposer();
      await load();
    } catch {
      setError(
        translate(
          'settings.projectDenyRules.saveError',
          'Could not save the project rule. Please verify the pattern and retry.',
        ),
      );
    } finally {
      setBusy(false);
    }
  };

  const handleToggle = async (rule: ProjectDenyRule) => {
    if (!effectiveProjectId || busy) return;
    setBusy(true);
    setError(null);
    try {
      await projectApi.updateDenyRule(effectiveProjectId, rule.id, {
        enabled: !rule.enabled,
      });
      await load();
    } catch {
      setError(
        translate(
          'settings.projectDenyRules.saveError',
          'Could not save the project rule. Please verify the pattern and retry.',
        ),
      );
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (ruleId: string) => {
    if (!effectiveProjectId || busy) return;
    setBusy(true);
    setError(null);
    try {
      await projectApi.deleteDenyRule(effectiveProjectId, ruleId);
      if (editingRuleId === ruleId) {
        cancelComposer();
      }
      await load();
    } catch {
      setError(
        translate(
          'settings.projectDenyRules.deleteError',
          'Could not delete the project rule. Please retry.',
        ),
      );
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="space-y-2.5" aria-labelledby="project-deny-rules-title">
      <h4 id="project-deny-rules-title" className="settings-section-header">
        {translate(
          'settings.projectDenyRules.title',
          'Enforced project rules',
        )}
      </h4>
      <div className="settings-list-group rounded-lg border">
        <div className="settings-preference-row flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
          <p className="settings-row-description leading-snug">
            {translate(
              'settings.projectDenyRules.description',
              'Forbidden actions for this project. When an agent asks OneBrain before running a tool, a matching call is refused (even under Auto-allow) and the reason is returned to the agent. Agents that run tools without asking (for example AMP, or runtimes with permissions turned off on their side) cannot be stopped; they are only told the rules in their prompt.',
            )}
          </p>
          {effectiveProjectId && (
            <button
              type="button"
              disabled={busy}
              onClick={() => openCreate()}
              className="shrink-0 rounded-md border border-[var(--hairline)] px-2.5 py-1 text-xs font-medium text-[var(--ink)] hover:bg-[var(--surface-2)] disabled:opacity-50"
            >
              {translate('settings.projectDenyRules.addRule', 'Add rule')}
            </button>
          )}
        </div>

        {!effectiveProjectId && (
          <p className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-[var(--ink-subtle)]">
            {translate(
              'settings.projectDenyRules.noProject',
              'Select a project first to manage its enforced rules.',
            )}
          </p>
        )}

        {effectiveProjectId && !composerOpen && (
          <div className="flex flex-wrap items-center gap-1.5 border-t border-[var(--hairline)] px-4 py-2.5">
            <span className="text-[11px] text-[var(--ink-subtle)]">
              {translate('settings.projectDenyRules.quickAdd', 'Quick templates:')}
            </span>
            {PROJECT_DENY_RULE_PRESETS.map((preset) => (
              <button
                key={preset.id}
                type="button"
                disabled={busy}
                onClick={() =>
                  openCreate({
                    ...preset.draft,
                    // The name is for people, in their language; the reason
                    // is read by agents.
                    name: translate(preset.labelKey, preset.fallbackLabel),
                  })
                }
                className="rounded-md border border-[var(--hairline)] px-2 py-0.5 text-[11px] text-[var(--ink-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)] disabled:opacity-50"
              >
                + {translate(preset.labelKey, preset.fallbackLabel)}
              </button>
            ))}
          </div>
        )}

        {effectiveProjectId && composerOpen && (
          <div className="space-y-3 border-t border-[var(--hairline)] bg-[var(--surface-2)]/40 px-4 py-3.5">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1 text-xs">
                <span className="font-medium text-[var(--ink)]">
                  {translate('settings.projectDenyRules.nameLabel', 'Rule name')}
                </span>
                <input
                  type="text"
                  value={draft.name}
                  onChange={(e) => setDraft((prev) => ({ ...prev, name: e.target.value }))}
                  placeholder={translate(
                    'settings.projectDenyRules.namePlaceholder',
                    'e.g. Block push to origin',
                  )}
                  className="w-full rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs text-[var(--ink)]"
                />
              </label>
              <label className="space-y-1 text-xs">
                <span className="font-medium text-[var(--ink)]">
                  {translate(
                    'settings.projectDenyRules.matchKindLabel',
                    'Match mode',
                  )}
                </span>
                <select
                  value={draft.matchKind}
                  onChange={(e) =>
                    setDraft((prev) => ({
                      ...prev,
                      matchKind: e.target.value as ProjectDenyRuleMatchKind,
                    }))
                  }
                  className="w-full rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs text-[var(--ink)]"
                >
                  <option value={ProjectDenyRuleMatchKind.command_contains}>
                    {matchKindLabel(ProjectDenyRuleMatchKind.command_contains)}
                  </option>
                  <option value={ProjectDenyRuleMatchKind.command_regex}>
                    {matchKindLabel(ProjectDenyRuleMatchKind.command_regex)}
                  </option>
                  <option value={ProjectDenyRuleMatchKind.tool_name}>
                    {matchKindLabel(ProjectDenyRuleMatchKind.tool_name)}
                  </option>
                </select>
              </label>
            </div>
            <label className="block space-y-1 text-xs">
              <span className="font-medium text-[var(--ink)]">
                {translate('settings.projectDenyRules.patternLabel', 'Pattern')}
              </span>
              <input
                type="text"
                value={draft.pattern}
                onChange={(e) =>
                  setDraft((prev) => ({ ...prev, pattern: e.target.value }))
                }
                placeholder={translate(
                  'settings.projectDenyRules.patternPlaceholder',
                  'e.g. git push origin',
                )}
                className="w-full rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs text-[var(--ink)]"
              />
            </label>
            <label className="block space-y-1 text-xs">
              <span className="font-medium text-[var(--ink)]">
                {translate(
                  'settings.projectDenyRules.reasonLabel',
                  'Refusal reason sent to agent',
                )}
              </span>
              <textarea
                rows={2}
                value={draft.reason}
                onChange={(e) =>
                  setDraft((prev) => ({ ...prev, reason: e.target.value }))
                }
                placeholder={translate(
                  'settings.projectDenyRules.reasonPlaceholder',
                  'Explain why this action is blocked and what the agent should do instead.',
                )}
                className="w-full rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs text-[var(--ink)]"
              />
            </label>
            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                disabled={busy}
                onClick={cancelComposer}
                className="rounded-md px-2.5 py-1 text-xs font-medium text-[var(--ink-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)] disabled:opacity-50"
              >
                {translate('settings.projectDenyRules.cancel', 'Cancel')}
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleSubmit()}
                className="rounded-md bg-[var(--accent)] px-3 py-1 text-xs font-medium text-white hover:opacity-90 disabled:opacity-50"
              >
                {editingRuleId
                  ? translate('settings.projectDenyRules.save', 'Save changes')
                  : translate('settings.projectDenyRules.create', 'Create rule')}
              </button>
            </div>
          </div>
        )}

        {effectiveProjectId && rules === null && !error && (
          <p className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-[var(--ink-subtle)]">
            {translate('settings.projectDenyRules.loading', 'Loading…')}
          </p>
        )}

        {effectiveProjectId && rules && rules.length === 0 && (
          <p className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-[var(--ink-subtle)]">
            {translate(
              'settings.projectDenyRules.empty',
              'No enforced project rules yet.',
            )}
          </p>
        )}

        {effectiveProjectId &&
          rules?.map((rule) => (
            <div
              key={rule.id}
              className="flex items-start justify-between gap-3 border-t border-[var(--hairline)] px-4 py-3"
            >
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span
                    className={`text-xs font-medium ${
                      rule.enabled
                        ? 'text-[var(--ink)]'
                        : 'text-[var(--ink-subtle)] line-through'
                    }`}
                  >
                    {rule.name}
                  </span>
                  <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] text-[var(--ink-muted)]">
                    {matchKindLabel(rule.match_kind)}
                  </span>
                  {!rule.enabled && (
                    <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px] text-[var(--ink-subtle)]">
                      {translate('settings.projectDenyRules.disabled', 'Disabled')}
                    </span>
                  )}
                </div>
                <code className="block break-all font-mono text-[12px] text-[var(--ink)]">
                  {rule.pattern}
                </code>
                <p className="text-[11px] text-[var(--ink-muted)]">
                  {rule.reason}
                </p>
                <p className="text-[11px] text-[var(--ink-subtle)]">
                  {[
                    translate(
                      'settings.projectDenyRules.blockedCount',
                      'Blocked {count} times',
                      { count: rule.hit_count },
                    ),
                    formatTime(rule.last_hit_at),
                  ].join(' · ')}
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleToggle(rule)}
                  className="rounded-md px-2 py-1 text-xs font-medium text-[var(--ink-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)] disabled:opacity-50"
                >
                  {rule.enabled
                    ? translate('settings.projectDenyRules.disable', 'Disable')
                    : translate('settings.projectDenyRules.enable', 'Enable')}
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => openEdit(rule)}
                  className="rounded-md px-2 py-1 text-xs font-medium text-[var(--ink-muted)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)] disabled:opacity-50"
                >
                  {translate('settings.projectDenyRules.edit', 'Edit')}
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleDelete(rule.id)}
                  className="rounded-md px-2 py-1 text-xs font-medium text-rose-600 hover:bg-rose-500/10 disabled:opacity-50"
                >
                  {translate('settings.projectDenyRules.delete', 'Delete')}
                </button>
              </div>
            </div>
          ))}

        {error && (
          <p
            role="alert"
            className="border-t border-[var(--hairline)] px-4 py-3 text-xs text-red-600"
          >
            {error}
          </p>
        )}
      </div>
    </section>
  );
}
