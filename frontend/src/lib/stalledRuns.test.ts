// Run with: pnpm exec tsx src/lib/stalledRuns.test.ts
import assert from 'node:assert/strict';
import { stalledRuns } from './stalledRuns';

const target = { sessionAgentId: 'a', runId: 'r1', name: 'claude' };
const item = { id: 'i1', kind: 'chat_agent_stalled', source_id: 'r1', title: 'silent', body: null };

assert.deepEqual(stalledRuns([item], [target]), [{ ...target, itemId: 'i1', title: 'silent', body: null }]);
// One notice per run, the newest (the API lists newest first).
assert.deepEqual(stalledRuns([{ ...item, id: 'i2' }, item], [target]).map(({ itemId }) => itemId), ['i2']);
// Not for a run that ended, nor for another kind of notice about the run.
assert.deepEqual(stalledRuns([item], []), []);
assert.deepEqual(stalledRuns([{ ...item, kind: 'chat_agent_failed' }], [target]), []);

console.log('stalledRuns tests passed');
