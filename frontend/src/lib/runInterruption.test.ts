// Run with: pnpm exec tsx src/lib/runInterruption.test.ts
import assert from 'node:assert/strict';
import { mapAgentToMember } from './mappers';
import type { BackendChatAgent, BackendChatSessionAgent } from '../types';
import {
  interruptionFromMeta,
  latestMessageIdBySessionAgent,
  resumeTargetFor,
} from './runInterruption';

assert.equal(interruptionFromMeta(undefined), undefined);
assert.equal(interruptionFromMeta({ run_id: 'r' }), undefined);
assert.equal(interruptionFromMeta({ i18n: { key: 'agent.stopped', params: {} } }), 'stopped');
assert.equal(
  interruptionFromMeta({
    error: { content: 'Executor timed out after 2400s without session activity' },
  }),
  'timeout',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'x', error_type: { type: 'quota_exceeded' } } }),
  'quota',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'x', error_type: { type: 'rate_limit_exceeded' } } }),
  'rate_limit',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'boom', error_type: { type: 'other' } } }),
  'failed',
);
assert.equal(interruptionFromMeta({ error: { content: 'process exited 1' } }), 'failed');

const latest = latestMessageIdBySessionAgent([
  { id: '1', isAgent: true, sessionAgentId: 'sa-codex' },
  { id: '2' },
  { id: '3', isAgent: true, sessionAgentId: 'sa-claude' },
  { id: '4', isAgent: true, sessionAgentId: 'sa-codex' },
]);
assert.equal(latest.get('sa-codex'), '4');
assert.equal(latest.get('sa-claude'), '3');

const context = {
  latestIds: latest,
  members: [
    { id: 'sa-codex', name: '@codex', status: 'on' },
    { id: 'sa-claude', name: '@claude-renamed', status: 'on' },
  ],
  queueStatuses: {} as Record<string, string | undefined>,
  pending: new Set<string>(),
};
const interrupted = { id: '4', interruption: 'timeout' as const, sessionAgentId: 'sa-codex' };
assert.equal(resumeTargetFor(interrupted, context), '@codex');
// Uses the member's current name.
assert.equal(
  resumeTargetFor({ id: '3', interruption: 'failed', sessionAgentId: 'sa-claude' }, context),
  '@claude-renamed',
);
// Not the latest message of that member.
assert.equal(resumeTargetFor({ ...interrupted, id: '1' }, context), null);
// Already continuing (a second click).
assert.equal(resumeTargetFor(interrupted, { ...context, pending: new Set(['sa-codex']) }), null);
// Running, or with queued work.
assert.equal(
  resumeTargetFor(interrupted, {
    ...context,
    members: [{ id: 'sa-codex', name: '@codex', status: 'run' }],
  }),
  null,
);
assert.equal(
  resumeTargetFor(interrupted, { ...context, queueStatuses: { 'sa-codex': 'queued' } }),
  null,
);
assert.equal(
  resumeTargetFor(interrupted, { ...context, queueStatuses: { 'sa-codex': 'empty' } }),
  '@codex',
);
// Only an idle member, as mapped from its session state, can continue.
const memberIn = (state: string) =>
  mapAgentToMember({ id: 'agent-codex', name: 'codex' } as BackendChatAgent, {
    sessionAgent: { id: 'sa-codex', state } as BackendChatSessionAgent,
  });
for (const [state, expected] of [
  ['idle', '@codex'],
  ['running', null],
  ['stopping', null],
  ['waitingapproval', null],
  ['dead', null],
] as const) {
  assert.equal(
    resumeTargetFor(interrupted, { ...context, members: [memberIn(state)] }),
    expected,
    state,
  );
}
// The member left the chat, or the message has no member.
assert.equal(resumeTargetFor(interrupted, { ...context, members: [] }), null);
assert.equal(resumeTargetFor({ id: '4', interruption: 'timeout' }, context), null);

console.log('runInterruption tests passed');
