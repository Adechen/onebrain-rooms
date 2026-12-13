import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  approvalCommand,
  approvalOptionLabel,
  groupApprovalRequests,
  partitionApprovalOptions,
  shouldShowApprovalSummary,
  visibleApprovalOptions,
  type ApprovalTranslate,
} from './executorApprovalPresentation';
import type { ChatExecutorApprovalRequest } from '../../../../shared/types';

const translate: ApprovalTranslate = (key, fallback, replacements = {}) =>
  Object.entries(replacements).reduce(
    (value, [name, replacement]) =>
      value.replaceAll(`{${name}}`, String(replacement)),
    fallback || key,
  );

assert.equal(
  approvalOptionLabel(
    { option_id: 'once', kind: 'allow_once', label: 'Proceed' },
    translate,
  ),
  'Allow',
);
assert.equal(
  approvalOptionLabel(
    { option_id: 'always', kind: 'allow_always', label: 'Proceed always' },
    translate,
  ),
  'Always allow',
);
assert.equal(
  approvalOptionLabel(
    { option_id: 'deny', kind: 'reject_once', label: 'Stop' },
    translate,
  ),
  'Deny',
);
assert.equal(
  approvalOptionLabel(
    { option_id: 'custom', kind: 'other', label: 'Ask agent' },
    translate,
  ),
  'Ask agent',
);

const partitionedOptions = partitionApprovalOptions([
  { option_id: 'deny', kind: 'reject_once', label: 'Deny' },
  { option_id: 'always', kind: 'allow_always', label: 'Always' },
  { option_id: 'once', kind: 'allow_once', label: 'Once' },
]);
assert.equal(partitionedOptions.allowOnce?.option_id, 'once');
assert.deepEqual(
  partitionedOptions.moreAllow.map((option) => option.option_id),
  ['always'],
);
assert.deepEqual(
  partitionedOptions.otherOptions.map((option) => option.option_id),
  ['deny'],
);

// OneBrain's remembered choices go in the allow menu; the project-wide one
// is hidden on a paired phone.
const rememberOptions = [
  { option_id: 'once', kind: 'allow_once', label: 'Once' },
  { option_id: 'onebrain:remember_session', kind: 'remember_session', label: 'Chat' },
  { option_id: 'onebrain:remember_project', kind: 'remember_project', label: 'Project' },
  { option_id: 'deny', kind: 'reject_once', label: 'Deny' },
];
assert.deepEqual(
  partitionApprovalOptions(rememberOptions).moreAllow.map((option) => option.kind),
  ['remember_session', 'remember_project'],
);
assert.deepEqual(
  visibleApprovalOptions(rememberOptions, false).map((option) => option.kind),
  ['allow_once', 'remember_session', 'reject_once'],
);
assert.equal(visibleApprovalOptions(rememberOptions, true).length, 4);
assert.equal(
  approvalOptionLabel(rememberOptions[2], translate),
  'Always allow in this project',
);

const commandRequest = {
  display_input: {
    tool_call: {
      rawInput: {
        command: 'pnpm run frontend:check',
      },
    },
  },
} as unknown as ChatExecutorApprovalRequest;
assert.equal(approvalCommand(commandRequest), 'pnpm run frontend:check');
assert.equal(
  approvalCommand({
    display_input: { command: 'cargo test' },
  } as unknown as ChatExecutorApprovalRequest),
  'cargo test',
);
assert.equal(
  approvalCommand({
    display_input: {
      command: '   ',
      permission: 'bash',
      metadata: { command: 'rg -n approval crates frontend' },
      patterns: ['rg -n approval crates frontend'],
    },
  } as unknown as ChatExecutorApprovalRequest),
  'rg -n approval crates frontend',
);
assert.equal(
  approvalCommand({
    display_input: {
      permission: 'bash',
      patterns: ['pnpm run frontend:check'],
    },
  } as unknown as ChatExecutorApprovalRequest),
  'pnpm run frontend:check',
);
assert.equal(
  approvalCommand({
    display_input: {
      permission: 'edit',
      patterns: ['frontend/src/**/*.tsx'],
    },
  } as unknown as ChatExecutorApprovalRequest),
  null,
);
assert.equal(
  approvalCommand({
    display_input: { tool_call: { rawInput: {} } },
  } as unknown as ChatExecutorApprovalRequest),
  null,
);

const requests = [
  { id: 'a-1', session_agent_id: 'member-a' },
  { id: 'b-1', session_agent_id: 'member-b' },
  { id: 'a-2', session_agent_id: 'member-a' },
] as unknown as ChatExecutorApprovalRequest[];
const groups = groupApprovalRequests(requests);

assert.deepEqual(
  groups.map((group) => ({
    member: group.sessionAgentId,
    requests: group.requests.map((request) => request.id),
  })),
  [
    { member: 'member-a', requests: ['a-1', 'a-2'] },
    { member: 'member-b', requests: ['b-1'] },
  ],
);

assert.equal(shouldShowApprovalSummary(1, 1), false);
assert.equal(shouldShowApprovalSummary(2, 1), true);
assert.equal(shouldShowApprovalSummary(2, 2), true);

const approvalTraySource = readFileSync(
  fileURLToPath(new URL('./FreeChatApprovalTray.tsx', import.meta.url)),
  'utf8',
);
assert.ok(
  approvalTraySource.includes(
    'const displayedAction = command ?? request.tool_name;',
  ) &&
    approvalTraySource.includes('title={displayedAction}') &&
    approvalTraySource.includes('{displayedAction}') &&
    approvalTraySource.includes('min-w-0 flex-1 truncate whitespace-nowrap') &&
    !approvalTraySource.includes('commandExpanded') &&
    !approvalTraySource.includes('writeClipboardViaBridge(command)'),
  'approval command replaces the tool label inline and truncates within the action column',
);
assert.ok(
  approvalTraySource.includes('const trigger = allowMenuRef.current;') &&
    approvalTraySource.includes(
      'const right = Math.max(8, window.innerWidth - rect.right);',
    ) &&
    approvalTraySource.includes('const menuHeight = menuItemCount * 28 + 20;') &&
    approvalTraySource.includes('window.innerHeight - rect.bottom < menuHeight + 8') &&
    approvalTraySource.includes('const minWidth = rect.width + 8;') &&
    approvalTraySource.includes('minWidth: allowMenuPosition.minWidth') &&
    approvalTraySource.includes('items-center rounded-md bg-transparent px-2.5 text-left') &&
    approvalTraySource.includes('<span className="min-w-0 truncate">'),
  'allow menu stays compact, anchors to the button\'s right edge and opens upward near the bottom',
);

console.log('executor approval presentation tests passed');
