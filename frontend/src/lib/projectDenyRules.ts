import {
  ProjectDenyRuleMatchKind,
  type CreateProjectDenyRule,
} from '../../../shared/types';

export interface ProjectDenyRuleDraft {
  name: string;
  pattern: string;
  matchKind: ProjectDenyRuleMatchKind;
  reason: string;
  enabled: boolean;
}

export interface ProjectDenyRulePreset {
  id: string;
  labelKey: string;
  fallbackLabel: string;
  draft: ProjectDenyRuleDraft;
}

export const EMPTY_PROJECT_DENY_RULE_DRAFT: ProjectDenyRuleDraft = {
  name: '',
  pattern: '',
  matchKind: ProjectDenyRuleMatchKind.command_contains,
  reason: '',
  enabled: true,
};

export const PROJECT_DENY_RULE_PRESETS: readonly ProjectDenyRulePreset[] = [
  {
    id: 'no-push-origin',
    labelKey: 'settings.projectDenyRules.presetNoPushOrigin',
    fallbackLabel: 'Block git push origin',
    draft: {
      name: 'Block git push origin',
      pattern: 'git push origin',
      matchKind: ProjectDenyRuleMatchKind.command_contains,
      reason: 'Agents may not push to origin. Commit locally, or push to the fork you were given.',
      enabled: true,
    },
  },
  {
    id: 'no-force-push',
    labelKey: 'settings.projectDenyRules.presetNoForcePush',
    fallbackLabel: 'Block git push --force',
    draft: {
      name: 'Block git push --force',
      pattern: 'git push --force',
      matchKind: ProjectDenyRuleMatchKind.command_contains,
      reason: 'Force pushes are not allowed. Add a new commit instead.',
      enabled: true,
    },
  },
  {
    id: 'no-delete-branch',
    labelKey: 'settings.projectDenyRules.presetNoDeleteBranch',
    fallbackLabel: 'Block git branch -D',
    draft: {
      name: 'Block git branch -D',
      pattern: 'git branch -D',
      matchKind: ProjectDenyRuleMatchKind.command_contains,
      reason: 'Agents may not force-delete branches. Ask the user first.',
      enabled: true,
    },
  },
];

export type ProjectDenyRuleValidationError =
  | 'empty_name'
  | 'empty_pattern'
  | 'empty_reason'
  | 'invalid_regex';

export function validateProjectDenyRuleDraft(
  draft: ProjectDenyRuleDraft,
): ProjectDenyRuleValidationError | null {
  if (!draft.name.trim()) return 'empty_name';
  if (!draft.pattern.trim()) return 'empty_pattern';
  if (!draft.reason.trim()) return 'empty_reason';
  if (draft.matchKind === ProjectDenyRuleMatchKind.command_regex) {
    try {
      // Basic syntax validation before submitting to the Rust regex engine.
      new RegExp(draft.pattern.trim());
    } catch {
      return 'invalid_regex';
    }
  }
  return null;
}

export function buildCreateProjectDenyRulePayload(
  draft: ProjectDenyRuleDraft,
): CreateProjectDenyRule {
  return {
    name: draft.name.trim(),
    pattern: draft.pattern.trim(),
    match_kind: draft.matchKind,
    reason: draft.reason.trim(),
    enabled: draft.enabled,
  };
}
