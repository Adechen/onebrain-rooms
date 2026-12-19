// Run with: pnpm exec tsx src/lib/stopTargets.test.ts
import assert from 'node:assert/strict';
import { stopTargets } from './stopTargets';

const running = { sender: 'old-name', isAgentRunning: true, runId: 'r1', sessionAgentId: 'a' };
const members = [{ id: 'a', name: '@claude' }];

// The member's current name, not the one on the message.
assert.deepEqual(stopTargets([running], members), [
  { sessionAgentId: 'a', runId: 'r1', name: 'claude' },
]);
// One per member, with its latest run; several members each get their own.
assert.deepEqual(
  stopTargets(
    [running, { ...running, sender: 'codex', sessionAgentId: 'b', runId: 'r2' }, { ...running, runId: 'r3' }],
    members,
  ).map(({ name, runId }) => [name, runId]),
  [
    ['claude', 'r3'],
    ['codex', 'r2'],
  ],
);
// Nothing to stop: finished, not started on the server yet, or the user's own.
for (const message of [
  { ...running, isAgentRunning: false },
  { ...running, runId: undefined },
  { ...running, sessionAgentId: undefined },
  { ...running, isUser: true },
]) {
  assert.deepEqual(stopTargets([message], members), []);
}

console.log('stopTargets tests passed');
