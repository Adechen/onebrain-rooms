import assert from 'node:assert/strict';

import { ProjectDenyRuleMatchKind } from '../../../shared/types';
import {
  buildCreateProjectDenyRulePayload,
  EMPTY_PROJECT_DENY_RULE_DRAFT,
  PROJECT_DENY_RULE_PRESETS,
  validateProjectDenyRuleDraft,
} from './projectDenyRules';

assert.equal(validateProjectDenyRuleDraft(EMPTY_PROJECT_DENY_RULE_DRAFT), 'empty_name');
assert.equal(
  validateProjectDenyRuleDraft({
    ...EMPTY_PROJECT_DENY_RULE_DRAFT,
    name: 'No push',
  }),
  'empty_pattern',
);
assert.equal(
  validateProjectDenyRuleDraft({
    ...EMPTY_PROJECT_DENY_RULE_DRAFT,
    name: 'No push',
    pattern: 'git push origin',
  }),
  'empty_reason',
);
assert.equal(
  validateProjectDenyRuleDraft({
    name: 'Bad regex',
    pattern: '[unclosed',
    matchKind: ProjectDenyRuleMatchKind.command_regex,
    reason: 'blocked',
    enabled: true,
  }),
  'invalid_regex',
);
assert.equal(
  validateProjectDenyRuleDraft({
    name: 'Valid regex',
    pattern: 'git\\s+push\\s+(-f|--force)',
    matchKind: ProjectDenyRuleMatchKind.command_regex,
    reason: 'Force push prohibited.',
    enabled: true,
  }),
  null,
);

for (const preset of PROJECT_DENY_RULE_PRESETS) {
  assert.equal(
    validateProjectDenyRuleDraft(preset.draft),
    null,
    `preset ${preset.id} must be valid`,
  );
}

const payload = buildCreateProjectDenyRulePayload({
  name: '  No origin push  ',
  pattern: '  git push origin  ',
  matchKind: ProjectDenyRuleMatchKind.command_contains,
  reason: '  Never push to origin.  ',
  enabled: true,
});
assert.deepEqual(payload, {
  name: 'No origin push',
  pattern: 'git push origin',
  match_kind: ProjectDenyRuleMatchKind.command_contains,
  reason: 'Never push to origin.',
  enabled: true,
});

console.log('projectDenyRules: PASS');
